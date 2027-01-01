//! The server: holds who is in, checks their keys, passes pings and fights
//! along reliably and states unreliably. It owns the shared world (the
//! clock, the weather) and who owns each entity: a player's ped is theirs,
//! each shared object its owner's. What a player does to an entity of
//! someone else's comes as an [`Impact`], checked here and passed to the
//! entity's owner alone; states go only to players near the entity
//! ([`RELEVANT`]). `mods/sixm/REPLICATION.md` has the model.
//!
//! Players are in **zones** (0 at first): separate copies of the world on
//! one server. Players, shared objects and what happens to them are only
//! seen within a zone; an object is always in its owner's. Moving between
//! zones ([`Handle::set_zone`]) looks to the games like leaving and joining.
//!
//! What a server's game does beyond that (chat, rules, modes) is its
//! resources': scripts `sixm-server` runs ([`Scripts`]) and client
//! scripts it sends each player ([`Handle::start_resource`]). Here are only
//! the pipes: resource bundles, events both ways (limited per player,
//! [`Limit`]), command lines and notices.

use std::collections::{BTreeMap, HashMap, VecDeque};
#[path = "picture_sends.rs"]
mod picture_sends;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

use crate::compact_state::Form;
use crate::feed::{Feed, Thing};
use crate::identity;
use crate::outbox::{GATHER, Kind, Lane, Outbox, Said, said};
use crate::idle::{Go, Idle};
use crate::proto::{Bundle, ClientMsg, Datagram, EntityRef, Impact, ImpactKind, NetObject, ObjectKind, PARKED_TAG, PlayerInfo, PlayerState, ResourceRef, ServerMsg, VERSION, VoiceKey, World, write_msg};
use crate::{Error, tls};

#[path = "character_names.rs"]
mod character_names;
#[path = "grapple_relay.rs"]
mod grapple_relay;
#[path = "handoff.rs"]
mod handoff;
#[path = "world_cars.rs"]
pub mod world_cars;
#[path = "world_peds.rs"]
pub mod world_peds;
pub mod auto_population;
use character_names::Claims;

/// A compatibility hint, never proof of a client's version or identity.
#[derive(Clone, Copy, Debug)]
pub struct BuildPolicy {
    pub min_build: u32,
    pub refuse: bool,
    /// Only games on this server's own build get in, newer ones neither.
    /// `min_build` and `refuse` say nothing then.
    pub same: bool,
}

impl Default for BuildPolicy {
    fn default() -> Self {
        Self { min_build: crate::BUILD, refuse: false, same: false }
    }
}

impl BuildPolicy {
    /// Don't ask for a build newer than the one this server shipped with.
    pub fn minimum(self) -> u32 {
        self.min_build.min(crate::BUILD)
    }

    /// What a game on another build than this server's is turned away
    /// with, where only the server's own is let in.
    fn other_build(self, build: Option<u32>) -> Option<String> {
        (self.same && build != Some(crate::BUILD)).then(|| crate::same_build::refusal(crate::BUILD, build))
    }

    fn notice(self, build: Option<u32>) -> Option<String> {
        if self.same {
            return None;
        }
        let min = self.minimum();
        if min == 0 || build.is_some_and(|n| n >= min) {
            return None;
        }
        let which = build.map_or_else(String::new, |n| format!(" (build {n})"));
        Some(format!("Your NextM{which} is older than build {min}. Leave the server to let it update, or type `update now` in F9, then restart the game."))
    }
}

mod anticheat;
mod arriving;
pub use anticheat::AnticheatMode;
mod bans;

/// A ban's length as the server takes it: whole minutes, hours or days
/// (`30m`, `12h`, `7d`), up to ten years, in seconds; None for anything else.
pub fn ban_length(text: &str) -> Option<u64> {
    bans::length(text.trim()).filter(|(_, rest)| rest.is_empty()).map(|(s, _)| s)
}

/// A ban's length in words ("30 minutes", "2 hours", "7 days").
pub fn ban_length_spoken(seconds: u64) -> String {
    bans::spoken(seconds)
}
mod things;
mod host_rules;
pub use host_rules::HostRules;

/// How a server runs.
#[derive(Clone, Debug)]
pub struct ServerOptions {
    pub bind: SocketAddr,
    pub max_players: usize,
    pub builds: BuildPolicy,
    /// The world at the start; its clock runs from there.
    pub world: World,
    /// Where the certificate is kept (its fingerprint then stays the same
    /// across restarts); `None`, a new one each start.
    pub cert: Option<std::path::PathBuf>,
    /// Events and commands a player may send at once, and how often one
    /// more comes back ([`Limit`]); `None`, no limit (tests).
    pub event_limit: Option<Limit>,
    /// Persistent character-name registry. None preserves legacy admission.
    pub character_names: Option<std::path::PathBuf>,
    /// Introduce games to servers that can't be reached ([`crate::meet`]).
    pub introduce: Option<crate::meet::Introducer>,
    /// For tests: behave as if behind a home router.
    pub behind_router: bool,
    pub held: bool,
    /// Wanted levels in free roam (`wanted` in server.toml, on by default).
    /// Off: the welcome leaves out [`crate::world::SHARED_WANTED`], and the
    /// games keep the police away as on a server from before it.
    pub wanted: bool,
    /// A still player's poses and states go 4-5 times a second, not 20
    /// ([`crate::idle`]; `idle_heartbeat` in server.toml, on by default).
    /// Off: every one goes, as before.
    pub idle: bool,
    /// Opus-only voice for the games that agree to it (`compact_voice` in server.toml, on by
    /// default). Off: the welcome leaves out [`crate::world::COMPACT_VOICE`], and every
    /// wideband game gets each voice frame whole, as from a server from before it.
    pub compact_voice: bool,
    /// Fluxer passes: whose are taken, whether one is needed
    /// ([`crate::fluxer`]). `None`, no word of Fluxer.
    pub fluxer: Option<FluxerOptions>,
    /// `[console]`: who may use the F9 console's tools (all, by default).
    /// The server refuses a closed `share` and `drop` itself.
    pub console: crate::proto::ConsoleAccess,
    /// Server-side god mode detection mode (default: off; opt-in `log` or `kick`).
    pub anticheat: AnticheatMode,
    /// How long a player the anticheat kicks is banned too (seconds; see
    /// [`ban_length`]). None: kicked only.
    pub anticheat_ban: Option<u64>,
    /// `[discord] app`: the server's own Discord application, sent in the
    /// welcome. None: players' Discord shows SixM's stock words.
    pub discord: Option<u64>,
    /// Blasts shared between games (`explosions` and `explosion_kinds` in server.toml;
    /// [`crate::blast`]). On by default, for the weapon kinds known.
    pub blasts: crate::blast::Rules,
    /// `[sync]`: how far states go, and from how many players on games are
    /// told only of the street life near them ([`SyncOptions`]).
    pub sync: SyncOptions,
}

/// How a server takes Fluxer passes. The server list's are always taken.
#[derive(Clone, Debug, Default)]
pub struct FluxerOptions {
    /// Other signers whose passes it takes (public keys, hex).
    pub trust: Vec<String>,
    /// Let in only players with a pass.
    pub required: bool,
}

/// How many message units a player may spend in a burst, and how often
/// one unit comes back. Larger script events and commands spend more units.
#[derive(Clone, Copy, Debug)]
pub struct Limit {
    pub burst: f32,
    pub every: Duration,
}

/// Longest event name accepted from a player. Event arguments carry data;
/// names are only identifiers and must stay cheap to route and report.
pub const MAX_EVENT_NAME_BYTES: usize = 128;

/// Larger events and commands spend more of the existing per-player
/// allowance instead of receiving the same cost as a tiny message.
const SCRIPT_MESSAGE_BYTES_PER_TOKEN: usize = 16 * 1024;
const CLIENT_MESSAGE_READ_AHEAD: usize = 8;

impl Default for Limit {
    /// 60 small messages at once, then 20 a second.
    fn default() -> Self {
        Limit { burst: 60.0, every: Duration::from_millis(50) }
    }
}

/// What the server's resources are told (`sixm-server` runs them). Called
/// on the network's tasks: hand the work off, don't block.
pub trait Scripts: Send + Sync {
    /// `who` is joining: their key is proven, they are not let in yet. Answer
    /// on `verdict`: `Ok` lets them go on, `Err(why)` refuses them and shows
    /// them `why`. They wait up to [`CONNECTING_WAIT`]; no answer by then
    /// refuses them. A `verdict` dropped unanswered lets them go on. The
    /// server's own checks (bans, whitelist, a full server) come after.
    /// Each attempt asked about ends in exactly one of
    /// [`Scripts::joined_after`] (with `who.attempt`) or
    /// [`Scripts::connect_ended`].
    fn connecting(&self, who: Joining, verdict: tokio::sync::oneshot::Sender<Result<(), String>>) {
        let _ = (who, verdict.send(Ok(())));
    }
    /// Player `player` is in (after their welcome). `attempt` is the
    /// [`Joining::attempt`] the scripts were asked about, if they were.
    fn joined_after(&self, player: &PlayerInfo, attempt: Option<u32>) {
        let _ = attempt;
        self.joined(player);
    }
    /// Attempt `attempt` ([`Joining::attempt`]) ended without the player
    /// coming in: refused (by the scripts or a later check), or they left.
    fn connect_ended(&self, attempt: u32) {
        let _ = attempt;
    }
    /// Player `player` is in (after their welcome).
    fn joined(&self, player: &PlayerInfo);
    /// Player `player` left for good (not a reload, not a takeover).
    /// `reason` is why, as far as the server can tell: `"quit"` (their game
    /// said goodbye), `"crashed"` (their game said it crashed), `"timeout"`
    /// (nothing came from them for too long), `"kicked"` (the server closed
    /// it: a kick, a ban or the anticheat), `"stopped"` (the server is
    /// stopping) or `"lost"` (any other end without a goodbye).
    fn left(&self, player: &PlayerInfo, reason: &'static str);
    /// Player `from` sent event `name` (`net.emit` in a client script).
    fn event(&self, from: u32, name: String, args: Vec<serde_json::Value>);
    /// Player `from` sent a command line (`name args...`).
    fn command(&self, from: u32, line: String);
    fn session_command(&self, from: u32, _session: u64, line: String) {
        self.command(from, line);
    }
    /// Player `from` did `impact` to someone's entity: answer on `verdict`
    /// whether it goes on to the owner (`false` cancels it). No answer within
    /// [`IMPACT_WAIT`] lets it go on.
    fn impact(&self, from: u32, impact: Impact, verdict: tokio::sync::oneshot::Sender<bool>) {
        let _ = (from, impact, verdict.send(true));
    }
    /// Player `from`'s weapon made `blast` ([`crate::blast`]), already checked: answer on
    /// `verdict` whether the others are shown it (`false` cancels it). No answer within
    /// [`IMPACT_WAIT`] lets it go on.
    fn explosion(&self, from: u32, blast: crate::blast::Blast, verdict: tokio::sync::oneshot::Sender<bool>) {
        let _ = (from, blast, verdict.send(true));
    }
    /// Player `player` died. `killer` is who their game says did it: a player
    /// who is still in and not themselves, else `None`. Their game reports it,
    /// so it is no proof. Not called for a message from a connection that has
    /// been replaced.
    fn died(&self, player: &PlayerInfo, killer: Option<u32>, weapon: u64) {
        let _ = (player, killer, weapon);
    }
    /// Player `player` is back on their feet (same terms as [`Scripts::died`]).
    fn respawned(&self, player: &PlayerInfo) {
        let _ = player;
    }
    /// Player `player`'s game says they fired. At most one call per player
    /// in [`FIRED_EVERY`], the shots in between folded into `shot.count`;
    /// never while they are dead. Their game reports it, so it is no proof
    /// (and a state lost on the way loses its shot). Not called for a message
    /// from a connection that has been replaced.
    fn fired(&self, player: &PlayerInfo, shot: Shot) {
        let _ = (player, shot);
    }
    /// Player `player`'s wanted level changed from `previous` to `level`.
    fn wanted_changed(&self, player: &PlayerInfo, level: u8, previous: u8) {
        let _ = (player, level, previous);
    }
    /// Player `player` was busted at `pos` with wanted level `wanted`.
    fn busted(&self, player: &PlayerInfo, pos: [f32; 3], wanted: u8) {
        let _ = (player, pos, wanted);
    }
    /// Atomic arrest batch: optional pre-bust `wanted_changed`, `busted`, and
    /// post-bust `wanted_changed(0 <- previous)`. Keeps the entire accepted
    /// arrest together so resource queues cannot split or drop half of it.
    fn arrest(
        &self,
        player: &PlayerInfo,
        pre_bust: Option<(u8, u8)>,
        pos: [f32; 3],
        wanted: u8,
        previous: u8,
    ) {
        if let Some((level, before)) = pre_bust {
            self.wanted_changed(player, level, before);
        }
        self.busted(player, pos, wanted);
        self.wanted_changed(player, 0, previous);
    }
    /// News of a shop robbery that player `player`'s game told, as the
    /// server took it ([`ShopRobbery`]). Their game's claim, checked as far as
    /// the server checks robberies: a fresh position near the spot, and
    /// things only inside a shop being robbed.
    fn shop_robbery(&self, player: &PlayerInfo, news: ShopRobbery) {
        let _ = (player, news);
    }
    /// Player `player` killed an NPC ped of `model` with `weapon` at `pos`.
    fn ped_killed(
        &self,
        player: &PlayerInfo,
        model: u64,
        weapon: u64,
        pos: [f32; 3],
        is_law: bool,
    ) {
        let _ = (player, model, weapon, pos, is_law);
    }
}

/// What [`Scripts::shop_robbery`] is told.
#[derive(Clone, Debug, PartialEq)]
pub enum ShopRobbery {
    /// The player began robbing the shop at `at` (`room` its interior): a new
    /// robbery, not one already going on there.
    Started { at: [f32; 3], room: i32 },
    /// The player used, emptied or took `things` in the shop robbed at `at`
    /// (`room`), run by `robber`: only what is news, each at most once per
    /// [`crate::robbery::USED`], [`crate::robbery::EMPTIED`] or
    /// [`crate::robbery::GONE`].
    Took { at: [f32; 3], room: i32, robber: u32, things: Vec<crate::robbery::Loot> },
}

/// How long an impact waits for the resources' verdict.
pub const IMPACT_WAIT: Duration = Duration::from_millis(25);
/// How long a joining player waits for the resources' answer
/// ([`Scripts::connecting`]). A joining game gives up 15 s after it began
/// (`JOIN_WAIT` in the game's server list) and hears nothing from the
/// server meanwhile, so the answer must come well within that.
pub const CONNECTING_WAIT: Duration = Duration::from_secs(8);
/// The most players waiting for that answer at once; past it, refused.
pub const CONNECTING_AT_ONCE: usize = 64;
/// Refused when the resources don't answer within [`CONNECTING_WAIT`].
pub const CONNECTING_LATE: &str = crate::proto::CONNECTING_LATE;

/// Who is joining, as [`Scripts::connecting`] is told.
#[derive(Clone, Debug, PartialEq)]
pub struct Joining {
    /// This attempt's number, unique while the server runs (never 0).
    pub attempt: u32,
    /// The name they will have: their Fluxer name where the server requires one.
    pub name: String,
    /// Their proven key, or `None` for a guest (no proven key).
    pub key: Option<String>,
    /// Their Fluxer account ID, where the server checked their pass.
    pub fluxer: Option<String>,
}
/// A player gets the states of entities this near (m) them, and of no others
/// (how often: [`crate::feed`]).
pub const RELEVANT: f32 = 400.0;
/// Players farther than [`RELEVANT`] get a player's state this often all the same,
/// so their games know where everyone is (`/tp`).
pub const FAR_EVERY: Duration = Duration::from_secs(1);
/// Players up to which [`FAR_EVERY`] holds. Everyone's place to everyone is
/// players times players: past this it comes as many times slower as there are
/// more, so a player costs the same however many are in; [`FAR_SLOWEST`] at most.
const FAR_PLAYERS: usize = 256;
const FAR_SLOWEST: Duration = Duration::from_secs(8);

/// How often players far off get a player's state, with `players` in.
pub(crate) fn far_every(players: usize) -> Duration {
    FAR_EVERY.mul_f64((players as f64 / FAR_PLAYERS as f64).max(1.0)).min(FAR_SLOWEST)
}

#[test]
fn far_places_slow_down_only_past_a_big_crowd() {
    assert_eq!([0, 1, 64, 256].map(far_every), [FAR_EVERY; 4]);
    assert_eq!(far_every(512), FAR_EVERY * 2);
    assert_eq!(far_every(1000), Duration::from_millis(3906) + Duration::from_micros(250));
    assert_eq!(far_every(100_000), FAR_SLOWEST);
}
/// The most players a quiet zone (`set_zone_ambient(zone, false)`) may hold
/// for every state in it to go to all of them, however far apart they are. A
/// race allows 16 racers; past this the zone is a crowd and is thinned again.
pub const QUIET_ALL: usize = 16;
/// Impacts a player may send at once, and how fast more come back (30 a second).
pub const IMPACT_LIMIT: Limit = Limit { burst: 30.0, every: Duration::from_millis(33) };
/// Swings of one player passed on: people throw a few a second.
const MELEE_LIMIT: Limit = Limit { burst: 20.0, every: Duration::from_millis(50) };
/// Deaths and respawns of one player passed on: seconds apart in play. Over it the newest waits
/// for room, so the others always end up knowing whether they live.
const LIFE_LIMIT: Limit = Limit { burst: 8.0, every: Duration::from_millis(250) };
const WANTED_LIMIT: Limit = Limit { burst: 10.0, every: Duration::from_millis(200) };
const PED_KILLED_LIMIT: Limit = Limit { burst: 10.0, every: Duration::from_millis(200) };
const SCRIPT_WANTED_LIMIT: Limit = Limit { burst: 10.0, every: Duration::from_millis(100) };
const BUSTED_COOLDOWN: Duration = Duration::from_secs(2);
const BUSTED_REACH: f32 = 50.0;
const PED_KILLED_REACH: f32 = 150.0;

/// How far (m) from its target an impact of `kind` may come from: the
/// sender's last place against the target's.
pub fn reach(kind: ImpactKind) -> f32 {
    match kind {
        ImpactKind::Melee | ImpactKind::Push => 12.0,
        ImpactKind::Vehicle => 40.0,
        ImpactKind::Explosion => 60.0,
        ImpactKind::Bullet | ImpactKind::Other => 300.0,
    }
}

impl Default for ServerOptions {
    fn default() -> Self {
        ServerOptions { console: Default::default(), bind: SocketAddr::from(([0, 0, 0, 0], crate::proto::DEFAULT_PORT)), max_players: 64, builds: BuildPolicy::default(), world: World::default(), cert: None, event_limit: Some(Limit::default()), character_names: None, introduce: None, behind_router: false, held: false, wanted: true, compact_voice: true, idle: true, fluxer: None, anticheat: AnticheatMode::Off, anticheat_ban: None, discord: None, blasts: Default::default(), sync: SyncOptions::default() }
    }
}

/// Objects one player may have at once.
pub const MAX_OBJECTS_EACH: usize = 16;
/// NPCs one player's game may share at once.
pub const MAX_PEDS_EACH: usize = 96;
/// Parked cars one player's game may share at once.
pub const MAX_PARKED_EACH: usize = 96;
/// Most times one connection is sent the same files of one resource in a row; one more is
/// allowed each [`SAME_RESOURCE_REFILL`] after the last (an area resource is asked for again
/// whenever its player comes back to it after the game let it go).
pub const MAX_SAME_RESOURCE: u8 = 4;
/// How long after the last answer one more of [`MAX_SAME_RESOURCE`] comes free.
pub const SAME_RESOURCE_REFILL: Duration = Duration::from_secs(20);

/// How often one connection was sent each resource's files ([`MAX_SAME_RESOURCE`]): name ->
/// the files' hash, answers of them that count, and when the last went.
#[derive(Default)]
pub(crate) struct Answered(std::collections::HashMap<String, (String, u8, Instant)>);

impl Answered {
    /// The answers of `hash` for `name` that count at `now`, if one more may be sent. A resource
    /// that isn't there (`None`) may always be answered (with why not).
    pub(crate) fn room(&self, name: &str, hash: Option<&str>, now: Instant) -> Option<u8> {
        let Some(hash) = hash else { return Some(0) };
        let times = match self.0.get(name) {
            Some((had, times, last)) if had == hash => {
                let free = now.saturating_duration_since(*last).as_secs() / SAME_RESOURCE_REFILL.as_secs().max(1);
                times.saturating_sub(u8::try_from(free).unwrap_or(u8::MAX))
            }
            _ => 0,
        };
        (times < MAX_SAME_RESOURCE).then_some(times)
    }

    /// One more answer of `hash` for `name` went at `now`; `times`: what [`Answered::room`] said.
    pub(crate) fn count(&mut self, name: &str, hash: Option<&str>, times: u8, now: Instant) {
        if let Some(hash) = hash {
            self.0.insert(name.to_owned(), (hash.to_owned(), times + 1, now));
        }
    }
}

/// Part of one game's world (an NPC or a parked car), not a thing to keep.
fn ambient(o: &NetObject) -> bool {
    (o.kind == ObjectKind::Ped && !o.is_script_ped()) || o.tag & PARKED_TAG != 0
}

/// One resource turn's fuel readings. A parked car's last gauge is delivered
/// once, also when the car was made again and read since (its reading is in
/// `readings` then).
pub struct FuelChanges {
    pub changes: u64,
    pub readings: Vec<(u32, f32)>,
    pub parked: BTreeMap<u32, f32>,
}

/// A player's last admitted seat in a shared car. The seat number stays
/// known even when the driving report is no longer fresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VehicleSeat {
    pub object: u32,
    pub driver: bool,
    pub seat: i8,
}

/// A shared object for a server resource ([`Handle::objects`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectView {
    pub id: u32,
    /// The player whose game runs it.
    pub owner: u32,
    /// The player whose game made or shared it first: unlike `owner`, it
    /// does not change when another game takes it over.
    pub first_owner: u32,
    /// Its owner's zone: only players there see it.
    pub zone: u32,
    pub kind: ObjectKind,
    pub model: u64,
    /// Where its owner last said it was.
    pub pos: [f32; 3],
    /// Which way it faces, degrees (0 to 360), as its owner last said.
    pub heading: f32,
    /// A car a resource keeps in the world ([`world_cars`]).
    pub world: bool,
    /// The players seated in it by their last 2 s, and their seats (-1
    /// the driver's), by player number.
    pub seats: Vec<(u32, i8)>,
    /// The game's own: a person (on foot or at a wheel) or a parked car,
    /// not a car a player or a script made or took.
    pub ambient: bool,
    /// A parked car of the game's.
    pub parked: bool,
    /// A person at a car's wheel by its owner's last state: moving traffic
    /// (its car is not an object of its own).
    pub driving: bool,
    /// Players seated in it by their last 2 s, its owner at the wheel too.
    pub riders: u32,
    /// Seconds since its owner last said where it is; None if never.
    pub quiet: Option<f32>,
    /// How full its tank was, 0 to 1, when a player last drove it (their
    /// game's gauge, their claim); None for a car nobody has driven here.
    pub fuel: Option<f32>,
}

/// Whether a relayed NPC state has it at a car's wheel.
fn said_driving(s: Said) -> bool {
    use crate::proto::flags::{DRIVER, IN_VEHICLE};
    let Said { flags, vehicle, seat, .. } = s;
    vehicle != 0 && seat == -1 && flags & (DRIVER | IN_VEHICLE) == (DRIVER | IN_VEHICLE)
}
/// Players this close (m) share a population group. Games that support
/// local sources can run different streets within the same group.
pub const POPULATION_JOIN: f32 = 400.0;
pub const POPULATION_LEAVE: f32 = 500.0;
/// An NPC or parked car this far (m) from its owner leaves that owner.
pub const PED_FAR: f32 = 280.0;
/// An NPC goes on in a player's game within this (m) of it, when its owner
/// leaves it behind or leaves.
pub const PED_HANDOVER: f32 = 200.0;
/// An NPC at the wheel of a car leaves its owner this far (m) off: as far as
/// that owner's game shares a moving car (sixm's `npcs::SEEN`). At
/// [`PED_FAR`] a driver went from an owner that still shared it, and every
/// copy of it watched from 200 to 400 m went with it.
pub const DRIVER_FAR: f32 = 450.0;
/// And goes on in a player's game within this (m) of it: as far as every
/// game shows a car ([`RELEVANT`]). Below [`DRIVER_FAR`], so the game it goes
/// to does not hand it straight on.
pub const DRIVER_HANDOVER: f32 = RELEVANT;
/// How far an ambient object may be from its owner, and from a player its
/// owner hands it to (m): a driver's ([`DRIVER_FAR`], [`DRIVER_HANDOVER`])
/// or anyone else's ([`PED_FAR`], [`PED_HANDOVER`]).
/// NextM: a parked car leaves its owner this far (m) off. Games share them up to
/// [`RELEVANT`]; at [`PED_FAR`] those between the two were taken from everyone
/// within a second or two, offered again, and so on, blinking for the others.
pub const PARKED_FAR: f32 = 450.0;
fn npc_reach(driving: bool) -> (f32, f32) {
    if driving { (DRIVER_FAR, DRIVER_HANDOVER) } else { (PED_FAR, PED_HANDOVER) }
}
/// A game that culled an NPC isn't handed it back for this long.
pub const CULL_BLOCK: Duration = Duration::from_secs(30);
/// Players this close to a spot fill it: the lowest id of them (sixm's `npcs::CHARGE`).
pub const CULL_FILL: f32 = 150.0;

/// Of the players near a culled NPC (id, distance), the one that keeps it:
/// the lowest id within [`CULL_FILL`], else the nearest.
fn heir_of(near: &[(u32, f32)]) -> Option<u32> {
    near.iter().filter(|(_, d)| *d <= CULL_FILL).map(|(id, _)| *id).min()
        .or_else(|| near.iter().min_by(|a, b| a.1.total_cmp(&b.1)).map(|(id, _)| *id))
}

#[test]
fn the_game_filling_the_spot_keeps_a_culled_npc_else_the_nearest() {
    assert_eq!(heir_of(&[(5, 20.0), (3, 140.0)]), Some(3));
    assert_eq!(heir_of(&[(5, 160.0), (3, 190.0)]), Some(5));
    assert_eq!(heir_of(&[]), None);
}
/// An owner this far (m) from its object hands it to a player within
/// [`HANDOVER_NEAR`] of it, if there is one.
pub const HANDOVER_FAR: f32 = 250.0;
pub const HANDOVER_NEAR: f32 = 100.0;
pub use crate::take::TAKE_WITHIN;
/// How often the world is sent again, so clocks don't drift apart.
const WORLD_EVERY: Duration = Duration::from_secs(60);
/// Keeper ticks (a second each) between tables of round trips
/// ([`ServerMsg::Rtts`]), as often as games pinged each other.
const RTTS_EVERY: u32 = 3;
/// Why a client that said goodbye went, for the scripts ([`Scripts::left`])
/// and the log: the game's exit code says whether it was closed or crashed.
fn goodbye(code: Option<u32>) -> (&'static str, String) {
    match code {
        None => ("quit", "said bye".to_owned()),
        Some(0) => ("quit", "closed the game".to_owned()),
        // DXGI_ERROR_DEVICE_*: what larp ends with when the graphics card is gone.
        Some(code @ 0x887A_0005..=0x887A_0020) => ("crashed", format!("the graphics card stopped ({code:08x})")),
        Some(code) => ("crashed", format!("the game crashed ({code:08x})")),
    }
}

/// Why a connection that ended without a goodbye went, for the scripts.
/// Only the server closes a player's connection while they are in: a kick, a
/// ban, the anticheat, or the server stopping (told apart by the caller).
fn cut(e: &quinn::ConnectionError) -> &'static str {
    match e {
        quinn::ConnectionError::TimedOut => "timeout",
        quinn::ConnectionError::LocallyClosed => "kicked",
        _ => "lost",
    }
}

/// Why a client went without a word. `still` is how long its game had sent
/// no movement by the time the last thing came from its PC.
fn lost(error: &str, still: Option<Duration>) -> String {
    match still {
        Some(still) if still >= Duration::from_secs(3) => format!("{error}, its game had hung {} s before", still.as_secs()),
        _ => error.to_owned(),
    }
}

/// What a client whose connection just went had still said: a goodbye and the
/// end of the connection can come together, and either may be seen first.
async fn last_words(incoming: &mut mpsc::Receiver<Result<Option<ClientMsg>, Error>>) -> Option<(&'static str, String)> {
    let words = async {
        while let Some(Ok(Some(msg))) = incoming.recv().await {
            match msg {
                ClientMsg::Bye { code } => return Some(goodbye(code)),
                ClientMsg::Away => return Some(("lost", "away for a moment".to_owned())),
                _ => {}
            }
        }
        None
    };
    // The reader ends with the connection, so this only guards against one that does not.
    tokio::time::timeout(Duration::from_millis(500), words).await.ok().flatten()
}

/// How long a player who said [`ClientMsg::Away`] keeps their place: the
/// others see them leave only if no connection with their key comes by then.
pub const AWAY_HOLD: Duration = Duration::from_secs(15);

#[path = "admin_moves.rs"]
mod admin_moves;
mod population;
mod reliable;
mod wanted;
mod gestures;
mod doors;
mod world_sync;
mod robbery;
mod stash_bag;
pub mod road_cars;
pub mod scope;
mod table;
mod interest;
mod traffic;
mod aside;
pub use aside::Lockdown;
pub use interest::{DISTANCE as SYNC_DISTANCES, SyncOptions};
pub use admin_moves::Moves;

use crate::packed_pose::PoseFormat;

struct Peer {
    mobility: admin_moves::Status,
    gesture: Option<gestures::Link>,
    // For duplicate checks only. Scripts and role checks use info.key.
    claimed_key: String,
    admitted_at: Instant,
    session: u64,
    things: Option<things::View>,
    things_ready: Option<bool>,
    // A replacement inherits public membership until its own welcome is sent.
    announced: bool,
    info: PlayerInfo,
    /// Their Fluxer account, where a pass was taken: for the server alone.
    fluxer: Option<crate::fluxer::Account>,
    conn: quinn::Connection,
    tx: reliable::Sender,
    /// Where their last state put them.
    pos: Option<[f32; 3]>,
    /// The weapon in hand their last state said, 0 for none known. Their
    /// game's claim: nothing here checks it against what they were given.
    weapon: u64,
    /// When a state of theirs last had a launcher in hand: a blast of theirs may
    /// have one's reach for a while after ([`crate::blast::LAUNCHER_SEEN`]).
    launcher_at: Option<Instant>,
    /// Their last state said a script keeps them down (`"DN01"`). Their game's claim.
    down: bool,
    /// Their health as their last state said (0 when dead), None before
    /// any. Their game's claim too.
    health: Option<i16>,
    /// The armour their last state said (the game's own number, 0 when
    /// none or dead), None before any or from a build that doesn't send it.
    armour: Option<f32>,
    /// The most health their character can have, as their last state said
    /// (the game's own figure). None before any or from a build that
    /// doesn't send it. Their game's claim too.
    max_health: Option<i16>,
    /// Whom their last state said they carry with the game's own carry
    /// (`"CY01"`). Their game's claim.
    carry: Option<crate::proto::Carry>,
    /// When their state last went to everyone, however far.
    far_sent: Option<Instant>,
    relayed: Option<Instant>,
    crowded: bool,
    packed_crowd: bool,
    // Check the sender's numbers only within this connection. Move anchors
    // use last_state_seq, the number other players actually see.
    last_input_seq: Option<u32>,
    last_state_seq: Option<u32>,
    street_session:Option<u64>,
    last_enroll:u32,
    /// Accepted monotonic Share tags, separate for ped, vehicle and parked vehicle.
    last_share: [Option<u32>; 5],
    /// When something last came from them at all ([`aside::SILENT`]).
    line: aside::Line,
    // Never use the relay-corrected passenger pose to authorize a takeover.
    raw_pose: Option<([f32;3], Instant)>,
    street_flags: u16,
    driver_hold: Option<(u32, Instant)>,
    /// Where they sat down at the wheel of this car (their own place): what
    /// they drove since counts toward a take ([`crate::take::budget`]).
    wheel_from: Option<(u32, [f32; 3])>,
    // A passenger waiting for the previous driver's exit. This is not a seat.
    wheel_change: Option<WheelChange>,
    seat_parent: Option<u32>,
    wanted: Option<wanted::Report>,
    passenger_at: Option<Instant>,
    driver_at: Option<Instant>,
    /// The seat of their last admitted link ([`crate::proto::NO_SEAT`] if none).
    seat: i8,
    /// The car their last state had them in: model, driving, seat, when.
    /// Any car, a shared one or a player's own (see [`rides`]).
    car: Option<(u64, bool, i8, Instant)>,
    /// And which way it faced them (degrees).
    heading: f32,
    /// Their velocity (m/s) by their last state, their vehicle's in one;
    /// None before any state.
    velocity: Option<[f32; 3]>,
    /// The population they were last told of: leader, followers.
    population: Option<(Option<u32>, u32)>,
    /// Nearby source, including this player. None keeps the group policy.
    population_source: Option<u32>,
    population_adjacent: Vec<u32>,
    /// What they wear; `None` until they say (a game too old to).
    look: Option<(Vec<u32>, Option<crate::proto::LookVariants>)>,
    receives_looks: bool,
    /// The weapons they carry; `None` until they say (a game without
    /// [`crate::world::CARRIED_WEAPONS`] never does).
    carried: Option<Vec<u32>>,
    /// The copy of the world they are in.
    zone: u32,
    /// The player they spectate ([`Handle::spectate`]): meanwhile they are
    /// out of everyone's sight, and get that player's every state and pose
    /// however far.
    watching: Option<u32>,
    /// Muted for everyone by the server's staff ([`Handle::set_voice_silenced`]):
    /// their voice reaches nobody. Ends when they leave.
    voice_silenced: bool,
    /// Voice frames taken from them in the second that began then.
    voice_sent: Option<(Instant, u32)>,
    // Match listeners to the latest frame only, even when switching to team talk.
    last_voice: Option<(Instant, bool)>,
    /// Car radio datagrams taken from them in the second that began then.
    radio_sent: Option<(Instant, u32)>,
    voice_mode: u8,
    /// Their channels; `None` for the server's default.
    voice_route: Option<VoiceRoute>,
    voice_wideband: bool,
    /// Their game said it takes [`crate::world::SPECTATE_EVENT`].
    takes_spectate: bool,
    /// Their game said it takes [`crate::world::SHARE_REFUSED`].
    takes_share_refusals: bool,
    /// Their game holds them on the way into another map ([`crate::world::ARRIVING`]).
    arriving: arriving::Arriving,
    /// Their game said it shows blasts ([`crate::blast::READY`]).
    takes_blasts: bool,
    takes_world_peds: bool,
    takes_world_sync: bool,
    world_sync_view: world_sync::PeerView,
    /// Their game reads the table of round trips ([`crate::world::RTTS_READY`]).
    takes_rtts: bool,
    /// Their states (their own and their objects') refused as broken
    /// ([`PlayerState::sanitize`]): the first is logged, the rest counted and
    /// told when they leave.
    bad_states: u32,
    /// The voice channels a resource put them on, and how, at most [`VOICE_CHANNELS`].
    voice_channels: Vec<(u32, VoiceHow)>,
    /// What they were told of their radio.
    radio_tell: RadioTell,
    /// What they were told of the server's own radio station
    /// ([`crate::station::tell`]).
    station_told: Option<Option<String>>,
    /// Whom they hear talking: who, when last, how far.
    voice_heard: Vec<(u32, Instant, f32)>,
    /// What goes to them of what is near, and how often.
    feed: Feed,
    /// The street objects their game was told of ([`interest`]).
    known: std::cell::RefCell<table::IdSet>,
    spectator: Option<(Arc<()>, Option<[f32; 3]>)>,
    out: Outbox,
    /// What their last state said besides where they were.
    said: Option<Said>,
    mod_bits: u32,
    /// State format negotiated for this connection, including on reconnect.
    state_form: Form,
    // Receiver negotiation and last ranking interval's byte savings.
    state_groups: bool,
    saving: bool,
    // This sender has enough compatible listeners saving bandwidth.
    extra_turn: bool,
    /// Their game takes area resources by where the player is (their hello's `area_maps`).
    area_maps: bool,
    /// Their game reads shared picture files (their hello's `shared_pictures`).
    shared_pictures: bool,
    /// Their game makes copies to measure from a look's pieces (their hello's
    /// `made_looks`): no other is sent the pieces ([`look_for`]).
    made_looks: bool,
    /// Their game takes content past what released games took per resource (their hello's
    /// `uncapped_content`): no fixed count of model files, parts, map files or entries.
    uncapped: bool,
    /// Their game reads a map part's files packed (their hello's `packed_files`).
    packed: bool,
    /// Their game reads a map part's compact files (their hello's `compact_parts`).
    compact: bool,
    /// The game reads a keyed model's level-switch and draw distances (`model_levels` in its
    /// hello). Without it, it gets its resources' model files without them ([`bundle_for`]).
    model_levels: bool,
    pose_offers: Option<crate::packed_pose::Offers>,
    axis_poses: bool,
    /// The FasterMP build the game said it is (none: one older than that hello field).
    build: Option<u32>,
    // At most one receipt per victim. Replaced with the connection.
    shove_due: Option<(u32,u64,u32,Instant)>,
    mod_view: u64,
    on_foot: bool,
    /// By their last state here; not before the first one.
    alive: bool,
    map_seq: u64,
    wanted_level: u8,
    pending_wanted_level: Option<u8>,
    wanted_limit: Allowance,
    ped_killed_limit: Allowance,
    script_wanted_allowance: Allowance,
    busted_at: Option<Instant>,
    /// Server-side god mode detector.
    anticheat: anticheat::GodModeGuard,
}

/// How far (m) a voice carries.
pub const VOICE_RANGE: f32 = 30.0;
pub const VOICE_RESOURCE: &str = "voice";

/// Policy installed by the optional server resource. No policy means no relay.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoicePolicy { ranges: [f32; 3] }

impl VoicePolicy {
    pub fn new(whisper: f32, normal: f32, shout: f32) -> Option<Self> {
        let ranges = [whisper, normal, shout];
        (ranges.into_iter().all(|d| (1.0..=120.0).contains(&d))
            && whisper <= normal && normal <= shout).then_some(Self { ranges })
    }

    fn range(self, mode: u8) -> Option<f32> {
        self.ranges.get(usize::from(mode)).copied()
    }

    /// How player with route `route` talks and listens under this policy.
    fn routing(self, route: &Option<VoiceRoute>) -> Routing<'_> {
        match route {
            Some(r) => Routing::Channels(r.talk, &r.hears, &r.near, r.team),
            None => Routing::Near,
        }
    }
}

/// The most channels one player may hear.
pub const MOST_HEARD_CHANNELS: usize = 16;

/// A player's voice channels, set by the voice resource: the one they talk
/// on (`None`: they talk to no one), those they hear at any distance, and
/// those they hear only near the talker (within the talker's /voicerange),
/// and the channel their team talk key says to (`None`: it says nothing).
/// A channel reaches everyone in the talker's zone who hears it: who is on
/// it is the server's choice. A player without a route keeps the server's
/// default proximity, without a team channel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VoiceRoute {
    pub talk: Option<u32>,
    pub hears: Vec<u32>,
    pub near: Vec<u32>,
    pub team: Option<u32>,
}

/// How a player's voice goes: by distance, or on channels.
enum Routing<'a> {
    Near,
    /// Talks on; hears at any distance; hears near the talker; team talk on.
    Channels(Option<u32>, &'a [u32], &'a [u32], Option<u32>),
}

/// Where one voice goes: those near enough, or those who hear a channel.
#[derive(Clone, Copy)]
enum Talk {
    Near(f32),
    /// The channel, and how far it carries to those who hear it near.
    Channel(u32, Option<f32>),
}
/// The most voice frames a player may send in a second (20 ms each is 50).
const VOICE_PER_SECOND: u32 = 60;
/// The most car radio datagrams a player may send in a second.
const RADIO_PER_SECOND: u32 = 24;
/// The most talkers a player is sent at once: the nearest.
const VOICE_TALKERS: usize = 8;
/// The most voice channels one player may be on.
const VOICE_CHANNELS: usize = 8;
/// The event that tells a player whether they are on a radio channel, so
/// whether their Radio key does anything.
pub const VOICE_RADIO_EVENT: &str = "sixm:voice:radio";

/// How a player is on a voice channel. Whatever the word, they hear every
/// other member; it says only when the others hear them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceHow {
    /// Whatever they say reaches the channel.
    Talk,
    /// The channel hears them only while they hold their Radio key.
    Radio,
    /// The channel hears them only while they hold their second Radio key.
    Radio2,
    /// The channel never hears them.
    Listen,
    /// As [`Self::Talk`], and the channel's members hear them as over a phone
    /// ([`crate::proto::VoiceEffect::Phone`]).
    Phone,
}

impl VoiceHow {
    /// The word a script says: `"talk"`, `"radio"`, `"radio2"`, `"listen"` or `"phone"`.
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "talk" => Some(Self::Talk),
            "radio" => Some(Self::Radio),
            "radio2" => Some(Self::Radio2),
            "listen" => Some(Self::Listen),
            "phone" => Some(Self::Phone),
            _ => None,
        }
    }

    /// The Radio key that opens a channel on this word, if it is a radio word.
    fn key(self) -> Option<VoiceKey> {
        match self {
            Self::Radio => Some(VoiceKey::Radio),
            Self::Radio2 => Some(VoiceKey::Radio2),
            Self::Talk | Self::Listen | Self::Phone => None,
        }
    }
}

/// Whether a frame from a talker on `talker`'s channels reaches a listener on
/// `listener`'s: they share one the talker's word lets the frame onto. `key` is
/// the Radio key the frame was sent with, none for a plain one: a `radio` channel
/// takes only the first key's frames and a `radio2` channel only the second's.
fn channel_carries(
    talker: &[(u32, VoiceHow)],
    listener: &[(u32, VoiceHow)],
    key: Option<VoiceKey>,
) -> bool {
    talker.iter().any(|(channel, how)| {
        (matches!(how, VoiceHow::Talk | VoiceHow::Phone) || (key.is_some() && how.key() == key))
            && listener.iter().any(|(c, _)| c == channel)
    })
}

/// How a listener hears a frame: over the radio when a channel they share is open to it by
/// the frame's Radio key, else over the phone when they share a `"phone"` channel of the
/// talker's, else plain. Near or far alike, as in pma-voice: each frame is heard once.
fn heard_over(
    talker: &[(u32, VoiceHow)],
    listener: &[(u32, VoiceHow)],
    key: Option<VoiceKey>,
) -> Option<crate::proto::VoiceEffect> {
    let shared = |word: &dyn Fn(VoiceHow) -> bool| {
        talker.iter().any(|(channel, how)| word(*how) && listener.iter().any(|(c, _)| c == channel))
    };
    if key.is_some() && shared(&|how| how.key() == key) {
        Some(crate::proto::VoiceEffect::Radio)
    } else if shared(&|how| how == VoiceHow::Phone) {
        Some(crate::proto::VoiceEffect::Phone)
    } else {
        None
    }
}

fn on_radio(channels: &[(u32, VoiceHow)], key: VoiceKey) -> bool {
    channels.iter().any(|(_, how)| how.key() == Some(key))
}

/// Whether a player's Radio key (`key`) does anything: they and the server both
/// take its voice frames (`mod_bits`, [`crate::world::RADIO_VOICE`] or
/// [`crate::world::RADIO2_VOICE`]) and they are on a channel with its word. They
/// are told so; a frame sent when it is not so is dropped.
fn radio_live(mod_bits: u32, channels: &[(u32, VoiceHow)], key: VoiceKey) -> bool {
    let bit = match key {
        VoiceKey::Radio => crate::world::RADIO_VOICE,
        VoiceKey::Radio2 => crate::world::RADIO2_VOICE,
    };
    mod_bits & bit != 0 && on_radio(channels, key)
}

/// The most often a player is told about their radio. A change in between
/// waits for the next tick of `keep`, so a script that changes the word of a
/// player's channel every frame costs them a message or two a second.
const RADIO_TELL_EVERY: Duration = Duration::from_millis(500);

/// What a player was last told about their radio, and when.
#[derive(Default)]
struct RadioTell {
    /// For the first Radio key, and for the second.
    told: (bool, bool),
    at: Option<Instant>,
}

impl RadioTell {
    /// What to tell the player now, given whether they are on a radio channel
    /// for each key (`live`): nothing when they were told that already or were told
    /// something a moment ago.
    fn due(&mut self, live: (bool, bool), now: Instant) -> Option<(bool, bool)> {
        if live == self.told
            || self
                .at
                .is_some_and(|at| now.saturating_duration_since(at) < RADIO_TELL_EVERY)
        {
            return None;
        }
        (self.told, self.at) = (live, Some(now));
        Some(live)
    }
}

impl table::Placed for Peer {
    fn spots(&self) -> [Option<[f32; 3]>; 2] { [self.pos, self.viewpoint()] }
    fn link(&self) -> Option<u32> { self.seat_parent }
}

impl table::Placed for NetObject {
    fn spots(&self) -> [Option<[f32; 3]>; 2] { [Some(self.pos), None] }
    fn link(&self) -> Option<u32> { Some(self.owner) }
}

impl Peer {
    // Only the incoming feed follows the camera. Gameplay uses the real position.
    fn viewpoint(&self) -> Option<[f32; 3]> {
        self.spectator.as_ref().and_then(|(_, at)| *at).or(self.pos)
    }

    fn clear_shared_seat(&mut self) {
        self.wheel_change = None;
        self.seat_parent = None;
        self.seat = crate::proto::NO_SEAT;
        self.driver_at = None;
        self.passenger_at = None;
        self.wanted = None;
        // Keep car: it reports the game's last state, including private vehicles.
    }

    /// Tells a player who takes radio voice frames ([`crate::world::RADIO_VOICE`],
    /// [`crate::world::RADIO2_VOICE`]) whether they are on a radio channel for each
    /// key now, if they are not told so yet. A game from before the second key reads
    /// only the first argument.
    fn sync_radio(&mut self, now: Instant) {
        let live = (
            if let Some(route) = &self.voice_route {
                self.mod_bits & crate::world::RADIO_VOICE != 0 && route.team.is_some()
            } else {
                radio_live(self.mod_bits, &self.voice_channels, VoiceKey::Radio)
            },
            radio_live(self.mod_bits, &self.voice_channels, VoiceKey::Radio2),
        );
        if let Some((on, on2)) = self.radio_tell.due(live, now) {
            let _ = self.tx.send(ServerMsg::Event {
                name: VOICE_RADIO_EVENT.to_owned(),
                args: vec![serde_json::Value::Bool(on), serde_json::Value::Bool(on2)],
            });
        }
    }

    /// Enforces an effective wanted policy (`enabled`, `max`) on this peer's
    /// tracked wanted level and any throttled pending level, returning
    /// `Some((level, previous))` when the committed `wanted_level` changed.
    fn clamp_wanted_policy(&mut self, enabled: bool, max: u8) -> Option<(u8, u8)> {
        let previous = self.wanted_level;
        if !enabled || max == 0 {
            self.wanted_level = 0;
            self.pending_wanted_level = None;
            self.wanted = None;
        } else {
            if self.wanted_level > max {
                self.wanted_level = max;
            }
            if let Some(pending) = self.pending_wanted_level {
                let clamped = pending.min(max);
                self.pending_wanted_level = (clamped != self.wanted_level).then_some(clamped);
            }
        }
        (self.wanted_level != previous).then_some((self.wanted_level, previous))
    }
}

/// Whether a listener, who hears `heard` (who, when last, how far), takes
/// talker `id` at `far` metres: while it has fewer than [`VOICE_TALKERS`]
/// talkers, or the talker is nearer than the farthest of them, which it drops.
/// Who is on a channel makes no difference: the nearest are heard first.
fn take_talker_slot(heard: &mut Vec<(u32, Instant, f32)>, id: u32, far: f32, now: Instant) -> bool {
    heard.retain(|(who, last, _)| *who != id && now.duration_since(*last).as_secs() < 1);
    if heard.len() >= VOICE_TALKERS {
        let Some(farthest) = (0..heard.len()).max_by(|&a, &b| heard[a].2.total_cmp(&heard[b].2)) else { return false };
        if heard[farthest].2 <= far {
            return false;
        }
        heard.remove(farthest);
    }
    heard.push((id, now, far));
    true
}

/// Which part of a talker's voice frame a listener gets. Games send both parts in one frame
/// (an 8 kHz prefix and Opus, [`crate::proto::voice_extension`]); the server splits it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum VoiceForm {
    /// The 8 kHz prefix: a game that did not say it decodes Opus.
    Legacy,
    /// Both, as sent: a wideband game from before [`crate::world::COMPACT_VOICE`].
    Dual,
    /// The Opus part only ([`crate::proto::compact_voice`]).
    Compact,
}

impl VoiceForm {
    fn of(wideband: bool, bits: u32) -> Self {
        match (wideband, bits & crate::world::COMPACT_VOICE != 0) {
            (false, _) => VoiceForm::Legacy,
            (true, false) => VoiceForm::Dual,
            (true, true) => VoiceForm::Compact,
        }
    }
}

/// A frame from a game, looked at once, in each [`VoiceForm`] (by its index). Only a whole
/// dual frame is split; any other goes to everyone as it came, as before there were forms.
fn voice_forms(frame: &[u8]) -> [&[u8]; 3] {
    match crate::proto::voice_extension(frame) {
        Some((prefix, _)) => [prefix, frame, &frame[crate::proto::LEGACY_VOICE_LEN..]],
        None => [frame; 3],
    }
}

#[test]
fn each_listener_gets_the_voice_it_decodes() {
    use crate::{proto::*, world::COMPACT_VOICE};
    assert_eq!(VoiceForm::of(false, COMPACT_VOICE), VoiceForm::Legacy, "no Opus, whatever the bits");
    assert_eq!(VoiceForm::of(true, 0), VoiceForm::Dual, "an older wideband game");
    assert_eq!(VoiceForm::of(true, COMPACT_VOICE), VoiceForm::Compact);
    let mut dual = vec![128; LEGACY_VOICE_LEN];
    dual[0] = LEGACY_VOICE_MARKER;
    dual.extend([OPUS_VOICE_MARKER, 50, 60]);
    let [legacy, whole, compact] = voice_forms(&dual);
    assert_eq!(legacy, &dual[..LEGACY_VOICE_LEN]);
    assert_eq!(whole, &dual[..]);
    assert_eq!(compact, &[OPUS_VOICE_MARKER, 50, 60]);
    assert_eq!(compact_voice(compact), Some(&[50, 60][..]));
    // An 8 kHz frame alone, or one this build does not know, is not split.
    for frame in [&dual[..LEGACY_VOICE_LEN], &[1, 2, 3][..], &dual[..LEGACY_VOICE_LEN + 1]] {
        assert_eq!(voice_forms(frame), [frame; 3]);
    }
}

#[derive(Default, Debug, PartialEq)]
struct ObjectWindow {
    // All pairs are [ped, vehicle]. Fixed cardinality, no per-peer state.
    spawn_ok: [u64; 2],
    spawn_cap: [u64; 2],
    share_ok: [u64; 2],
    share_cap: [u64; 2],
    share_zero_tag: [u64; 2],
    /// Not [`on_map`]: no number, or too far off.
    share_nonfinite: [u64; 2],
    share_follower_overlap: [u64; 2],
    share_quiet_zone: [u64; 2],
    transferred: [u64; 2],
    removed: [u64; 2],
    /// NPCs another game kept after their owner's game culled them.
    culls_handed: u64,
    // Accepted object-state packets, not counts of unique entities.
    pedestrian_updates: u64,
    traffic_driver_updates: u64,
    // Vehicle registry audit (docs/vehicle-replication-system.md, step 2).
    // Accepted player states that put a second player in a seat another
    // player holds (passenger seats) or in a car another player drives.
    seat_conflict_states: u64,
    driver_conflict_states: u64,
    // Object states from a connected player for a car someone else owns
    // (a few right after a handoff are the old owner's in-flight packets;
    // more is a double publisher), and for an object the registry no
    // longer has (stale: a removed object still being driven).
    foreign_publish: u64,
    unknown_publish: u64,
}

/// What the seat audit needs of a player: who, the car they are linked to,
/// their seat, and when they last drove it or sat in it as a passenger.
type SeatHolder = (u32, Option<u32>, i8, Option<Instant>, Option<Instant>);

/// Whether player `id`'s seat in `car` is held by another player right now:
/// `Some(true)` another driver, `Some(false)` another passenger in the same
/// seat, `None` no clash. A link older than 2 s no longer holds the seat.
fn seat_clash(holders: impl IntoIterator<Item = SeatHolder>, id: u32, car: u32, seat: i8, flags: u16) -> Option<bool> {
    use crate::proto::flags::{DRIVER, IN_VEHICLE};
    let fresh = |t: Option<Instant>| t.is_some_and(|t| t.elapsed() < Duration::from_secs(2));
    let driving = seat == -1 && flags & (DRIVER | IN_VEHICLE) == (DRIVER | IN_VEHICLE);
    let held = |(other, parent, theirs, driver_at, passenger_at): SeatHolder| other != id && parent == Some(car)
        && if driving { fresh(driver_at) } else { seat >= 0 && theirs == seat && fresh(passenger_at) };
    holders.into_iter().any(held).then_some(driving)
}

/// Whether a player whose state puts them at the wheel of `car` keeps that
/// seat for the others: always without a clash; with another driver there,
/// only the car's owner (whose game moves it). Whoever loses is passed on
/// with an unresolved seat, so the others never seat two drivers in one car.
fn keeps_wheel(clash: Option<bool>, owner: bool) -> bool {
    clash != Some(true) || owner
}

// A clash hides the second driver from everyone. Keep the start of a
// passenger's move to the wheel until the owner's exit can catch up.
#[derive(Clone, Copy)]
struct WheelChange {
    car: u32,
    epoch: u32,
    from: [f32; 3],
    started: Instant,
    speed: f32,
}

impl WheelChange {
    fn follow(mut self, car: u32, epoch: u32, at: [f32; 3], state: &PlayerState, now: Instant) -> Option<Self> {
        use crate::take::{TAKE_MOST, TAKE_WITHIN};
        let age = now.duration_since(self.started);
        if self.car != car || self.epoch != epoch || age >= Duration::from_secs(2)
            || dist(self.from, at) > TAKE_WITHIN {
            return None;
        }
        // Allow for braking before the exit arrives. Never renew the start
        // time or let a stationary report account for a jump across town.
        self.speed = self.speed.max(dist(state.velocity, [0.; 3]));
        (dist(state.pos, at) <= TAKE_MOST
            && dist(self.from, state.pos) <= TAKE_WITHIN + self.speed * age.as_secs_f32()).then_some(self)
    }
}

/// Whether a player whose state puts them in seat `seat` of `car` keeps it
/// for the others when the car is `locked`: a passenger seat, or the wheel
/// they were seated at already (`was`: their last admitted link and seat),
/// yes; the wheel from outside or from a passenger seat, no.
fn locked_wheel_ok(locked: bool, was: (Option<u32>, i8), car: u32, seat: i8) -> bool {
    !locked || seat != -1 || was == (Some(car), -1)
}

fn seat_holders(peers: &BTreeMap<u32, Peer>) -> impl Iterator<Item = SeatHolder> + '_ {
    peers.iter().map(|(id, p)| (*id, p.seat_parent, p.seat, p.driver_at, p.passenger_at))
}

fn bump(pair: &mut [u64; 2], kind: ObjectKind) {
    let i = match kind { ObjectKind::Ped => 0, ObjectKind::Vehicle => 1 };
    pair[i] = pair[i].saturating_add(1);
}

/// Whether an object can be made there: the bound a state has. A number too
/// big for an `f32` is infinity by now, and JSON writes infinity as `null`,
/// which no game can read: each one it reached would lose its connection.
fn on_map(pos: &[f32; 3], heading: f32) -> bool {
    let near = |v: &f32| v.is_finite() && v.abs() <= crate::proto::MAX_PLACE;
    heading.is_finite() && pos.iter().all(near)
}

impl ObjectWindow {
    fn reject_share(&mut self, kind: ObjectKind, full: bool, tag: u32, pos: &[f32; 3], heading: f32) -> bool {
        let bucket = if full { &mut self.share_cap }
            else if tag == 0 || (kind == ObjectKind::Ped && tag & crate::proto::SCRIPT_PED_TAG != 0) { &mut self.share_zero_tag }
            else if !on_map(pos, heading) { &mut self.share_nonfinite }
            else { return false };
        bump(bucket, kind);
        true
    }
}

/// Per-object output numbering survives owner changes. Input numbering belongs
/// to the sender's connection, not to the vehicle/ped and not to this server.
#[derive(Default)]
struct MotionOrder {
    // A parked car can outlive the connection, whose handle may be reused.
    source: Option<(u32, u64, u32)>,
    output: u32,
}

#[derive(Default)]
struct ObjectRelay {
    order: MotionOrder,
    owner_epoch: u32,
    updated: Option<Instant>,
    said: Option<Said>,
    speed: f32,
}
impl ObjectRelay {
    fn accept(&mut self, owner: u32, session: u64, epoch: u32, seq: u32) -> Option<u32> {
        if let Some((who, previous, last)) = self.order.source {
            let step = seq.wrapping_sub(last);
            if (who, previous) == (owner, session) && (step == 0 || step >= (1 << 31)) {
                return None;
            }
        }
        self.order.source = Some((owner, session, seq));
        self.owner_epoch = epoch;
        self.updated = Some(Instant::now());
        self.order.output = self.order.output.wrapping_add(1);
        Some(self.order.output)
    }

    // A car may have changed hands and come back since the last sample.
    fn age_for(&self, owner: u32, session: u64, epoch: u32) -> Option<Duration> {
        let (who, previous, _) = self.order.source?;
        if (who, previous, self.owner_epoch) != (owner, session, epoch) {
            return None;
        }
        Some(self.updated?.elapsed())
    }
}

#[test]
fn only_the_current_car_grant_supplies_motion() {
    let mut relay = ObjectRelay::default();
    relay.accept(3, 7, 1, 40).unwrap();
    assert!(relay.age_for(3, 7, 1).is_some());
    assert!(relay.age_for(4, 7, 1).is_none(), "new owner");
    assert!(relay.age_for(3, 8, 1).is_none(), "replacement connection");
    assert!(relay.age_for(3, 7, 3).is_none(), "returned to the same owner");
}

/// Disconnected proven identities kept for same-number reconnects. Connected
/// identities are separately bounded by [`ServerOptions::max_players`].
const RETAINED_PLAYER_IDS: usize = 4096;

/// Numeric player IDs. A number is never given to another identity while the
/// server runs (scripts, kill credit, hits, objects and every game's puppets
/// key on it), so only the map of disconnected identities is bounded: one
/// that falls out of it, or a guest, comes back with a new number.
struct PlayerIds {
    next: u32,
    /// Connected identities (`true`) and retained disconnected ones (`false`).
    by_key: HashMap<String, (u32, bool)>,
    /// Disconnected proven identities, least recently used first.
    inactive: VecDeque<String>,
    retained: usize,
}

impl PlayerIds {
    fn new(retained: usize) -> Self {
        Self { next: 1, by_key: HashMap::new(), inactive: VecDeque::new(), retained }
    }

    fn get(&self, key: &str) -> Option<u32> {
        self.by_key.get(key).map(|&(number, _)| number)
    }

    /// The number a new identity would get now.
    fn next_new(&self) -> Option<u32> {
        (self.next != 0).then_some(self.next)
    }

    /// The number `key` would get now.
    fn candidate(&self, key: &str) -> Option<u32> {
        self.get(key).or(self.next_new())
    }

    /// Takes `key`'s number: its own while it is remembered, else a new one.
    fn admit(&mut self, key: String) -> Result<u32, &'static str> {
        if let Some((number, active)) = self.by_key.get_mut(&key) {
            if !*active {
                *active = true;
                self.inactive.retain(|inactive| inactive != &key);
            }
            return Ok(*number);
        }
        let number = self.next;
        if number == 0 {
            return Err("out of player numbers");
        }
        // 0 marks the space as used up: u32::MAX is still handed out.
        self.next = number.wrapping_add(1);
        self.by_key.insert(key, (number, true));
        Ok(number)
    }

    /// `key` (with `number`) left. A proven identity is remembered for a
    /// reconnect, a guest is not. The numbers forgotten for good.
    fn depart(&mut self, key: &str, number: u32, retain: bool) -> Vec<u32> {
        match self.by_key.get_mut(key) {
            Some((n, active)) if *n == number && *active => {
                if !retain {
                    self.by_key.remove(key);
                    return vec![number];
                }
                *active = false;
            }
            _ => return Vec::new(),
        }
        self.inactive.push_back(key.to_owned());
        let mut forgotten = Vec::new();
        while self.inactive.len() > self.retained {
            let oldest = self.inactive.pop_front().expect("inactive player id");
            if let Some(&(old, false)) = self.by_key.get(&oldest) {
                self.by_key.remove(&oldest);
                forgotten.push(old);
            }
        }
        forgotten
    }
}

#[test]
fn a_recent_identity_reconnects_with_its_number() {
    let mut ids = PlayerIds::new(2);
    let id = ids.admit("a".into()).unwrap();
    assert!(ids.depart("a", id, true).is_empty());
    assert_eq!(ids.candidate("a"), Some(id));
    assert_eq!(ids.admit("a".into()), Ok(id));
    assert!(ids.inactive.is_empty());

    let other = ids.admit("b".into()).unwrap();
    assert!(ids.depart("b", other, true).is_empty());
    assert!(ids.depart("a", id, true).is_empty());
    let third = ids.admit("c".into()).unwrap();
    assert_eq!(ids.depart("c", third, true), vec![other], "the least recently used identity leaves");
    assert_eq!(ids.get("a"), Some(id), "the recently used identity stays");
    assert_eq!(ids.get("b"), None);
    let back = ids.admit("b".into()).unwrap();
    assert!(back != other && back != id && back != third, "a forgotten identity gets a new number");
}

#[test]
fn disconnected_identity_churn_stays_bounded_and_never_reuses_a_number() {
    let mut ids = PlayerIds::new(2);
    let mut seen = std::collections::BTreeSet::new();
    for n in 0..100 {
        let key = format!("identity-{n}");
        let number = ids.admit(key.clone()).unwrap();
        assert!(seen.insert(number), "number {number} handed out twice");
        ids.depart(&key, number, n % 3 != 0);
        assert!(ids.by_key.len() <= 2);
        assert!(ids.inactive.len() <= 2);
    }
}

#[test]
fn guests_are_not_retained_and_numbers_run_out_cleanly() {
    let mut ids = PlayerIds::new(2);
    let first = ids.admit("guest-a".into()).unwrap();
    assert_eq!(ids.depart("guest-a", first, false), vec![first]);
    assert_eq!(ids.get("guest-a"), None);
    assert_ne!(ids.admit("guest-a".into()).unwrap(), first);
    // A stale departure (another number, or already gone) changes nothing.
    assert!(ids.depart("guest-a", first, false).is_empty());
    ids.next = u32::MAX;
    assert_eq!(ids.admit("last".into()), Ok(u32::MAX));
    assert_eq!(ids.candidate("next"), None);
    assert_eq!(ids.admit("next".into()), Err("out of player numbers"));
    assert_eq!(ids.admit("last".into()), Ok(u32::MAX), "a known identity still gets its own");
}

#[test]
fn disconnected_player_enters_retained_cache_in_release_builds() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 2,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let identity = crate::Identity::generate().unwrap();
    let key = identity.public_hex();
    let client = crate::Client::connect(&server.addr.to_string(), "player", identity).unwrap();
    let until = |condition: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !condition() {
            assert!(Instant::now() < deadline, "timed out waiting for player ID state");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    until(&|| client.with_view(|v| v.id.is_some()));
    client.close();
    until(&|| {
        let h = hub(&server.hub);
        h.player_ids.by_key.get(&key).is_some_and(|&(_, active)| !active)
    });
}

// Count once per ranked feed, against each path's own minimum RTT.
// A single slow route, or a distant but steady player, is not overload.
#[derive(Default)]
struct Pressure {
    since: Option<Instant>,
    stalled: usize,
    until: Option<Instant>,
}

impl Pressure {
    fn observe(&mut self, now: Instant, peers: usize, excess: Duration) {
        if excess < Duration::from_millis(130) { return; }
        // No feed can be ranked twice in one half-open ranking window.
        if self.since.is_none_or(|t| now.saturating_duration_since(t) >= crate::feed::RANK_EVERY) {
            self.since = Some(now);
            self.stalled = 0;
        }
        self.stalled += 1;
        if self.stalled == (peers / 2 + 1).max(65) {
            self.until = Some(now + 2 * crate::feed::RANK_EVERY);
        }
    }

    fn severe(&self, now: Instant) -> bool {
        self.until.is_some_and(|end| now < end)
    }

    fn defer(&self, now: Instant, last: Option<Instant>, dense: bool, urgent: bool) -> bool {
        // Limit work at the source only. Keep ordinary per-listener
        // scheduling intact, including its loss recovery and turn limits.
        dense && !urgent && self.severe(now)
            && last.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(135))
    }
}

#[test]
fn crowd_backlog_preserves_normal_rtt_and_bounds_the_emergency_interval() {
    let mut load = Pressure::default();
    let start = Instant::now();
    for _ in 0..200 { load.observe(start, 200, Duration::from_millis(100)); }
    assert!(!load.defer(start, Some(start), true, false));
    for _ in 0..100 { load.observe(start, 200, Duration::from_millis(180)); }
    assert!(!load.severe(start));
    let now = start + crate::feed::RANK_EVERY;
    for _ in 0..100 { load.observe(now, 200, Duration::from_millis(180)); }
    assert!(!load.severe(now));
    load.observe(now, 200, Duration::from_millis(130));
    assert!(load.defer(now, Some(now), true, false));
    assert!(!load.defer(now, None, true, false));
    assert!(!load.defer(now, Some(now), true, true));
    assert!(!load.defer(now, Some(now), false, false));
    assert!(!load.defer(now + Duration::from_millis(135), Some(now), true, false));
    assert!(!load.severe(now + 2 * crate::feed::RANK_EVERY));
}

// A single position can fan out to hundreds of connections. Limit that
// work before walking the recipient list, only for a dense group. Count
// one vote per feed ranking and compare against each path's own best RTT.
const DENSE_GROUP: usize = 320;

#[derive(Default)]
struct Surge {
    window: Option<Instant>,
    newly_dense: usize,
    slow: usize,
    drain_until: Option<Instant>,
    ease_until: Option<Instant>,
    delayed: usize,
    until: Option<Instant>,
}

impl Surge {
    fn observe(&mut self, now: Instant, entering: bool, excess: Duration) {
        if self.window.is_none_or(|t| now.saturating_duration_since(t) >= crate::feed::RANK_EVERY) {
            self.window = Some(now);
            self.newly_dense = 0;
            self.slow = 0;
            self.delayed = 0;
        }
        self.newly_dense += usize::from(entering);
        self.delayed += usize::from(excess >= Duration::from_millis(25));
        self.slow += usize::from(excess >= Duration::from_millis(75));
        if self.newly_dense == DENSE_GROUP / 2 || self.slow == DENSE_GROUP / 4 {
            // A single delayed ranking can be a transient host stall.
            // Drop the fourth turn first. Reserve the slowest rate for
            // mass arrivals or another spike within two rankings.
            let repeated = self.ease_until.is_some_and(|end| now + 2 * crate::feed::RANK_EVERY <= end);
            if self.newly_dense == DENSE_GROUP / 2 || repeated {
                self.drain_until = Some(now + 2 * crate::feed::RANK_EVERY);
            }
            self.ease_until = Some(now + 4 * crate::feed::RANK_EVERY);
        }
        // A mass arrival can saturate all senders before the RTT catches up.
        // Recover normal cadence once the burst and queueing have cleared.
        if self.newly_dense >= DENSE_GROUP / 2 || self.delayed >= DENSE_GROUP / 4 {
            self.until = Some(now + Duration::from_secs(6));
        }
    }

    fn defer(
        &self,
        now: Instant,
        last: Option<Instant>,
        dense: bool,
        urgent: bool,
        speed: f32,
        far: Option<Instant>,
        severe: bool,
        extra: bool,
    ) -> bool {
        if !dense || urgent || !self.until.is_some_and(|end| now < end) {
            return false;
        }
        let Some(at) = last else { return false };
        let elapsed = now.saturating_duration_since(at);
        if speed.abs() >= 12.0 {
            return elapsed < Duration::from_millis(135);
        }
        if severe || self.drain_until.is_some_and(|end| now < end) {
            return elapsed < Duration::from_millis(480);
        }
        // The zone-wide refresh already goes to everyone. Only add
        // another local turn when the nearby recipients can afford it.
        let Some(base) = far else { return false };
        let easing = self.ease_until.is_some_and(|end| now < end);
        let turns = if extra && !easing { 4 } else { 3 };
        let slot = |t: Instant| t.saturating_duration_since(base).as_millis() * turns / FAR_EVERY.as_millis();
        elapsed < Duration::from_millis(200)
            || (slot(at) == slot(now) && elapsed < Duration::from_millis(430))
    }
}

#[test]
fn dense_recovery_does_not_double_the_rate_on_the_first_clear_tick() {
    let start = Instant::now();
    let mut load = Surge::default();
    for _ in 0..DENSE_GROUP / 4 {
        load.observe(start, false, Duration::from_millis(75));
    }
    let due = |base_ms, gap_ms| {
        let base = start + Duration::from_millis(base_ms);
        !load.defer(base + Duration::from_millis(gap_ms), Some(base), true, false, 7., Some(base), false, true)
    };
    assert!(!due(0, 250)); // a single spike suspends the fourth turn
    assert!(due(0, 350)); // the old drain suppressed this third turn
    assert!(!due(500, 250));
    assert!(due(500, 350));
    assert!(due(1000, 250)); // fourth turn is available again
    assert!(due(6000, 50));  // no surge
    // The recovery rule cannot hold urgent movement or small groups.
    let now = start + Duration::from_millis(900);
    assert!(!load.defer(now, Some(now), true, true, 7., Some(now), false, true));
    assert!(!load.defer(now, Some(now), false, false, 7., Some(now), false, true));
    // Renewed queueing must still suppress the same third turn.
    let again = start + Duration::from_millis(500);
    for _ in 0..DENSE_GROUP / 4 {
        load.observe(again, false, Duration::from_millis(75));
    }
    assert!(load.defer(now, Some(again), true, false, 7., Some(again), false, true));
    let clear = start + Duration::from_millis(1000);
    assert!(load.defer(clear + Duration::from_millis(250), Some(clear), true, false, 7., Some(clear), false, true));
    assert!(!load.defer(clear + Duration::from_millis(350), Some(clear), true, false, 7., Some(clear), false, true));
}

#[test]
fn surge_requires_a_group_preserves_priority_and_recovers() {
    let mut s = Surge::default();
    let now = Instant::now();
    let recent = Some(now);
    for _ in 0..79 {
        s.observe(now, false, Duration::from_millis(25));
    }
    assert!(!s.defer(now, recent, true, false, 7., recent, false, false));
    s.observe(now, false, Duration::from_millis(25));
    assert!(s.defer(now, recent, true, false, 7., recent, false, false));
    assert!(!s.defer(now, None, true, false, 7., recent, false, false));
    assert!(!s.defer(now, recent, false, false, 7., recent, false, false));
    assert!(!s.defer(now, recent, true, true, 7., recent, false, false));
    let later = now + Duration::from_millis(135);
    assert!(!s.defer(later, recent, true, false, 18., recent, false, false));
    assert!(s.defer(later, recent, true, false, 7., recent, false, false));
    let tick = |ms| now + Duration::from_millis(ms);
    assert!(s.defer(tick(333), recent, true, false, 7., recent, false, false));
    assert!(s.defer(tick(249), recent, true, false, 7., recent, false, true));
    assert!(!s.defer(tick(250), recent, true, false, 7., recent, false, true));
    assert!(s.defer(tick(250), recent, true, false, 7., recent, true, true));
    assert!(!s.defer(tick(350), recent, true, false, 7., recent, false, false));
    assert!(s.defer(tick(350), recent, true, false, 7., recent, true, false));
    assert!(!s.defer(tick(480), recent, true, false, 7., recent, true, false));
    assert!(s.defer(tick(650), Some(tick(350)), true, false, 7., recent, false, false));
    assert!(!s.defer(tick(700), Some(tick(350)), true, false, 7., recent, false, false));
    // Persistent queueing, even short of a severe stall, temporarily
    // cancels the extra local turn. One slow peer cannot do this alone.
    for _ in 0..79 {
        s.observe(now, false, Duration::from_millis(75));
    }
    assert!(!s.defer(tick(350), recent, true, false, 7., recent, false, false));
    s.observe(now, false, Duration::from_millis(75));
    assert!(s.defer(tick(250), recent, true, false, 7., recent, false, true));
    assert!(!s.defer(tick(350), recent, true, false, 7., recent, false, false));
    assert!(!s.defer(tick(2350), Some(tick(2000)), true, false, 7., Some(tick(2000)), false, false));
    let settled = now + Duration::from_secs(6);
    for _ in 0..500 {
        s.observe(settled, false, Duration::from_millis(24));
    }
    assert!(!s.defer(settled, Some(settled), true, false, 7., recent, false, false));
    for _ in 0..160 {
        s.observe(settled, true, Duration::ZERO);
    }
    assert!(s.defer(settled, Some(settled), true, false, 7., recent, false, false));
}

struct Hub {
    // Set on every successful watch request. A stale true only causes
    // extra scans until the next ranking pass finds no spectators.
    /// Who spectates a player: they get that one's states however far.
    watchers: Vec<u32>,
    pressure: Pressure,
    surge: Surge,
    /// [`ServerOptions::console`].
    console: crate::proto::ConsoleAccess,
    /// [`ServerOptions::discord`].
    discord: Option<u64>,
    /// Cars a server script made (`spawn_car`): no player may drop one,
    /// whoever drives it now.
    script_cars: std::collections::HashSet<u32>,
    /// Each shared object's first owner: the player whose game made or
    /// shared it, kept through every handoff until it is removed.
    first_owners: HashMap<u32, u32>,
    held: bool,
    /// [`ServerOptions::wanted`].
    wanted: bool,
    /// A running resource turned wanted levels off ([`Handle::set_resource_wanted`]).
    resource_no_wanted: bool,
    /// A running resource gives this server another map ([`Handle::set_other_map`]).
    other_map: bool,
    /// [`ServerOptions::idle`].
    idle: bool,
    /// [`ServerOptions::compact_voice`].
    compact_voice: bool,
    /// [`ServerOptions::blasts`].
    blasts: crate::blast::Rules,
    /// How many more blasts the server's scripts may make now ([`Handle::explosion`]).
    made_blasts: crate::blast::Bucket,
    things: things::Ledger,
    rules: HostRules,
    bans: bans::Bans,
    whitelist: bans::Whitelist,
    object_window: ObjectWindow,
    /// Refused asks for objects already logged (crate::take).
    take_refusals: crate::take::RefusalLog,
    /// Asks refused for a state still on its way (crate::take::Pending).
    pending_takes: crate::take::Pending,
    /// Objects each player's scripts were granted lately (crate::take::ScriptGrants).
    script_grants: crate::take::ScriptGrants,
    /// Every player runs their own people: no one is told to show another's.
    own_peds: bool,
    /// Server-side god mode detection mode (shared atomic so hot paths
    /// skip taking the admin lock when anticheat is off).
    anticheat: Arc<AtomicU8>,
    /// How long a player the anticheat kicks is banned too (seconds).
    anticheat_ban: Option<u64>,
    /// Each connected or recently disconnected player's numeric ID: a player
    /// who comes back (a game reloaded, crashed or lost its network) gets the
    /// same id while remembered, so the others' puppets, hits and objects stay
    /// theirs. A number is never given to anyone else.
    player_ids: PlayerIds,
    // A state already sent to a watcher can arrive after the next Joined.
    // Keep output numbering for as long as we keep the player's id.
    player_sequences: std::collections::HashMap<u32, u32>,
    peers: table::Table<Peer>,
    interest: interest::Interest,
    /// The world as set, and when: the clock has run on since.
    world: World,
    world_at: Instant,
    /// What the clock had run past its last whole second at `world_at`, in
    /// sixtieths of a microsecond: without it every change of the world
    /// would hold the clock up.
    world_rest: u64,
    next_object: u32,
    event_limit: Option<Limit>,
    character_names: Option<Claims>,
    fluxer: Option<Arc<FluxerOptions>>,
    /// The resources players run: their client bundles, by name.
    resources: BTreeMap<String, Held>,
    /// For games without [`crate::world::BIG_BUNDLES`]: the files of a resource whose own are
    /// past [`crate::proto::LEGACY_BUNDLE`], within it.
    legacy: BTreeMap<String, Held>,
    keyless: BTreeMap<String, Held>,
    /// For games that don't read shared picture files: a resource's files with each picture in
    /// its model's sidecar again ([`Server::start_resource_pictures_in`]).
    inline_pictures: BTreeMap<String, Held>,
    /// Pictures a compact part names, by SHA-256, and how many running resources do
    /// ([`Server::set_pictures`]).
    pictures: BTreeMap<String, (Held, usize)>,
    /// Which of [`Hub::pictures`] each resource names.
    pictures_of: BTreeMap<String, Vec<String>>,
    /// For keyed games that don't read model level distances (no `model_levels` in their hello):
    /// the resource's files with `switch` and `draw` left out of its model files.
    levelless: BTreeMap<String, Held>,
    needs_large_model_packs: std::collections::BTreeSet<String>,
    /// Resources whose content is past what released games take per resource
    /// ([`Server::set_needs_uncapped`]): given only to games that say `uncapped_content`.
    needs_uncapped: std::collections::BTreeSet<String>,
    /// What [`Server::set_needs_uncapped`] and [`Server::set_area_cost`] said for a running
    /// resource, kept until its next start: they change with its new files, after what each game
    /// had is noted, so a game that had the old ones and may not take the new is told to stop.
    pending_gates: BTreeMap<String, PendingGate>,
    /// Area resources ([`ResourceRef::area`]): where each one's map is.
    /// Area resources: their box and how far from it their objects are drawn ([`ResourceRef::reach`]).
    areas: BTreeMap<String, ([i32; 4], Option<u16>)>,
    /// What running each area resource costs a game ([`ResourceRef::cost`]), when the server
    /// worked it out ([`Server::set_area_cost`]).
    area_costs: BTreeMap<String, [u64; 3]>,
    /// The other resources with models: with the area ones, what a game from before area
    /// resources would take ([`old_games_take_areas`]).
    with_models: std::collections::BTreeSet<String>,
    streams: Arc<crate::streams::Store>,
    voice_policy: Option<VoicePolicy>,
    scripts: Option<Arc<dyn Scripts>>,
    /// Players waiting for the scripts' answer ([`Scripts::connecting`]).
    connecting: usize,
    /// The last [`Joining::attempt`] given.
    last_attempt: u32,
    /// The server is stopping: its own close of a connection is no kick.
    stopping: bool,
    grants: BTreeMap<u32, handoff::Grant>,
    /// Cars resources keep in the world ([`world_cars`]), made or parked.
    world_cars: BTreeMap<u32, world_cars::WorldCar>,
    /// Managed AI people resources keep in the world ([`world_peds`]), made or parked.
    population_director: Option<auto_population::Director>,
    world_peds: BTreeMap<u32, world_peds::WorldPed>,
    /// Pending directive updates drained by the resource host.
    world_ped_changes: VecDeque<world_peds::WorldPedChange>,
    /// Traffic the server drives ([`road_cars`]): whose it is, and its cars.
    road_keeper: Option<road_cars::Keeper>,
    road_cars: std::collections::BTreeSet<u32>,
    /// Shared cars a script locked (`car_lock`, the `locked` entity data):
    /// no player takes one or sits down at its wheel from outside, whatever
    /// their game does with the doors ([`Handle::set_car_locked`]).
    locked_cars: std::collections::BTreeSet<u32>,
    /// Shared cars whose trunk/boot (`trunk_locked` entity data) is locked.
    locked_trunks: std::collections::BTreeSet<u32>,
    /// Shops being robbed, each run by its robber's game.
    robberies: Vec<robbery::Site>,
    /// Who had one of them lately.
    robbed: Vec<robbery::Had>,
    /// Who hurt whom lately, and those who left just after: a killer who
    /// quit is still named by a player they hurt ([`killer_counts`]).
    contacts: Contacts,
    /// Doors players forced open.
    forced_doors: Vec<doors::Open>,
    /// Synced map doors and dynamic map objects per zone ([`crate::world_sync`]).
    world_sync: world_sync::WorldSync,
    objects: table::Table<NetObject>,
    /// Per NPC, the games that culled it lately, and until when they aren't
    /// handed it back ([`CULL_BLOCK`]).
    cull_blocks: HashMap<u32, Vec<(u32, Instant)>>,
    /// Street cars with a driver of the street ([`traffic`]).
    traffic: traffic::Traffic,
    /// Shared cars no game runs right now ([`aside`]).
    aside: Vec<aside::Aside>,
    /// What the games in a zone may make, where not all.
    lockdowns: BTreeMap<u32, Lockdown>,
    object_relays: BTreeMap<u32, ObjectRelay>,
    /// How full each shared car's tank was (0 to 1) when its driver last
    /// said: kept here, never sent on. Goes with the car.
    car_fuel: BTreeMap<u32, f32>,
    /// Last gauges of parked world cars, until the next resource turn.
    parked_fuel: BTreeMap<u32, f32>,
    /// Counts up on each change of `car_fuel`, so a reader can tell nothing
    /// changed without looking at every car.
    car_fuel_changes: u64,
    script_looks: VecDeque<u32>,
    script_looks_sent: Instant,
    /// Zones whose games share none of their own people, traffic and parked
    /// cars: only what players and scripts put there is seen in one.
    quiet_zones: std::collections::BTreeSet<u32>,
    /// Where a new player starts, as the last script to set it asked.
    start_zone: Option<StartZone>,
    /// Per-zone wanted/police AI overrides (`None` inherits the server world).
    zone_wanted: BTreeMap<u32, bool>,
    /// Wanted/arrest/ped-kill script notifications sequenced in hub commit order
    /// before unlocking and drained outside the hub lock under `wanted_drain`.
    wanted_events: VecDeque<WantedScriptEvent>,
    wanted_drain: Arc<WantedDrainGate>,
    /// The server's own radio station: its name and the cars that play it.
    station: crate::station::Station,
    /// Who hears the station, and since when ([`crate::station::AUDIENCE_EVERY`]).
    station_audience: Option<(Instant, Vec<(quinn::Connection, Outbox)>)>,
}

/// Wanted/arrest/ped-kill script callback queued under the hub lock so
/// concurrent writers cannot publish out of commit order after unlocking.
enum WantedScriptEvent {
    WantedChanged {
        scripts: Arc<dyn Scripts>,
        player: PlayerInfo,
        level: u8,
        previous: u8,
    },
    Arrest {
        scripts: Arc<dyn Scripts>,
        player: PlayerInfo,
        pre_bust: Option<(u8, u8)>,
        pos: [f32; 3],
        wanted: u8,
        previous: u8,
    },
    PedKilled {
        scripts: Arc<dyn Scripts>,
        player: PlayerInfo,
        model: u64,
        weapon: u64,
        pos: [f32; 3],
        is_law: bool,
    },
    ShopRobbery {
        scripts: Arc<dyn Scripts>,
        player: PlayerInfo,
        news: ShopRobbery,
    },
}

impl WantedScriptEvent {
    fn dispatch(self) {
        match self {
            Self::WantedChanged { scripts, player, level, previous } => {
                scripts.wanted_changed(&player, level, previous);
            }
            Self::Arrest { scripts, player, pre_bust, pos, wanted, previous } => {
                scripts.arrest(&player, pre_bust, pos, wanted, previous);
            }
            Self::PedKilled { scripts, player, model, weapon, pos, is_law } => {
                scripts.ped_killed(&player, model, weapon, pos, is_law);
            }
            Self::ShopRobbery { scripts, player, news } => {
                scripts.shop_robbery(&player, news);
            }
        }
    }
}

/// Serializes threads draining [`Hub::wanted_events`] outside the hub lock.
/// Re-entrant calls from the same thread return immediately so a synchronous
/// [`Scripts`] callback invoking a [`Handle`] method never deadlocks; the outer
/// drain loop picks up whatever the callback queued.
#[derive(Default)]
struct WantedDrainGate {
    owner: Mutex<Option<std::thread::ThreadId>>,
    ready: std::sync::Condvar,
}

impl WantedDrainGate {
    fn enter(&self) -> Option<WantedDrainGuard<'_>> {
        let me = std::thread::current().id();
        let mut owner = self.owner.lock().unwrap_or_else(|e| e.into_inner());
        if *owner == Some(me) {
            return None;
        }
        while owner.is_some() {
            owner = self.ready.wait(owner).unwrap_or_else(|e| e.into_inner());
        }
        *owner = Some(me);
        Some(WantedDrainGuard { gate: self })
    }
}

struct WantedDrainGuard<'a> {
    gate: &'a WantedDrainGate,
}

impl Drop for WantedDrainGuard<'_> {
    fn drop(&mut self) {
        let mut owner = self.gate.owner.lock().unwrap_or_else(|e| e.into_inner());
        *owner = None;
        self.gate.ready.notify_one();
    }
}

/// Drains queued wanted/arrest/ped-kill notifications in exact commit order
/// without holding the hub lock while invoking [`Scripts`].
///
/// Lock order is strictly `gate` -> `hub`: callers must release `hub` first.
fn drain_wanted_events(shared: &Shared, gate: &Arc<WantedDrainGate>) {
    let Some(_guard) = gate.enter() else {
        return;
    };
    loop {
        let batch: Vec<WantedScriptEvent> = {
            let mut h = hub(shared);
            h.wanted_events.drain(..).collect()
        };
        if batch.is_empty() {
            break;
        }
        for event in batch {
            event.dispatch();
        }
    }
}

/// A server script's choice of the zone new players start in. `holder` is
/// the resource's token: only it takes the choice back.
struct StartZone {
    holder: Arc<()>,
    zone: u32,
    own: bool,
}

impl Hub {
    fn queue_wanted_changed(&mut self, player: PlayerInfo, level: u8, previous: u8) {
        if let Some(scripts) = self.scripts.clone() {
            self.wanted_events.push_back(WantedScriptEvent::WantedChanged {
                scripts,
                player,
                level,
                previous,
            });
        }
    }

    fn queue_arrest(
        &mut self,
        player: PlayerInfo,
        pre_bust: Option<(u8, u8)>,
        pos: [f32; 3],
        wanted: u8,
        previous: u8,
    ) {
        if let Some(scripts) = self.scripts.clone() {
            self.wanted_events.push_back(WantedScriptEvent::Arrest {
                scripts,
                player,
                pre_bust,
                pos,
                wanted,
                previous,
            });
        }
    }

    fn queue_ped_killed(
        &mut self,
        player: PlayerInfo,
        model: u64,
        weapon: u64,
        pos: [f32; 3],
        is_law: bool,
    ) {
        if let Some(scripts) = self.scripts.clone() {
            self.wanted_events.push_back(WantedScriptEvent::PedKilled {
                scripts,
                player,
                model,
                weapon,
                pos,
                is_law,
            });
        }
    }

    fn queue_shop_robbery(&mut self, player: PlayerInfo, news: ShopRobbery) {
        if let Some(scripts) = self.scripts.clone() {
            self.wanted_events.push_back(WantedScriptEvent::ShopRobbery { scripts, player, news });
        }
    }

    fn wanted_drain_if_pending(&self) -> Option<Arc<WantedDrainGate>> {
        (!self.wanted_events.is_empty()).then(|| self.wanted_drain.clone())
    }

    /// Whether the games in `zone` share their own people, traffic and
    /// parked cars (they do unless told otherwise). Turned off, what was
    /// shared there goes (a parked car someone sits in stays): its ids.
    fn set_zone_ambient(&mut self, zone: u32, on: bool) -> Vec<u32> {
        let changed = if on {
            self.quiet_zones.remove(&zone)
        } else {
            self.quiet_zones.insert(zone)
        };
        if !changed {
            return Vec::new();
        }
        let gone = if on {
            Vec::new()
        } else {
            let gone: Vec<u32> = self
                .objects
                .values()
                .filter(|o| {
                    // Not the server's own traffic: no game's street life.
                    ambient(o) && o.owner != 0 && self.zone_of(o.owner) == zone && !occupied_parked(self, o)
                })
                .map(|o| o.id)
                .collect();
            for object in &gone {
                if let Some(o) = self.remove_object(*object) {
                    bump(&mut self.object_window.removed, o.kind);
                }
                self.tell_zone(zone, 0, &ServerMsg::Removed { object: *object });
            }
            gone
        };
        if self.zone_wanted.get(&zone) != Some(&true) {
            let world = self.world_for_zone(zone, self.world_now());
            let enabled = world.effective_wanted();
            let max = world.effective_max_wanted();
            let scripts = self.scripts.clone();
            for p in self.peers.values_mut() {
                if p.zone != zone {
                    continue;
                }
                let _ = p.tx.send(ServerMsg::World {
                    world: world_for_peer(world, p.mod_bits),
                });
                if !on {
                    if let Some((level, previous)) = p.clamp_wanted_policy(enabled, max)
                        && let Some(scripts) = scripts.clone()
                    {
                        self.wanted_events.push_back(WantedScriptEvent::WantedChanged {
                            scripts,
                            player: p.info.clone(),
                            level,
                            previous,
                        });
                    }
                    if p.mod_bits & crate::world::WANTED != 0 {
                        let _ = p.tx.send(ServerMsg::WantedClear);
                    }
                }
            }
        }
        gone
    }

    /// Applies any latest throttled `WantedChanged` level once a peer's
    /// allowance refills, sequencing script notifications on `wanted_events`
    /// to be drained outside the hub lock.
    fn flush_pending_wanted(&mut self) {
        if !self.peers.values().any(|p| p.pending_wanted_level.is_some()) {
            return;
        }
        let world_now = self.world_now();
        let pending_ids: Vec<(u32, u32)> = self
            .peers
            .iter()
            .filter_map(|(&id, p)| p.pending_wanted_level.map(|_| (id, p.zone)))
            .collect();
        for (id, zone) in pending_ids {
            let max_wanted = self.world_for_zone(zone, world_now).effective_max_wanted();
            let change = {
                let Some(p) = self.peers.get_mut(&id) else {
                    continue;
                };
                let Some(pending) = p.pending_wanted_level else {
                    continue;
                };
                let clamped = pending.min(max_wanted);
                if clamped == p.wanted_level {
                    p.pending_wanted_level = None;
                    None
                } else if !p.wanted_limit.take() {
                    None
                } else {
                    let previous = p.wanted_level;
                    p.pending_wanted_level = None;
                    p.wanted_level = clamped;
                    if clamped == 0 {
                        p.wanted = None;
                    }
                    Some((p.info.clone(), clamped, previous))
                }
            };
            if let Some((info, clamped, previous)) = change {
                self.queue_wanted_changed(info, clamped, previous);
            }
        }
    }

    fn spawn_object(&mut self, id: u32, kind: ObjectKind, model: u64, pos: [f32; 3], heading: f32, auto_place: bool) -> (String, Option<ServerMsg>) {
        if !on_map(&pos, heading) {
            return (format!("#{id} asked for an object off the map: {pos:?}, heading {heading}"), None);
        }
        if self.owned(id).filter(|o| !ambient(o) && !self.is_world_car(o.id) && !self.is_world_ped(o.id)).count() >= MAX_OBJECTS_EACH {
            bump(&mut self.object_window.spawn_cap, kind);
            return (format!("#{id} has {MAX_OBJECTS_EACH} objects already"), None);
        }
        let oid = self.next_object;
        self.next_object += 1;
        let object = NetObject { auto_place: auto_place && kind == ObjectKind::Vehicle, id: oid, owner: id, kind, model, pos, heading, tag: 0, parked_source:None, street:None, paint_epoch: (kind == ObjectKind::Vehicle).then_some(1), paint: None, owner_epoch: 0, preset: None, looks: None };
        self.objects.insert(oid, object.clone());
        self.first_owners.insert(oid, id);
        bump(&mut self.object_window.spawn_ok, kind);
        (format!("#{id} made object {oid} ({kind:?} {model:x})"), Some(ServerMsg::Object { object }))
    }

    fn note_car_fuel(&mut self, car: u32, fuel: f32) {
        // A car made again can report before its last parked gauge reached
        // the scripts: that gauge stays, as the new copy was filled from the
        // tank before it, and both go to the next resource turn.
        let previous = self.car_fuel.insert(car, fuel);
        if previous != Some(fuel) {
            self.car_fuel_changes = self.car_fuel_changes.wrapping_add(1);
        }
    }

    fn fuel_readings(&self) -> Vec<(u32, f32)> {
        self.car_fuel
            .iter()
            .map(|(&id, &fuel)| (id, fuel))
            .collect()
    }

    fn remove_object(&mut self, id: u32) -> Option<NetObject> {
        self.forget_traffic(id);
        if self.objects.get(&id).is_some_and(|o| o.kind == ObjectKind::Vehicle) {
            let held: Vec<u32> = self.peers.iter().filter(|(_, p)| p.seat_parent == Some(id)
                || p.wheel_change.is_some_and(|c| c.car == id) || p.driver_hold.is_some_and(|(car, _)| car == id)).map(|(&who, _)| who).collect();
            for who in held {
                let p = self.peers.get_mut(&who).expect("peer");
                if p.seat_parent == Some(id) {
                    p.clear_shared_seat();
                }
                // A transient unresolved seat can leave an independent hold.
                if p.wheel_change.is_some_and(|change| change.car == id) {
                    p.wheel_change = None;
                }
                if p.driver_hold.is_some_and(|(car, _)| car == id) {
                    p.driver_hold = None;
                    p.wheel_from = None;
                }
            }
        }
        if let Some(car) = self.world_cars.get_mut(&id)
            && let Some(relay) = self.object_relays.get_mut(&id)
        {
            car.motion_order = Some(std::mem::take(&mut relay.order));
        }
        if let Some(ped) = self.world_peds.get_mut(&id)
            && let Some(relay) = self.object_relays.get_mut(&id)
        {
            ped.motion_order = Some(std::mem::take(&mut relay.order));
        }
        self.script_cars.remove(&id);
        self.first_owners.remove(&id);
        self.interest.forget(Thing::Object(id));
        self.grants.remove(&id);
        self.object_relays.remove(&id);
        if let Some(fuel) = self.car_fuel.remove(&id) {
            // Parking can take the copy away before scripts see the last driver leave.
            if self.is_world_car(id) {
                self.parked_fuel.insert(id, fuel);
            }
            self.car_fuel_changes = self.car_fuel_changes.wrapping_add(1);
        }
        self.script_looks.retain(|queued| *queued != id);
        self.cull_blocks.remove(&id);
        // A parked world car keeps its lock: it is made again under its id.
        if !self.is_world_car(id) {
            self.locked_cars.remove(&id);
            self.locked_trunks.remove(&id);
        }
        self.objects.remove(&id)
    }
    fn world_now(&self) -> World {
        self.world_then(Instant::now()).0
    }

    /// The world at `now`, and what is left over of its clock's second.
    fn world_then(&self, now: Instant) -> (World, u64) {
        let by = now.saturating_duration_since(self.world_at);
        let pace = self.world.ms_per_minute;
        let mut w = World { ms_per_minute: 0, ..self.world }.advanced(by);
        w.ms_per_minute = pace;
        if pace == 0 {
            return (w, 0);
        }
        let second = u64::from(pace) * 1000;
        let run = (by.as_micros() as u64).saturating_mul(60).saturating_add(self.world_rest);
        let t = (u64::from(w.day_seconds()) + run / second) % 86_400;
        (w.hour, w.minute, w.second) = ((t / 3600) as u8, (t / 60 % 60) as u8, (t % 60) as u8);
        (w, run % second)
    }

    fn world_for_zone(&self, zone: u32, mut w: World) -> World {
        if self.resource_no_wanted {
            w.wanted = Some(false);
            w.max_wanted = Some(0);
            return w;
        }
        match self.zone_wanted.get(&zone).copied() {
            Some(false) => {
                w.wanted = Some(false);
                w.max_wanted = Some(0);
            }
            Some(true) => {
                w.wanted = Some(true);
            }
            None if self.quiet_zones.contains(&zone) => {
                w.wanted = Some(false);
                w.max_wanted = Some(0);
            }
            None => {}
        }
        w
    }

    pub(super) fn wanted_enabled_in(&self, zone: u32) -> bool {
        let w = self.world_for_zone(zone, self.world_now());
        w.effective_wanted() && w.effective_max_wanted() > 0
    }

    /// Tells everyone `world`. Read and told under one lock, so that an older
    /// world never arrives after a newer one.
    fn tell_world(&self, world: World) {
        for p in self.peers.values() {
            let _ = p.tx.send(ServerMsg::World {
                world: world_for_peer(self.world_for_zone(p.zone, world), p.mod_bits),
            });
        }
    }

    /// Changes the world at `now`; `None` if that changed nothing.
    fn change_world(&mut self, now: Instant, change: impl FnOnce(&mut World)) -> Option<World> {
        let (before, rest) = self.world_then(now);
        let mut w = before;
        change(&mut w);
        if w == before {
            return None;
        }
        let clock = |w: &World| (w.hour, w.minute, w.second, w.ms_per_minute);
        self.world_rest = if clock(&w) == clock(&before) { rest } else { 0 };
        (self.world, self.world_at) = (w, now);
        Some(w)
    }

    /// Who owns `e`, and where it last was (if known).
    fn entity(&self, e: EntityRef) -> Option<(u32, Option<[f32; 3]>)> {
        match e {
            EntityRef::Player(id) => self.peers.get(&id).map(|p| (id, p.pos)),
            EntityRef::Object(id) => self.objects.get(&id).map(|o| (o.owner, Some(o.pos))),
        }
    }

    fn zone_of(&self, id: u32) -> u32 {
        if id == 0 { return self.road_zone(); }
        self.peers.get(&id).map_or(0, |p| p.zone)
    }

    /// The objects player `id` owns, in id order.
    fn owned(&self, id: u32) -> impl Iterator<Item = &NetObject> {
        self.objects.linked(id).into_iter().filter_map(|o| self.objects.get(&o))
    }

    /// The players whose last admitted seat is in `car`, in id order.
    fn riders(&self, car: u32) -> impl Iterator<Item = (u32, &Peer)> {
        self.peers.linked(car).into_iter().filter_map(|id| Some((id, self.peers.get(&id)?)))
    }

    /// Tells everyone in `zone` but `except` (0: all of them). An object goes
    /// by the rules of [`interest`].
    fn tell_zone(&self, zone: u32, except: u32, msg: &ServerMsg) {
        match msg {
            ServerMsg::Object { object } => return self.tell_object(zone, except, msg, object),
            ServerMsg::Removed { object } => return self.tell_removed(zone, except, msg, *object),
            _ => {}
        }
        let mut once = reliable::Once::new(msg);
        for (id, p) in &self.peers {
            if p.zone == zone && *id != except {
                once.send(&p.tx);
            }
        }
    }

    /// Each player's round trip to the server, as the connection measures
    /// it, to each game that reads them ([`crate::world::RTTS_READY`]): the
    /// players of its zone and itself. `only`: to that player alone.
    fn tell_rtts(&self, only: Option<u32>) {
        if !self.peers.values().any(|p| p.takes_rtts) { return; }
        // Read each connection once per snapshot, not once per observer.
        let snapshot: Vec<_> = self.peers.iter().map(|(&id, p)| {
            (id, p.zone, p.announced, p.conn.rtt().as_micros().min(u32::MAX.into()) as u32)
        }).collect();
        for (id, p) in &self.peers {
            if !p.takes_rtts || only.is_some_and(|o| o != *id) {
                continue;
            }
            let us = snapshot.iter()
                .filter(|&&(other, zone, announced, _)| zone == p.zone && (announced || other == *id))
                .map(|&(other, _, _, us)| (other, us))
                .collect();
            let _ = p.tx.send(ServerMsg::Rtts { us });
        }
    }

    /// Whether player `id` is out of everyone's sight: they spectate someone.
    fn hidden(&self, id: u32) -> bool {
        self.peers.get(&id).is_some_and(|p| p.watching.is_some())
    }

    /// Tells the others in player `id`'s zone `msg` about them, unless they
    /// are out of sight.
    fn tell_about(&self, id: u32, msg: &ServerMsg) {
        if !self.hidden(id) {
            self.tell_zone(self.zone_of(id), id, msg);
        }
    }

    /// Shows player `id` to the others in their zone, as if they had just
    /// come there: who they are, what they wear and carry.
    fn show_to_zone(&self, id: u32) {
        let Some(me) = self.peers.get(&id) else { return };
        for (_, p) in self.peers.iter().filter(|(other, p)| **other != id && p.zone == me.zone) {
            let _ = p.tx.send(ServerMsg::Joined { player: me.info.clone() });
            if p.receives_looks && let Some((mine, variants)) = &me.look {
                let _ = p.tx.send(look_for(p.made_looks, id, mine, variants));
            }
            if carries(p.mod_bits) && let Some(mine) = &me.carried {
                let _ = p.tx.send(ServerMsg::Carried { from: id, weapons: mine.clone() });
            }
        }
    }

    /// Player `id` spectates `target`, or no one (`None`). Out of sight, the
    /// others' games are told they left, as when they go to another zone;
    /// back, that they came. False, and nothing changed, for a player who is
    /// not in, a target who is not in or is themselves.
    fn set_watching(&mut self, id: u32, target: Option<u32>) -> bool {
        if target.is_some_and(|t| t == id || !self.peers.get(&t).is_some_and(|p| p.announced)) {
            return false;
        }
        let Some(me) = self.peers.get_mut(&id).filter(|p| p.announced) else { return false };
        if target.is_some() && !self.watchers.contains(&id) { self.watchers.push(id); }
        let (was, zone) = (std::mem::replace(&mut me.watching, target), me.zone);
        match (was, target) {
            (None, Some(_)) => {
                self.end_gesture(id);
                self.retire_things(id);
                self.tell_zone(zone, id, &ServerMsg::Left { id });
            }
            (Some(_), None) => self.show_to_zone(id),
            _ => {}
        }
        true
    }

    /// `id` is going from `zone`: each of its objects goes to the player
    /// there nearest it, or away. An NPC goes on only in a game near it
    /// (whose clone becomes the real one).
    fn give_up(&mut self, id: u32, zone: u32) -> (Vec<NetObject>, Vec<u32>) {
        // World cars first (atomic with their bound crew), then unmounted world peds.
        let mut handed = self.give_up_world_cars(id, zone);
        handed.extend(self.give_up_world_peds(id, zone));
        let mine: Vec<u32> = self.owned(id).map(|o| o.id).collect();
        let mut removed = Vec::new();
        for oid in mine {
            // A driven car goes where its driver goes, below.
            if !self.objects.contains_key(&oid) || self.traffic.driver_of(oid).is_some() { continue; }
            // There is no safe position to hand over until the first owner reports one.
            if self.objects[&oid].auto_place || (self.objects[&oid].street.is_some() && !self.object_relays.contains_key(&oid)) { self.remove_object(oid); removed.push(oid); continue; }
            let at = self.objects[&oid].pos;
            let driving = self.object_relays.get(&oid).and_then(|r| r.said).is_some_and(said_driving);
            let reach = match &self.objects[&oid] {
                o if o.kind == ObjectKind::Ped => npc_reach(driving).1,
                o if o.is_train() => npc_reach(true).1,
                o if ambient(o) => HANDOVER_NEAR,
                _ => f32::INFINITY,
            };
            match self.nearest_unblocked(oid, at, id, zone, self.objects[&oid].street.is_some())
                // One whose place is not known yet may be anywhere: what is kept
                // near someone waits for them to say (`leave_aside`).
                .filter(|n| self.peers[n].pos.map_or(reach == f32::INFINITY, |p| dist(p, at) <= reach)) {
                Some(n) => {
                    let o = self.objects.get_mut(&oid).expect("object");
                    o.assign_owner(n);
                    handed.push(o.clone());
                    let kind = o.kind;
                    bump(&mut self.object_window.transferred, kind);
                    handed.extend(self.traffic_follows(oid));
                }
                None => {
                    if let Some(car) = self.traffic.car_of(oid) && let Some(o) = self.remove_object(car) {
                        bump(&mut self.object_window.removed, o.kind);
                        removed.push(car);
                    }
                    let kind = self.objects[&oid].kind;
                    // A car is kept a while, for one just coming or coming back.
                    if !self.leave_aside(oid, zone) { self.remove_object(oid); }
                    bump(&mut self.object_window.removed, kind);
                    removed.push(oid);
                }
            }
        }
        (handed, removed)
    }

    /// Moves player `id` to `zone`; false if they are not in. The lines for
    /// the cars taken away with them go into `taken`, for the log.
    fn set_zone(&mut self, id: u32, zone: u32, taken: &mut Vec<String>) -> bool {
        let Some(me) = self.peers.get(&id) else { return false };
        if !me.announced { return false; }
        // One who spectates goes unseen, from the old zone and into the new.
        let seen = me.watching.is_none();
        let (old, info, tx, look, receives_looks, mod_bits, carried, made_looks) =
            (me.zone, me.info.clone(), me.tx.clone(), me.look.clone(), me.receives_looks, me.mod_bits, me.carried.clone(), me.made_looks);
        if old == zone {
            return true;
        }
        let Some(next_view) = me.mod_view.checked_add(1) else {
            return false;
        };
        self.end_gesture(id);
        self.retire_things(id);
        self.reset_peer_world_sync(id);
        if let Some(view)=self.peers.get_mut(&id).and_then(|p|p.things.as_mut()) {
            for (id,rev) in std::mem::take(view) { let _=tx.send(ServerMsg::ThingGone{id,rev}); }
        }
        // What was seen there goes from their game, and they from the others'.
        let was_seen = self.forget_objects(id, old);
        taken.extend(self.release_cars((id, self.peers[&id].conn.stable_id()), old));
        let (handed, removed) = self.give_up(id, old);
        for object in was_seen {
            let _ = tx.send(ServerMsg::Removed { object });
        }
        for (other, p) in self.peers.iter().filter(|(other, p)| **other != id && p.zone == old) {
            if seen { let _ = p.tx.send(ServerMsg::Left { id }); }
            if p.announced && p.watching.is_none() { let _ = tx.send(ServerMsg::Left { id: *other }); }
        }
        for object in handed {
            self.tell_zone(old, id, &ServerMsg::Object { object });
        }
        for object in removed {
            self.tell_zone(old, id, &ServerMsg::Removed { object });
        }
        let base_world = self.world_now();
        // Compared without the light clock, which is another one each millisecond.
        let old_world = known_world(self.world_for_zone(old, base_world), mod_bits);
        let new_world = known_world(self.world_for_zone(zone, base_world), mod_bits);
        let mut clear_wanted = false;
        let mut wanted_change = None;
        if let Some(p) = self.peers.get_mut(&id) {
            p.mod_view=next_view;
            p.alive=false;
            p.zone = zone;
            // The viewing point was a place in the zone they left; they go on spectating without one.
            if let Some((_, at)) = &mut p.spectator { *at = None; }
            p.mobility.reset();
            p.raw_pose=None;
            p.driver_hold=None;
            p.wheel_from=None;
            p.clear_shared_seat();
            p.population = None;
            p.population_source = None;
            p.population_adjacent.clear();
            let enabled = new_world.effective_wanted();
            let max_wanted = new_world.effective_max_wanted();
            let had_wanted = p.wanted_level > 0;
            wanted_change = p.clamp_wanted_policy(enabled, max_wanted);
            if !enabled || max_wanted == 0 {
                clear_wanted = mod_bits & crate::world::WANTED != 0
                    && (had_wanted || old_world.effective_max_wanted() > 0);
            }
        }
        if let Some((level, previous)) = wanted_change {
            self.queue_wanted_changed(info.clone(), level, previous);
        }
        if new_world != old_world {
            let _ = tx.send(ServerMsg::World { world: stamped(new_world) });
        }
        if clear_wanted {
            let _ = tx.send(ServerMsg::WantedClear);
        }
        for (other, p) in self.peers.iter().filter(|(other, p)| **other != id && p.zone == zone) {
            let shown = p.watching.is_none();
            if seen { let _ = p.tx.send(ServerMsg::Joined { player: info.clone() }); }
            if p.announced && shown { let _ = tx.send(ServerMsg::Joined { player: p.info.clone() }); }
            // Receiving another outfit does not require publishing your own.
            if seen && p.receives_looks && let Some((mine, variants)) = &look {
                let _ = p.tx.send(look_for(p.made_looks, id, mine, variants));
            }
            if shown && receives_looks && let Some((theirs, variants)) = &p.look {
                let _ = tx.send(look_for(made_looks, *other, theirs, variants));
            }
            if seen && carries(p.mod_bits) && let Some(mine) = &carried {
                let _ = p.tx.send(ServerMsg::Carried { from: id, weapons: mine.clone() });
            }
            if shown && carries(mod_bits) && let Some(theirs) = &p.carried {
                let _ = tx.send(ServerMsg::Carried { from: *other, weapons: theirs.clone() });
            }
        }
        for o in self.first_objects(id, zone, None).into_iter().filter(|o| o.owner != id) {
            let _ = tx.send(ServerMsg::Object { object: o.clone() });
        }
        self.sync_things();
        true
    }

    /// Puts in order what is near each player whose order is old.
    fn rank_feeds(&mut self, now: Instant) {
        let stale: Vec<(u32, u32, [f32; 3])> = self.peers.iter()
            .filter(|(_, p)| p.feed.stale(now))
            .filter_map(|(&id, p)| Some((id, p.zone, p.viewpoint()?)))
            .collect();
        let peers = self.peers.len();
        if !self.watchers.is_empty() && !stale.is_empty() {
            let peers = &self.peers;
            self.watchers.retain(|id| peers.get(id).is_some_and(|p| p.watching.is_some()));
        }
        for (id, zone, at) in stale {
            // One who spectates sends nothing to anyone: no place in a feed.
            let players = self.players_near(id, zone, at);
            let mut saving = 0;
            let mut compatible = true;
            for p in players.iter().filter_map(|(other, _)| self.peers.get(other)) {
                saving += usize::from(p.saving);
                compatible &= p.state_groups && p.state_form == Form::Short;
            }
            let objects = self.objects_near(id, zone, at);
            if let Some(p) = self.peers.get_still(&id) {
                // Sample once per ranking, never once per relayed position.
                p.crowded = players.len() >= 128;
                let stats = p.crowded.then(|| p.conn.stats());
                let dense = players.len() >= DENSE_GROUP;
                if dense && let Some(s) = &stats {
                    self.surge.observe(now, !p.packed_crowd, s.path.rtt.saturating_sub(s.path.min_rtt));
                }
                if p.packed_crowd != dense {
                    p.out.dense(dense);
                    p.out.group_players(dense && p.state_groups && p.state_form == Form::Short);
                }
                // A mixed audience stays at the old cadence. Clear the
                // measurement when leaving a crowd, even if joining again
                // immediately afterwards.
                p.extra_turn = dense && compatible && saving * 4 >= players.len() * 3;
                if dense || p.packed_crowd {
                    p.saving = p.out.motion_savings() && dense;
                }
                p.packed_crowd = dense;
                if let Some(s) = &stats && s.path.sent_packets >= 40 {
                    self.pressure.observe(now, peers, s.path.rtt.saturating_sub(s.path.min_rtt));
                }
                p.feed.observe_path(now, stats);
                p.feed.rank(now, players, objects);
            }
        }
    }

    /// Who gets a body pose, come now, of `thing` at `at` (player `but`, or a
    /// ped they run).
    /// `beat`: a still player's heartbeat ([`crate::idle`]), not thinned again.
    /// One who spectates player `but` gets each of theirs, however far.
    fn pose_audience(&mut self, thing: Thing, at: [f32; 3], but: u32, beat: bool, layout: Option<crate::packed_pose::Candidate<'_>>) -> Vec<(Outbox, PoseFormat)> {
        if thing == Thing::Player(but) && self.hidden(but) {
            return Vec::new();
        }
        let (zone, now) = (self.zone_of(but), Instant::now());
        self.rank_feeds(now);
        let near = self.audience_of(thing, at);
        for_peers(&mut self.peers, near, |id, p| {
                if id == but || p.zone != zone { return None; }
                let watched = thing == Thing::Player(but) && p.watching == Some(but);
                let d = p.viewpoint().map(|q| dist(q, at));
                if !watched && !p.feed.pose(thing, d, now, beat) { return None; }
                let format = if let Some(offers) = p.pose_offers.as_mut() {
                    match layout.map_or(PoseFormat::Packed, |key| offers.format(key)) {
                        PoseFormat::Template if p.axis_poses => PoseFormat::Axes,
                        form => form,
                    }
                } else if p.mod_bits & crate::world::COMPACT_POSE != 0 {
                    PoseFormat::Compact
                } else {
                    PoseFormat::Original
                };
                Some((p.out.clone(), format))
        })
    }

    /// Who gets a state, come now, of `thing` at `at` (player `but`, or an
    /// object they run): the others in their zone within [`RELEVANT`] (and
    /// those whose place isn't known yet), each as often as their feed has it.
    /// `changed`: it says more than a new place. `everyone`: however far.
    /// One who spectates player `but` gets every state of theirs, and of the
    /// car they run, however far.
    fn state_audience(&mut self, thing: Thing, at: [f32; 3], but: u32, changed: bool, everyone: bool) -> Vec<(Outbox, Form)> {
        let (zone, now) = (self.zone_of(but), Instant::now());
        self.rank_feeds(now);
        // A quiet zone is a script's own world (a race, an arena): no ambient
        // life, and few players in it. Its states go to all of them however
        // far - a race's racers are hundreds of metres apart, and one state a
        // second past RELEVANT had a plane step across the screen. Thinning by
        // distance is for crowds; a race allows 16.
        let quiet = but != 0 && self.quiet_zones.contains(&zone)
            && self.peers.values().filter(|p| p.zone == zone).take(QUIET_ALL + 1).count() <= QUIET_ALL;
        let (street, vehicle) = match thing {
            Thing::Object(id) => self.objects.get(&id).map_or((false, None), |o|
                (o.street.is_some(), (o.kind == ObjectKind::Vehicle).then_some(id))),
            Thing::Player(_) => (false, None),
        };
        let near = if quiet || everyone { None } else { self.audience_of(thing, at) };
        let interest = &self.interest;
        for_peers(&mut self.peers, near, |id, p| {
                if id == but || p.zone != zone || (street && p.street_session.is_none()) { return None; }
                // A car they ride in: all of it, always.
                let riding = subscribed_passenger(vehicle, p.seat_parent, p.passenger_at);
                let watched = p.watching == Some(but) && (thing == Thing::Player(but) || vehicle.is_some());
                let near = quiet || p.viewpoint().is_none_or(|q| dist(q, at) <= interest.range(id, thing));
                (riding || watched || everyone || (near && p.feed.state(thing, changed, now)))
                    .then(|| (p.out.clone(), p.state_form))
        })
    }

    /// Who gets a voice frame of player `id`. By proximity: those in its
    /// zone within its range who are by proximity too. On a route's channel:
    /// all in its zone who hear that channel, at any distance (or within its
    /// range, for those who hear it near). On a joined channel (voice:join):
    /// its other members in the zone, at any distance, and over a phone or a
    /// radio those in other zones too (NextM). Each hears at most
    /// [`VOICE_TALKERS`], the nearest. None for one who sends too fast, talks
    /// on no channel, or (by proximity) has not said where they are. `team`:
    /// said with the team talk key, so on their team channel or to no one.
    /// `key`: sent with a Radio key held, which opens the joined channels
    /// they are on by radio too.
    /// Each listener also gets how they hear it ([`heard_over`]) when their game takes
    /// [`crate::world::VOICE_EFFECTS`].
    fn listeners(&mut self, id: u32, connection: usize, team: bool, key: Option<VoiceKey>, now: Instant) -> Vec<(quinn::Connection, Outbox, VoiceForm, Option<crate::proto::VoiceEffect>)> {
        let Some(policy) = self.voice_policy else { return Vec::new() };
        // One who spectates is heard by nobody, nor one staff muted. A
        // replaced connection cannot publish voice under the ID's current one.
        let Some(talker) = self.peers.get_still(&id)
            .filter(|p| p.conn.stable_id() == connection && p.watching.is_none() && !p.voice_silenced)
        else { return Vec::new() };
        let (since, count) = match talker.voice_sent {
            Some((since, count)) if now.duration_since(since).as_secs() < 1 => (since, count + 1),
            _ => (now, 1),
        };
        talker.voice_sent = Some((since, count));
        // Over the limit: dropped before it counts as their latest frame, so
        // `voice_audience` still names who heard the last one sent on.
        if count > VOICE_PER_SECOND {
            return Vec::new();
        }
        // A route with a team channel uses the existing, negotiated Radio key.
        // A stale key press after leaving a team must never reach ordinary talk.
        let routed_radio = key == Some(VoiceKey::Radio) && talker.voice_route.is_some();
        if routed_radio && talker.mod_bits & crate::world::RADIO_VOICE == 0 {
            return Vec::new();
        }
        let team = team || routed_radio;
        talker.last_voice = Some((now, team));
        let (at, zone) = (talker.pos, talker.zone);
        let talk = match policy.routing(&talker.voice_route) {
            Routing::Channels(_, _, _, Some(channel)) if team => Talk::Channel(channel, policy.range(talker.voice_mode)),
            _ if team => return Vec::new(),
            Routing::Near => match (at, policy.range(talker.voice_mode)) {
                (Some(_), Some(range)) => Talk::Near(range),
                _ => return Vec::new(),
            },
            Routing::Channels(Some(channel), _, _, _) => Talk::Channel(channel, policy.range(talker.voice_mode)),
            Routing::Channels(None, _, _, _) => return Vec::new(),
        };
        // A Radio key counts only for a player who takes its frames and is on a channel with its word
        // (the client is told so, a moment late when a script changes it often): else it is dropped.
        if let Some(key) = key
            && !routed_radio
            && !radio_live(talker.mod_bits, &talker.voice_channels, key)
        {
            return Vec::new();
        }
        let channels = talker.voice_channels.clone();
        // By proximity alone only those near can hear it; a channel's members may be anywhere.
        let close = match (talk, at) {
            (Talk::Near(range), Some(at)) if channels.is_empty() => self.peers.near(at, range),
            _ => None,
        };
        for_peers(&mut self.peers, close, |other, p| {
            if other == id {
                return None;
            }
            // Another zone's players are strangers to its games. NextM: but a call and the radio
            // reach them, to games that are told which of the two a frame came over.
            let over = p.zone != zone;
            if over && (team
                || p.mod_bits & crate::world::VOICE_EFFECTS == 0
                || heard_over(&channels, &p.voice_channels, key).is_none())
            {
                return None;
            }
            let near = match (at, p.pos) {
                (Some(at), Some(q)) => Some(dist(q, at)).filter(|d| d.is_finite()),
                _ => None,
            };
            let routed = match (talk, policy.routing(&p.voice_route)) {
                _ if over => None,
                (Talk::Near(range), Routing::Near) => near.filter(|far| *far <= range),
                (Talk::Channel(channel, _), Routing::Channels(_, hears, _, _))
                    if hears.contains(&channel) =>
                {
                    Some(near.unwrap_or(f32::MAX))
                }
                (Talk::Channel(channel, Some(range)), Routing::Channels(_, _, close, _))
                    if close.contains(&channel) =>
                {
                    near.filter(|far| *far <= range)
                }
                _ => None,
            };
            // A channel they joined together (voice:join) carries the talk
            // key however far, whatever the routing, to a listener who has
            // said where they are; never the team key.
            let joined = !team && channel_carries(&channels, &p.voice_channels, key);
            let far = routed.or(near.filter(|_| joined))?;
            if !take_talker_slot(&mut p.voice_heard, id, far, now) { return None; }
            let effect = (joined && p.mod_bits & crate::world::VOICE_EFFECTS != 0)
                .then(|| heard_over(&channels, &p.voice_channels, key))
                .flatten();
            Some((p.conn.clone(), p.out.clone(), VoiceForm::of(p.voice_wideband, p.mod_bits), effect))
        })
    }

    /// Who gets a car radio datagram from player `id` for `target`: peers in
    /// the same zone within [`RELEVANT`] (or riding in that shared car). Also
    /// the shared car's [`NetObject::owner_epoch`] (0 for a player's car).
    fn radio_audience(
        &mut self,
        id: u32,
        conn_id: usize,
        target: EntityRef,
        now: Instant,
    ) -> Option<(EntityRef, u32, Vec<(quinn::Connection, Outbox)>)> {
        let sender = self.peers.get_still(&id)?;
        if sender.conn.stable_id() != conn_id {
            return None;
        }
        let (since, count) = match sender.radio_sent {
            Some((since, count)) if now.duration_since(since).as_secs() < 1 => (since, count + 1),
            _ => (now, 1),
        };
        sender.radio_sent = Some((since, count));
        if count > RADIO_PER_SECOND {
            return None;
        }
        let (zone, sender_pos, sender_driving) = (
            sender.zone,
            sender.pos,
            sender.car.is_some_and(|(_, driving, seat, _)| driving && seat == -1),
        );
        let (stamped, at, street, vehicle, epoch) = match target {
            EntityRef::Player(_) => {
                if !sender_driving {
                    return None;
                }
                (EntityRef::Player(id), sender_pos?, false, None, 0)
            }
            EntityRef::Object(oid) => {
                let o = self.objects.get(&oid)?;
                if o.kind != ObjectKind::Vehicle || o.owner != id {
                    return None;
                }
                (EntityRef::Object(oid), o.pos, o.street.is_some(), Some(oid), o.owner_epoch)
            }
        };
        // As far as the car's own states go.
        let thing = vehicle.map_or(Thing::Player(id), Thing::Object);
        let near = self.audience_of(thing, at);
        let interest = &self.interest;
        let out = for_peers(&mut self.peers, near, |other, p| {
            if other == id || p.zone != zone || (street && p.street_session.is_none()) { return None; }
            let riding = subscribed_passenger(vehicle, p.seat_parent, p.passenger_at);
            let near = p.viewpoint().is_none_or(|q| dist(q, at) <= interest.range(other, thing));
            (riding || near).then(|| (p.conn.clone(), p.out.clone()))
        });
        Some((stamped, epoch, out))
    }

    /// Tells each welcomed game that takes the server's station
    /// ([`crate::world::STATION_AUDIO`]) its name, or that there is none, when
    /// that is not what it was told last.
    fn tell_station(&mut self) {
        let name = self.station.name.clone();
        for p in self.peers.values_mut() {
            if !p.announced || p.mod_bits & crate::world::STATION_AUDIO == 0 {
                continue;
            }
            if let Some(arg) = crate::station::tell(&mut p.station_told, &name) {
                let _ = p.tx.send(ServerMsg::Event { name: crate::station::STATION_EVENT.to_owned(), args: vec![arg] });
            }
        }
    }

    /// Who hears the server's station now ([`crate::station::audience`]),
    /// worked out again once in [`crate::station::AUDIENCE_EVERY`].
    fn station_audience(&mut self, now: Instant) -> Vec<(quinn::Connection, Outbox)> {
        if self.station.name.is_none() {
            self.station_audience = None;
            return Vec::new();
        }
        if let Some((at, list)) = &self.station_audience
            && now.saturating_duration_since(*at) < crate::station::AUDIENCE_EVERY
        {
            return list.clone();
        }
        let cars: Vec<crate::station::Playing> = self.station.cars(now).into_iter().filter_map(|car| match car {
            EntityRef::Player(driver) => {
                let p = self.peers.get(&driver)?;
                let pos = crate::station::own_car_at(p.pos, p.car, now)?;
                Some(crate::station::Playing { zone: p.zone, pos, object: None })
            }
            EntityRef::Object(oid) => {
                let o = self.objects.get(&oid).filter(|o| o.kind == ObjectKind::Vehicle)?;
                Some(crate::station::Playing { zone: self.zone_of(o.owner), pos: o.pos, object: Some(oid) })
            }
        }).collect();
        let ears: Vec<crate::station::Ear> = self.peers.iter().map(|(&id, p)| crate::station::Ear {
            id,
            zone: p.zone,
            pos: p.pos,
            riding: p.seat_parent,
            takes: p.announced && p.mod_bits & crate::world::STATION_AUDIO != 0,
        }).collect();
        let list: Vec<(quinn::Connection, Outbox)> = crate::station::audience(&cars, &ears)
            .into_iter()
            .filter_map(|id| self.peers.get(&id).map(|p| (p.conn.clone(), p.out.clone())))
            .collect();
        self.station_audience = Some((now, list.clone()));
        list
    }

    /// Who gets player `id`'s state: the [`Self::state_audience`], and once in
    /// [`FAR_EVERY`] everyone in the zone. `beat`: a still player's heartbeat
    /// ([`crate::idle`]), which the feeds do not thin again.
    /// Nobody, for one who spectates.
    fn hearing(&mut self, state: &PlayerState, id: u32, beat: bool) -> Vec<(Outbox, Form)> {
        let large = self.peers.len() >= DENSE_GROUP;
        let far_every = far_every(self.peers.len());
        let Some(p) = self.peers.get_mut(&id).filter(|p| p.watching.is_none()) else { return Vec::new() };
        let everyone = p.far_sent.is_none_or(|t| t.elapsed() >= far_every);
        if everyone {
            // Cold joins often enter motion together. Spread the next zone-wide
            // refresh over the first turn, never delaying a first update.
            let now = Instant::now();
            let phase = if large && p.far_sent.is_none() {
                far_every.mul_f64(f64::from(id.wrapping_mul(137) % 951) / 1000.0)
            } else { Duration::ZERO };
            p.far_sent = Some(now.checked_sub(phase).unwrap_or(now));
            p.mobility.broadcast(state.seq);
        }
        let says = Some(said(state));
        let changed = std::mem::replace(&mut p.said, says) != says;
        // Keep the authoritative state above. When most links have stalled,
        // skip redundant fan-out before ranking and cloning a crowd of
        // outboxes. A spectator still gets every state of their subject.
        let now = Instant::now();
        let urgent = everyone || changed || beat;
        let riding = state.flags & crate::proto::flags::IN_VEHICLE != 0;
        if self.surge.defer(
            now, p.relayed, large && p.packed_crowd, urgent || riding,
            state.speed, p.far_sent, self.pressure.severe(now), p.extra_turn,
        )
            || self.pressure.defer(now, p.relayed, p.crowded, urgent)
        {
            if self.watchers.is_empty() {
                return Vec::new();
            }
            let zone = p.zone;
            return self.peers.values()
                .filter(|peer| peer.zone == zone && peer.watching == Some(id))
                .map(|peer| (peer.out.clone(), peer.state_form))
                .collect();
        }
        p.relayed = Some(now);
        self.state_audience(Thing::Player(id), state.pos, id, changed || beat, everyone)
    }

    /// The player in `zone` nearest `at` other than `but`: the one with a
    /// known place nearest, else any.
    /// Whether `peer` culled `object` within [`CULL_BLOCK`].
    fn cull_blocked(&self, object: u32, peer: u32) -> bool {
        let now = Instant::now();
        self.cull_blocks.get(&object).is_some_and(|b| b.iter().any(|(p, until)| *p == peer && *until > now))
    }
    /// [`Self::nearest_for`], leaving out the games that culled `object` lately.
    fn nearest_unblocked(&self, object: u32, at: [f32; 3], but: u32, zone: u32, street: bool) -> Option<u32> {
        // NextM: a train only to a game that knows trains.
        let train = self.objects.get(&object).is_some_and(|o| o.is_train());
        self.nearest(at, |id, p| id != but && p.zone == zone && p.watching.is_none() && p.spectator.is_none()
            && (!train || p.out.takes_traffic()) && !p.line.silent(Instant::now()) && (!street || p.street_session.is_some()) && !self.cull_blocked(object, id))
    }
    /// The player nearest `at` of those that `fit`, by their own place; one
    /// without a place only when there is no other.
    fn nearest(&self, at: [f32; 3], fit: impl Fn(u32, &Peer) -> bool) -> Option<u32> {
        let mut best: Option<(u32, f32)> = None;
        let mut try_one = |id: u32, p: &Peer| {
            if !fit(id, p) { return; }
            let d = p.pos.map_or(f32::MAX, |q| dist(q, at));
            if best.is_none_or(|(_, bd)| d < bd) { best = Some((id, d)); }
        };
        if let Some(ids) = self.peers.near(at, RELEVANT) {
            for id in ids {
                if let Some(p) = self.peers.get(&id) { try_one(id, p); }
            }
            if let Some((id, d)) = best && d <= RELEVANT { return Some(id); }
            best = None;
        }
        for (&id, p) in &self.peers {
            if !fit(id, p) { continue; }
            let d = p.pos.map_or(f32::MAX, |q| dist(q, at));
            if best.is_none_or(|(_, bd)| d < bd) { best = Some((id, d)); }
        }
        best.map(|(id, _)| id)
    }
    /// Who keeps NPC `object` when its owner `culler`'s game culled it: a
    /// player in the same zone within [`PED_HANDOVER`], not one that culled it
    /// in the last [`CULL_BLOCK`] (two games would pass it back and forth).
    /// Honor the current street assignment. Outside its coverage or before
    /// an election, prefer the lowest id within [`CULL_FILL`], then the nearest.
    fn heir_for_cull(&mut self, object: u32, culler: u32) -> Option<u32> {
        let o = self.objects.get(&object)?;
        if o.kind != ObjectKind::Ped || o.street.is_some() || o.auto_place { return None; }
        let (at, zone, now) = (o.pos, self.zone_of(culler), Instant::now());
        let blocked = self.cull_blocks.entry(object).or_default();
        blocked.retain(|(_, until)| *until > now);
        let blocked: Vec<u32> = blocked.iter().map(|(p, _)| *p).collect();
        // A follower would keep the old copy while the source fills the same
        // spot again. Only another street's active source can keep this ID.
        if let Some(source) = self.peers.get(&culler).filter(|p| p.population_source.is_some())
            .and_then(|p| population::source_at(&self.peers, p, at))
        {
            return (source != culler && !blocked.contains(&source)
                && self.owned(source).filter(|o| o.kind == ObjectKind::Ped).count() < MAX_PEDS_EACH)
                .then_some(source);
        }
        let near: Vec<(u32, f32)> = self.peers.iter()
            .filter(|(id, p)| **id != culler && p.zone == zone && p.announced && p.watching.is_none() && p.spectator.is_none() && !p.line.silent(now) && !blocked.contains(id))
            .filter_map(|(id, p)| p.pos.map(|q| (*id, dist(q, at))))
            .filter(|(_, d)| *d <= PED_HANDOVER)
            .collect();
        heir_of(&near)
    }

    /// With `held`, only a player whose game makes fewer than [`world_cars::MOST_HELD`].
    fn nearest_for(&self, at: [f32; 3], but: u32, zone: u32, street:bool, held: Option<&BTreeMap<u32, usize>>) -> Option<u32> {
        self.nearest(at, |id, p| id != but && p.zone == zone && p.watching.is_none() && p.spectator.is_none()
            && !p.line.silent(Instant::now()) && (!street || p.street_session.is_some()) && held.is_none_or(|h| world_cars::has_room(h, id)))
    }
}

/// `f` of the peers `ids` names, or of all of them, in id order. It may
/// change what was sent to them and when, not where they are.
fn for_peers<T>(peers: &mut table::Table<Peer>, ids: Option<Vec<u32>>, mut f: impl FnMut(u32, &mut Peer) -> Option<T>) -> Vec<T> {
    match ids {
        Some(ids) => ids.into_iter().filter_map(|id| f(id, peers.get_still(&id)?)).collect(),
        None => peers.iter_still().filter_map(|(&id, p)| f(id, p)).collect(),
    }
}

/// An admitted, live occupant follows only its own car outside the normal
/// world radius. A brief position discontinuity must not drop its next frame.
fn subscribed_passenger(vehicle: Option<u32>, parent: Option<u32>, reported_at: Option<Instant>) -> bool {
    vehicle.is_some() && vehicle == parent
        && reported_at.is_some_and(|at| at.elapsed() < Duration::from_secs(2))
}

// A nearby peer may have put its replica into the driver seat locally. That
// must not displace the current network owner while it is actually driving.
// Only while their latest state still has them at a wheel: an owner who left
// it (on foot, a passenger, another car) holds it no more (crate::take::owner_holds).
fn owner_driving(h: &Hub, o: &NetObject) -> bool {
    o.kind == ObjectKind::Vehicle && h.peers.get(&o.owner).is_some_and(|p| crate::take::owner_holds(
        p.driver_hold.map(|(id, at)| (id, at.elapsed())), o.id, p.car.map(|(model, _, seat, _)| (model, seat)), o.model))
}

/// A shared object as server resources see it.
fn object_view(h: &Hub, o: &NetObject) -> ObjectView {
    let relay = h.object_relays.get(&o.id);
    let fresh = |t: Option<Instant>| t.is_some_and(|t| t.elapsed() < Duration::from_secs(2));
    let seats: Vec<(u32, i8)> = h.riders(o.id).filter(|(_, p)| fresh(p.driver_at) || fresh(p.passenger_at)).map(|(id, p)| (id, p.seat)).collect();
    let seated = seats.len() as u32;
    let at_wheel = owner_at_wheel(h, o)
        && !h.peers.get(&o.owner).is_some_and(|p| p.seat_parent == Some(o.id));
    ObjectView {
        id: o.id,
        owner: o.owner,
        first_owner: h.first_owners.get(&o.id).copied().unwrap_or(o.owner),
        zone: h.zone_of(o.owner),
        kind: o.kind,
        model: o.model,
        pos: o.pos,
        heading: if o.heading.is_finite() { o.heading.rem_euclid(360.) } else { 0. },
        world: h.is_world_car(o.id),
        seats,
        ambient: ambient(o),
        parked: o.kind == ObjectKind::Vehicle && o.tag & PARKED_TAG != 0 && !o.is_moving_street(),
        driving: o.kind == ObjectKind::Ped && relay.and_then(|r| r.said).is_some_and(said_driving),
        riders: seated + u32::from(at_wheel),
        quiet: relay.and_then(|r| r.updated).map(|t| t.elapsed().as_secs_f32()),
        fuel: h.car_fuel.get(&o.id).copied(),
    }
}

/// Whether a car's owner sits at its wheel by their last state (2 s or
/// newer), driving or not yet: seated there, engine off, or the driving flag
/// not come yet. The near tie of #391: a pilot sat down, and a second player
/// boarding a second later took the helicopter, as the pilot's "driving" had
/// not reached the server. The owner keeps a car they sit at the wheel of; a
/// friend still drives the owner's car while the owner rides as a passenger.
fn owner_at_wheel(h: &Hub, o: &NetObject) -> bool {
    o.kind == ObjectKind::Vehicle && h.peers.get(&o.owner).is_some_and(|p| at_wheel(
        p.seat_parent == Some(o.id), p.seat, p.raw_pose.map(|(at, t)| (at, t.elapsed())),
        p.car.map(|(model, _, seat, t)| (model, seat, t.elapsed())), o.model, o.pos))
}

/// [`owner_at_wheel`] from the owner's last state: in this very car (its
/// seat link) at seat -1, or, where the link isn't settled yet, in a car of
/// this model at seat -1 within a few metres of it.
fn at_wheel(linked: bool, seat: i8, pose: Option<([f32; 3], Duration)>, car: Option<(u64, i8, Duration)>,
            model: u64, at: [f32; 3]) -> bool {
    let fresh = |t: Duration| t < Duration::from_secs(2);
    let Some((pos, _)) = pose.filter(|(_, t)| fresh(*t)) else { return false };
    (linked && seat == -1)
        || car.is_some_and(|(m, s, t)| m == model && s == -1 && fresh(t) && dist(pos, at) <= 6.0)
}

#[test]
fn a_take_is_refused_while_the_owner_sits_at_the_wheel() {
    let s = Duration::from_secs;
    let here = Some(([0.0; 3], s(0)));
    // Seated as the pilot, driving or not.
    assert!(at_wheel(true, -1, here, None, 7, [1.0, 0.0, 0.0]));
    // Seated, the link not settled: the same model, right there.
    assert!(at_wheel(false, 0, here, Some((7, -1, s(0))), 7, [3.0, 0.0, 0.0]));
    // A passenger owner lets a friend drive.
    assert!(!at_wheel(true, 0, here, Some((7, 0, s(0))), 7, [1.0, 0.0, 0.0]));
    // Got out, or not heard from: the car may go.
    assert!(!at_wheel(false, crate::proto::NO_SEAT, here, None, 7, [1.0, 0.0, 0.0]));
    assert!(!at_wheel(true, -1, Some(([0.0; 3], s(2))), None, 7, [1.0, 0.0, 0.0]));
    // Another car of the same model elsewhere.
    assert!(!at_wheel(false, -1, here, Some((7, -1, s(0))), 7, [30.0, 0.0, 0.0]));
    assert!(!at_wheel(false, -1, here, Some((8, -1, s(0))), 7, [1.0, 0.0, 0.0]));
}

// A parked tag describes creation, not current occupancy. A fresh exact
// seat receipt must beat ambient retirement (including cross-channel races).
fn occupied_parked(h: &Hub, o: &NetObject) -> bool {
    o.kind == ObjectKind::Vehicle && o.tag & PARKED_TAG != 0 && h.riders(o.id).any(|(_, p)|
        h.zone_of(o.owner) == p.zone
            && p.driver_at.into_iter().chain(p.passenger_at).any(|t| t.elapsed() < Duration::from_secs(2)))
}

/// The most trains one game runs for the others.
const MAX_TRAINS_EACH: usize = 6;

fn share_class(kind: ObjectKind, tag: u32) -> usize {
    if kind == ObjectKind::Ped { 0 } else if tag & PARKED_TAG == 0 { 1 } else if tag & crate::TRAFFIC_TAG != 0 { 3 } else if tag & crate::proto::TRAIN_TAG != 0 { 4 } else { 2 }
}

fn newer_share_tag(class: usize, last: Option<u32>, tag: u32) -> bool {
    let mask = match class { 2 => !PARKED_TAG, 3 => !(PARKED_TAG | crate::TRAFFIC_TAG), 4 => !(PARKED_TAG | crate::proto::TRAIN_TAG), _ => u32::MAX };
    let delta = last.map_or(1, |old| tag.wrapping_sub(old) & mask);
    delta != 0 && delta <= (mask >> 1)
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

// Bound the first pose before switching from the provisional seed to
// a coordinate that will be published reliably and used by late joiners.
fn initial_pose(seed: [f32; 3], model: u64, state: &PlayerState) -> bool {
    model == state.vehicle && state.heading.is_finite() && state.pos.iter().all(|v| v.is_finite())
        && dist(seed, state.pos) <= 320.
}

#[test]
fn first_relative_pose_is_the_requested_vehicle_near_its_seed() {
    let mut state = PlayerState { vehicle: 42, pos: [20., 8., 4.], ..PlayerState::default() };
    assert!(initial_pose([0.; 3], 42, &state));
    assert!(!initial_pose([0.; 3], 43, &state));
    state.heading = f32::NAN;
    assert!(!initial_pose([0.; 3], 42, &state));
    state.heading = 0.;
    for x in [f32::NAN, f32::INFINITY, 330.] {
        state.pos[0] = x;
        assert!(!initial_pose([0.; 3], 42, &state));
    }
}

type Shared = Arc<Mutex<Hub>>;
type Log = Arc<dyn Fn(String) + Send + Sync>;

fn hub(s: &Shared) -> std::sync::MutexGuard<'_, Hub> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

/// A started server: where it listens, its certificate's fingerprint, and
/// the task serving.
pub struct Server {
    pub addr: SocketAddr,
    pub fingerprint: String,
    pub task: tokio::task::JoinHandle<()>,
    hub: Shared,
    log: Log,
    host: crate::meet::Host,
    introducer: Option<crate::meet::Introducer>,
    stop: Arc<tokio::sync::Notify>,
    /// Held by the accept loop and by every connection being served.
    sessions: Arc<()>,
}

/// What players are told when the server stops or starts again. Their games
/// try to come back (they give up on "refused", "kicked" and "connected
/// again" only).
const STOPPED: &[u8] = b"the server stopped";

impl Server {
    /// Takes nobody in any more and closes every connection. Without it
    /// players only notice once their connection times out (15 s), and come
    /// back that much later after a restart. Returns once the scripts were
    /// told that each player left; false if that took more than 2 s.
    pub async fn goodbye(&mut self) -> bool {
        self.stop.notify_one();
        if tokio::time::timeout(Duration::from_secs(1), &mut self.task).await.is_err() {
            self.task.abort();
        }
        let by = Instant::now() + Duration::from_secs(1);
        while Arc::strong_count(&self.sessions) > 1 {
            if Instant::now() >= by {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        true
    }

    /// To be led to by an introducer ([`crate::meet::Host::sign_in`]).
    pub fn host(&self) -> crate::meet::Host {
        self.host.clone()
    }

    /// How many servers are signed in here, if this one introduces.
    pub fn introducing(&self) -> Option<usize> {
        self.introducer.as_ref().map(crate::meet::Introducer::hosts)
    }

    /// The players in now.
    pub fn players(&self) -> Vec<PlayerInfo> {
        hub(&self.hub).peers.values().filter(|p| p.announced).map(|p| p.info.clone()).collect()
    }

    /// Player `id`'s zone.
    pub fn zone(&self, id: u32) -> Option<u32> {
        hub(&self.hub).peers.get(&id).map(|p| p.zone)
    }

    /// `true`: no shared people; each game keeps its own.
    pub fn set_own_peds(&self, own: bool) {
        hub(&self.hub).own_peds = own;
    }

    /// Current server-side god mode anticheat mode (`Off`, `Log`, or `Kick`).
    pub fn anticheat(&self) -> AnticheatMode {
        self.handle().anticheat()
    }

    /// Sets server-side god mode anticheat mode and clears in-flight suspicion state.
    pub fn set_anticheat(&self, mode: AnticheatMode) {
        self.handle().set_anticheat(mode);
    }

    /// The world now, its clock run on.
    pub fn world(&self) -> World {
        hub(&self.hub).world_now()
    }

    /// [`Handle::set_world`].
    pub fn set_world(&self, change: impl FnOnce(&mut World)) -> World {
        self.handle().set_world(change)
    }

    pub fn objects(&self) -> Vec<NetObject> {
        hub(&self.hub).objects.values().cloned().collect()
    }

    /// What the server has sent since each player in came: UDP bytes,
    /// datagrams, and packets the way lost. For measuring.
    pub fn sent(&self) -> (u64, u64, u64) {
        hub(&self.hub).peers.values().map(|p| p.conn.stats()).fold((0, 0, 0), |(bytes, packets, lost), s|
            (bytes + s.udp_tx.bytes, packets + s.udp_tx.datagrams, lost + s.path.lost_packets))
    }

    /// Takes object `id` away from everyone.
    pub fn remove_object(&self, id: u32) -> bool {
        let gone = self.handle().remove_object(id);
        if gone {
            (self.log)(format!("object {id} removed"));
        }
        gone
    }
}

impl Server {
    /// A handle for the server's resources: it may outlive this borrow and
    /// go to another thread.
    pub fn handle(&self) -> Handle {
        Handle { hub: self.hub.clone(), log: self.log.clone() }
    }

    /// Who the server's resources are (once they are loaded).
    pub fn set_scripts(&self, scripts: Arc<dyn Scripts>) {
        hub(&self.hub).scripts = Some(scripts);
    }
}

/// Whom an event goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    All,
    Player(u32),
}

/// What the server's resources may do with the server.
#[derive(Clone)]
pub struct Handle {
    hub: Shared,
    log: Log,
}

fn close_kicked(c: &quinn::Connection, reason: &str) {
    c.close(3u32.into(), format!("kicked: {reason}").as_bytes());
}

fn ticket(actor: u64, target: u64) -> String {
    format!("{actor:016x}{target:016x}")
}

fn allowed(console: bool, admin: bool, protected: bool, selected: Option<&str>, current: &str) -> bool {
    (console || (admin && !protected)) && selected.is_none_or(|s| s == current)
}

#[test]
fn role_and_reconnect() {
    let old = ticket(1, 2);
    assert!(!allowed(false, false, false, None, &old));
    assert!(!allowed(false, true, true, None, &old));
    assert!(allowed(true, false, true, None, &old));
    assert!(allowed(false, true, false, Some(&old), &old));
    for new in [ticket(1, 3), ticket(4, 2)] {
        assert!(!allowed(false, true, false, Some(&old), &new));
    }
}

/// Somebody dead is in no area: they leave it, and come in anew after.
fn map_alive(s: &PlayerState) -> bool {
    s.health > 0 && s.flags & crate::proto::flags::DEAD == 0
}

#[test]
fn the_dead_are_in_no_area() {
    use crate::proto::flags::DEAD;
    let up = PlayerState { health: 100, ..PlayerState::default() };
    assert!(map_alive(&up));
    assert!(!map_alive(&PlayerState { health: 0, ..up }));
    assert!(!map_alive(&PlayerState { flags: up.flags | DEAD, ..up }));
}

#[derive(Clone,Copy,Debug)]
pub struct MapViewer {
    pub id:u32, pub session:u64, pub view:u64, pub zone:u32, pub bits:u32,
    pub pos:Option<[f32;3]>, pub driving:bool, pub walking:bool,
}
impl MapViewer {
    fn of(p:&Peer)->Self{
        let fresh=p.alive && p.raw_pose.is_some_and(|(_,at)|at.elapsed()<=std::time::Duration::from_secs(2));
        Self{id:p.info.id,session:p.session,view:p.mod_view,zone:p.zone,bits:p.mod_bits,
             pos:p.pos.filter(|pos|fresh && pos.iter().all(|v|v.abs()<=100000.)),
             driving:fresh && p.driver_at.is_some(),walking:fresh && p.on_foot}
    }
}
impl Handle {
    pub fn map_viewers(&self)->Vec<MapViewer>{
        hub(&self.hub).peers.values().filter(|p|p.announced && p.conn.close_reason().is_none()).map(MapViewer::of).collect()
    }
    pub fn map_viewer(&self,id:u32)->Option<MapViewer>{
        hub(&self.hub).peers.get(&id).filter(|p|p.announced && p.conn.close_reason().is_none()).map(MapViewer::of)
    }
    pub fn map_send(&self,to:MapViewer, records:Vec<crate::world::Place>)->bool{
        let mut h=hub(&self.hub);
        let Some(p)=h.peers.get_mut(&to.id) else{return false};
        if !p.announced || (p.session,p.mod_view,p.zone)!=(to.session,to.view,to.zone){return false}
        let Some(seq)=p.map_seq.checked_add(1) else{return false};
        let page=crate::world::Page{epoch:1,view:p.mod_view,seq,records};
        if !page.valid(p.mod_bits){return false}
        if p.tx.send(ServerMsg::ModPage{page}).is_err(){return false}
        p.map_seq=seq;
        true
    }

    pub fn current_command(&self, id: u32, session: u64) -> bool {
        hub(&self.hub).peers.get(&id).is_some_and(|p| p.session == session && p.announced && p.conn.close_reason().is_none())
    }

    /// Called with the admin read lock held. Check both peers under the admission lock.
    pub fn moderate(&self, src: u32, context: (Option<u64>, Instant), admins: &std::collections::HashSet<String>,
        action: &str, id: u32, reason: &str, selected: Option<&str>) -> String {
        let mut h = hub(&self.hub);
        let (session, queued) = context;
        let live = |p: &&Peer| p.admitted_at <= queued && p.announced && p.conn.close_reason().is_none();
        let actor = h.peers.get(&src).filter(live).filter(|p| Some(p.session) == session && !p.info.is_guest() && is_admin(admins, &p.info.key, p.fluxer.as_ref()));
        if src != 0 && actor.is_none() { return "Admin access required.".into() }
        if action == "whitelist" {
            let tx = actor.map(|p| p.tx.clone());
            let Hub { whitelist, peers, .. } = &mut *h;
            let online = peers.values().filter(|p| !p.info.is_guest() && p.conn.close_reason().is_none())
                .map(|p| (p.info.id, p.info.key.as_str(), p.info.name.as_str(), p.announced && p.admitted_at <= queued));
            let lines = match whitelist.command(reason, online) {
                Ok(change) => {
                    drop(h);
                    let saved = change.save();
                    let result = hub(&self.hub).whitelist.finish(saved);
                    (self.log)(format!("#{src}: {result}"));
                    vec![result]
                }
                Err(lines) => lines,
            };
            if let Some(tx) = tx {
                for text in lines { let _ = tx.send(ServerMsg::Notice { text }); }
                return String::new()
            }
            return lines.join("\n")
        }
        if action == "bans" {
            let lines = h.bans.list(id);
            if let Some(actor) = actor {
                for text in lines { let _ = actor.tx.send(ServerMsg::Notice { text }); }
                return String::new()
            }
            return lines.join("\n")
        }
        if action == "unban" {
            if !h.bans.remove(id) { return "No such ban.".into() }
            return self.save_bans(h, src, format!("Removed ban {id}."));
        }
        // A ban may start with its length (`30m`, `12h`, `7d`): it ends then.
        // With the length alone, the reason is the commands' usual one.
        let (length, reason) = match (action == "ban").then(|| bans::length(reason)).flatten() {
            Some((seconds, "")) => (Some(seconds), "Removed by an admin"),
            Some((seconds, rest)) => (Some(seconds), rest),
            None => (None, reason),
        };
        let ends = |n: u32| length.map(|s| format!(" (ban {n}, ends in {})", bans::spoken(s))).unwrap_or_else(|| format!(" (ban {n})"));
        // `ban fluxer:<id>` in the server window: an account, online or not.
        if action == "ban" && src == 0 && id == 0 {
            let Some(account) = selected
                .and_then(|s| s.strip_prefix("fluxer:"))
                .filter(|a| crate::fluxer::valid_id(a))
            else {
                return "Use ban fluxer:<id> [reason].".into();
            };
            let held = h.bans.holding("", Some(account));
            let Some(n) = held.or_else(|| {
                h.bans
                    .add_for(String::new(), Some(account.into()), "", "console", reason, length)
            }) else {
                return "Ban not added.".into();
            };
            for p in h
                .peers
                .values()
                .filter(|p| p.fluxer.as_ref().is_some_and(|a| a.id == account))
            {
                close_kicked(&p.conn, &format!("banned from this server. {reason}"));
            }
            if held.is_some() {
                drop(h);
                let result = format!("fluxer:{account} is already banned (ban {n}).");
                (self.log)(format!("#{src}: {result}"));
                return result;
            }
            return self.save_bans(h, src, format!("Banned fluxer:{account}{}.", ends(n)));
        }
        let serial = session.unwrap_or_default();
        if action == "list" {
            if let Some(actor) = actor {
                let rows: Vec<_> = h.peers.values().filter(live).filter(|p| !is_admin(admins, &p.info.key, p.fluxer.as_ref())).take(99)
                    .map(|p| serde_json::json!({"id":p.info.id,"name":p.info.name.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(40).collect::<String>(),
                        "ticket":ticket(serial, p.session)})).collect();
                let _ = actor.tx.send(ServerMsg::Event { name: "moderation:list".into(), args: vec![serde_json::json!(rows)] });
            }
            return String::new()
        }
        let Some(target) = h.peers.get(&id).filter(live) else { return "That player has left.".into() };
        if !allowed(src == 0, actor.is_some(), is_admin(admins, &target.info.key, target.fluxer.as_ref()), selected, &ticket(serial, target.session))
            || (action == "confirm" && selected.is_none()) || !matches!(action, "kick" | "confirm" | "ban") {
            return "An admin can only be removed from the server window. For anyone else, refresh the list and try again.".into()
        }
        if action == "ban" {
            if target.info.is_guest() { return "Guests have no verified key. Use kick instead.".into() }
            let by = actor.map_or_else(|| "console".into(), |p| format!("#{src} {}", p.info.name));
            let info = target.info.clone();
            let conn = target.conn.clone();
            // Their Fluxer account too, where it was proved: a new key
            // signed in with it is refused as well.
            let fluxer = target.fluxer.as_ref().map(|a| a.id.clone());
            // Another session of a banned account: that ban covers them.
            if let Some(n) = h.bans.holding(&info.key, fluxer.as_deref()) {
                close_kicked(&conn, &format!("banned from this server. {reason}"));
                drop(h);
                let result = format!("#{id} is already banned (ban {n}); disconnected.");
                (self.log)(format!("#{src}: {result}"));
                return result;
            }
            let Some(n) = h.bans.add_for(info.key, fluxer, &info.name, &by, reason, length) else {
                return "Ban not added.".into();
            };
            // Still "kicked: ..." first: that is what every build shows and
            // doesn't reconnect after.
            close_kicked(&conn, &format!("banned from this server{}. {reason}", length.map(|s| format!(" for {}", bans::spoken(s))).unwrap_or_default()));
            return self.save_bans(h, src, format!("Banned #{id}{}.", ends(n)));
        }
        close_kicked(&target.conn, reason);
        drop(h);
        (self.log)(format!("#{src} kicked #{id}"));
        format!("Kicked #{id}.")
    }

    fn save_bans(&self, h: std::sync::MutexGuard<'_, Hub>, src: u32, mut result: String) -> String {
        let snapshot = h.bans.clone();
        drop(h); // Disk I/O never holds the admission lock.
        if snapshot.save().is_err() {
            result.push_str(" Not saved: change lasts only until restart.");
        } else {
            hub(&self.hub).bans.dirty = false;
        }
        (self.log)(format!("#{src}: {result}"));
        result
    }

    /// A line in the server's log.
    pub fn say(&self, line: &str) {
        (self.log)(line.to_owned());
    }

    /// Puts the server's own radio station on the air under `name`, or takes
    /// it off (`None`). Every game that takes it is told within a second.
    pub fn set_station(&self, name: Option<String>) {
        let mut h = hub(&self.hub);
        h.station.name = name;
        h.station_audience = None;
        h.tell_station();
    }

    /// Whether anyone hears the server's station now: someone whose game
    /// takes it is in or near a car tuned to it.
    pub fn station_heard(&self) -> bool {
        !hub(&self.hub).station_audience(Instant::now()).is_empty()
    }

    /// Sends one frame of the station (one Opus packet, 48 kHz mono, 20 ms) to
    /// everyone who hears it; to how many.
    pub fn send_station_audio(&self, seq: u32, opus: &[u8]) -> usize {
        if !(1..=crate::proto::MAX_OPUS_VOICE).contains(&opus.len()) {
            return 0;
        }
        let audience = hub(&self.hub).station_audience(Instant::now());
        if audience.is_empty() {
            return 0;
        }
        let packet = bytes::Bytes::from(crate::proto::encode_station_audio(seq, opus));
        for (c, outbox) in &audience {
            outbox.direct(c, Lane::Voice, packet.clone());
        }
        audience.len()
    }

    /// Change voice policy and reset session modes on resource start/stop.
    pub fn set_voice_policy(&self, policy: Option<VoicePolicy>) {
        let mut h = hub(&self.hub);
        h.voice_policy = policy;
        for peer in h.peers.values_mut() {
            peer.voice_mode = 1;
            peer.voice_route = None;
            peer.voice_sent = None;
            peer.last_voice = None;
            peer.voice_heard.clear();
            peer.voice_channels.clear();
            peer.sync_radio(Instant::now());
        }
    }

    /// Puts player `id` on voice channel `channel`, whose members hear one
    /// another in a zone, however far apart, and whatever they say reaches
    /// it. Whether they are on it: false for no player, no voice policy, or
    /// [`VOICE_CHANNELS`] already.
    pub fn join_voice_channel(&self, id: u32, channel: u32) -> bool {
        self.join_voice_channel_as(id, channel, VoiceHow::Talk)
    }

    /// As [`Self::join_voice_channel`], and how: joining a channel they are on
    /// changes that. A player who is on a radio channel is told so.
    pub fn join_voice_channel_as(&self, id: u32, channel: u32, how: VoiceHow) -> bool {
        let mut h = hub(&self.hub);
        if h.voice_policy.is_none() { return false }
        let Some(peer) = h.peers.get_mut(&id) else { return false };
        if let Some(entry) = peer.voice_channels.iter_mut().find(|(c, _)| *c == channel) {
            entry.1 = how;
        } else if peer.voice_channels.len() >= VOICE_CHANNELS {
            return false;
        } else {
            peer.voice_channels.push((channel, how));
        }
        peer.sync_radio(Instant::now());
        true
    }

    /// Takes player `id` off voice channel `channel`. Whether they were on it.
    pub fn leave_voice_channel(&self, id: u32, channel: u32) -> bool {
        let mut h = hub(&self.hub);
        let Some(peer) = h.peers.get_mut(&id) else { return false };
        let before = peer.voice_channels.len();
        peer.voice_channels.retain(|(c, _)| *c != channel);
        peer.sync_radio(Instant::now());
        peer.voice_channels.len() != before
    }

    /// The peers selected for the latest voice frame and whether it was team talk.
    /// Local playback and mute settings stay private to the listener.
    pub fn voice_audience(&self, id: u32) -> (Vec<u32>, bool) {
        let h = hub(&self.hub);
        let Some(sender) = h.peers.get(&id) else { return (Vec::new(), false) };
        let Some((at, team)) = sender.last_voice else { return (Vec::new(), false) };
        if at.elapsed() > Duration::from_millis(500) {
            return (Vec::new(), false);
        }
        let ids = h.peers.iter().filter_map(|(&other, peer)| {
            peer.voice_heard.iter().any(|&(who, when, _)| {
                who == id && when == at
            }).then_some(other)
        }).collect();
        (ids, team)
    }

    /// Players may select a mode, never supply their own distance.
    pub fn set_voice_mode(&self, id: u32, mode: u8) -> Option<f32> {
        let mut h = hub(&self.hub);
        let range = h.voice_policy?.range(mode)?;
        h.peers.get_mut(&id)?.voice_mode = mode;
        Some(range)
    }

    /// Puts player `id` on voice channels, or (`None`) back on the server's
    /// default. False with no voice relay, no such player, or a route that
    /// hears more than [`MOST_HEARD_CHANNELS`].
    pub fn set_voice_route(&self, id: u32, route: Option<VoiceRoute>) -> bool {
        if route.as_ref().is_some_and(|r| r.hears.len() + r.near.len() > MOST_HEARD_CHANNELS) {
            return false;
        }
        let route = route.map(|mut r| {
            r.hears.sort_unstable();
            r.hears.dedup();
            // Heard everywhere is heard near too.
            r.near.retain(|c| !r.hears.contains(c));
            r.near.sort_unstable();
            r.near.dedup();
            r
        });
        let mut h = hub(&self.hub);
        if h.voice_policy.is_none() {
            return false;
        }
        let Some(peer) = h.peers.get_mut(&id) else { return false };
        if peer.voice_route != route {
            peer.voice_route = route;
            peer.sync_radio(Instant::now());
            peer.last_voice = None;
            peer.voice_heard.clear();
        }
        true
    }

    /// Mutes (`true`) player `id` for everyone, or lets them be heard again:
    /// the server passes on none of their voice, by distance, channel, team
    /// or radio, until it is lifted or they leave. False with no voice relay
    /// or no such player.
    pub fn set_voice_silenced(&self, id: u32, silenced: bool) -> bool {
        let mut h = hub(&self.hub);
        if h.voice_policy.is_none() {
            return false;
        }
        let Some(peer) = h.peers.get_mut(&id) else { return false };
        if peer.voice_silenced != silenced {
            peer.voice_silenced = silenced;
            peer.last_voice = None;
        }
        true
    }

    /// Whether staff muted player `id` for everyone ([`Handle::set_voice_silenced`]).
    pub fn voice_silenced(&self, id: u32) -> bool {
        hub(&self.hub).peers.get(&id).is_some_and(|p| p.voice_silenced)
    }

    /// Whether player `id`'s voice goes by channel (a resource route) rather than by distance.
    pub fn voice_on_channels(&self, id: u32) -> bool {
        let h = hub(&self.hub);
        let Some(policy) = h.voice_policy else { return false };
        h.peers.get(&id).is_some_and(|p| matches!(policy.routing(&p.voice_route), Routing::Channels(..)))
    }

    /// Sends event `name` to the client scripts of `to`.
    pub fn emit(&self, to: Target, name: &str, args: Vec<serde_json::Value>) {
        let msg = ServerMsg::Event { name: name.to_owned(), args };
        match to {
            Target::All => broadcast(&self.hub, 0, &msg),
            Target::Player(id) => {
                send_to(&self.hub, id, msg);
            }
        }
    }

    /// Sends an event to player `id` only while the connection with that
    /// number is the one of key `key` (checked as it is sent): what is meant
    /// for one player never reaches someone given their number later.
    /// Whether it was sent.
    pub fn emit_to_key(&self, id: u32, key: &str, name: &str, args: Vec<serde_json::Value>) -> bool {
        let h = hub(&self.hub);
        h.peers
            .get(&id)
            .filter(|p| p.info.key == key)
            .is_some_and(|p| p.tx.send(ServerMsg::Event { name: name.to_owned(), args }).is_ok())
    }

    /// Sends an event only to peers that negotiated the feature.
    pub fn emit_for_feature(&self, to: Target, feature: u32, name: &str, args: Vec<serde_json::Value>) {
        let message = ServerMsg::Event { name: name.to_owned(), args };
        let mut once = reliable::Once::new(&message);
        let h = hub(&self.hub);
        for (&id, peer) in &h.peers {
            if peer.mod_bits & feature == feature
                && (matches!(to, Target::All) || matches!(to, Target::Player(target) if id == target))
            {
                once.send(&peer.tx);
            }
        }
    }

    /// Sends an event to `to` only while the connection still matches the snapshot's
    /// `session`, `zone`, and negotiated `feature` (checked atomically under the hub lock).
    /// Returns whether the message was queued on that exact session/zone.
    pub fn emit_to_viewer(
        &self,
        to: MapViewer,
        feature: u32,
        name: &str,
        args: Vec<serde_json::Value>,
    ) -> bool {
        let h = hub(&self.hub);
        let Some(peer) = h.peers.get(&to.id) else {
            return false;
        };
        if !peer.announced
            || peer.conn.close_reason().is_some()
            || peer.session != to.session
            || peer.zone != to.zone
            || peer.mod_bits & feature != feature
        {
            return false;
        }
        peer.tx
            .send(ServerMsg::Event {
                name: name.to_owned(),
                args,
            })
            .is_ok()
    }

    /// The world now, its clock run on.
    pub fn world(&self) -> World {
        hub(&self.hub).world_now()
    }

    /// Changes the world (from now) and tells everyone, if it did change.
    pub fn set_world(&self, change: impl FnOnce(&mut World)) -> World {
        let (world, drain) = {
            let mut h = hub(&self.hub);
            let now = Instant::now();
            let before = h.world_then(now).0;
            let Some(world) = h.change_world(now, change) else {
                return h.world_now();
            };
            h.wanted = world.effective_wanted();
            h.tell_world(world);
            let peers: Vec<(u32, u32, u32)> = h
                .peers
                .iter()
                .map(|(&id, p)| (id, p.zone, p.mod_bits))
                .collect();
            for (id, zone, mod_bits) in peers {
                let prev_eff = h.world_for_zone(zone, before);
                let next_eff = h.world_for_zone(zone, world);
                let enabled = next_eff.effective_wanted();
                let max = next_eff.effective_max_wanted();
                let change = {
                    let Some(p) = h.peers.get_mut(&id) else {
                        continue;
                    };
                    let prev_level = p.wanted_level;
                    let clamped = p.clamp_wanted_policy(enabled, max).map(|(l, prev)| (p.info.clone(), l, prev));
                    if (!enabled || max == 0)
                        && mod_bits & crate::world::WANTED != 0
                        && (prev_level > 0 || prev_eff.effective_max_wanted() > 0)
                    {
                        let _ = p.tx.send(ServerMsg::WantedClear);
                    }
                    clamped
                };
                if let Some((info, level, previous)) = change {
                    h.queue_wanted_changed(info, level, previous);
                }
            }
            (world, h.wanted_drain_if_pending())
        };
        if let Some(gate) = drain {
            drain_wanted_events(&self.hub, &gate);
        }
        world
    }

    /// A line to player `id` alone, from the server.
    pub fn notice(&self, id: u32, text: &str) {
        send_to(&self.hub, id, ServerMsg::Notice { text: text.to_owned() });
    }

    pub fn players(&self) -> Vec<PlayerInfo> {
        hub(&self.hub).peers.values().filter(|p| p.announced).map(|p| p.info.clone()).collect()
    }

    /// Each player in ([`Handle::players`]) and their zone, under one lock.
    pub fn player_zones(&self) -> Vec<(u32, u32)> {
        hub(&self.hub).peers.iter().filter(|(_, p)| p.announced).map(|(&id, p)| (id, p.zone)).collect()
    }

    /// Player `id` and where their last state put them.
    pub fn player(&self, id: u32) -> Option<(PlayerInfo, Option<[f32; 3]>)> {
        hub(&self.hub).peers.get(&id).map(|p| (p.info.clone(), p.pos))
    }

    /// The weapon in hand (a hash) player `id`'s last state said. None when
    /// there is no such player, none has been said yet, or their game did
    /// not know one. It is their game's word, not checked here.
    /// Which way player `id` faces (degrees, as their state says) and how
    /// fast they move (m/s, x, y, z), their vehicle's when in one: their
    /// game's claim, as of their last state. None before any.
    pub fn motion(&self, id: u32) -> Option<(f32, [f32; 3])> {
        let h = hub(&self.hub);
        let p = h.peers.get(&id)?;
        p.velocity.map(|v| (p.heading, v))
    }

    /// How long player `id` has been in, since they were let in.
    pub fn online(&self, id: u32) -> Option<Duration> {
        hub(&self.hub).peers.get(&id).map(|p| p.admitted_at.elapsed())
    }

    /// Whether player `id`'s last state said a script of theirs keeps them
    /// down (`health.down`, or the server's `down` as their game took it).
    /// Their game's claim; false before their first state and from a game
    /// that doesn't send it.
    pub fn down(&self, id: u32) -> bool {
        hub(&self.hub).peers.get(&id).is_some_and(|p| p.down)
    }

    /// Player `id`'s health as their last state said: the game's own
    /// figure for their character, 0 when dead. Their game's claim, as the
    /// other fields of a state. None before their first state.
    pub fn health(&self, id: u32) -> Option<i16> {
        hub(&self.hub).peers.get(&id).and_then(|p| p.health)
    }

    /// Player `id`'s armour as their last state said: the game's own
    /// number, 0 when they wear none or are dead. Their game's claim. None
    /// before their first state, or from a game that doesn't send it.
    pub fn armour(&self, id: u32) -> Option<f32> {
        hub(&self.hub).peers.get(&id).and_then(|p| p.armour)
    }

    /// The most health player `id`'s character can have, as their last
    /// state said: the game's own figure, the scale [`Handle::health`] is
    /// on. Their game's claim. None before their first state, or from a
    /// game that doesn't send it.
    pub fn max_health(&self, id: u32) -> Option<i16> {
        hub(&self.hub).peers.get(&id).and_then(|p| p.max_health)
    }

    /// Whom player `id`'s last state said they carry with the game's own
    /// carry (`"CY01"`), and how. Their game's claim, unchecked here; None
    /// when they carry nobody, before their first state and from a game
    /// that doesn't send it.
    pub fn carry(&self, id: u32) -> Option<crate::proto::Carry> {
        hub(&self.hub).peers.get(&id).and_then(|p| p.carry)
    }

    pub fn weapon(&self, id: u32) -> Option<u64> {
        hub(&self.hub).peers.get(&id).map(|p| p.weapon).filter(|w| *w != 0)
    }

    /// Every weapon player `id`'s last carried list said they carry (in the
    /// hand or stowed, without unarmed). Their game's claim, unchecked here;
    /// None before their first report or from a game that doesn't send them.
    pub fn carried(&self, id: u32) -> Option<Vec<u32>> {
        hub(&self.hub).peers.get(&id).and_then(|p| p.carried.clone())
    }

    /// A blast the server's scripts make in `zone` ([`crate::blast::check_made`]): shown, heard
    /// and felt without damage by the games within [`RELEVANT`] of it that show blasts, as player
    /// 0's. How many games it was sent to, or why none.
    pub fn explosion(
        &self,
        zone: u32,
        blast: crate::blast::Blast,
    ) -> Result<usize, crate::blast::Refusal> {
        let mut h = hub(&self.hub);
        let blast = crate::blast::check_made(&h.blasts, &blast)?;
        if !h.made_blasts.take(Instant::now()) {
            return Err(crate::blast::Refusal::TooMany);
        }
        let msg = ServerMsg::Explosion { from: 0, blast };
        let near = |p: &&Peer| {
            p.zone == zone && p.announced && p.takes_blasts && crate::blast::shown_to(p.pos, &blast)
        };
        Ok(h.peers
            .values()
            .filter(near)
            .filter(|p| p.tx.send(msg.clone()).is_ok())
            .count())
    }

    /// The round trip to player `id`, in whole milliseconds, as the
    /// connection last measured it (the same figure as the `lines:` log).
    /// None when there is no such player. It is read, not measured: nothing
    /// is sent and nothing kept, so asking every frame costs a lookup.
    pub fn ping(&self, id: u32) -> Option<u32> {
        hub(&self.hub).peers.get(&id).map(|p| p.conn.rtt().as_secs_f64().mul_add(1000.0, 0.5) as u32)
    }

    /// Player `id`'s key and checked Fluxer account, both of the one
    /// connection: `session`'s if given, and only while it is the one in.
    pub fn who(&self, id: u32, session: Option<u64>) -> Option<(String, Option<crate::fluxer::Account>)> {
        hub(&self.hub).peers.get(&id)
            .filter(|p| session.is_none_or(|s| p.session == s && p.conn.close_reason().is_none()))
            .map(|p| (p.info.key.clone(), p.fluxer.clone()))
    }

    /// Player `id`'s Fluxer account, where they signed in with one.
    pub fn fluxer(&self, id: u32) -> Option<crate::fluxer::Account> {
        hub(&self.hub).peers.get(&id).and_then(|p| p.fluxer.clone())
    }

    /// The zone player `id` is in.
    pub fn zone(&self, id: u32) -> Option<u32> {
        hub(&self.hub).peers.get(&id).map(|p| p.zone)
    }

    /// The shared car player `id`'s last admitted state has them in, and
    /// whether they drive it (a driving state within the last 2 s); None
    /// inside when they are in no shared car, outside when there is no such
    /// player.
    pub fn seat(&self, id: u32) -> Option<Option<(u32, bool)>> {
        self.vehicle_seat(id)
            .map(|seat| seat.map(|s| (s.object, s.driver)))
    }

    /// Like [`Self::seat`], with the seat number from the same state.
    pub fn vehicle_seat(&self, id: u32) -> Option<Option<VehicleSeat>> {
        hub(&self.hub).peers.get(&id).map(|p| {
            p.seat_parent.map(|object| VehicleSeat {
                object,
                driver: p
                    .driver_at
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(2)),
                seat: p.seat,
            })
        })
    }

    /// A resource may move its spectator's feed without moving the player.
    pub fn set_spectator(&self, owner: &Arc<()>, id: u32, on: bool, at: Option<[f32; 3]>) -> bool {
        if at.is_some_and(|v| v.iter().any(|x| !x.is_finite() || x.abs() >= 100_000.0)) {
            return false;
        }
        let mut h = hub(&self.hub);
        let Some(p) = h.peers.get_mut(&id) else { return false };
        if p.spectator.as_ref().is_some_and(|(o, _)| !Arc::ptr_eq(o, owner)) {
            return false;
        }
        let entering = on && p.spectator.is_none();
        p.spectator = on.then(|| (owner.clone(), at));
        if entering {
            p.clear_shared_seat();
            h.end_gesture(id);
            h.retire_things(id);
        }
        true
    }

    pub fn stop_spectators(&self, owner: &Arc<()>) {
        for p in hub(&self.hub).peers.values_mut() {
            if p.spectator.as_ref().is_some_and(|(o, _)| Arc::ptr_eq(o, owner)) {
                p.spectator = None;
            }
        }
    }

    /// Whether player `id` is alive as their last state said (their game's
    /// claim). None before their first state, or for no such player.
    pub fn alive(&self, id: u32) -> Option<bool> {
        hub(&self.hub).peers.get(&id).filter(|p| p.last_state_seq.is_some()).map(|p| p.alive)
    }

    /// Whether player `id`'s last state had them in a vehicle, any vehicle
    /// (a shared car or one of their game's own). Their game's claim. None
    /// when there is no such player.
    pub fn in_vehicle(&self, id: u32) -> Option<bool> {
        hub(&self.hub).peers.get(&id).map(|p| p.car.is_some())
    }

    /// Player `id` spectates player `target` (`None`: stops). Meanwhile
    /// nobody else gets anything of theirs (states, poses, voice, looks):
    /// the others' games are told they left, as for a zone change, and that
    /// they came back when it ends. They get every state and pose of
    /// `target`, and of the car `target` runs, however far. They run nobody's
    /// population nor are handed anything. The rules (who may, when it ends)
    /// are the caller's. False, and nothing changed, when either is not in
    /// or `target` is `id`.
    pub fn spectate(&self, id: u32, target: Option<u32>) -> bool {
        let done = hub(&self.hub).set_watching(id, target);
        if done {
            (self.log)(match target {
                Some(t) => format!("#{id} spectates #{t}, out of sight"),
                None => format!("#{id} spectates no one, in sight again"),
            });
        }
        done
    }

    /// Whom player `id` spectates.
    pub fn spectating(&self, id: u32) -> Option<u32> {
        hub(&self.hub).peers.get(&id).and_then(|p| p.watching)
    }

    /// Whether player `id`'s game said it takes [`crate::world::SPECTATE_EVENT`]
    /// ([`crate::world::SPECTATE_READY`]). A game from before spectating never does.
    pub fn takes_spectate(&self, id: u32) -> bool {
        hub(&self.hub).peers.get(&id).is_some_and(|p| p.takes_spectate)
    }

    /// Moves player `id` to `zone`. Their shared cars stay behind.
    pub fn set_zone(&self, id: u32, zone: u32) -> bool {
        let mut taken = Vec::new();
        let (before, moved, drain) = {
            let mut h = hub(&self.hub);
            let before = h.zone_of(id);
            let moved = h.set_zone(id, zone, &mut taken);
            (before, moved, h.wanted_drain_if_pending())
        };
        if let Some(gate) = drain {
            drain_wanted_events(&self.hub, &gate);
        }
        taken.into_iter().for_each(|l| (self.log)(l));
        if moved && before != zone {
            (self.log)(format!("#{id} is in zone {zone}"));
        }
        moved
    }

    /// Sets the zone new players start in (`zone`, or `zone` + their ID
    /// with `own`) for the resource `holder`; the last to set it holds it.
    /// 0 without `own` is the default: everyone starts in zone 0. False,
    /// and nothing changed, when `own` could not give the next player a zone.
    pub fn set_join_zone(&self, holder: &Arc<()>, zone: u32, own: bool) -> bool {
        let mut h = hub(&self.hub);
        if own && h.player_ids.next_new().and_then(|id| zone.checked_add(id)).is_none() {
            return false;
        }
        let before = h.start_zone.as_ref().map(|s| (s.zone, s.own));
        h.start_zone = (zone != 0 || own).then(|| StartZone {
            holder: holder.clone(),
            zone,
            own,
        });
        drop(h);
        // A script may call this often: only a change is worth a log line.
        if before != (zone != 0 || own).then_some((zone, own)) {
            (self.log)(format!(
                "new players start in zone {zone}{}",
                if own { " + their number" } else { "" }
            ));
        }
        true
    }

    /// Takes back `holder`'s choice of the zone new players start in, if it
    /// still holds it (a later resource's stays).
    pub fn stop_join_zone(&self, holder: &Arc<()>) {
        let mut h = hub(&self.hub);
        if h.start_zone
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(&s.holder, holder))
        {
            h.start_zone = None;
            drop(h);
            (self.log)("new players start in zone 0 again".to_owned());
        }
    }

    /// Whether the games in `zone` share their own people, traffic and
    /// parked cars with each other (they do until told otherwise). Off, a
    /// zone shows only what players and scripts put there: a race's track
    /// is not filled with every racer's street life. What was shared there
    /// goes when it is turned off.
    pub fn set_zone_ambient(&self, zone: u32, on: bool) {
        let (gone, drain) = {
            let mut h = hub(&self.hub);
            let gone = h.set_zone_ambient(zone, on);
            (gone, h.wanted_drain_if_pending())
        };
        if let Some(gate) = drain {
            drain_wanted_events(&self.hub, &gate);
        }
        (self.log)(format!("zone {zone}: the games' own people and cars are {}{}", if on { "shared" } else { "not shared" },
            if gone.is_empty() { String::new() } else { format!(" ({} taken away)", gone.len()) }));
    }

    /// `[console]`: who may use the F9 console's tools here.
    pub fn console(&self) -> crate::proto::ConsoleAccess {
        hub(&self.hub).console
    }

    /// Requests that player `id`'s game set its wanted level (`0` clears it).
    /// Returns `false` if the player is not online, did not negotiate
    /// [`crate::world::WANTED`], `level > 0` while wanted is disabled in their
    /// zone, or the per-player script rate limit is exceeded. The server's
    /// cached [`Self::wanted_level`] updates when the client confirms the new
    /// level, so a race lock or stricter client `wanted.set_max` never drifts
    /// server state.
    pub fn set_wanted(&self, id: u32, level: u8) -> bool {
        if level == 0 {
            return self.clear_wanted(id);
        }
        let mut h = hub(&self.hub);
        let Some(zone) = h
            .peers
            .get(&id)
            .filter(|p| p.mod_bits & crate::world::WANTED != 0)
            .map(|p| p.zone)
        else {
            return false;
        };
        let world = h.world_for_zone(zone, h.world_now());
        let max = world.effective_max_wanted();
        if !world.effective_wanted() || max == 0 {
            return false;
        }
        let clamped = level.min(max);
        let Some(p) = h.peers.get_mut(&id) else {
            return false;
        };
        if !p.script_wanted_allowance.take() {
            return false;
        }
        p.tx.send(ServerMsg::WantedSet { level: clamped }).is_ok()
    }

    /// Requests that player `id`'s game clear its wanted level. Returns `false`
    /// if the player is not online, did not negotiate [`crate::world::WANTED`],
    /// or the per-player script rate limit is exceeded.
    pub fn clear_wanted(&self, id: u32) -> bool {
        let mut h = hub(&self.hub);
        let Some(p) = h.peers.get_mut(&id) else {
            return false;
        };
        if p.mod_bits & crate::world::WANTED == 0 {
            return false;
        }
        if !p.script_wanted_allowance.take() {
            return false;
        }
        p.tx.send(ServerMsg::WantedClear).is_ok()
    }

    /// Player `id`'s last known wanted level, or `None` if not online.
    pub fn wanted_level(&self, id: u32) -> Option<u8> {
        hub(&self.hub).peers.get(&id).map(|p| p.wanted_level)
    }

    /// Overrides wanted/police AI for `zone` (`None` inherits the server world).
    pub fn set_zone_wanted(&self, zone: u32, enabled: Option<bool>) {
        let drain = {
            let mut h = hub(&self.hub);
            if h.zone_wanted.get(&zone).copied() == enabled {
                return;
            }
            match enabled {
                Some(v) => {
                    h.zone_wanted.insert(zone, v);
                }
                None => {
                    h.zone_wanted.remove(&zone);
                }
            }
            let world = h.world_for_zone(zone, h.world_now());
            let allowed = world.effective_wanted();
            let max = world.effective_max_wanted();
            let scripts = h.scripts.clone();
            let Hub { peers, wanted_events, .. } = &mut *h;
            for p in peers.values_mut() {
                if p.zone != zone {
                    continue;
                }
                let _ = p.tx.send(ServerMsg::World {
                    world: world_for_peer(world, p.mod_bits),
                });
                if let Some((level, previous)) = p.clamp_wanted_policy(allowed, max)
                    && let Some(scripts) = scripts.clone()
                {
                    wanted_events.push_back(WantedScriptEvent::WantedChanged {
                        scripts,
                        player: p.info.clone(),
                        level,
                        previous,
                    });
                }
                if (!allowed || max == 0) && p.mod_bits & crate::world::WANTED != 0 {
                    let _ = p.tx.send(ServerMsg::WantedClear);
                }
            }
            h.wanted_drain_if_pending()
        };
        if let Some(gate) = drain {
            drain_wanted_events(&self.hub, &gate);
        }
    }

    /// The wanted/police AI override for `zone` (`None` inherits the server world).
    pub fn zone_wanted(&self, zone: u32) -> Option<bool> {
        hub(&self.hub).zone_wanted.get(&zone).copied()
    }

    /// A shared car `ahead` metres in front of player `owner`, theirs to
    /// run. None without their place, a model, or room for another.
    /// Spawns a shared car for `owner`: at `place` (`pos, heading`) within
    /// reach when given, or 5 m ahead of them.
    pub fn spawn_car_at(&self, owner: u32, model: u64, place: Option<([f32; 3], f32)>) -> Option<u32> {
        let (pos, heading, auto_place) = {
            let h = hub(&self.hub);
            let p = h.peers.get(&owner)?;
            handoff::spawn_origin(p.pos?, p.heading, place)?
        };
        let (said, msg) = object_msg(&self.hub, owner, ClientMsg::Spawn { auto_place, kind: ObjectKind::Vehicle, model, pos, heading });
        (self.log)(said);
        let msg = msg?;
        let ServerMsg::Object { object } = &msg else { return None };
        hub(&self.hub).script_cars.insert(object.id);
        Some(object.id)
    }

    pub fn spawn_car(&self, owner: u32, model: u64, ahead: f32) -> Option<u32> {
        let (pos, heading) = {
            let h = hub(&self.hub);
            let p = h.peers.get(&owner)?;
            let (at, r) = (p.pos?, p.heading.to_radians());
            ([at[0] - r.sin() * ahead, at[1] + r.cos() * ahead, at[2]], p.heading)
        };
        let (said, msg) = object_msg(&self.hub, owner, ClientMsg::Spawn { auto_place: true, kind: ObjectKind::Vehicle, model, pos, heading });
        (self.log)(said);
        let msg = msg?;
        let ServerMsg::Object { object } = &msg else { return None };
        hub(&self.hub).script_cars.insert(object.id);
        Some(object.id)
    }

    /// Sets the looks of shared car `object` to `set` (kit, preset, parts and
    /// dirt; version and model are the server's to fill in) and tells everyone
    /// in its zone, its owner included, who bring their copies to it. Returns
    /// the version now stored, or why not. Looks the car already has change
    /// nothing and are not sent. A car whose owner's connection did
    /// not agree to [`crate::world::CAR_LOOKS`] is refused, as its copy would
    /// then differ from what the server holds.
    pub fn set_car_looks(
        &self,
        object: u32,
        set: crate::proto::VehicleLooks,
    ) -> Result<u32, &'static str> {
        let mut h = hub(&self.hub);
        let owner = h.objects.get(&object).ok_or("no such object")?.owner;
        match h.peers.get(&owner) {
            None => return Err("its owner is not connected"),
            Some(p) if p.mod_bits & crate::world::CAR_LOOKS == 0 => {
                return Err("its owner's game is too old to take looks");
            }
            Some(_) => {}
        }
        let pending = h.script_looks.contains(&object);
        if !pending && h.script_looks.len() >= 128 {
            return Err("the script looks queue is full; try again");
        }
        let o = h.objects.get_mut(&object).ok_or("no such object")?;
        let before = o.looks.as_ref().map(|l| l.version);
        let version = o.set_looks(set)?;
        let looks = o.looks.clone();
        if before != Some(version) && !pending {
            h.script_looks.push_back(object);
        }
        // A world car keeps a script's looks at once.
        h.keep_world_car_looks(object, looks);
        Ok(version)
    }

    /// The looks stored for shared car `object`, if it has any.
    pub fn car_looks(&self, object: u32) -> Option<crate::proto::VehicleLooks> {
        let h = hub(&self.hub);
        // A world car, made or parked: as the server keeps it, not as its
        // holder's game said last (see [`world_cars`]).
        if h.is_world_car(object) {
            return h.world_car_view(object)?.looks;
        }
        h.objects.get(&object)?.looks.clone()
    }

    /// Locks (or unlocks) shared car `object` on the server, as a script's
    /// `car_lock` (the `locked` entity data) asks: while locked, no player's
    /// take of it is granted (their game's scripts' neither), and nobody sits down at its
    /// wheel for the others, whatever their own game does with its doors.
    /// Who sat at it already keeps it. A parked world car keeps its lock.
    /// False for no such car.
    pub fn set_car_locked(&self, object: u32, locked: bool) -> bool {
        let mut h = hub(&self.hub);
        let car = h.objects.get(&object).is_some_and(|o| o.kind == ObjectKind::Vehicle) || h.is_world_car(object);
        if locked && car {
            h.locked_cars.insert(object);
        } else {
            h.locked_cars.remove(&object);
        }
        car
    }

    /// Whether shared car `object` is locked ([`Handle::set_car_locked`]).
    pub fn car_locked(&self, object: u32) -> bool {
        hub(&self.hub).locked_cars.contains(&object)
    }

    /// Locks (or unlocks) shared car `object`'s boot/rear cargo doors on the
    /// server (`trunk_locked` entity data).
    pub fn set_car_trunk_locked(&self, object: u32, locked: bool) -> bool {
        let mut h = hub(&self.hub);
        let car = h.objects.get(&object).is_some_and(|o| o.kind == ObjectKind::Vehicle) || h.is_world_car(object);
        if locked && car {
            h.locked_trunks.insert(object);
        } else {
            h.locked_trunks.remove(&object);
        }
        car
    }

    /// The model of a shared car (any vehicle the server shares), or nothing
    /// for another kind of object or none.
    pub fn car_model(&self, object: u32) -> Option<u64> {
        let h = hub(&self.hub);
        let Some(o) = h.objects.get(&object) else { return h.world_car_view(object).map(|c| c.model) };
        (o.kind == ObjectKind::Vehicle).then_some(o.model)
    }

    /// Every shared object as a server resource sees it: where it is, whose
    /// game runs it, whether it is the game's own (traffic, a parked car, a
    /// person) and whether players sit in it. For tidying, not identity.
    pub fn objects(&self) -> Vec<ObjectView> {
        let h = hub(&self.hub);
        h.all_views()
    }

    /// The id and kind of every shared object: cheap, for following which
    /// come and go.
    pub fn object_kinds(&self) -> Vec<(u32, ObjectKind)> {
        let h = hub(&self.hub);
        h.objects.values().map(|o| (o.id, o.kind)).chain(h.aside.iter().map(|a| a.kind())).collect()
    }

    /// Every shared car a player has driven here and its last driver's
    /// gauge, 0 to 1 (their claim, as [`ObjectView::fuel`]): cheap, for
    /// keeping a car's tank across drivers.
    pub fn car_fuels(&self) -> Vec<(u32, f32)> {
        hub(&self.hub).fuel_readings()
    }

    /// A script just set the tank. Discard a pending parked gauge or retire the live one.
    pub fn retire_car_fuel(&self, car: u32) -> Option<f32> {
        let mut h = hub(&self.hub);
        h.parked_fuel.remove(&car);
        h.car_fuel.get(&car).copied()
    }

    /// Take parked gauges and live readings together so a park between turns cannot lose either.
    pub fn take_fuel_changes(&self, seen: Option<u64>) -> Option<FuelChanges> {
        let mut h = hub(&self.hub);
        if seen == Some(h.car_fuel_changes) {
            return None;
        }
        Some(FuelChanges {
            changes: h.car_fuel_changes,
            readings: h.fuel_readings(),
            parked: std::mem::take(&mut h.parked_fuel),
        })
    }

    /// Every shared car and the player whose game runs it: cheap, for
    /// following which change hands.
    pub fn car_owners(&self) -> Vec<(u32, u32)> {
        let h = hub(&self.hub);
        h.objects.values().filter(|o| o.kind == ObjectKind::Vehicle).map(|o| (o.id, o.owner)).collect()
    }

    /// As [`Handle::car_fuels`] (by car id, in order), with a count that
    /// changes whenever they do; None when it is still `seen`, so a caller
    /// that asks every turn pays nothing while no reading changes.
    pub fn car_fuels_since(&self, seen: Option<u64>) -> Option<(u64, Vec<(u32, f32)>)> {
        let h = hub(&self.hub);
        if seen == Some(h.car_fuel_changes) {
            return None;
        }
        Some((h.car_fuel_changes, h.fuel_readings()))
    }

    /// Those of `ids` that are shared objects now: a look each, under one
    /// lock, however many objects there are.
    pub fn objects_among(&self, ids: impl IntoIterator<Item = u32>) -> std::collections::BTreeSet<u32> {
        let h = hub(&self.hub);
        ids.into_iter().filter(|id| h.objects.contains_key(id) || h.is_aside(*id)).collect()
    }

    /// One shared object as [`ServerHandle::objects`] gives it, or None.
    pub fn object(&self, id: u32) -> Option<ObjectView> {
        hub(&self.hub).any_view(id)
    }


    /// Removes a shared object, whoever's it is.
    pub fn remove_object(&self, object: u32) -> bool {
        let mut h = hub(&self.hub);
        // A world car or world ped goes for good, made or parked.
        if h.drop_aside(object) { return true; }
        if h.is_world_car(object) {
            return h.delete_world_car(object);
        }
        if h.is_world_ped(object) {
            return h.delete_world_ped(object);
        }
        let Some(o) = h.remove_object(object) else { return false };
        bump(&mut h.object_window.removed, o.kind);
        h.tell_zone(h.zone_of(o.owner), 0, &ServerMsg::Removed { object });
        true
    }

    /// Current server-side god mode anticheat mode (`Off`, `Log`, or `Kick`).
    pub fn anticheat(&self) -> AnticheatMode {
        AnticheatMode::from_u8(hub(&self.hub).anticheat.load(Ordering::Relaxed))
    }

    /// Sets server-side god mode anticheat mode and clears in-flight suspicion state.
    pub fn set_anticheat(&self, mode: AnticheatMode) {
        let mut h = hub(&self.hub);
        h.anticheat.store(mode as u8, Ordering::Relaxed);
        for p in h.peers.values_mut() {
            p.anticheat.reset();
        }
    }

    /// Marks or unmarks player `id` exempt from god mode anticheat on behalf of resource `holder`.
    /// How long a player the anticheat kicks is banned too (seconds), if at all.
    pub fn anticheat_ban(&self) -> Option<u64> {
        hub(&self.hub).anticheat_ban
    }

    /// Sets (or with None clears) how long a player the anticheat kicks is
    /// banned too, until restart. False for a length out of range.
    pub fn set_anticheat_ban(&self, seconds: Option<u64>) -> bool {
        if seconds.is_some_and(|s| !(1..=bans::LONGEST).contains(&s)) {
            return false;
        }
        hub(&self.hub).anticheat_ban = seconds;
        true
    }

    pub fn set_anticheat_exempt(&self, holder: &Arc<()>, id: u32, on: bool) -> bool {
        let mut h = hub(&self.hub);
        let Some(peer) = h.peers.get_mut(&id) else { return false };
        peer.anticheat.set_exempt(holder, on, Instant::now());
        true
    }

    /// Releases all god mode anticheat exemptions held by resource `holder`.
    pub fn stop_anticheat_exempt(&self, holder: &Arc<()>) {
        let now = Instant::now();
        let mut h = hub(&self.hub);
        for peer in h.peers.values_mut() {
            peer.anticheat.release_holder(holder, now);
        }
    }

    /// Notes a legitimate script-initiated heal for player `id` so it does not trip combat auto-heal.
    pub fn note_anticheat_heal(&self, id: u32) -> bool {
        let mut h = hub(&self.hub);
        let Some(peer) = h.peers.get_mut(&id) else { return false };
        peer.anticheat.note_heal(Instant::now());
        true
    }

    /// Closes player `id`'s connection with `reason`.
    pub fn kick(&self, id: u32, reason: &str) -> bool {
        let conn = hub(&self.hub).peers.get(&id).map(|p| p.conn.clone());
        if let Some(c) = &conn {
            (self.log)(format!("#{id} kicked: {reason}"));
            close_kicked(c, reason);
        }
        conn.is_some()
    }

    /// Players run `bundle` from now (a new resource, or new files for one
    /// they run): everyone in is told at once.
    pub fn start_resource(&self, bundle: Bundle) {
        self.start_resource_with_legacy(bundle, None);
    }

    /// As [`Server::start_resource`]; games without [`crate::world::BIG_BUNDLES`] run `legacy`
    /// instead when there is one (it must be within [`crate::proto::LEGACY_BUNDLE`]).
    pub fn start_resource_with_legacy(&self, bundle: Bundle, legacy: Option<Bundle>) {
        self.start_resource_variants(bundle, legacy, None);
    }

    /// Resources containing keyed models always supply an unkeyed variant.
    /// The legacy variant, when needed, is also safe without keyed support.
    pub fn start_resource_variants(&self, bundle: Bundle, legacy: Option<Bundle>, keyless: Option<Bundle>) {
        self.start_resource_for_packs(bundle, legacy, keyless, false);
    }

    /// Oversized model declarations are atomic: incapable clients get a named
    /// refusal, never an index whose rejection would also discard the maps.
    pub fn start_resource_for_packs(&self, bundle: Bundle, legacy: Option<Bundle>, keyless: Option<Bundle>, large: bool) {
        self.start_resource_with_levels(bundle, legacy, keyless, None, large);
    }

    /// As [`Server::start_resource_for_packs`]; keyed games that don't read model level
    /// distances run `levelless` instead when there is one: the same files and keys, its model
    /// files without `switch` and `draw` (their models keep the template's distances).
    pub fn start_resource_with_levels(&self, bundle: Bundle, legacy: Option<Bundle>, keyless: Option<Bundle>, levelless: Option<Bundle>, large: bool) {
        self.start_resource_levels_in(bundle, legacy, keyless, levelless, large, false, None);
    }

    /// As [`Server::start_resource_for_packs`]. `models`: it has model files. `area`: it is an
    /// area resource, its map within that box (low x, low y, high x, high y, whole metres): games that take
    /// area resources run it only while the player is near ([`ResourceRef::area`]). Games from
    /// before that are given area resources only while the server runs no more resources with
    /// models than they take ([`OLD_GAME_MODEL_RESOURCES`]); past that they are told why once.
    pub fn start_resource_in(&self, bundle: Bundle, legacy: Option<Bundle>, keyless: Option<Bundle>, large: bool,
        models: bool, area: Option<[i32; 4]>) {
        self.start_resource_reach(bundle, legacy, keyless, large, models, area.map(|a| (a, None)));
    }

    /// As [`Server::start_resource_in`], an area resource with how far from its box its objects
    /// are drawn ([`ResourceRef::reach`]).
    pub fn start_resource_reach(&self, bundle: Bundle, legacy: Option<Bundle>, keyless: Option<Bundle>, large: bool,
        models: bool, area: Option<([i32; 4], Option<u16>)>) {
        self.start_resource_levels_in(bundle, legacy, keyless, None, large, models, area);
    }

    /// As [`Server::start_resource_reach`] and [`Server::start_resource_with_levels`] together.
    /// The resource has no shared pictures ([`Server::start_resource_pictures_in`]).
    #[allow(clippy::too_many_arguments)]
    pub fn start_resource_levels_in(&self, bundle: Bundle, legacy: Option<Bundle>, keyless: Option<Bundle>, levelless: Option<Bundle>,
        large: bool, models: bool, area: Option<([i32; 4], Option<u16>)>) {
        self.start_resource_pictures_in(bundle, None, legacy, keyless, levelless, large, models, area);
    }

    /// As [`Server::start_resource_levels_in`], with `inline`: the files for games that don't
    /// read shared picture files (`None`: the same as everyone's). Every variant goes in under
    /// one lock, after what each game was given before is noted, so every kind of game whose
    /// files changed is told, the ones given `inline` too.
    #[allow(clippy::too_many_arguments)]
    pub fn start_resource_pictures_in(&self, bundle: Bundle, inline: Option<Bundle>, legacy: Option<Bundle>, keyless: Option<Bundle>,
        levelless: Option<Bundle>, large: bool, models: bool, area: Option<([i32; 4], Option<u16>)>) {
        self.start_resource_held(Held::Here(bundle), inline.map(Held::Here), legacy.map(Held::Here), keyless.map(Held::Here),
            levelless.map(Held::Here), large, models, area);
    }

    /// As [`Server::start_resource_pictures_in`], with each set of files in memory or kept on
    /// disk ([`Held`]): what a game is told and sent is the same either way.
    #[allow(clippy::too_many_arguments)]
    pub fn start_resource_held(&self, bundle: Held, inline: Option<Held>, legacy: Option<Held>, keyless: Option<Held>,
        levelless: Option<Held>, large: bool, models: bool, area: Option<([i32; 4], Option<u16>)>) {
        let inline = inline.filter(|l| l.name() == bundle.name());
        let levelless = levelless.filter(|l| l.name() == bundle.name());
        let keyless = keyless.filter(|l| l.name() == bundle.name());
        let legacy = legacy.filter(|l| l.name() == bundle.name() && l.size() <= crate::proto::LEGACY_BUNDLE);
        let name = bundle.name().to_owned();
        let mut h = hub(&self.hub);
        const PACK: u32 = crate::world::LARGE_MODEL_PACKS;
        let before: BTreeMap<u32, Option<String>> = h.peers.iter()
            .map(|(id, p)| (*id, bundle_for_peer(&h, &name, p.reads()).map(|b| b.hash().to_owned())))
            .collect();
        let old_took = old_games_take_areas(&h);
        // The gate and cost said for these files change with them, now that what each game had
        // is noted.
        if let Some(gate) = h.pending_gates.remove(&name) {
            gate.apply(&mut h, &name);
        }
        let was_large = h.needs_large_model_packs.contains(&name);
        if large { h.needs_large_model_packs.insert(name.clone()); }
        else { h.needs_large_model_packs.remove(&name); }
        h.resources.insert(name.clone(), bundle);
        match inline {
            Some(l) => h.inline_pictures.insert(name.clone(), l),
            None => h.inline_pictures.remove(&name),
        };
        match legacy {
            Some(l) => h.legacy.insert(name.clone(), l),
            None => h.legacy.remove(&name),
        };
        match keyless {
            Some(l) => h.keyless.insert(name.clone(), l),
            None => h.keyless.remove(&name),
        };
        match levelless {
            Some(l) => h.levelless.insert(name.clone(), l),
            None => h.levelless.remove(&name),
        };
        h.with_models.remove(&name);
        h.areas.remove(&name);
        match area {
            Some(a) => { h.areas.insert(name.clone(), a); }
            None if models => { h.with_models.insert(name.clone()); }
            None => {}
        }
        let old_take = old_games_take_areas(&h);
        for (id, p) in &h.peers {
            let prior = before.get(id).cloned().flatten();
            if let Some(b) = bundle_for_peer(&h, &name, p.reads()) {
                if prior.as_deref() != Some(b.hash()) {
                    let _ = p.tx.send(ServerMsg::Started { resource: reference_for(&h, &name, b) });
                }
            } else if prior.is_some() {
                let _ = p.tx.send(ServerMsg::Stopped { name: name.clone() });
            }
            if bundle_for(&h, &name, p.mod_bits, p.model_levels).is_none() && large && p.mod_bits & PACK == 0 && !was_large {
                let _ = p.tx.send(ServerMsg::Notice { text: pack_notice(&name) });
            } else if !p.uncapped && h.needs_uncapped.contains(&name) {
                let _ = p.tx.send(ServerMsg::Notice { text: pack_notice(&name) });
            }
        }
        if old_took != old_take {
            old_games_areas_changed(&h, Some(&name));
        }
    }

    /// Whether a running resource gives this server another map (`world` in its manifest): only
    /// then does a game's [`crate::world::ARRIVING`] count.
    pub fn set_other_map(&self, on: bool) {
        hub(&self.hub).other_map = on;
    }

    /// Whether the running resources allow wanted levels (`wanted = false`
    /// in a resource's manifest turns them off while it runs). It applies at
    /// once: every player gets their zone's new world, and levels above what
    /// it allows are cleared, so the server and the clients agree.
    pub fn set_resource_wanted(&self, on: bool) {
        let drain = {
            let mut h = hub(&self.hub);
            if h.resource_no_wanted == !on {
                return;
            }
            h.resource_no_wanted = !on;
            let now = h.world_now();
            let mut worlds: BTreeMap<u32, World> = BTreeMap::new();
            for zone in h.peers.values().map(|p| p.zone) {
                worlds.entry(zone).or_insert_with(|| h.world_for_zone(zone, now));
            }
            let scripts = h.scripts.clone();
            let Hub { peers, wanted_events, .. } = &mut *h;
            for p in peers.values_mut() {
                let Some(world) = worlds.get(&p.zone).copied() else {
                    continue;
                };
                let allowed = world.effective_wanted();
                let max = world.effective_max_wanted();
                let _ = p.tx.send(ServerMsg::World {
                    world: world_for_peer(world, p.mod_bits),
                });
                if let Some((level, previous)) = p.clamp_wanted_policy(allowed, max)
                    && let Some(scripts) = scripts.clone()
                {
                    wanted_events.push_back(WantedScriptEvent::WantedChanged {
                        scripts,
                        player: p.info.clone(),
                        level,
                        previous,
                    });
                }
                if (!allowed || max == 0) && p.mod_bits & crate::world::WANTED != 0 {
                    let _ = p.tx.send(ServerMsg::WantedClear);
                }
            }
            h.wanted_drain_if_pending()
        };
        if let Some(gate) = drain {
            drain_wanted_events(&self.hub, &gate);
        }
    }

    /// Whether resource `name`'s content is past what released games take per resource (more
    /// model files, parts, map files, entries or bytes than they read): from its next start on it
    /// goes only to games that say `uncapped_content`, and the others are told to update. Set it
    /// before starting it: while it runs it changes with its next start, not before (games with
    /// the old files that may not take the new are told to stop then).
    pub fn set_needs_uncapped(&self, name: &str, needs: bool) {
        let mut h = hub(&self.hub);
        if h.resources.contains_key(name) {
            h.pending_gates.entry(name.to_owned()).or_default().uncapped = Some(needs);
        } else {
            PendingGate { uncapped: Some(needs), cost: None }.apply(&mut h, name);
        }
    }

    /// What running area resource `name` costs a game, `[model keys, bytes, pictures]`, sent with
    /// its reference from its next start on ([`ResourceRef::cost`]): set it before starting it.
    /// `None` forgets it (the game then measures what the area took).
    pub fn set_area_cost(&self, name: &str, cost: Option<[u64; 3]>) {
        let mut h = hub(&self.hub);
        if h.resources.contains_key(name) {
            h.pending_gates.entry(name.to_owned()).or_default().cost = Some(cost);
        } else {
            PendingGate { uncapped: None, cost: Some(cost) }.apply(&mut h, name);
        }
    }

    /// The pictures resource `name`'s compact files name without holding them, each by its
    /// SHA-256 and once however many resources name it: games ask for them ([`PICTURE`]) while
    /// any does. Replaces those it named before; set before it starts, forgotten as it stops.
    pub fn set_pictures(&self, name: &str, pictures: Vec<(String, Held)>) {
        name_pictures(&mut hub(&self.hub), name, pictures);
    }

    /// The pictures games may ask for now, by their SHA-256 ([`Handle::set_pictures`]).
    pub fn pictures(&self) -> Vec<String> {
        hub(&self.hub).pictures.keys().cloned().collect()
    }

    /// Players stop resource `name`.
    pub fn stop_resource(&self, name: &str) {
        let mut h = hub(&self.hub);
        name_pictures(&mut h, name, Vec::new());
        let old_took = old_games_take_areas(&h);
        h.legacy.remove(name);
        h.keyless.remove(name);
        h.inline_pictures.remove(name);
        h.levelless.remove(name);
        h.needs_large_model_packs.remove(name);
        h.needs_uncapped.remove(name);
        h.pending_gates.remove(name);
        h.areas.remove(name);
        h.area_costs.remove(name);
        h.with_models.remove(name);
        let gone = h.resources.remove(name).is_some();
        if old_took != old_games_take_areas(&h) {
            old_games_areas_changed(&h, None);
        }
        drop(h);
        if gone {
            broadcast(&self.hub, 0, &ServerMsg::Stopped { name: name.to_owned() });
        }
    }

    pub fn streams(&self) -> Arc<crate::streams::Store> {
        hub(&self.hub).streams.clone()
    }

    /// The resources players run.
    pub fn resources(&self) -> Vec<ResourceRef> {
        let h = hub(&self.hub);
        h.resources.iter().map(|(n, b)| reference_for(&h, n, b)).collect()
    }

    /// The bytes of resource `name`'s client files held in memory, over every set of them games
    /// may get ([`Held::Here`]); files kept on disk count nothing.
    pub fn resource_bytes_in_memory(&self, name: &str) -> usize {
        let h = hub(&self.hub);
        [&h.resources, &h.legacy, &h.keyless, &h.inline_pictures, &h.levelless].iter()
            .filter_map(|m| m.get(name))
            .map(|b| match b { Held::Here(b) => b.size(), Held::Kept(_) => 0 })
            .sum()
    }
}

/// Reads a kept resource's files ([`Held::Kept`]): the bundle message as sent, its JSON.
pub type KeptBody = Arc<dyn Fn() -> Result<Vec<u8>, String> + Send + Sync>;

/// A set of a resource's client files kept on disk: what a game is told of it, and how to read
/// it when the game asks.
#[derive(Clone)]
pub struct Kept {
    pub name: String,
    pub hash: String,
    /// [`Bundle::size`] of the files.
    pub size: usize,
    /// The bundle as JSON (`serde_json::to_vec`), byte for byte what is sent. Called off the
    /// server's async threads; may take a while for a big one.
    pub body: KeptBody,
    /// The same, packed ([`crate::proto::pack`]), when that is how it is kept: sent as read to
    /// games that say `packed_files`.
    pub packed: Option<KeptBody>,
    /// The same resource in the compact form (`sixm_script::compact`), for games that say
    /// `compact_parts`: told of and sent in its place.
    pub compact: Option<Arc<Held>>,
    /// What it costs a game told of these files, when that isn't what the resource's others cost
    /// ([`Server::set_area_cost`]).
    pub cost: Option<[u64; 3]>,
}

/// How a picture is asked for by its SHA-256 (hex), as a resource is by its name: a map part's
/// compact files name pictures they don't hold ([`Server::set_pictures`]). A resource's name has
/// no colon.
pub const PICTURE: &str = "picture:";

/// What a game says it reads, in its hello: which of a resource's files it is given.
#[derive(Clone, Copy)]
struct Reads {
    bits: u32,
    levels: bool,
    area_maps: bool,
    shared_pictures: bool,
    uncapped: bool,
    packed: bool,
    compact: bool,
}

impl Peer {
    fn reads(&self) -> Reads {
        Reads { bits: self.mod_bits, levels: self.model_levels, area_maps: self.area_maps, shared_pictures: self.shared_pictures,
            uncapped: self.uncapped, packed: self.packed, compact: self.compact }
    }
}

/// A set of a resource's client files as the server holds them while it runs.
#[derive(Clone)]
pub enum Held {
    /// In memory.
    Here(Bundle),
    /// On disk, read each time a game asks for them (big area resources: most games never do).
    Kept(Kept),
}

impl Held {
    pub fn name(&self) -> &str {
        match self { Held::Here(b) => &b.name, Held::Kept(k) => &k.name }
    }

    pub fn hash(&self) -> &str {
        match self { Held::Here(b) => &b.hash, Held::Kept(k) => &k.hash }
    }

    /// [`Bundle::size`].
    pub fn size(&self) -> usize {
        match self { Held::Here(b) => b.size(), Held::Kept(k) => k.size }
    }

    pub fn reference(&self) -> ResourceRef {
        ResourceRef { name: self.name().to_owned(), hash: self.hash().to_owned(), area: None, reach: None, cost: None }
    }
}

fn pack_notice(name: &str) -> String {
    format!("resource `{name}` needs support for larger model packs; update your client to load it")
}

/// The most resources with models a game from before area resources takes
/// (a fixed count in those builds; games of today have none).
pub const OLD_GAME_MODEL_RESOURCES: usize = 64;

fn area_notice(areas: usize) -> String {
    format!("this server's map comes in {areas} parts by where you are; your game takes them all at once \
        and can't hold that many, so you play without it: update NextM to see it")
}

/// Whether games from before area resources are given them: while the server runs no more
/// resources with models than such a game takes, it takes them all, as it always did.
fn old_games_take_areas(h: &Hub) -> bool {
    h.areas.len() + h.with_models.len() <= OLD_GAME_MODEL_RESOURCES
}

/// Whether a game (feature `bits`; `levels`, `area_maps` from its hello) is given resource `name`, and which
/// of its files: [`bundle_for`], and an area resource to an older game only while
/// [`old_games_take_areas`].
/// What [`Server::set_needs_uncapped`] / [`Server::set_area_cost`] said for a running resource,
/// applied at its next start ([`Hub::pending_gates`]).
#[derive(Default)]
struct PendingGate {
    uncapped: Option<bool>,
    cost: Option<Option<[u64; 3]>>,
}

impl PendingGate {
    fn apply(self, h: &mut Hub, name: &str) {
        match self.uncapped {
            Some(true) => { h.needs_uncapped.insert(name.to_owned()); }
            Some(false) => { h.needs_uncapped.remove(name); }
            None => {}
        }
        match self.cost {
            Some(Some(c)) => { h.area_costs.insert(name.to_owned(), c); }
            Some(None) => { h.area_costs.remove(name); }
            None => {}
        }
    }
}

/// The most bytes of resource references a join message carries: the rest of a large area
/// catalog (10,000 parts of a city) follows it as starts, so a deployment of any size can join.
const WELCOME_CATALOG: usize = 256 * 1024;

/// Splits a join's resource references into those the join message carries and those sent after
/// it ([`ServerMsg::Started`], which a game takes like one in the list). Every resource that isn't
/// an area resource goes in the message; area resources fill what is left of
/// [`WELCOME_CATALOG`], in order.
fn welcome_catalog(resources: Vec<ResourceRef>) -> (Vec<ResourceRef>, Vec<ResourceRef>) {
    let size = |r: &ResourceRef| serde_json::to_vec(r).map_or(usize::MAX, |v| v.len().saturating_add(1));
    let (areas, mut now): (Vec<_>, Vec<_>) = resources.into_iter().partition(|r| r.area.is_some());
    let mut used = now.iter().map(size).fold(0usize, usize::saturating_add);
    let mut later = Vec::new();
    for r in areas {
        let n = size(&r);
        if later.is_empty() && used.saturating_add(n) <= WELCOME_CATALOG {
            used += n;
            now.push(r);
        } else {
            later.push(r);
        }
    }
    (now, later)
}

fn bundle_for_peer<'a>(h: &'a Hub, name: &str, reads: Reads) -> Option<&'a Held> {
    if reads.compact && let Some(digest) = name.strip_prefix(PICTURE) {
        return h.pictures.get(digest).map(|(p, _)| p);
    }
    if !reads.area_maps && h.areas.contains_key(name) && !old_games_take_areas(h) {
        return None;
    }
    if !reads.uncapped && h.needs_uncapped.contains(name) {
        return None;
    }
    bundle_for(h, name, reads.bits, reads.levels).map(|b| with_pictures(h, name, b, reads))
}

/// `b` as a game that reads shared picture files (`shared`) or not takes it: the resource's own
/// files, or those with each picture in its model's sidecar ([`Server::start_resource_pictures_in`]);
/// a game that reads them compact, too, takes those ([`Kept::compact`]).
fn with_pictures<'a>(h: &'a Hub, name: &str, b: &'a Held, reads: Reads) -> &'a Held {
    if !h.resources.get(name).is_some_and(|r| std::ptr::eq(r, b)) {
        return b;
    }
    match b {
        _ if !reads.shared_pictures => h.inline_pictures.get(name).unwrap_or(b),
        Held::Kept(Kept { compact: Some(c), .. }) if reads.compact && reads.packed => c,
        _ => b,
    }
}

/// [`Server::set_pictures`].
fn name_pictures(h: &mut Hub, name: &str, pictures: Vec<(String, Held)>) {
    let was = h.pictures_of.remove(name).unwrap_or_default();
    if !pictures.is_empty() {
        h.pictures_of.insert(name.to_owned(), pictures.iter().map(|(d, _)| d.clone()).collect());
    }
    for (digest, held) in pictures {
        h.pictures.entry(digest).or_insert((held, 0)).1 += 1;
    }
    for digest in was {
        if let Some((_, users)) = h.pictures.get_mut(&digest) {
            *users -= 1;
            if *users == 0 { h.pictures.remove(&digest); }
        }
    }
}

/// What a game is told of resource `name` running `b`: with its area, if it is an area resource.
fn reference_for(h: &Hub, name: &str, b: &Held) -> ResourceRef {
    let (area, reach) = h.areas.get(name).copied().unzip();
    let own = match b { Held::Kept(k) => k.cost, _ => None };
    let cost = area.and(own.or_else(|| h.area_costs.get(name).copied()));
    ResourceRef { area, reach: reach.flatten(), cost, ..b.reference() }
}

/// Older games' share of the area resources just changed (`skip`: the one starting, told
/// already): each is told to start or stop every other area resource, and why, once.
fn old_games_areas_changed(h: &Hub, skip: Option<&str>) {
    let take = old_games_take_areas(h);
    for p in h.peers.values().filter(|p| !p.area_maps) {
        for name in h.areas.keys().filter(|n| Some(n.as_str()) != skip && h.resources.contains_key(*n)) {
            if !take {
                let _ = p.tx.send(ServerMsg::Stopped { name: name.clone() });
            } else if let Some(b) = bundle_for(h, name, p.mod_bits, p.model_levels)
                .filter(|_| p.uncapped || !h.needs_uncapped.contains(name.as_str()))
                .map(|b| with_pictures(h, name, b, p.reads())) {
                let _ = p.tx.send(ServerMsg::Started { resource: reference_for(h, name, b) });
            }
        }
        if !take {
            let _ = p.tx.send(ServerMsg::Notice { text: area_notice(h.areas.len()) });
        }
    }
}

/// A kept resource's files as sent ([`Kept::body`]; `packed`: to a game that reads them packed),
/// read on a thread for blocking work.
async fn read_kept(kept: &Kept, packed: bool) -> Result<Vec<u8>, String> {
    let body = kept.packed.as_ref().filter(|_| packed).unwrap_or(&kept.body).clone();
    tokio::task::spawn_blocking(move || body()).await.map_err(|e| format!("reading its files failed: {e}"))?
}

/// The files of resource `name` a game with feature bits `bits` runs; `levels`: it reads model
/// level distances (`model_levels` in its hello: no feature bit is left for it).
fn bundle_for<'a>(h: &'a Hub, name: &str, bits: u32, levels: bool) -> Option<&'a Held> {
    if bits & crate::world::LARGE_MODEL_PACKS == 0 && h.needs_large_model_packs.contains(name) {
        return None;
    }
    if bits & crate::world::BIG_BUNDLES == 0
        && let Some(l) = h.legacy.get(name)
    {
        return Some(l);
    }
    if bits & crate::world::KEYED_MODELS == 0
        && let Some(b) = h.keyless.get(name)
    {
        return Some(b);
    }
    if !levels
        && let Some(b) = h.levelless.get(name)
    {
        return Some(b);
    }
    h.resources.get(name)
}

/// Starts serving on the current Tokio runtime; `log` gets a line per event.
pub async fn start(options: ServerOptions, log: impl Fn(String) + Send + Sync + 'static) -> Result<Server, Error> {
    start_with_bans(options, None, log).await
}

pub async fn start_with_bans(options: ServerOptions, file: Option<std::path::PathBuf>, log: impl Fn(String) + Send + Sync + 'static) -> Result<Server, Error> {
    start_with_admins(options, file, Default::default(), log).await
}

type Roles = Arc<std::sync::RwLock<std::collections::HashSet<String>>>;

pub async fn start_with_admins(options: ServerOptions, file: Option<std::path::PathBuf>, admins: Roles,
    log: impl Fn(String) + Send + Sync + 'static) -> Result<Server, Error> {
    start_with_rules(options, file, admins, HostRules::default(), log).await
}

// All players share one socket. Leave space for a short burst of
// positions and acknowledgements while the server is off the CPU.
#[cfg(windows)]
fn receive_bursts(socket: &std::net::UdpSocket) {
    const SPACE: usize = 256 * 1024;
    let s = socket2::SockRef::from(socket);
    if s.recv_buffer_size().is_ok_and(|n| n < SPACE) {
        let _ = s.set_recv_buffer_size(SPACE);
    }
}

#[cfg(windows)]
#[test]
fn server_receive_space_handles_a_burst_and_keeps_a_larger_setting() {
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let s = socket2::SockRef::from(&socket);
    s.set_recv_buffer_size(65536).unwrap();
    receive_bursts(&socket);
    assert!(s.recv_buffer_size().unwrap() >= 256 * 1024);
    s.set_recv_buffer_size(1024 * 1024).unwrap();
    receive_bursts(&socket);
    assert!(s.recv_buffer_size().unwrap() >= 1024 * 1024);
}

pub async fn start_with_rules(options: ServerOptions, file: Option<std::path::PathBuf>, admins: Roles,
    rules: HostRules, log: impl Fn(String) + Send + Sync + 'static) -> Result<Server, Error> {
    let whitelist = file.as_ref().map(|p| bans::Whitelist::open(p)).unwrap_or_default();
    if let Some(warning) = whitelist.warning() { log(warning.into()); }
    let bans = file.map(bans::Bans::open).unwrap_or_default();
    if bans.broken { log(bans::WARNING.into()); }
    let (config, cert, key) = tls::server_config(options.cert.as_deref(), options.introduce.is_some())?;
    let fingerprint = tls::fingerprint(&cert);
    let socket = std::net::UdpSocket::bind(options.bind).map_err(|e| Error::Io(e.to_string()))?;
    #[cfg(windows)]
    if options.max_players >= 128 { receive_bursts(&socket); }
    let socket = crate::socket::Shared::new(socket, options.behind_router).map_err(|e| Error::Io(e.to_string()))?;
    let endpoint = socket.endpoint(Some(config)).map_err(|e| Error::Io(e.to_string()))?;
    let host = crate::meet::Host { socket, cert: Arc::new(cert), key: Arc::new(key) };
    let introducer = options.introduce.clone();
    let addr = endpoint.local_addr().map_err(|e| Error::Io(e.to_string()))?;
    let character_names = options.character_names.as_deref().map(Claims::open).transpose().map_err(|e| Error::Io(e.to_string()))?;
    let wanted_enabled = options.world.wanted.unwrap_or(options.wanted);
    let mut initial_world = options.world;
    initial_world.wanted = Some(wanted_enabled);
    if let Some(m) = initial_world.max_wanted {
        initial_world.max_wanted = Some(m.min(crate::proto::MAX_WANTED_LEVEL));
    }
    let shared: Shared = Arc::new(Mutex::new(Hub {
        rules, bans, whitelist,
        watchers: Vec::new(),
        pressure: Pressure::default(),
        surge: Surge::default(),
        object_window: ObjectWindow::default(),
        take_refusals: Default::default(),
        pending_takes: Default::default(),
        script_grants: Default::default(),
        own_peds: false,
        anticheat: Arc::new(AtomicU8::new(options.anticheat as u8)),
        anticheat_ban: options.anticheat_ban.filter(|s| (1..=bans::LONGEST).contains(s)),
        player_ids: PlayerIds::new(RETAINED_PLAYER_IDS),
        player_sequences: std::collections::HashMap::new(),
        peers: Default::default(),
        interest: interest::Interest::new(options.sync),
        world: initial_world,
        world_at: Instant::now(),
        world_rest: 0,
        next_object: 1,
        grants: BTreeMap::new(),
        world_cars: BTreeMap::new(),
        population_director: None,
        world_peds: BTreeMap::new(),
        world_ped_changes: VecDeque::new(),
        road_keeper: None,
        road_cars: Default::default(),
        locked_cars: Default::default(),
        locked_trunks: Default::default(),
        robberies: Vec::new(),
        robbed: Vec::new(),
        contacts: Contacts::default(),
        forced_doors: Vec::new(),
        world_sync: world_sync::WorldSync::default(),
        objects: Default::default(),
        cull_blocks: HashMap::new(),
        traffic: Default::default(),
        aside: Vec::new(),
        lockdowns: BTreeMap::new(),
        object_relays: BTreeMap::new(),
        car_fuel: BTreeMap::new(),
        parked_fuel: BTreeMap::new(),
        car_fuel_changes: 0,
        script_looks: VecDeque::new(),
        script_looks_sent: Instant::now(),
        quiet_zones: Default::default(),
        start_zone: None,
        zone_wanted: BTreeMap::new(),
        wanted_events: VecDeque::new(),
        wanted_drain: Arc::default(),
        station: crate::station::Station::default(),
        station_audience: None,
        event_limit: options.event_limit,
        character_names,
        fluxer: options.fluxer.clone().map(Arc::new),
        resources: BTreeMap::new(),
        legacy: BTreeMap::new(),
        keyless: BTreeMap::new(),
        inline_pictures: BTreeMap::new(),
        pictures: BTreeMap::new(),
        pictures_of: BTreeMap::new(),
        levelless: BTreeMap::new(),
        needs_large_model_packs: Default::default(),
        needs_uncapped: Default::default(),
        pending_gates: Default::default(),
        areas: BTreeMap::new(),
        area_costs: BTreeMap::new(),
        with_models: Default::default(),
        held: options.held,
        console: options.console,
        discord: options.discord,
        script_cars: Default::default(),
        first_owners: Default::default(),
        wanted: wanted_enabled,
        resource_no_wanted: false,
        other_map: false,
        idle: options.idle,
        compact_voice: options.compact_voice,
        blasts: options.blasts.clone(),
        made_blasts: crate::blast::Bucket::new(crate::blast::MADE_LIMIT, Instant::now()),
        things: Default::default(),
        streams: Arc::default(),
        voice_policy: None,
        scripts: None,
        connecting: 0,
        last_attempt: 0,
        stopping: false,
    }));
    let log: Log = Arc::new(log);
    let hub2 = shared.clone();
    let log2 = log.clone();
    let stop = Arc::new(tokio::sync::Notify::new());
    let stopped = stop.clone();
    let sessions = Arc::new(());
    let serving = sessions.clone();
    let door = Door::default();
    let task = tokio::spawn(async move {
        let keeper = tokio::spawn(keep(hub2.clone(), log2.clone()));
        loop {
            let incoming = tokio::select! {
                biased;
                () = stopped.notified() => {
                    hub(&hub2).stopping = true;
                    endpoint.close(4u32.into(), STOPPED);
                    endpoint.wait_idle().await;
                    None
                }
                i = endpoint.accept() => i,
            };
            let Some(incoming) = incoming else { break };
            let (shared, log, max, builds) = (hub2.clone(), log2.clone(), options.max_players, options.builds);
            let introduce = options.introduce.clone();
            let roles = admins.clone();
            let serving = serving.clone();
            let waiting = door.wait(incoming.remote_address(), Instant::now());
            if waiting.shut {
                // Too many attempts from one address: nothing is started for this one.
                if waiting.say {
                    log2(format!(
                        "{}: too many attempts to connect from one address; the rest are left unanswered until it slows down",
                        incoming.remote_address()
                    ));
                }
                continue;
            }
            tokio::spawn(async move {
                let _serving = serving;
                let from = incoming.remote_address();
                let Some(came) = waiting.until(async { incoming.await }).await else { return };
                match came {
                    Ok(conn) => {
                        let meeting = conn
                            .handshake_data()
                            .and_then(|d| d.downcast::<quinn::crypto::rustls::HandshakeData>().ok())
                            .is_some_and(|h| h.protocol.as_deref() == Some(crate::meet::ALPN));
                        if meeting && let Some(i) = introduce {
                            drop(waiting);
                            // Who meets whom is no one's business: not logged.
                            let _ = i.serve(conn).await;
                            return;
                        }
                        if let Err(e) = serve(conn, waiting, shared, log.clone(), max, builds, roles).await {
                            log(format!("{from}: {e}"));
                        }
                    }
                    Err(e) => log(format!("{from}: handshake failed: {e}")),
                }
            });
        }
        keeper.abort();
    });
    Ok(Server { addr, fingerprint, task, hub: shared, log, host, introducer, stop, sessions })
}

/// Every second: who runs each group's population; every couple of
/// seconds: objects whose owner went far from them or spectates go to a player near them
/// (NPCs go away). Unoccupied world cars can also need a crew-capable owner.
/// Every minute: the world again.
async fn keep(shared: Shared, log: Log) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut wsync_flush = tokio::time::interval(Duration::from_millis(200));
    wsync_flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut world_sent = Instant::now();
    let mut next_pressure_report = world_sent;
    let mut object_since = world_sent;
    let mut odd = false;
    let mut ticks = 0u32;
    loop {
        tokio::select! {
            _ = wsync_flush.tick() => {
                hub(&shared).flush_world_sync_dirty();
                continue;
            }
            _ = tick.tick() => {}
        }
        ticks = ticks.wrapping_add(1);
        let now = Instant::now();
        if now >= next_pressure_report && hub(&shared).pressure.severe(now) {
            next_pressure_report = now + Duration::from_secs(60);
            log("most crowded connections are delayed: pacing routine movement".to_owned());
        }
        if ticks % RTTS_EVERY == 0 {
            hub(&shared).tell_rtts(None);
        }
        // World cars and world peds: made near a player, parked away from everyone.
        let now_step = Instant::now();
        let said = {
            let mut h = hub(&shared);
            if let Some(mut director) = h.population_director.take() {
                director.step(&mut h, now_step);
                h.population_director = Some(director);
            }
            h.step_world_cars(now_step)
        };
        for line in said { log(line); }
        let said = hub(&shared).step_world_peds(now_step);
        for line in said { log(line); }
        // Populations.
        let mut asides = Vec::new();
        let (told, drain) = {
            let mut h = hub(&shared);
            // One bounded zone-wide batch per second, even after a late
            // keeper tick. An object appears once and carries its latest set.
            if h.script_looks_sent.elapsed() >= Duration::from_secs(1) {
                h.script_looks_sent = Instant::now();
                for _ in 0..16 {
                    let Some(id) = h.script_looks.pop_front() else { break };
                    let Some(o) = h.objects.get(&id) else { continue };
                    let zone = h.zone_of(o.owner);
                    let update = ServerMsg::Object { object: o.clone() };
                    h.tell_zone(zone, 0, &update);
                }
            }
            h.sync_things();
            h.flush_pending_wanted();
            let now = Instant::now();
            h.keep_robberies(now);
            h.keep_doors(now);
            h.keep_world_sync(now);
            for (_, p) in h.peers.iter_still() { p.sync_radio(now); }
            h.keep_interest();
            h.listen_to_lines(now);
            for line in h.step_aside(now) { asides.push(line); }
            h.tell_station();
            // One who spectates runs no population for anyone: their place is
            // the watched player's, and their game shows that one's leader's.
            // Nor does a resource's spectator: their body is parked away from
            // what their feed follows.
            let at: Vec<(u32, [f32; 3])> = h.peers.iter().filter(|(_, p)| p.watching.is_none() && p.spectator.is_none()).filter_map(|(id, p)| p.pos.map(|q| (*id, q))).collect();
            let before: BTreeMap<u32, Option<u32>> = h.peers.iter().map(|(id, p)| (*id, p.population.and_then(|(l, _)| l))).collect();
            let cars: Vec<RideCar> = h.peers.iter().filter_map(|(id, p)| {
                let (model, driving, seat, at) = p.car?;
                (at.elapsed() < Duration::from_secs(2)).then_some((*id, p.pos?, model, driving, seat, p.seat_parent))
            }).collect();
            let mut groups = BTreeMap::new();
            let mut sources = BTreeMap::new();
            let zones: std::collections::BTreeSet<u32> = h.peers.values().map(|p| p.zone).collect();
            // No groups: every leader None, no followers.
            let zones = if h.own_peds { Default::default() } else { zones };
            // A quiet zone has no shared population: no leader there either.
            for zone in zones.into_iter().filter(|z| !h.quiet_zones.contains(z)) {
                let there: Vec<(u32, [f32; 3])> = at.iter().copied().filter(|(id, _)| h.zone_of(*id) == zone).collect();
                let local_cars: Vec<_> = cars.iter().copied().filter(|c| h.zone_of(c.0) == zone).collect();
                let riding = rides(&local_cars);
                let mut group = populations_riding(&there, &before, &riding);
                for (&id, p) in h.peers.iter().filter(|(_, p)| p.zone == zone) {
                    if let Some(t) = p.watching && let Some(&leader) = group.get(&t) {
                        group.insert(id, Some(leader.unwrap_or(t)));
                    }
                }
                if h.world.ambient {
                    sources.extend(population::sources(&h.peers, &group, &riding, now));
                }
                groups.extend(group);
            }
            // Only source IDs change the assignment. Positions are already
            // streamed. Include nearby sources whose 200 m scans overlap.
            let streets: Vec<_> = sources.iter().filter_map(|(&id, &source)| {
                let p = h.peers.get(&id)?;
                (id == source).then_some((id, p.zone, p.pos?))
            }).collect();
            let mut told = Vec::new();
            for (id, p) in h.peers.iter_still() {
                let leader = groups.get(id).copied().flatten();
                let followers = groups.values().filter(|l| **l == Some(*id)).count() as u32;
                let source = sources.get(id).copied();
                let adjacent: Vec<_> = source.zip(p.pos).into_iter().flat_map(|(own, here)| {
                    let zone = p.zone;
                    streets.iter().filter_map(move |&(other, z, at)| {
                        (other != own && zone == z && dist(here, at) <= RELEVANT).then_some(other)
                    })
                }).collect();
                if p.population != Some((leader, followers)) || p.population_source != source
                    || p.population_adjacent != adjacent {
                    p.population = Some((leader, followers));
                    p.population_source = source;
                    // This connection negotiated the assignment. Its replacement
                    // may have the same player ID but a different feature set.
                    p.population_adjacent.clone_from(&adjacent);
                    let _ = p.tx.send(ServerMsg::Population { leader, followers, source, adjacent });
                    if let Some(other) = source.or(leader).filter(|other| other != id) {
                        told.push((*id, other));
                    }
                }
            }
            (told, h.wanted_drain_if_pending())
        };
        if let Some(gate) = drain {
            drain_wanted_events(&shared, &gate);
        }
        for line in asides { log(line); }
        for (id, other) in told {
            log(format!("#{id} shows #{other}'s population"));
        }
        odd = !odd;
        if odd {
            continue;
        }
        let due = object_since.elapsed() >= Duration::from_secs(30);
        let mut registry = [0usize; 3]; // peds, parked vehicles, other vehicles
        let mut report = None;
        let mut gone_peds = Vec::new();
        let mut moved_cars = Vec::new();
        {
            let mut h = hub(&shared);
            let mut moved = Vec::new();
            let ids: Vec<u32> = h.objects.keys().copied().collect();
            // Count the fleet at most once this pass, only if a world car needs a new owner.
            let mut fleet = None;
            for id in ids {
                // Taken away with its driver this pass.
                let Some(o) = h.objects.get(&id) else { continue };
                let class = match o.kind {
                    ObjectKind::Ped => 0, ObjectKind::Vehicle if ambient(o) => 1, ObjectKind::Vehicle => 2,
                };
                if due { registry[class] += 1; }
                let owner_at = h.peers.get(&o.owner).and_then(|p| p.pos);
                // A spectator's camera is elsewhere: as an owner gone far, but
                // with nobody near to take it, it stays theirs.
                // The same for one whose line went dead: it goes on near someone else at once.
                let spectated = h.peers.get(&o.owner).is_some_and(|p| p.spectator.is_some() || p.line.silent(Instant::now()));
                if ambient(o) {
                    // A driven car goes with its driver.
                    if h.traffic.driver_of(id).is_some() { continue; }
                    if o.is_traffic() && h.traffic.left_unmanned(id, Instant::now()) { h.park_traffic(id); }
                    let Some(o) = h.objects.get(&id) else { continue };
                    let driving = o.kind == ObjectKind::Ped
                        && h.object_relays.get(&id).and_then(|r| r.said).is_some_and(said_driving);
                    let (far, reach) = npc_reach(driving);
                    // A parked car goes on with whoever stands by it, as when its
                    // owner leaves (`give_up`): it does not vanish before them.
                    let (far, reach) = if o.is_train() { npc_reach(true) } else if o.kind == ObjectKind::Vehicle { (PARKED_FAR, HANDOVER_NEAR) } else { (far, reach) };
                    let owner_far = owner_at.is_some_and(|p| dist(p, o.pos) > far);
                    if (owner_far || spectated) && !occupied_parked(&h, o) {
                        let (owner, at) = (o.owner, o.pos);
                        // It goes on in the game of whoever is still by it.
                        let near = h.nearest_unblocked(id, at, owner, h.zone_of(owner), false).filter(|n| h.peers[n].pos.is_some_and(|p| dist(p, at) <= reach));
                        match near {
                            Some(n) => {
                                let o = h.objects.get_mut(&id).expect("object");
                                o.assign_owner(n);
                                moved.push(o.clone());
                                moved.extend(h.traffic_follows(id));
                            }
                            None if !owner_far => {}
                            None => {
                                let kind = o.kind;
                                if let Some(car) = h.traffic.car_of(id) && h.remove_object(car).is_some() {
                                    bump(&mut h.object_window.removed, ObjectKind::Vehicle);
                                    gone_peds.push((owner, car));
                                }
                                h.remove_object(id);
                                bump(&mut h.object_window.removed, kind);
                                if due { registry[class] -= 1; }
                                gone_peds.push((owner, id));
                            }
                        }
                    }
                    continue;
                }
                if h.is_world_ped(id) || o.auto_place || (o.street.is_some() && !h.object_relays.contains_key(&id)) {continue}
                let owner_far = spectated || owner_at.is_some_and(|p| dist(p, o.pos) > HANDOVER_FAR);
                // A script can add crew after an older client made the empty car.
                // While a player is seated, keep the normal handover rules.
                let world_car = h.is_world_car(id);
                let needs_crew_holder = world_car
                    && !h.peers.get(&o.owner).is_some_and(|p| p.takes_world_peds)
                    && h.has_world_car_crew(id)
                    && h.riders(id).next().is_none();
                if (!owner_far && !needs_crew_holder) || owner_driving(&h, o) || (h.grants.contains_key(&id)
                    && h.peers.get(&o.owner).is_some_and(|p| p.seat_parent == Some(id)
                        && p.passenger_at.is_some_and(|at| at.elapsed() <= Duration::from_secs(2)))) {
                    continue;
                }
                let at = o.pos;
                let held = world_car.then(|| fleet.get_or_insert_with(|| h.held_world_cars()));
                let near = if let Some(counts) = held.as_deref() {
                    let reach = if needs_crew_holder { world_cars::KEEP_NEAR } else { HANDOVER_NEAR };
                    h.near_world_car(h.zone_of(o.owner), at, reach, o.owner, Some(counts), h.has_world_car_crew(id))
                } else {
                    h.nearest_for(at, o.owner, h.zone_of(o.owner), o.street.is_some(), None)
                        .filter(|n| h.peers[n].pos.is_some_and(|p| dist(p, at) <= HANDOVER_NEAR))
                };
                if let Some(n) = near {
                    if let Some(counts) = held {
                        if let Some(count) = counts.get_mut(&o.owner) {
                            *count = count.saturating_sub(1);
                        }
                        *counts.entry(n).or_default() += 1;
                    }
                    let o = h.objects.get_mut(&id).expect("object");
                    o.assign_owner(n);
                    moved.push(o.clone());
                    if h.is_world_car(id) {
                        moved.extend(h.sync_world_car_crew_deferred(id));
                    }
                }
            }
            // Publish handoffs and removals before a join can snapshot the new state.
            for o in moved {
                if !h.is_world_ped(o.id) {
                    bump(&mut h.object_window.transferred, o.kind);
                }
                if o.kind != ObjectKind::Ped { moved_cars.push((o.id, o.owner)); }
                h.tell_zone(h.zone_of(o.owner), 0, &ServerMsg::Object { object: o });
            }
            for (owner, object) in gone_peds {
                h.tell_zone(h.zone_of(owner), 0, &ServerMsg::Removed { object });
            }
            if due {
                let events = std::mem::take(&mut h.object_window);
                let elapsed = object_since.elapsed().as_secs();
                object_since = Instant::now();
                if events != ObjectWindow::default() { report = Some((elapsed, events)); }
            }
        }
        if let Some((seconds, events)) = report {
            log(format!("object registry: seconds={seconds} peds={} parked_vehicles={} other_vehicles={} event_pairs=[ped,vehicle] {events:?}", registry[0], registry[1], registry[2]));
        }
        for (id, owner) in moved_cars {
            log(format!("object {id} handed to #{owner}"));
        }
        if world_sent.elapsed() >= WORLD_EVERY {
            let lines: Vec<String> = hub(&shared).peers.iter().map(|(id, p)| {
                let stats = p.conn.stats();
                let l = stats.path;
                let (udp, kinds) = p.out.interval(stats.udp_tx.bytes);
                format!("#{id} udp_tx_B={udp} app_B[player,object,pose,npc_pose,voice,radio,thing,echo]={kinds:?} {} ms (least {}), {:.1} % lost, up to {:.1} Mbit/s", l.rtt.as_millis(), l.min_rtt.as_millis(),
                    100.0 * l.lost_packets as f64 / l.sent_packets.max(1) as f64, l.cwnd as f64 * 8e-6 / l.rtt.as_secs_f64().max(0.001))
            }).collect();
            if !lines.is_empty() { log(format!("lines: interval_s={:.2} {}", world_sent.elapsed().as_secs_f64(), lines.join("; "))); }
            if let Some(line) = crate::pose_change::take() { log(line); }
            world_sent = Instant::now();
            let h = hub(&shared);
            h.tell_world(h.world_now());
        }
    }
}

/// Who runs each player's population: `Some(leader)` for a player who shows
/// another's, `None` for one who runs their own. Players at `at` (id, place),
/// in id order the earliest first; `before` the last answer, kept while the
/// leader stays within [`POPULATION_LEAVE`] and still leads.
pub fn populations(at: &[(u32, [f32; 3])], before: &BTreeMap<u32, Option<u32>>) -> BTreeMap<u32, Option<u32>> {
    populations_riding(at, before, &BTreeMap::new())
}

/// A player in a car: id, place, model, driving, seat, shared car.
pub type RideCar = (u32, [f32; 3], u64, bool, i8, Option<u32>);

/// How far (m) a passenger's place may be from their driver's: a
/// passenger is placed by their own copy of the car, which can lag.
pub const RIDE_REACH: f32 = 40.0;

/// Who each passenger rides with: passenger -> driver. The driver of the
/// same shared car if there is one, else the nearest player driving the
/// same model within [`RIDE_REACH`] (a player's own car is no shared object).
pub fn rides(cars: &[RideCar]) -> BTreeMap<u32, u32> {
    let mut out = BTreeMap::new();
    for &(id, pos, model, driving, seat, parent) in cars {
        if driving || seat < 0 { continue; }
        let drivers = cars.iter().filter(|c| c.0 != id && c.3 && c.2 == model);
        let same_car = parent.and_then(|p| drivers.clone().find(|c| c.5 == Some(p)));
        let nearest = drivers.filter(|c| dist(c.1, pos) <= RIDE_REACH).min_by(|a, b| dist(a.1, pos).total_cmp(&dist(b.1, pos)));
        if let Some(d) = same_car.or(nearest) {
            out.insert(id, d.0);
        }
    }
    out
}

/// [`populations`], with passengers (`rides`: passenger -> driver) showing
/// their driver's population: the driver drives through it first hand, so
/// the cars a passenger sees are the ones their driver saw. A passenger who
/// joined first used to lead, and the shared car then met traffic on the
/// passenger's screen that its driver never had (2026-12-11).
pub fn populations_riding(at: &[(u32, [f32; 3])], before: &BTreeMap<u32, Option<u32>>, rides: &BTreeMap<u32, u32>) -> BTreeMap<u32, Option<u32>> {
    let here = |id: &u32| at.iter().any(|(p, _)| p == id);
    let riding = |id: &u32| rides.get(id).is_some_and(here);
    let mut out = populations_of(&at.iter().copied().filter(|(id, _)| !riding(id)).collect::<Vec<_>>(), before);
    for (id, _) in at.iter().filter(|(id, _)| riding(id)) {
        let driver = rides[id];
        out.insert(*id, Some(out.get(&driver).copied().flatten().unwrap_or(driver)));
    }
    out
}

fn populations_of(at: &[(u32, [f32; 3])], before: &BTreeMap<u32, Option<u32>>) -> BTreeMap<u32, Option<u32>> {
    let mut sorted = at.to_vec();
    sorted.sort_by_key(|(id, _)| *id);
    let mut leaders: Vec<(u32, [f32; 3])> = Vec::new();
    let mut out = BTreeMap::new();
    for (id, pos) in sorted {
        let kept = before.get(&id).copied().flatten().and_then(|l| leaders.iter().find(|(lid, _)| *lid == l)).filter(|(_, lp)| dist(*lp, pos) <= POPULATION_LEAVE);
        let joined = kept.or_else(|| leaders.iter().find(|(_, lp)| dist(*lp, pos) <= POPULATION_JOIN));
        match joined {
            Some((l, _)) => {
                out.insert(id, Some(*l));
            }
            None => {
                leaders.push((id, pos));
                out.insert(id, None);
            }
        }
    }
    out
}

/// Tells everyone but `except` (0: everyone).
fn broadcast(shared: &Shared, except: u32, msg: &ServerMsg) {
    let mut once = reliable::Once::new(msg);
    for (id, p) in &hub(shared).peers {
        if *id != except {
            once.send(&p.tx);
        }
    }
}

/// What is left of a player's allowance ([`Limit`]).
struct Allowance {
    limit: Option<Limit>,
    left: f32,
    at: Instant,
    /// When the player was last told they are over it.
    told: Option<Instant>,
}

impl Allowance {
    fn new(limit: Option<Limit>) -> Self {
        Allowance { limit, left: limit.map_or(0.0, |l| l.burst), at: Instant::now(), told: None }
    }

    /// Takes one message's worth, if there is one.
    fn take(&mut self) -> bool {
        self.take_many(1.0)
    }

    /// Takes `amount` message units, if they are available.
    fn take_many(&mut self, amount: f32) -> bool {
        let Some(limit) = self.limit else { return true };
        let now = Instant::now();
        let grown = now.duration_since(self.at).as_secs_f32() / limit.every.as_secs_f32().max(0.001);
        self.left = (self.left + grown).min(limit.burst);
        self.at = now;
        // Spending a full burst must remain possible with a small custom limit.
        if limit.burst <= 0.0 { return false; }
        let amount = amount.min(limit.burst);
        if self.left >= amount {
            self.left -= amount;
            true
        } else {
            false
        }
    }

    /// Whether to tell the player again that they are over (once in 5 s).
    fn tell(&mut self) -> bool {
        let tell = self.told.is_none_or(|t| t.elapsed() > Duration::from_secs(5));
        if tell {
            self.told = Some(Instant::now());
        }
        tell
    }
}

fn valid_event_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_EVENT_NAME_BYTES
        && name.chars().all(|c| !c.is_control())
}

// Leave room for the resource queue entry and channel bookkeeping in
// one 256 KiB share. Waiting cannot make an oversized item fit.
const MAX_SCRIPT_BODY: usize = 255 * 1024;
fn script_message_tokens(message: &ClientMsg) -> Option<f32> {
    let bytes = serde_json::to_vec(message).map_or(crate::proto::MAX_MESSAGE, |body| body.len());
    (bytes <= MAX_SCRIPT_BODY).then(|| bytes.div_ceil(SCRIPT_MESSAGE_BYTES_PER_TOKEN).max(1) as f32)
}

#[cfg(test)]
mod script_admission_tests {
    use super::*;

    #[test]
    fn player_events_have_bounded_names_and_byte_costs() {
        assert!(valid_event_name("chat:message"));
        assert!(valid_event_name(&"x".repeat(MAX_EVENT_NAME_BYTES)));
        assert!(!valid_event_name(""));
        assert!(!valid_event_name("forged\nline"));
        assert!(!valid_event_name(&"x".repeat(MAX_EVENT_NAME_BYTES + 1)));

        let small = ClientMsg::Event {
            name: "chat:message".into(),
            args: vec!["hello".into()],
        };
        let large = ClientMsg::Event {
            name: "chat:message".into(),
            args: vec!["x".repeat(SCRIPT_MESSAGE_BYTES_PER_TOKEN).into()],
        };
        assert_eq!(script_message_tokens(&small), Some(1.0));
        assert!(script_message_tokens(&large).unwrap() > 1.0);
    }

    #[test]
    fn scripts_can_spend_a_small_burst_but_cannot_exceed_the_queue_share() {
        let mut a = Allowance::new(Some(Limit { burst: 2., every: Duration::from_secs(60) }));
        assert!(a.take_many(16.));
        assert!(!a.take_many(16.));
        let large = ClientMsg::Event { name: "example".into(), args: vec!["x".repeat(MAX_SCRIPT_BODY).into()] };
        assert_eq!(script_message_tokens(&large), None);
    }
}

/// How many deaths one player's resources hear of: a burst, then a slow trickle.
const DEATH_LIMIT: Limit = Limit { burst: 4.0, every: Duration::from_millis(500) };

/// Which deaths and respawns of one player the resources are told of. Only a
/// change of state is passed on, and a death only within [`DEATH_LIMIT`]. While
/// the player stays connected, a respawn follows every death that was passed on
/// and never anything else, so the resources never think a connected player is
/// still dead.
struct Deaths {
    told: bool,
    /// The game's respawn came while a script kept the player down (a
    /// death taken back where they lie): the resources hear it when the
    /// player is let up, not while their copy still lies on every screen.
    held: bool,
    allowance: Allowance,
}

impl Deaths {
    fn new() -> Self {
        Deaths { told: false, held: false, allowance: Allowance::new(Some(DEATH_LIMIT)) }
    }

    /// Whether the resources hear of this death. Another death while a
    /// respawn is held is the same one to them: its own respawn ends it.
    fn died(&mut self) -> bool {
        if self.told {
            self.held = false;
            return false;
        }
        if !self.allowance.take() {
            return false;
        }
        self.told = true;
        true
    }

    /// Whether the resources hear of this respawn now. `down`: a script
    /// keeps the player down (their state says so), so it waits for [`Self::let_up`].
    fn respawned(&mut self, down: bool) -> bool {
        if down && self.told {
            self.held = true;
            return false;
        }
        self.held = false;
        std::mem::take(&mut self.told)
    }

    /// The player is let up: whether the resources hear the respawn held for it now.
    fn let_up(&mut self) -> bool {
        std::mem::take(&mut self.held) && std::mem::take(&mut self.told)
    }
}

#[test]
fn deaths_told_in_pairs_and_within_the_limit() {
    let mut d = Deaths::new();
    // A normal death and respawn both arrive.
    assert!(d.died());
    assert!(d.respawned(false));
    // A respawn of a death nobody was told of, and a repeated death, are no change.
    assert!(!d.respawned(false));
    assert!(d.died());
    assert!(!d.died());
    assert!(d.respawned(false));
    assert!(!d.respawned(false));
    // A flood of deaths and respawns: only the burst is told, and every death told gets its respawn.
    let mut d = Deaths::new();
    let (mut deaths, mut respawns) = (0, 0);
    for _ in 0..1000 {
        deaths += d.died() as u32;
        respawns += d.respawned(false) as u32;
    }
    assert!((DEATH_LIMIT.burst as u32..=DEATH_LIMIT.burst as u32 + 1).contains(&deaths), "{deaths}");
    assert_eq!(deaths, respawns);
    // Out of allowance, a death is not told, so its respawn is not either.
    let mut d = Deaths::new();
    d.allowance.left = 0.0;
    assert!(!d.died());
    assert!(!d.respawned(false));
}

#[test]
fn a_respawn_while_kept_down_is_told_when_let_up() {
    let mut d = Deaths::new();
    // A death taken back where they lie, kept down: not yet.
    assert!(d.died());
    assert!(!d.respawned(true));
    assert!(d.let_up(), "let up: told now");
    let mut d = Deaths::new();
    assert!(d.died());
    assert!(!d.respawned(true));
    // Dead again while down, taken back again: still the one death.
    assert!(!d.died());
    assert!(!d.respawned(true));
    assert!(d.let_up(), "let up: the respawn now");
    assert!(!d.let_up() && !d.respawned(false), "once");
    // Let up while dead (no respawn held): the respawn is told as it comes.
    assert!(d.died());
    assert!(!d.let_up());
    assert!(d.respawned(false));
    // Held, then dead again and let up while dead: nothing until the respawn.
    assert!(d.died());
    assert!(!d.respawned(true));
    assert!(!d.died());
    assert!(!d.let_up());
    assert!(d.respawned(false));
    // Kept down with no death at all: a respawn of nothing is still nothing.
    assert!(!d.respawned(true) && !d.let_up());
}

/// The least time between two [`Scripts::fired`] calls for one player.
pub const FIRED_EVERY: Duration = Duration::from_millis(250);

/// A player's shot as the resources hear it ([`Scripts::fired`]): what their
/// game's states said, not proof.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    /// The weapon in hand (a hash), 0 for none known.
    pub weapon: u64,
    /// Where the player is.
    pub at: [f32; 3],
    /// The point aimed at, on foot only; `None` when their game gave none.
    pub aim: Option<[f32; 3]>,
    /// Their state says they are in a vehicle.
    pub in_car: bool,
    /// The states with a shot in them since the last call, this one included.
    pub count: u32,
}

/// Whether a shot at `now` is told: none was yet, or the last told one is at
/// least [`FIRED_EVERY`] back.
pub fn fired_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|at| now.saturating_duration_since(at) >= FIRED_EVERY)
}

/// The shots of one player the resources are told of: at most one in
/// [`FIRED_EVERY`], the states that came between folded into its count.
#[derive(Default)]
struct Firing {
    last: Option<Instant>,
    folded: u32,
}

impl Firing {
    /// What the resources hear of `state` (the one just kept, `alive` as the
    /// server holds it): `None` for no shot, a dead player or a shot folded
    /// into the next call.
    fn state(&mut self, state: &PlayerState, alive: bool, now: Instant) -> Option<Shot> {
        use crate::proto::flags::{IN_VEHICLE, SHOOTING};
        if !alive || state.flags & SHOOTING == 0 {
            return None;
        }
        self.folded = self.folded.saturating_add(1);
        if !fired_due(self.last, now) {
            return None;
        }
        self.last = Some(now);
        let in_car = state.flags & IN_VEHICLE != 0;
        Some(Shot {
            weapon: state.weapon,
            at: state.pos,
            // A seated player's aim is a place only in the drive-by form (as `counts_a_shot`).
            aim: ((!in_car || state.vehicle_damage.is_some()) && state.aim != [0.0; 3])
                .then_some(state.aim),
            in_car,
            count: std::mem::take(&mut self.folded),
        })
    }
}

#[cfg(test)]
mod firing_tests {
    use super::*;
    use crate::proto::flags::{DEAD, IN_VEHICLE, SHOOTING};

    fn shooting(flags: u16) -> PlayerState {
        PlayerState { flags: SHOOTING | flags, weapon: 7, pos: [1.0, 2.0, 3.0], health: 100, ..PlayerState::default() }
    }

    #[test]
    fn a_shot_is_due_once_the_gap_has_passed() {
        let t = Instant::now();
        assert!(fired_due(None, t));
        assert!(!fired_due(Some(t), t));
        assert!(!fired_due(Some(t), t + FIRED_EVERY - Duration::from_millis(1)));
        assert!(fired_due(Some(t), t + FIRED_EVERY));
        // A clock that reads earlier than the last shot waits, never fires.
        assert!(!fired_due(Some(t + FIRED_EVERY), t));
    }

    #[test]
    fn shots_between_calls_are_folded_into_the_next() {
        let (mut f, t) = (Firing::default(), Instant::now());
        let first = f.state(&shooting(0), true, t).expect("the first shot is told");
        assert_eq!((first.weapon, first.at, first.count), (7, [1.0, 2.0, 3.0], 1));
        assert_eq!(f.state(&shooting(0), true, t + Duration::from_millis(100)), None);
        let next = f.state(&shooting(0), true, t + Duration::from_millis(260)).expect("260 ms on");
        assert_eq!(next.count, 2);
        // A state with no shot in it is nothing, and folds nothing.
        assert_eq!(f.state(&PlayerState::default(), true, t + Duration::from_secs(5)), None);
        assert_eq!(f.state(&shooting(0), true, t + Duration::from_secs(6)).map(|s| s.count), Some(1));
    }

    #[test]
    fn automatic_fire_gives_four_a_second() {
        let (mut f, t) = (Firing::default(), Instant::now());
        let (mut told, mut counted) = (0, 0);
        // A state every 50 ms for 3 s.
        for i in 0..60 {
            if let Some(s) = f.state(&shooting(0), true, t + Duration::from_millis(50 * i)) {
                told += 1;
                counted += s.count;
            }
        }
        assert_eq!(told, 12);
        // None is lost: what was not told yet waits to be told with the next.
        assert_eq!(counted + f.folded, 60);
    }

    #[test]
    fn a_dead_player_fires_nothing_and_folds_nothing() {
        let (mut f, t) = (Firing::default(), Instant::now());
        assert_eq!(f.state(&shooting(DEAD), false, t), None);
        let s = f.state(&shooting(0), true, t).expect("alive again");
        assert_eq!(s.count, 1);
    }

    #[test]
    fn the_aim_is_given_on_foot_only_and_not_when_zero() {
        let (mut f, t) = (Firing::default(), Instant::now());
        let mut on_foot = shooting(0);
        on_foot.aim = [4.0, 5.0, 6.0];
        assert_eq!(f.state(&on_foot, true, t).map(|s| (s.aim, s.in_car)), Some((Some([4.0, 5.0, 6.0]), false)));
        assert_eq!(f.state(&shooting(0), true, t + FIRED_EVERY).map(|s| s.aim), Some(None));
        let mut seated = shooting(IN_VEHICLE);
        seated.aim = [4.0, 5.0, 6.0];
        assert_eq!(f.state(&seated, true, t + FIRED_EVERY * 2).map(|s| (s.aim, s.in_car)), Some((None, true)));
        // A drive-by: the aim is a place.
        seated.vehicle_damage = Some([1.0, 0.0, 65_536.0]);
        assert_eq!(
            f.state(&seated, true, t + FIRED_EVERY * 3)
                .map(|s| (s.aim, s.in_car)),
            Some((Some([4.0, 5.0, 6.0]), true))
        );
    }
}

// Audience selection updates the relay even when nobody listens. Each peer is
// marked with the form it takes states in; each form is made at most once.
fn relay_to<T>(
    audience: Vec<(T, Form)>,
    encode: impl FnOnce() -> Vec<u8>,
    send: impl Fn(T, bytes::Bytes),
) {
    if audience.is_empty() {
        return;
    }
    let bytes = bytes::Bytes::from(encode());
    let wants = |form| audience.iter().any(|(_, f)| *f == form);
    let wants_short = wants(Form::Short);
    let wants_brief = wants_short || wants(Form::Brief);
    let brief = wants_brief
        .then(|| crate::compact_state::brief(&bytes))
        .flatten()
        .map(bytes::Bytes::from);
    let short = brief.as_deref().filter(|_| wants_short)
        .and_then(crate::compact_state::short).map(bytes::Bytes::from);
    let compact = (wants(Form::Compact) || (wants_brief && brief.is_none()))
        .then(|| crate::compact_state::pack(&bytes))
        .flatten()
        .map(bytes::Bytes::from);
    for (peer, form) in audience {
        match (form, &brief) {
            (Form::Legacy, _) => send(peer, bytes.clone()),
            (Form::Short, Some(state)) => send(peer, short.as_ref().unwrap_or(state).clone()),
            (Form::Brief, Some(state)) => send(peer, state.clone()),
            _ => send(peer, compact.as_ref().unwrap_or(&bytes).clone()),
        }
    }
}

/// Strip each unnegotiated extension independently, including a shot while
/// leaving a car. Keep the original allocation for the common all-current
/// audience and use the crowd relay's normal compression for every group.
fn relay_player(mut audience: Vec<(Outbox, Form)>, id: u32, state: PlayerState) {
    fn deliver(audience: Vec<(Outbox, Form)>, id: u32, state: PlayerState) {
        if audience.is_empty() { return; }
        let kind = Kind::State(Thing::Player(id), said(&state));
        relay_to(audience, || Datagram::State { from: id, state }.encode(),
            |o, out| o.send(kind, out));
    }

    fn by_weapon(mut audience: Vec<(Outbox, Form)>, id: u32, state: PlayerState) {
        if state.vehicle_damage.is_some() {
            let old = audience.extract_if(.., |(o, _)| !o.takes_drive_by()).collect();
            deliver(old, id, crate::drive_by::legacy(state));
        }
        deliver(audience, id, state);
    }

    if state.boarding.is_some() {
        let old = audience.extract_if(.., |(o, _)| !o.takes_boarding()).collect();
        by_weapon(old, id, PlayerState { boarding: None, ..state });
    }
    by_weapon(audience, id, state);
}

#[test]
fn relay_encodes_once_only_with_listeners() {
    use std::cell::Cell;
    let count = Cell::new(0);
    let encode = || {
        count.set(count.get() + 1);
        vec![42]
    };
    relay_to(Vec::<(u8, Form)>::new(), encode, |_, _| unreachable!());
    assert_eq!(count.get(), 0);
    let sum = Cell::new(0);
    relay_to(
        vec![(1, Form::Legacy), (2, Form::Compact), (4, Form::Brief)],
        encode,
        |id, bytes| {
            // Not a state: compact and brief peers get it as it is.
            assert_eq!(bytes.as_ref(), &[42]);
            sum.set(sum.get() + id);
        },
    );
    assert_eq!((count.get(), sum.get()), (1, 7));
    // An old game gets the legacy form, one without `independent_states` the
    // compact one as before, a new one the independent brief form.
    let state = Datagram::State {
        from: 3,
        state: PlayerState {
            model: 1,
            seat: crate::NO_SEAT,
            ..Default::default()
        },
    };
    relay_to(
        vec![
            (Form::Legacy, Form::Legacy),
            (Form::Compact, Form::Compact),
            (Form::Brief, Form::Brief),
            (Form::Short, Form::Short),
        ],
        || state.encode(),
        |form, bytes| {
            let tag = match form {
                Form::Legacy => 1,
                Form::Compact => 0x82,
                Form::Brief => 0x89,
                Form::Short => 0x8b,
            };
            assert_eq!(bytes[0], tag);
            let legacy = crate::compact_state::read_any(&bytes)
                .unwrap_or(bytes.to_vec());
            assert_eq!(Datagram::decode(&legacy), Some(state));
        },
    );
    // Both independent formats fall back to compact on an unsupported state.
    let odd = Datagram::State {
        from: 3,
        state: PlayerState {
            heading: 400.0,
            seat: crate::NO_SEAT,
            ..Default::default()
        },
    };
    relay_to(
        vec![(0, Form::Brief), (1, Form::Short)],
        || odd.encode(),
        |_, bytes| assert_eq!(bytes[0], 0x82),
    );
}
/// A `"phone"` channel always hears its members, as `"talk"` does, and they hear one
/// another as over a phone. A frame its Radio key opens to a shared radio channel is heard
/// over the radio; a `"talk"` channel and those only near hear it plain.
#[test]
fn a_frame_is_heard_over_the_channel_that_carries_it() {
    use crate::proto::VoiceEffect::{Phone as OverPhone, Radio as OverRadio};
    use VoiceHow::{Listen, Phone, Radio, Talk};
    assert_eq!(VoiceHow::parse("phone"), Some(Phone));
    let (net, call, room) = (1, 2, 3);
    let caller = [(net, Radio), (call, Phone), (room, Talk)];
    let (on_net, on_call, in_room) = ([(net, Listen)], [(call, Phone)], [(room, Talk)]);
    assert!(channel_carries(&caller, &on_call, None), "a call hears without a key");
    assert_eq!(heard_over(&caller, &on_call, None), Some(OverPhone));
    assert_eq!(heard_over(&caller, &on_call, Some(VoiceKey::Radio)), Some(OverPhone), "not on the net");
    assert_eq!(heard_over(&caller, &on_net, Some(VoiceKey::Radio)), Some(OverRadio));
    assert_eq!(heard_over(&caller, &on_net, Some(VoiceKey::Radio2)), None, "another key's net");
    assert_eq!(heard_over(&caller, &on_net, None), None, "no key: near only, plain");
    assert_eq!(heard_over(&caller, &in_room, None), None);
    assert_eq!(heard_over(&caller, &[], Some(VoiceKey::Radio)), None, "near only");
    // On the net and the call both: the key held, the radio is the one that carries it.
    let both = [(net, Listen), (call, Phone)];
    assert_eq!(heard_over(&caller, &both, Some(VoiceKey::Radio)), Some(OverRadio));
    assert_eq!(heard_over(&caller, &both, None), Some(OverPhone));
    // The listener's own word does not matter, only the talker's.
    assert_eq!(heard_over(&[(call, Talk)], &[(call, Phone)], None), None);
}

/// The pattern the docs give for several radios on one Radio key: the chosen
/// channel by `"radio"`, the rest by `"listen"`.
#[test]
fn one_radio_key_reaches_only_the_chosen_channel() {
    use VoiceHow::{Listen, Radio, Talk};
    let (police, ems) = (1, 2);
    let officer = [(police, Radio), (ems, Listen)];
    let on_police = [(police, Talk)];
    let on_ems = [(ems, Talk)];
    let key = Some(VoiceKey::Radio);
    assert!(
        channel_carries(&officer, &on_police, key),
        "the key reaches the chosen net"
    );
    assert!(
        !channel_carries(&officer, &on_ems, key),
        "and not the one they only listen to"
    );
    assert!(
        !channel_carries(&officer, &on_police, None),
        "no key, no one"
    );
    assert!(!channel_carries(&officer, &on_ems, None));
    // They still hear both: every word hears the whole channel.
    assert!(channel_carries(&on_police, &officer, None));
    assert!(channel_carries(&on_ems, &officer, None));
    // Switching the choice is a join with the other words.
    let switched = [(police, Listen), (ems, Radio)];
    assert!(!channel_carries(&switched, &on_police, key));
    assert!(channel_carries(&switched, &on_ems, key));
    assert!(on_radio(&officer, VoiceKey::Radio) && on_radio(&switched, VoiceKey::Radio));
}

/// Two keys, a net each, at once: each key reaches only the nets the talker is on by its word,
/// and neither one carries the other's.
#[test]
fn each_radio_key_reaches_only_its_own_channels() {
    use VoiceHow::{Listen, Radio, Radio2, Talk};
    let (crew, site, other) = (1, 2, 3);
    let driver = [(crew, Radio), (site, Radio2), (other, Listen)];
    let (on_crew, on_site, on_other) = ([(crew, Talk)], [(site, Talk)], [(other, Talk)]);
    let (first, second) = (Some(VoiceKey::Radio), Some(VoiceKey::Radio2));
    assert!(
        channel_carries(&driver, &on_crew, first) && !channel_carries(&driver, &on_site, first)
    );
    assert!(
        channel_carries(&driver, &on_site, second) && !channel_carries(&driver, &on_crew, second)
    );
    for key in [first, second, None] {
        assert!(
            !channel_carries(&driver, &on_other, key),
            "a listen channel hears no key"
        );
    }
    assert!(
        !channel_carries(&driver, &on_crew, None) && !channel_carries(&driver, &on_site, None),
        "no key, no one"
    );
    // A channel the talker is on by the other key's word is not reached: one word, one key.
    assert!(!channel_carries(&[(crew, Radio2)], &on_crew, first));
    assert!(!channel_carries(&[(crew, Radio)], &on_crew, second));
    // They hear both whatever the key: every word hears the whole channel.
    assert!(channel_carries(&on_crew, &driver, None) && channel_carries(&on_site, &driver, None));
    assert!(on_radio(&driver, VoiceKey::Radio) && on_radio(&driver, VoiceKey::Radio2));
    assert!(
        !on_radio(&[(1, Radio)], VoiceKey::Radio2) && !on_radio(&[(1, Radio2)], VoiceKey::Radio)
    );
    // A talk channel is reached by either key.
    assert!(
        channel_carries(&[(crew, Talk)], &on_crew, first)
            && channel_carries(&[(crew, Talk)], &on_crew, second)
    );
}

#[test]
fn a_channel_carries_a_frame_by_the_talkers_word() {
    use VoiceHow::{Listen, Radio, Radio2, Talk};
    let key = Some(VoiceKey::Radio);
    // (the talker's word, the key the frame was sent with, whether it reaches a member of the channel)
    for (how, sent, reaches) in [
        (Talk, None, true),
        (Talk, key, true),
        (Radio, None, false),
        (Radio, key, true),
        (Listen, None, false),
        (Listen, key, false),
    ] {
        // Whatever word the listener is on the channel by, it hears.
        for theirs in [Talk, Radio, Radio2, Listen] {
            assert_eq!(
                channel_carries(&[(1, how)], &[(1, theirs)], sent),
                reaches,
                "{how:?} {sent:?} to {theirs:?}"
            );
            assert!(
                !channel_carries(&[(1, how)], &[(2, theirs)], sent),
                "another channel"
            );
        }
    }
    // The channel the frame goes by is one they share, in the word that carries it.
    let talker = [(1, Radio), (2, Talk), (3, Listen)];
    assert!(
        channel_carries(&talker, &[(2, Listen)], None),
        "a talk channel, key or no key"
    );
    assert!(
        !channel_carries(&talker, &[(1, Talk), (3, Talk)], None),
        "not by radio or listen entries"
    );
    assert!(
        channel_carries(&talker, &[(1, Talk), (3, Talk)], key),
        "with the key, by the radio one"
    );
    assert!(
        !channel_carries(&talker, &[(3, Radio)], key),
        "never by the listen entry"
    );
    assert!(!channel_carries(&[], &[(1, Talk)], key) && !channel_carries(&talker, &[], key));
    let radio = VoiceKey::Radio;
    assert!(
        on_radio(&talker, radio)
            && !on_radio(&[(1, Talk), (2, Listen)], radio)
            && !on_radio(&[], radio)
    );
    assert_eq!(
        [
            "talk", "radio", "radio2", "listen", "Radio", "radio3", "", "scan"
        ]
        .map(VoiceHow::parse),
        [
            Some(Talk),
            Some(Radio),
            Some(Radio2),
            Some(Listen),
            None,
            None,
            None,
            None
        ]
    );
}

#[test]
fn the_radio_key_is_live_only_with_the_bit_and_a_radio_channel() {
    use VoiceHow::{Listen, Radio, Talk};
    let (old, new) = (
        crate::world::COMPACT_POSE | crate::world::COMPACT_STATE,
        crate::world::offer().unwrap(),
    );
    assert_eq!(new & crate::world::RADIO_VOICE, crate::world::RADIO_VOICE);
    // A client from before the bit, on a radio channel: not told, and its radio frames are dropped.
    let key = VoiceKey::Radio;
    assert!(!radio_live(old, &[(1, Radio)], key) && !radio_live(0, &[(1, Radio)], key));
    assert!(radio_live(new, &[(1, Talk), (2, Radio)], key));
    assert!(!radio_live(new, &[(1, Talk), (2, Listen)], key) && !radio_live(new, &[], key));
}

#[test]
fn the_second_radio_key_is_live_only_with_its_own_bit_and_a_radio2_channel() {
    use VoiceHow::{Radio, Radio2, Talk};
    let (first, second) = (VoiceKey::Radio, VoiceKey::Radio2);
    let new = crate::world::offer().unwrap();
    assert_eq!(new & crate::world::RADIO2_VOICE, crate::world::RADIO2_VOICE);
    // A client from before the second key: the first still works, the second never does.
    let old = new & !crate::world::RADIO2_VOICE;
    assert!(radio_live(old, &[(1, Radio)], first));
    assert!(
        !radio_live(old, &[(1, Radio2)], second),
        "an old client on a radio2 channel: not told, frames dropped"
    );
    assert!(
        !radio_live(crate::world::RADIO2_VOICE, &[(1, Radio)], first),
        "the bits are separate"
    );
    // Each key needs a channel by its own word.
    assert!(radio_live(new, &[(1, Radio2)], second) && !radio_live(new, &[(1, Radio2)], first));
    assert!(radio_live(new, &[(1, Radio)], first) && !radio_live(new, &[(1, Radio)], second));
    assert!(
        !radio_live(new, &[(1, Talk)], second)
            && !radio_live(new, &[], second)
            && !radio_live(0, &[(1, Radio2)], second)
    );
}

#[test]
fn a_player_is_told_about_their_radio_at_most_twice_a_second() {
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let mut tell = RadioTell::default();
    assert_eq!(
        tell.due((false, false), at(0)),
        None,
        "nothing to say of a radio they never had"
    );
    assert_eq!(
        tell.due((true, false), at(1)),
        Some((true, false)),
        "told at once the first time"
    );
    assert_eq!(tell.due((true, false), at(2)), None, "not twice");
    // A script that changes the word every frame: the changes wait, and the last state is what is told.
    for ms in 3..400 {
        assert_eq!(tell.due((ms % 2 == 0, false), at(ms)), None, "{ms}");
    }
    assert_eq!(
        tell.due((true, false), at(401)),
        None,
        "back to what they were told: nothing to say"
    );
    assert_eq!(tell.due((false, false), at(450)), None, "inside the window");
    assert_eq!(
        tell.due((false, false), at(501)),
        Some((false, false)),
        "once the window has passed"
    );
    assert_eq!(tell.due((false, false), at(5000)), None);
    assert_eq!(
        tell.due((true, false), at(5000)),
        Some((true, false)),
        "a change long after is told at once"
    );
    // The second key is told with the first, in one message, and by the same limit.
    assert_eq!(tell.due((true, true), at(5100)), None, "inside the window");
    assert_eq!(tell.due((true, true), at(5600)), Some((true, true)));
    assert_eq!(
        tell.due((false, true), at(6200)),
        Some((false, true)),
        "one key off, the other on"
    );
    assert_eq!(tell.due((false, true), at(9000)), None, "not twice");
}

#[test]
fn a_listener_hears_the_nearest_talkers_whoever_they_are() {
    let now = Instant::now();
    let mut heard = Vec::new();
    for id in 1..=VOICE_TALKERS as u32 {
        assert!(take_talker_slot(&mut heard, id, id as f32, now), "talker {id} fits");
    }
    // A far talker (on a channel, say) does not displace anyone nearer.
    assert!(!take_talker_slot(&mut heard, 99, 500.0, now));
    assert_eq!(heard.len(), VOICE_TALKERS);
    // A nearer one takes the place of the farthest.
    assert!(take_talker_slot(&mut heard, 98, 0.5, now));
    assert!(heard.iter().all(|(id, ..)| *id != VOICE_TALKERS as u32));
    // The same talker's next frame keeps its one place.
    assert!(take_talker_slot(&mut heard, 98, 0.6, now));
    assert_eq!(heard.iter().filter(|(id, ..)| *id == 98).count(), 1);
    // A talker silent for a second makes room.
    let later = now + Duration::from_millis(1100);
    assert!(take_talker_slot(&mut heard, 99, 500.0, later));
    assert_eq!(heard.len(), 1);
}

fn send_to(shared: &Shared, to: u32, msg: ServerMsg) -> bool {
    hub(shared).peers.get(&to).is_some_and(|p| p.tx.send(msg).is_ok())
}

/// Tells the client why it is turned away and waits (a little) for it to
/// have read that before closing.
/// An attempt the scripts were asked about ([`Scripts::connecting`]): they
/// hear how it ends, [`Attempt::joined`] or, when dropped first,
/// [`Scripts::connect_ended`].
struct Attempt {
    scripts: Arc<dyn Scripts>,
    number: u32,
    told: bool,
}

impl Attempt {
    fn joined(mut self, player: &PlayerInfo) {
        self.told = true;
        self.scripts.joined_after(player, Some(self.number));
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        if !self.told {
            self.scripts.connect_ended(self.number);
        }
    }
}

/// The resources' answer about a joining player ([`Scripts::connecting`]):
/// `Err(why)` refuses them. A game that goes while it waits is refused too.
/// `Ok(None)` when there are no scripts to ask.
async fn ask_scripts(shared: &Shared, conn: &quinn::Connection, mut who: Joining) -> Result<Option<Attempt>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let attempt = {
        let mut h = hub(shared);
        let Some(scripts) = h.scripts.clone() else { return Ok(None) };
        if h.connecting >= CONNECTING_AT_ONCE {
            return Err(crate::proto::JOINING_BUSY.into());
        }
        h.connecting += 1;
        h.last_attempt = h.last_attempt.wrapping_add(1).max(1);
        who.attempt = h.last_attempt;
        drop(h);
        let attempt = Attempt { scripts: scripts.clone(), number: who.attempt, told: false };
        scripts.connecting(who, tx);
        attempt
    };
    // Counted out however this ends, also when the join task is dropped.
    struct Waits<'a>(&'a Shared);
    impl Drop for Waits<'_> {
        fn drop(&mut self) {
            hub(self.0).connecting -= 1;
        }
    }
    let _waits = Waits(shared);
    let answer = tokio::select! {
        answer = tokio::time::timeout(CONNECTING_WAIT, rx) => match answer {
            Ok(Ok(verdict)) => verdict,
            // Dropped unanswered: nobody objects.
            Ok(Err(_)) => Ok(()),
            Err(_) => Err(CONNECTING_LATE.into()),
        },
        _ = conn.closed() => Err("left while waiting to join".into()),
    };
    // A refusal drops `attempt`: the scripts hear it ended.
    answer.map(|()| Some(attempt))
}

async fn refuse_with(conn: &quinn::Connection, send: &mut quinn::SendStream, reason: String) {
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        let _ = write_msg(send, &ServerMsg::Refused { reason: reason.clone() }).await;
        let _ = send.finish();
        let _ = send.stopped().await;
    })
    .await;
    conn.close(1u32.into(), reason.as_bytes());
}

// Within the same nearby road/deck, the assigned leader is the only
// source of new ambient entities. This is an admission gate, not deletion:
// an existing shared entity may still move, change owners or be occupied.
fn follower_ambient_overlap(follower: [f32; 3], leader: [f32; 3], at: [f32; 3]) -> bool {
    dist(follower, leader) < 85.0
        && dist(follower, at) < 55.0
        && dist(leader, at) < 90.0
        && (follower[2] - at[2]).abs() < 6.0
        && (leader[2] - at[2]).abs() < 6.0
}

/// Whether the spot `at` is another game's to supply, not player `id`'s:
/// `Some(supplier)` (the supplier when known) to refuse their offer.
///
/// A game that takes local population ([`crate::world::LOCAL_POPULATION`])
/// offers by [`crate::world::supplier_at`]: the covering street source, else
/// the earliest player within 150 m. The server admits by the same rule, so a
/// game never keeps a person it offered that nobody else sees. An older game
/// keeps the older leader rule.
fn ambient_supplier_elsewhere(h: &Hub, id: u32, at: [f32; 3]) -> Option<Option<u32>> {
    if h.own_peds { return None; }
    let follower = h.peers.get(&id)?;
    if let Some(source) = population::source_at(&h.peers, follower, at) {
        return (source != id).then_some(Some(source));
    }
    if follower.mod_bits & crate::world::LOCAL_POPULATION != 0 {
        let players: Vec<(u32, [f32; 3])> = h.peers.iter()
            .filter(|(_, p)| p.zone == follower.zone && p.announced
                && p.raw_pose.is_some_and(|(_, t)| t.elapsed() <= crate::world::SPOT_PLAYER_FRESH))
            .filter_map(|(&pid, p)| Some((pid, p.pos?)))
            .collect();
        return crate::world::spot_authority(&players, at).filter(|&a| a != id).map(Some);
    }
    let (Some(leader_id), _) = follower.population? else { return None; };
    let leader = h.peers.get(&leader_id)?;
    let fresh = |p: &Peer| p.raw_pose.is_some_and(|(_, t)| t.elapsed() <= Duration::from_secs(2));
    (leader.zone == follower.zone && fresh(follower) && fresh(leader)
        && follower.pos.zip(leader.pos).is_some_and(|(pf, pl)| follower_ambient_overlap(pf, pl, at)))
        .then_some(Some(leader_id))
}

/// Tells player `id`'s game its `Share` tagged `tag` was refused, and why,
/// when it said it takes the word ([`crate::world::SHARE_REFUSED_READY`]).
fn tell_share_refused(h: &Hub, id: u32, tag: u32, kind: ObjectKind, why: crate::world::ShareRefusal, supplier: Option<u32>) {
    if let Some(p) = h.peers.get(&id).filter(|p| p.takes_share_refusals) {
        let kind = match kind { ObjectKind::Ped => "ped", ObjectKind::Vehicle => "vehicle" };
        let _ = p.tx.send(ServerMsg::Event { name: crate::world::SHARE_REFUSED.to_owned(),
            args: vec![tag.into(), kind.into(), why.word().into(), supplier.map_or(serde_json::Value::Null, Into::into)] });
    }
}

/// Why player `id`'s `msg` is refused by `[console]`: a line for the log,
/// and one for them. None: it goes on as before.
///
/// A player's `Spawn` is the console's `share` (a server script's car is
/// made by the server, not this way). Their `Remove` of a car a script made
/// is always refused, as is one of a car made by `share` where they may not
/// use the car tools. Street, parked and NPC objects are untouched.
fn console_refusal(shared: &Shared, roles: &Roles, id: u32, msg: &ClientMsg) -> Option<(String, &'static str)> {
    if !matches!(msg, ClientMsg::Spawn { .. } | ClientMsg::Remove { .. }) { return None; }
    // The admins before the hub, as a join takes them: never the other way round.
    let who = hub(shared).peers.get(&id).map(|p| (p.info.key.clone(), p.fluxer.clone()));
    let is = who.is_some_and(|(key, fluxer)| {
        is_admin(&roles.read().unwrap_or_else(|e| e.into_inner()), &key, fluxer.as_ref())
    });
    let h = hub(shared);
    let admin = || is;
    let closed = |admin: bool| match h.console.cars {
        crate::proto::Access::All => None,
        crate::proto::Access::Admin if admin => None,
        crate::proto::Access::Admin => Some("Only this server's admins can use the console's car tools."),
        crate::proto::Access::Off => Some("This server has turned off the console's car tools."),
    };
    match msg {
        ClientMsg::Spawn { .. } => closed(admin()).map(|tell| (format!("#{id} may not share a car here ([console] cars)"), tell)),
        ClientMsg::Remove { object, .. } if h.script_cars.contains(object) =>
            Some((format!("#{id} may not remove object {object}: a server script's car"), "A car a server script made can't be dropped.")),
        ClientMsg::Remove { object, .. } if h.is_world_ped(*object) =>
            Some((format!("#{id} may not remove object {object}: a server world ped"), "A server ped can't be dropped.")),
        ClientMsg::Remove { object, .. } => {
            let made = h.objects.get(object).is_some_and(|o| o.kind == ObjectKind::Vehicle
                && o.street.is_none() && o.parked_source.is_none() && o.tag == 0);
            if !made { return None; }
            closed(admin()).map(|tell| (format!("#{id} may not remove object {object} ([console] cars)"), tell))
        }
        _ => None,
    }
}

/// Asks refused for a state on its way, the moment it came (crate::take::Pending).
fn take_again(shared: &Shared, asks: Vec<(u32, u32, crate::take::Asked)>, log: &dyn Fn(String)) {
    for (who, object, asked) in asks {
        let (said, _) = object_msg(shared, who, ClientMsg::Take { object, keeps: asked.keeps, script: asked.script });
        if !said.is_empty() { log(said); }
    }
}

/// Why player `id` may not take `object` now: Err(None) when it is theirs.
/// `keeps`: their game keeps a car it sits in where it is at the grant (see
/// [`ClientMsg::Take`]); an older one puts it back, or waits with them inside
/// when it is more than 15 m off, so it gets no more than the 15 m.
/// `script`: a script on their game asks (FiveM's
/// `NetworkRequestControlOfEntity`): they need not sit at its wheel, but
/// nobody else may, and the reach is the script's (see [`crate::take`]).
fn take_refusal(h: &mut Hub, id: u32, object: u32, keeps: bool, script: bool) -> Result<(), Option<crate::take::Refusal>> {
    use crate::take::Refusal;
    let zone = h.zone_of(id);
    let Some(o) = h.objects.get(&object) else { return Err(Some(Refusal::Gone)) };
    if o.owner == id { return Err(None); }
    // A locked car: only whoever the server already sat at its wheel takes
    // it (seated before the lock; nobody is seated at a locked car's wheel
    // after it). Not a game's script either: a game that ignores the lock
    // would ask that way.
    if h.locked_cars.contains(&object) && !h.peers.get(&id).is_some_and(|p| p.seat_parent == Some(object)
        && p.driver_at.is_some_and(|t| t.elapsed() < Duration::from_secs(2))) {
        return Err(Some(Refusal::Locked));
    }
    if h.is_world_ped(object) || o.auto_place || (o.street.is_some() && !h.object_relays.contains_key(&object))
        || (o.street.is_some() && !h.peers.get(&id).is_some_and(|p| p.street_session.is_some())) {
        return Err(Some(Refusal::NotTakeable));
    }
    if h.zone_of(o.owner) != zone { return Err(Some(Refusal::OtherZone)); }
    if owner_driving(h, o) { return Err(Some(Refusal::OwnerDriving(o.owner))); }
    if owner_at_wheel(h, o) { return Err(Some(Refusal::OwnerAtWheel(o.owner))); }
    if script && o.kind == ObjectKind::Vehicle && let Some(other) = other_at_wheel(h, o, id) {
        return Err(Some(Refusal::OtherAtWheel(other)));
    }
    let Some(claimant) = h.peers.get(&id) else { return Err(None) };
    let Some((near, stamp)) = claimant.raw_pose else { return Err(Some(Refusal::NoPlace)) };
    if stamp.elapsed() >= Duration::from_secs(2) { return Err(Some(Refusal::OldPlace(stamp.elapsed()))); }
    // Older peers did not send seat_parent. Still require their own recent
    // raw proximity. New peers must also have an admitted driver seat.
    if !script && o.kind == ObjectKind::Vehicle && claimant.street_session.is_some()
        && !(claimant.seat_parent == Some(object) && claimant.driver_at.is_some_and(|t| t.elapsed() < Duration::from_secs(2))) {
        return Err(Some(Refusal::NoDriverSeat));
    }
    let ask = crate::take::Ask {
        dist_m: dist(near, o.pos),
        speed: claimant.velocity.map_or(0.0, |v| v.iter().map(|c| c * c).sum::<f32>().sqrt()),
        rtt: claimant.conn.rtt(),
        pose_age: stamp.elapsed(),
        moved_at_wheel: claimant.wheel_from.filter(|(car, _)| *car == object).map_or(0.0, |(_, from)| dist(from, near)),
    };
    let ask = if keeps { ask } else { crate::take::Ask { speed: 0.0, moved_at_wheel: 0.0, ..ask } };
    if !script {
        return crate::take::too_far(&ask).map_or(Ok(()), |why| Err(Some(why)));
    }
    if let Some(why) = crate::take::script_too_far(&ask) { return Err(Some(why)); }
    if !h.script_grants.allows(id, Instant::now()) { return Err(Some(Refusal::TooMany)); }
    Ok(())
}

/// A player other than `asker` and the owner at `o`'s wheel by their latest
/// state, as [`owner_at_wheel`] tells it of the owner.
fn other_at_wheel(h: &Hub, o: &NetObject, asker: u32) -> Option<u32> {
    h.peers.iter().find(|&(&p, peer)| p != asker && p != o.owner && at_wheel(
        peer.seat_parent == Some(o.id), peer.seat, peer.raw_pose.map(|(at, t)| (at, t.elapsed())),
        peer.car.map(|(model, _, seat, t)| (model, seat, t.elapsed())), o.model, o.pos)).map(|(&p, _)| p)
}

/// Player `id` asks for something with a shared object: an answer to log,
/// and what to tell everyone.
fn object_msg(shared: &Shared, id: u32, msg: ClientMsg) -> (String, Option<ServerMsg>) {
    let mut h = hub(shared);
    let mut extra = Vec::new();
    let result = match msg {
        ClientMsg::Spawn { kind, model, pos, heading, auto_place } => h.spawn_object(id, kind, model, pos, heading, auto_place),
        ClientMsg::Share { kind, model, pos, heading, tag, preset } => {
            // Reliable Share commands carry a client-generated serial, not a
            // model-based identity. A retry/replay must not allocate another
            // object, even after the first object was handed off or removed.
            let class = share_class(kind, tag);
            if !h.peers.get(&id).is_some_and(|p| newer_share_tag(class, p.last_share[class], tag)) {
                return (String::new(), None);
            }
            let parked = kind == ObjectKind::Vehicle && tag & PARKED_TAG != 0;
            // A driven street car only from a game that knows it (and is told of others').
            let driven = parked && tag & crate::TRAFFIC_TAG != 0;
            let train = class == 4;
            if (driven || train) && !h.peers.get(&id).is_some_and(|p| p.out.takes_traffic()) { return (String::new(), None); }
            let have = h.owned(id).filter(|o| o.kind == kind && (kind == ObjectKind::Ped || (ambient(o) == parked && o.is_traffic() == driven && o.is_train() == train)) && !h.is_world_car(o.id) && !h.is_world_ped(o.id)).count();
            let most = match kind {
                // A host who lets each game share more people makes room for them.
                ObjectKind::Ped => MAX_PEDS_EACH.max(usize::from(h.world.street_limits().people) + 6),
                _ if train => MAX_TRAINS_EACH,
                _ if parked => MAX_PARKED_EACH,
                _ => MAX_OBJECTS_EACH,
            };
            use crate::world::ShareRefusal;
            if h.object_window.reject_share(kind, have >= most, tag, &pos, heading) {
                tell_share_refused(&h, id, tag, kind, if have >= most { ShareRefusal::Cap } else { ShareRefusal::Invalid }, None);
                return (String::new(), None);
            }
            if ((kind == ObjectKind::Ped || parked) && h.quiet_zones.contains(&h.zone_of(id)))
                || h.lockdown(h.zone_of(id)) == Lockdown::Strict {
                bump(&mut h.object_window.share_quiet_zone, kind);
                tell_share_refused(&h, id, tag, kind, ShareRefusal::Quiet, None);
                return (String::new(), None);
            }
            if (kind == ObjectKind::Ped || parked)
                && !(kind == ObjectKind::Ped && h.robs_at(id, pos))
                && let Some(supplier) = ambient_supplier_elsewhere(&h, id, pos) {
                bump(&mut h.object_window.share_follower_overlap, kind);
                tell_share_refused(&h, id, tag, kind, ShareRefusal::Supplied, supplier);
                return (String::new(), None);
            }
            let oid = h.next_object;
            h.next_object += 1;
            let object = NetObject { auto_place: false, id: oid, owner: id, kind, model, pos, heading, tag, parked_source:parked.then(||(id,h.peers[&id].street_session.unwrap_or(0))), street:None, paint_epoch: None, paint: None, owner_epoch: 0, looks: None, preset: preset.filter(|_| kind == ObjectKind::Ped) };
            h.objects.insert(oid, object.clone());
            h.first_owners.insert(oid, id);
            if let Some(peer) = h.peers.get_mut(&id) { peer.last_share[class] = Some(tag); }
            bump(&mut h.object_window.share_ok, kind);
            // Shared NPCs come and go by the dozen: not logged.
            (String::new(), Some(ServerMsg::Object { object }))
        }
        // Nobody drives a train off.
        ClientMsg::Take { object, .. } if h.objects.get(&object).is_some_and(|o| o.is_train()) => (String::new(), None),
        ClientMsg::Take { object, keeps, script } => match take_refusal(&mut h, id, object, keeps == Some(true), script == Some(true)) {
            // Already theirs: nothing to say.
            Err(None) => (String::new(), None),
            Err(Some(why)) => {
                if why.waits() { h.pending_takes.wait(object, id, crate::take::Asked { keeps, script }, Instant::now()); }
                (h.take_refusals.note(id, object, &why, Instant::now()).unwrap_or_default(), None)
            }
            Ok(()) => {
                h.take_refusals.granted(id, object);
                let script = script == Some(true);
                if script { h.script_grants.granted(id, Instant::now()); }
                let o = h.objects.get_mut(&object).expect("checked");
                o.assign_owner(id);
                // A driver's now: kept like any car, as the game handles a
                // car handed to it. A script's grant keeps a street car one:
                // a script asking for the cars around its player must not
                // turn them into that player's kept cars.
                if !script { o.tag &= !(PARKED_TAG | if o.is_traffic() { crate::TRAFFIC_TAG } else { 0 }); }
                let updated = o.clone();
                bump(&mut h.object_window.transferred, updated.kind);
                // The street's driver goes along to a script's game; a player who took the
                // wheel has the car alone.
                if script && let Some(driver) = h.traffic.driver_of(object) {
                    let o = h.objects.get_mut(&driver).expect("a driver");
                    o.assign_owner(id);
                    extra.push(ServerMsg::Object { object: o.clone() });
                } else if updated.kind == ObjectKind::Vehicle {
                    h.forget_traffic(object);
                }
                if let Some(car) = h.traffic_follows(object) { extra.push(ServerMsg::Object { object: car }); }
                if h.is_world_car(object) {
                    for ped in h.sync_world_car_crew_deferred(object) {
                        extra.push(ServerMsg::Object { object: ped });
                    }
                }
                let how = if script { " for a script" } else { "" };
                (format!("object {object} taken by #{id}{how}"), Some(ServerMsg::Object { object: updated }))
            }
        },
        ClientMsg::Remove { object, culled } => {
            if h.objects.get(&object).is_some_and(|o| o.owner == id && !occupied_parked(&h, o) && !h.is_world_ped(object)) {
                // A game taking over an NPC promotes its existing copy.
                if culled == Some(true) && let Some(heir) = h.heir_for_cull(object, id) {
                    h.cull_blocks.entry(object).or_default().push((id, Instant::now() + CULL_BLOCK));
                    let o = h.objects.get_mut(&object).expect("object");
                    o.assign_owner(heir);
                    let o = o.clone();
                    bump(&mut h.object_window.transferred, o.kind);
                    h.object_window.culls_handed += 1;
                    if let Some(car) = h.traffic_follows(object) { extra.push(ServerMsg::Object { object: car }); }
                    (format!("object {object} handed to #{heir} (#{id}'s game culled it)"), Some(ServerMsg::Object { object: o }))
                } else {
                    // His car is not left standing in the road under its number; a dead one's is.
                    let car = h.traffic.car_of(object).filter(|&car| h.riders(car).next().is_none() && !h.object_relays.get(&object).and_then(|r| r.said)
                        .is_some_and(|s| s.flags & crate::proto::flags::DEAD != 0));
                    if let Some(car) = car.and_then(|id| h.remove_object(id)) {
                        bump(&mut h.object_window.removed, car.kind);
                        extra.push(ServerMsg::Removed { object: car.id });
                    }
                    let o = h.remove_object(object).expect("object");
                    bump(&mut h.object_window.removed, o.kind);
                    let said = if o.kind == ObjectKind::Ped { String::new() } else { format!("#{id} removed object {object}") };
                    (said, Some(ServerMsg::Removed { object }))
                }
            } else {
                (format!("#{id} may not remove object {object}"), None)
            }
        }
        _ => (String::new(), None),
    };
    // Join sees this change in the snapshot or in its FIFO, never both.
    let zone = h.zone_of(id);
    if let Some(tell) = &result.1 {
        h.tell_zone(zone, 0, tell);
    }
    for tell in &extra {
        h.tell_zone(zone, 0, tell);
    }
    result
}

// A bad optional push never vetoes otherwise valid damage.
fn bounded_fall(mut impact: Impact) -> Impact {
    let [x,y,z] = impact.impulse;
    if impact.ragdoll && !impact.valid_shove() && !(impact.kind == ImpactKind::Melee && impact.damage > 0
        && matches!(impact.target,EntityRef::Player(_))
        && z == 0.0 && x.hypot(y) <= 2.001)
    {
        impact.ragdoll = false;
        impact.impulse = [0.;3];
    }
    impact
}

#[test]
fn optional_fall_rejects_invalid_motion_without_losing_damage() {
    let mut i = Impact::hit(1,ImpactKind::Melee,8,0,[0.;3]);
    i.ragdoll = true;
    assert!(bounded_fall(i).ragdoll);
    for delta in [[3.,0.,0.],[f32::NAN,0.,0.],[0.,0.,1.]] {
        i.impulse = delta;
        let result = bounded_fall(i);
        assert!(!result.ragdoll);
        assert_eq!(result.damage,8);
        assert_eq!(result.impulse,[0.;3]);
    }
}

fn accepts_push(sender: u32, recipient: u32) -> bool {
    sender & recipient & crate::world::SHOVE != 0
}

#[test]
fn shove_requires_two_offers_and_no_damage() {
    use crate::world::SHOVE;
    for old in [0, crate::world::MAP] {
        assert!(!accepts_push(old, SHOVE));
        assert!(!accepts_push(SHOVE, old));
    }
    assert!(accepts_push(SHOVE, SHOVE));
    let mut i = Impact::hit(2, ImpactKind::Push, 0, 0, [0.;3]);
    i.ragdoll = true;
    i.impulse = [1.,0.,0.];
    assert!(bounded_fall(i).ragdoll);
    i.damage = 1;
    assert!(!i.valid_shove());
    i.damage = 0;
    i.impulse[2] = 1.;
    assert!(!i.valid_shove());
}

/// Whose `impact` from player `from` is, or why it goes no further (an
/// empty reason: dropped without a word, as an impact on one's own entity).
fn check_impact(h: &Hub, from: u32, impact: &Impact) -> (u32, Option<String>) {
    let Some((owner, at)) = h.entity(impact.target) else {
        return (0, Some(format!("no {}", impact.target)));
    };
    // A spectator neither hits nor is hit. The people and cars their game still
    // runs are no spectators: without their owner's word they'd be unhittable.
    let spectates = |id| h.peers.get(&id).is_some_and(|p| p.spectator.is_some());
    if owner == from || spectates(from) || (matches!(impact.target, EntityRef::Player(_)) && spectates(owner)) {
        return (owner, Some(String::new()));
    }
    // Nor does a player held on the way into another map, for as long as that may take.
    let now = Instant::now();
    let arrives = |id| h.other_map && h.peers.get(&id).is_some_and(|p| p.arriving.held(now));
    if arrives(from) || (matches!(impact.target, EntityRef::Player(_)) && arrives(owner)) {
        return (owner, Some(String::new()));
    }
    if h.zone_of(owner) != h.zone_of(from) {
        return (owner, Some(String::new()));
    }
    let finite = |v: [f32; 3]| v.iter().all(|x| x.is_finite());
    if !finite(impact.at) || !finite(impact.impulse) {
        return (owner, Some("not a number".into()));
    }
    let mine = h.peers.get(&from).and_then(|p| p.pos);
    if impact.player_push() {
        let bits = |id| h.peers.get(&id).map_or(0, |p| p.mod_bits);
        let present = |id| h.peers.get(&id).is_some_and(|p| p.alive && p.on_foot
            && p.raw_pose.is_some_and(|(_,t)| t.elapsed() <= Duration::from_secs(2)));
        if !present(from) || !present(owner) || !accepts_push(bits(from), bits(owner)) || !impact.valid_shove()
            || !mine.zip(at).is_some_and(|(a,b)| dist(a,b) <= 4. && dist(b,impact.at) <= 4.)
        { return (owner, Some(String::new())); }
    }
    if let (Some(a), Some(b)) = (mine, at)
        && dist(a, b) > reach(impact.kind)
    {
        return (owner, Some(format!("{} is {:.0} m away for a {:?}", impact.target, dist(a, b), impact.kind)));
    }
    (owner, None)
}

/// Delivers an impact only if both peers' sessions, the sender's zone and
/// reach, and the target's owner still match what was checked before any
/// async script callback ran.
fn deliver_checked_impact(
    h: &mut Hub,
    from: u32,
    from_session: u64,
    owner: u32,
    owner_session: Option<u64>,
    impact: Impact,
) -> bool {
    if h.peers.get(&from).map(|p| p.session) != Some(from_session) {
        return false;
    }
    let (now_owner, problem) = check_impact(h, from, &impact);
    if problem.is_some() || now_owner != owner {
        return false;
    }
    let Some(peer) = h.peers.get_mut(&owner) else {
        return false;
    };
    if Some(peer.session) != owner_session {
        return false;
    }
    peer.tx.send(ServerMsg::Impact { from, impact }).is_ok()
}

// The empty envelope includes both brackets. Measure each visible object
// once, reusing scratch space. Only reorder a snapshot that needs to spill.
fn fill_welcome<'a>(welcome: &mut ServerMsg, mut used: usize, visible: impl Iterator<Item = &'a NetObject>,
                    at: Option<[f32; 3]>, tx: &reliable::Sender) {
    let ServerMsg::Welcome { objects, .. } = welcome else { unreachable!() };
    let mut scratch = Vec::new();
    let mut total = used;
    let mut measured = Vec::new();
    for o in visible {
        scratch.clear();
        serde_json::to_writer(&mut scratch, o).expect("NetObject has only JSON fields and writes to memory");
        total += scratch.len() + (!measured.is_empty()) as usize;
        measured.push((o, scratch.len()));
    }
    if total > crate::proto::MAX_MESSAGE && let Some(pos) = at {
        measured.sort_unstable_by(|(a, _), (b, _)| dist(a.pos, pos).total_cmp(&dist(b.pos, pos)).then(a.id.cmp(&b.id)));
    }
    for (o, len) in measured {
        used += len + (!objects.is_empty()) as usize;
        if used <= crate::proto::MAX_MESSAGE {
            objects.push(o.clone());
        } else {
            // The receiver is still local to serve; the writer starts only after Welcome.
            let _ = tx.send(ServerMsg::Object { object: o.clone() });
        }
    }
}

// An oversized update was logged and refused before its prefix. Keep
// draining the stream; only the handshake requires that exact message.
async fn write_update(send: &mut quinn::SendStream, msg: &ServerMsg) -> Result<(), Error> {
    match write_msg(send, msg).await {
        Err(Error::Protocol(_)) => Ok(()),
        result => result,
    }
}

/// Writes a queued message: a whole one with this player's looks, a made one as it is.
async fn write_queued(
    send: &mut quinn::SendStream,
    msg: reliable::Queued,
    bits: u32,
) -> Result<(), Error> {
    match msg {
        reliable::Queued::Msg(mut msg) => {
            project_looks(&mut msg, bits);
            write_update(send, &msg).await
        }
        reliable::Queued::Body(body) => {
            crate::proto::write_body_within(send, &body, crate::proto::MAX_MESSAGE).await
        }
    }
}

const UPDATE_JOIN: &str = "Update sixm to join with your identity and permissions.";
/// An older game whose link broke: its last connection is held until it times out.
const STILL_OPEN: &str = "Your last connection is still open here. Wait 15 seconds and join again, or update sixm.";

fn guest_key(nonce: &[u8; 32], gated: bool, occupied: bool) -> Result<String, String> {
    if gated { return Err(UPDATE_JOIN.into()) }
    if occupied { return Err(STILL_OPEN.into()) }
    // A separate namespace keeps guest play out of saved roles, zones and IDs.
    Ok(format!("guest:{}", tls::hex(&nonce[16..])))
}

#[test]
fn guest_admission_never_reuses_a_player() {
    assert_eq!(guest_key(&[1; 32], true, false).unwrap_err(), UPDATE_JOIN);
    assert_eq!(guest_key(&[1; 32], true, true).unwrap_err(), UPDATE_JOIN);
    assert_eq!(guest_key(&[1; 32], false, true).unwrap_err(), STILL_OPEN);
    let key = guest_key(&[1; 32], false, false).unwrap();
    assert_ne!(key, guest_key(&[2; 32], false, false).unwrap());
    // Never an admin, whatever the list or an account says.
    let account = crate::fluxer::Account { id: "42".into(), username: "sam".into(), global_name: None, avatar: None };
    let admins = [key.clone(), fluxer_admin("42")].into();
    assert!(!is_admin(&admins, &key, Some(&account)) && is_admin(&admins, "ab", Some(&account)));
    assert!(PlayerInfo { key, name: String::new(), id: 1, fluxer: None }.is_guest());
}

/// The admins list's entry for Fluxer account `id`: `fluxer:<id>`.
pub fn fluxer_admin(id: &str) -> String {
    format!("fluxer:{}", id.trim().to_lowercase())
}

/// Whether a player is one of `admins`: by their key, or by their Fluxer
/// account (`fluxer:<id>`). A player has an account here only on a server
/// that requires Fluxer, where their pass was checked, so only there does
/// an account count. A guest, who proved no key, is never one.
pub fn is_admin(admins: &std::collections::HashSet<String>, key: &str, fluxer: Option<&crate::fluxer::Account>) -> bool {
    !key.starts_with("guest:") && (admins.contains(key) || fluxer.is_some_and(|a| admins.contains(&fluxer_admin(&a.id))))
}

/// Only required hosts use passes, after the client proves its key.
fn signed_in(options: Option<&FluxerOptions>, key: &str, pass: Option<crate::fluxer::Pass>)
    -> Result<Option<crate::fluxer::Account>, String>
{
    let Some(options) = options else { return Ok(None) };
    let pass = pass.ok_or_else(|| crate::fluxer::REQUIRED.to_owned())?;
    pass.check(key, &crate::fluxer::trusted(&options.trust), crate::fluxer::now())
        .ok()
        // The id may name an admin and a profile page: digits, or no account.
        .filter(|data| crate::fluxer::valid_id(&data.account.id))
        .map(|data| Some(data.account))
        .ok_or_else(|| crate::fluxer::REQUIRED.to_owned())
}

/// Why a player signed in with Fluxer can't join a server that requires it
/// under their Fluxer name.
pub const FLUXER_NAME_REFUSED: &str =
    "Your Fluxer name is not allowed on this server: change your display name on Fluxer, then sign in again.";

/// The name a player plays under on a server that requires Fluxer: the
/// account's display name, or its username where that one is empty or not
/// allowed. The name the game sent is not used there.
fn fluxer_name(account: &crate::fluxer::Account, blocked: impl Fn(&str) -> bool) -> Result<String, String> {
    [account.global_name.as_deref(), Some(account.username.as_str())]
        .into_iter()
        .flatten()
        .map(|n| n.trim().chars().filter(|c| !c.is_control()).take(32).collect::<String>())
        .map(|n| n.trim_end().to_owned())
        .find(|n| !n.is_empty() && !crate::names::offensive(n) && !blocked(n))
        .ok_or_else(|| FLUXER_NAME_REFUSED.to_owned())
}

/// How long a game has to join, from its first packet: its Fluxer pass may
/// have to be fetched in between.
const JOIN_IN: Duration = Duration::from_secs(60);
/// The most that are joining at once. One more, and the one that has been at it
/// longest goes: a game is in after a second or two, so whoever says nothing
/// makes way, and nobody can keep the door shut.
const JOINING_MOST: usize = 256;
/// The most joining at once from one address (an IPv6 network is one): one more, and the one from
/// there that has been at it longest goes. This machine's own and private addresses are not
/// counted ([`counted`]).
const JOINING_PER_ADDRESS: usize = 16;
/// How many handshakes one address may start at once, and how fast it gets one back: one more
/// every [`STARTS_EVERY`]. Starting a handshake is work done for whoever asks, before the game has
/// said a word: a signature, and a connection's state. The door holds at most
/// [`JOINING_PER_ADDRESS`] from one address, but the one it sends away has cost that already. So
/// an address that sends connection packets as fast as it can gets a handshake a few times a
/// second, not one per packet. Players who arrive together from one address (a school, a phone
/// network) get in a few at a time: a game whose first packet was left unanswered sends it again.
/// Made-up addresses get a turn each. Fewer would take every player proving its address first (a
/// QUIC Retry), which costs everyone a round trip.
const STARTS_AT_ONCE: usize = 16;
const STARTS_EVERY: Duration = Duration::from_millis(31);
/// The addresses kept, so a flood from made-up addresses costs no more than this.
const STARTS_KEPT: usize = 4096;
/// How long before the server says again that one address is held back.
const STARTS_SAID_EVERY: Duration = Duration::from_secs(10);
/// The longest proof read: two signatures and a Fluxer pass.
const MAX_PROOF: usize = 64 * 1024;
/// Pings and answers passed on for one player. A game pings every player every
/// few seconds: enough for some hundreds of them.
const PING_LIMIT: Limit = Limit { burst: 600.0, every: Duration::from_millis(5) };

/// Who has connected and not joined yet, the longest waiting first: each with the address it is
/// counted under, if it is (none: this machine's own, or a private address).
type Places = VecDeque<(Option<IpAddr>, Arc<tokio::sync::Notify>)>;

/// The door: who is joining ([`Places`]), and how often each address started a handshake lately.
#[derive(Clone, Default)]
struct Door {
    line: Arc<Mutex<Places>>,
    starts: Arc<Mutex<Starts>>,
}

impl Door {
    fn line(&self) -> std::sync::MutexGuard<'_, Places> {
        self.line.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn starts(&self) -> std::sync::MutexGuard<'_, Starts> {
        self.starts.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wait(&self, from: SocketAddr, now: Instant) -> Waiting {
        let from = counted(from.ip()).then(|| crate::meet::one_address(from.ip()));
        if let Some(at) = from {
            let mut starts = self.starts();
            if !starts.start(at, now) {
                // No place, and no handshake: this address started too many lately.
                let said = starts.unsaid(at, now);
                return Waiting {
                    door: self.clone(),
                    go: Arc::new(tokio::sync::Notify::new()),
                    till: tokio::time::Instant::now(),
                    shut: true,
                    say: said,
                };
            }
        }
        let go = Arc::new(tokio::sync::Notify::new());
        let mut line = self.line();
        let from_there = line.iter().filter(|(at, _)| from.is_some() && *at == from).count();
        // One more from there: the one that has been at it longest makes way.
        if from_there >= JOINING_PER_ADDRESS
            && let Some(oldest) = line.iter().position(|(at, _)| *at == from)
            && let Some((_, first)) = line.remove(oldest)
        {
            first.notify_one();
        }
        line.push_back((from, go.clone()));
        while line.len() > JOINING_MOST {
            if let Some((_, first)) = line.pop_front() {
                first.notify_one();
            }
        }
        drop(line);
        Waiting {
            door: self.clone(),
            go,
            till: tokio::time::Instant::now() + JOIN_IN,
            shut: false,
            say: false,
        }
    }
}

/// The handshakes each counted address started lately: how many it may start now, and when it
/// last got one back. A game joins with one, so players never meet this; a script that sends
/// connection packets in a loop does.
#[derive(Default)]
struct Starts {
    kept: HashMap<IpAddr, Bucket>,
    swept: Option<Instant>,
}

#[derive(Clone, Copy)]
struct Bucket {
    left: u32,
    at: Instant,
    said: Option<Instant>,
}

impl Starts {
    /// Whether `from` may start one more handshake at `now`; counts it.
    fn start(&mut self, from: IpAddr, now: Instant) -> bool {
        if self.kept.len() >= STARTS_KEPT && !self.kept.contains_key(&from) {
            // Full: those with every handshake back are forgotten, at most once every
            // [`STARTS_EVERY`]. Still full (thousands of made-up addresses in half a second), and
            // a new one waits: it loses a moment, and no address is given back a turn it used.
            if self
                .swept
                .is_none_or(|t| now.saturating_duration_since(t) >= STARTS_EVERY)
            {
                self.kept.retain(|_, b| {
                    now.saturating_duration_since(b.at) < STARTS_EVERY * STARTS_AT_ONCE as u32
                });
                self.swept = Some(now);
            }
            if self.kept.len() >= STARTS_KEPT {
                // Full of addresses still in their turn (thousands at once,
                // most likely made up): a new one goes on uncounted, as before
                // this limit, rather than every new player being shut out.
                // The waiting line's own limits still hold.
                return true;
            }
        }
        let fresh = Bucket {
            left: STARTS_AT_ONCE as u32,
            at: now,
            said: None,
        };
        let b = self.kept.entry(from).or_insert(fresh);
        let waited = now.saturating_duration_since(b.at).as_nanos() / STARTS_EVERY.as_nanos();
        let back = waited.min(u128::from(STARTS_AT_ONCE as u32 - b.left)) as u32;
        b.left += back;
        // A full turn takes the clock up to now: time waited beyond it is not kept.
        b.at = if back as u128 == waited {
            b.at + STARTS_EVERY * back
        } else {
            now
        };
        if b.left == 0 {
            return false;
        }
        b.left -= 1;
        true
    }

    /// Whether the server has not said for [`STARTS_SAID_EVERY`] that `from` is held back.
    fn unsaid(&mut self, from: IpAddr, now: Instant) -> bool {
        let Some(b) = self.kept.get_mut(&from) else {
            return false;
        };
        if b.said
            .is_some_and(|t| now.saturating_duration_since(t) < STARTS_SAID_EVERY)
        {
            return false;
        }
        b.said = Some(now);
        true
    }
}

/// Whether a connection from `ip` takes a place it can be counted under at the door. Not counted:
/// this machine's own (`127.0.0.1`, `::1`: a server's bots all join at once) and private addresses
/// (in some Docker networks every player arrives from one gateway address, and after a restart more
/// come back at once than the limit). The rest of the loopback range is counted: a tunnel may bring
/// every player in from an address of their own there, and one address must not hold the door.
fn counted(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4 != Ipv4Addr::LOCALHOST && !v4.is_private(),
        IpAddr::V6(v6) => v6 != Ipv6Addr::LOCALHOST && (v6.segments()[0] & 0xfe00) != 0xfc00,
    }
}

/// A place in the line; dropped once joined.
struct Waiting {
    door: Door,
    go: Arc<tokio::sync::Notify>,
    till: tokio::time::Instant,
    /// No place was given: the handshake is not started.
    shut: bool,
    /// Whether to say this address is held back: once in a while for each address.
    say: bool,
}

impl Waiting {
    /// What `f` gives, or `None` if time is up, others need the place, or no place was given.
    async fn until<F: std::future::Future>(&self, f: F) -> Option<F::Output> {
        if self.shut {
            // Held back at the door: `f` is never started.
            return None;
        }
        tokio::select! {
            biased;
            () = self.go.notified() => None,
            done = tokio::time::timeout_at(self.till, f) => done.ok(),
        }
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        if !self.shut {
            self.door.line().retain(|(_, w)| !Arc::ptr_eq(w, &self.go));
        }
    }
}

/// One address has so many places at once: one more, and the one from there that has waited
/// longest makes way. One IPv6 network is one address. This machine's own and private addresses
/// are not counted; the rest of the loopback range is. Each here starts a moment apart, so the
/// door's other rule, how often one may start, keeps out of this.
#[test]
fn the_door_holds_so_many_from_one_address() {
    let there = |s: &str| s.parse::<SocketAddr>().unwrap();
    let door = Door::default();
    let in_line = |w: &Waiting| door.line().iter().any(|(_, go)| Arc::ptr_eq(go, &w.go));
    let mut now = Instant::now();
    let mut wait = |at: SocketAddr| {
        now += STARTS_EVERY;
        door.wait(at, now)
    };
    let first = wait(there("192.0.2.1:1000"));
    let held: Vec<Waiting> = (1..JOINING_PER_ADDRESS).map(|i| wait(there(&format!("192.0.2.1:{}", 1000 + i)))).collect();
    let other = wait(there("192.0.2.2:9"));
    // One more from there: the oldest makes way, and nobody else does.
    let latest = wait(there("192.0.2.1:9"));
    assert!(!in_line(&first) && in_line(&latest), "the oldest from there");
    assert!(held.iter().all(in_line) && in_line(&other), "the rest keep their places");
    // An IPv4 address written as IPv6 is that address.
    let mapped = wait(there("[::ffff:192.0.2.1]:9"));
    assert!(!in_line(&held[0]) && in_line(&mapped), "the next oldest from there");
    // One IPv6 network is one address; another is not.
    let mut network = |i: usize| wait(there(&format!("[2001:db8:1:2::{:x}]:5", i + 1)));
    let first_net = network(0);
    let _rest: Vec<Waiting> = (1..JOINING_PER_ADDRESS).map(network).collect();
    let latest_net = wait(there("[2001:db8:1:2:ffff::]:5"));
    assert!(!in_line(&first_net) && in_line(&latest_net), "one network is one address");
    assert!(in_line(&wait(there("[2001:db8:1:3::1]:5"))), "another network");
    // The rest of the loopback range is counted: a tunnel may bring every player in from an address of their own there.
    let tunnel: Vec<Waiting> = (0..JOINING_PER_ADDRESS).map(|i| wait(there(&format!("127.0.0.2:{}", 2000 + i)))).collect();
    let _one_more = wait(there("127.0.0.2:9"));
    assert!(!in_line(&tunnel[0]), "the oldest from one loopback address makes way");
    // This machine's own (a server's bots) and private addresses are not counted: after a restart, more come back at once than the limit.
    for at in ["127.0.0.1:5", "[::1]:5", "10.1.2.3:5", "172.16.0.1:5", "172.31.9.9:5", "192.168.1.4:5", "[fd00::1]:5"] {
        let back: Vec<Waiting> = (0..JOINING_PER_ADDRESS + 1).map(|_| wait(there(at))).collect();
        assert!(back.iter().all(in_line), "{at} is not counted");
    }
}

/// One address starts so many handshakes at once, then gets one back every so often. One more is
/// given no place and starts no handshake, and it is said, once in a while. Another address, this
/// machine's own and private ones are not held back; one IPv6 network is one address.
#[tokio::test]
async fn the_door_starts_so_many_handshakes_for_one_address() {
    let there = |s: &str| s.parse::<SocketAddr>().unwrap();
    let door = Door::default();
    let start = Instant::now();
    let in_line = |w: &Waiting| door.line().iter().any(|(_, go)| Arc::ptr_eq(go, &w.go));
    let first: Vec<Waiting> = (0..STARTS_AT_ONCE)
        .map(|_| door.wait(there("192.0.2.1:1000"), start))
        .collect();
    assert!(first.iter().all(in_line), "a full turn at once");
    // One more at the same moment: no place, no handshake, and it is said.
    let one_more = door.wait(there("192.0.2.1:1001"), start);
    assert!(!in_line(&one_more) && one_more.shut && one_more.say);
    assert!(
        one_more
            .until(async {
                panic!("a handshake was started");
            })
            .await
            .is_none()
    );
    // Said once in a while, not for every packet.
    let again = door.wait(there("192.0.2.1:1002"), start);
    assert!(again.shut && !again.say);
    // Nothing back a moment before one is due; one then, and not two.
    let almost = start + STARTS_EVERY - Duration::from_millis(1);
    assert!(door.wait(there("192.0.2.1:1003"), almost).shut);
    let back = door.wait(there("192.0.2.1:1004"), start + STARTS_EVERY);
    assert!(in_line(&back));
    assert!(
        door.wait(there("192.0.2.1:1005"), start + STARTS_EVERY)
            .shut,
        "one back, not two"
    );
    // Left alone, the address has its full turn again.
    drop((first, one_more, again, back));
    let rested = start + STARTS_EVERY * STARTS_AT_ONCE as u32 + STARTS_EVERY;
    let rest: Vec<Waiting> = (0..STARTS_AT_ONCE)
        .map(|_| door.wait(there("192.0.2.1:1006"), rested))
        .collect();
    assert!(rest.iter().all(in_line), "a full turn again");
    assert!(door.wait(there("192.0.2.1:1007"), rested).shut);
    // Another address is not held back, nor this machine's own and private ones.
    assert!(in_line(&door.wait(there("192.0.2.2:9"), start)));
    for at in ["127.0.0.1:5", "[::1]:5", "10.1.2.3:5"] {
        let free: Vec<Waiting> = (0..STARTS_AT_ONCE + 1)
            .map(|_| door.wait(there(at), start))
            .collect();
        assert!(free.iter().all(in_line), "{at} is not counted");
    }
    // One IPv6 network is one address; another is not held back.
    let net = |i: usize| there(&format!("[2001:db8:1:2::{:x}]:5", i + 1));
    let ones: Vec<Waiting> = (0..STARTS_AT_ONCE)
        .map(|i| door.wait(net(i), start))
        .collect();
    assert!(ones.iter().all(in_line));
    assert!(
        door.wait(there("[2001:db8:1:2:ffff::]:5"), start).shut,
        "one network is one address"
    );
    assert!(
        in_line(&door.wait(there("[2001:db8:1:3::1]:5"), start)),
        "another network"
    );
    // A while after it was said, it is said again.
    let later = start + STARTS_SAID_EVERY;
    let _turns: Vec<Waiting> = (0..STARTS_AT_ONCE)
        .map(|_| door.wait(there("192.0.2.1:1008"), later))
        .collect();
    assert!(
        door.wait(there("192.0.2.1:1009"), later).say,
        "said again after a while"
    );
}

/// However many addresses send connection packets, no more than so many are kept. Full: those
/// with every handshake back are forgotten, at most once every so often. Still full, and a new
/// address waits: no address is given back a turn it used.
#[test]
fn too_many_addresses_are_kept_down_to_so_many() {
    let at = |i: u32| IpAddr::V4(Ipv4Addr::from(i));
    let mut starts = Starts::default();
    let now = Instant::now();
    for i in 0..STARTS_KEPT as u32 {
        assert!(starts.start(at(i), now));
    }
    // Full: a new address isn't shut out (a flood of made-up addresses must
    // not keep real players away), and isn't kept either.
    assert!(
        starts.start(at(u32::MAX), now),
        "full, and none has a handshake back: let in uncounted"
    );
    assert!(
        starts.start(at(u32::MAX - 1), now + Duration::from_millis(1)),
        "not swept again so soon, still let in"
    );
    assert_eq!(starts.kept.len(), STARTS_KEPT);
    // What is kept keeps its count: a turn is the most.
    for from in starts.kept.keys().copied().collect::<Vec<_>>() {
        for _ in 1..STARTS_AT_ONCE {
            assert!(starts.start(from, now));
        }
        assert!(!starts.start(from, now), "{from} had its turn");
    }
    // A full turn later all are forgotten, and a new one gets its turn.
    let later = now + STARTS_EVERY * STARTS_AT_ONCE as u32 + STARTS_EVERY;
    assert!(starts.start(at(u32::MAX), later));
    assert_eq!(starts.kept.len(), 1);
}

/// What the door counts, address by address.
#[test]
fn the_door_leaves_out_only_this_machines_own_and_private_addresses() {
    for free in ["127.0.0.1", "::1", "10.0.0.1", "10.255.255.254", "172.16.0.1", "172.31.255.254", "192.168.0.1", "192.168.255.254", "fd00::1", "fd12:3456:789a::1", "::ffff:127.0.0.1", "::ffff:10.1.2.3"] {
        assert!(!counted(free.parse().unwrap()), "{free} is not counted");
    }
    for yes in ["127.0.0.2", "127.255.255.255", "::2", "fe80::1", "172.15.255.255", "172.32.0.1", "192.169.0.1", "169.254.1.1", "100.64.0.1", "8.8.8.8", "::ffff:127.0.0.2", "2001:db8::1"] {
        assert!(counted(yes.parse().unwrap()), "{yes} is counted");
    }
}

async fn serve(conn: quinn::Connection, waiting: Waiting, shared: Shared, log: Log, max_players: usize, builds: BuildPolicy, roles: Roles) -> Result<(), Error> {
    let anticheat = hub(&shared).anticheat.clone();
    let from = conn.remote_address();
    let late = || Error::Protocol("did not join in time".into());
    let (mut send, mut recv) = match waiting.until(conn.accept_bi()).await.ok_or_else(late)? {
        Ok(streams) => streams,
        // A browser's ping closes before its hello: not worth a line.
        Err(e) if crate::ping::closed_as_ping(&e) => return Ok(()),
        Err(e) => return Err(Error::Io(e.to_string())),
    };
    // A game's hello is a few hundred bytes: a longer one is not read, so an
    // unknown connection cannot make the server hold a megabyte for it.
    let Some(ClientMsg::Hello { name, key, version, build, outfits, street, mod_v1, things, fluxer, client, model_levels, area_maps, shared_pictures, uncapped_content, made_looks, packed_files, compact_parts, independent_states, packed_welcome, short_states, state_groups, axis_poses }) = waiting.until(crate::proto::read_msg_within::<ClientMsg>(&mut recv, crate::proto::MAX_HELLO)).await.ok_or_else(late)?? else {
        return Err(Error::Protocol("no hello".into()));
    };
    let model_levels = model_levels == Some(true);
    let key = key.to_ascii_lowercase();
    let supplied_name = name;
    let name: String = supplied_name.trim().chars().filter(|c| !c.is_control()).take(32).collect();
    let gated = hub(&shared).character_names.is_some();
    // Where Fluxer is required, the Fluxer name replaces this one once the
    // pass is checked: this one is not checked at all.
    let fluxer_names = hub(&shared).fluxer.as_ref().is_some_and(|o| o.required);
    // Quick Play uses a deliberately anonymous Hello. Apply exactly the
    // ordinary build and capacity gates but never accept Proof for a check.
    let checking = key.is_empty() && client.as_deref() == Some(crate::ping::BUILD_CHECK);
    let mut warning = builds.notice(build);
    let problem = if version < VERSION {
        Some(format!("your sixm is older than this server's (protocol {version}, the server {VERSION}): update sixm"))
    } else if version > VERSION {
        Some(format!("this server runs an older sixm (protocol {VERSION}, yours {version}): it needs updating"))
    } else if name.is_empty() && !gated && !fluxer_names {
        Some("no name".into())
    } else if !fluxer_names && crate::names::offensive(&name) {
        Some(crate::names::REFUSED.into())
    } else if hub(&shared).peers.values().filter(|p| p.info.key != key).count() >= max_players {
        Some("the server is full".into())
    } else if let Some(other) = builds.other_build(build) {
        Some(other)
    } else if builds.refuse {
        warning.take()
    } else {
        None
    };
    if let Some(reason) = problem {
        refuse_with(&conn, &mut send, reason.clone()).await;
        return if checking { Ok(()) } else { Err(Error::Refused(reason)) };
    }
    let nonce: [u8; 32] = {
        let mut n = [0u8; 32];
        ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut n).map_err(|_| Error::Key("no randomness".into()))?;
        n
    };
    let required = hub(&shared).fluxer.clone().filter(|o| o.required);
    // Files are offered only to a game that offered to take them.
    let streams = crate::world::accepted(mod_v1).is_some_and(|b| b & crate::world::STREAM_FILES != 0);
    // FasterMP's own sounds only to a game that said it uses them.
    let takes = crate::streams::Takes::of(crate::world::accepted(mod_v1).unwrap_or(0));
    let store = hub(&shared).streams.clone();
    let offer = store.offer(streams, takes);
    let catalogue = offer.as_ref().map(|o| o.json.clone());
    waiting.until(write_msg(&mut send, &ServerMsg::Challenge {
        nonce: tls::hex(&nonce),
        fluxer_required: required.is_some().then_some(true),
        catalogue,
    })).await.ok_or_else(late)??;
    if checking {
        let _ = send.finish();
        let _ = waiting.until(tokio::time::timeout(Duration::from_secs(2), send.stopped())).await;
        return Ok(());
    }
    let Some(ClientMsg::Proof { signature, connection_signature, fluxer: proof_pass }) = waiting.until(crate::proto::read_msg_within::<ClientMsg>(&mut recv, MAX_PROOF)).await.ok_or_else(late)?? else {
        return Err(Error::Protocol("no proof".into()));
    };
    drop(waiting);
    let message = identity::join_message(&conn, &nonce)?;
    let Some(proven) = identity::check_join(&key, &nonce, &signature, connection_signature.as_deref(), &message) else {
        refuse_with(&conn, &mut send, "the signature does not match the key".into()).await;
        return Err(Error::Refused("bad signature".into()));
    };
    if !proven {
        // Who is signed in can't be told without it.
        if required.is_some() {
            refuse_with(&conn, &mut send, UPDATE_JOIN.into()).await;
            return Err(Error::Refused(UPDATE_JOIN.into()));
        }
        warning = Some(format!("Playing as a guest. {UPDATE_JOIN}"));
    }
    // The key is proven: a Fluxer pass for it?
    let account = match signed_in(required.as_deref(), &key, proof_pass.or(fluxer)) {
        Ok(signed) => signed,
        Err(reason) => {
            refuse_with(&conn, &mut send, reason.clone()).await;
            return Err(Error::Refused(reason));
        }
    };
    // The resources may refuse them or make them wait (a whitelist, a queue).
    let joining = Joining {
        attempt: 0,
        name: account.as_ref().and_then(|a| fluxer_name(a, |_| false).ok()).unwrap_or_else(|| name.clone()),
        key: proven.then(|| key.clone()),
        fluxer: account.as_ref().map(|a| a.id.clone()).filter(|id| crate::fluxer::valid_id(id)),
    };
    let attempt = match ask_scripts(&shared, &conn, joining).await {
        Ok(attempt) => attempt,
        Err(reason) => {
            refuse_with(&conn, &mut send, reason.clone()).await;
            return Err(Error::Refused(reason));
        }
    };
    let _serving = if let Some(offer) = offer.clone() {
        match store.begin(&conn, &mut recv, offer, &key).await {
            Ok(serving) => Some(serving),
            // Closed with the reason, so the game can join again and resume what it has.
            Err(Error::Refused(reason)) => {
                refuse_with(&conn, &mut send, reason.clone()).await;
                return Err(Error::Refused(reason));
            }
            Err(e) => return Err(e),
        }
    } else { None };
    // The same key again, proven: the player came back (a game that crashed,
    // reloaded sixm or lost its network) before its old connection timed
    // out. The new connection takes over the same id; the old one is closed
    // and, finding its place taken, goes without a `Left`.
    let session = u64::from_le_bytes(nonce[8..16].try_into().unwrap());
    let street_session=(street==Some(true)).then(||u64::from_le_bytes(nonce[..8].try_into().unwrap()).max(1));
    let (tx, mut rx) = reliable::channel(Some(conn.clone()));
    let behind = tx.watch();
    let things = things::offer(hub(&shared).held, things);
    let admitted = (|| -> Result<_, String> {
        let admins = roles.read().unwrap_or_else(|e| e.into_inner());
        let mut h = hub(&shared);
        let name = match &account {
            Some(account) => fluxer_name(account, |n| h.rules.blocks(n))?,
            None => name,
        };
        // After proof, before invitation refusal history or a name claim.
        if h.rules.blocks(&name) { return Err(crate::names::REFUSED.into()); }
        let claimed_key = key;
        let key = if proven {
            let Hub {
                bans, whitelist, ..
            } = &mut *h;
            // The account is known only where the pass was checked, as for admins.
            let fluxer = account.as_ref().map(|a| a.id.as_str());
            whitelist.admit(
                bans,
                &claimed_key,
                fluxer,
                &name,
                is_admin(&admins, &claimed_key, account.as_ref()),
            )?;
            claimed_key.clone()
        } else {
            h.bans.check(&claimed_key)?;
            guest_key(&nonce, h.character_names.is_some() || h.whitelist.requires_identity(),
                h.peers.values().any(|p| p.claimed_key == claimed_key))?
        };
        let console_admin = is_admin(&admins, &key, account.as_ref());
        drop(admins);
        // Serialize the snapshot comparison and ID allocation with stream publication.
        // No network or disk waits while either lock is held.
        let _catalogue = if streams {
            Some(store.admission(&offer, takes)?)
        } else { None };
        // The pre-proof check is only a fast rejection. Reserve under this
        // lock together with admission, after proving the player's identity.
        if h.peers.values().filter(|p| p.info.key != key).count() >= max_players {
            return Err("the server is full".into());
        }
        // Only metadata can make the snapshot impossible. Check it before
        // claiming a name, allocating an ID or disturbing a reconnect.
        // Only a still-held peer can pass its zone to its replacement.
        // A cached numeric ID may outlive a real departure; the zone must not.
        // The ID comes first: a zone of their own is built from it. It is
        // only taken (below) once nothing can refuse the player any more.
        let next_id = h.player_ids.candidate(&key).ok_or("out of player numbers")?;
        let held = h.player_ids.get(&key).and_then(|id| h.peers.get(&id));
        let start = h.start_zone.as_ref().map(|s| (s.zone, s.own));
        let zone = join_zone(
            &key,
            held.map(|p| (p.info.key.as_str(), p.zone)),
            start,
            next_id,
        )
        .ok_or("there is no zone left to start you in")?;
        let others: Vec<PlayerInfo> = h.peers.values().filter(|p| p.announced && p.watching.is_none() && p.info.key != key && p.zone == zone).map(|p| p.info.clone()).collect();
        let count = others.len() + 1;
        let zone_world = h.world_for_zone(zone, h.world_now());
        let bits = welcome_bits(mod_v1, zone_world.effective_wanted(), h.compact_voice);
        let reads = Reads { bits: bits.unwrap_or(0), levels: model_levels, area_maps: area_maps == Some(true),
            shared_pictures: shared_pictures == Some(true), uncapped: uncapped_content == Some(true),
            packed: packed_files == Some(true), compact: compact_parts == Some(true) };
        let resources = h.resources.keys()
            .filter_map(|n| bundle_for_peer(&h, n, reads).map(|b| reference_for(&h, n, b)))
            .collect::<Vec<_>>();
        // A large deployment's area catalog doesn't all fit in the join message: what doesn't
        // follows it, each as a start ([`welcome_catalog`]).
        let (resources, later) = welcome_catalog(resources);
        let has_chat = resources.iter().any(|r| r.name == "chat");
        let mut pack_notices = if bits.unwrap_or(0) & crate::world::LARGE_MODEL_PACKS == 0 {
            h.needs_large_model_packs.iter().map(|name| pack_notice(name)).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        if uncapped_content != Some(true) {
            let told = |n: &String| bits.unwrap_or(0) & crate::world::LARGE_MODEL_PACKS == 0 && h.needs_large_model_packs.contains(n);
            pack_notices.extend(h.needs_uncapped.iter().filter(|n| !told(n)).map(|name| pack_notice(name)));
        }
        if !reads.area_maps && !old_games_take_areas(&h) {
            pack_notices.push(area_notice(h.areas.len()));
        }
        let console = h.console.bits(console_admin);
        let mut welcome = ServerMsg::Welcome {
            console: Some(console),
            id: next_id, players: others, world: world_for_peer(zone_world, bits.unwrap_or(0)),
            objects: Vec::new(), resources, street_session, things, mod_v1: bits, vehicle_looks: Some(true),
            same_build: builds.same.then_some(crate::BUILD),
            discord: h.discord,
        };
        let base = crate::proto::checked_body(&welcome, crate::proto::MAX_MESSAGE).map_err(|e| e.to_string())?.len();
        // A Fluxer name is the account's, not a character name to claim.
        let name = match (&account, &mut h.character_names) {
            (None, Some(claims)) => claims.claim(&key, &supplied_name)?,
            _ => name,
        };
        let id = h.player_ids.admit(key.clone())?;
        debug_assert_eq!(id, next_id);
        let receives_looks = outfits.unwrap_or(false);
        // A reconnect has a new receipt scope; its old, possibly occupied native
        // handle is not evidence for the new process. Preserve a confirmed car on
        // another capable participant when possible; discard never-confirmed grants.
        let mut taken = Vec::new();
        if let Some(previous) = h.peers.get(&id) {
            let session = (id, previous.conn.stable_id());
            taken = h.release_cars(session, zone);
            let old:Vec<u32>=h.objects.values().filter(|o|o.owner==id && o.street.is_some()).map(|o|o.id).collect();
            for oid in old {
                let next=h.object_relays.contains_key(&oid).then(||h.nearest_for(h.objects[&oid].pos,id,zone,true,None)).flatten();
                if let Some(next)=next {
                    let o=h.objects.get_mut(&oid).unwrap(); o.assign_owner(next);
                    let msg=ServerMsg::Object{object:o.clone()};h.tell_zone(zone,id,&msg);
                } else {
                    h.remove_object(oid);h.tell_zone(zone,id,&ServerMsg::Removed{object:oid});
                }
            }
        }
        let announced = h.peers.get(&id).is_some_and(|p| p.announced);
        // They have not left: a mute by the staff lasts until they do.
        let voice_silenced = h.peers.get(&id).is_some_and(|p| p.info.key == key && p.voice_silenced);
        // Passed on to the other players, for a link to the profile.
        let fluxer_id = account.as_ref().map(|a| a.id.clone()).filter(|id| crate::fluxer::valid_id(id));
        h.retire_things(id);
        h.end_gesture(id);
        let admitted_at = Instant::now();
        let stale = h.peers.insert(id, Peer {
            gesture: None,
            mobility: Default::default(),
            claimed_key,
            fluxer: account.clone(),
            admitted_at,
            session,
            things_ready: Some(false),
            things: things.map(|_| Default::default()),
            announced,
            info: PlayerInfo { id, name: name.clone(), key: key.clone(), fluxer: fluxer_id.clone() },
            conn: conn.clone(),
            tx,
            pos: None,
            weapon: 0,
            launcher_at: None,
            down: false,
            health: None,
            armour: None,
            max_health: None,
            carry: None,
            far_sent: None,
            relayed: None,
            crowded: false,
            packed_crowd: false,
            last_input_seq: None,
            last_state_seq: None,
            street_session,
            last_enroll:0,
            last_share:[None;5],
            line: aside::Line::new(Instant::now()),
            raw_pose:None,
            street_flags:0,
            driver_hold:None,
            wheel_from:None,
            wheel_change:None,
            seat_parent: None,
            wanted: None,
            passenger_at: None,
            driver_at: None,
            seat: crate::proto::NO_SEAT,
            car: None,
            heading: 0.0,
            velocity: None,
            population: None,
            population_source: None,
            population_adjacent: Vec::new(),
            look: None,
            receives_looks,
            carried: None,
            zone,
            watching: None,
            voice_silenced,
            voice_sent: None,
            last_voice: None,
            voice_route: None,
            radio_sent: None,
            voice_mode: 1,
            voice_wideband:false,
            takes_spectate: false,
            takes_share_refusals: false,
            arriving: Default::default(),
            takes_blasts: false,
            takes_world_peds: false,
            takes_world_sync: false,
            world_sync_view: Default::default(),
            takes_rtts: false,
            bad_states: 0,
            voice_channels: Vec::new(),
            radio_tell: RadioTell::default(),
            station_told: None,
            voice_heard: Vec::new(),
            feed: Feed::default(),
            known: Default::default(),
            spectator: None,
            out: Outbox::new(conn.clone(), GATHER),
            said: None,
            mod_bits: bits.unwrap_or(0),
            state_groups: state_groups == Some(true),
            saving: false,
            extra_turn: false,
            state_form: Form::of(bits.unwrap_or(0), independent_states == Some(true), short_states == Some(true)),
            area_maps: area_maps == Some(true),
            shared_pictures: shared_pictures == Some(true),
            made_looks: made_looks == Some(true),
            uncapped: uncapped_content == Some(true),
            packed: packed_files == Some(true),
            compact: compact_parts == Some(true),
            model_levels,
            pose_offers: None,
            axis_poses: axis_poses == Some(true),
            build,
            shove_due: None,
            mod_view: 1,
            on_foot: false,
            alive: false,
            map_seq: 0,
            wanted_level: 0,
            pending_wanted_level: None,
            wanted_limit: Allowance::new(Some(WANTED_LIMIT)),
            ped_killed_limit: Allowance::new(Some(PED_KILLED_LIMIT)),
            script_wanted_allowance: Allowance::new(Some(SCRIPT_WANTED_LIMIT)),
            busted_at: None,
            anticheat: anticheat::GodModeGuard::new(admitted_at),
        });
        // Serialize the tail and initial looks with all later zone updates.
        let tx = &h.peers[&id].tx;
        let was_at = stale.as_ref().and_then(|p| p.pos);
        let visible = h.first_objects(id, zone, was_at).into_iter();
        fill_welcome(&mut welcome, base, visible, was_at, tx);
        for resource in later {
            let _ = tx.send(ServerMsg::Started { resource });
        }
        for p in h.peers.values().filter(|p| receives_looks && p.watching.is_none() && p.info.key != key && p.zone == zone) {
            if let Some((items, variants)) = &p.look {
                let _ = tx.send(look_for(made_looks == Some(true), p.info.id, items, variants));
            }
        }
        if carries(bits.unwrap_or(0)) {
            for p in h.peers.values().filter(|p| p.info.key != key && p.zone == zone && p.watching.is_none()) {
                if let Some(weapons) = &p.carried {
                    let _ = tx.send(ServerMsg::Carried { from: p.info.id, weapons: weapons.clone() });
                }
            }
        }
        h.sync_things();
        let greeting = if has_chat { h.rules.greeting(&name) } else { None };
        Ok((id, name, key, count, has_chat, welcome, stale, greeting, pack_notices, taken))
    })();
    let (id, name, key, count, has_chat, welcome, stale, greeting, pack_notices, taken) = match admitted {
        Ok(join) => join,
        Err(reason) => {
            refuse_with(&conn, &mut send, reason.clone()).await;
            return Err(Error::Refused(reason));
        }
    };
    if let Some(old) = stale {
        log(format!("{from}: {name} came back as #{id}; the old connection closed"));
        old.conn.close(2u32.into(), b"the same player connected again");
    }
    taken.into_iter().for_each(|l| log(l));
    let fluxer_id = account.as_ref().map(|a| a.id.clone()).filter(|id| crate::fluxer::valid_id(id));
    let me = PlayerInfo { id, name, key, fluxer: fluxer_id };
    let reported = build.map_or_else(|| "old".to_owned(), |n| n.to_string());
    // M15b51m: the client program it reports (PS5 bridge players are marked, whatever name they end up with)
    let client: String = client.unwrap_or_default().chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(48).collect();
    let client = if client.is_empty() { String::new() } else if client.to_ascii_lowercase().contains("ps5") { format!(" PS5 client ({client})") } else { format!(" client={client}") };
    log(format!("{from}: #{id} {} ({}) in; {} players build={reported}{client}", me.name, me.short_key(), count));
    if let Some(account) = &account {
        if crate::fluxer::valid_id(&account.id) {
            log(format!("Fluxer account accepted: {}", account.id));
        }
    }
    let mut welcome = welcome;
    let negotiated = match &welcome {
        ServerMsg::Welcome { mod_v1, .. } => mod_v1.unwrap_or(0),
        _ => unreachable!(),
    };
    project_looks(&mut welcome, negotiated);
    let sent = crate::proto::write_welcome(&mut send, &welcome, packed_welcome == Some(true)).await;
    drop(welcome);
    if let Err(e) = sent {
        depart(&shared, &me, conn.stable_id(), "lost", &log);
        return Err(e);
    }
    {
        let mut h = hub(&shared);
        let Some(peer) = h.peers.get_mut(&id).filter(|p| p.conn.stable_id() == conn.stable_id()) else {
            conn.close(0u32.into(), b"replaced");
            return Ok(());
        };
        peer.announced = true;
        h.tell_zone(h.zone_of(id), id, &ServerMsg::Joined { player: me.clone() });
    }
    let scripts = || hub(&shared).scripts.clone();
    match attempt {
        Some(attempt) => attempt.joined(&me),
        None => {
            if let Some(s) = scripts() {
                s.joined(&me);
            }
        }
    }

    let writer = tokio::spawn(async move {
        // Notice always reaches F9. On a first visit, let the stock chat
        // bundle reach this connection first, so it hears server_notice too.
        // Cached chat never asks; keep other messages flowing while we wait.
        // The build warning.
        let notices: Vec<String> = warning.into_iter().chain(pack_notices).collect();
        if !notices.is_empty() || greeting.is_some() {
            if has_chat {
                let until = tokio::time::Instant::now() + Duration::from_secs(2);
                while let Ok(Some(msg)) = tokio::time::timeout_at(until, rx.recv()).await {
                    let chat = msg.is_bundle("chat");
                    if write_queued(&mut send, msg, negotiated).await.is_err() {
                        return;
                    }
                    if tokio::time::Instant::now() >= until || chat {
                        break;
                    }
                }
            }
            for text in notices {
                if write_update(&mut send, &ServerMsg::Notice { text }).await.is_err() {
                    return;
                }
            }
            // Only this connection; unlike Notice, chat payloads don't enter the client log.
            if let Some(msg) = greeting && write_update(&mut send, &msg).await.is_err() {
                return;
            }
        }
        while let Some(msg) = rx.recv().await {
            if write_queued(&mut send, msg, negotiated).await.is_err() {
                break;
            }
        }
    });
    let mut incoming = crate::proto::bounded_client_reader(recv, negotiated, CLIENT_MESSAGE_READ_AHEAD);
    let mut allowance = Allowance::new(hub(&shared).event_limit);
    let mut last_shove: Option<std::time::Instant> = None;
    let mut grab = grapple_relay::Relay::default();
    let mut grab_frames = Allowance::new(Some(Limit { burst: 3., every: Duration::from_millis(40) }));
    let mut impacts = Allowance::new(Some(IMPACT_LIMIT));
    let mut blasts = Allowance::new(Some(crate::blast::LIMIT));
    let mut script_blasts = Allowance::new(Some(crate::blast::SCRIPT_LIMIT));
    // Whether their READY was answered: it is answered once a connection.
    let mut blasts_answered = false;
    let mut world_peds_ready = false;
    let mut drive_by_answered = false;
    // The kinds of theirs refused, each logged once.
    let mut blast_kinds_told: Vec<u8> = Vec::new();
    let mut pings = Allowance::new(Some(PING_LIMIT));
    // Their big resources go one after another, each read when its turn comes.
    let big_turn = Arc::new(tokio::sync::Semaphore::new(1));
    let big_waiting = Arc::new(());
    let pictures_sending = Arc::new(picture_sends::PictureSends::default());
    let mut street_limit=Allowance::new(Some(Limit{burst:4.,every:Duration::from_millis(350)}));
    let mut vehicle_paint = Allowance::new(Some(Limit { burst: 8.0, every: Duration::from_millis(250) }));
    let mut vehicle_looks = Allowance::new(Some(Limit { burst: 24.0, every: Duration::from_millis(150) }));
    let mut invites = Allowance::new(Some(Limit { burst: 1.0, every: Duration::from_secs(4) }));
    let mut actions = Allowance::new(Some(Limit { burst: 3.0, every: Duration::from_millis(500) }));
    let mut robberies = Allowance::new(Some(Limit { burst: 4.0, every: Duration::from_secs(1) }));
    let mut forced_doors = Allowance::new(Some(Limit { burst: 4.0, every: Duration::from_secs(1) }));
    let mut wsync_limit = Allowance::new(Some(crate::world_sync::LIMIT));
    let mut wsync_answered = false;
    let mut bags = Allowance::new(Some(Limit { burst: 4.0, every: Duration::from_secs(1) }));
    let mut samples = Allowance::new(Some(Limit { burst: 2.0, every: Duration::from_millis(200) }));
    let mut stars = Allowance::new(Some(Limit { burst: 3.0, every: Duration::from_millis(250) }));
    let mut looks = Allowance::new(Some(Limit { burst: 8.0, every: Duration::from_millis(250) }));
    let mut carried_sends = Allowance::new(Some(Limit { burst: 8.0, every: Duration::from_millis(250) }));
    // The newest look and carried list over their limits, and when to try again.
    let mut held_look: Option<(Vec<u32>, Option<crate::proto::LookVariants>)> = None;
    let mut held_carried: Option<Vec<u32>> = None;
    let mut swings = Allowance::new(Some(MELEE_LIMIT));
    let mut lives = Allowance::new(Some(LIFE_LIMIT));
    // The newest death or respawn not passed on yet, the zone it was in and its line for the log.
    let mut held_life: Option<(ServerMsg, u32, String)> = None;
    let mut held_due: Option<Instant> = None;
    let mut deaths = Deaths::new();
    let mut firing = Firing::default();
    // Each resource asked for on this connection: the hash of it, how often.
    let mut answered = Answered::default();
    // When their game last moved, and when anything last came: the network side
    // of a client runs on when its game hangs.
    let mut moved: Option<Instant> = None;
    let mut idle = Idle::new(hub(&shared).idle);
    let mut sent = Sent::new();
    let mut idle_ready = false;
    let mut state_receipts = crate::idle::Receipts::default();
    let mut pose_receipts = crate::idle::Receipts::default();
    // The last compact pose this player sent, for crate::pose_change.
    let mut last_pose: Option<bytes::Bytes> = None;
    let mut template_acks = Allowance::new(Some(Limit { burst: crate::packed_pose::MAX_LAYOUTS as f32, every: Duration::from_secs(1) }));
    let mut heard = Instant::now();
    let (left, ended) = loop {
        tokio::select! {
            msg = incoming.recv() => match msg.unwrap_or(Ok(None)) {
                Ok(Some(msg)) => match msg {
                    ClientMsg::Event { name, args } if name == crate::world::RTTS_READY && args.is_empty() => {
                        // Said once a connection: the table at once, then every few seconds.
                        let mut h = hub(&shared);
                        if let Some(p) = h.peers.get_mut(&id).filter(|p| p.session == session && !p.takes_rtts) {
                            p.takes_rtts = true;
                            h.tell_rtts(Some(id));
                        }
                    }
                    ClientMsg::Event { name, args } if name == crate::world::IDLE_READY && args.is_empty() => {
                        // The same answer as this connection's own filter: one, the rest dropped.
                        if !idle_ready && let Some(p) = hub(&shared).peers.get(&id).filter(|p| p.session == session) {
                            idle_ready = true;
                            let _ = p.tx.send(ServerMsg::Idle { on: idle.on() });
                        }
                    }
                    ClientMsg::Event { name, args } if name == crate::world::PACKED_POSE_READY && args.is_empty() => {
                        if let Some(p) = hub(&shared).peers.get_mut(&id).filter(|p| p.session == session)
                            && p.mod_bits & crate::world::COMPACT_POSE != 0
                        {
                            p.pose_offers.get_or_insert_with(Default::default);
                        }
                    }
                    ClientMsg::PoseTemplateReady { id: key } => {
                        if template_acks.take() && let Some(offers) = hub(&shared).peers.get_mut(&id)
                            .filter(|p| p.session == session).and_then(|p| p.pose_offers.as_mut())
                        {
                            offers.confirm(key);
                        }
                    }
                    ClientMsg::Wanted { object, level } => {
                        if stars.take() && level <= 6 {
                            hub(&shared).report_wanted(id, session, object, level);
                        }
                    }
                    ClientMsg::Gesture { other, token, action } => {
                        let allowed = !matches!(action, crate::proto::GestureAction::Invite(_)) || invites.take();
                        hub(&shared).gesture(id, session, other, token, action, allowed);
                    }
                    ClientMsg::Things { action } => {
                        if actions.take() { hub(&shared).thing_action(id, session, action); }
                    }
                    ClientMsg::Ping { .. } | ClientMsg::Pong { .. } if !pings.take() => {}
                    ClientMsg::Ping { to, nonce } => { send_to(&shared, to, ServerMsg::Ping { from: id, nonce }); }
                    ClientMsg::Pong { to, nonce } => { send_to(&shared, to, ServerMsg::Pong { from: id, nonce }); }
                    ClientMsg::Event { name, args } if name == "sixm:voice:wideband" && args.is_empty() => {
                        if let Some(peer) = hub(&shared).peers.get_mut(&id) { peer.voice_wideband = true; }
                    }
                    ClientMsg::Event { name, args } if name == crate::robbery::EVENT => {
                        if robberies.take() {
                            let drain = {
                                let mut h = hub(&shared);
                                h.report_robbery(id, &args);
                                h.wanted_drain_if_pending()
                            };
                            if let Some(gate) = drain {
                                drain_wanted_events(&shared, &gate);
                            }
                        }
                    }
                    ClientMsg::Event { name, args } if name == crate::doors::EVENT => {
                        if forced_doors.take() { hub(&shared).report_door(id, &args); }
                    }
                    ClientMsg::Event { name, args } if name == crate::world::SPECTATE_READY && args.is_empty() => {
                        if let Some(peer) = hub(&shared).peers.get_mut(&id) { peer.takes_spectate = true; }
                    }
                    ClientMsg::Event { name, args } if name == crate::world::SHARE_REFUSED_READY && args.is_empty() => {
                        if let Some(peer) = hub(&shared).peers.get_mut(&id) { peer.takes_share_refusals = true; }
                    }
                    // Said back once: from then on driven street cars are shared with their game.
                    ClientMsg::Event { name, args } if name == crate::world::TRAFFIC_READY && args.is_empty() => {
                        let h = hub(&shared);
                        if let Some(peer) = h.peers.get(&id).filter(|p| p.session == session && !p.out.takes_traffic()) {
                            peer.out.take_traffic();
                            let _ = peer.tx.send(ServerMsg::Event { name: crate::world::TRAFFIC_READY.into(), args: Vec::new() });
                            h.tell_traffic(id);
                        }
                    }
                    // Said back once: from then on their game sends its way into and out of cars.
                    ClientMsg::Event { name, args } if name == crate::boarding::READY && args.is_empty() => {
                        if let Some(peer) = hub(&shared).peers.get_mut(&id).filter(|p| p.session == session && !p.out.takes_boarding()) {
                            peer.out.take_boarding();
                            let _ = peer.tx.send(ServerMsg::Event { name: crate::boarding::READY.into(), args: Vec::new() });
                        }
                    }
                    ClientMsg::Event { name, args } if name == crate::world::ARRIVING => {
                        let mut h = hub(&shared);
                        if h.other_map
                            && let [on] = args.as_slice()
                            && let (Some(on), Some(peer)) = (on.as_bool(), h.peers.get_mut(&id))
                        {
                            peer.arriving.say(on, Instant::now());
                        }
                    }
                    ClientMsg::Event { name, args } if name == crate::stash_bag::EVENT => {
                        if bags.take() { hub(&shared).pass_bag(id, &args); }
                    }
                    ClientMsg::Event { name, args } if name == world_peds::READY && args.is_empty() => {
                        if world_peds_ready { continue; }
                        let mut accepted = false;
                        if let Some(peer) = hub(&shared).peers.get_mut(&id).filter(|p| p.session == session) {
                            world_peds_ready = true;
                            peer.takes_world_peds = true;
                            accepted = true;
                        }
                        if accepted && let Some(s) = scripts() {
                            s.event(id, name, args);
                        }
                    }
                    ClientMsg::Event { name, args } if name == crate::world_sync::READY => {
                        if args.is_empty() && !wsync_answered && hub(&shared).world_sync_ready(id, session) {
                            wsync_answered = true;
                        }
                    }
                    ClientMsg::Event { name, args } if name == crate::world_sync::EVENT => {
                        if wsync_limit.take() {
                            hub(&shared).world_sync_msg(id, session, &args, Instant::now());
                        }
                    }
                    ClientMsg::Event { name, args } if name == crate::blast::READY && args.is_empty() => {
                        // Said once a connection: one answer, the rest dropped unanswered.
                        if blasts_answered { continue; }
                        let mut h = hub(&shared);
                        let (on, scripts) = (h.blasts.on, h.blasts.scripts);
                        if let Some(peer) = h.peers.get_mut(&id).filter(|p| p.session == session) {
                            blasts_answered = true;
                            peer.takes_blasts = true;
                            // The second: whether its scripts' blasts are taken too ([`crate::blast`]).
                            let _ = peer.tx.send(ServerMsg::Event { name: crate::blast::EVENT.into(), args: vec![on.into(), scripts.into()] });
                        }
                    }
                    ClientMsg::Event { name, args } if name == crate::drive_by::READY && args.is_empty() => {
                        // Said once a connection: one answer, the rest dropped unanswered.
                        if drive_by_answered { continue; }
                        if let Some(peer) = hub(&shared).peers.get(&id).filter(|p| p.session == session) {
                            drive_by_answered = true;
                            peer.out.take_drive_by();
                            let _ = peer.tx.send(ServerMsg::Event { name: crate::drive_by::EVENT.into(), args: vec![true.into()] });
                        }
                    }
                    ClientMsg::Explosion { blast } => {
                        let allowance = if blast.script { &mut script_blasts } else { &mut blasts };
                        if !allowance.take() {
                            let what = if blast.script { "script explosions" } else { "explosions" };
                            if allowance.tell() { log(format!("#{id} is sending too many {what}: dropping")); }
                            continue;
                        }
                        let checked = {
                            let h = hub(&shared);
                            let place = h.peers.get(&id).filter(|p| p.session == session && p.announced && p.watching.is_none() && p.spectator.is_none()).and_then(|p| p.pos);
                            let launcher = h.peers.get(&id).and_then(|p| p.launcher_at).map(|at| at.elapsed());
                            crate::blast::check(&h.blasts, place, launcher, &blast)
                        };
                        let blast = match checked {
                            Ok(b) => b,
                            Err(crate::blast::Refusal::Off) => continue,
                            Err(crate::blast::Refusal::Kind(k)) => {
                                if !blast_kinds_told.contains(&k) && blast_kinds_told.len() < 32 {
                                    blast_kinds_told.push(k);
                                    log(format!("#{id}'s explosion dropped: {}", crate::blast::Refusal::Kind(k)));
                                }
                                continue;
                            }
                            Err(why) => { log(format!("#{id}'s explosion dropped: {why}")); continue; }
                        };
                        // The resources may cancel it (a safe zone, no explosions in a race).
                        if let Some(s) = scripts() {
                            let (tx, rx) = tokio::sync::oneshot::channel();
                            s.explosion(id, blast, tx);
                            if let Ok(Ok(false)) = tokio::time::timeout(IMPACT_WAIT, rx).await { continue; }
                        }
                        let h = hub(&shared);
                        // A resource can yield across a reconnect or a zone change.
                        let Some(me) = h.peers.get(&id).filter(|p| p.session == session && p.watching.is_none() && p.spectator.is_none()) else { continue };
                        let msg = ServerMsg::Explosion { from: id, blast: crate::blast::passed_on(blast) };
                        for (other, p) in &h.peers {
                            if *other != id && p.zone == me.zone && p.announced && p.takes_blasts && crate::blast::shown_to(p.pos, &blast) {
                                let _ = p.tx.send(msg.clone());
                            }
                        }
                    }
                    m @ (ClientMsg::Event { .. } | ClientMsg::Command { .. }) => {
                        let valid_name =
                            !matches!(&m, ClientMsg::Event { name, .. } if !valid_event_name(name));
                        let Some(cost) = script_message_tokens(&m) else {
                            // Account for rejected bytes as well, but give the permanent reason.
                            let _ = allowance.take_many(f32::MAX);
                            if allowance.tell() {
                                send_to(&shared, id, ServerMsg::Notice { text: "script message too large: maximum 255 KiB encoded".into() });
                            }
                            continue;
                        };
                        if !allowance.take_many(cost) {
                            if allowance.tell() {
                                log(format!("#{id} is sending too much: dropping"));
                                send_to(&shared, id, ServerMsg::Notice { text: "you are sending too much: wait a moment".into() });
                            }
                        } else if !valid_name {
                            if allowance.tell() {
                                log(format!("#{id} sent an invalid event name: dropping"));
                                send_to(&shared, id, ServerMsg::Notice { text: "invalid event name: dropping".into() });
                            }
                        } else if let Some(s) = scripts() {
                            match m {
                                ClientMsg::Event { name, args } => {
                                    if name == "sixm:mode" {
                                        if let Some(p) = hub(&shared).peers.get_mut(&id).filter(|p| p.session == session) {
                                            p.mobility.free = args.as_slice() == [serde_json::Value::Bool(false)];
                                            p.mobility.reset();
                                        }
                                    }
                                    s.event(id, name, args)
                                },
                                ClientMsg::Command { line } => s.session_command(id, session, line),
                                _ => {}
                            }
                        } else if matches!(m, ClientMsg::Command { .. }) {
                            send_to(&shared, id, ServerMsg::Notice { text: "this server runs no resources".into() });
                        }
                    }
                    ClientMsg::Fetch { name } => {
                        // A few times until its files change: more would only
                        // queue copies for a writer that may be stuck on this
                        // player. Not just once: a resource stopped while it was
                        // on its way is dropped by the game, which asks again
                        // when it starts.
                        let Some(reads) = hub(&shared).peers.get(&id).map(Peer::reads) else { continue };
                        // Packed files go on a stream of their own whatever their size.
                        let found = bundle_for_peer(&hub(&shared), &name, reads)
                            .map(|b| (b.hash().to_owned(), b.size() > crate::proto::MAX_INLINE_BUNDLE
                                || reads.packed && matches!(b, Held::Kept(Kept { packed: Some(_), .. }))));
                        let hash = found.as_ref().map(|f| f.0.clone());
                        // Answers of these files so far, less those come free since the last.
                        let Some(times) = answered.room(&name, hash.as_deref(), Instant::now()) else { continue };
                        if found.is_some_and(|f| f.1) {
                            // Past 32 waiting the ask is dropped (and not counted): the game
                            // asks again for what it still has not got.
                            if Arc::strong_count(&big_waiting) <= 32 {
                                // One copy until acknowledged or cancelled. Ordinary resources
                                // can change under the same name; only picture digests are immutable.
                                let picture = if let Some(digest) = name.strip_prefix(PICTURE).filter(|_| reads.compact) {
                                    let Some(guard) = pictures_sending.begin(digest) else { continue };
                                    Some(guard)
                                } else {
                                    None
                                };
                                answered.count(&name, hash.as_deref(), times, Instant::now());
                                let (shared, conn, turn, waiting, log) = (shared.clone(), conn.clone(), big_turn.clone(), big_waiting.clone(), log.clone());
                                tokio::spawn(async move {
                                    let _picture = picture;
                                    let _waiting = waiting;
                                    let Ok(_turn) = turn.acquire().await else { return };
                                    let Some(held) = bundle_for_peer(&hub(&shared), &name, reads).cloned() else { return };
                                    // Files kept on disk are read before the stream opens: one that
                                    // can't be read is never half sent.
                                    let body = match held {
                                        Held::Here(bundle) => Ok(bundle),
                                        Held::Kept(kept) => match read_kept(&kept, reads.packed).await {
                                            Ok(body) => Err(body),
                                            Err(e) => { log(format!("resource {name}: {e}")); return }
                                        }
                                    };
                                    if let Ok(mut send) = conn.open_uni().await {
                                        // After what is said and done.
                                        let _ = send.set_priority(-1);
                                        let written = match &body {
                                            Ok(bundle) => crate::proto::write_msg_within(&mut send, bundle, crate::proto::MAX_BUNDLE_MESSAGE).await,
                                            Err(body) => crate::proto::write_body_within(&mut send, body, crate::proto::MAX_BUNDLE_MESSAGE).await,
                                        };
                                        if written.is_ok() {
                                            let _ = send.finish();
                                            let _ = send.stopped().await;
                                        }
                                    }
                                });
                            }
                            continue;
                        }
                        answered.count(&name, hash.as_deref(), times, Instant::now());
                        let bundle = bundle_for_peer(&hub(&shared), &name, reads).cloned();
                        match bundle {
                            Some(Held::Here(bundle)) => {
                                send_to(&shared, id, ServerMsg::Bundle { bundle });
                            }
                            Some(Held::Kept(kept)) => {
                                // Read off this connection's task; sent as it would be from memory.
                                let (shared, log) = (shared.clone(), log.clone());
                                tokio::spawn(async move {
                                    let bundle = read_kept(&kept, false).await.and_then(|body|
                                        serde_json::from_slice::<Bundle>(&body).map_err(|e| format!("its kept files don't read: {e}")));
                                    match bundle {
                                        Ok(bundle) => { send_to(&shared, id, ServerMsg::Bundle { bundle }); }
                                        Err(e) => log(format!("resource {}: {e}", kept.name)),
                                    }
                                });
                            }
                            None => {
                                // The name comes back cut: in full, a long one would be queued
                                // whole for every ask.
                                let shown: String = name.chars().take(64).collect();
                                let needs_update = (reads.bits & crate::world::LARGE_MODEL_PACKS == 0
                                    && hub(&shared).needs_large_model_packs.contains(&name))
                                    || (!reads.uncapped && hub(&shared).needs_uncapped.contains(&name));
                                let text = if needs_update { pack_notice(&shown) }
                                    else { format!("no resource `{shown}` here") };
                                send_to(&shared, id, ServerMsg::Notice { text });
                            }
                        }
                    }
                    ClientMsg::ShovePose { to, contact, seq } => {
                        let mut h=hub(&shared);
                        let Some(p)=h.peers.get(&id).filter(|p|p.session==session) else {continue};
                        let Some((sender,original,token,at))=p.shove_due else {continue};
                        if (sender,token)!=(to,contact) || at.elapsed()>Duration::from_millis(500)
                            || h.zone_of(to)!=h.zone_of(id) {continue}
                        if let Some(q)=h.peers.get(&to).filter(|q|q.session==original)
                            && accepts_push(p.mod_bits,q.mod_bits) {
                            let _=q.tx.send(ServerMsg::ShovePose {from:id,contact,seq});
                            if let Some(p)=h.peers.get_mut(&id) {p.shove_due=None;}
                        }
                    }
                    ClientMsg::Impact { impact } => {
                        if !impacts.take() {
                            continue;
                        }
                        if impact.player_push() {
                            if impact.shove_id.is_none() || !impact.valid_shove() || last_shove.is_some_and(|t| t.elapsed() < Duration::from_millis(400)) { continue; }
                            last_shove = Some(std::time::Instant::now());
                        }
                        let mut impact = bounded_fall(impact);
                        let (owner, problem, original_session) = {
                            let mut h = hub(&shared);
                            h.hit_road_car(id, &impact);
                            let (owner,problem) = check_impact(&h,id,&impact);
                            let original = h.peers.get(&owner).map(|p| p.session);
                            (owner,problem,original)
                        };
                        if let Some(problem) = problem {
                            if !problem.is_empty() {
                                log(format!("#{id}'s impact dropped: {problem}"));
                            }
                            continue;
                        }
                        // The resources may cancel it (a safe zone, a team).
                        if let Some(s) = scripts() {
                            let (tx, rx) = tokio::sync::oneshot::channel();
                            s.impact(id, impact, tx);
                            match tokio::time::timeout(IMPACT_WAIT, rx).await {
                                Ok(Ok(false)) => continue,
                                Ok(Ok(true)) => (),
                                _ => {
                                    if impact.player_push() { continue; }
                                    // Preserve existing damage behaviour but not optional motion.
                                    impact.ragdoll = false;
                                    impact.impulse = [0.;3];
                                }
                            }
                        }
                        if impact.player_push() {
                            let Some(contact) = impact.shove_id else { continue };
                            // A resource can yield across a reconnect or zone change.
                            // Check both generations and deliver under the same lock.
                            let mut h=hub(&shared);
                            if h.peers.get(&id).map(|p|p.session)!=Some(session)
                                || check_impact(&h,id,&impact).1.is_some() { continue; }
                            if let Some(peer)=h.peers.get_mut(&owner)
                                && Some(peer.session)==original_session
                                && peer.tx.send(ServerMsg::Impact {from:id,impact}).is_ok() {
                                peer.shove_due=Some((id,session,contact,Instant::now()));
                            }
                            continue;
                        }
                        impact.damage = impact.damage.clamp(0, 10_000);
                        let delivered = {
                            let mut h = hub(&shared);
                            let delivered = deliver_checked_impact(&mut h, id, session, owner, original_session, impact);
                            // Under the same lock: the contact is with the session and zone the hit reached.
                            if delivered && impact.damage > 0
                                && matches!(impact.target, EntityRef::Player(target) if target == owner)
                                && let Some((victim_session, zone)) = h.peers.get(&owner).map(|p| (p.session, p.zone))
                            {
                                h.contacts.hit(id, (owner, victim_session), zone, Instant::now());
                            }
                            delivered
                        };
                        if delivered && impact.damage > 0 {
                            if matches!(impact.target, EntityRef::Player(target) if target == owner)
                                && AnticheatMode::from_u8(anticheat.load(Ordering::Relaxed)).is_enabled()
                            {
                                // The admins before the hub, as a join takes them: never the other way round.
                                let admins = roles.read().unwrap_or_else(|e| e.into_inner());
                                let mut h = hub(&shared);
                                if AnticheatMode::from_u8(h.anticheat.load(Ordering::Relaxed)).is_enabled()
                                    && let Some(victim) = h.peers.get_mut(&owner)
                                    && !is_admin(&admins, &victim.info.key, victim.fluxer.as_ref())
                                {
                                    let rtt = victim.conn.rtt();
                                    victim.anticheat.on_impact(Instant::now(), impact.damage, rtt);
                                }
                            }
                            log(format!("#{id} hit {} for {} ({:?})", impact.target, impact.damage, impact.kind));
                        }
                    }
                    ClientMsg::Melee { target } => {
                        let target = target.filter(|t| *t != id && hub(&shared).peers.contains_key(t));
                        let h = hub(&shared);
                        if h.peers.get(&id).is_some_and(|p| p.spectator.is_some())
                            || target.is_some_and(|t| h.peers.get(&t).is_some_and(|p| p.spectator.is_some())) { continue; }
                        grab.aim(&h, id, session, target);
                        if swings.take() {
                            h.tell_about(id, &ServerMsg::Melee { from: id, target });
                        }
                    }
                    ClientMsg::Look { items, variants } => {
                        // Model changes can legitimately repeat identical items. Limit
                        // send frequency separately rather than deduplicating the payload.
                        // One over the limit waits for it, newest first: the game sends
                        // a look once, so one dropped here would stay lost.
                        if !looks.take() {
                            held_look = Some((items, variants));
                            held_due.get_or_insert_with(|| Instant::now() + HELD_AGAIN);
                            continue;
                        }
                        held_look = None;
                        publish_look(&shared, id, conn.stable_id(), items, variants);
                    }
                    ClientMsg::Carried { weapons } => {
                        if !carried_sends.take() {
                            held_carried = Some(weapons);
                            held_due.get_or_insert_with(|| Instant::now() + HELD_AGAIN);
                            continue;
                        }
                        held_carried = None;
                        publish_carried(&shared, id, conn.stable_id(), weapons);
                    }
                    ClientMsg::EnrollStreet{session, request, model,pos,heading} => {
                        if hub(&shared).peers.get(&id).is_some_and(|p| p.spectator.is_some()) { continue; }
                        let mut h=hub(&shared);
                        let Some(p)=h.peers.get(&id) else {continue};
                        if p.conn.stable_id()!=conn.stable_id() || p.street_session!=Some(session) {continue}
                        let origin=p.tx.clone();
                        if h.lockdown(h.zone_of(id)) == Lockdown::Strict { let _=p.tx.send(ServerMsg::StreetDenied{request}); continue }
                        let receipt=(id,session,request);
                        if let Some(o)=h.objects.values().find(|o|o.street==Some(receipt)) {
                            if o.owner==id {let _=p.tx.send(ServerMsg::Object{object:o.clone()});}
                            else {let _=p.tx.send(ServerMsg::StreetDenied{request});} continue
                        }
                        if !street_limit.take() || request==0 || request<=p.last_enroll || model==0 || !heading.is_finite() || !pos.iter().all(|v|v.is_finite()) ||
                           h.owned(id).filter(|o|!ambient(o) && !h.is_world_car(o.id) && !h.is_world_ped(o.id)).count()>=MAX_OBJECTS_EACH {
                            let _=p.tx.send(ServerMsg::StreetDenied{request}); continue
                        }
                        h.peers.get_mut(&id).unwrap().last_enroll=request;
                        let oid=h.next_object;
                        h.next_object+=1;
                        let object=NetObject { auto_place: false,id:oid,owner:id,kind:ObjectKind::Vehicle,model,pos,heading,tag:1,
                            parked_source:None,street:Some(receipt),paint_epoch:None,paint:None,owner_epoch:0,preset: None, looks:None};
                        h.objects.insert(oid,object.clone());
                        h.first_owners.insert(oid,id);
                        // Nothing is visible to observers until the original handle has produced a real baseline.
                        let _=origin.send(ServerMsg::Object{object});
                    }
                    ClientMsg::VehiclePaint { object, epoch, model, paint } => {
                        if !vehicle_paint.take() { continue; }
                        let mut h = hub(&shared);
                        let Some(me) = h.peers.get(&id) else { continue };
                        if me.conn.stable_id() != conn.stable_id() { continue; }
                        let zone = me.zone;
                        let Some(o) = h.objects.get_mut(&object) else { continue };
                        if !o.cache_paint(id, epoch, model, paint) { continue; }
                        let update = ServerMsg::Object { object: o.clone() };
                        h.tell_zone(zone, 0, &update);
                    }
                    ClientMsg::VehicleLooks { object, looks } => {
                        if !vehicle_looks.take() { continue; }
                        let mut h = hub(&shared);
                        let Some(me) = h.peers.get(&id) else { continue };
                        if me.conn.stable_id() != conn.stable_id() { continue; }
                        let zone = me.zone;
                        let visible = h.objects.get(&object).is_some_and(|o| o.street.is_none() || h.object_relays.contains_key(&object));
                        // Do not let a pre-publication owner read replace a
                        // newer explicit set still waiting in the batch.
                        if h.script_looks.contains(&object) { continue; }
                        let Some(o) = h.objects.get_mut(&object) else { continue };
                        if o.cache_peer_looks(id, looks, negotiated) != crate::proto::LooksCacheResult::Updated { continue; }
                        if let Some(line) = h.dress_world_car_if_ready(object, false) {
                            log(line);
                        }
                        let Some(o) = h.objects.get(&object) else { continue };
                        let update = ServerMsg::Object { object: o.clone() };
                        if visible {
                            h.tell_zone(zone, 0, &update);
                        } else if let Some(origin) = h.peers.get(&id) {
                            let _ = origin.tx.send(update);
                        }
                    }
                    ClientMsg::Died { killer, weapon } => {
                        let killer = killer.filter(|&k| {
                            let h = hub(&shared);
                            let zone = h.peers.get(&id).map(|p| p.zone);
                            killer_counts(k, (id, session), zone, h.peers.contains_key(&k), &h.contacts, Instant::now())
                        });
                        let line = match killer { Some(k) => format!("#{id} was killed by #{k}"), None => format!("#{id} died") };
                        let mut h = hub(&shared);
                        if !h.reset_things(id, session, false) { continue; }
                        h.contacts.spent(id);
                        h.end_gesture(id);
                        if let Some(p) = h.peers.get_mut(&id) {
                            p.anticheat.on_died();
                        }
                        held_life = Some((ServerMsg::Died { id, killer, weapon }, h.zone_of(id), line));
                        // The resources hear of it without the hub's lock.
                        // Only a real change of state, within the limit, goes on to them.
                        let heard = h.scripts.clone().filter(|_| deaths.died());
                        drop(h);
                        tell_life(&shared, id, session, &log, &mut lives, &mut held_life, &mut held_due);
                        if let Some(s) = heard { s.died(&me, killer, weapon); }
                    }
                    ClientMsg::Respawned => {
                        let down = hub(&shared).peers.get(&id).is_some_and(|p| p.down);
                        let line = format!("#{id} respawned{}", if down { " (kept down: the resources hear it when let up)" } else { "" });
                        let mut h = hub(&shared);
                        if !h.reset_things(id, session, true) { continue; }
                        h.contacts.spent(id);
                        h.end_gesture(id);
                        if let Some(p) = h.peers.get_mut(&id) {
                            p.anticheat.on_respawned(Instant::now());
                        }
                        held_life = Some((ServerMsg::Respawned { id }, h.zone_of(id), line));
                        // Only after a death they were told of.
                        let heard = h.scripts.clone().filter(|_| deaths.respawned(down));
                        drop(h);
                        tell_life(&shared, id, session, &log, &mut lives, &mut held_life, &mut held_due);
                        if let Some(s) = heard { s.respawned(&me); }
                    }
                    m @ (ClientMsg::Spawn { .. } | ClientMsg::Share { .. } | ClientMsg::Take { .. } | ClientMsg::Remove { .. }) => {
                        // What a spectator's game still runs may go (it culls people as its
                        // camera leaves them), or it would stand frozen in the others' games.
                        if !matches!(m, ClientMsg::Remove { .. })
                            && hub(&shared).peers.get(&id).is_some_and(|p| p.spectator.is_some()) { continue; }
                        // The console's `share` and `drop`, where `[console]` closes them.
                        if let Some((said, tell)) = console_refusal(&shared, &roles, id, &m) {
                            log(said);
                            send_to(&shared, id, ServerMsg::Notice { text: tell.into() });
                            continue;
                        }
                        // A zone locked by a script ([`Lockdown`]): the server makes its cars.
                        if matches!(m, ClientMsg::Spawn { .. }) && hub(&shared).locked_out(id, &m) {
                            log(format!("#{id} may not make an object: its zone is locked"));
                            send_to(&shared, id, ServerMsg::Notice { text: "Only the server makes cars here.".into() });
                            continue;
                        }
                        let (said, _) = object_msg(&shared, id, m);
                        if !said.is_empty() {
                            log(said);
                        }
                    }
                    ClientMsg::WantedChanged { level } => {
                        let drain = {
                            let mut h = hub(&shared);
                            let Some(zone) = h
                                .peers
                                .get(&id)
                                .filter(|p| {
                                    p.session == session
                                        && p.mod_bits & crate::world::WANTED != 0
                                })
                                .map(|p| p.zone)
                            else {
                                continue;
                            };
                            let max_wanted =
                                h.world_for_zone(zone, h.world_now()).effective_max_wanted();
                            let clamped = level.min(max_wanted);
                            let change = {
                                let Some(p) = h.peers.get_mut(&id) else {
                                    continue;
                                };
                                if clamped == p.wanted_level {
                                    p.pending_wanted_level = None;
                                    None
                                } else if !p.wanted_limit.take() {
                                    p.pending_wanted_level = Some(clamped);
                                    None
                                } else {
                                    let previous = p.wanted_level;
                                    p.pending_wanted_level = None;
                                    p.wanted_level = clamped;
                                    if clamped == 0 {
                                        p.wanted = None;
                                    }
                                    Some((p.info.clone(), clamped, previous))
                                }
                            };
                            if let Some((info, level, previous)) = change {
                                h.queue_wanted_changed(info, level, previous);
                            }
                            h.wanted_drain_if_pending()
                        };
                        if let Some(gate) = drain {
                            drain_wanted_events(&shared, &gate);
                        }
                    }
                    ClientMsg::Busted { pos, wanted } => {
                        if !pos.iter().all(|v| v.is_finite() && v.abs() <= 100_000.0) {
                            continue;
                        }
                        let drain = {
                            let mut h = hub(&shared);
                            let Some(zone) = h
                                .peers
                                .get(&id)
                                .filter(|p| {
                                    p.session == session
                                        && p.mod_bits & crate::world::WANTED != 0
                                })
                                .map(|p| p.zone)
                            else {
                                continue;
                            };
                            let zone_world = h.world_for_zone(zone, h.world_now());
                            let zone_max_wanted = zone_world.effective_max_wanted();
                            if !zone_world.effective_wanted() || zone_max_wanted == 0 {
                                continue;
                            }
                            let now = Instant::now();
                            let arrest = {
                                let Some(p) = h.peers.get_mut(&id) else {
                                    continue;
                                };
                                if !p.pos.is_some_and(|at| dist(at, pos) <= BUSTED_REACH) {
                                    continue;
                                }
                                // Apply any throttled pending wanted level (clamped to the zone
                                // policy) so an arrest ordered after a throttled raise is validated
                                // against the player's actual wanted state rather than a stale 0.
                                let committed = p
                                    .pending_wanted_level
                                    .map_or(p.wanted_level, |lvl| lvl.min(zone_max_wanted))
                                    .min(zone_max_wanted);
                                if committed == 0 {
                                    continue;
                                }
                                let wanted = wanted.min(committed);
                                if wanted == 0 {
                                    continue;
                                }
                                if p.busted_at
                                    .is_some_and(|t| now.saturating_duration_since(t) < BUSTED_COOLDOWN)
                                {
                                    continue;
                                }
                                let before_pending = p.wanted_level;
                                let pre_bust = (committed != before_pending)
                                    .then_some((committed, before_pending));
                                p.busted_at = Some(now);
                                p.wanted_level = 0;
                                p.pending_wanted_level = None;
                                p.wanted = None;
                                (p.info.clone(), pre_bust, wanted, committed)
                            };
                            h.queue_arrest(arrest.0, arrest.1, pos, arrest.2, arrest.3);
                            h.wanted_drain_if_pending()
                        };
                        if let Some(gate) = drain {
                            drain_wanted_events(&shared, &gate);
                        }
                    }
                    ClientMsg::PedKilled { model, weapon, pos, is_law } => {
                        if model == 0 || !pos.iter().all(|v| v.is_finite() && v.abs() <= 100_000.0) {
                            continue;
                        }
                        let drain = {
                            let mut h = hub(&shared);
                            let Some(zone) = h
                                .peers
                                .get(&id)
                                .filter(|p| {
                                    p.session == session
                                        && p.mod_bits & crate::world::WANTED != 0
                                })
                                .map(|p| p.zone)
                            else {
                                continue;
                            };
                            if !h.wanted_enabled_in(zone) {
                                continue;
                            }
                            let info = {
                                let Some(p) = h.peers.get_mut(&id) else {
                                    continue;
                                };
                                if !p.pos.is_some_and(|at| dist(at, pos) <= PED_KILLED_REACH) {
                                    continue;
                                }
                                if !p.ped_killed_limit.take() {
                                    continue;
                                }
                                p.info.clone()
                            };
                            h.queue_ped_killed(info, model, weapon, pos, is_law);
                            h.wanted_drain_if_pending()
                        };
                        if let Some(gate) = drain {
                            drain_wanted_events(&shared, &gate);
                        }
                    }
                    ClientMsg::Bye { code } => break goodbye(code),
                    ClientMsg::Away => break ("lost", "away for a moment".to_owned()),
                    other => break ("lost", format!("out of turn: {other:?}")),
                },
                Ok(None) => break ("lost", "closed its stream".to_owned()),
                // Either reader may be the first to see the connection go: both say why the same way.
                Err(e) => break match conn.close_reason() {
                    Some(why) => (cut(&why), lost(&why.to_string(), moved.map(|at| heard.saturating_duration_since(at)))),
                    None => ("lost", e.to_string()),
                },
            },
            // What the limit held back goes out as soon as it allows.
            _ = tokio::time::sleep_until(held_due.map_or_else(tokio::time::Instant::now, tokio::time::Instant::from_std)), if held_due.is_some() => {
                held_due = None;
                if held_look.is_some() && looks.take() && let Some((items, variants)) = held_look.take() {
                    publish_look(&shared, id, conn.stable_id(), items, variants);
                }
                if held_carried.is_some() && carried_sends.take() && let Some(weapons) = held_carried.take() {
                    publish_carried(&shared, id, conn.stable_id(), weapons);
                }
                if held_look.is_some() || held_carried.is_some() {
                    held_due = Some(Instant::now() + HELD_AGAIN);
                }
                tell_life(&shared, id, session, &log, &mut lives, &mut held_life, &mut held_due);
            }
            datagram = conn.read_datagram() => { if datagram.is_ok() { heard = Instant::now(); } match datagram {
                Ok(bytes) if bytes.starts_with(b"TH1:") && things == Some(true) => {
                    if bytes.len() <= 192 && samples.take()
                        && let Ok(m) = serde_json::from_slice(&bytes[4..]) {
                        hub(&shared).thing_motion(id, session, m);
                    }
                }
                Ok(bytes) if crate::proto::decode_voice_marked(&bytes).is_some() => {
                    if let Some((key, seq, frame)) = crate::proto::decode_voice_marked(&bytes) {
                        // Only a server makes compact frames. One from a game is dropped:
                        // an older listener could not tell it apart.
                        if frame.first() == Some(&crate::proto::OPUS_VOICE_MARKER) { continue; }
                        // Some clients mark private speech in the otherwise unused sender
                        // field. Never send that speech to the proximity audience.
                        let team = key.is_none() && crate::proto::decode_voice(&bytes).is_some_and(|(tag, _, _)| tag == 1);
                        let others = hub(&shared).listeners(id, conn.stable_id(), team, key, Instant::now());
                        if others.is_empty() { continue; }
                        let forms = voice_forms(frame);
                        // Each form and effect is encoded once, for the first listener who needs it.
                        let mut packets: Vec<((VoiceForm, Option<crate::proto::VoiceEffect>), bytes::Bytes)> = Vec::new();
                        for (c, outbox, form, effect) in others {
                            let packet = match packets.iter().find(|(k, _)| *k == (form, effect)) {
                                Some((_, p)) => p.clone(),
                                None => {
                                    let p = bytes::Bytes::from(crate::proto::encode_voice_heard(id, seq, forms[form as usize], effect));
                                    packets.push(((form, effect), p.clone()));
                                    p
                                }
                            };
                            #[cfg(test)]
                            crowd_meter::note(None,&packet);
                            outbox.direct(&c, Lane::Voice, packet);
                        }
                    }
                }
                Ok(bytes) if matches!(bytes.first(), Some(&crate::grapple::TAG | &crate::grapple::RENEW_TAG)) => {
                    if grab_frames.take() && let Some((f, bytes, renew)) = crate::grapple::Frame::from_actor(bytes, negotiated)
                        && let Some((conn, out)) = grab.recipient(&hub(&shared), id, session, &f, renew)
                    {
                        out.direct(&conn, Lane::Pose, bytes);
                    }
                }
                Ok(bytes) if crate::proto::decode_pose(&bytes).is_some() => {
                    if let Some((_, seq, pose)) = crate::proto::decode_pose(&bytes) {
                        if !sent.poses.take() { sent.over(&*log, id); continue; }
                        // Counted before the idle filter: what the game sends.
                        let original = crate::proto::encode_pose(id, seq, pose);
                        let compact = crate::compact_pose::pack(&original);
                        if let Some(c) = &compact {
                            crate::pose_change::note(last_pose.as_deref(), c);
                            last_pose = Some(c.clone());
                        }
                        // Standing still: one now and then (crate::idle).
                        let now = Instant::now();
                        let (go, calm) = idle.pose_held(&bytes, now);
                        if idle_ready && !calm
                            && let Some(seq) = pose_receipts.observe(go, seq, now)
                            && let Some(p) = hub(&shared).peers.get(&id).filter(|p| p.session == session)
                        {
                            let _ = p.tx.send(ServerMsg::IdleSeen { pose: true, seq });
                        }
                        let beat = match go {
                            Go::Hold => continue,
                            go => go == Go::Beat,
                        };
                        let layout = compact.as_deref().and_then(crate::packed_pose::Candidate::new);
                        let others = {
                            let mut h = hub(&shared);
                            let Some(at) = h.peers.get(&id)
                                .filter(|p| p.conn.stable_id() == conn.stable_id())
                                .and_then(|p| p.pos)
                            else { continue };
                            h.pose_audience(Thing::Player(id), at, id, beat, layout)
                        };
                        if others.is_empty() { continue; }
                        let packed = if others.iter().any(|(_, f)| matches!(f, PoseFormat::Packed | PoseFormat::Offer | PoseFormat::Template | PoseFormat::Axes)) {
                            compact.as_deref().and_then(crate::packed_pose::encode)
                        } else { None };
                        let offer = if others.iter().any(|(_, f)| *f == PoseFormat::Offer) {
                            packed.as_ref().zip(layout).map(|(p, key)| p.offer(key.id))
                        } else { None };
                        let axes = others.iter().any(|(_, f)| *f == PoseFormat::Axes);
                        let short = if axes || others.iter().any(|(_, f)| *f == PoseFormat::Template) {
                            packed.as_ref().zip(layout).map(|(p, key)| p.reference(key.id))
                        } else { None };
                        let axis = short.as_deref().filter(|_| axes).zip(compact.as_deref())
                            .and_then(|(s, c)| crate::packed_pose::axes(c, s));
                        let original = bytes::Bytes::from(original);
                        let compact = compact.as_ref().unwrap_or(&original);
                        let packed = packed.as_ref().map_or(compact, |p| &p.bytes);
                        for (o, format) in others {
                            let packet = match format {
                                PoseFormat::Original => &original,
                                PoseFormat::Compact => compact,
                                PoseFormat::Packed => packed,
                                PoseFormat::Offer => offer.as_ref().unwrap_or(packed),
                                PoseFormat::Template => short.as_ref().unwrap_or(packed),
                                PoseFormat::Axes => axis.as_ref().or(short.as_ref()).unwrap_or(packed),
                            };
                            o.send(Kind::Pose(Thing::Player(id)), packet.clone());
                        }
                    }
                }
                Ok(bytes) if crate::proto::decode_object_pose(&bytes).is_some() => {
                    if !sent.objects.take() { sent.over(&*log, id); continue; }
                    if let Some((oid, _, _)) = crate::proto::decode_object_pose(&bytes) {
                        let others = {
                            let mut h = hub(&shared);
                            if !h.peers.get(&id).is_some_and(|p| p.conn.stable_id() == conn.stable_id()) {
                                continue;
                            }
                            let Some(at) = h.objects.get(&oid).filter(|o| o.kind == ObjectKind::Ped && o.owner == id).map(|o| o.pos)
                                else { continue };
                            h.pose_audience(Thing::Object(oid), at, id, false, None)
                        };
                        for (o, _) in others {
                            o.send(Kind::Pose(Thing::Object(oid)), bytes.clone());
                        }
                    }
                }
                Ok(bytes) if crate::proto::decode_radio(&bytes).is_some() => {
                    if let Some((target, seq, radio)) = crate::proto::decode_radio(&bytes) {
                        if !radio.track_time_valid() {
                            continue;
                        }
                        let relay = {
                            let mut h = hub(&shared);
                            let now = Instant::now();
                            let relay = h.radio_audience(id, conn.stable_id(), target, now);
                            // Whether this car plays the server's own station now.
                            if let Some((stamped, ..)) = &relay {
                                h.station.note(*stamped, &radio, now);
                            }
                            relay
                        };
                        if let Some((stamped, epoch, others)) = relay {
                            // A shared car carries its owner and ownership epoch, so a
                            // peer can drop what an earlier owner, or an earlier period
                            // of the same owner, sent after a handover.
                            let out = bytes::Bytes::from(match stamped {
                                EntityRef::Object(_) => crate::proto::encode_radio_owned(stamped, seq, radio, id, epoch),
                                EntityRef::Player(_) => crate::proto::encode_radio(stamped, seq, radio),
                            });
                            for (c, outbox) in others {
                                outbox.direct(&c, Lane::Radio, out.clone());
                            }
                        }
                    }
                }
                Ok(bytes) => match Datagram::decode_relay(&bytes) {
                    Some((Datagram::Echo { nonce, sent_micros }, _)) => {
                        let out = hub(&shared).peers.get(&id)
                            .filter(|p| p.conn.stable_id() == conn.stable_id())
                            .map(|p| p.out.clone());
                        if let Some(o) = out {
                            let reply = crate::net_clock::answer_echo(
                                nonce, sent_micros, crate::net_clock::server_micros(),
                            ).map(bytes::Bytes::from).unwrap_or(bytes);
                            o.direct(&conn, Lane::Echo, reply);
                        }
                    }
                    Some((Datagram::State { mut state, .. }, _)) => {
                        if !sent.states.take() { sent.over(&*log, id); continue; }
                        moved = Some(Instant::now());
                        let mut ac_log = None;
                        let mut retakes = Vec::new();
                        let let_up;
                        let shot;
                        let others = {
                            // The admins before the hub, as a join takes them: never the other way round.
                            // Skip the read lock altogether when anticheat is off.
                            let admins = AnticheatMode::from_u8(anticheat.load(Ordering::Relaxed))
                                .is_enabled()
                                .then(|| roles.read().unwrap_or_else(|e| e.into_inner()));
                            let mut h=hub(&shared);
                            let Some(peer)=h.peers.get(&id) else { continue };
                            let step = peer.last_input_seq.map_or(1, |prev| state.seq.wrapping_sub(prev));
                            if peer.conn.stable_id()!=conn.stable_id() || !state.pos.iter().all(|v|v.is_finite())
                                || step == 0 || step >= 1u32<<31 { continue; }
                            // Never stored, passed on nor given to a late joiner.
                            if let Err(fault) = state.sanitize() {
                                let line = h.peers.get_mut(&id).and_then(|p| refuse_state(p, id, None, fault));
                                drop(h);
                                if let Some(line) = line { log(line); }
                                continue;
                            }
                            if peer.spectator.is_some() {
                                // A seat or shot in flight when spectating starts cannot bind the parked body.
                                state.flags &= crate::proto::flags::DEAD;
                                state.vehicle = 0;
                                state.seat = crate::NO_SEAT;
                                state.seat_parent = 0;
                                state.aim = [0.; 3];
                                state.vehicle_damage = None;
                            }
                            // The drive-by form only from a game that agreed to it: from
                            // any other its car's payload is what an older build sends.
                            if state.vehicle_damage.is_some() && !peer.out.takes_drive_by() {
                                state.vehicle_damage = None;
                            }
                            // The phone in hand only from a game that agreed to send it.
                            if peer.mod_bits & crate::world::PHONE_HELD == 0 {
                                state.phone = None;
                            }
                            // A way into or out of a car only from a game that agreed to send
                            // it, for a shared car near them in their zone.
                            if let Some(way) = state.boarding {
                                let car = h.objects.get(&way.car).map(|o| (o.pos, o.kind == ObjectKind::Vehicle, h.zone_of(o.owner) == peer.zone));
                                if peer.spectator.is_some() || !crate::boarding::admitted(peer.out.takes_boarding(), car, state.pos) {
                                    state.boarding = None;
                                }
                            }
                            // A passenger's independent world pose is not the authority on
                            // where the car is. Admit new links near the car; maintain an
                            // already-admitted link using the owner's accepted pose when fresh.
                            let raw=state.pos;
                            let mut admitted=None;
                            let mut car_age = None;
                            let driving=crate::proto::flags::IN_VEHICLE | crate::proto::flags::DRIVER;
                            let mut change = None;
                            let mut resume_from = None;
                            if state.seat_parent!=0 {
                                let parent=h.objects.get(&state.seat_parent).filter(|o|
                                    o.kind==ObjectKind::Vehicle && o.model==state.vehicle
                                    && h.zone_of(o.owner)==peer.zone && o.pos.iter().all(|c|c.is_finite())
                                );
                                if let Some(o) = parent && state.seat == -1 && state.flags & driving == driving
                                    && map_alive(&state) && let Some(owner) = h.peers.get(&o.owner) {
                                    let now = Instant::now();
                                    change = peer.wheel_change.or_else(|| {
                                        (peer.seat_parent == Some(o.id) && peer.alive
                                            && owner.seat_parent == Some(o.id) && owner.driver_at.is_some()
                                            && peer.passenger_at.is_some_and(|at| now.duration_since(at) < Duration::from_secs(2)))
                                            .then_some(WheelChange { car: o.id, epoch: o.owner_epoch, from: raw, started: now, speed: 0. })
                                    }).and_then(|c| c.follow(o.id, o.owner_epoch, o.pos, &state, now));
                                    // Silence alone is not an exit. Wait for a new report
                                    // from the owner on foot or in a passenger seat.
                                    resume_from = change.filter(|c| owner.raw_pose.is_some_and(|(_, at)| at >= c.started)
                                        && (owner.on_foot || owner.passenger_at.is_some())).map(|c| c.from);
                                }
                                let parent = parent.filter(|o| peer.seat_parent==Some(o.id) || dist(o.pos,raw)<=35. || resume_from.is_some());
                                if let Some(o)=parent {
                                    admitted=Some(o.id);
                                    car_age = h.object_relays.get(&o.id).and_then(|relay| {
                                        let owner = h.peers.get(&o.owner)?;
                                        relay.age_for(o.owner, owner.session, o.owner_epoch)
                                    });
                                    if state.seat >= 0 && crate::idle::car_fresh(car_age) {
                                        state.pos=o.pos;
                                    }
                                } else {
                                    // Invalid/stale parent: keep the player in the stream but
                                    // do not allow upgraded clients to bind by model instead.
                                    state.seat_parent=crate::proto::UNRESOLVED_SEAT_PARENT;
                                }
                            }
                            if let Some(car)=admitted {
                                let clash=seat_clash(seat_holders(&h.peers),id,car,state.seat,state.flags);
                                if let Some(clash)=clash {
                                    let n=if clash { &mut h.object_window.driver_conflict_states } else { &mut h.object_window.seat_conflict_states };
                                    *n=n.saturating_add(1);
                                }
                                // Two at one wheel: the second is not seated in it,
                                // here or in any other game.
                                if !keeps_wheel(clash, h.objects.get(&car).is_some_and(|o| o.owner==id)) {
                                    admitted=None;
                                    state.seat_parent=crate::proto::UNRESOLVED_SEAT_PARENT;
                                }
                            }
                            // A locked car: nobody new sits down at its wheel, here or
                            // in any other game, whatever their own game let them do.
                            // Its owner's game already runs it (a garage's car, locked
                            // and then warped into), so they may: not a world car's,
                            // whose holder is only the nearest player.
                            if let Some(car)=admitted
                                && !locked_wheel_ok(h.locked_cars.contains(&car)
                                    && !(h.objects.get(&car).is_some_and(|o| o.owner==id) && !h.is_world_car(car)), h.peers.get(&id).map_or((None, crate::proto::NO_SEAT), |p| (p.seat_parent, p.seat)), car, state.seat) {
                                admitted=None;
                                state.seat_parent=crate::proto::UNRESOLVED_SEAT_PARENT;
                            }
                            if let Some(admins) = admins {
                                let has_chat = h.resources.contains_key("chat");
                                let ac_ban = h.anticheat_ban;
                                let peer = h.peers.get_mut(&id).expect("same locked peer");
                                let admin = is_admin(&admins, &peer.info.key, peer.fluxer.as_ref());
                                drop(admins);
                                let mode = AnticheatMode::from_u8(anticheat.load(Ordering::Relaxed));
                                if admin {
                                    peer.anticheat.reset();
                                } else if let Some(outcome) = peer.anticheat.on_state(Instant::now(), &state, peer.conn.rtt(), mode) {
                                    match outcome {
                                        anticheat::Outcome::Trigger(report) if mode.kicks() => {
                                            if peer.anticheat.mark_kicked() {
                                                let (target_conn, name) = (peer.conn.clone(), peer.info.name.clone());
                                                // `anticheat_ban`: banned for that long too, as `ban #id <length>`
                                                // would (a guest has no key to ban; one already banned stays so).
                                                let banned = ac_ban
                                                    .filter(|_| !peer.info.is_guest())
                                                    .map(|secs| (peer.info.key.clone(), peer.fluxer.as_ref().map(|a| a.id.clone()), secs));
                                                let banned = banned.and_then(|(key, fluxer, secs)| {
                                                    if h.bans.holding(&key, fluxer.as_deref()).is_some() {
                                                        return None;
                                                    }
                                                    let n = h.bans.add_for(key, fluxer, &name, "anticheat", anticheat::KICK_REASON, Some(secs))?;
                                                    Some((n, secs, h.bans.clone()))
                                                });
                                                drop(h);
                                                log(report.event_line(id, "kick"));
                                                if let Some((n, secs, snapshot)) = &banned {
                                                    let saved = snapshot.save().is_ok();
                                                    if saved {
                                                        hub(&shared).bans.dirty = false;
                                                    }
                                                    log(format!(
                                                        "#{id}: banned by the anticheat for {} (ban {n}){}",
                                                        bans::spoken(*secs),
                                                        if saved { "" } else { ". Not saved: lasts only until restart." }
                                                    ));
                                                }
                                                if has_chat {
                                                    broadcast(&shared, id, &anticheat::announcement(&name));
                                                }
                                                let why = match &banned {
                                                    Some((_, secs, _)) => format!("{}; banned from this server for {}", anticheat::KICK_REASON, bans::spoken(*secs)),
                                                    None => anticheat::KICK_REASON.to_owned(),
                                                };
                                                close_kicked(&target_conn, &why);
                                                continue;
                                            }
                                        }
                                        anticheat::Outcome::Trigger(report) => {
                                            ac_log = Some(report.event_line(id, "would_kick"));
                                        }
                                        anticheat::Outcome::NearMiss(report) => {
                                            ac_log = Some(report.event_line(id, "near_miss"));
                                        }
                                    }
                                }
                            }
                            // Preserve gaps and wrap within a connection. After a
                            // reconnect start just past the old stream, even if
                            // the sender has gone back to counting from one.
                            let input = state.seq;
                            state.seq = *h.player_sequences.entry(id)
                                .and_modify(|last| *last = last.wrapping_add(step)).or_insert(input);
                            let scripted = h.scripts.is_some();
                            let peer=h.peers.get_mut(&id).expect("same locked peer");
                            peer.last_input_seq=Some(input);
                            peer.seat=if admitted.is_some() { state.seat } else { crate::proto::NO_SEAT };
                            peer.on_foot=state.vehicle==0 && state.flags & crate::proto::flags::IN_VEHICLE==0 && admitted.is_none();
                            peer.alive=map_alive(&state);
                            peer.raw_pose=Some((raw,Instant::now()));
                            peer.street_flags=state.flags;
                            peer.last_state_seq=Some(state.seq);
                            peer.mobility.sample(state.time, state.flags);
                            if peer.seat_parent != admitted || !peer.alive || state.flags & crate::proto::flags::IN_VEHICLE == 0 {
                                peer.wanted = None;
                            }
                            peer.seat_parent=admitted;
                            peer.wheel_change = if admitted.is_none() { change } else { None };
                            // The tank of the shared car they drive: theirs to say while at its wheel.
                            let fuel=state.fuel.take().filter(|_| state.seat == -1 && state.flags & driving == driving);
                            // Seated at the wheel by the server before this state (not
                            // only by the game's word: a second driver is not seated).
                            let was_seated=peer.driver_at.is_some();
                            peer.driver_at=(admitted.is_some() && state.seat == -1 && state.flags & driving == driving).then(Instant::now);
                            if let (Some(car),Some(at))=(admitted,peer.driver_at) {
                                peer.driver_hold=Some((car,at));
                                if peer.wheel_from.is_none_or(|(c,_)| c!=car) {
                                    peer.wheel_from=Some((car,resume_from.unwrap_or(raw)));
                                }
                            } else if (state.vehicle==0 && state.flags & crate::proto::flags::IN_VEHICLE==0)
                                || (admitted.is_some() && state.seat>=0) {
                                peer.driver_hold=None;
                                peer.wheel_from=None;
                            } // An unresolved link is not proof the previous driver exited.
                            peer.passenger_at=(admitted.is_some() && state.seat>=0).then(Instant::now);
                            let was_at_wheel=peer.car.is_some_and(|(_,_,seat,_)| seat==-1);
                            peer.car=(state.vehicle!=0 && state.flags & crate::proto::flags::IN_VEHICLE!=0)
                                .then(|| (state.vehicle, state.seat==-1 && state.flags & driving==driving, state.seat, Instant::now()));
                            peer.pos=Some(state.pos);
                            peer.weapon=state.weapon;
                            if crate::blast::LAUNCHERS.contains(&state.weapon) { peer.launcher_at=Some(Instant::now()); }
                            let_up = peer.down && !state.down;
                            peer.down=state.down;
                            peer.health=Some(if peer.alive { state.health.max(1) } else { 0 });
                            peer.armour=state.armour.map(|a| if peer.alive { a } else { 0.0 });
                            peer.max_health=state.max_health;
                            // The server's to keep: the others' games don't read it.
                            state.max_health=None;
                            peer.carry=state.carry;
                            // The server's to judge: the others hear it as a
                            // hold (`native_carry`), never from the state.
                            state.carry=None;
                            peer.heading=state.heading;
                            peer.velocity=Some(state.velocity);
                            // Heard by the resources after the record above, before the idle hold below.
                            let alive = peer.alive;
                            shot = if scripted { firing.state(&state, alive, Instant::now()) } else { None };
                            let before=peer.things_ready;
                            peer.things_ready=things::pose(before,peer.alive);
                            if peer.things.is_some() && before!=peer.things_ready {
                                if peer.things_ready!=Some(true) { h.retire_things(id); }
                                h.sync_things();
                            }
                            h.check_gesture(id);
                            // Asks refused for this state go through now (crate::take::Pending):
                            // an owner off the wheel, or an asker now at it.
                            // The asker counts as at the wheel once the server seats them
                            // there: while the owner still sat in it, their state said the
                            // wheel but was not seated (one driver per car), so the seat
                            // comes a state after the game's word.
                            let at_wheel=h.peers[&id].car.is_some_and(|(_,_,seat,_)| seat==-1);
                            let seated=h.peers[&id].driver_at.is_some();
                            if (was_at_wheel != at_wheel || was_seated != seated) && !h.pending_takes.is_empty() {
                                let Hub { pending_takes, objects, .. } = &mut *h;
                                retakes = pending_takes.due(|who, o| if at_wheel { who == id && admitted == Some(o) }
                                    else { objects.get(&o).is_some_and(|o| o.owner == id) }, Instant::now());
                            }
                            if let (Some(car),Some(fuel))=(admitted,fuel)
                                && h.objects.get(&car).is_some_and(|o| o.kind==ObjectKind::Vehicle) {
                                h.note_car_fuel(car, fuel);
                            }
                            // Standing still: one now and then (crate::idle). The
                            // server's own record above is kept up all the same.
                            let now = Instant::now();
                            let go = idle.state(&state, car_age, now);
                            // Use the original input sequence before relay renumbering.
                            if idle_ready && let Some(seq) = state_receipts.observe(go, input, now) {
                                let _ = h.peers[&id].tx.send(ServerMsg::IdleSeen { pose: false, seq });
                            }
                            let beat = match go {
                                Go::Hold => {
                                    drop(h);
                                    if let Some(line) = ac_log { log(line); }
                                    take_again(&shared, retakes, &*log);
                                    if let_up && deaths.let_up() && let Some(s) = hub(&shared).scripts.clone() { s.respawned(&me); }
                                    if let Some(shot) = shot && let Some(s) = hub(&shared).scripts.clone() { s.fired(&me, shot); }
                                    continue;
                                }
                                go => go == Go::Beat,
                            };
                            h.hearing(&state,id,beat)
                        };
                        if let Some(line) = ac_log { log(line); }
                        take_again(&shared, retakes, &*log);
                        // Let up after a respawn held while down: the resources hear it now.
                        if let_up && deaths.let_up() && let Some(s) = hub(&shared).scripts.clone() { s.respawned(&me); }
                        if let Some(shot) = shot && let Some(s) = hub(&shared).scripts.clone() { s.fired(&me, shot); }
                        relay_player(others, id, state);
                    }
                    Some((Datagram::Object { id: oid, mut state }, grant)) => {
                        if !sent.objects.take() { sent.over(&*log, id); continue; }
                        // A game that names its grants names every one: a frame
                        // without is not from its own sender.
                        if grant.is_some() { sent.grants = true; } else if sent.grants { continue; }
                        let mut refused = None;
                        let relay = {
                            let mut h = hub(&shared);
                            let connection = conn.stable_id();
                            let first=!h.object_relays.contains_key(&oid);
                            if h.peers.get(&id).is_some_and(|p| p.conn.stable_id() == connection) {
                                let owner=h.objects.get(&oid).map(|o| o.owner);
                                let w=&mut h.object_window;
                                match owner {
                                    None => w.unknown_publish=w.unknown_publish.saturating_add(1),
                                    Some(owner) if owner != id => w.foreign_publish=w.foreign_publish.saturating_add(1),
                                    _ => {}
                                }
                            }
                            // An old connection for the same player must not reset
                            // the sequence filter of its live replacement. A
                            // non-finite position or heading is refused for every
                            // object: stored, it serializes to JSON null and makes
                            // each later Welcome undecodable, so nobody could join.
                            let fault = state.sanitize().err();
                            if let Some(fault) = fault {
                                refused = h.peers.get_mut(&id).filter(|p| p.conn.stable_id() == connection)
                                    .and_then(|p| refuse_state(p, id, Some(oid), fault));
                            }
                            if fault.is_some() || !h.peers.get(&id).is_some_and(|p| p.conn.stable_id() == connection)
                                || !state.pos.iter().all(|v| v.is_finite()) || !state.heading.is_finite() {
                                None
                            // A driven street car goes by its driver's states only.
                            } else if let Some(epoch) = h.objects.get(&oid).filter(|o| o.owner == id && h.traffic.driver_of(oid).is_none()
                                // A delayed frame from a former grant must not
                                // change the position or advance the input sequence.
                                && grant.is_none_or(|g| g == o.owner_epoch)
                                && (!o.auto_place || initial_pose(o.pos, o.model, &state))
                                && (o.street.is_none() || state.vehicle == o.model)).map(|o| o.owner_epoch)
                                && let Some(seq) = h.object_relays.entry(oid).or_default().accept(id, session, epoch, state.seq)
                            {
                                state.seq = seq;
                                let o = h.objects.get_mut(&oid).expect("registered object");
                                let placed = std::mem::take(&mut o.auto_place);
                                o.pos = state.pos;
                                o.heading = state.heading;
                                let street=o.street.is_some();
                                if o.kind == ObjectKind::Ped {
                                    use crate::proto::flags::{DRIVER, IN_VEHICLE};
                                    let driving = state.vehicle != 0 && state.seat == -1
                                        && state.flags & (DRIVER | IN_VEHICLE) == (DRIVER | IN_VEHICLE);
                                    let n = if driving { &mut h.object_window.traffic_driver_updates }
                                        else { &mut h.object_window.pedestrian_updates };
                                    *n = n.saturating_add(1);
                                }
                                // Release waiting replicas even when the first datagram is lost.
                                if placed || (street && first) {
                                    h.tell_zone(h.zone_of(id), if placed { 0 } else { id },
                                        &ServerMsg::Object { object: h.objects[&oid].clone() });
                                }
                                h.validate_object_seat_parent(oid, id, &mut state);
                                if h.objects[&oid].kind == ObjectKind::Ped && !h.is_world_ped(oid) {
                                    h.drive_traffic(oid, &state);
                                } else if h.objects[&oid].is_traffic() {
                                    // Its owner places it itself: nobody drives it.
                                    h.park_traffic(oid);
                                }
                                let street_driver = state.seat_parent != 0 && !h.is_world_ped(oid);
                                let says = Some(said(&state));
                                let speed = dist(state.velocity, [0.0; 3]).max(state.speed.abs());
                                let changed = h.object_relays.get_mut(&oid)
                                    .is_some_and(|r| {
                                        r.speed = speed;
                                        std::mem::replace(&mut r.said, says) != says
                                    });
                                Some((epoch, h.state_audience(Thing::Object(oid), state.pos, id, changed, false), street_driver))
                            } else { None }
                        };
                        if let Some(line) = refused { log(line); }
                        if let Some((epoch, mut others, street_driver)) = relay {
                            // An older game would wait for a car it is not told of.
                            if street_driver && others.iter().any(|(o, _)| !o.takes_traffic()) {
                                let old = others.extract_if(.., |(o, _)| !o.takes_traffic()).collect();
                                let state = PlayerState { seat_parent: 0, ..state };
                                relay_to(old, || Datagram::relay_object(oid, state, epoch),
                                    |o: Outbox, out| o.send(Kind::State(Thing::Object(oid), said(&state)), out));
                            }
                            relay_to(others, || Datagram::relay_object(oid, state, epoch),
                                |o, out| o.send(Kind::State(Thing::Object(oid), said(&state)), out));
                        }
                    }
                    None => {}
                },
                Err(e) => break match last_words(&mut incoming).await {
                    Some(said) => said,
                    None => (cut(&e), lost(&e.to_string(), moved.map(|at| heard.saturating_duration_since(at)))),
                },
            } },
        }
    };
    // Away for a moment: hold the place until the same key comes back.
    writer.abort();
    {
        let mut h = hub(&shared);
        if h.reset_things(id, session, false) { h.end_gesture(id); }
    }
    let mine = |h: &Hub| h.peers.get(&id).is_some_and(|p| p.conn.stable_id() == conn.stable_id());
    if proven && ended == "away for a moment" {
        let until = Instant::now() + AWAY_HOLD;
        while Instant::now() < until && mine(&hub(&shared)) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    // Closed here as its messages piled up: a lost link, not a kick.
    let (left, ended) = match behind.fell_behind() {
        Some(why) => ("lost", why),
        None => (left, ended),
    };
    let left = if left == "kicked" && hub(&shared).stopping { "stopped" } else { left };
    // Taken over by the same player's new connection: they are still in.
    let old = if depart(&shared, &me, conn.stable_id(), left, &log) { "" } else { "old connection " };
    log(format!("#{id} {} {old}out: {ended}", me.name));
    conn.close(0u32.into(), b"bye");
    Ok(())
}

/// What one connection may send of states and poses. Several times what a
/// game sends (20 states and 22 poses a second, its objects up to 20 each),
/// with room for what a stalled line lets go at once. More is not passed on:
/// each would go to everyone near.
struct Sent {
    states: Allowance,
    poses: Allowance,
    objects: Allowance,
    /// It has named the grant it sends an object under.
    grants: bool,
    told: bool,
}

impl Sent {
    fn new() -> Self {
        let limit = |burst: f32, every: u64| Allowance::new(Some(Limit { burst, every: Duration::from_micros(every) }));
        Sent { states: limit(300.0, 8_000), poses: limit(300.0, 8_000), objects: limit(8_000.0, 250), grants: false, told: false }
    }

    fn over(&mut self, log: &(dyn Fn(String) + Send + Sync), id: u32) {
        if !std::mem::replace(&mut self.told, true) {
            log(format!("#{id} sends states far faster than a game does: the rest is dropped"));
        }
    }
}

/// How soon a look or carried list held back by its limit is tried again:
/// one unit of either limit.
const HELD_AGAIN: Duration = Duration::from_millis(250);

/// Passes on player `id`'s newest death or respawn, if any waits and [`LIFE_LIMIT`] has room;
/// else it waits until `due`. Dropped if their connection was replaced or they are
/// in another zone by then: the games there never saw it happen.
fn tell_life(shared: &Shared, id: u32, session: u64, log: &Log, lives: &mut Allowance, held: &mut Option<(ServerMsg, u32, String)>, due: &mut Option<Instant>) {
    if held.is_none() { return; }
    if !lives.take() {
        due.get_or_insert_with(|| Instant::now() + HELD_AGAIN);
        return;
    }
    let Some((msg, zone, line)) = held.take() else { return };
    log(line);
    let h = hub(shared);
    if h.peers.get(&id).is_some_and(|p| p.session == session && p.zone == zone) { h.tell_about(id, &msg); }
}

/// Player `id`'s outfit, from their connection `connection`: kept for late
/// joiners and told to their zone.
/// Player `from`'s look as a game is sent it: without the pieces of a look made to
/// measure for a game that didn't say it makes copies from them (`made_looks`).
fn look_for(made_looks: bool, from: u32, items: &[u32], variants: &Option<crate::proto::LookVariants>) -> ServerMsg {
    ServerMsg::Look { from, items: items.to_vec(), variants: variants.clone().map(|v| v.for_peer(made_looks)) }
}

fn publish_look(shared: &Shared, id: u32, connection: usize, mut items: Vec<u32>, variants: Option<crate::proto::LookVariants>) {
    // A cut list is no longer the whole look.
    let cut = items.len() > 64;
    items.truncate(64);
    let variants = variants.and_then(|mut v| { v.whole &= !cut; v.checked(&items) });
    let mut h = hub(shared);
    let Some(me) = h.peers.get_mut(&id) else { return };
    // A replaced connection must not re-publish its old outfit.
    if me.conn.stable_id() != connection { return; }
    let (zone, seen) = (me.zone, me.watching.is_none());
    let newly_capable = !me.receives_looks;
    me.receives_looks = true;
    me.look = Some((items.clone(), variants.clone()));
    let (tx, mine_made) = (me.tx.clone(), me.made_looks);
    for (&other, p) in h.peers.iter().filter(|(other,p)| **other != id && p.zone == zone) {
        // One who spectates is shown in it when they come back.
        if seen && p.receives_looks {
            let _ = p.tx.send(look_for(p.made_looks, id, &items, &variants));
        }
        // Older outfit-aware clients never declared a capability:
        // their first Look is evidence their receiver understands it.
        if newly_capable && p.watching.is_none() && let Some((theirs, variants)) = &p.look {
            let _ = tx.send(look_for(mine_made, other, theirs, variants));
        }
    }
}

/// Player `id`'s carried weapons, from their connection `connection`: kept
/// for late joiners and told to their zone's games that take them.
fn publish_carried(shared: &Shared, id: u32, connection: usize, weapons: Vec<u32>) {
    let weapons = crate::proto::carried_list(weapons);
    let mut h = hub(shared);
    let Some(me) = h.peers.get_mut(&id) else { return };
    // Only a game that agreed to the feature sends it; a replaced
    // connection must not re-publish its old list.
    if !carries(me.mod_bits) || me.conn.stable_id() != connection { return; }
    if me.carried.as_ref() == Some(&weapons) { return; }
    me.carried = Some(weapons.clone());
    let zone = me.zone;
    if me.watching.is_some() { return; }
    let msg = ServerMsg::Carried { from: id, weapons };
    let mut once = reliable::Once::new(&msg);
    for p in h.peers.values().filter(|p| p.info.id != id && p.zone == zone && carries(p.mod_bits)) {
        once.send(&p.tx);
    }
}

/// Whether [`project_looks`] may make `msg` differ from player to player.
fn projected(msg: &ServerMsg) -> bool {
    matches!(
        msg,
        ServerMsg::Welcome { .. }
            | ServerMsg::Object {
                object: NetObject { looks: Some(_), .. }
            }
    )
}

fn project_looks(msg: &mut ServerMsg, bits: u32) {
    let project = |o: &mut NetObject| {
        if let Some(looks) = &mut o.looks { looks.for_peer(bits); }
    };
    match msg {
        ServerMsg::Welcome { objects, .. } => objects.iter_mut().for_each(project),
        ServerMsg::Object { object } => project(object),
        _ => {}
    }
}

/// The traffic light clock every game of this server is told: ms since the
/// server first told one.
fn light_clock_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    u64::try_from(START.get_or_init(Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// `world` as it leaves: stamped with the light clock of the moment.
fn stamped(mut world: World) -> World {
    world.light_ms = Some(light_clock_ms());
    world
}

/// `world` for a game with these features, as it leaves.
fn world_for_peer(world: World, bits: u32) -> World {
    stamped(known_world(world, bits))
}

/// `world` without what a game with these features doesn't know.
fn known_world(mut world: World, bits: u32) -> World {
    world.light_ms = None;
    world.empty_world &= bits & crate::world::EMPTY_WORLD != 0;
    // Every part on is said by sending none, as before parts existed.
    if !world.empty_world || world.empty_parts == Some(crate::proto::EmptyParts::ALL) {
        world.empty_parts = None;
    }
    world
}

#[test]
fn only_a_world_that_leaves_carries_the_light_clock() {
    // Two alike stay alike, however long there is between them.
    assert_eq!(known_world(World::default(), 0).light_ms, None);
    assert_eq!(known_world(stamped(World::default()), 0), World::default());
    let first = world_for_peer(World::default(), 0).light_ms.unwrap();
    std::thread::sleep(Duration::from_millis(5));
    assert!(world_for_peer(World::default(), 0).light_ms.unwrap() >= first + 5);
}

#[test]
fn empty_world_requires_a_mutual_offer() {
    use crate::world::{self, COMPACT_STATE, EMPTY_WORLD};
    let world = World { empty_world: true, ..World::default() };
    let new = welcome_bits(world::offer(), true, true).unwrap_or(0);
    assert!(world_for_peer(world, new).empty_world);
    assert!(!world_for_peer(World::default(), new).empty_world);
    for old in [None, Some(COMPACT_STATE)] {
        let old = welcome_bits(old, true, true).unwrap_or(0);
        assert_eq!(old & EMPTY_WORLD, 0);
        let wire = serde_json::to_value(world_for_peer(world, old)).unwrap();
        assert!(wire.get("empty_world").is_none());
        assert!(!serde_json::from_value::<World>(wire).unwrap().empty_world);
    }
    let wire = serde_json::to_value(world_for_peer(world, new)).unwrap();
    assert_eq!(wire.get("empty_world"), Some(&serde_json::Value::Bool(true)));
    assert!(serde_json::from_value::<World>(wire).unwrap().empty_world);
}

#[test]
fn empty_world_parts_go_only_with_an_empty_world() {
    use crate::proto::EmptyParts;
    let new = welcome_bits(crate::world::offer(), true, true).unwrap_or(0);
    // All parts on: the wire is the same as before parts existed.
    for parts in [None, Some(EmptyParts::ALL)] {
        let world = World { empty_world: true, empty_parts: parts, ..World::default() };
        let wire = serde_json::to_value(world_for_peer(world, new)).unwrap();
        assert!(wire.get("empty_parts").is_none());
        let back = serde_json::from_value::<World>(wire).unwrap();
        assert!(back.empty_part(EmptyParts::BLOCK_WEAPON_WHEEL) && back.empty_part(EmptyParts::HIDE_CASH));
    }
    let some = EmptyParts(EmptyParts::ALL.0 & !EmptyParts::BLOCK_WEAPON_WHEEL & !EmptyParts::HIDE_MAP_ICONS);
    let world = World { empty_world: true, empty_parts: Some(some), ..World::default() };
    let wire = serde_json::to_value(world_for_peer(world, new)).unwrap();
    assert_eq!(wire.get("empty_parts"), Some(&serde_json::json!(some.0)));
    let back = serde_json::from_value::<World>(wire).unwrap();
    assert!(!back.empty_part(EmptyParts::BLOCK_WEAPON_WHEEL) && !back.empty_part(EmptyParts::HIDE_MAP_ICONS));
    assert!(back.empty_part(EmptyParts::HIDE_CASH) && back.empty_part(EmptyParts::UNLIMITED_STAMINA));
    // A peer without an empty world gets no parts, and no part is on.
    let old = welcome_bits(None, true, true).unwrap_or(0);
    let wire = serde_json::to_value(world_for_peer(world, old)).unwrap();
    assert!(wire.get("empty_parts").is_none());
    assert!(!serde_json::from_value::<World>(wire).unwrap().empty_part(EmptyParts::HIDE_CASH));
}

/// The optional features this server takes up with a game that offered
/// `offered`. For legacy games without `WANTED` (Build 193), without wanted
/// levels it leaves out `SHARED_WANTED`: the game then keeps the police away,
/// as on a server from before them. Games that negotiate `WANTED` follow
/// `World::wanted` dynamically, so `SHARED_WANTED` stays negotiated and works
/// whenever wanted is enabled later or after moving out of a quiet start zone.
/// Without compact voice it leaves out `COMPACT_VOICE`: wideband games get each
/// voice frame whole.
/// A game that agreed to pass carried weapons on.
fn carries(bits: u32) -> bool {
    bits & crate::world::CARRIED_WEAPONS != 0
}

fn welcome_bits(offered: Option<u32>, wanted: bool, compact_voice: bool) -> Option<u32> {
    let bits = crate::world::accepted(offered)?;
    let bits = if wanted || bits & crate::world::WANTED != 0 {
        bits
    } else {
        bits & !crate::world::SHARED_WANTED
    };
    let bits = if compact_voice { bits } else { bits & !crate::world::COMPACT_VOICE };
    (bits != 0).then_some(bits)
}

/// The zone a connection starts in: the one a still-held connection with the
/// same key is in, else the server's `start` choice (`n`, or `n + id` for a
/// zone of their own), else 0. None when `n + id` does not fit.
fn join_zone(
    key: &str,
    held: Option<(&str, u32)>,
    start: Option<(u32, bool)>,
    id: u32,
) -> Option<u32> {
    match (held, start) {
        (Some((owner, zone)), _) if owner == key => Some(zone),
        (_, Some((zone, true))) => zone.checked_add(id),
        (_, Some((zone, false))) => Some(zone),
        _ => Some(0),
    }
}

/// Counts a broken state of player `id`'s (theirs, or their object's): the
/// line to log for the first only.
fn refuse_state(peer: &mut Peer, id: u32, object: Option<u32>, fault: crate::proto::StateFault) -> Option<String> {
    peer.bad_states = peer.bad_states.saturating_add(1);
    (peer.bad_states == 1).then(|| format!(
        "refused a state from #{id}{}: {fault} (said once; any more are counted until they leave)",
        object.map(|o| format!(" for object {o}")).unwrap_or_default()))
}

// Check the connection and remove its slot in the same critical section.
fn take_if_current<T: table::Placed>(peers: &mut table::Table<T>, id: u32, current: impl FnOnce(&T) -> bool) -> Option<T> {
    if peers.get(&id).is_some_and(current) { peers.remove(&id) } else { None }
}

/// How long a player who left is still named as a killer, and how recent
/// their hit on the victim must be: the victim's game sees the death, and
/// names who hit them last, up to its own kill window after the hit, by
/// when the killer may have quit.
const KILLER_GONE_FOR: Duration = Duration::from_secs(10);
/// The most players one attacker's recent hits are kept for.
const HITS_KEPT: usize = 16;

/// Who hurt whom lately (hits the server passed on), and the players the
/// others saw who left with such hits behind them.
#[derive(Default)]
struct Contacts {
    /// By attacker: the players they hurt (in which session of theirs, in
    /// which zone), and when; newest last.
    hits: HashMap<u32, Vec<(u32, u64, u32, Instant)>>,
    /// Players who left lately, kept only with hits of theirs.
    gone: HashMap<u32, Gone>,
}

/// A player who left: when, from which zone, with the hits they made just before.
#[derive(Clone, Debug, PartialEq)]
struct Gone {
    at: Instant,
    zone: u32,
    hits: Vec<(u32, u64, u32, Instant)>,
}

impl Contacts {
    /// Player `from`'s hit on player `victim` (in their session `session`)
    /// in `zone` was passed on.
    fn hit(&mut self, from: u32, (victim, session): (u32, u64), zone: u32, now: Instant) {
        let hits = self.hits.entry(from).or_default();
        hits.retain(|&(v, .., at)| v != victim && now.saturating_duration_since(at) <= KILLER_GONE_FOR);
        if hits.len() >= HITS_KEPT {
            hits.remove(0);
        }
        hits.push((victim, session, zone, now));
    }

    /// Player `id` left `zone`. Kept as a killer for a while only when the
    /// others saw them (`seen`) and they hurt someone lately.
    /// Player `victim` died or came back: the hits on them are spent, so
    /// none from this life backs a claim on the next death.
    fn spent(&mut self, victim: u32) {
        for hits in self.hits.values_mut() {
            hits.retain(|&(v, ..)| v != victim);
        }
        self.hits.retain(|_, hits| !hits.is_empty());
        for gone in self.gone.values_mut() {
            gone.hits.retain(|&(v, ..)| v != victim);
        }
        self.gone.retain(|_, gone| !gone.hits.is_empty());
    }

    fn left(&mut self, id: u32, seen: bool, zone: u32, now: Instant) {
        let mut hits = self.hits.remove(&id).unwrap_or_default();
        hits.retain(|&(.., at)| now.saturating_duration_since(at) <= KILLER_GONE_FOR);
        self.gone.retain(|g, gone| *g != id && now.saturating_duration_since(gone.at) <= KILLER_GONE_FOR);
        if seen && !hits.is_empty() {
            self.gone.insert(id, Gone { at: now, zone, hits });
        }
    }
}

/// Whether player `killer` is named as the killer of `victim` (in their
/// session `session`, in `zone`): someone else who hurt the victim in this
/// session and zone within [`KILLER_GONE_FOR`] before this (a hit the server
/// passed on), and is still here (`connected`) or left less than
/// [`KILLER_GONE_FOR`] ago from the victim's zone. The victim's game names
/// the killer, so a name with no such hit behind it is not taken.
fn killer_counts(killer: u32, (victim, session): (u32, u64), zone: Option<u32>, connected: bool, contacts: &Contacts, now: Instant) -> bool {
    if killer == victim {
        return false;
    }
    let lately = |at: Instant| now.saturating_duration_since(at) <= KILLER_GONE_FOR;
    let hurt = |hits: &[(u32, u64, u32, Instant)]| {
        hits.iter().any(|&(v, s, z, at)| v == victim && s == session && Some(z) == zone && lately(at))
    };
    if connected {
        return contacts.hits.get(&killer).is_some_and(|hits| hurt(hits));
    }
    contacts.gone.get(&killer).is_some_and(|g| lately(g.at) && Some(g.zone) == zone && hurt(&g.hits))
}

#[test]
fn a_killer_who_just_quit_keeps_the_kill_only_of_one_they_hurt() {
    let t = Instant::now();
    let soon = t + Duration::from_secs(3);
    // Player 1, in their session 10.
    let one = (1, 10);
    let mut c = Contacts::default();
    c.hit(2, one, 0, t);
    assert!(killer_counts(2, one, Some(0), true, &c, t));
    assert!(!killer_counts(1, one, Some(0), true, &c, t), "not oneself");
    assert!(!killer_counts(5, one, Some(0), false, &c, t), "never here, or left with no hit");
    c.hit(3, (4, 40), 0, t);
    c.left(2, true, 0, t);
    c.left(3, true, 0, t);
    assert!(killer_counts(2, one, Some(0), false, &c, soon));
    // Player 3 left with a hit on someone else only: no contact with 1.
    assert!(!killer_counts(3, one, Some(0), false, &c, soon));
    // Another zone, or too long after.
    assert!(!killer_counts(2, one, Some(5), false, &c, soon));
    assert!(!killer_counts(2, one, Some(0), false, &c, t + Duration::from_secs(11)));
    // A departed player who never hurt anyone is not kept at all.
    c.left(6, true, 0, t);
    assert!(!c.gone.contains_key(&6));
    // Nor one the others never saw (who never came in, or only watched).
    c.hit(7, one, 0, t);
    c.left(7, false, 0, t);
    assert!(!c.gone.contains_key(&7));
    // A hit long before leaving is no contact.
    c.hit(8, one, 0, t);
    c.left(8, true, 0, t + Duration::from_secs(20));
    assert!(!c.gone.contains_key(&8));
}

/// A departed killer's hit counts only for the session and zone it reached:
/// not once the victim came back (a new session under the same id), nor
/// after a zone change, even when the killer left from the victim's new zone.
#[test]
fn a_departed_killers_hit_counts_only_in_the_session_and_zone_it_reached() {
    let t = Instant::now();
    let soon = t + Duration::from_secs(3);
    let mut c = Contacts::default();
    // 2 hit player 1 in session 10, zone 0, and left.
    c.hit(2, (1, 10), 0, t);
    c.left(2, true, 0, t);
    assert!(killer_counts(2, (1, 10), Some(0), false, &c, soon));
    assert!(!killer_counts(2, (1, 11), Some(0), false, &c, soon), "1 came back since");
    // 3 hit 1 in zone 0; then both went to zone 5, and 3 left from there.
    c.hit(3, (1, 10), 0, t);
    c.left(3, true, 5, t);
    assert!(!killer_counts(3, (1, 10), Some(5), false, &c, soon), "the hit was in zone 0");
    // 4 hit 1 there, in zone 5.
    c.hit(4, (1, 10), 5, t);
    c.left(4, true, 5, t);
    assert!(killer_counts(4, (1, 10), Some(5), false, &c, soon));
}

/// A killer still on the server needs a hit of theirs too: a victim's game
/// can't name just anyone who is connected (#1409).
#[test]
fn a_connected_killer_needs_a_recent_hit_on_the_victim() {
    let t = Instant::now();
    let soon = t + Duration::from_secs(3);
    let mut c = Contacts::default();
    assert!(!killer_counts(2, (1, 10), Some(0), true, &c, t), "no hit at all");
    c.hit(2, (1, 10), 0, t);
    c.hit(3, (4, 40), 0, t);
    assert!(killer_counts(2, (1, 10), Some(0), true, &c, soon));
    assert!(!killer_counts(3, (1, 10), Some(0), true, &c, soon), "3 hurt someone else");
    assert!(!killer_counts(2, (1, 11), Some(0), true, &c, soon), "another session of 1");
    assert!(!killer_counts(2, (1, 10), Some(5), true, &c, soon), "another zone");
    assert!(!killer_counts(2, (1, 10), Some(0), true, &c, t + Duration::from_secs(11)), "too long ago");
    // A death spends the hits on the victim: no second claim from them.
    c.spent(1);
    assert!(!killer_counts(2, (1, 10), Some(0), true, &c, soon));
    assert!(!c.hits.contains_key(&2));
    assert_eq!(c.hits[&3].len(), 1, "other victims' hits stay");
    // The same for a departed killer's hits.
    c.hit(6, (1, 10), 0, t);
    c.hit(6, (4, 40), 0, t);
    c.left(6, true, 0, t);
    assert!(killer_counts(6, (1, 10), Some(0), false, &c, soon));
    c.spent(1);
    assert!(!killer_counts(6, (1, 10), Some(0), false, &c, soon));
    c.spent(4);
    assert!(!c.gone.contains_key(&6), "nothing left of 6");
}

#[test]
fn recent_hits_are_kept_to_a_few_players() {
    let t = Instant::now();
    let mut c = Contacts::default();
    for v in 0..40 {
        c.hit(2, (v, 1), 0, t);
    }
    c.hit(2, (39, 1), 0, t);
    let hits = &c.hits[&2];
    assert_eq!(hits.len(), HITS_KEPT);
    assert_eq!(hits.last().map(|h| h.0), Some(39), "one hit a victim, the newest");
}

/// Takes a player out, with what was theirs: false if `connection` is not
/// theirs any more.
fn depart(shared: &Shared, me: &PlayerInfo, connection: usize, reason: &'static str, log: &Log) -> bool {
    let id = me.id;
    let (handed, removed, scripts, drain, bad_states, taken) = {
        let mut h = hub(shared);
        if h.peers.get(&id).is_some_and(|p| p.conn.stable_id() == connection) {
            h.end_gesture(id);
        }
        let Some(peer) = take_if_current(&mut h.peers, id, |p| p.conn.stable_id() == connection) else { return false };
        h.interest.forget(Thing::Player(id));
        h.retire_things(id);
        let zone = peer.zone;
        for gone in h.player_ids.depart(&me.key, id, !me.is_guest()) {
            h.player_sequences.remove(&gone);
        }
        let taken = h.release_cars((id, connection), zone);
        // Still the killer of one they hurt, for a death seen just after they quit.
        h.contacts.left(id, peer.announced && peer.watching.is_none(), zone, Instant::now());
        let (handed, removed) = h.give_up(id, zone);
        // One who spectated was gone from the others' games already.
        if peer.announced && peer.watching.is_none() { h.tell_zone(zone, id, &ServerMsg::Left { id }); }
        for o in &handed { h.tell_zone(zone, 0, &ServerMsg::Object { object: o.clone() }); }
        for &object in &removed { h.tell_zone(zone, 0, &ServerMsg::Removed { object }); }
        let scripts = if peer.announced { h.scripts.clone() } else { None };
        let drain = h.wanted_drain_if_pending();
        (handed, removed, scripts, drain, peer.bad_states, taken)
    };
    if bad_states > 1 { log(format!("#{id} left: {bad_states} broken states of theirs refused in all")); }
    // External callbacks and logs must not run with the hub locked.
    if let Some(gate) = drain {
        drain_wanted_events(shared, &gate);
    }
    if let Some(s) = scripts { s.left(me, reason); }
    taken.into_iter().for_each(|l| log(l));
    for o in handed { log(format!("object {} handed to #{} (#{id} left)", o.id, o.owner)); }
    for oid in removed { log(format!("object {oid} removed (no one left)")); }
    true
}

#[test]
fn a_server_without_wanted_levels_leaves_shared_wanted_out() {
    use crate::world::{
        CAR_LOOKS, COMPACT_POSE, COMPACT_STATE, COMPACT_VOICE, EMPTY_WORLD, LARGE_LOOKS,
        PHONE_HELD, RADIO_VOICE, SHARED_WANTED, SHOVE, STATION_AUDIO, STREAM_FILES, WANTED, offer,
    };
    let all = offer();
    let legacy = all.map(|b| b & !WANTED);
    assert_eq!(welcome_bits(all, true, true), all);
    assert_ne!(welcome_bits(all, true, true).unwrap() & SHARED_WANTED, 0);
    // Clients offering WANTED follow World::wanted dynamically, so SHARED_WANTED stays negotiated.
    assert_eq!(welcome_bits(all, false, true), all);
    // Legacy Build 193 clients without WANTED still have SHARED_WANTED stripped when wanted is off.
    assert_eq!(
        welcome_bits(legacy, false, true),
        Some(
            SHOVE
                | COMPACT_POSE
                | COMPACT_STATE
                | CAR_LOOKS
                | LARGE_LOOKS
                | COMPACT_VOICE
                | RADIO_VOICE
                | crate::world::RADIO2_VOICE
                | EMPTY_WORLD
                | STREAM_FILES
                | STATION_AUDIO
                | PHONE_HELD
                | crate::world::LOCAL_POPULATION
                | crate::world::GRAPPLE
                | crate::world::GRAPPLE_RENEW
                | crate::world::STREAM_SOUNDS
                | crate::world::GESTURES
                | crate::world::GESTURE_READY
                | crate::world::VOICE_EFFECTS
                | crate::world::BIG_BUNDLES
                | crate::world::KEYED_MODELS
                | crate::world::LARGE_MODEL_PACKS
                | crate::world::CARRIED_WEAPONS
                | crate::world::SCRIPT_PROPS
                | crate::world::ATTACHED_PROPS
        )
    );
    assert_eq!(welcome_bits(Some(SHARED_WANTED), true, true), Some(SHARED_WANTED));
    assert_eq!(welcome_bits(Some(SHARED_WANTED), false, true), None, "nothing left: as an old server");
    assert_eq!(welcome_bits(None, true, true), None);
    assert!(ServerOptions::default().wanted, "on by default");
}

#[test]
fn a_server_without_compact_voice_leaves_it_out() {
    use crate::world::{COMPACT_VOICE, SHARED_WANTED, WANTED, offer};
    let all = offer();
    let legacy = all.map(|b| b & !WANTED);
    assert_ne!(welcome_bits(all, true, true).unwrap() & COMPACT_VOICE, 0);
    assert_eq!(welcome_bits(all, true, false), all.map(|b| b & !COMPACT_VOICE), "only that bit");
    assert_eq!(welcome_bits(all, false, false), all.map(|b| b & !COMPACT_VOICE));
    assert_eq!(
        welcome_bits(legacy, false, false),
        legacy.map(|b| b & !COMPACT_VOICE & !SHARED_WANTED)
    );
    assert_eq!(welcome_bits(Some(COMPACT_VOICE), true, false), None, "nothing left: as an old server");
    assert!(ServerOptions::default().compact_voice, "on by default");
}

#[test]
fn build_policy_covers_missing_old_equal_newer_and_off() {
    let policy = BuildPolicy::default();
    assert!(!policy.refuse);
    assert_eq!(policy.minimum(), crate::BUILD);
    let old = crate::BUILD - 1;
    assert!(policy.notice(None).unwrap().starts_with(&format!("Your NextM is older than build {}.", crate::BUILD)));
    assert!(policy.notice(Some(old)).unwrap().contains(&format!("(build {old})")));
    assert!(policy.notice(Some(crate::BUILD)).is_none());
    assert!(policy.notice(Some(crate::BUILD + 1)).is_none());
    assert!(BuildPolicy { min_build: old, ..policy }.notice(Some(old)).is_none());
    let too_high = BuildPolicy { min_build: u32::MAX, refuse: true, same: false };
    assert!(too_high.notice(Some(crate::BUILD + 1)).is_none());
    let off = BuildPolicy { min_build: 0, refuse: true, same: false };
    assert!(off.notice(None).is_none() && off.notice(Some(0)).is_none());
    assert!(policy.other_build(Some(old)).is_none() && policy.other_build(None).is_none(), "any build, unless asked");
}

#[test]
fn a_server_for_its_own_build_turns_every_other_away() {
    let same = BuildPolicy { same: true, ..BuildPolicy::default() };
    assert!(same.other_build(Some(crate::BUILD)).is_none());
    for other in [Some(crate::BUILD - 1), Some(crate::BUILD + 1), None] {
        let said = same.other_build(other).unwrap();
        assert_eq!(crate::same_build::wanted(&said), Some(crate::BUILD), "{said}");
    }
    // One answer only: no second message about an old build.
    assert!(same.notice(Some(crate::BUILD - 1)).is_none() && same.notice(None).is_none());
    // A chosen minimum does not open it to other builds.
    assert!(BuildPolicy { min_build: 0, ..same }.other_build(Some(crate::BUILD + 1)).is_some());
}

#[test]
fn welcome_keeps_small_bytes_and_spills_a_busy_zone_once_before_changes() {
    use crate::proto::{MAX_MESSAGE, VehicleLooks, checked_body};
    let envelope = |objects| ServerMsg::Welcome {
        console: Some(crate::proto::console::ALL),
        id: 25, players: vec![PlayerInfo { id: 1, name: "quoted \"text\"".into(), key: "a".repeat(64), fluxer: Some("1".repeat(20)) }],
        world: World::default(), objects, things: None, street_session: Some(123), mod_v1: Some(1), vehicle_looks: Some(true),
        same_build: None, discord: None,
        resources: vec![ResourceRef { name: "chat".into(), hash: "b".repeat(64), area: None, reach: None, cost: None }],
    };
    let all: Vec<_> = (0..4992u32).map(|i| NetObject { auto_place: false,
        id: i + 1, owner: i / 208 + 1, kind: if i % 208 < 96 { ObjectKind::Ped } else { ObjectKind::Vehicle },
        model: 1234567890123456789, pos: [i as f32, 2.125, 3.375], heading: 179.625, tag: 0,
        parked_source: None, street: None, paint_epoch: None, paint: None, owner_epoch: 0,
        preset: None, looks: (i % 208 >= 192).then(|| VehicleLooks {
            version: 1, model: 1234567890123456789, kit: 7,
            parts: (0..64).map(|j| (1234567890 + j, 2234567890 + j)).collect(),
            ..VehicleLooks::default()
        }),
    }).collect();
    let (tx, mut rx) = reliable::channel(None);
    let mut small = envelope(Vec::new());
    let base = checked_body(&small, MAX_MESSAGE).unwrap().len();
    let at = all.last().unwrap().pos;
    fill_welcome(&mut small, base, all[..208].iter(), Some(at), &tx);
    assert_eq!(checked_body(&small, MAX_MESSAGE).unwrap(), serde_json::to_vec(&envelope(all[..208].to_vec())).unwrap());
    assert!(rx.try_recv().is_err());

    let mut large = envelope(Vec::new());
    fill_welcome(&mut large, base, all.iter(), Some(at), &tx);
    let body = checked_body(&large, MAX_MESSAGE).unwrap();
    let ServerMsg::Welcome { mut objects, .. } = serde_json::from_slice(&body).unwrap() else { panic!() };
    assert!(!objects.is_empty() && objects.len() < all.len());
    assert!(body.len() + 1 + serde_json::to_vec(&all[all.len() - 1 - objects.len()]).unwrap().len() > MAX_MESSAGE);
    tx.send(ServerMsg::Removed { object: 1 }).unwrap();
    while objects.len() < all.len() {
        let bytes = checked_body(&rx.try_recv().unwrap(), MAX_MESSAGE).unwrap();
        let ServerMsg::Object { object } = serde_json::from_slice(&bytes).unwrap() else { panic!() };
        objects.push(object);
    }
    assert!(objects.iter().eq(all.iter().rev()));
    assert_eq!(rx.try_recv().unwrap(), ServerMsg::Removed { object: 1 });
    assert!(rx.try_recv().is_err());
}

#[cfg(test)]
mod fluxer_name_tests {
    use super::*;

    #[test]
    fn an_admin_is_listed_by_key_or_by_a_checked_fluxer_account() {
        let account = |id: &str| crate::fluxer::Account { id: id.into(), username: "sam".into(), global_name: None, avatar: None };
        let admins: std::collections::HashSet<String> = ["abc".to_owned(), fluxer_admin(" 42 ")].into();
        assert_eq!(fluxer_admin(" 42 "), "fluxer:42");
        assert!(is_admin(&admins, "abc", None));
        assert!(is_admin(&admins, "abc", Some(&account("7"))));
        assert!(is_admin(&admins, "other", Some(&account("42"))));
        assert!(!is_admin(&admins, "other", Some(&account("43"))));
        // No checked account (an open server): only the key counts.
        assert!(!is_admin(&admins, "other", None));
    }

    #[test]
    fn the_display_name_is_used_then_the_username() {
        let account = |shown: Option<&str>, username: &str| crate::fluxer::Account {
            id: "42".into(),
            username: username.into(),
            global_name: shown.map(Into::into),
            avatar: None,
        };
        let open = |_: &str| false;
        assert_eq!(fluxer_name(&account(Some("Sam the Great"), "sam"), open).as_deref(), Ok("Sam the Great"));
        assert_eq!(fluxer_name(&account(None, "sam"), open).as_deref(), Ok("sam"));
        assert_eq!(fluxer_name(&account(Some("  "), "sam"), open).as_deref(), Ok("sam"));
        // Control characters go, and a long name is cut as typed names are.
        assert_eq!(fluxer_name(&account(Some(" Sam\u{7}  "), "sam"), open).as_deref(), Ok("Sam"));
        assert_eq!(fluxer_name(&account(Some(&"x".repeat(40)), "sam"), open).unwrap().len(), 32);
        // A display name the host blocks: the username.
        let blocks_great = |n: &str| n.contains("Great");
        assert_eq!(fluxer_name(&account(Some("Sam the Great"), "sam"), blocks_great).as_deref(), Ok("sam"));
        // Neither allowed: refused, saying what to do.
        let blocks_all = |_: &str| true;
        assert_eq!(fluxer_name(&account(Some("Sam"), "sam"), blocks_all), Err(FLUXER_NAME_REFUSED.to_owned()));
    }
}

#[cfg(test)]
mod last_words_tests {
    use super::*;

    #[test]
    fn a_goodbye_still_waiting_is_heard_when_the_connection_goes() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let after = |said: Vec<Result<Option<ClientMsg>, Error>>| {
            let (tx, mut rx) = mpsc::channel(16);
            for s in said {
                tx.try_send(s).unwrap();
            }
            drop(tx);
            rt.block_on(last_words(&mut rx)).map(|(reason, words)| format!("{reason}: {words}"))
        };
        let gone = || Err(Error::Io("connection lost".into()));
        let ping = || Ok(Some(ClientMsg::Ping { to: 1, nonce: 2 }));
        assert_eq!(after(vec![ping(), Ok(Some(ClientMsg::Bye { code: Some(0) })), Ok(None)]).as_deref(), Some("quit: closed the game"));
        assert_eq!(after(vec![Ok(Some(ClientMsg::Bye { code: None })), gone()]).as_deref(), Some("quit: said bye"));
        assert_eq!(after(vec![Ok(Some(ClientMsg::Bye { code: Some(0xC000_0005) })), gone()]).as_deref(), Some("crashed: the game crashed (c0000005)"));
        // Keeps their place, as when it is read in time.
        assert_eq!(after(vec![Ok(Some(ClientMsg::Away)), gone()]).as_deref(), Some("lost: away for a moment"));
        // Gone without a word.
        assert_eq!(after(vec![ping(), gone()]), None);
        assert_eq!(after(vec![Ok(None)]), None);
        assert_eq!(after(vec![]), None);
    }
}

#[cfg(test)]
mod object_window_tests {
    use super::*;

    #[test]
    fn departure_can_only_take_its_own_connection_once() {
        impl table::Placed for usize {
            fn spots(&self) -> [Option<[f32; 3]>; 2] { [None; 2] }
            fn link(&self) -> Option<u32> { None }
        }
        let mut peers = table::Table::default();
        peers.insert(8, 13usize);
        assert_eq!(take_if_current(&mut peers, 8, |c| *c == 7), None);
        assert_eq!(peers.get(&8), Some(&13));
        assert_eq!(take_if_current(&mut peers, 8, |c| *c == 13), Some(13));
        assert_eq!(take_if_current(&mut peers, 8, |_| true), None);
    }

    #[test]
    fn outcomes_are_exclusive_and_interval_rotation_is_destructive() {
        let mut w = ObjectWindow::default();
        let bad = [f32::NAN; 3];
        assert!(w.reject_share(ObjectKind::Ped, true, 0, &bad, 0.0));
        assert!(w.reject_share(ObjectKind::Vehicle, false, 0, &bad, 0.0));
        assert!(w.reject_share(ObjectKind::Ped, false, 1, &bad, 0.0));
        assert!(!w.reject_share(ObjectKind::Ped, false, 1, &[0.0; 3], 0.0));
        let snapshot = std::mem::take(&mut w);
        assert_eq!(snapshot.share_cap, [1, 0]);
        assert_eq!(snapshot.share_zero_tag, [0, 1]);
        assert_eq!(snapshot.share_nonfinite, [1, 0]);
        assert_eq!(w, ObjectWindow::default());
    }

    #[test]
    fn follower_share_gate_only_covers_same_nearby_road_deck() {
        let f = [0.0, 0.0, 0.0];
        let l = [10.0, 0.0, 0.0];
        assert!(follower_ambient_overlap(f, l, [40.0, 0.0, 0.0]));
        assert!(!follower_ambient_overlap(f, l, [56.0, 0.0, 0.0]));
        assert!(!follower_ambient_overlap(f, l, [1.0, 0.0, 6.0]));
        assert!(!follower_ambient_overlap(f, [10.0, 0.0, 6.0], [1.0, 0.0, 0.0]));
        assert!(!follower_ambient_overlap(f, [85.0, 0.0, 0.0], [10.0, 0.0, 0.0]));
    }

    #[test]
    fn a_seat_is_held_by_one_player() {
        use crate::proto::flags::{DRIVER, IN_VEHICLE};
        let now = Some(Instant::now());
        let old = Instant::now().checked_sub(Duration::from_secs(3));
        let drive = DRIVER | IN_VEHICLE;
        // Player 1 drives car 9, player 2 sits in seat 0.
        let holders = [(1, Some(9), -1, now, None), (2, Some(9), 0, None, now)];
        assert_eq!(seat_clash(holders, 3, 9, -1, drive), Some(true));
        assert_eq!(seat_clash(holders, 3, 9, 0, IN_VEHICLE), Some(false));
        assert_eq!(seat_clash(holders, 3, 9, 1, IN_VEHICLE), None);
        // Your own link and another car never clash.
        assert_eq!(seat_clash(holders, 1, 9, -1, drive), None);
        assert_eq!(seat_clash(holders, 3, 8, -1, drive), None);
        // A link 3 s old has let the seat go (a driver swap).
        assert_eq!(seat_clash([(1, Some(9), -1, old, None)], 3, 9, -1, drive), None);
    }

    #[test]
    fn a_wheel_change_is_brief_and_bound_to_one_nearby_car_and_owner() {
        let started = Instant::now();
        let change = WheelChange { car: 7, epoch: 3, from: [0.; 3], started, speed: 0. };
        let stopped = PlayerState { pos: [45., 0., 0.], ..Default::default() };
        let now = started + Duration::from_millis(1500);
        assert!(change.follow(7, 3, [0.; 3], &stopped, now).is_none());
        let moving = PlayerState { velocity: [30., 0., 0.], ..stopped };
        let change = change.follow(7, 3, [0.; 3], &moving, now).unwrap();
        assert!(change.follow(7, 3, [0.; 3], &stopped, now).is_some());
        assert!(change.follow(8, 3, [0.; 3], &moving, now).is_none());
        assert!(change.follow(7, 4, [0.; 3], &moving, now).is_none());
        assert!(change.follow(7, 3, [16., 0., 0.], &moving, now).is_none());
        assert!(change.follow(7, 3, [0.; 3], &moving, started + Duration::from_secs(2)).is_none());
        let far = PlayerState { pos: [201., 0., 0.], velocity: [200., 0., 0.], ..moving };
        assert!(change.follow(7, 3, [0.; 3], &far, now).is_none());
    }

    #[test]
    fn a_second_driver_keeps_the_wheel_only_as_the_cars_owner() {
        for owner in [false, true] {
            assert!(keeps_wheel(None, owner));
            assert!(keeps_wheel(Some(false), owner), "a passenger seat clash is only counted");
        }
        assert!(!keeps_wheel(Some(true), false));
        assert!(keeps_wheel(Some(true), true));
    }

    #[test]
    fn kind_counts_do_not_wrap_or_alias() {
        let mut pair = [u64::MAX, 0];
        bump(&mut pair, ObjectKind::Ped);
        bump(&mut pair, ObjectKind::Vehicle);
        assert_eq!(pair, [u64::MAX, 1]);
    }
}

#[test]
fn reusing_the_same_id_cannot_pass_a_scene_to_another_identity() {
    let held = Some(("original", 1007));
    assert_eq!(join_zone("original", held, None, 4), Some(1007));
    assert_eq!(join_zone("replacement", held, None, 4), Some(0));
    assert_eq!(join_zone("original", None, None, 4), Some(0));
}

#[test]
fn a_chosen_start_zone_is_for_new_connections_only() {
    let held = Some(("original", 1007));
    // A still-held connection keeps its zone, whatever the server chose since.
    assert_eq!(join_zone("original", held, Some((50, true)), 4), Some(1007));
    assert_eq!(
        join_zone("replacement", held, Some((50, false)), 4),
        Some(50)
    );
    assert_eq!(
        join_zone("replacement", held, Some((50, true)), 4),
        Some(54)
    );
    assert_eq!(join_zone("new", None, Some((0, true)), 9), Some(9));
    // `n + id` that does not fit gives no zone.
    assert_eq!(join_zone("new", None, Some((u32::MAX, true)), 1), None);
    assert_eq!(
        join_zone("new", None, Some((u32::MAX, false)), 1),
        Some(u32::MAX)
    );
}

#[cfg(test)]
#[path = "crowd_meter.rs"]
pub(crate) mod crowd_meter;

#[cfg(test)]
mod car_looks_tests {
    use super::*;

    #[test]
    fn looks_are_not_set_on_a_car_whose_owner_is_not_connected() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 2, ..Default::default() };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let car: NetObject = serde_json::from_str(r#"{"id":8,"owner":99,"kind":"vehicle","model":77,"pos":[0,0,0],"heading":0}"#).unwrap();
        hub(&server.hub).objects.insert(8, car);
        let set = crate::proto::VehicleLooks { kit: 5, parts: vec![(1, 2)], ..Default::default() };
        assert_eq!(server.handle().set_car_looks(8, set), Err("its owner is not connected"));
        assert_eq!(server.handle().car_looks(8), None);
    }

    #[test]
    fn large_look_handover_keeps_full_revision_and_projects_only_old_peers() {
        use crate::proto::{VehicleLooks, LooksCacheResult, VEHICLE_LOOKS_SLOT_LIVERY};
        use crate::world::LARGE_LOOKS;
        let bits = welcome_bits(Some(LARGE_LOOKS), false, true).unwrap();
        let old = welcome_bits(None, false, true).unwrap_or(0);
        let mut object: NetObject = serde_json::from_str(r#"{"id":8,"owner":2,"kind":"vehicle","model":77,"pos":[0,0,0],"heading":0}"#).unwrap();
        let mut look = VehicleLooks { version: 1, model: 77, parts: (1..256).map(|i| (i, i)).collect(), ..Default::default() };
        look.parts.push((VEHICLE_LOOKS_SLOT_LIVERY, 500));
        assert_eq!(object.cache_looks(2, look.clone()), LooksCacheResult::Updated);
        object.assign_owner(3);
        let full = look.canonicalized();
        assert_eq!(object.looks.as_ref(), Some(&full));
        let mut upload = full.clone();
        upload.for_peer(old);
        assert_eq!(upload.parts, full.parts[..64]);
        assert_eq!(upload.parts[0], (VEHICLE_LOOKS_SLOT_LIVERY, 500));
        assert!(!upload.parts_complete);
        let mut hello = ServerMsg::Welcome { console: None, id: 3, players: vec![], world: World::default(),
            objects: vec![object.clone()], resources: vec![], things: None, street_session: None,
            mod_v1: None, vehicle_looks: Some(true), same_build: None, discord: None };
        project_looks(&mut hello, old);
        let ServerMsg::Welcome { objects, .. } = hello else { panic!() };
        assert_eq!(objects[0].looks.as_ref(), Some(&upload));
        for (mask, expected) in [(old, &upload), (bits, &full)] {
            let mut update = ServerMsg::Object { object: object.clone() };
            project_looks(&mut update, mask);
            let ServerMsg::Object { object } = update else { panic!() };
            assert_eq!(object.looks.as_ref(), Some(expected));
        }
        upload.version = 2;
        assert_eq!(object.cache_peer_looks(3, upload.clone(), old), LooksCacheResult::Unchanged);
        assert_eq!(object.looks.as_ref(), Some(&full));
        upload.parts[0].1 = 501;
        upload.parts.pop(); // legacy omission is not a removal
        upload.dirt_level = Some(15);
        assert_eq!(object.cache_peer_looks(3, upload.clone(), old), LooksCacheResult::Updated);
        let merged = object.looks.as_ref().unwrap();
        assert_eq!(merged.parts[0], (VEHICLE_LOOKS_SLOT_LIVERY, 501));
        assert_eq!(merged.parts[1..], full.parts[1..]);
        assert!(merged.parts_complete);
        assert_eq!(merged.dirt_level, Some(15));
        upload.version = 3;
        upload.preset = 23;
        assert_eq!(object.cache_peer_looks(3, upload, old), LooksCacheResult::Rejected);
        look.version = 3;
        assert_eq!(object.cache_looks(2, look.clone()), LooksCacheResult::Rejected);
        assert_eq!(object.cache_peer_looks(3, look, bits), LooksCacheResult::Updated);
    }
}

#[cfg(test)]
mod wanted_policy_tests {
    use super::*;
    use crate::{Client, Identity};

    struct WantedRecorder {
        handle: Handle,
        events: Mutex<Vec<String>>,
    }

    impl WantedRecorder {
        fn new(handle: Handle) -> Arc<Self> {
            Arc::new(Self {
                handle,
                events: Mutex::new(Vec::new()),
            })
        }

        fn take(&self) -> Vec<String> {
            std::mem::take(&mut *self.events.lock().unwrap())
        }
    }

    impl Scripts for WantedRecorder {
        fn joined(&self, _: &PlayerInfo) {}
        fn left(&self, _: &PlayerInfo, _: &'static str) {}
        fn event(&self, _: u32, _: String, _: Vec<serde_json::Value>) {}
        fn command(&self, _: u32, line: String) {
            self.events.lock().unwrap().push(format!("cmd {line}"));
        }
        fn wanted_changed(&self, player: &PlayerInfo, level: u8, previous: u8) {
            // Re-entering Handle proves the hub lock was dropped before dispatch.
            let _ = self.handle.wanted_level(player.id);
            self.events
                .lock()
                .unwrap()
                .push(format!("wanted {} {level}<-{previous}", player.id));
        }
        fn busted(&self, player: &PlayerInfo, pos: [f32; 3], wanted: u8) {
            let _ = self.handle.wanted_level(player.id);
            self.events
                .lock()
                .unwrap()
                .push(format!("busted {} {pos:?} {wanted}", player.id));
        }
    }

    /// A script event over the message limit is left out by the game that
    /// sends it; the player stays in and what comes next still arrives.
    #[test]
    fn an_oversized_event_is_left_out_and_the_player_stays() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let handle = server.handle();
        let rec = WantedRecorder::new(handle.clone());
        server.set_scripts(rec.clone());
        let a = Client::connect(&server.addr.to_string(), "alice", Identity::generate().unwrap()).unwrap();
        let ia = id_of(&a);
        until(|| handle.players().len() == 1);
        let huge = "x".repeat(crate::proto::MAX_MESSAGE + 1);
        a.emit("contacts", vec![huge.into()]);
        a.command("after_big");
        until(|| rec.events.lock().unwrap().iter().any(|e| e == "cmd after_big"));
        assert_eq!(id_of(&a), ia);
        assert!(a.joined());
        assert_eq!(handle.players().len(), 1);
    }

    struct FiredRecorder {
        shots: Mutex<Vec<(u32, Shot)>>,
    }

    impl Scripts for FiredRecorder {
        fn joined(&self, _: &PlayerInfo) {}
        fn left(&self, _: &PlayerInfo, _: &'static str) {}
        fn event(&self, _: u32, _: String, _: Vec<serde_json::Value>) {}
        fn command(&self, _: u32, _: String) {}
        fn fired(&self, player: &PlayerInfo, shot: Shot) {
            self.shots.lock().unwrap().push((player.id, shot));
        }
    }

    /// A player's state with a shot in it reaches the scripts once, with the
    /// weapon and the place; one from a dead player never does.
    #[test]
    fn a_shot_state_reaches_the_scripts_and_a_dead_one_does_not() {
        use crate::proto::flags::{DEAD, SHOOTING};
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let handle = server.handle();
        let rec = Arc::new(FiredRecorder { shots: Mutex::default() });
        server.set_scripts(rec.clone());
        let a = Client::connect(&server.addr.to_string(), "alice", Identity::generate().unwrap()).unwrap();
        let ia = id_of(&a);
        until(|| handle.players().len() == 1);
        let state = |seq: u32, flags: u16, health: i16| PlayerState {
            seq,
            pos: [1.0, 2.0, 3.0],
            weapon: 0x1234,
            aim: [4.0, 5.0, 6.0],
            flags,
            health,
            ..PlayerState::default()
        };
        // Dead: the state is taken (the place is kept) and says nothing to the scripts.
        let mut seq = 1;
        until(|| {
            a.send_state(state(seq, SHOOTING | DEAD, 0));
            seq += 1;
            handle.player(ia).is_some_and(|(_, at)| at == Some([1.0, 2.0, 3.0]))
        });
        assert!(rec.shots.lock().unwrap().is_empty());
        until(|| {
            a.send_state(state(seq, SHOOTING, 100));
            seq += 1;
            !rec.shots.lock().unwrap().is_empty()
        });
        let shots = rec.shots.lock().unwrap().clone();
        let (who, shot) = shots[0];
        assert_eq!(who, ia);
        assert_eq!((shot.weapon, shot.at, shot.aim, shot.in_car), (0x1234, [1.0, 2.0, 3.0], Some([4.0, 5.0, 6.0]), false));
        assert!(shot.count >= 1);
    }

    fn until(mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !ok() {
            assert!(Instant::now() < end, "condition never met");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn id_of(c: &Client) -> u32 {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(id) = c.view().id {
                return id;
            }
            assert!(Instant::now() < end, "client never joined");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_wanted(rec: &WantedRecorder, handle: &Handle, id: u32, level: u8, previous: u8) {
        let expected = format!("wanted {id} {level}<-{previous}");
        until(|| {
            handle.wanted_level(id) == Some(level)
                && rec.events.lock().unwrap().iter().any(|e| e == &expected)
        });
    }

    fn set_pos(c: &Client, handle: &Handle, id: u32, pos: [f32; 3]) {
        let mut seq = 1u32;
        until(|| {
            if handle.player(id).is_some_and(|(_, at)| at == Some(pos)) {
                return true;
            }
            c.send_state(PlayerState {
                seq,
                pos,
                ..PlayerState::default()
            });
            seq += 1;
            false
        });
    }

    #[test]
    fn policy_changes_and_zone_moves_dispatch_wanted_changed_once() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            max_players: 8,
            world: World {
                wanted: Some(true),
                max_wanted: Some(5),
                ..World::default()
            },
            ..Default::default()
        };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let handle = server.handle();
        let rec = WantedRecorder::new(handle.clone());
        server.set_scripts(rec.clone());
        let addr = server.addr.to_string();

        let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
        let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
        let (ia, ib) = (id_of(&a), id_of(&b));
        until(|| handle.players().len() == 2);

        let zero_limit = Limit {
            burst: 0.0,
            every: Duration::from_secs(60),
        };

        // 1. set_world lowering max_wanted dispatches once for capped peers, never for unchanged
        //    peers, and clamps/clears any throttled pending_wanted_level consistently.
        a.wanted_changed(5);
        b.wanted_changed(2);
        wait_wanted(&rec, &handle, ia, 5, 0);
        wait_wanted(&rec, &handle, ib, 2, 0);
        rec.take();

        {
            let mut h = hub(&server.hub);
            let p = h.peers.get_mut(&ia).unwrap();
            p.wanted_limit = Allowance::new(Some(zero_limit));
            p.pending_wanted_level = Some(6);
        }
        handle.set_world(|w| w.max_wanted = Some(3));
        assert_eq!(handle.wanted_level(ia), Some(3));
        assert_eq!(handle.wanted_level(ib), Some(2));
        assert_eq!(hub(&server.hub).peers[&ia].pending_wanted_level, None);
        assert_eq!(rec.take(), vec![format!("wanted {ia} 3<-5")]);
        hub(&server.hub).peers.get_mut(&ia).unwrap().wanted_limit =
            Allowance::new(Some(WANTED_LIMIT));

        // Client confirming the already-stored capped level must not emit a duplicate edge.
        a.wanted_changed(3);
        a.command("after_cap");
        until(|| rec.events.lock().unwrap().iter().any(|e| e == "cmd after_cap"));
        assert_eq!(rec.take(), vec!["cmd after_cap".to_owned()]);

        // Lowering max_wanted again preserves a still-differing lower pending level while
        // dispatching once for the committed drop.
        b.wanted_changed(0);
        wait_wanted(&rec, &handle, ib, 0, 2);
        rec.take();
        {
            let mut h = hub(&server.hub);
            let p = h.peers.get_mut(&ia).unwrap();
            p.wanted_limit = Allowance::new(Some(zero_limit));
            p.pending_wanted_level = Some(1);
        }
        handle.set_world(|w| w.max_wanted = Some(2));
        assert_eq!(handle.wanted_level(ia), Some(2));
        assert_eq!(handle.wanted_level(ib), Some(0));
        assert_eq!(hub(&server.hub).peers[&ia].pending_wanted_level, Some(1));
        assert_eq!(rec.take(), vec![format!("wanted {ia} 2<-3")]);

        // 2. set_world disabling wanted clears stars + pending level and dispatches once per
        //    active peer (never for peers already at 0).
        handle.set_world(|w| w.wanted = Some(false));
        assert_eq!(handle.wanted_level(ia), Some(0));
        assert_eq!(handle.wanted_level(ib), Some(0));
        assert_eq!(hub(&server.hub).peers[&ia].pending_wanted_level, None);
        assert_eq!(rec.take(), vec![format!("wanted {ia} 0<-2")]);
        hub(&server.hub).peers.get_mut(&ia).unwrap().wanted_limit =
            Allowance::new(Some(WANTED_LIMIT));

        a.wanted_changed(0);
        a.command("after_disable");
        until(|| rec.events.lock().unwrap().iter().any(|e| e == "cmd after_disable"));
        assert_eq!(rec.take(), vec!["cmd after_disable".to_owned()]);

        // Re-enabling wanted never dispatches spurious edges.
        handle.set_world(|w| {
            w.wanted = Some(true);
            w.max_wanted = Some(5);
        });
        assert!(rec.take().is_empty());

        // 3. set_zone_wanted(zone, Some(false)) dispatches once for peers in that zone only.
        assert!(handle.set_zone(ia, 7));
        a.wanted_changed(4);
        b.wanted_changed(4);
        wait_wanted(&rec, &handle, ia, 4, 0);
        wait_wanted(&rec, &handle, ib, 4, 0);
        rec.take();

        {
            let mut h = hub(&server.hub);
            let p = h.peers.get_mut(&ia).unwrap();
            p.wanted_limit = Allowance::new(Some(zero_limit));
            p.pending_wanted_level = Some(5);
        }
        handle.set_zone_wanted(7, Some(false));
        assert_eq!(handle.wanted_level(ia), Some(0));
        assert_eq!(handle.wanted_level(ib), Some(4));
        assert_eq!(hub(&server.hub).peers[&ia].pending_wanted_level, None);
        assert_eq!(rec.take(), vec![format!("wanted {ia} 0<-4")]);
        hub(&server.hub).peers.get_mut(&ia).unwrap().wanted_limit =
            Allowance::new(Some(WANTED_LIMIT));

        // Repeating or toggling while at 0 stars dispatches nothing.
        handle.set_zone_wanted(7, Some(false));
        handle.set_zone_wanted(7, Some(true));
        handle.set_zone_wanted(7, Some(false));
        handle.set_zone_wanted(7, None);
        assert!(rec.take().is_empty());

        // 4. set_zone_ambient(zone, false) clears stars in that quiet zone and dispatches once.
        a.wanted_changed(3);
        wait_wanted(&rec, &handle, ia, 3, 0);
        rec.take();

        {
            let mut h = hub(&server.hub);
            let p = h.peers.get_mut(&ia).unwrap();
            p.wanted_limit = Allowance::new(Some(zero_limit));
            p.pending_wanted_level = Some(4);
        }
        handle.set_zone_ambient(7, false);
        assert_eq!(handle.wanted_level(ia), Some(0));
        assert_eq!(handle.wanted_level(ib), Some(4));
        assert_eq!(hub(&server.hub).peers[&ia].pending_wanted_level, None);
        assert_eq!(rec.take(), vec![format!("wanted {ia} 0<-3")]);
        hub(&server.hub).peers.get_mut(&ia).unwrap().wanted_limit =
            Allowance::new(Some(WANTED_LIMIT));

        // Repeating or toggling while at 0 stars dispatches nothing.
        handle.set_zone_ambient(7, false);
        handle.set_zone_ambient(7, true);
        handle.set_zone_ambient(7, false);
        assert!(rec.take().is_empty());

        // 5. set_zone moving a wanted player into a quiet zone or a wanted-disabled zone
        //    dispatches once (and never when moving with 0 stars).
        assert_eq!(handle.wanted_level(ib), Some(4));
        {
            let mut h = hub(&server.hub);
            let p = h.peers.get_mut(&ib).unwrap();
            p.wanted_limit = Allowance::new(Some(zero_limit));
            p.pending_wanted_level = Some(5);
        }
        assert!(handle.set_zone(ib, 7));
        assert_eq!(handle.wanted_level(ib), Some(0));
        assert_eq!(hub(&server.hub).peers[&ib].pending_wanted_level, None);
        assert_eq!(rec.take(), vec![format!("wanted {ib} 0<-4")]);
        hub(&server.hub).peers.get_mut(&ib).unwrap().wanted_limit =
            Allowance::new(Some(WANTED_LIMIT));

        // Moving back and forth at 0 stars dispatches nothing.
        assert!(handle.set_zone(ib, 0));
        assert!(handle.set_zone(ib, 7));
        assert!(rec.take().is_empty());

        // Moving into a zone disabled via set_zone_wanted also dispatches once, and a
        // subsequent client confirmation of 0 does not duplicate the edge.
        handle.set_zone_wanted(8, Some(false));
        assert!(handle.set_zone(ia, 0));
        a.wanted_changed(3);
        wait_wanted(&rec, &handle, ia, 3, 0);
        rec.take();

        assert!(handle.set_zone(ia, 8));
        assert_eq!(handle.wanted_level(ia), Some(0));
        assert_eq!(rec.take(), vec![format!("wanted {ia} 0<-3")]);

        a.wanted_changed(0);
        a.command("after_zone_move");
        until(|| {
            rec.events
                .lock()
                .unwrap()
                .iter()
                .any(|e| e == "cmd after_zone_move")
        });
        assert_eq!(rec.take(), vec!["cmd after_zone_move".to_owned()]);

        drop((a, b, server));
    }

    #[test]
    fn throttled_wanted_raise_before_busted_admits_arrest_in_order() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            max_players: 8,
            world: World {
                wanted: Some(true),
                max_wanted: Some(4),
                ..World::default()
            },
            ..Default::default()
        };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let handle = server.handle();
        let rec = WantedRecorder::new(handle.clone());
        server.set_scripts(rec.clone());
        let addr = server.addr.to_string();

        let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
        let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
        let (ia, ib) = (id_of(&a), id_of(&b));
        until(|| handle.players().len() == 2);

        for (c, id) in [(&a, ia), (&b, ib)] {
            set_pos(c, &handle, id, [10.0, 20.0, 30.0]);
        }

        let zero_limit = Limit {
            burst: 0.0,
            every: Duration::from_secs(60),
        };

        // Deterministic case: wanted_limit is exhausted while committed wanted_level == 0,
        // so WantedChanged(5) is throttled into pending_wanted_level = Some(4).
        hub(&server.hub).peers.get_mut(&ia).unwrap().wanted_limit =
            Allowance::new(Some(zero_limit));

        a.wanted_changed(5);
        a.command("throttled");
        until(|| rec.events.lock().unwrap().iter().any(|e| e == "cmd throttled"));
        assert_eq!(rec.take(), vec!["cmd throttled".to_owned()]);
        {
            let h = hub(&server.hub);
            let p = &h.peers[&ia];
            assert_eq!(p.wanted_level, 0);
            assert_eq!(p.pending_wanted_level, Some(4));
        }

        // Ordered Busted + trailing WantedChanged(0) must admit the arrest with the validated
        // pending stars, dispatching wanted_changed(4<-0), busted(4), wanted_changed(0<-4) once.
        a.busted([10.0, 20.0, 30.0], 5);
        a.wanted_changed(0);
        a.command("busted_done");
        until(|| rec.events.lock().unwrap().iter().any(|e| e == "cmd busted_done"));
        assert_eq!(
            rec.take(),
            vec![
                format!("wanted {ia} 4<-0"),
                format!("busted {ia} [10.0, 20.0, 30.0] 4"),
                format!("wanted {ia} 0<-4"),
                "cmd busted_done".to_owned(),
            ],
        );
        {
            let h = hub(&server.hub);
            let p = &h.peers[&ia];
            assert_eq!(p.wanted_level, 0);
            assert_eq!(p.pending_wanted_level, None);
        }

        // Rejected Busted (out of reach) must not flush pending_wanted_level or bypass the limit.
        hub(&server.hub).peers.get_mut(&ib).unwrap().wanted_limit =
            Allowance::new(Some(zero_limit));
        b.wanted_changed(3);
        b.busted([200.0, 20.0, 30.0], 3);
        b.command("out_of_reach");
        until(|| rec.events.lock().unwrap().iter().any(|e| e == "cmd out_of_reach"));
        assert_eq!(rec.take(), vec!["cmd out_of_reach".to_owned()]);
        {
            let h = hub(&server.hub);
            let p = &h.peers[&ib];
            assert_eq!(p.wanted_level, 0);
            assert_eq!(p.pending_wanted_level, Some(3));
        }

        // Commit 3 stars on b, then throttle a drop to 0: Busted arriving after WantedChanged(0)
        // must be rejected because the validated pending state is 0.
        hub(&server.hub).peers.get_mut(&ib).unwrap().wanted_limit =
            Allowance::new(Some(WANTED_LIMIT));
        b.wanted_changed(3);
        b.command("committed_3");
        wait_wanted(&rec, &handle, ib, 3, 0);
        until(|| rec.events.lock().unwrap().iter().any(|e| e == "cmd committed_3"));
        rec.take();

        hub(&server.hub).peers.get_mut(&ib).unwrap().wanted_limit =
            Allowance::new(Some(zero_limit));
        b.wanted_changed(0);
        b.busted([10.0, 20.0, 30.0], 3);
        b.command("after_pending_zero");
        until(|| {
            rec.events
                .lock()
                .unwrap()
                .iter()
                .any(|e| e == "cmd after_pending_zero")
        });
        assert_eq!(rec.take(), vec!["cmd after_pending_zero".to_owned()]);
        {
            let h = hub(&server.hub);
            let p = &h.peers[&ib];
            assert_eq!(p.wanted_level, 3);
            assert_eq!(p.pending_wanted_level, Some(0));
        }

        // Real unmocked WANTED_LIMIT burst exhaustion ending at 0 stars followed immediately by
        // WantedChanged(3), Busted, and WantedChanged(0) on the same ordered stream.
        let c = Client::connect(&addr, "carol", Identity::generate().unwrap()).unwrap();
        let ic = id_of(&c);
        set_pos(&c, &handle, ic, [10.0, 20.0, 30.0]);
        rec.take();

        for i in 0..10 {
            c.wanted_changed(if i % 2 == 0 { 1 } else { 0 });
        }
        c.wanted_changed(3);
        c.busted([10.0, 20.0, 30.0], 3);
        c.wanted_changed(0);
        c.command("burst_done");
        until(|| rec.events.lock().unwrap().iter().any(|e| e == "cmd burst_done"));
        let seen = rec.take();
        assert_eq!(
            &seen[seen.len().saturating_sub(4)..],
            [
                format!("wanted {ic} 3<-0"),
                format!("busted {ic} [10.0, 20.0, 30.0] 3"),
                format!("wanted {ic} 0<-3"),
                "cmd burst_done".to_owned(),
            ]
            .as_slice(),
            "unexpected burst event log: {seen:?}",
        );
        assert_eq!(handle.wanted_level(ic), Some(0));

        drop((a, b, c, server));
    }

    #[test]
    fn wanted_events_publish_in_commit_order_across_concurrent_writers() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            max_players: 4,
            ..Default::default()
        };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let handle = server.handle();
        let rec = WantedRecorder::new(handle.clone());
        server.set_scripts(rec.clone());
        let addr = server.addr.to_string();

        let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
        fn until(cond: impl Fn() -> bool) {
            let by = Instant::now() + Duration::from_secs(5);
            while !cond() {
                assert!(Instant::now() < by, "timed out waiting for server state");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        until(|| a.with_view(|v| v.id).is_some());
        let ia = a.with_view(|v| v.id).unwrap();
        until(|| handle.wanted_level(ia) == Some(0));

        // 1. Preemption right after hub unlock: Thread A commits 0->4 and unlocks
        // before draining; Thread B calls set_world(wanted=false) committing 4->0
        // and drains first. Publication order must still match commit order (4<-0, 0<-4).
        let delayed_gate = {
            let mut h = hub(&server.hub);
            let p = h.peers.get_mut(&ia).unwrap();
            p.wanted_level = 4;
            let info = p.info.clone();
            h.queue_wanted_changed(info, 4, 0);
            h.wanted_drain_if_pending().unwrap()
        };
        handle.set_world(|w| w.wanted = Some(false));
        drain_wanted_events(&server.hub, &delayed_gate);
        assert_eq!(
            rec.take(),
            vec![format!("wanted {ia} 4<-0"), format!("wanted {ia} 0<-4")],
        );
        assert_eq!(handle.wanted_level(ia), Some(0));

        // Re-enable wanted for the next two checks.
        handle.set_world(|w| w.wanted = Some(true));

        // 2. Concurrent drain serialization without holding hub lock during Scripts:
        // Thread 1 pauses inside Scripts::wanted_changed(4<-0); Thread 2 acquires hub,
        // commits 4->0 via set_world, and waits for Thread 1's drain to finish.
        struct BlockingScripts {
            events: Mutex<Vec<String>>,
            entered: std::sync::mpsc::SyncSender<()>,
            release: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
            reentrant: Option<(Handle, u32)>,
        }
        impl Scripts for BlockingScripts {
            fn joined(&self, _: &PlayerInfo) {}
            fn left(&self, _: &PlayerInfo, _: &'static str) {}
            fn event(&self, _: u32, _: String, _: Vec<serde_json::Value>) {}
            fn command(&self, _: u32, _: String) {}
            fn wanted_changed(&self, player: &PlayerInfo, level: u8, previous: u8) {
                self.events
                    .lock()
                    .unwrap()
                    .push(format!("wanted {} {level}<-{previous}", player.id));
                if let Some(rx) = self.release.lock().unwrap().take() {
                    let _ = self.entered.send(());
                    let _ = rx.recv_timeout(Duration::from_secs(5));
                }
                if let Some((ref h, zone)) = self.reentrant
                    && level == 3
                {
                    h.set_zone_wanted(zone, Some(false));
                }
            }
        }

        let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
        let blocking = Arc::new(BlockingScripts {
            events: Mutex::default(),
            entered: entered_tx,
            release: Mutex::new(Some(release_rx)),
            reentrant: None,
        });
        server.set_scripts(blocking.clone());

        let shared_t1 = server.hub.clone();
        let t1 = std::thread::spawn(move || {
            let gate = {
                let mut h = hub(&shared_t1);
                let p = h.peers.get_mut(&ia).unwrap();
                p.wanted_level = 4;
                let info = p.info.clone();
                h.queue_wanted_changed(info, 4, 0);
                h.wanted_drain_if_pending().unwrap()
            };
            drain_wanted_events(&shared_t1, &gate);
        });
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("t1 entered first wanted_changed");

        let handle_t2 = handle.clone();
        let t2 = std::thread::spawn(move || {
            handle_t2.set_world(|w| w.wanted = Some(false));
        });
        // Wait until Thread 2 commits wanted_level = 0 under hub (proving hub is
        // unlocked while Thread 1 is inside Scripts::wanted_changed).
        until(|| handle.wanted_level(ia) == Some(0));
        release_tx.send(()).unwrap();
        t1.join().unwrap();
        t2.join().unwrap();
        assert_eq!(
            *blocking.events.lock().unwrap(),
            vec![format!("wanted {ia} 4<-0"), format!("wanted {ia} 0<-4")],
        );

        // 3. Re-entrant Scripts callback invoking Handle::set_zone_wanted on the
        // same thread must not deadlock and still publishes in commit order.
        handle.set_world(|w| w.wanted = Some(true));
        assert!(handle.set_zone(ia, 9));
        let (dummy_tx, _) = std::sync::mpsc::sync_channel(1);
        let reentrant = Arc::new(BlockingScripts {
            events: Mutex::default(),
            entered: dummy_tx,
            release: Mutex::new(None),
            reentrant: Some((handle.clone(), 9)),
        });
        server.set_scripts(reentrant.clone());
        let gate = {
            let mut h = hub(&server.hub);
            let p = h.peers.get_mut(&ia).unwrap();
            p.wanted_level = 3;
            let info = p.info.clone();
            h.queue_wanted_changed(info, 3, 0);
            h.wanted_drain_if_pending().unwrap()
        };
        drain_wanted_events(&server.hub, &gate);
        assert_eq!(
            *reentrant.events.lock().unwrap(),
            vec![format!("wanted {ia} 3<-0"), format!("wanted {ia} 0<-3")],
        );
        assert_eq!(handle.wanted_level(ia), Some(0));

        drop((a, server));
    }

    #[test]
    fn handle_carried_tracks_reports_and_stays_none_without_capability() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            max_players: 8,
            ..Default::default()
        };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let handle = server.handle();
        let addr = server.addr.to_string();

        let modern = Client::connect(&addr, "modern", Identity::generate().unwrap()).unwrap();
        let legacy = Client::connect_with_mod_bits(
            &addr,
            "legacy",
            Identity::generate().unwrap(),
            crate::world::offer_without(crate::world::CARRIED_WEAPONS),
        )
        .unwrap();
        until(|| modern.view().id.is_some() && legacy.view().id.is_some());
        let modern_id = modern.view().id.unwrap();
        let legacy_id = legacy.view().id.unwrap();

        assert_eq!(handle.carried(modern_id), None);
        assert_eq!(handle.carried(legacy_id), None);
        assert!(!legacy.carried(vec![0x362c_337e]));
        assert!(modern.carried(vec![0x362c_337e, 0x13a8_dc79]));
        until(|| handle.carried(modern_id) == Some(vec![0x13a8_dc79, 0x362c_337e]));
        assert_eq!(handle.carried(legacy_id), None);

        drop((modern, legacy, server));
    }
}

#[cfg(test)]
mod answered_tests {
    use super::*;

    /// An area resource let go and asked for again on every trip back gets its files each
    /// time a trip is at least [`SAME_RESOURCE_REFILL`] apart, however many trips there are;
    /// a burst of asks still gets [`MAX_SAME_RESOURCE`] answers only.
    #[test]
    fn repeated_trips_to_an_evicted_area_are_answered_and_bursts_are_not() {
        let t0 = Instant::now();
        let mut a = Answered::default();
        let mut answered = 0;
        for _ in 0..50 {
            if let Some(times) = a.room("city_1", Some("h1"), t0) {
                a.count("city_1", Some("h1"), times, t0);
                answered += 1;
            }
        }
        assert_eq!(answered, MAX_SAME_RESOURCE);
        // Spent, until the refill: then one trip after another, a hundred times over.
        assert!(a.room("city_1", Some("h1"), t0 + SAME_RESOURCE_REFILL / 2).is_none());
        let mut at = t0;
        for trip in 0..100 {
            at += SAME_RESOURCE_REFILL;
            let times = a.room("city_1", Some("h1"), at).unwrap_or_else(|| panic!("trip {trip} refused"));
            a.count("city_1", Some("h1"), times, at);
        }
        // New files start a new count; another resource has its own.
        assert_eq!(a.room("city_1", Some("h2"), at), Some(0));
        assert_eq!(a.room("city_2", Some("h1"), at), Some(0));
        // What isn't there is always answered (with why not).
        assert_eq!(a.room("nothing", None, at), Some(0));
    }

    /// An ask the server drops (too many large ones waiting) is never counted: only
    /// [`Answered::count`] spends, and the fetch handler calls it once a fetch is admitted.
    #[test]
    fn asks_never_counted_never_spend() {
        let t0 = Instant::now();
        let a = Answered::default();
        for _ in 0..1000 {
            assert_eq!(a.room("city_1", Some("h1"), t0), Some(0));
        }
    }
}
