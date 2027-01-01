//! A client, for the game's mod and for headless test clients: it runs its
//! network tasks on Tokio workers, so a caller that is not
//! async (a game's tick) just calls in and reads [`Client::view`] and
//! [`Client::events`].

use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

use crate::identity::Identity;
use crate::meet::Ways;
use crate::feed::Thing;
use crate::outbox::{Kind, Outbox, said};
use crate::socket::Shared;
use crate::proto::{Bundle, ClientMsg, DEFAULT_PORT, Datagram, EntityRef, Impact, NetObject, ObjectKind, PlayerInfo, PlayerState, ResourceRef, ServerMsg, VERSION, VehicleRadio, World, read_msg, write_msg};
use crate::{Error, tls};
#[path="ped_tag.rs"] mod ped_tag;
#[path = "samples.rs"]
mod samples;
pub use samples::Samples;

/// What happened, for the caller to show or act on.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Connected { id: u32, players: usize },
    Refused(String),
    Disconnected(String),
    /// The server is on this PC or in this home: joined there directly.
    Near,
    /// Its router lets no one in by itself: an introducer opened the way
    /// ([`crate::meet`]). The connection itself is direct.
    Led,
    Joined(PlayerInfo),
    Left(u32),
    /// Player `from` pinged us (answered already).
    PingedBy(u32),
    /// Our ping of `from` came back after `rtt`.
    Pong { from: u32, rtt: Duration },
    /// The resources the server runs for its players (at the welcome).
    Resources(Vec<ResourceRef>),
    /// A resource started, or changed.
    Started(ResourceRef),
    /// A resource stopped.
    Stopped(String),
    /// A resource's bundle, as asked for ([`Client::fetch`]).
    Bundle(Bundle),
    /// A server script's event for our scripts.
    Script { name: String, args: Vec<serde_json::Value> },
    /// The server to us alone (a refused command, an answer).
    Notice(String),
    /// The server's world (time, weather, ambient), new or sent again.
    World(World),
    /// Player `from` did this to an entity of ours (our ped, an object we
    /// own): apply it.
    Impact { from: u32, impact: Impact },
    Gesture { from: u32, token: u64, notice: crate::proto::GestureNotice, received: Instant },
    /// Player `from` started a melee attack (at player `target`).
    Melee { from: u32, target: Option<u32> },
    /// Player `id` died (killed by `killer`).
    Died { id: u32, killer: Option<u32>, weapon: u64 },
    Respawned(u32),
    /// A shared object, new or with a new owner.
    Object(NetObject),
    Removed(u32),
    /// Server requested setting the local player's wanted level (`0..=MAX_WANTED_LEVEL`).
    WantedSet(u8),
    /// Server requested clearing the local player's wanted level.
    WantedClear,
    /// Player `from`'s weapon made this blast: show it, without damage ([`crate::blast`]).
    Explosion { from: u32, blast: crate::blast::Blast },
}

impl std::fmt::Display for Event {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Event::Connected { id, players } => write!(f, "connected as #{id}; {players} others here"),
            Event::Refused(r) => write!(f, "refused: {r}"),
            Event::Disconnected(r) => write!(f, "disconnected: {r}"),
            Event::Joined(p) => write!(f, "#{} {} ({}) joined", p.id, p.name, p.short_key()),
            Event::Left(id) => write!(f, "#{id} left"),
            Event::PingedBy(id) => write!(f, "#{id} pinged us"),
            Event::Pong { from, rtt } => write!(f, "pong from #{from} in {:.1} ms", rtt.as_secs_f64() * 1000.0),
            Event::Resources(r) => write!(f, "resources: {}", r.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(", ")),
            Event::Started(r) => write!(f, "resource {} started ({})", r.name, &r.hash[..8.min(r.hash.len())]),
            Event::Stopped(name) => write!(f, "resource {name} stopped"),
            Event::Bundle(b) => write!(f, "resource {} came ({} files, {} bytes)", b.name, b.files.len(), b.size()),
            Event::Script { name, args } => write!(f, "event {name} ({} args)", args.len()),
            Event::Notice(text) => write!(f, "server: {text}"),
            Event::Led => write!(f, "led to the server: connected to it directly"),
            Event::Near => write!(f, "this server is on your own network: joining it directly"),
            Event::World(w) => write!(f, "world {:02}:{:02}, weather {:08x}, ambient {}", w.hour, w.minute, w.weather, if w.ambient { "on" } else { "off" }),
            Event::Impact { from, impact } => write!(f, "#{from}: {:?} on {:?} for {}", impact.kind, impact.target, impact.damage),
            Event::Gesture { .. } => f.write_str("player interaction"),
            Event::Melee { from, target: Some(t) } => write!(f, "#{from} swings at #{t}"),
            Event::Melee { from, target: None } => write!(f, "#{from} swings"),
            Event::Died { id, killer: Some(k), .. } => write!(f, "#{id} was killed by #{k}"),
            Event::Died { id, killer: None, .. } => write!(f, "#{id} died"),
            Event::Respawned(id) => write!(f, "#{id} respawned"),
            Event::Object(o) => write!(f, "object {} ({:?} {:x}) owned by #{}", o.id, o.kind, o.model, o.owner),
            Event::Removed(id) => write!(f, "object {id} removed"),
            Event::WantedSet(level) => write!(f, "wanted level set to {level}"),
            Event::WantedClear => write!(f, "wanted level cleared"),
            Event::Explosion { from, blast } => write!(f, "#{from}: explosion of kind {} at ({:.1}, {:.1}, {:.1})", blast.kind, blast.at[0], blast.at[1], blast.at[2]),
        }
    }
}

#[test]
fn departure_history_is_bounded_and_per_connection() {
    let mut v = View::default();
    for id in 1..=257 {
        v.players.insert(id, PlayerInfo { id, name: "Peer".into(), key: id.to_string(), fluxer: None });
        v.remember_departure(id);
    }
    assert_eq!(v.departed.len(), 256);
    assert_eq!(v.departed[0].0.id, 2);
    let snapshot = v.clone();
    v.players.insert(2, PlayerInfo { id: 2, name: "New".into(), key: "new".into(), fluxer: None });
    v.remember_departure(2);
    assert_eq!(v.departed.len(), 256);
    assert_eq!(v.departed[255].0.key, "new");
    assert_eq!(snapshot.departed[0].0.key, "2");
    assert!(View::default().departed.is_empty());
}

/// Furthest routing step known when a connection never authenticated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteIssue { DirectOnly, NoMapping, NoRegistration, Service, Peer }

/// Only locally classified transport failures, never a server's refusal text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandshakeIssue { Reset, Endpoint, Closed, Transport, Incompatible, Dial }

impl HandshakeIssue {
    pub fn transient(self) -> bool {
        matches!(self, Self::Reset | Self::Endpoint)
    }

    fn from_error(error: &Error) -> Option<Self> {
        use quinn::ConnectionError as Q;
        match error {
            Error::Handshake(Q::Reset) => Some(Self::Reset),
            Error::Dial(quinn::ConnectError::EndpointStopping) | Error::Handshake(Q::LocallyClosed) => Some(Self::Endpoint),
            Error::Handshake(Q::ConnectionClosed(_) | Q::ApplicationClosed(_)) => Some(Self::Closed),
            Error::Handshake(Q::TransportError(_)) => Some(Self::Transport),
            Error::Handshake(Q::VersionMismatch) => Some(Self::Incompatible),
            Error::Dial(_) | Error::Handshake(Q::CidsExhausted) => Some(Self::Dial),
            _ => None,
        }
    }
}

#[test]
fn only_local_endpoint_loss_and_resets_are_transient_handshake_errors() {
    use quinn::ConnectionError as Q;
    let issue = HandshakeIssue::from_error;
    assert!(issue(&Error::Handshake(Q::Reset)).unwrap().transient());
    assert!(issue(&Error::Dial(quinn::ConnectError::EndpointStopping)).unwrap().transient());
    assert!(!issue(&Error::Handshake(Q::VersionMismatch)).unwrap().transient());
    assert_eq!(issue(&Error::Handshake(Q::TimedOut)), None);
    assert_eq!(issue(&Error::Refused("reset by peer".into())), None);
}

/// Sorted player list shared by frame snapshots. A join, departure or
/// profile edit must not change a snapshot still being rendered.
#[derive(Clone, Debug, Default)]
pub struct Roster(Arc<BTreeMap<u32, PlayerInfo>>);

impl std::ops::Deref for Roster {
    type Target = BTreeMap<u32, PlayerInfo>;

    fn deref(&self) -> &Self::Target { &self.0 }
}

impl std::ops::DerefMut for Roster {
    fn deref_mut(&mut self) -> &mut Self::Target { Arc::make_mut(&mut self.0) }
}

impl FromIterator<(u32, PlayerInfo)> for Roster {
    fn from_iter<I: IntoIterator<Item = (u32, PlayerInfo)>>(iter: I) -> Self {
        Self(Arc::new(iter.into_iter().collect()))
    }
}

impl<'a> IntoIterator for &'a Roster {
    type Item = (&'a u32, &'a PlayerInfo);
    type IntoIter = std::collections::btree_map::Iter<'a, u32, PlayerInfo>;

    fn into_iter(self) -> Self::IntoIter { self.iter() }
}

#[test]
fn history_snapshot_shares_roster_until_membership_or_profile_changes() {
    let mut live = View::default();
    for id in [2, 1] {
        live.players.insert(id, PlayerInfo { id, name: id.to_string(), key: String::new(), fluxer: None });
    }
    let frame = live.clone();
    assert!(Arc::ptr_eq(&live.players.0, &frame.players.0));
    live.players.remove(&1);
    live.players.get_mut(&2).unwrap().name = "new".into();
    assert_eq!(frame.players.keys().copied().collect::<Vec<_>>(), [1, 2]);
    assert_eq!(frame.players[&2].name, "2");
    assert_eq!(live.players[&2].name, "new");
    assert!(!live.players.contains_key(&1));
}

/// The connection as it stands.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub route_issue: Option<RouteIssue>,
    pub handshake_issue: Option<HandshakeIssue>,
    /// The endpoint which actually completed the handshake, for a build change.
    pub verified_route: Option<SocketAddr>,
    /// A different endpoint from the directory won with the original pin.
    /// Never persist a temporary port learned by router introduction.
    pub directory_route: bool,
    /// The server challenged us and our proof was written. Its admission
    /// checks can now begin, but only Welcome counts as a successful join.
    pub proof_sent: bool,
    #[cfg(test)]
    pub(crate) last_pose_tag: Option<u8>,
    pub things_enabled: bool,
    /// The server's answer to [`crate::blast::READY`]: whether it takes our blasts and passes
    /// them on. None: no answer (an older server, or not asked yet).
    pub blasts: Option<bool>,
    /// The answer's second word: whether it takes our scripts' blasts too. None: no answer, or
    /// one from a server from before them.
    pub script_blasts: Option<bool>,
    /// How many answers to [`crate::blast::READY`] came: one a connection, however often
    /// the game says it.
    pub blast_answers: u32,
    /// The server's answer to [`crate::drive_by::READY`]: whether it passes on
    /// aiming and shots from vehicles. None: no answer (an older server, or not asked yet).
    pub drive_by: Option<bool>,
    /// The server said back [`crate::boarding::READY`]: it takes our way into
    /// and out of cars in our states, and passes it on.
    pub boarding: bool,
    /// The server said back [`crate::world::TRAFFIC_READY`]: driven street cars
    /// are shared as objects of their own.
    pub traffic: bool,
    pub things: BTreeMap<u64,crate::proto::SmallThing>,
    /// What the connection is doing, in words.
    pub status: String,
    /// The server's certificate fingerprint (hex SHA-256), once connected:
    /// what tells one server from another, whatever address it was joined at.
    pub server: Option<String>,
    pub street_session: Option<u64>,
    pub street_denied: Option<u32>,
    /// True when the server advertised full [`crate::VehicleLooks`] support in Welcome.
    pub vehicle_looks: bool,
    /// The build this server lets in and no other, if it said so in Welcome.
    pub same_build: Option<u32>,
    /// The F9 console's tool families this player may use here
    /// ([`crate::proto::console`] bits): all, from a server that didn't say.
    pub console: Option<u32>,
    /// The server's own Discord application, if it has one (`[discord]` in
    /// its server.toml).
    pub discord: Option<u64>,
    pub mod_bits:u32,
    /// Shared car, other occupant, stars, receipt time. Expires on the client.
    pub shared_wanted: Option<(u32, u32, u8, Instant)>,
    pub shove_poses: HashMap<u32,(u32,u32)>,
    pub held: crate::grapple::Held,
    pub map_snapshot:crate::world::Mirror,
    pub id: Option<u32>,
    /// Everyone else, by id.
    pub players: Roster,
    /// Newest departure last. A new connection starts with a fresh View.
    /// Share across tick snapshots; only a departure needs to copy this.
    pub departed: Arc<std::collections::VecDeque<(PlayerInfo, Instant)>>,
    /// The last round trip to the server (datagram echo).
    pub server_rtt: Option<Duration>,
    /// The round trip to each player: through the server, so our own way to
    /// it and theirs together. Of the last few pings the middle one, as one
    /// that met a lost packet says nothing about the line.
    pub player_rtt: HashMap<u32, Duration>,
    /// The last pings [`View::player_rtt`] is taken from.
    pub rtts: HashMap<u32, std::collections::VecDeque<Duration>>,
    /// Each player's own round trip to the server, as the server measures it
    /// ([`ServerMsg::Rtts`]). Empty from an older server, which sends none: then
    /// [`View::player_rtt`] comes from pinging each player.
    pub server_rtts: HashMap<u32, Duration>,
    /// How many of our own poses and states were held back as the server
    /// would drop them ([`crate::idle::Uplink`]). None: the server did not say
    /// it holds them back (an older one, or its host turned it off).
    pub held_back: Option<u64>,
    /// Each player's latest state and when it came.
    pub states: HashMap<u32, (PlayerState, Instant)>,
    /// Each player's last [`HISTORY`] states in the order sent, each with
    /// when it came: what a receiver plays back a little behind.
    pub history: HashMap<u32, Samples>,
    /// Voice frames heard and not yet taken ([`Client::take_voice`]), oldest
    /// first: who, their count, the codec's bytes, when it came, and how it is heard.
    pub voice: std::collections::VecDeque<(u32, u32, std::sync::Arc<[u8]>, Instant, Option<crate::proto::VoiceEffect>)>,
    /// Frames of the server's radio station not yet taken: count, Opus packet, when it came.
    pub station_audio: std::collections::VecDeque<(u32, std::sync::Arc<[u8]>, Instant)>,
    /// Last twelve accepted packets (at most 13,200 payload bytes per
    /// active body). View snapshots share each queue until the next arrival.
    pub pose_windows: HashMap<(bool,u32), std::sync::Arc<std::collections::VecDeque<(u32,std::sync::Arc<[u8]>,Instant)>>>,
    /// Each player's latest body pose: its count, its bytes, when it came.
    pub poses: HashMap<u32, (u32, std::sync::Arc<[u8]>, Instant)>,
    /// What each player wears (clothing items' hashes).
    pub looks: HashMap<u32, Vec<u32>>,
    pub look_variants: HashMap<u32, crate::proto::LookVariants>,
    /// Arrival time for rejecting an outfit cached before a model change.
    pub look_received: HashMap<u32, Instant>,
    /// What each player carries, stowed or in hand (32-bit weapon hashes),
    /// once they have said ([`crate::world::CARRIED_WEAPONS`]).
    pub carried: HashMap<u32, Vec<u32>>,
    /// The server's world as last sent, and when it came ([`View::world_now`]).
    pub world: Option<(World, Instant)>,
    /// One-way transit correction applied to the weather anchor.
    pub weather_transit_ms: u64,
    /// Server monotonic milliseconds minus elapsed local milliseconds since first sample.
    pub weather_clock_offset_ms: i64,
    pub weather_origin: Option<Instant>,
    /// The server's clock as this game reckons it ([`crate::net_clock`]):
    /// unsynced from an older server, which answers no echo with it.
    pub net_clock: crate::net_clock::NetClock,
    /// The server's light clock minus [`View::light_origin`]'s elapsed ms,
    /// once a world has carried one ([`View::light_clock_ms`]).
    pub light_clock_offset_ms: Option<i64>,
    pub light_origin: Option<Instant>,
    /// The shared objects, by id.
    pub objects: crate::sharded::ShardedMap<NetObject>,
    /// Officer to parked car, only on the game asked to take both.
    pub patrol_returns: BTreeMap<u32, u32>,
    /// Original dispatch driver to parked vehicle. This does not grant control.
    pub parked_patrols: BTreeMap<u32, u32>,
    /// Each object's latest state from its owner, and when it came.
    pub object_states: HashMap<u32, (PlayerState, Instant)>,
    /// Each shared ped's latest body pose: its count, its bytes, when it came.
    pub object_poses: HashMap<u32, (u32, std::sync::Arc<[u8]>, Instant)>,
    /// Each player's latest car radio state: its count, radio, when it came.
    pub player_radios: HashMap<u32, (u32, VehicleRadio, Instant)>,
    /// Each shared vehicle's latest car radio state: its count, radio, when it came.
    pub object_radios: HashMap<u32, (u32, VehicleRadio, Instant)>,
    /// Each object's last [`HISTORY`] states, as [`View::history`] (NPC
    /// clones play them back the way puppets do).
    pub object_history: HashMap<u32, Samples>,
    /// NPCs still showing the last owner's motion until the next valid sample.
    /// The new owner may have a different clock even on a server that does
    /// not stamp the owner on motion packets.
    pub pending_npc_history: std::collections::BTreeSet<u32>,
    /// Objects whose owner changed, and when: lights in their samples are the old
    /// owner's until [`HANDOFF_LIGHTS_QUIET`] has passed (object datagrams name no
    /// sender, so a late one from the old owner cannot be told apart).
    pub object_handoff: HashMap<u32, Instant>,
    /// Objects whose new owner has not yet confirmed it sends lights: the start
    /// of its current run of lit samples, if any. An owner on an older build
    /// never sends them, so a late lit sample from the old owner would stay on
    /// the copy: while unconfirmed, a sample without lights clears them.
    pub object_lights_unconfirmed: HashMap<u32, Option<Instant>>,
    /// Whose game runs the people around us: `Some(leader)`, or ours.
    pub population_leader: Option<u32>,
    /// While ours: how many players near us show clones of our people.
    pub population_followers: u32,
    /// The local street population source, or no override of the wide group.
    pub population_source: Option<u32>,
    pub population_adjacent: Vec<u32>,
}

impl View {
    /// A moving thing's newer place; older ones and other revisions are nothing.
    fn thing_moved(&mut self, m: &crate::proto::ThingMotion) {
        use crate::proto::Place::Loose;
        let Some(item) = self.things.get_mut(&m.id).filter(|t| t.rev == m.rev) else { return };
        if let Loose { pos, moving: true, seq } = &mut item.place
            && m.seq > *seq && m.pos.iter().all(|x| x.is_finite() && x.abs() <= 100_000.0) {
            (*pos, *seq) = (m.pos, m.seq);
        }
    }
    fn remember_departure(&mut self, id: u32) {
        let Some(peer) = self.players.remove(&id) else { return };
        let recent = Arc::make_mut(&mut self.departed);
        recent.retain(|(p, _)| p.id != id);
        if recent.len() == 256 { recent.pop_front(); }
        recent.push_back((peer, Instant::now()));
    }

    /// What a game calls a player's ping: their own round trip to the
    /// server, as the server measures it, or from an older server ours to
    /// them less our own.
    pub fn ping_of(&self, id: u32) -> Option<Duration> {
        if let Some(rtt) = self.server_rtts.get(&id) {
            return Some(*rtt);
        }
        Some(self.player_rtt.get(&id)?.saturating_sub(self.server_rtt?))
    }

    /// The server's table of round trips: ours to a player is ours to the
    /// server and theirs, the way a ping between us goes.
    fn heard_rtts(&mut self, table: &[(u32, u32)]) {
        let rtt = |us: u32| Duration::from_micros(us.into());
        let own = table
            .iter()
            .find(|&&(id, _)| Some(id) == self.id)
            .map(|&(_, us)| rtt(us));
        let own = own.or(self.server_rtt);
        for id in self.server_rtts.keys() {
            self.player_rtt.remove(id);
        }
        self.server_rtts.clear();
        for &(id, us) in table {
            if !self.players.contains_key(&id) {
                continue;
            }
            self.server_rtts.insert(id, rtt(us));
            if let Some(own) = own {
                self.player_rtt.insert(id, own + rtt(us));
            }
        }
    }

    fn heard_pong(&mut self, id: u32, rtt: Duration) {
        let kept = self.rtts.entry(id).or_default();
        kept.push_back(rtt);
        if kept.len() > 5 { kept.pop_front(); }
        let mut sorted: Vec<_> = kept.iter().copied().collect();
        sorted.sort_unstable();
        self.player_rtt.insert(id, sorted[(sorted.len() - 1) / 2]);
    }

    // Unreliable frames may straddle a reliable leave, join or zone change.
    fn clear_peer_samples(&mut self, id: u32) {
        self.states.remove(&id);
        self.history.remove(&id);
        self.poses.remove(&id);
        self.shove_poses.remove(&id);
        self.held.forget(id);
        self.pose_windows.remove(&(false,id));
        self.player_radios.remove(&id);
        self.looks.remove(&id);
        self.look_variants.remove(&id);
        self.look_received.remove(&id);
        self.carried.remove(&id);
        self.player_rtt.remove(&id);
        self.rtts.remove(&id);
        self.server_rtts.remove(&id);
        self.voice.retain(|frame| frame.0 != id);
    }

    /// A frame of the server's station: kept for the game to take, at most a
    /// second and a half of them.
    fn heard_station(&mut self, seq: u32, opus: &[u8]) {
        self.station_audio.push_back((seq, opus.into(), Instant::now()));
        while self.station_audio.len() > 75 { self.station_audio.pop_front(); }
    }

    fn heard_voice(&mut self, id: u32, seq: u32, frame: &[u8], effect: Option<crate::proto::VoiceEffect>) {
        // One in another zone is not among the players here, but is heard over a phone or a radio.
        if effect.is_none() && !self.players.contains_key(&id) { return; }
        self.voice.push_back((id, seq, frame.into(), Instant::now(), effect));
        while self.voice.len() > 512 { self.voice.pop_front(); }
    }

    fn save_pose(&mut self, npc: bool, id: u32, seq: u32, bytes: std::sync::Arc<[u8]>) {
        if bytes.len() > crate::proto::MAX_POSE { return }
        let packet = (seq, bytes, Instant::now());
        let q = std::sync::Arc::make_mut(self.pose_windows.entry((npc,id)).or_default());
        if q.len() == 12 { q.pop_front(); }
        q.push_back(packet.clone());
        let latest = if npc { &mut self.object_poses } else { &mut self.poses };
        latest.insert(id, packet);
    }

    fn received_pose(&mut self, id: u32, seq: u32, bytes: &[u8], _tag: u8) {
        #[cfg(test)]
        { self.last_pose_tag = Some(_tag); }
        self.heard_pose(id, seq, bytes);
    }

    fn heard_pose(&mut self, id: u32, seq: u32, bytes: &[u8]) {
        if self.players.contains_key(&id) && self.poses.get(&id).is_none_or(|p| in_order(p.0, seq, p.2)) {
            self.save_pose(false,id,seq,bytes.into());
        }
    }

    /// Object radio needs the server's `(owner, epoch)` stamp to match the
    /// ownership period we know: a late packet from an earlier period, even of
    /// the same owner, never becomes the new period's baseline. Every server
    /// that relays radio stamps it, so an unstamped one is dropped.
    fn heard_radio(&mut self, target: EntityRef, seq: u32, radio: VehicleRadio, stamp: Option<(u32, u32)>) {
        match target {
            EntityRef::Player(id) => {
                let driving = self.states.get(&id).is_some_and(|(s, _)| is_player_driver(s));
                if self.players.contains_key(&id)
                    && driving
                    && self.player_radios.get(&id).is_none_or(|r| in_order(r.0, seq, r.2))
                {
                    self.player_radios.insert(id, (seq, radio, Instant::now()));
                }
            }
            EntityRef::Object(id) => {
                let known = self.objects.get(&id).is_some_and(|o| o.kind == ObjectKind::Vehicle && Some((o.owner, o.owner_epoch)) == stamp);
                if known && self.object_radios.get(&id).is_none_or(|r| in_order(r.0, seq, r.2)) {
                    self.object_radios.insert(id, (seq, radio, Instant::now()));
                }
            }
        }
    }

    /// An object changed hands: the lights in the samples kept from the old owner
    /// are dropped, so a copy whose lights were just reset is not lit again from
    /// them (a new owner on an older build may never send lights to replace them).
    fn owner_changed(&mut self, id: u32, now: Instant) {
        self.object_handoff.retain(|_, t| now.saturating_duration_since(*t) < HANDOFF_LIGHTS_QUIET);
        self.object_handoff.insert(id, now);
        self.object_lights_unconfirmed.insert(id, None);
        if let Some((s, _)) = self.object_states.get_mut(&id) {
            s.lights = None;
        }
        if let Some(h) = self.object_history.get_mut(&id) {
            if self.objects.get(&id).is_some_and(|o| o.kind == ObjectKind::Ped) {
                self.pending_npc_history.insert(id);
            }
            for (s, _) in h.iter_mut() {
                s.lights = None;
            }
        }
    }

    fn patrol_models(&self, driver: u64, vehicle: u64) -> bool {
        crate::world::dispatch_model(driver) || (self.mod_bits & crate::world::EMERGENCY_VEHICLES != 0
            && crate::world::rescue_driver(driver, vehicle))
    }

    // The car grant arrives first. The next grant must give us the driver
    // from that same source, and moving either object again ends the link.
    fn patrol_return(&mut self, officer: u32, car: u32) {
        let Some(driver) = self.objects.get(&officer) else { return };
        let Some(vehicle) = self.objects.get(&car) else { return };
        if self.mod_bits & crate::world::PATROL_RETURN != 0
            && driver.kind == ObjectKind::Ped && driver.owner_epoch == 0
            && self.patrol_models(driver.model, vehicle.model) && Some(driver.owner) != self.id
            && vehicle.kind == ObjectKind::Vehicle && vehicle.owner_epoch == 1
            && Some(vehicle.owner) == self.id && vehicle.tag & crate::PARKED_TAG != 0
            && vehicle.parked_source.is_some_and(|(source, _)| source == driver.owner)
            && !self.patrol_returns.values().any(|id| *id == car)
        {
            self.patrol_returns.entry(officer).or_insert(car);
        }
    }

    fn patrol_parked(&mut self, officer: u32, car: u32) {
        let Some(driver) = self.objects.get(&officer) else { return };
        let Some(vehicle) = self.objects.get(&car) else { return };
        if self.mod_bits & crate::world::EMERGENCY_VEHICLES != 0
            && driver.kind == ObjectKind::Ped && driver.owner_epoch == 0
            && self.patrol_models(driver.model, vehicle.model) && Some(driver.owner) != self.id
            && vehicle.kind == ObjectKind::Vehicle && vehicle.owner_epoch == 0
            && vehicle.owner == driver.owner && vehicle.tag & crate::PARKED_TAG != 0
            && vehicle.parked_source.is_some_and(|(source, _)| source == driver.owner)
            && vehicle.street.is_none() && !vehicle.auto_place && vehicle.model != 0
            && !self.parked_patrols.values().any(|id| *id == car)
        {
            self.parked_patrols.insert(officer, car);
        }
    }

    fn forget_parked_patrol(&mut self, id: u32) {
        self.parked_patrols.retain(|&ped, car| ped != id && *car != id);
    }

    fn forget_patrol(&mut self, id: u32) {
        self.forget_parked_patrol(id);
        self.patrol_returns.retain(|&ped, car| ped != id && *car != id);
    }

    /// An object update: a new owner has its own pose sequence, and a new
    /// ownership period its own radio sequence.
    fn heard_object_owner(&mut self, id: u32, owner: u32, epoch: u32) {
        if Some(owner) != self.id || epoch != 1 {
            self.patrol_returns.retain(|&ped, car| ped != id && *car != id);
        }
        let Some(o) = self.objects.get(&id) else { return };
        if (o.owner,o.owner_epoch) != (owner,epoch) {
            self.object_poses.remove(&id);
            self.pose_windows.remove(&(true,id));
        }
        if (o.owner, o.owner_epoch) != (owner, epoch) {
            self.object_radios.remove(&id);
            self.forget_parked_patrol(id);
        }
    }

    /// A late datagram from the previous grant can still pass the sequence
    /// check before the new owner sends its first update. Preserve the pending
    /// history reset for that first matching update. Old servers omit the tag.
    fn heard_object_motion(&mut self, id: u32, state: PlayerState, epoch: Option<u32>) {
        if let Some(epoch) = epoch
            && !self.objects.get(&id).is_some_and(|o| o.owner_epoch == epoch)
        {
            return;
        }
        self.heard_motion(id, state, true);
    }

    fn heard_motion(&mut self, id: u32, state: PlayerState, object: bool) {
        self.heard_motion_at(id, state, object, Instant::now());
    }

    fn heard_motion_at(&mut self, id: u32, state: PlayerState, object: bool, now: Instant) {
        let (states, history) = if object {
            if !self.objects.contains_key(&id) { return; }
            (&mut self.object_states, &mut self.object_history)
        } else {
            if !self.players.contains_key(&id) { return; }
            (&mut self.states, &mut self.history)
        };
        let slot = states.entry(id);
        if let std::collections::hash_map::Entry::Occupied(old) = &slot {
            let (previous, at) = old.get();
            if !in_order(previous.seq, state.seq, *at) { return; }
        }
        let mut state = state;
        // A second guard behind an older server, which passes on whatever a
        // game sent: no NaN, infinity or far-off place reaches a copy.
        if state.sanitize().is_err() { return; }
        // Kept down by a script (`"DN01"`): their game may have revived them
        // in place, but their copy stays as it fell, as for a death, until up.
        // Not in a vehicle (put in one while down): the copy sits in it.
        if !object && state.down && state.flags & crate::proto::flags::IN_VEHICLE == 0 {
            state.flags |= crate::proto::flags::DEAD;
        }
        if object && self.object_handoff.get(&id).is_some_and(|t| now.saturating_duration_since(*t) < HANDOFF_LIGHTS_QUIET) {
            state.lights = None;
        } else if object && let Some(run) = self.object_lights_unconfirmed.get_mut(&id) {
            match state.lights {
                // Confirmed by lit samples spanning the quiet window with none
                // unlit between: a legacy owner's samples would have broken the run.
                Some(_) => {
                    let since = *run.get_or_insert(now);
                    if now.saturating_duration_since(since) >= HANDOFF_LIGHTS_QUIET {
                        self.object_lights_unconfirmed.remove(&id);
                    }
                }
                None => {
                    *run = None;
                    state.lights = Some(crate::proto::VehicleLights::default());
                }
            }
        }
        slot.insert_entry((state, now));
        let h: &mut std::collections::VecDeque<_> = history.entry(id).or_default();
        // Keep the relay sequence check above. A duplicate must neither
        // discard the old position nor take the first new sample's place.
        if object && self.pending_npc_history.remove(&id) {
            h.clear();
        }
        // A copy-on-write history may have no spare capacity.
        while h.len() >= HISTORY { h.pop_front(); }
        // Doubling a full 16-element deque would reserve 32 entries for
        // a 20-sample window. Bound the final growth even after a copy.
        if h.len() == h.capacity() && h.len() >= HISTORY / 2 {
            h.reserve_exact(HISTORY - h.len());
        }
        h.push_back((state, now));
        if !object && !self.player_radios.is_empty() && !is_player_driver(&state) {
            self.player_radios.remove(&id);
        }
    }

    /// Limit step corrections on delayed snapshots, never across epochs.
    fn record_world(&mut self, mut w: World, now: Instant) {
        self.weather_transit_ms = self.server_rtt.map_or(0, |r| (r.as_millis() / 2).min(1000) as u64);
        if let Some(t) = &mut w.weather_segment {
            let observed = t.sample_ms.saturating_add(self.weather_transit_ms);
            t.sample_ms = if let Some((old, at)) = self.world.and_then(|(w, at)| w.weather_segment.map(|s| (s, at))) {
                if old.epoch == t.epoch {
                    let predicted = old.sample_ms.saturating_add(now.saturating_duration_since(at).as_millis() as u64);
                    observed.clamp(predicted.saturating_sub(25), predicted.saturating_add(25))
                } else { observed }
            } else { observed };
            let local = now.saturating_duration_since(*self.weather_origin.get_or_insert(now)).as_millis();
            self.weather_clock_offset_ms = (i128::from(t.sample_ms) - local as i128)
                .clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
        }
        if let Some(ms) = w.light_ms {
            let observed = ms.saturating_add(self.weather_transit_ms);
            let local = now.saturating_duration_since(*self.light_origin.get_or_insert(now)).as_millis();
            let offset = (i128::from(observed) - local as i128).clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
            // A later world says the same clock, a few ms apart in transit: no step for that.
            self.light_clock_offset_ms = Some(match self.light_clock_offset_ms {
                Some(old) if offset.abs_diff(old) <= 25 => old,
                _ => offset,
            });
        }
        self.world = Some((w, now));
    }

    /// The server's traffic light clock now (ms), once a world carried it.
    pub fn light_clock_ms(&self) -> Option<u64> {
        let (offset, origin) = (self.light_clock_offset_ms?, self.light_origin?);
        u64::try_from(i128::from(offset) + origin.elapsed().as_millis() as i128).ok()
    }

    /// The server's world now: as last sent, its clock run on since.
    pub fn world_now(&self) -> Option<World> {
        self.world.map(|(w, at)| w.advanced(at.elapsed()))
    }
}

/// How many states [`View::history`] keeps per player (a second at 30 Hz).
pub const HISTORY: usize = 30;

enum Cmd {
    PackedPoses,
    Ping(u32),
    State(PlayerState),
    Pose(u32, Vec<u8>),
    Grapple(crate::grapple::Frame, bool),
    ObjectPose(u32, u32, Vec<u8>),
    ThingAt(crate::proto::ThingMotion),
    Radio(EntityRef, u32, VehicleRadio),
    /// A frame of voice, and the Radio key held for it, if any.
    Voice(u32, Vec<u8>, Option<crate::proto::VoiceKey>),
    WantedChanged(u8),
    Busted([f32; 3], u8),
    PedKilled {
        model: u64,
        weapon: u64,
        pos: [f32; 3],
        is_law: bool,
    },
    Msg(ClientMsg),
    Object(u32, PlayerState, Option<u32>),
    Close,
    Away,
}

struct HelloOffer {
    /// Says `model_levels`: the game reads keyed model files' level distances.
    model_levels: bool,
    outfits: Option<bool>,
    street: bool,
    build: Option<u32>,
    things: bool,
    share: bool,
    mod_v1: Option<u32>,
    /// Offers to take area resources by where the player is ([`ClientMsg::Hello`]'s `area_maps`).
    area_maps: bool,
    /// Reads model pictures from shared picture files ([`ClientMsg::Hello`]'s `shared_pictures`).
    shared_pictures: bool,
    /// Makes copies to measure from a look's pieces ([`ClientMsg::Hello`]'s `made_looks`).
    made_looks: bool,
    /// Reads any amount of content per resource ([`ClientMsg::Hello`]'s `uncapped_content`).
    uncapped: bool,
    /// Reads compact map parts ([`ClientMsg::Hello`]'s `compact_parts`).
    compact_parts: bool,
}

/// Says goodbye for a game that is ending, from whichever thread ends it, which
/// may have crashed while holding any lock: [`Farewell::say`] takes no memory
/// and waits for no lock of ours.
#[derive(Default)]
pub struct Farewell {
    code: std::sync::atomic::AtomicU64,
    asked: tokio::sync::Notify,
    /// The server has it.
    said: std::sync::atomic::AtomicBool,
    /// The connection is over, so it cannot be said.
    over: std::sync::atomic::AtomicBool,
}

impl Farewell {
    const NO_CODE: u64 = u64::MAX;

    /// Tells the server the game ends with exit code `code`; whether it had
    /// it within `wait`.
    pub fn say(&self, code: Option<u32>, wait: Duration) -> bool {
        use std::sync::atomic::Ordering::{Acquire, Release};
        self.code.store(code.map_or(Self::NO_CODE, u64::from), Release);
        self.asked.notify_one();
        let until = Instant::now() + wait;
        while Instant::now() < until && !self.said.load(Acquire) && !self.over.load(Acquire) {
            std::thread::sleep(Duration::from_millis(2));
        }
        self.said.load(Acquire)
    }

    fn code(&self) -> Option<u32> {
        u32::try_from(self.code.load(std::sync::atomic::Ordering::Acquire)).ok()
    }

    /// Waits until the network task has finished, or `until`; whether it had.
    fn wait_over(&self, until: Instant) -> bool {
        while !self.over.load(std::sync::atomic::Ordering::Acquire) {
            if Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        true
    }
}

/// The longest closing a client takes. The network task says bye, waits for
/// the server to have it and closes the connection; stopping it sooner can
/// leave the player on the server until it times out (15 s).
const SHUT_DEADLINE: Duration = Duration::from_millis(1500);

/// Closes under way on their own threads ([`Client::close_in_background`]).
static CLOSING: Mutex<Vec<std::thread::JoinHandle<()>>> = Mutex::new(Vec::new());

/// Waits for every [`Client::close_in_background`] to be over (each takes no
/// more than about 1.5 s). Call it before the code that runs them is unloaded.
pub fn wait_closing() {
    let pending = std::mem::take(&mut *CLOSING.lock().unwrap_or_else(|e| e.into_inner()));
    for h in pending {
        let _ = h.join();
    }
}

// Non-streaming clients often run together on one host. Hundreds of
// independent runtimes waking on the same frame can starve even QUIC's
// timers. Bound each group so one runtime need not drain every
// socket. No static owner keeps the runtime alive after the clients exit.
type WorkerGroup = Mutex<std::sync::Weak<tokio::runtime::Runtime>>;
static HEADLESS: WorkerGroup = Mutex::new(std::sync::Weak::new());

const CLIENTS_PER_GROUP: usize = 256;

fn network_workers(group: Option<&WorkerGroup>) -> Result<Arc<tokio::runtime::Runtime>, Error> {
    let build = || tokio::runtime::Builder::new_multi_thread()
        .worker_threads(if group.is_some() { 4 } else { 2 })
        .thread_name("sixm-net")
        .enable_all()
        .build()
        .map(Arc::new)
        .map_err(Error::ClientRuntime);
    let Some(group) = group else { return build() };
    let mut group = group.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if group.strong_count() < CLIENTS_PER_GROUP && let Some(rt) = group.upgrade() {
        return Ok(rt);
    }
    let rt = build()?;
    *group = Arc::downgrade(&rt);
    Ok(rt)
}

pub struct Client {
    pub downloads: Option<Arc<crate::streams::Downloads>>,
    farewell: Arc<Farewell>,
    runtime: Option<Arc<tokio::runtime::Runtime>>,
    task: tokio::task::AbortHandle,
    cmd: mpsc::UnboundedSender<Cmd>,
    events: Mutex<std::sync::mpsc::Receiver<Event>>,
    view: Arc<Mutex<View>>,
    /// Removals asked for lately, so one is not sent again every tick while
    /// the answer is on its way (a round trip of 300 ms was 2,400 refusals
    /// in a quarter of an hour on the public server).
    removed: Mutex<std::collections::HashMap<u32, std::time::Instant>>,
}

/// `host`, `host:port` or `ip:port` as an address (the default port if none).
pub fn resolve(addr: &str) -> Result<SocketAddr, Error> {
    resolve_attempt(addr, false)
}

pub(crate) fn resolve_attempt(addr: &str, retry: bool) -> Result<SocketAddr, Error> {
    let addr = addr.trim();
    if let Ok(ip) = addr.parse::<std::net::IpAddr>() {
        return Ok(SocketAddr::new(ip, DEFAULT_PORT));
    }
    let with_port = if addr.parse::<SocketAddr>().is_ok() || addr.rsplit_once(':').is_some_and(|(h, p)| !h.contains(':') && p.parse::<u16>().is_ok())
    {
        addr.to_owned()
    } else {
        format!("{addr}:{DEFAULT_PORT}")
    };
    let all: Vec<SocketAddr> = crate::reach::lookup(&with_port).map_err(|e| Error::Io(format!("{addr}: {e}")))?.collect();
    // Servers listen on IPv4: a name with both (`localhost` is one) is taken
    // at that one.
    // A typed hostname without a pin has no directory or invite fallback.
    // On its one retry use another public answer for the same name and port.
    dns_target(all.into_iter(), retry).ok_or_else(|| Error::Io(format!("{addr}: no address")))
}

// Only a fully pinned DNS destination can use the existing named routes
// without a direct address. Never turn a typo or an unpinned host into an invite.
fn pinned_hostname(addr: &str, pin: Option<&str>) -> bool {
    if !pin.is_some_and(|fp| fp.len() == 64 && fp.bytes().all(|b| b.is_ascii_hexdigit())) {
        return false;
    }
    let Some((host, port)) = addr.rsplit_once(':') else { return false };
    let host = host.strip_suffix('.').unwrap_or(host);
    port.parse::<u16>().is_ok_and(|p| p != 0)
        && host.len() <= 253 && host.contains('.') && host.bytes().any(|b| b.is_ascii_alphabetic())
        && host.split('.').all(|label| !label.is_empty() && label.len() <= 63
            && !label.starts_with('-') && !label.ends_with('-')
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

#[test]
fn only_valid_pinned_hostnames_get_lookup_recovery() {
    let fp = "a1".repeat(32);
    assert!(pinned_hostname("play.example.org:30120", Some(&fp)));
    for pin in [None, Some("bad"), Some("sixm-04hm-asw9-nf6y")] {
        assert!(!pinned_hostname("play.example.org:30120", pin));
    }
    for addr in ["127.0.0.1:30120", "[::1]:30120", "bad..name:123", "host.invalid:0", "host.invalid:70000", "https://host.invalid:123"] {
        assert!(!pinned_hostname(addr, Some(&fp)));
    }
    assert_eq!(resolve(" ::1 ").unwrap(), SocketAddr::new(std::net::Ipv6Addr::LOCALHOST.into(), DEFAULT_PORT));
}

// On a retry don't keep choosing the same first DNS answer when a
// second public IPv4 address is available. Leave local destinations alone.
pub(crate) fn dns_target(mut answers: impl Iterator<Item = SocketAddr>, retry: bool) -> Option<SocketAddr> {
    let first = answers.next()?;
    let preferred = if first.is_ipv4() { first } else { answers.find(SocketAddr::is_ipv4).unwrap_or(first) };
    if retry && preferred.is_ipv4() && crate::ping::is_public(preferred.ip()) {
        if let Some(alt) = answers.find(|at| at.is_ipv4() && at.port() == preferred.port()
            && *at != preferred && crate::ping::is_public(at.ip())) {
            return Some(alt);
        }
    }
    Some(preferred)
}

#[test]
fn pinned_retry_can_take_a_second_public_answer() {
    let first = "8.8.8.8:30120".parse().unwrap();
    let next = "8.8.4.4:30120".parse().unwrap();
    let local = "127.0.0.1:30120".parse().unwrap();
    let rows = [first, first, local, next];
    assert_eq!(dns_target(rows.into_iter(), false), Some(first));
    assert_eq!(dns_target(rows.into_iter(), true), Some(next));
    assert_eq!(dns_target([local, first].into_iter(), true), Some(local));
    assert_eq!(dns_target([first, local].into_iter(), true), Some(first));
}

/// Whether the next connection asks for items in the hand (`mod sixm held`).
pub static OFFER_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the next connection takes the server's own radio station
/// ([`crate::world::STATION_AUDIO`]). A player who turned server radio off
/// clears it: the server then sends them neither the station's name nor its audio.
pub static OFFER_STATION_AUDIO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Whether the next connection takes the sounds a server sends as files
/// ([`crate::world::STREAM_SOUNDS`]). A player who turned server sounds off clears it: the server
/// then offers them none to download.
pub static OFFER_SOUNDS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Whether the next connection of the PC game takes the textures a server sends. A player who
/// turned them off clears it: they are not downloaded ([`crate::streams::Downloads::without_textures`]).
/// The server is told nothing: it offers what it has, and one that requires a texture is not joined.
pub static OFFER_TEXTURES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Whether the next connection offers gestures ([`crate::world::GESTURES`] and
/// [`crate::world::GESTURE_READY`]). A client that can't play them clears it, so
/// other players' invites to it are not left waiting.
pub static OFFER_GESTURES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Whether the next connection offers to take area resources by where the player is
/// ([`crate::proto::ResourceRef::area`]). Only a game that fetches and lets go of them by reach
/// sets it: one that doesn't would never run them.
pub static OFFER_AREA_MAPS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Whether this game's hello says `uncapped_content`: it reads any amount of content per resource
/// (the sixm mod sets it at load).
pub static OFFER_UNCAPPED_CONTENT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the next connection takes map parts in the compact form
/// ([`crate::proto::ClientMsg::Hello`]'s `compact_parts`). Only a game that reads it and asks
/// for the pictures it names sets it.
pub static OFFER_COMPACT_PARTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the next connection reads model pictures from a resource's shared picture files.
/// Only a game that resolves them sets it: one that doesn't would lose every picture.
pub static OFFER_SHARED_PICTURES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the next connection makes other players' copies to measure from the pieces of
/// their looks ([`crate::proto::LookVariants::pieces`]). Only a game that does sets it: the
/// server sends the pieces to no other.
pub static OFFER_MADE_LOOKS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

impl Client {
    /// Starts connecting to `addr` as `name` with `identity`; returns at
    /// once (see [`Client::view`] and [`Client::events`]).
    pub fn connect(addr: &str, name: &str, identity: Identity) -> Result<Client, Error> {
        Self::connect_pinned(addr, name, identity, None)
    }

    /// As [`Client::connect`], and when `fingerprint` is given (hex SHA-256,
    /// as the server list shows it) only to a server with that certificate.
    pub fn connect_pinned(addr: &str, name: &str, identity: Identity, fingerprint: Option<&str>) -> Result<Client, Error> {
        Self::connect_build(addr, name, identity, fingerprint, None)
    }

    /// As [`Client::connect_pinned`], with the optional build shipped with this client.
    pub fn connect_build(addr: &str, name: &str, identity: Identity, fingerprint: Option<&str>, build: Option<u32>) -> Result<Client, Error> {
        Self::connect_listed(addr, name, identity, fingerprint, build, false)
    }

    /// Only the listed join button with a disclosure may opt into sharing.
    pub fn connect_listed(addr: &str, name: &str, identity: Identity, fingerprint: Option<&str>, build: Option<u32>, share: bool) -> Result<Client, Error> {
        Self::connect_listed_with(addr, name, identity, fingerprint, build, share, None, crate::world::GRAPPLE | crate::world::KEYED_MODELS | crate::world::SCRIPT_PROPS, false, false)
    }

    /// As [`Client::connect_listed`], and takes the files a server offers (see [`crate::streams`]),
    /// kept in `cache`.
    pub fn connect_streaming(addr: &str, name: &str, identity: Identity, fingerprint: Option<&str>, build: Option<u32>, share: bool, cache: std::path::PathBuf) -> Result<Client, Error> {
        Self::connect_listed_with(addr, name, identity, fingerprint, build, share, Some(crate::streams::Downloads::new(cache)), crate::world::GRAPPLE | crate::world::KEYED_MODELS | crate::world::SCRIPT_PROPS, false, false)
    }

    /// M15b75: as [`Client::connect_build`], and takes the server's sounds (no textures), at most `most` bytes, kept in `cache`.
    pub fn connect_sounds(addr: &str, name: &str, identity: Identity, fingerprint: Option<&str>, build: Option<u32>, cache: std::path::PathBuf, most: u64) -> Result<Client, Error> {
        Self::connect_listed_with(addr, name, identity, fingerprint, build, false, Some(crate::streams::Downloads::sounds(cache, most)), crate::world::GRAPPLE | crate::world::KEYED_MODELS | crate::world::SCRIPT_PROPS, false, false)
    }

    /// As [`Client::connect_streaming`], for the PC game that runs grapple playback
    /// and the `map_objects` server-prop placer. Other callers, including the bridge, leave them off.
    pub fn connect_game(addr: &str, name: &str, identity: Identity, fingerprint: Option<&str>, build: Option<u32>, share: bool, cache: std::path::PathBuf) -> Result<Client, Error> {
        Self::connect_game_with_model_keys(addr, name, identity, fingerprint, build, share, cache, false)
    }

    /// Only a game that can safely register keyed models should offer the bit. Such a game also
    /// reads their level distances (`model_levels` in its hello).
    pub fn connect_game_with_model_keys(addr: &str, name: &str, identity: Identity, fingerprint: Option<&str>, build: Option<u32>, share: bool, cache: std::path::PathBuf, keyed: bool) -> Result<Client, Error> {
        Self::connect_game_attempt(addr, name, identity, fingerprint, build, share, cache, keyed, false)
    }

    /// A second attempt after transport silence can use a fresh directory and
    /// plain UDP. Keep all identity, consent and offer settings unchanged.
    pub fn connect_game_attempt(addr: &str, name: &str, identity: Identity, fingerprint: Option<&str>, build: Option<u32>, share: bool, cache: std::path::PathBuf, keyed: bool, retry: bool) -> Result<Client, Error> {
        let withheld = if keyed { 0 } else { crate::world::KEYED_MODELS };
        let downloads = if OFFER_TEXTURES.load(std::sync::atomic::Ordering::Relaxed) {
            crate::streams::Downloads::new(cache)
        } else {
            crate::streams::Downloads::without_textures(cache)
        };
        Self::connect_listed_with(addr, name, identity, fingerprint, build, share, Some(downloads), withheld, keyed, retry)
    }

    /// A game whose player turned servers' textures off, whatever [`OFFER_TEXTURES`] says.
    #[cfg(test)]
    pub(crate) fn connect_without_textures(addr: &str, name: &str, identity: Identity, cache: std::path::PathBuf) -> Result<Client, Error> {
        Self::connect_listed_with(addr, name, identity, None, None, false, Some(crate::streams::Downloads::without_textures(cache)), crate::world::KEYED_MODELS, false, false)
    }

    fn connect_listed_with(addr: &str, name: &str, identity: Identity, fingerprint: Option<&str>, build: Option<u32>, share: bool, downloads: Option<Arc<crate::streams::Downloads>>, withheld: u32, model_levels: bool, retry: bool) -> Result<Client, Error> {
        let share = share && fingerprint.is_some_and(|f| !f.trim().is_empty());
        let held = OFFER_HELD.load(std::sync::atomic::Ordering::Relaxed);
        let withheld = withheld
            | if OFFER_STATION_AUDIO.load(std::sync::atomic::Ordering::Relaxed) {
                0
            } else {
                crate::world::STATION_AUDIO
            };
        let withheld = withheld
            | if OFFER_SOUNDS.load(std::sync::atomic::Ordering::Relaxed) {
                0
            } else {
                crate::world::STREAM_SOUNDS
            };
        let withheld = withheld
            | if OFFER_GESTURES.load(std::sync::atomic::Ordering::Relaxed) {
                0
            } else {
                crate::world::GESTURES | crate::world::GESTURE_READY
            };
        let mut ways = Ways::usual();
        ways.retry = retry;
        let client = Self::connect_by(
            addr,
            name,
            identity,
            fingerprint,
            HelloOffer {
                model_levels,
                outfits: Some(true),
                street: true,
                build,
                things: held,
                share,
                mod_v1: crate::world::offer_without(withheld),
                area_maps: OFFER_AREA_MAPS.load(std::sync::atomic::Ordering::Relaxed),
                shared_pictures: OFFER_SHARED_PICTURES.load(std::sync::atomic::Ordering::Relaxed),
                made_looks: OFFER_MADE_LOOKS.load(std::sync::atomic::Ordering::Relaxed),
                uncapped: OFFER_UNCAPPED_CONTENT.load(std::sync::atomic::Ordering::Relaxed),
                compact_parts: OFFER_COMPACT_PARTS.load(std::sync::atomic::Ordering::Relaxed),
            },
            ways,
            downloads,
        )?;
        // Commands are processed only after Welcome. A build refusal never
        // needs to parse any pose negotiation.
        let _ = client.cmd.send(Cmd::PackedPoses);
        Ok(client)
    }

    /// As [`Client::connect_streaming`], for a game that takes textures alone.
    #[cfg(test)]
    pub(crate) fn connect_streaming_textures(addr: &str, name: &str, identity: Identity, cache: std::path::PathBuf) -> Result<Client, Error> {
        Self::connect_by(
            addr,
            name,
            identity,
            None,
            HelloOffer {
                model_levels: false,
                outfits: Some(true),
                street: true,
                build: None,
                things: false,
                share: false,
                mod_v1: crate::world::offer_without(crate::world::STREAM_SOUNDS),
                area_maps: false,
                shared_pictures: false,
                made_looks: false,
                uncapped: false,
                compact_parts: false,
            },
            Ways::usual(),
            Some(crate::streams::Downloads::new(cache)),
        )
    }

    /// As [`Client::connect_pinned`], asking `ways` for the way in.
    #[cfg(test)]
    pub(crate) fn connect_ways(addr: &str, name: &str, identity: Identity, fingerprint: Option<&str>, ways: Ways) -> Result<Client, Error> {
        Self::connect_by(
            addr,
            name,
            identity,
            fingerprint,
            HelloOffer {
                model_levels: false,
                outfits: Some(true),
                street: true,
                build: None,
                things: false,
                share: false,
                mod_v1: crate::world::offer(),
                area_maps: false,
                shared_pictures: false,
                made_looks: false,
                uncapped: false,
                compact_parts: false,
            },
            ways,
            None,
        )
    }

    #[cfg(test)]
    pub(crate) fn connect_with_capabilities(addr: &str, name: &str, identity: Identity, fingerprint: Option<&str>, outfits: Option<bool>) -> Result<Client, Error> {
        Self::connect_caps(addr,name,identity,fingerprint,outfits,true)
    }

    #[cfg(test)]
    pub(crate) fn connect_caps(addr:&str,name:&str,identity:Identity,fingerprint:Option<&str>,outfits:Option<bool>,street:bool)->Result<Client,Error>{
        Self::connect_by(
            addr,
            name,
            identity,
            fingerprint,
            HelloOffer {
                model_levels: false,
                outfits,
                street,
                build: None,
                things: false,
                share: false,
                mod_v1: crate::world::offer(),
                area_maps: false,
                shared_pictures: false,
                made_looks: false,
                uncapped: false,
                compact_parts: false,
            },
            Ways::usual(),
            None,
        )
    }

    /// A game of today that takes area resources by reach ([`OFFER_AREA_MAPS`]) and any amount of
    /// content ([`OFFER_UNCAPPED_CONTENT`]), or one from before both (`area_maps` false).
    #[cfg(test)]
    pub(crate) fn connect_area_maps(addr: &str, name: &str, identity: Identity, area_maps: bool) -> Result<Client, Error> {
        Self::connect_by(
            addr,
            name,
            identity,
            None,
            HelloOffer {
                outfits: Some(true),
                street: true,
                build: None,
                things: false,
                share: false,
                mod_v1: crate::world::offer(),
                model_levels: true,
                area_maps,
                shared_pictures: false,
                made_looks: false,
                uncapped: area_maps,
                compact_parts: false,
            },
            Ways::usual(),
            None,
        )
    }

    /// A game that takes area resources and shared pictures, and compact parts or not.
    #[cfg(test)]
    pub(crate) fn connect_compact(addr: &str, name: &str, identity: Identity, compact_parts: bool) -> Result<Client, Error> {
        Self::connect_by(addr, name, identity, None, HelloOffer {
            outfits: Some(true), street: true, build: None, things: false, share: false, mod_v1: crate::world::offer(),
            model_levels: true, area_maps: true, shared_pictures: true, made_looks: false, uncapped: true, compact_parts,
        }, Ways::usual(), None)
    }

    /// A game that reads shared picture files, or (`false`) one that wants pictures in sidecars.
    #[cfg(test)]
    pub(crate) fn connect_pictures(addr: &str, name: &str, identity: Identity, shared_pictures: bool) -> Result<Client, Error> {
        Self::connect_by(
            addr,
            name,
            identity,
            None,
            HelloOffer {
                outfits: Some(true),
                street: true,
                build: None,
                things: false,
                share: false,
                mod_v1: crate::world::offer(),
                model_levels: true,
                area_maps: true,
                shared_pictures,
                made_looks: false,
                uncapped: false,
                compact_parts: false,
            },
            Ways::usual(),
            None,
        )
    }

    /// A game that makes copies to measure from a look's pieces, or (`false`) one from before.
    #[cfg(test)]
    pub(crate) fn connect_made_looks(
        addr: &str,
        name: &str,
        identity: Identity,
        made_looks: bool,
    ) -> Result<Client, Error> {
        Self::connect_by(
            addr,
            name,
            identity,
            None,
            HelloOffer {
                outfits: Some(true),
                street: true,
                build: None,
                things: false,
                share: false,
                mod_v1: crate::world::offer(),
                model_levels: true,
                area_maps: true,
                shared_pictures: false,
                made_looks,
                uncapped: false,
                compact_parts: false,
            },
            Ways::usual(),
            None,
        )
    }

    #[cfg(test)]
    pub(crate) fn connect_with_mod_bits(
        addr: &str,
        name: &str,
        identity: Identity,
        mod_v1: Option<u32>,
    ) -> Result<Client, Error> {
        Self::connect_with_mod_bits_levels(addr, name, identity, mod_v1, false)
    }

    /// As [`Client::connect_with_mod_bits`], saying `model_levels` when `levels`.
    #[cfg(test)]
    pub(crate) fn connect_with_mod_bits_levels(
        addr: &str,
        name: &str,
        identity: Identity,
        mod_v1: Option<u32>,
        levels: bool,
    ) -> Result<Client, Error> {
        Self::connect_by(
            addr,
            name,
            identity,
            None,
            HelloOffer {
                model_levels: levels,
                outfits: Some(true),
                street: true,
                build: None,
                things: false,
                share: false,
                mod_v1,
                area_maps: false,
                shared_pictures: false,
                made_looks: false,
                uncapped: false,
                compact_parts: false,
            },
            Ways::usual(),
            None,
        )
    }

    /// A game from before scripts could set a car's looks: it does not offer [`crate::world::CAR_LOOKS`].
    #[cfg(test)]
    pub(crate) fn connect_without_car_looks(addr: &str, name: &str, identity: Identity) -> Result<Client, Error> {
        Self::connect_by(
            addr,
            name,
            identity,
            None,
            HelloOffer {
                model_levels: false,
                outfits: Some(true),
                street: true,
                build: None,
                things: false,
                share: false,
                mod_v1: crate::world::offer_without(crate::world::CAR_LOOKS),
                area_maps: false,
                shared_pictures: false,
                made_looks: false,
                uncapped: false,
                compact_parts: false,
            },
            Ways::usual(),
            None,
        )
    }

    /// A game from before [`crate::world::BIG_BUNDLES`].
    #[cfg(test)]
    pub(crate) fn connect_without_big_bundles(addr: &str, name: &str, identity: Identity) -> Result<Client, Error> {
        Self::connect_by(
            addr,
            name,
            identity,
            None,
            HelloOffer {
                model_levels: false,
                outfits: Some(true),
                street: true,
                build: None,
                things: false,
                share: false,
                mod_v1: crate::world::offer_without(crate::world::BIG_BUNDLES),
                area_maps: false,
                shared_pictures: false,
                made_looks: false,
                uncapped: false,
                compact_parts: false,
            },
            Ways::usual(),
            None,
        )
    }

    /// A game from before [`crate::world::PHONE_HELD`].
    #[cfg(test)]
    pub(crate) fn connect_without_phone(addr: &str, name: &str, identity: Identity) -> Result<Client, Error> {
        Self::connect_by(
            addr,
            name,
            identity,
            None,
            HelloOffer {
                model_levels: false,
                outfits: Some(true),
                street: true,
                build: None,
                things: false,
                share: false,
                mod_v1: crate::world::offer_without(crate::world::PHONE_HELD),
                area_maps: false,
                shared_pictures: false,
                made_looks: false,
                uncapped: false,
                compact_parts: false,
            },
            Ways::usual(),
            None,
        )
    }

    /// A game from before [`crate::world::RADIO2_VOICE`]: it has the first Radio key and not the second.
    #[cfg(test)]
    pub(crate) fn connect_without_radio2(addr: &str, name: &str, identity: Identity) -> Result<Client, Error> {
        Self::connect_by(
            addr,
            name,
            identity,
            None,
            HelloOffer {
                model_levels: false,
                outfits: Some(true),
                street: true,
                build: None,
                things: false,
                share: false,
                mod_v1: crate::world::offer_without(crate::world::RADIO2_VOICE),
                area_maps: false,
                shared_pictures: false,
                made_looks: false,
                uncapped: false,
                compact_parts: false,
            },
            Ways::usual(),
            None,
        )
    }

    /// A game from before [`crate::world::VOICE_EFFECTS`]: it gets every voice frame plain.
    #[cfg(test)]
    pub(crate) fn connect_without_voice_effects(addr: &str, name: &str, identity: Identity) -> Result<Client, Error> {
        Self::connect_by(
            addr,
            name,
            identity,
            None,
            HelloOffer {
                model_levels: false,
                outfits: Some(true),
                street: true,
                build: None,
                things: false,
                share: false,
                mod_v1: crate::world::offer_without(crate::world::VOICE_EFFECTS),
                area_maps: false,
                shared_pictures: false,
                made_looks: false,
                uncapped: false,
                compact_parts: false,
            },
            Ways::usual(),
            None,
        )
    }

    /// A game from before [`crate::world::COMPACT_VOICE`]: a wideband one still gets each voice frame whole.
    #[cfg(test)]
    pub(crate) fn connect_without_compact_voice(addr: &str, name: &str, identity: Identity) -> Result<Client, Error> {
        Self::connect_by(
            addr,
            name,
            identity,
            None,
            HelloOffer {
                model_levels: false,
                outfits: Some(true),
                street: true,
                build: None,
                things: false,
                share: false,
                mod_v1: crate::world::offer_without(crate::world::COMPACT_VOICE),
                area_maps: false,
                shared_pictures: false,
                made_looks: false,
                uncapped: false,
                compact_parts: false,
            },
            Ways::usual(),
            None,
        )
    }

    #[cfg(test)]
    pub(crate) fn connect_without_gesture_ready(addr: &str, name: &str, identity: Identity) -> Result<Client, Error> {
        Self::connect_by(
            addr,
            name,
            identity,
            None,
            HelloOffer {
                model_levels: false,
                outfits: Some(true),
                street: true,
                build: None,
                things: false,
                share: false,
                mod_v1: crate::world::offer_without(crate::world::GESTURE_READY),
                area_maps: false,
                shared_pictures: false,
                made_looks: false,
                uncapped: false,
                compact_parts: false,
            },
            Ways::usual(),
            None,
        )
    }

    #[cfg(test)]
    pub(crate) fn connect_without_local_population(addr: &str, name: &str, identity: Identity) -> Result<Client, Error> {
        Self::connect_by(
            addr,
            name,
            identity,
            None,
            HelloOffer {
                model_levels: false,
                outfits: Some(true),
                street: true,
                build: None,
                things: false,
                share: false,
                mod_v1: crate::world::offer_without(crate::world::LOCAL_POPULATION),
                area_maps: false,
                shared_pictures: false,
                made_looks: false,
                uncapped: false,
                compact_parts: false,
            },
            Ways::usual(),
            None,
        )
    }

    /// A bot always asks for held items; the server decides. It plays no voice or radio, cannot accept
    /// invitations and shows no props on players.
    pub fn connect_bot(addr:&str,name:&str,identity:Identity)->Result<Client,Error> {
        Self::connect_by(
            addr,
            name,
            identity,
            None,
            HelloOffer {
                model_levels: false,
                outfits: Some(true),
                street: true,
                build: Some(crate::BUILD),
                things: true,
                share: false,
                area_maps: false,
                shared_pictures: false,
                made_looks: false,
                uncapped: false,
                compact_parts: false,
                mod_v1: crate::world::offer_without(
                    crate::world::CAR_LOOKS
                        | crate::world::COMPACT_VOICE
                        | crate::world::STATION_AUDIO
                        | crate::world::GESTURES
                        | crate::world::GRAPPLE
                        | crate::world::KEYED_MODELS
                        | crate::world::SCRIPT_PROPS
                        | crate::world::ATTACHED_PROPS,
                ),
            },
            Ways::usual(),
            None,
        )
    }

    pub fn thing(&self, action:crate::proto::ThingAction) {
        if lock(&self.view).things_enabled {
            let _=self.cmd.send(Cmd::Msg(ClientMsg::Things{action}));
        }
    }

    fn connect_by(
        addr: &str,
        name: &str,
        identity: Identity,
        fingerprint: Option<&str>,
        hello: HelloOffer,
        ways: Ways,
        downloads: Option<Arc<crate::streams::Downloads>>,
    ) -> Result<Client, Error> {
        // An invite code names the server, not where it is.
        let code = crate::meet::read_code(addr);
        let pin = fingerprint.map(|f| f.trim().to_ascii_lowercase()).filter(|f| !f.is_empty());
        let hostname = (code.is_none() && pinned_hostname(addr, pin.as_deref())).then(|| addr.to_owned());
        let to = if code.is_some() || hostname.is_some() { None } else { Some(resolve_attempt(addr, ways.retry)?) };
        let runtime = network_workers(downloads.is_none().then_some(&HEADLESS))?;
        let (cmd, rx) = mpsc::unbounded_channel();
        let (etx, erx) = std::sync::mpsc::channel();
        let view = Arc::new(Mutex::new(View { status: format!("connecting to {}", code.clone().unwrap_or_else(|| addr.to_owned())), ..View::default() }));
        let (v, name) = (view.clone(), name.to_owned());
        let farewell = Arc::new(Farewell::default());
        let bye = farewell.clone();
        let files = downloads.clone();
        let task = runtime.spawn(async move {
            // Don't block the game on DNS. On failure the directory and
            // introducer can still find this exact certificate.
            let mut ways = ways;
            let to = if let Some(host) = hostname {
                let lookup = tokio::time::timeout(Duration::from_secs(2), crate::reach::lookup_host(&host)).await;
                let resolved = lookup.ok().and_then(Result::ok).and_then(|answers| dns_target(answers, ways.retry));
                if resolved.is_none() { ways.retry = true; }
                resolved
            } else { to };
            let why = match run((to, code, ways), name, identity, pin, hello, rx, etx.clone(), v.clone(), bye.clone(), files.clone()).await {
                Ok(why) => why,
                Err(e) => {
                    lock(&v).handshake_issue = HandshakeIssue::from_error(&e);
                    e.to_string()
                }
            };
            if let Some(d)=files { d.cancel(); }
            bye.over.store(true, std::sync::atomic::Ordering::Release);
            let mut v = lock(&v);
            v.status = format!("not connected: {why}");
            v.id = None;
            v.map_snapshot=Default::default();
            v.players = Roster::default();
            let _ = etx.send(Event::Disconnected(why));
        });
        Ok(Client { downloads, farewell, runtime: Some(runtime), task: task.abort_handle(), cmd, events: Mutex::new(erx), view, removed: Mutex::new(std::collections::HashMap::new()) })
    }

    /// For saying goodbye when the game ends ([`Farewell::say`]).
    pub fn farewell(&self) -> Arc<Farewell> {
        self.farewell.clone()
    }

    pub fn view(&self) -> View {
        lock(&self.view).clone()
    }

    /// The server's clock in ms ([`crate::net_clock`]), or nothing while
    /// it has not answered with it (an older server never does).
    pub fn network_time_ms(&self) -> Option<u64> {
        lock(&self.view).net_clock.now_ms()
    }

    /// Reads the view where it is, without the copy [`Client::view`] makes.
    pub fn with_view<R>(&self, f: impl FnOnce(&View) -> R) -> R {
        f(&lock(&self.view))
    }

    /// The events since the last call.
    pub fn events(&self) -> Vec<Event> {
        let rx = self.events.lock().unwrap_or_else(|e| e.into_inner());
        rx.try_iter().collect()
    }

    pub fn street_denied(&self,request:u32)->bool{lock(&self.view).street_denied==Some(request)}
    pub fn enrollment_session(&self)->Option<u64>{
        let v=lock(&self.view); v.id.and(v.street_session)
    }
    pub fn enroll_street(&self, session:u64, request:u32, model:u64, pos:[f32;3], heading:f32) {
        if self.enrollment_session()==Some(session) { let _=self.cmd.send(Cmd::Msg(ClientMsg::EnrollStreet{session,request,model,pos,heading})); }
    }

    pub fn gesture(&self, other: u32, token: u64, action: crate::proto::GestureAction) {
        let bits = lock(&self.view).mod_bits;
        if bits & crate::world::GESTURES != 0
            && (action != crate::proto::GestureAction::Ready || bits & crate::world::GESTURE_READY != 0)
        {
            let _ = self.cmd.send(Cmd::Msg(ClientMsg::Gesture { other, token, action }));
        }
    }

    pub fn ping(&self, player: u32) {
        let _ = self.cmd.send(Cmd::Ping(player));
    }

    /// True only once the server has admitted this client.
    pub fn joined(&self) -> bool {
        lock(&self.view).id.is_some()
    }

    /// A frame of our voice, counted by `seq`.
    pub fn send_voice(&self, seq: u32, frame: Vec<u8>) {
        let _ = self.cmd.send(Cmd::Voice(seq, frame, None));
    }

    /// Whether this server and we both take voice frames sent with the Radio
    /// key held ([`crate::world::RADIO_VOICE`]).
    pub fn radio_voice(&self) -> bool {
        lock(&self.view).mod_bits & crate::world::RADIO_VOICE != 0
    }

    /// A frame of our voice taken while the Radio key is held: it also
    /// reaches the radio channels we are on. Only the key may ask for this,
    /// and only once the server has said we are on one (`sixm:voice:radio`).
    /// Dropped, not sent as a plain frame, where [`Self::radio_voice`] is false.
    pub fn send_voice_radio(&self, seq: u32, frame: Vec<u8>) {
        let _ = self
            .cmd
            .send(Cmd::Voice(seq, frame, Some(crate::proto::VoiceKey::Radio)));
    }

    /// Whether this server and we both take voice frames sent with the second
    /// Radio key held ([`crate::world::RADIO2_VOICE`]).
    pub fn radio2_voice(&self) -> bool {
        lock(&self.view).mod_bits & crate::world::RADIO2_VOICE != 0
    }

    /// A frame of our voice taken while the second Radio key is held: it also
    /// reaches the `"radio2"` channels we are on. Only that key may ask for this,
    /// and only once the server has said we are on one (`sixm:voice:radio`).
    /// Dropped, not sent as a plain frame, where [`Self::radio2_voice`] is false.
    pub fn send_voice_radio2(&self, seq: u32, frame: Vec<u8>) {
        let _ = self
            .cmd
            .send(Cmd::Voice(seq, frame, Some(crate::proto::VoiceKey::Radio2)));
    }

    /// The voice frames that came since the last call.
    pub fn take_voice(&self) -> Vec<(u32, u32, std::sync::Arc<[u8]>, Instant, Option<crate::proto::VoiceEffect>)> {
        lock(&self.view).voice.drain(..).collect()
    }

    /// The server's radio station frames that came since the last call: count,
    /// Opus packet (48 kHz mono, 20 ms), when it came.
    pub fn take_station_audio(&self) -> Vec<(u32, std::sync::Arc<[u8]>, Instant)> {
        lock(&self.view).station_audio.drain(..).collect()
    }

    /// Our ped's body pose, counted by `seq`.
    pub fn send_pose(&self, seq: u32, pose: Vec<u8>) {
        let _ = self.cmd.send(Cmd::Pose(seq, pose));
    }

    pub fn send_grapple(&self, frame: crate::grapple::Frame) {
        let _ = self.cmd.send(Cmd::Grapple(frame, false));
    }

    /// Ask the server to recheck a grip on this pose without another swing.
    /// A server with the original relay still gets the pose.
    pub fn renew_grapple(&self, frame: crate::grapple::Frame) {
        let _ = self.cmd.send(Cmd::Grapple(frame, true));
    }

    /// Where a thing we let go of is now, while it moves.
    pub fn thing_at(&self, motion: crate::proto::ThingMotion) {
        if lock(&self.view).things_enabled { let _ = self.cmd.send(Cmd::ThingAt(motion)); }
    }

    pub fn shove_pose(&self, to:u32, contact:u32, seq:u32) {
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::ShovePose { to, contact, seq }));
    }

    /// The body pose of a shared ped we own.
    pub fn send_object_pose(&self, id: u32, seq: u32, pose: Vec<u8>) {
        if pose.len() <= crate::proto::MAX_POSE {
            let _ = self.cmd.send(Cmd::ObjectPose(id, seq, pose));
        }
    }

    /// Car radio state for our driven vehicle (`EntityRef::Player(0)`) or a
    /// shared vehicle we own (`EntityRef::Object(id)`).
    pub fn send_radio(&self, target: EntityRef, seq: u32, radio: VehicleRadio) {
        let _ = self.cmd.send(Cmd::Radio(target, seq, radio));
    }

    /// Only peers that negotiated this feature can decode the message.
    pub fn report_wanted(&self, object: u32, level: u8) {
        if level <= 6 && lock(&self.view).mod_bits & crate::world::SHARED_WANTED != 0 {
            let _ = self.cmd.send(Cmd::Msg(ClientMsg::Wanted { object, level }));
        }
    }

    /// The phone in hand goes only to a server that agreed to
    /// [`crate::world::PHONE_HELD`].
    #[inline]
    pub fn send_state(&self, state: PlayerState) {
        // Keep ordinary motion out of the negotiated extension path. In
        // particular, do not move a full state through the drive-by filter
        // or acquire the snapshot lock for a plain position.
        if state.phone.is_some() || state.boarding.is_some() || state.vehicle_damage.is_some() {
            self.send_extended_state(state);
        } else {
            let _ = self.cmd.send(Cmd::State(state));
        }
    }

    #[inline(never)]
    fn send_extended_state(&self, mut state: PlayerState) {
        {
            let v = lock(&self.view);
            if v.mod_bits & crate::world::PHONE_HELD == 0 {
                state.phone = None;
            }
            if !v.boarding {
                state.boarding = None;
            }
            if state.vehicle_damage.is_some() {
                state = crate::drive_by::outgoing(state, v.drive_by == Some(true));
            }
        }
        let _ = self.cmd.send(Cmd::State(state));
    }

    /// Sends event `name` to the server's scripts.
    pub fn emit(&self, name: &str, args: Vec<serde_json::Value>) {
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::Event { name: name.to_owned(), args }));
    }

    /// Sends a command line to the server's resources.
    pub fn command(&self, line: &str) {
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::Command { line: line.to_owned() }));
    }

    /// Asks for resource `name`'s bundle ([`Event::Bundle`]).
    pub fn fetch(&self, name: &str) {
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::Fetch { name: name.to_owned() }));
    }

    /// We did `impact` to an entity of someone else's (hit, shot or shoved
    /// its clone here): the server passes it to the owner.
    pub fn impact(&self, impact: Impact) {
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::Impact { impact }));
    }

    /// This game shows others' blasts and sends its own ([`crate::blast::READY`]): said once
    /// the connection is up.
    pub fn blasts_ready(&self) {
        self.emit(crate::blast::READY, Vec::new());
    }

    /// This game sends its way into and out of cars, and plays the others'
    /// ([`crate::boarding::READY`]): said once the connection is up.
    pub fn board_ready(&self) {
        self.emit(crate::boarding::READY, Vec::new());
    }

    /// This game shares driven street cars, and shows the others'
    /// ([`crate::world::TRAFFIC_READY`]): said once the connection is up.
    pub fn traffic_ready(&self) {
        self.emit(crate::world::TRAFFIC_READY, Vec::new());
    }

    /// Whether the server said it takes our way into and out of cars ([`Client::board_ready`]).
    pub fn takes_boarding(&self) -> bool {
        lock(&self.view).boarding
    }

    /// This game sends and shows aiming and shots from vehicles
    /// ([`crate::drive_by::READY`]): said once the connection is up.
    pub fn drive_by_ready(&self) {
        self.emit(crate::drive_by::READY, Vec::new());
    }

    /// Whether the server said it passes drive-bys on ([`Client::drive_by_ready`]):
    /// only then do our seated states carry [`PlayerState::vehicle_damage`].
    pub fn takes_drive_by(&self) -> bool {
        lock(&self.view).drive_by == Some(true)
    }

    /// Whether the server said it takes our blasts ([`Client::blasts_ready`]).
    pub fn takes_blasts(&self) -> bool {
        lock(&self.view).blasts == Some(true)
    }

    /// A blast our weapon made: false, and nothing sent, until the server said it takes them.
    pub fn explosion(&self, blast: crate::blast::Blast) -> bool {
        if !self.takes_blasts() {
            return false;
        }
        self.cmd.send(Cmd::Msg(ClientMsg::Explosion { blast })).is_ok()
    }

    /// Whether the server said it takes our scripts' blasts ([`Client::blasts_ready`]).
    pub fn takes_script_blasts(&self) -> bool {
        lock(&self.view).script_blasts == Some(true)
    }

    /// A blast our scripts made: false, and nothing sent, until the server said it takes them.
    pub fn script_explosion(&self, blast: crate::blast::Blast) -> bool {
        if !self.takes_script_blasts() {
            return false;
        }
        let blast = crate::blast::Blast {
            script: true,
            weapon: 0,
            ..blast
        };
        self.cmd
            .send(Cmd::Msg(ClientMsg::Explosion { blast }))
            .is_ok()
    }

    /// Our player started a melee attack (at player `target`).
    pub fn melee(&self, target: Option<u32>) {
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::Melee { target }));
    }

    /// The weapons our player carries now, stowed or in hand. False when the
    /// server didn't agree to [`crate::world::CARRIED_WEAPONS`]: nothing is sent.
    pub fn carried(&self, weapons: Vec<u32>) -> bool {
        if lock(&self.view).mod_bits & crate::world::CARRIED_WEAPONS == 0 {
            return false;
        }
        let weapons = crate::proto::carried_list(weapons);
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::Carried { weapons }));
        true
    }

    /// What our player wears.
    pub fn look(&self, items: Vec<u32>) {
        self.look_with_variants(items, None);
    }

    pub fn look_with_variants(&self, items: Vec<u32>, variants: Option<crate::proto::LookVariants>) {
        let variants = variants.and_then(|v| v.checked(&items));
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::Look { items, variants }));
    }

    /// We died (killed by player `killer`, if one).
    pub fn died(&self, killer: Option<u32>, weapon: u64) {
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::Died { killer, weapon }));
    }

    pub fn respawned(&self) {
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::Respawned));
    }

    /// Reports the local player's wanted level (`0..=MAX_WANTED_LEVEL`).
    /// Silently dropped when the server did not negotiate [`crate::world::WANTED`].
    pub fn wanted_changed(&self, level: u8) {
        let _ = self.cmd.send(Cmd::WantedChanged(level));
    }

    /// Reports that the local player was busted by law enforcement.
    /// Silently dropped when the server did not negotiate [`crate::world::WANTED`].
    pub fn busted(&self, pos: [f32; 3], wanted: u8) {
        let _ = self.cmd.send(Cmd::Busted(pos, wanted));
    }

    /// Reports that the local player killed an NPC ped.
    /// Silently dropped when the server did not negotiate [`crate::world::WANTED`].
    pub fn ped_killed(&self, model: u64, weapon: u64, pos: [f32; 3], is_law: bool) {
        let _ = self.cmd.send(Cmd::PedKilled {
            model,
            weapon,
            pos,
            is_law,
        });
    }

    /// Asks for a shared object here; it comes back as [`Event::Object`], ours.
    pub fn spawn_object(&self, kind: ObjectKind, model: u64, pos: [f32; 3], heading: f32) {
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::Spawn { kind, model, pos, heading, auto_place: false }));
    }

    /// The point ahead is provisional; only the owner knows the loaded dimensions.
    pub fn spawn_car_ahead(&self, model: u64, pos: [f32; 3], heading: f32) {
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::Spawn {
            kind: ObjectKind::Vehicle, model, pos, heading, auto_place: true,
        }));
    }

    /// Shares an entity our game has (an NPC): it comes back as
    /// [`Event::Object`], ours, with this `tag`.
    pub fn share(&self, kind: ObjectKind, model: u64, pos: [f32; 3], heading: f32, tag: u32) {
        self.share_person(kind, model, pos, heading, tag, None);
    }

    /// [`Client::share`] with the person's preset key, so the others' copies
    /// are the same person and not whoever their game picks from the model.
    pub fn share_person(&self, kind: ObjectKind, model: u64, pos: [f32; 3], heading: f32, tag: u32, preset: Option<u32>) {
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::Share { kind, model, pos, heading, tag, preset }));
    }

    /// Asks for object `object` to be ours.
    /// Send only after an object from the server advertised a paint epoch.
    pub fn vehicle_paint(&self, object: u32, epoch: u64, model: u64, paint: crate::VehiclePaint) {
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::VehiclePaint { object, epoch, model, paint }));
    }

    /// Sends a versioned full [`crate::VehicleLooks`] baseline or revision for `object`.
    /// Silently ignored when connected to an older server that did not advertise support.
    pub fn vehicle_looks(&self, object: u32, looks: crate::VehicleLooks) {
        let view = lock(&self.view);
        if !view.vehicle_looks { return; }
        let bits = view.mod_bits;
        drop(view);
        let mut looks = looks.canonicalized();
        looks.for_peer(bits);
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::VehicleLooks { object, looks }));
    }

    /// Asks for `object`, for a game that puts a granted car it sits in back
    /// on the server's place: granted within [`crate::server::TAKE_WITHIN`].
    pub fn take(&self, object: u32) {
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::Take { object, keeps: None, script: None }));
    }

    /// Asks for `object`, for a game that keeps a granted car it sits in where
    /// it has it: granted also after driving off ([`crate::proto::ClientMsg::Take`]).
    pub fn take_keeping(&self, object: u32) {
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::Take { object, keeps: Some(true), script: None }));
    }

    /// Asks for `object` for a script on our game (FiveM's
    /// `NetworkRequestControlOfEntity`): we need not sit at its wheel, but
    /// nobody else may (see [`crate::take`]). An older server
    /// reads a plain [`Client::take_keeping`].
    pub fn take_for_script(&self, object: u32) {
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::Take { object, keeps: Some(true), script: Some(true) }));
    }

    /// Takes our object `object` away for everyone.
    pub fn remove_object(&self, object: u32) {
        self.remove(object, None);
    }

    /// Our NPC `object` went from our game by itself (the game culled it):
    /// the server hands it to another player who sees it, or removes it.
    pub fn culled_object(&self, object: u32) {
        self.remove(object, Some(true));
    }

    fn remove(&self, object: u32, culled: Option<bool>) {
        let mut asked = self.removed.lock().unwrap();
        let now = std::time::Instant::now();
        asked.retain(|_, at| now.duration_since(*at) < std::time::Duration::from_secs(5));
        if asked.contains_key(&object) {
            return;
        }
        asked.insert(object, now);
        drop(asked);
        let _ = self.cmd.send(Cmd::Msg(ClientMsg::Remove { object, culled }));
    }

    /// Our object `object`'s state, for everyone else's copy.
    pub fn send_object_state(&self, object: u32, state: PlayerState) {
        let _ = self.cmd.send(Cmd::Object(object, state, None));
    }

    /// Keep the grant used when sampling, including grant zero. Reading it
    /// later in the network task could bless an old frame after a handoff.
    pub fn send_granted_object_state(&self, object: u32, epoch: u32, state: PlayerState) {
        let _ = self.cmd.send(Cmd::Object(object, state, Some(epoch)));
    }

    /// Says bye and stops the client's threads (waits up to 1.5 s).
    pub fn close(mut self) {
        self.shut();
    }

    /// Leaves for a moment (the game reloads sixm): the server keeps our id
    /// for a while and a connection with the same key takes it back, without
    /// the others seeing us leave.
    pub fn close_for_now(mut self) {
        let _ = self.cmd.send(Cmd::Away);
        self.shut();
    }

    /// [`close`](Self::close) on a thread of its own, so the caller (the
    /// game's thread) does not wait out the farewell (up to 1.5 s on a bad
    /// link). The client is closed by the time [`wait_closing`] returns:
    /// call that before the code this runs (a mod DLL) goes away.
    pub fn close_in_background(self) {
        let mut closing = CLOSING.lock().unwrap_or_else(|e| e.into_inner());
        closing.retain(|h| !h.is_finished());
        // The client is moved in either way: if no thread can be made, the
        // spawn's closure (and so the client) is dropped here, which closes
        // it on this thread.
        let shut = move || self.close();
        if let Ok(h) = std::thread::Builder::new().name("larp-net-close".into()).spawn(shut) {
            closing.push(h);
        }
    }

    fn shut(&mut self) {
        if let Some(d)=&self.downloads { d.cancel(); }
        let _ = self.cmd.send(Cmd::Close);
        if let Some(rt) = self.runtime.take() {
            let until = Instant::now() + SHUT_DEADLINE;
            if !self.farewell.wait_over(until) {
                self.task.abort();
            }
            // Even if the last clients close concurrently, exactly one
            // owns shutdown. Never stop another client's workers.
            if let Some(rt) = Arc::into_inner(rt) {
                rt.shutdown_timeout(until.saturating_duration_since(Instant::now()));
            }
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.shut();
    }
}

fn grapple_datagram(bits: u32, id: u32, frame: &crate::grapple::Frame, renew: bool) -> Option<Vec<u8>> {
    if frame.actor != id || bits & crate::world::GRAPPLE == 0 {
        return None;
    }
    let mut bytes = frame.encode()?;
    if renew && bits & crate::world::GRAPPLE_RENEW != 0 && frame.pose.starts_with(b"SXR2") {
        bytes[0] = crate::grapple::RENEW_TAG;
    }
    Some(bytes)
}

/// The datagram for a frame of our voice. One taken with a Radio key held (`key`)
/// goes only where `bits`, what both sides offered, has that key's bit
/// ([`crate::world::RADIO_VOICE`], [`crate::world::RADIO2_VOICE`]): else it is
/// dropped, not sent as a plain frame, which would reach those near.
fn voice_datagram(
    bits: u32,
    seq: u32,
    frame: &[u8],
    key: Option<crate::proto::VoiceKey>,
) -> Option<Vec<u8>> {
    use crate::proto::VoiceKey::{Radio, Radio2};
    match key {
        None => Some(crate::proto::encode_voice(0, seq, frame)),
        Some(Radio) => (bits & crate::world::RADIO_VOICE != 0)
            .then(|| crate::proto::encode_voice_radio(0, seq, frame)),
        Some(Radio2) => (bits & crate::world::RADIO2_VOICE != 0)
            .then(|| crate::proto::encode_voice_radio2(0, seq, frame)),
    }
}

fn lock(v: &Arc<Mutex<View>>) -> std::sync::MutexGuard<'_, View> {
    v.lock().unwrap_or_else(|e| e.into_inner())
}

// Only the winner sends a Hello. Keep the public route's error if both
// fail. No LAN reply can preempt a verified handshake without its own pin.
async fn choose_route<T, E>(
    parallel: bool,
    local: impl std::future::Future<Output = Option<T>>,
    remote: impl std::future::Future<Output = Result<T, E>>,
) -> Result<(T, bool), E> {
    tokio::pin!(local, remote);
    if parallel {
        tokio::select! {
            here = &mut local => if let Some(c) = here { return Ok((c, true)); },
            result = &mut remote => return match result {
                Ok(c) => Ok((c, false)),
                Err(e) => local.await.map(|c| (c, true)).ok_or(e),
            },
        }
    } else if let Some(c) = local.await {
        return Ok((c, true));
    }
    remote.await.map(|c| (c, false))
}

#[tokio::test]
async fn verified_dial_does_not_wait_for_stale_lan_or_skip_local_only_policy() {
    let good = || async { Ok::<_, &str>(1) };
    let bad = || async { Err::<u8, _>("offline") };
    let silence = std::future::pending::<Option<u8>>();
    let result = tokio::time::timeout(Duration::from_secs(1), choose_route(true, silence, good())).await;
    assert_eq!(result.unwrap(), Ok((1, false)));
    assert_eq!(choose_route(true, async { None }, good()).await, Ok((1, false)));
    assert_eq!(choose_route(true, async { None }, bad()).await, Err("offline"));
    assert_eq!(choose_route(true, async { tokio::task::yield_now().await; Some(2) }, bad()).await, Ok((2, true)));
    let never = async { panic!("remote polled before local lookup") };
    assert_eq!(choose_route::<u8, ()>(false, async { Some(2) }, never).await, Ok((2, true)));
}

/// Connects to a server not in this home: at its address, and if it doesn't
/// answer soon, led there by an introducer (also while the first is still
/// trying: whichever gets in first). Also says whether it was led.
async fn reach(endpoint: &quinn::Endpoint, socket: &Arc<Shared>, to: Option<SocketAddr>, named: Option<String>, ways: &Ways, view: &Arc<Mutex<View>>) -> Result<(quinn::Connection, bool), Error> {
    let direct = async {
        let Some(to) = to else { return Err(None) };
        let connecting = endpoint.connect(to, "sixm").map_err(|e| Some(Error::Dial(e)))?;
        match tokio::time::timeout(Duration::from_secs(8), connecting).await {
            Ok(r) => r.map(|c| (c, false)).map_err(|e| Some(Error::Handshake(e))),
            Err(_) => Err(None),
        }
    };
    // The directory can locate a moved server (or the target of an invite)
    // before the introducer answers. Only the winning handshake gets Hello.
    let named = named.as_deref();
    let (tx, rx) = tokio::sync::oneshot::channel::<Vec<crate::list::Listed>>();
    let led = async move {
        let Some(named) = named else { return Err(None) };
        if to.is_some() && !ways.retry {
            tokio::time::sleep(Duration::from_millis(450)).await;
        }
        let first = crate::meet::introduced(socket, ways, named, Some(tx)).await;
        match first {
            Ok(route) => {
                lock(view).route_issue = Some(RouteIssue::Peer);
                let pin = route.fingerprint.clone();
                // Keep the original handshake alive. Once the host's knock
                // burst is over, a new registration may point at a new port.
                // Never go back to the shorter invite after learning its pin.
                let original = introduced_route(endpoint, route);
                let refresh = async {
                    tokio::time::sleep(Duration::from_millis(3100)).await;
                    refresh_invite(endpoint, socket, ways, &pin, to, view).await
                };
                tokio::pin!(original, refresh);
                tokio::select! {
                    r = &mut original => r,
                    r = &mut refresh => match r { Ok(c) => Ok(c), Err(_) => original.await },
                }
            }
            Err(e) => {
                let issue = match &e {
                    Error::Io(why) if why == "our own internet address could not be learnt" => RouteIssue::NoMapping,
                    Error::Io(why) if why.starts_with("that server isn't running") => RouteIssue::NoRegistration,
                    _ => RouteIssue::Service,
                };
                lock(view).route_issue = Some(issue);
                if issue != RouteIssue::NoRegistration {
                    return Err(Some(e));
                }
                // A host reconnects after 2 s plus up to 2.55 s jitter.
                // Unknown is also returned for a full notification queue.
                // Give that registration one chance to return during this dial.
                tokio::time::sleep(Duration::from_millis(4600)).await;
                match tokio::time::timeout(Duration::from_secs(8),
                    refresh_invite(endpoint, socket, ways, named, to, view)).await {
                    Ok(Err(None)) | Err(_) => Err(Some(e)),
                    Ok(result) => result,
                }
            }
        }
    };
    let listed = async move {
        let Some(named) = named else { return Err(None) };
        let Ok(rows) = rx.await else { return Err(None) };
        let Some((at, fp)) = crate::meet::listed_route(&rows, named, to, ways.test).await else {
            return Err(None);
        };
        pinned_route(endpoint, at, fp, false).await
    };
    tokio::pin!(direct, led, listed);
    let (mut no_direct, mut no_led, mut no_listed) = (None, None, None);
    loop {
        tokio::select! {
            r = &mut direct, if no_direct.is_none() => match r {
                Ok(c) => return Ok(c),
                Err(e) => no_direct = Some(e),
            },
            r = &mut led, if no_led.is_none() => match r {
                Ok(c) => return Ok(c),
                Err(e @ Some(Error::SocketSetup(_) | Error::Protocol(_))) => {
                    no_led = Some(e);
                    no_listed = Some(None);
                }
                Err(e) => no_led = Some(e),
            },
            r = &mut listed, if no_listed.is_none() => match r {
                Ok(c) => return Ok(c),
                Err(e) => no_listed = Some(e),
            },
            else => break,
        }
    }
    Err(route_failure(to, no_direct.flatten(), no_listed.flatten().or(no_led.flatten())))
}

/// One fresh lookup on the existing game socket. Keep directory and
/// introducer independent. Neither path sends a game Hello here.
async fn refresh_invite(
    endpoint: &quinn::Endpoint, socket: &Arc<Shared>, ways: &Ways,
    named: &str, direct: Option<SocketAddr>, view: &Arc<Mutex<View>>,
) -> Result<(quinn::Connection, bool), Option<Error>> {
    let mut fresh = ways.clone();
    fresh.retry = true;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let led = async {
        let route = crate::meet::introduced(socket, &fresh, named, Some(tx)).await.map_err(Some)?;
        lock(view).route_issue = Some(RouteIssue::Peer);
        introduced_route(endpoint, route).await
    };
    let listed = async {
        let rows = rx.await.map_err(|_| None)?;
        let (at, fp) = crate::meet::listed_route(&rows, named, direct, fresh.test).await.ok_or(None)?;
        pinned_route(endpoint, at, fp, false).await
    };
    tokio::pin!(led, listed);
    tokio::select! {
        r = &mut led => match r {
            Ok(c) => Ok(c),
            Err(e @ Some(Error::SocketSetup(_) | Error::Protocol(_))) => Err(e),
            Err(e) => listed.await.map_err(|other| other.or(e)),
        },
        r = &mut listed => match r { Ok(c) => Ok(c), Err(_) => led.await },
    }
}

/// Let the initial router knocks through before the first QUIC flight.
/// The previous 1.5 s wait lost late port changes and could discard a good
/// advertised route on a stray knock. Both paths must prove the same pin.
/// Only the winner can proceed to Hello, within the original dial budget.
pub(crate) async fn introduced_route(
    endpoint: &quinn::Endpoint, mut route: crate::meet::Introduction,
) -> Result<(quinn::Connection, bool), Option<Error>> {
    let start = tokio::time::Instant::now();
    // Sending before the peer has opened its mapping loses the first
    // flight. Wait at most for the first few knocks, never the entire burst.
    let first = tokio::time::timeout(Duration::from_millis(200), route.knock(false))
        .await.ok().flatten();
    let primary = pinned_route(endpoint, route.at, route.fingerprint.clone(), true);
    let alternate = async {
        // The peer sends a short burst of knocks spanning about 2.5 s.
        // Keep listening even if the original port immediately rejects us.
        let at = match first {
            Some(from) if from != route.at => from,
            _ => tokio::time::timeout_at(start + Duration::from_secs(3), route.knock(true))
                .await.ok().flatten().ok_or(None)?,
        };
        // A delayed knock from the last NAT mapping can arrive before the
        // real one. Accept at most one more distinct port, same IP and pin.
        let fingerprint = route.fingerprint.clone();
        let later = async {
            loop {
                let peer = tokio::time::timeout_at(start + Duration::from_secs(3), route.knock(true))
                    .await.ok().flatten().ok_or(None)?;
                if peer != at {
                    return pinned_route(endpoint, peer, fingerprint.clone(), true).await;
                }
            }
        };
        let race = async {
            let early = pinned_route(endpoint, at, fingerprint.clone(), true);
            tokio::pin!(early, later);
            tokio::select! {
                r = &mut early => match r { Ok(c) => Ok(c), Err(_) => later.await },
                r = &mut later => match r { Ok(c) => Ok(c), Err(_) => early.await },
            }
        };
        tokio::time::timeout_at(start + Duration::from_secs(8), race).await.unwrap_or(Err(None))
    };
    tokio::pin!(primary, alternate);
    tokio::select! {
        result = &mut primary => match result {
            Ok(c) => Ok(c),
            Err(e) => alternate.await.map_err(|_| e),
        },
        result = &mut alternate => match result {
            Ok(c) => Ok(c),
            Err(_) => primary.await,
        }
    }
}

async fn pinned_route(
    endpoint: &quinn::Endpoint, at: SocketAddr, fingerprint: String, introduced: bool,
) -> Result<(quinn::Connection, bool), Option<Error>> {
    let config = tls::client_config_pinned(Some(fingerprint)).map_err(Some)?;
    let connecting = endpoint.connect_with(config, at, "sixm").map_err(|e| Some(Error::Dial(e)))?;
    match tokio::time::timeout(Duration::from_secs(8), connecting).await {
        Ok(r) => r.map(|c| (c, introduced)).map_err(|e| Some(Error::Handshake(e))),
        Err(_) => Err(Some(Error::Io("the server didn't answer: timed out while connecting".into()))),
    }
}

fn route_failure(to: Option<SocketAddr>, direct: Option<Error>, led: Option<Error>) -> Error {
    // Only called after both routes fail. A local setup failure is terminal.
    let why = match (to, direct, led) {
        (_, _, Some(e @ Error::SocketSetup(_))) => return e,
        (_, Some(e), _) => return e,
        (None, None, Some(e)) => return e,
        _ => "the server didn't answer: it may be off, or a router isn't letting you through",
    };
    Error::Io(why.into())
}

#[test]
fn failed_direct_join_keeps_hard_introducer_error() {
    let to = Some("127.0.0.1:1".parse().unwrap());
    let failed = route_failure(to, Some(Error::Io("direct timeout".into())), Some(crate::socket::refused(std::io::Error::from_raw_os_error(10022))));
    assert!(matches!(failed, Error::SocketSetup(_)));
    assert!(failed.to_string().starts_with("This system's network refused NextM's socket:"));
    assert!(matches!(route_failure(to, Some(Error::Io("direct timeout".into())), Some(Error::Io("invite timeout".into()))), Error::Io(e) if e == "direct timeout"));
}

fn hello_gap(rtt: Duration) -> Duration {
    if rtt < Duration::from_millis(40) { Duration::ZERO }
    else { (rtt / 6).min(Duration::from_millis(25)) }
}

#[test]
fn hello_leaves_local_joins_alone_and_bounds_the_reordering_gap() {
    let gap = |ms| hello_gap(Duration::from_millis(ms));
    assert_eq!(gap(2), Duration::ZERO);
    assert_eq!(gap(60), Duration::from_millis(10));
    assert_eq!(gap(150), Duration::from_millis(25));
    assert_eq!(gap(1000), gap(150));
}

/// Echo ticks (a second each) between automatic pings of every player.
const AUTO_PING_EVERY: u32 = 3;

async fn run(
    (to, code, ways): (Option<SocketAddr>, Option<String>, Ways),
    name: String,
    identity: Identity,
    pin: Option<String>,
    offer: HelloOffer,
    mut cmd: mpsc::UnboundedReceiver<Cmd>,
    events: std::sync::mpsc::Sender<Event>,
    view: Arc<Mutex<View>>,
    farewell: Arc<Farewell>,
    downloads: Option<Arc<crate::streams::Downloads>>,
) -> Result<String, Error> {
    let bind: SocketAddr = if to.is_some_and(|t| t.is_ipv6()) { "[::]:0".parse().expect("address") } else { "0.0.0.0:0".parse().expect("address") };
    let socket = crate::socket::bind_game(bind, ways.test, ways.retry).await.map_err(crate::socket::refused)?;
    let mut endpoint = socket.endpoint(None).map_err(crate::socket::refused)?;
    // Which server: its certificate, its code, or only an address.
    let named = pin.clone().or(code);
    let what = named.clone().or(to.map(|t| t.to_string())).unwrap_or_default();
    endpoint.set_default_client_config(tls::client_config_pinned(pin)?);
    // A listing with a full pin can try its public address during LAN
    // discovery. A stale local advertisement must not consume the dial
    // budget. Bare addresses and invite codes keep local-first semantics.
    let parallel = to.is_some_and(|a| crate::ping::is_public(a.ip()))
        && named.as_ref().is_some_and(|n| n.len() == 64 && n.bytes().all(|b| b.is_ascii_hexdigit()));
    let local = async {
        if ways.test || to.is_some_and(|t| crate::nearby::is_private(t.ip())) {
            return None;
        }
        let rows = tokio::task::spawn_blocking(move || crate::nearby::ask(&what)).await.ok()?;
        let row = rows.into_iter().find(|r| crate::nearby::may_join(named.as_deref(), r))?;
        let at = row.join.parse().ok()?;
        let config = tls::client_config_pinned(Some(row.listing.fingerprint)).ok()?;
        let connecting = endpoint.connect_with(config, at, "sixm").ok()?;
        let c = tokio::time::timeout(Duration::from_secs(3), connecting).await.ok()?.ok()?;
        Some((c, false))
    };
    let remote = async {
        if named.is_none() { lock(&view).route_issue = Some(RouteIssue::DirectOnly); }
        reach(&endpoint, &socket, to, named.clone(), &ways, &view).await
    };
    let ((conn, led), near) = choose_route(parallel, local, remote).await?;
    if near {
        let _ = events.send(Event::Near);
    } else if led {
        let _ = events.send(Event::Led);
    }
    let directory_route = !near && !led && Some(conn.remote_address()) != to;
    let to = conn.remote_address();
    {
        let mut v = lock(&view);
        v.server = tls::peer_fingerprint(&conn);
        v.verified_route = v.server.as_ref().map(|_| to);
        v.directory_route = directory_route && v.server.is_some();
        v.route_issue = None;
    }
    // After the client gets its keys, its final handshake flight can
    // still be in transit. A reordered Hello would wait for a PTO.
    let gap = hello_gap(conn.rtt());
    if !gap.is_zero() { tokio::time::sleep(gap).await; }
    let (mut send, mut recv) = conn.open_bi().await.map_err(|e| Error::Io(e.to_string()))?;
    // What we left out of the offer stays off whatever the reply says.
    let streams = crate::world::STREAM_FILES | crate::world::STREAM_SOUNDS;
    let offered_mod_v1 = offer
        .mod_v1
        .map(|bits| if downloads.is_some() { bits } else { bits & !streams })
        .filter(|&bits| bits != 0);
    let brief = offered_mod_v1
        .is_some_and(|bits| bits & crate::world::COMPACT_STATE != 0)
        .then_some(true);
    write_msg(
        &mut send,
        &ClientMsg::Hello {
            name,
            key: identity.public_hex(),
            version: VERSION,
            build: offer.build,
            outfits: offer.outfits,
            street: offer.street.then_some(true),
            things: offer.things.then_some(true),
            mod_v1: offered_mod_v1,
            fluxer: None,
            client: crate::CLIENT.get().cloned(),
            area_maps: offer.area_maps.then_some(true),
            shared_pictures: offer.shared_pictures.then_some(true),
            model_levels: offer.model_levels.then_some(true),
            made_looks: offer.made_looks.then_some(true),
            uncapped_content: offer.uncapped.then_some(true),
            // Read here, not by the game: every game that takes map parts reads them packed.
            packed_files: offer.area_maps.then_some(true),
            compact_parts: (offer.area_maps && offer.compact_parts).then_some(true),
            // Read here, not by the game, by every game that takes compact states.
            packed_welcome: Some(true),
            short_states: brief,
            state_groups: brief,
            axis_poses: offered_mod_v1
                .is_some_and(|bits| bits & crate::world::COMPACT_POSE != 0)
                .then_some(true),
            independent_states: brief,
        },
    )
    .await?;
    let (nonce, required, catalogue) = match read_msg::<ServerMsg>(&mut recv).await? {
        Some(ServerMsg::Challenge { nonce, fluxer_required, catalogue }) => (nonce, fluxer_required, catalogue),
        Some(ServerMsg::Refused { reason }) => {
            let _ = events.send(Event::Refused(reason.clone()));
            return Ok(format!("refused: {reason}"));
        }
        other => return Err(Error::Protocol(format!("expected a challenge, got {other:?}"))),
    };
    if nonce.len() != 64 || !nonce.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::Protocol("expected a 32-byte challenge".into()));
    }
    let nonce: [u8; 32] = tls::unhex(&nonce).and_then(|n| n.try_into().ok())
        .ok_or_else(|| Error::Protocol("bad challenge".into()))?;
    let message = crate::identity::join_message(&conn, &nonce)?;
    let pass = if offer.share { crate::fluxer::for_proof(true, required, &identity.public_hex()) } else { None };
    write_msg(&mut send, &ClientMsg::Proof {
        signature: identity.sign_hex(&nonce),
        connection_signature: Some(identity.sign_hex(&message)),
        fluxer: pass.clone(),
    }).await?;
    lock(&view).proof_sent = true;
    // Only a server that was offered the bit sends a catalogue, and only if it has files.
    let _files = match (downloads, catalogue) {
        (Some(d), Some(json)) => d.negotiate(&conn, &mut send, json).await?,
        _ => None,
    };
    let (id, players, shove) = match crate::proto::read_welcome(&mut recv).await? {
        Some(ServerMsg::Welcome { id, players, world, objects, resources, street_session, vehicle_looks, mod_v1, things, same_build, console, discord }) => {
            let mut v = lock(&view);
            v.record_world(world, Instant::now());
            v.same_build = same_build;
            v.console = console;
            v.discord = discord;
            v.things_enabled = offer.things && things == Some(true);
            v.street_session = street_session.filter(|_| offer.street);
            v.mod_bits = crate::world::accepted(
                mod_v1.map(|bits| bits & offered_mod_v1.unwrap_or(0)),
            )
            .unwrap_or(0);
            let shove = v.mod_bits & crate::world::SHOVE != 0;
            v.vehicle_looks = vehicle_looks.unwrap_or(false);
            v.objects = objects.iter().map(|o| (o.id, o.clone())).collect();
            v.object_poses.clear();
            v.pose_windows.retain(|(npc,_),_| !*npc);
            v.player_radios.clear();
            v.object_radios.clear();
            drop(v);
            let _ = events.send(Event::World(world));
            for o in objects {
                let _ = events.send(Event::Object(o));
            }
            let _ = events.send(Event::Resources(resources));
            (id, players, shove)
        }
        Some(ServerMsg::Refused { reason }) => {
            if let Some(pass) = pass.as_ref().filter(|_| reason.starts_with("Fluxer sign-in required:")) {
                crate::fluxer::rejected(pass);
            }
            let _ = events.send(Event::Refused(reason.clone()));
            return Ok(format!("refused: {reason}"));
        }
        other => return Err(Error::Protocol(format!("expected a welcome, got {other:?}"))),
    };
    {
        let mut v = lock(&view);
        v.status = format!("connected to {to} as #{id}");
        v.id = Some(id);
        v.players = players.iter().map(|p| (p.id, p.clone())).collect();
    }
    let _ = events.send(Event::Connected { id, players: players.len() });

    let features = lock(&view).mod_bits;
    let compact_poses = features & crate::world::COMPACT_POSE != 0;
    let mut packed_poses = None;
    let grapple = features & crate::world::GRAPPLE != 0;
    let compact_states = features & crate::world::COMPACT_STATE != 0;
    let wanted_enabled = features & crate::world::WANTED != 0;
    // Asked once: the server's round trips, and whether to hold back what it
    // would drop. An older server passes both to its scripts and never answers.
    for name in [crate::world::RTTS_READY, crate::world::IDLE_READY] {
        write_msg(
            &mut send,
            &ClientMsg::Event {
                name: name.into(),
                args: Vec::new(),
            },
        )
        .await?;
    }
    // Some once the server said it holds back still players' updates.
    let mut uplink: Option<crate::idle::Uplink> = None;
    let mut group = crate::compact_state::GroupReader::default();
    // A table of round trips came: nobody is pinged on our own.
    let mut tabled = false;
    let out = Outbox::new(conn.clone(), Duration::ZERO);
    let start = Instant::now();
    let mut pings: HashMap<u64, (u32, Instant)> = HashMap::new();
    let mut next_nonce = 1u64;
    let mut ticks = 0u32;
    let mut echo = tokio::time::interval(Duration::from_secs(1));
    let mut incoming = crate::proto::reader::<ServerMsg>(recv);
    // A cancelled client may leave other clients on this runtime. Wake
    // the stream readers and outbox even when normal shutdown timed out.
    struct Close(quinn::Connection);
    impl Drop for Close {
        fn drop(&mut self) {
            if self.0.close_reason().is_none() {
                self.0.close(0u32.into(), b"bye");
            }
        }
    }
    let _close = Close(conn.clone());
    // Big resources come on streams of their own. Ends with the connection.
    let (big, told) = (conn.clone(), events.clone());
    tokio::spawn(async move {
        while let Ok(mut recv) = big.accept_uni().await {
            if let Ok(Some(bundle)) = crate::proto::read_bundle(&mut recv).await {
                let _ = told.send(Event::Bundle(bundle));
            }
        }
    });
    let outcome = async {
    let why = loop {
        tokio::select! {
            _ = farewell.asked.notified() => {
                let sent = write_msg(&mut send, &ClientMsg::Bye { code: farewell.code() }).await.is_ok();
                let _ = send.finish();
                if sent && send.stopped().await.is_ok() {
                    farewell.said.store(true, std::sync::atomic::Ordering::Release);
                }
                break "the game is ending".to_owned();
            }
            c = cmd.recv() => match c {
                Some(Cmd::Ping(to)) => {
                    let nonce = next_nonce;
                    next_nonce += 1;
                    pings.insert(nonce, (to, Instant::now()));
                    write_msg(&mut send, &ClientMsg::Ping { to, nonce }).await?;
                }
                Some(Cmd::PackedPoses) => {
                    if compact_poses {
                        write_msg(&mut send, &ClientMsg::Event {
                            name: crate::world::PACKED_POSE_READY.into(), args: Vec::new(),
                        }).await?;
                        packed_poses = Some(crate::packed_pose::Templates::default());
                    }
                }
                Some(Cmd::State(s)) => {
                    if let Some(up) = &mut uplink {
                        // As the server judges it: sanitized, the phone only where agreed.
                        let mut judged = s;
                        if features & crate::world::PHONE_HELD == 0 {
                            judged.phone = None;
                        }
                        if judged.sanitize().is_ok() && !up.state(&judged, Instant::now()) {
                            if let Some(n) = &mut lock(&view).held_back { *n += 1; }
                            continue;
                        }
                    }
                    out.send(Kind::State(Thing::Player(0), said(&s)), Datagram::State { from: 0, state: s }.encode().into());
                }
                Some(Cmd::Voice(seq, frame, key)) => {
                    // A frame taken with a Radio key held goes only where both sides have said they
                    // take it so; sent plain it would reach those near, which the key is not for.
                    let bits = if key.is_some() { lock(&view).mod_bits } else { 0 };
                    if let Some(packet) = voice_datagram(bits, seq, &frame, key) {
                        let _ = conn.send_datagram(packet.into());
                    }
                }
                Some(Cmd::Pose(seq, pose)) => {
                    let datagram = crate::proto::encode_pose(0, seq, &pose);
                    if let Some(up) = &mut uplink && !up.pose(&datagram, Instant::now()) {
                        if let Some(n) = &mut lock(&view).held_back { *n += 1; }
                        continue;
                    }
                    out.send(Kind::Pose(Thing::Player(0)), datagram.into());
                }
                Some(Cmd::Grapple(frame, renew)) => {
                    if let Some(bytes) = grapple_datagram(features, id, &frame, renew) {
                        let _ = conn.send_datagram(bytes.into());
                    }
                }
                Some(Cmd::ObjectPose(id, seq, pose)) => {
                    out.send(Kind::Pose(Thing::Object(id)), crate::proto::encode_object_pose(id, seq, &pose).into());
                }
                Some(Cmd::Radio(target, seq, radio)) => {
                    let _ = conn.send_datagram(crate::proto::encode_radio(target, seq, radio).into());
                }
                Some(Cmd::ThingAt(m)) => {
                    let mut b = b"TH1:".to_vec();
                    if serde_json::to_writer(&mut b, &m).is_ok() { let _ = conn.send_datagram(b.into()); }
                }
                Some(Cmd::WantedChanged(level)) => {
                    if wanted_enabled {
                        write_msg(&mut send, &ClientMsg::WantedChanged { level }).await?;
                    }
                }
                Some(Cmd::Busted(pos, wanted)) => {
                    if wanted_enabled && pos.iter().all(|v| v.is_finite()) {
                        write_msg(&mut send, &ClientMsg::Busted { pos, wanted }).await?;
                    }
                }
                Some(Cmd::PedKilled { model, weapon, pos, is_law }) => {
                    if wanted_enabled && pos.iter().all(|v| v.is_finite()) {
                        let msg = ClientMsg::PedKilled { model, weapon, pos, is_law };
                        write_msg(&mut send, &msg).await?;
                    }
                }
                Some(Cmd::Msg(ClientMsg::ShovePose { .. })) if !shove => continue,
                Some(Cmd::Msg(ClientMsg::Impact { impact })) if impact.player_push() && !shove => continue,
                Some(Cmd::Msg(m)) => {
                    if !matches!(
                        m,
                        ClientMsg::WantedChanged { .. }
                            | ClientMsg::Busted { .. }
                            | ClientMsg::PedKilled { .. }
                    ) || wanted_enabled
                    {
                        write_or_skip(&mut send, &m).await?;
                    }
                }
                Some(Cmd::Object(id, s, epoch)) => {
                    let bytes = match epoch {
                        Some(grant) => Datagram::relay_object(id, s, grant),
                        None => Datagram::Object { id, state: s }.encode(),
                    };
                    out.send(Kind::State(Thing::Object(id), said(&s)), bytes.into());
                }
                Some(Cmd::Away) => {
                    let _ = write_msg(&mut send, &ClientMsg::Away).await;
                    let _ = send.finish();
                    // Closing the connection at once drops what is still unsent.
                    let _ = tokio::time::timeout(Duration::from_secs(1), send.stopped()).await;
                    break "away".to_owned();
                }
                Some(Cmd::Close) | None => {
                    let _ = write_msg(&mut send, &ClientMsg::Bye { code: None }).await;
                    let _ = send.finish();
                    // Closing the connection at once drops what is still unsent.
                    let _ = tokio::time::timeout(Duration::from_secs(1), send.stopped()).await;
                    break "closed".to_owned();
                }
            },
            msg = incoming.recv() => match msg.unwrap_or(Ok(None))? {
                Some(ServerMsg::ModPage { page }) => {
                    let mut v=lock(&view);
                    let bits=v.mod_bits;
                    if bits & crate::world::MAP != 0 { v.map_snapshot.accept(bits,page); }
                }
                Some(ServerMsg::Joined { player }) => {
                    {
                        // A player who came back over a connection not yet
                        // timed out keeps their id with no `Left`, and counts
                        // from zero again: what we kept would refuse it all.
                        let mut v = lock(&view);
                        v.clear_peer_samples(player.id);
                        v.players.insert(player.id, player.clone());
                    }
                    let _ = events.send(Event::Joined(player));
                }
                Some(ServerMsg::Left { id }) => {
                    let mut v = lock(&view);
                    if v.population_source == Some(id) {
                        v.population_source = None;
                        v.population_adjacent.clear();
                    }
                    v.population_adjacent.retain(|other| *other != id);
                    v.remember_departure(id);
                    v.clear_peer_samples(id);
                    drop(v);
                    let _ = events.send(Event::Left(id));
                }
                Some(ServerMsg::Ping { from, nonce }) => {
                    write_msg(&mut send, &ClientMsg::Pong { to: from, nonce }).await?;
                    let _ = events.send(Event::PingedBy(from));
                }
                Some(ServerMsg::Rtts { us }) => {
                    tabled = true;
                    lock(&view).heard_rtts(&us);
                }
                Some(ServerMsg::IdleSeen { pose, seq }) => {
                    if let Some(up) = &mut uplink {
                        up.seen(pose, seq);
                    }
                }
                Some(ServerMsg::Idle { on }) => {
                    uplink = on.then(crate::idle::Uplink::default);
                    lock(&view).held_back = on.then_some(0);
                }
                Some(ServerMsg::Pong { from, nonce }) => {
                    if let Some((to, at)) = pings.remove(&nonce) && to == from {
                        let rtt = at.elapsed();
                        lock(&view).heard_pong(from, rtt);
                        let _ = events.send(Event::Pong { from, rtt });
                    }
                }
                // The server's own answer: whether it takes our blasts. Scripts never hear it.
                Some(ServerMsg::Event { name, args }) if name == crate::blast::EVENT => {
                    let mut v = lock(&view);
                    v.blasts = Some(args.first().and_then(serde_json::Value::as_bool).unwrap_or(false));
                    v.script_blasts = args.get(1).and_then(serde_json::Value::as_bool);
                    v.blast_answers = v.blast_answers.saturating_add(1);
                }
                // The server's own answer: driven street cars are shared.
                Some(ServerMsg::Event { name, args }) if name == crate::world::TRAFFIC_READY && args.is_empty() => {
                    lock(&view).traffic = true;
                }
                // The server's own answer: it takes our way into and out of cars.
                Some(ServerMsg::Event { name, args }) if name == crate::boarding::READY && args.is_empty() => {
                    lock(&view).boarding = true;
                }
                // The server's own answer: whether it passes on drive-bys. Scripts never hear it.
                Some(ServerMsg::Event { name, args }) if name == crate::drive_by::EVENT => {
                    lock(&view).drive_by = Some(args.first().and_then(serde_json::Value::as_bool).unwrap_or(false));
                }
                Some(ServerMsg::Event { name, args }) => { let _ = events.send(Event::Script { name, args }); }
                Some(ServerMsg::Explosion { from, blast }) => { let _ = events.send(Event::Explosion { from, blast }); }
                Some(ServerMsg::Notice { text }) => { let _ = events.send(Event::Notice(text)); }
                Some(ServerMsg::Started { resource }) => { let _ = events.send(Event::Started(resource)); }
                Some(ServerMsg::Stopped { name }) => { let _ = events.send(Event::Stopped(name)); }
                Some(ServerMsg::Bundle { bundle }) => { let _ = events.send(Event::Bundle(bundle)); }
                Some(ServerMsg::Thing { item }) => {
                    let mut v=lock(&view);
                    if v.things_enabled && item.id!=0 && item.rev!=0 && item.prop.bounded()
                        && (v.things.len()<168 || v.things.contains_key(&item.id))
                        && v.things.get(&item.id).is_none_or(|old|old.rev<item.rev) {
                        v.things.insert(item.id,item);
                    }
                }
                Some(ServerMsg::ThingGone { id,rev }) => {
                    let mut v=lock(&view);
                    if v.things.get(&id).is_some_and(|old|old.rev<=rev) { v.things.remove(&id); }
                }
                Some(ServerMsg::World { world }) => {
                    lock(&view).record_world(world, Instant::now());
                    let _ = events.send(Event::World(world));
                }
                Some(ServerMsg::ShovePose { from, contact, seq }) => {
                    let mut v=lock(&view);
                    if shove && v.players.contains_key(&from) { v.shove_poses.insert(from,(contact,seq)); }
                }
                Some(ServerMsg::Impact { impact, .. }) if impact.player_push() && !shove => continue,
                Some(ServerMsg::Impact { from, impact }) => { let _ = events.send(Event::Impact { from, impact }); }
                Some(ServerMsg::Wanted { object, from, level }) => {
                    let mut v = lock(&view);
                    if v.mod_bits & crate::world::SHARED_WANTED != 0 && (1..=6).contains(&level)
                        && v.id != Some(from) && v.players.contains_key(&from) && v.objects.contains_key(&object) {
                        v.shared_wanted = Some((object, from, level, Instant::now()));
                    }
                }
                Some(ServerMsg::Look { from, items, variants }) => {
                    let mut v = lock(&view);
                    if let Some(variants) = variants.and_then(|x| x.checked(&items)) {
                        v.look_variants.insert(from, variants);
                    } else {
                        v.look_variants.remove(&from);
                    }
                    v.looks.insert(from, items);
                    v.look_received.insert(from, Instant::now());
                }
                Some(ServerMsg::Carried { from, weapons }) => {
                    let mut v = lock(&view);
                    if v.mod_bits & crate::world::CARRIED_WEAPONS != 0 {
                        v.carried.insert(from, crate::proto::carried_list(weapons));
                    }
                }
                Some(ServerMsg::Gesture { from, token, notice }) => {
                    let v = lock(&view);
                    if v.mod_bits & crate::world::GESTURES != 0 && v.players.contains_key(&from)
                        && (!matches!(notice, crate::proto::GestureNotice::Prepare(_)) || v.mod_bits & crate::world::GESTURE_READY != 0)
                    {
                        let _ = events.send(Event::Gesture { from, token, notice, received: Instant::now() });
                    }
                }
                Some(ServerMsg::Melee { from, target }) => { let _ = events.send(Event::Melee { from, target }); }
                Some(ServerMsg::Died { id, killer, weapon }) => { let _ = events.send(Event::Died { id, killer, weapon }); }
                Some(ServerMsg::Respawned { id }) => { let _ = events.send(Event::Respawned(id)); }
                Some(ServerMsg::StreetDenied{request}) => {lock(&view).street_denied=Some(request);}
                Some(ServerMsg::PatrolReturn { officer, car }) => lock(&view).patrol_return(officer, car),
                Some(ServerMsg::PatrolParked { officer, car }) => lock(&view).patrol_parked(officer, car),
                Some(ServerMsg::Object { mut object }) => {
                    let mut v=lock(&view);
                    let old=v.objects.get(&object.id).map(|o|(o.owner,o.tag));
                    v.heard_object_owner(object.id, object.owner, object.owner_epoch);
                    // The old owner's lights are not the new owner's.
                    if old.is_some_and(|(owner, _)| owner != object.owner) {
                        v.owner_changed(object.id, Instant::now());
                    }
                    // Driven off or just left by its driver: where it stood before counts no more.
                    if v.objects.get(&object.id).is_some_and(|o| o.is_traffic() != object.is_traffic()) {
                        v.object_states.remove(&object.id);
                        v.object_history.remove(&object.id);
                    }
                    object.tag=ped_tag::observed_tag(object.kind==ObjectKind::Ped,old,object.owner,object.tag);
                    v.objects.insert(object.id,object.clone());
                    drop(v);
                    let _ = events.send(Event::Object(object));
                }
                Some(ServerMsg::Removed { object }) => {
                    let mut v = lock(&view);
                    v.forget_patrol(object);
                    v.objects.remove(&object);
                    v.object_states.remove(&object);
                    v.object_poses.remove(&object);
                    v.pose_windows.remove(&(true,object));
                    v.object_radios.remove(&object);
                    v.object_history.remove(&object);
                    v.pending_npc_history.remove(&object);
                    v.object_handoff.remove(&object);
                    v.object_lights_unconfirmed.remove(&object);
                    drop(v);
                    let _ = events.send(Event::Removed(object));
                }
                Some(ServerMsg::Population { leader, followers, source, adjacent }) => {
                    let mut v = lock(&view);
                    (v.population_leader, v.population_followers) = (leader, followers);
                    v.population_source = source.filter(|&owner| {
                        v.mod_bits & crate::world::LOCAL_POPULATION != 0
                            && (v.id == Some(owner) || v.players.contains_key(&owner))
                    });
                    v.population_adjacent = if v.population_source.is_some() {
                        adjacent.into_iter().filter(|id| v.players.contains_key(id)).collect()
                    } else { Vec::new() };
                }
                Some(ServerMsg::WantedSet { level }) => {
                    if wanted_enabled {
                        let level = level.min(crate::proto::MAX_WANTED_LEVEL);
                        let _ = events.send(Event::WantedSet(level));
                    }
                }
                Some(ServerMsg::WantedClear) => {
                    if wanted_enabled {
                        let _ = events.send(Event::WantedClear);
                    }
                }
                Some(other) => break format!("out of turn: {other:?}"),
                None => break "the server closed the stream".to_owned(),
            },
            d = conn.read_datagram() => match {
                #[cfg(test)]
                if let Ok(b) = &d { crate::server::crowd_meter::note(Some(id), b); }
                d
            } {
                Ok(bytes) if compact_states && brief == Some(true) && bytes.first() == Some(&crate::compact_state::GROUP) => {
                    if let Some(frames) = group.read(&bytes) {
                        // All samples arrived in one datagram.
                        let now = Instant::now();
                        let mut v = lock(&view);
                        for &(from, state) in frames {
                            v.heard_motion_at(from, state, false, now);
                        }
                    }
                }
                Ok(bytes) if crate::proto::decode_voice_heard(&bytes).is_some() => {
                    if let Some((from, seq, frame, effect)) = crate::proto::decode_voice_heard(&bytes) {
                        lock(&view).heard_voice(from, seq, frame, effect);
                    }
                }
                Ok(bytes) if grapple && bytes.first() == Some(&crate::grapple::TAG) => {
                    if let Some(frame) = crate::grapple::Frame::decode(&bytes) && frame.target == id {
                        let mut v = lock(&view);
                        if v.players.contains_key(&frame.actor) {
                            v.held.receive(frame, Instant::now());
                        }
                    }
                }
                Ok(bytes) if packed_poses.is_some() && matches!(bytes.first(),
                    Some(&crate::packed_pose::TAG | &crate::packed_pose::OFFER | &crate::packed_pose::TEMPLATE | &crate::packed_pose::AXES)) => {
                    if let Some(((from, seq, pose), ack)) = packed_poses.as_mut()
                        .and_then(|table| crate::packed_pose::decode(&bytes, table))
                    {
                        lock(&view).received_pose(from, seq, &pose, bytes[0]);
                        if let Some(id) = ack {
                            write_msg(&mut send, &ClientMsg::PoseTemplateReady { id }).await?;
                        }
                    } else {
                        #[cfg(test)]
                        crate::server::crowd_meter::decode_failed();
                    }
                }
                Ok(bytes) if compact_poses && bytes.first() == Some(&crate::compact_pose::TAG) => {
                    if let Some((from, seq, pose)) = crate::compact_pose::unpack(&bytes) {
                        lock(&view).received_pose(from, seq, &pose, bytes[0]);
                    }
                }
                Ok(bytes) if crate::proto::decode_pose(&bytes).is_some() => {
                    if let Some((from, seq, pose)) = crate::proto::decode_pose(&bytes) {
                        lock(&view).received_pose(from, seq, pose, bytes[0]);
                    }
                }
                Ok(bytes) if crate::proto::decode_object_pose(&bytes).is_some() => {
                    if let Some((id, seq, pose)) = crate::proto::decode_object_pose(&bytes) {
                        let mut v = lock(&view);
                        // A datagram can arrive before registration or after removal.
                        let known = v.objects.get(&id).is_some_and(|o| o.kind == ObjectKind::Ped);
                        let newer = v.object_poses.get(&id).is_none_or(|p| in_order(p.0, seq, p.2));
                        if known && newer {
                            v.save_pose(true,id,seq,pose.into());
                        }
                    }
                }
                Ok(bytes) if crate::proto::decode_radio(&bytes).is_some() => {
                    if let Some((target, seq, radio)) = crate::proto::decode_radio(&bytes) {
                        lock(&view).heard_radio(target, seq, radio, crate::proto::radio_owner(&bytes));
                    }
                }
                Ok(bytes) if crate::proto::decode_station_audio(&bytes).is_some() => {
                    if let Some((seq, opus)) = crate::proto::decode_station_audio(&bytes) {
                        lock(&view).heard_station(seq, opus);
                    }
                }
                Ok(bytes) if bytes.starts_with(b"TH1:") => {
                    if let Ok(m) = serde_json::from_slice(&bytes[4..]) { lock(&view).thing_moved(&m); }
                }
                Ok(bytes) if bytes.first() == Some(&crate::net_clock::TAG) => {
                    // The echo answered with the server's clock: a round trip, as an echo is.
                    if let Some((sent, server)) = crate::net_clock::decode(&bytes) {
                        let now = start.elapsed().as_micros() as u64;
                        let mut v = lock(&view);
                        v.server_rtt = Some(Duration::from_micros(now.saturating_sub(sent)));
                        v.net_clock.heard(start, sent, now, server);
                    }
                }
                Ok(bytes) => match {
                    let legacy = if compact_states { crate::compact_state::read_any(&bytes) } else { None };
                    Datagram::decode_relay(legacy.as_deref().unwrap_or(&bytes))
                } {
                    Some((Datagram::State { from, state }, _)) => lock(&view).heard_motion(from, state, false),
                    Some((Datagram::Object { id, state }, epoch)) => lock(&view).heard_object_motion(id, state, epoch),
                    Some((Datagram::Echo { sent_micros, .. }, _)) => {
                        let now = start.elapsed().as_micros() as u64;
                        lock(&view).server_rtt = Some(Duration::from_micros(now.saturating_sub(sent_micros)));
                    }
                    None => {}
                },
                Err(e) => break e.to_string(),
            },
            _ = echo.tick() => {
                let d = Datagram::Echo { nonce: crate::net_clock::ASK, sent_micros: start.elapsed().as_micros() as u64 };
                let _ = conn.send_datagram(d.encode().into());
                pings.retain(|_, (_, at)| at.elapsed() < Duration::from_secs(30));
                // Every player is pinged every few seconds, so the list
                // always has a round trip for each (`ping` asks at once).
                // A server that sends its table of round trips has them all.
                ticks += 1;
                if ticks % AUTO_PING_EVERY == 0 && !tabled {
                    let ids: Vec<u32> = lock(&view).players.keys().copied().collect();
                    for to in ids {
                        let nonce = next_nonce;
                        next_nonce += 1;
                        pings.insert(nonce, (to, Instant::now()));
                        write_msg(&mut send, &ClientMsg::Ping { to, nonce }).await?;
                    }
                }
            }
        }
    };
    Ok::<_, Error>(why)
    }.await;
    // A reliable stream error can race the application's QUIC close.
    if let Some(why) = server_close(conn.close_reason(), outcome.is_err()) {
        return Ok(why);
    }
    let why = match outcome {
        Ok(why) => why,
        Err(e) => {
            // Close before going: a connection left open on a runtime that
            // stops never says so, and the server waits out its 15 s idle
            // time and shows the player as timed out.
            conn.close(LINK_ERROR.into(), b"link error");
            let _ = tokio::time::timeout(Duration::from_secs(1), endpoint.wait_idle()).await;
            return Err(e);
        }
    };
    conn.close(0u32.into(), b"bye");
    // Long enough to send the close; draining it all (three probe timeouts,
    // most of a second on a slow link) would hold up `close` on the game's thread.
    let _ = tokio::time::timeout(Duration::from_millis(100), endpoint.wait_idle()).await;
    Ok(why)
}

/// The close code of a game that ended its session on an error of its own.
const LINK_ERROR: u32 = 0x4C4E_4B45;

/// Writes `msg`, or leaves it out when it is too large for one message
/// ([`crate::proto::checked_body`] logs it before a byte is written, so the
/// stream stays whole). A script's oversized event is its own loss: it must
/// not end the player's session.
async fn write_or_skip(send: &mut quinn::SendStream, msg: &ClientMsg) -> Result<(), Error> {
    match write_msg(send, msg).await {
        Err(Error::Protocol(_)) => Ok(()),
        result => result,
    }
}

fn is_player_driver(state: &PlayerState) -> bool {
    let driving = crate::proto::flags::IN_VEHICLE | crate::proto::flags::DRIVER;
    state.vehicle != 0 && state.seat == -1 && state.flags & driving == driving
}

/// Whether `seq` comes after `last` (taken at `at`), counting round the
/// wrap. A sender that started counting again (a reload, a restart) sends
/// numbers that look old: once nothing newer has come for a second, its
/// next one is taken, or its puppet froze until it caught up (2026-12-12).
fn in_order(last: u32, seq: u32, at: Instant) -> bool {
    seq.wrapping_sub(last).wrapping_sub(1) < u32::MAX / 2 || at.elapsed() >= RESTARTED_AFTER
}
const RESTARTED_AFTER: Duration = Duration::from_secs(1);
/// After a handoff, how long object samples' lights are taken as the old owner's.
pub const HANDOFF_LIGHTS_QUIET: Duration = Duration::from_millis(500);

#[cfg(test)]
mod order_tests {
    use super::*;

    #[test]
    fn first_valid_npc_motion_after_a_handoff_starts_a_new_history() {
        let mut v = View::default();
        let id = 8;
        let ped: NetObject = serde_json::from_str(
            r#"{"id":8,"owner":2,"kind":"ped","model":77,"pos":[0,0,0],"heading":0}"#,
        )
        .unwrap();
        v.objects.insert(id, ped);
        let t = Instant::now();
        let sample = |seq, time| PlayerState {
            seq,
            time,
            ..Default::default()
        };
        v.heard_motion_at(id, sample(10, 1000), true, t);
        v.heard_motion_at(id, sample(11, 1050), true, t + Duration::from_millis(50));
        v.owner_changed(id, t + Duration::from_millis(60));

        // Keep the last position while waiting. Reordered and invalid
        // packets must not consume the handoff, nor should another object's.
        v.heard_motion_at(id, sample(10, 1000), true, t + Duration::from_millis(80));
        let mut bad = sample(12, 1600);
        bad.pos[0] = f32::NAN;
        v.heard_motion_at(id, bad, true, t + Duration::from_millis(100));
        v.owner_changed(id + 1, t + Duration::from_millis(650));
        assert_eq!(v.object_history[&id].len(), 2);
        assert_eq!(v.object_states[&id].0.seq, 11);

        // The new owner's clock runs only 500 ms ahead. Timestamps alone
        // look like one continuous stream, even after a quiet interval.
        v.heard_motion_at(id, sample(12, 2200), true, t + Duration::from_millis(700));
        v.heard_motion_at(id, sample(13, 2250), true, t + Duration::from_millis(750));
        let times: Vec<_> = v.object_history[&id].iter().map(|(s, _)| s.time).collect();
        assert_eq!(times, [2200, 2250]);
    }

    #[test]
    fn a_player_who_is_down_is_seen_as_dead_until_up() {
        use crate::proto::flags;
        let mut v = View::default();
        let id = 7;
        v.players.insert(id, PlayerInfo { id, name: "Peer".into(), key: String::new(), fluxer: None });
        let up = PlayerState { seq: 1, health: 150, flags: flags::WALKING, ..Default::default() };
        v.heard_motion(id, up, false);
        assert_eq!(v.states[&id].0.flags & flags::DEAD, 0);
        // Revived in place by their game, but still down: the copy stays dead.
        v.heard_motion(id, PlayerState { seq: 2, down: true, ..up }, false);
        let (seen, _) = v.states[&id];
        assert_eq!(seen.flags, flags::WALKING | flags::DEAD);
        assert!(seen.down && seen.health == 150, "the rest is as sent");
        assert_eq!(v.history[&id].back().unwrap().0.flags & flags::DEAD, flags::DEAD);
        // Put in a car while down: the copy sits in it, not dead.
        let seated = PlayerState { seq: 3, down: true, flags: flags::IN_VEHICLE, vehicle: 9, ..up };
        v.heard_motion(id, seated, false);
        assert_eq!(v.states[&id].0.flags, flags::IN_VEHICLE);
        assert!(v.states[&id].0.down);
        // Up again: as a respawn.
        v.heard_motion(id, PlayerState { seq: 4, ..up }, false);
        assert_eq!(v.states[&id].0.flags & flags::DEAD, 0);
        // A shared object's state is never read as down.
        let object = NetObject { auto_place: false, id, owner: 2, kind: ObjectKind::Ped, model: 3, pos: [0.; 3], heading: 0.,
            tag: 0, parked_source: None, street: None, paint_epoch: None, paint: None, owner_epoch: 0, preset: None, looks: None };
        v.objects.insert(id, object);
        v.heard_motion(id, PlayerState { seq: 5, down: true, ..up }, true);
        assert_eq!(v.object_states[&id].0.flags & flags::DEAD, 0);
    }

    #[test]
    fn membership_bounds_samples_and_a_rejoin_resets_pose_order() {
        let mut v = View::default();
        let id = 7;
        let high = PlayerState { seq: 90, ..Default::default() };
        v.heard_pose(id, 80, &[1]);
        v.heard_motion(id, high, false);
        v.heard_motion(id, high, true);
        assert!(v.poses.is_empty() && v.history.is_empty() && v.object_history.is_empty());
        v.players.insert(id, PlayerInfo { id, name: "Peer".into(), key: String::new(), fluxer: None });
        v.heard_motion(id, high, false);
        v.heard_pose(id, 80, &[1]);
        assert_eq!(v.history[&id].len(), 1);
        assert_eq!(v.poses[&id].0, 80);
        for seq in 81..101 { v.heard_pose(id,seq,&[1]); }
        let q = &v.pose_windows[&(false,id)];
        assert_eq!((q.len(), q[0].0, q[11].0), (12,89,100));
        v.clear_peer_samples(id);
        assert!(!v.poses.contains_key(&id) && !v.states.contains_key(&id) && !v.history.contains_key(&id));
        v.heard_pose(id, 1, &[2]);
        assert_eq!(v.poses[&id].0, 1);
        v.players.remove(&id);
        v.clear_peer_samples(id);
        v.heard_motion(id, high, false);
        v.heard_pose(id, 81, &[1]);
        v.heard_voice(id, 1, &[1], None);
        assert!(v.voice.is_empty());
        assert!(v.states.is_empty() && v.poses.is_empty());

        let object = NetObject { auto_place: false, id, owner: 2, kind: ObjectKind::Vehicle, model: 3, pos: [0.; 3], heading: 0.,
            tag: 0, parked_source: None, street: None, paint_epoch: None, paint: None, owner_epoch: 0, preset: None, looks: None };
        v.objects.insert(id, object);
        v.heard_motion(id, high, true);
        assert_eq!(v.object_history[&id].len(), 1);
        v.objects.remove(&id);
        v.object_states.remove(&id);
        v.object_history.remove(&id);
        v.heard_motion(id, high, true);
        assert!(v.object_states.is_empty() && v.object_history.is_empty());
    }

    #[test]
    fn delayed_grant_cannot_seed_the_next_owners_history() {
        use crate::compact_state::{brief, pack, read_any};
        for kind in [ObjectKind::Ped, ObjectKind::Vehicle] {
            for form in 0..3 {
                let id = 7;
                let mut view = View::default();
                let mut obj = NetObject {
                    auto_place: false, id, owner: 2, kind, model: 3, pos: [0.; 3], heading: 0.,
                    tag: 0, parked_source: None, street: None, paint_epoch: None, paint: None,
                    owner_epoch: 0, preset: None, looks: None,
                };
                view.objects.insert(id, obj.clone());
                let deliver = |v: &mut View, seq, grant, x| {
                    let s = PlayerState { seq, pos: [x, 0., 0.], ..Default::default() };
                    let raw = Datagram::relay_object(id, s, grant);
                    let bytes = match form {
                        1 => read_any(&pack(&raw).unwrap()).unwrap(),
                        2 => read_any(&brief(&raw).unwrap()).unwrap(),
                        _ => raw,
                    };
                    let (Datagram::Object { id, state }, epoch) = Datagram::decode_relay(&bytes).unwrap()
                        else { panic!("expected object") };
                    assert_eq!(epoch, Some(grant));
                    v.heard_object_motion(id, state, epoch);
                };
                deliver(&mut view, 10, 0, 1.);
                view.owner_changed(id, Instant::now());
                obj.owner = 3;
                obj.owner_epoch = 1;
                view.objects.insert(id, obj);
                // The same late packets from a legacy relay have no grant.
                // Sequence checks alone accept all five in increasing order.
                let mut legacy = view.clone();
                for seq in 11..=15 {
                    legacy.heard_object_motion(id, PlayerState {
                        seq, pos: [50., 0., 0.], ..Default::default()
                    }, None);
                    assert_eq!(legacy.object_states[&id].0.seq, seq);
                    deliver(&mut view, seq, 0, 50.);
                    assert_eq!(view.object_states[&id].0.seq, 10);
                }
                deliver(&mut view, 16, 1, 2.);
                assert_eq!(view.object_states[&id].0.seq, 16);
                assert!(view.object_history[&id].iter().all(|(s, _)| s.pos[0] != 50.));
                if kind == ObjectKind::Ped { assert_eq!(view.object_history[&id].len(), 1); }
                view.heard_object_motion(id, PlayerState { seq: 17, ..Default::default() }, None);
                assert_eq!(view.object_states[&id].0.seq, 17);
            }
        }
    }

    #[test]
    fn object_grant_requires_one_complete_extension() {
        let state = PlayerState::default();
        let raw = Datagram::Object { id: 2, state }.encode();
        let mut bytes = Datagram::relay_object(2, state, u32::MAX);
        assert_eq!(Datagram::decode(&raw), Datagram::decode(&bytes));
        assert_eq!(Datagram::decode_relay(&raw).unwrap().1, None);
        assert_eq!(Datagram::decode_relay(&bytes).unwrap().1, Some(u32::MAX));
        for n in raw.len() + 4..bytes.len() {
            assert!(Datagram::decode_relay(&bytes[..n]).is_none());
        }
        bytes.extend_from_slice(b"OE01\0\0\0\0");
        assert!(Datagram::decode_relay(&bytes).is_none());
    }

    #[test]
    fn parked_patrol_requires_both_original_grants_and_ends_on_either_change() {
        let mut v = View::default();
        v.id = Some(3);
        let officer = NetObject { auto_place: false, id: 7, owner: 2, kind: ObjectKind::Ped, model: 0xe0d227a44387b3e9,
            pos: [0.; 3], heading: 0., tag: 1, parked_source: None, street: None, paint_epoch: None, paint: None,
            owner_epoch: 0, preset: None, looks: None };
        let car = NetObject { id: 8, kind: ObjectKind::Vehicle, model: 77, tag: crate::PARKED_TAG | 1,
            parked_source: Some((2, 1)), ..officer.clone() };
        v.objects.insert(7, officer);
        v.objects.insert(8, car.clone());
        v.patrol_parked(7, 8);
        assert!(v.parked_patrols.is_empty(), "the link needs an agreed capability");
        v.mod_bits = crate::world::EMERGENCY_VEHICLES;
        v.objects.remove(&8);
        v.patrol_parked(7, 8);
        assert!(v.parked_patrols.is_empty());
        for invalid in [
            NetObject { owner: 1, ..car.clone() },
            NetObject { owner_epoch: 1, ..car.clone() },
            NetObject { tag: 1, ..car.clone() },
            NetObject { parked_source: Some((1, 1)), ..car.clone() },
        ] {
            v.objects.insert(8, invalid);
            v.patrol_parked(7, 8);
            assert!(v.parked_patrols.is_empty());
        }
        v.objects.insert(8, car);
        for id in [7, 8] {
            v.patrol_parked(7, 8);
            v.heard_object_owner(id, 2, 0);
            assert_eq!(v.parked_patrols.get(&7), Some(&8), "looks updates keep the link");
            v.heard_object_owner(id, 4, 1);
            assert!(v.parked_patrols.is_empty());
            v.patrol_parked(7, 8);
            v.forget_patrol(id);
            assert!(v.parked_patrols.is_empty());
        }
    }

    #[test]
    fn patrol_return_needs_the_new_car_grant_and_its_original_driver() {
        let mut v = View::default();
        v.id = Some(3);
        let officer = NetObject { auto_place: false, id: 7, owner: 2, kind: ObjectKind::Ped, model: 0xe0d227a44387b3e9,
            pos: [0.; 3], heading: 0., tag: 1, parked_source: None, street: None, paint_epoch: None, paint: None,
            owner_epoch: 0, preset: None, looks: None };
        let car = NetObject { id: 8, owner: 3, owner_epoch: 1, kind: ObjectKind::Vehicle, model: 77,
            tag: crate::PARKED_TAG | 1, parked_source: Some((2, 1)), ..officer.clone() };
        v.objects.insert(7, officer);
        v.objects.insert(8, car.clone());
        v.patrol_return(7, 8);
        assert!(v.patrol_returns.is_empty(), "the link needs an agreed capability");
        v.mod_bits = crate::world::PATROL_RETURN;
        for invalid in [
            NetObject { owner: 2, ..car.clone() },
            NetObject { owner_epoch: 2, ..car.clone() },
            NetObject { parked_source: Some((1, 1)), ..car.clone() },
        ] {
            v.objects.insert(8, invalid);
            v.patrol_return(7, 8);
            assert!(v.patrol_returns.is_empty());
        }
        v.objects.insert(8, car);
        v.patrol_return(7, 8);
        v.heard_object_owner(7, 3, 1);
        assert_eq!(v.patrol_returns.get(&7), Some(&8));
        v.heard_object_owner(8, 4, 2);
        assert!(v.patrol_returns.is_empty());
    }

    #[test]
    fn a_handoff_drops_the_old_owners_lights_before_the_first_new_sample() {
        use crate::proto::VehicleLights;
        let mut v = View::default();
        let id = 9;
        let object = NetObject { auto_place: false, id, owner: 2, kind: ObjectKind::Vehicle, model: 3, pos: [0.; 3], heading: 0.,
            tag: 0, parked_source: None, street: None, paint_epoch: None, paint: None, owner_epoch: 0, preset: None, looks: None };
        v.objects.insert(id, object);
        let lit = Some(VehicleLights { flags: 1, siren: 2 });
        v.heard_motion(id, PlayerState { seq: 10, lights: lit, ..Default::default() }, true);
        v.heard_motion(id, PlayerState { seq: 11, lights: lit, ..Default::default() }, true);
        // Owner 2 hands the car to owner 3: before 3 sends anything, nothing kept
        // carries 2's lights.
        let t = Instant::now();
        v.owner_changed(id, t);
        assert_eq!(v.object_states[&id].0.lights, None);
        assert!(v.object_history[&id].iter().all(|(s, _)| s.lights.is_none()));
        // A late datagram from the old owner, just after the handoff: its motion
        // is kept, its lights are not.
        v.heard_motion(id, PlayerState { seq: 12, lights: lit, ..Default::default() }, true);
        assert_eq!(v.object_states[&id].0.seq, 12);
        assert_eq!(v.object_states[&id].0.lights, None);
        // Past the quiet window the new owner's lights are taken.
        v.object_handoff.insert(id, t - HANDOFF_LIGHTS_QUIET);
        v.heard_motion(id, PlayerState { seq: 13, lights: lit, ..Default::default() }, true);
        assert_eq!(v.object_states[&id].0.lights, lit);
    }

    #[test]
    fn a_broken_state_from_an_older_server_never_reaches_a_copy() {
        let mut v = View::default();
        let id = 9;
        v.objects.insert(id, NetObject { auto_place: false, id, owner: 2, kind: ObjectKind::Vehicle, model: 3, pos: [0.; 3], heading: 0.,
            tag: 0, parked_source: None, street: None, paint_epoch: None, paint: None, owner_epoch: 0, preset: None, looks: None });
        v.players.insert(4, PlayerInfo { id: 4, name: "Peer".into(), key: "4".into(), fluxer: None });
        let t = Instant::now();
        for object in [true, false] {
            let who = if object { id } else { 4 };
            v.heard_motion_at(who, PlayerState { seq: 1, pos: [1.0, 2.0, 3.0], ..Default::default() }, object, t);
            v.heard_motion_at(who, PlayerState { seq: 2, velocity: [f32::NAN, 0.0, 0.0], ..Default::default() }, object, t);
            v.heard_motion_at(who, PlayerState { seq: 3, pos: [1e30, 0.0, 0.0], ..Default::default() }, object, t);
            v.heard_motion_at(who, PlayerState { seq: 4, pos: [1.0, 2.0, 3.0], speed: 1e9, roll: 200.0, ..Default::default() }, object, t);
            let (s, history) = if object { (v.object_states[&who].0, &v.object_history[&who]) } else { (v.states[&who].0, &v.history[&who]) };
            assert_eq!((s.seq, s.speed, s.roll), (4, crate::proto::MAX_SPEED, -160.0));
            assert_eq!(history.iter().map(|(s, _)| s.seq).collect::<Vec<_>>(), [1, 4]);
        }
    }

    #[test]
    fn a_late_lit_sample_is_cleared_by_a_legacy_new_owners_updates() {
        use crate::proto::VehicleLights;
        let mut v = View::default();
        let id = 9;
        let object = NetObject { auto_place: false, id, owner: 2, kind: ObjectKind::Vehicle, model: 3, pos: [0.; 3], heading: 0.,
            tag: 0, parked_source: None, street: None, paint_epoch: None, paint: None, owner_epoch: 0, preset: None, looks: None };
        v.objects.insert(id, object);
        let lit = Some(VehicleLights { flags: 1, siren: 2 });
        let off = Some(VehicleLights::default());
        let t = Instant::now();
        let ms = |n: u64| t + Duration::from_millis(n);
        v.heard_motion_at(id, PlayerState { seq: 10, lights: lit, ..Default::default() }, true, t);
        // Handed to owner 3, on a build that sends no lights.
        v.owner_changed(id, t);
        // A late sample from owner 2 arrives after the quiet window: shown...
        v.heard_motion_at(id, PlayerState { seq: 11, lights: lit, ..Default::default() }, true, ms(600));
        assert_eq!(v.object_states[&id].0.lights, lit);
        // ...until owner 3's next regular update, which clears it.
        v.heard_motion_at(id, PlayerState { seq: 12, ..Default::default() }, true, ms(633));
        assert_eq!(v.object_states[&id].0.lights, off);
        // Every later legacy update keeps it cleared, after a second late sample too.
        v.heard_motion_at(id, PlayerState { seq: 13, lights: lit, ..Default::default() }, true, ms(650));
        for (seq, at) in [(14, 666), (15, 700), (16, 2000)] {
            v.heard_motion_at(id, PlayerState { seq, ..Default::default() }, true, ms(at));
            assert_eq!(v.object_states[&id].0.lights, off, "an unconfirmed override stayed at {at} ms");
        }
        assert!(v.object_lights_unconfirmed.contains_key(&id));

        // A new owner on this build sends lights with every sample: confirmed
        // once they span the quiet window. After that a sample it could not
        // read sends no lights and the copy keeps what it shows, as before.
        v.owner_changed(id, ms(3000));
        for n in (3500..=4100).step_by(33) {
            v.heard_motion_at(id, PlayerState { seq: 100 + n as u32, lights: lit, ..Default::default() }, true, ms(n));
            assert_eq!(v.object_states[&id].0.lights, lit);
        }
        assert!(!v.object_lights_unconfirmed.contains_key(&id));
        v.heard_motion_at(id, PlayerState { seq: 5000, ..Default::default() }, true, ms(4200));
        assert_eq!(v.object_states[&id].0.lights, None);
    }

    #[test]
    fn numbers_round_the_wrap_and_a_restarted_sender() {
        let fresh = Instant::now();
        assert!(in_order(5, 6, fresh) && !in_order(6, 6, fresh) && !in_order(6, 5, fresh));
        assert!(in_order(u32::MAX, 0, fresh));
        // Counting from 1 again: refused while the old stream is fresh...
        assert!(!in_order(1665, 1, fresh));
        // ...taken once it has been quiet for a second.
        let quiet = Instant::now() - Duration::from_millis(1100);
        assert!(in_order(1665, 1, quiet));
        // New timing rides in pose bytes, never a half-range jump in the serial.
        assert!(!in_order(80,3_633_266_791,fresh));
        assert!(in_order(80,81,fresh));
        assert!(in_order(3_633_266_791,1,quiet));
    }

    #[test]
    fn player_radio_requires_driver_state_and_clears_when_peer_stops_driving() {
        use crate::proto::{RADIO_ENABLED, flags};

        let mut v = View::default();
        let id = 9;
        v.players.insert(id, PlayerInfo { id, name: "Peer".into(), key: String::new(), fluxer: None });
        let radio = VehicleRadio { flags: RADIO_ENABLED, station_hash: 0x1111, ..Default::default() };

        // Before any state or while on foot: player radio is ignored.
        v.heard_radio(EntityRef::Player(id), 1, radio, None);
        assert!(!v.player_radios.contains_key(&id));
        v.heard_motion(id, PlayerState { seq: 1, ..Default::default() }, false);
        v.heard_radio(EntityRef::Player(id), 2, radio, None);
        assert!(!v.player_radios.contains_key(&id));

        // While driving (`IN_VEHICLE | DRIVER`, seat -1): accepted.
        let driving = PlayerState {
            seq: 2,
            vehicle: 0xABC,
            seat: -1,
            flags: flags::IN_VEHICLE | flags::DRIVER,
            ..Default::default()
        };
        v.heard_motion(id, driving, false);
        v.heard_radio(EntityRef::Player(id), 3, radio, None);
        assert_eq!(v.player_radios.get(&id).map(|r| (r.0, r.1)), Some((3, radio)));

        // Switching to passenger drops the stale entry and blocks new player radio.
        let passenger = PlayerState {
            seq: 3,
            vehicle: 0xABC,
            seat: 0,
            flags: flags::IN_VEHICLE,
            ..Default::default()
        };
        v.heard_motion(id, passenger, false);
        assert!(!v.player_radios.contains_key(&id));
        v.heard_radio(EntityRef::Player(id), 4, radio, None);
        assert!(!v.player_radios.contains_key(&id));

        // Stepping out on foot also drops any driver radio entry.
        v.heard_motion(id, PlayerState { seq: 4, ..driving }, false);
        v.heard_radio(EntityRef::Player(id), 5, radio, None);
        assert!(v.player_radios.contains_key(&id));
        v.heard_motion(id, PlayerState { seq: 5, ..Default::default() }, false);
        assert!(!v.player_radios.contains_key(&id));
    }

    #[test]
    fn object_radio_from_an_old_owner_never_sets_the_new_baseline() {
        use crate::proto::RADIO_ENABLED;

        let (id, old, new) = (40, 2, 3);
        let car = |owner| NetObject { auto_place: false, id, owner, kind: ObjectKind::Vehicle, model: 3, pos: [0.; 3], heading: 0.,
            tag: 0, parked_source: None, street: None, paint_epoch: None, paint: None, owner_epoch: 0, preset: None, looks: None };
        // As the server hands it on and the receive loop takes `ServerMsg::Object`.
        let hand_over = |v: &mut View, owner| {
            let mut o = v.objects[&id].clone();
            o.assign_owner(owner);
            v.heard_object_owner(id, o.owner, o.owner_epoch);
            v.objects.insert(id, o);
        };
        let (old, new) = ((old, 0), (new, 1));
        let station = |hash| VehicleRadio { flags: RADIO_ENABLED, station_hash: hash, ..Default::default() };
        let (a, b) = (station(0xA), station(0xB));

        // Old owner's packet comes before the handover: kept, then cleared by it.
        let mut v = View::default();
        v.objects.insert(id, car(old.0));
        v.heard_radio(EntityRef::Object(id), 500, a, Some(old));
        assert_eq!(v.object_radios[&id].1, a);
        hand_over(&mut v, new.0);
        assert!(!v.object_radios.contains_key(&id));
        v.heard_radio(EntityRef::Object(id), 1, b, Some(new));
        assert_eq!(v.object_radios[&id].1, b);

        // Old owner's packet comes after the handover: dropped, before and
        // after the new owner's first packet.
        let mut v = View::default();
        v.objects.insert(id, car(old.0));
        v.heard_radio(EntityRef::Object(id), 500, a, Some(old));
        hand_over(&mut v, new.0);
        v.heard_radio(EntityRef::Object(id), 501, a, Some(old));
        assert!(!v.object_radios.contains_key(&id), "late old-owner packet became the baseline");
        v.heard_radio(EntityRef::Object(id), 1, b, Some(new));
        v.heard_radio(EntityRef::Object(id), 502, a, Some(old));
        assert_eq!(v.object_radios[&id].0, 1);
        assert_eq!(v.object_radios[&id].1, b);

        // The new owner's packet before we hear of the handover waits for it;
        // an unstamped packet is never taken.
        let mut v = View::default();
        v.objects.insert(id, car(old.0));
        v.heard_radio(EntityRef::Object(id), 1, b, Some(new));
        assert!(!v.object_radios.contains_key(&id));
        v.heard_radio(EntityRef::Object(id), 2, a, None);
        assert!(!v.object_radios.contains_key(&id));
        // The right owner without its epoch is no stamp either.
        v.heard_radio(EntityRef::Object(id), 3, a, Some((old.0, 7)));
        assert!(!v.object_radios.contains_key(&id));
    }

    #[test]
    fn object_radio_from_an_earlier_period_of_the_same_owner_is_dropped() {
        use crate::proto::RADIO_ENABLED;

        let (id, a_id, b_id) = (41, 2, 3);
        let mut car = NetObject { auto_place: false, id, owner: a_id, kind: ObjectKind::Vehicle, model: 3, pos: [0.; 3], heading: 0.,
            tag: 0, parked_source: None, street: None, paint_epoch: None, paint: None, owner_epoch: 0, preset: None, looks: None };
        let station = |hash| VehicleRadio { flags: RADIO_ENABLED, station_hash: hash, ..Default::default() };
        let (first, second, theirs) = (station(0xA1), station(0xA2), station(0xB));
        let mut v = View::default();
        // As the receive loop takes `ServerMsg::Object` after a server handover.
        let hand_over = |v: &mut View, car: &mut NetObject, to| {
            car.assign_owner(to);
            v.heard_object_owner(id, car.owner, car.owner_epoch);
            v.objects.insert(id, car.clone());
            (car.owner, car.owner_epoch)
        };

        // A's first period: radio up to seq 900, stamped as the server would.
        v.objects.insert(id, car.clone());
        let a1 = (car.owner, car.owner_epoch);
        v.heard_radio(EntityRef::Object(id), 900, first, Some(a1));
        assert_eq!(v.object_radios[&id].1, first);

        // A to B to A.
        let b = hand_over(&mut v, &mut car, b_id);
        v.heard_radio(EntityRef::Object(id), 5, theirs, Some(b));
        assert_eq!(v.object_radios[&id].1, theirs);
        let a2 = hand_over(&mut v, &mut car, a_id);
        assert_eq!(a2.0, a1.0);
        assert_ne!(a2.1, a1.1);
        assert!(!v.object_radios.contains_key(&id));

        // A late packet from A's first period, before A's second period has sent
        // anything: it would pass an owner-only check, and with a higher seq.
        let raw = crate::proto::encode_radio_owned(EntityRef::Object(id), 901, first, a1.0, a1.1);
        let (target, seq, radio) = crate::proto::decode_radio(&raw).unwrap();
        v.heard_radio(target, seq, radio, crate::proto::radio_owner(&raw));
        assert!(!v.object_radios.contains_key(&id), "a late packet from A's first period became the baseline");
        // A late packet from B's period is dropped too.
        v.heard_radio(EntityRef::Object(id), 6, theirs, Some(b));
        assert!(!v.object_radios.contains_key(&id));

        // A's second period starts its own sequence, low as it may be.
        v.heard_radio(EntityRef::Object(id), 1, second, Some(a2));
        assert_eq!((v.object_radios[&id].0, v.object_radios[&id].1), (1, second));
        // And the first period's packets stay out after it, too.
        v.heard_radio(EntityRef::Object(id), 902, first, Some(a1));
        assert_eq!(v.object_radios[&id].1, second);

        // An update that changes nothing keeps the period's baseline.
        let same = car.clone();
        v.heard_object_owner(id, same.owner, same.owner_epoch);
        assert_eq!(v.object_radios[&id].1, second);
    }
}

#[cfg(test)]
mod weather_clock_tests {
    use super::*;
    #[test]
    fn mid_transition_arrival_drift_and_new_epoch() {
        let t = Instant::now();
        let segment = crate::proto::WeatherSegment { epoch: 3, revision:1, from:1,to:2,
            start_ms:50_000,duration_ms:30_000,sample_ms:64_800 };
        let mut w = World { weather:2, weather_segment:Some(segment), ..World::default() };
        let mut a = View { server_rtt:Some(Duration::from_millis(400)), ..View::default() };
        a.record_world(w,t);
        let mut b = View::default();
        w.weather_segment.as_mut().unwrap().sample_ms=65_000;
        b.record_world(w,t+Duration::from_secs(850));
        for view in [&a,&b] { assert_eq!(view.world.unwrap().0.weather_segment.unwrap().fraction(),0.5); }
        w.weather_segment.as_mut().unwrap().sample_ms=65_400;
        a.record_world(w,t+Duration::from_secs(1));
        assert_eq!(a.world.unwrap().0.weather_segment.unwrap().sample_ms,65_975);
        w.weather_segment.as_mut().unwrap().epoch=4;
        w.weather_segment.as_mut().unwrap().sample_ms=0;
        a.record_world(w,t+Duration::from_secs(2));
        assert_eq!(a.world.unwrap().0.weather_segment.unwrap().sample_ms,200);
    }
}

/// What the server said when it closed the connection, for a session that is
/// over: a kick as [`kick_reason`] words it, and any other close (the server
/// stopped, the same player came in again) when the session ended on an
/// error. Both the stream and the datagrams meet the close: the datagrams
/// give the server's words, the stream only "connection lost", and the game
/// goes by those words (what to show, whether to come back).
fn server_close(close: Option<quinn::ConnectionError>, failed: bool) -> Option<String> {
    let Some(quinn::ConnectionError::ApplicationClosed(close)) = close else {
        return None;
    };
    if let Some(kick) = kick_reason(close.error_code.into_inner(), &close.reason) {
        return Some(kick);
    }
    failed.then(|| quinn::ConnectionError::ApplicationClosed(close).to_string())
}

fn kick_reason(code: u64, raw: &[u8]) -> Option<String> {
    if code != 3 { return None }
    let reason = raw.strip_prefix(b"kicked: ")?;
    Some("kicked: ".chars().chain(crate::one_line(&String::from_utf8_lossy(reason)))
        .filter(|c| !matches!(*c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).take(200).collect())
}

#[test]
fn only_moderation_closes() {
    assert_eq!(kick_reason(3, b"kicked: one\ntwo").as_deref(), Some("kicked: one two"));
    assert_eq!(kick_reason(3, b"kicked: You are banned.\r\n\r\nAppeal:\tforum").as_deref(), Some("kicked: You are banned. Appeal: forum"));
    // With no reason the prefix stays whole: the game tells a kick by it.
    assert_eq!(kick_reason(3, b"kicked: ").as_deref(), Some("kicked: "));
    assert_eq!(kick_reason(3, b"kicked: \n").as_deref(), Some("kicked: "));
    // A reason that starts with a new line gets no second space.
    assert_eq!(kick_reason(3, b"kicked: \r\nYou are banned.").as_deref(), Some("kicked: You are banned."));
    assert_eq!(kick_reason(2, b"kicked: one"), None);
    let longest = format!("kicked: banned from this server. {}", "x".repeat(160));
    assert_eq!(kick_reason(3, longest.as_bytes()), Some(longest));
    // A longer one is cut at 200 characters, the prefix counted.
    let long = format!("kicked: {}", "word\n".repeat(100));
    let cut: String = format!("kicked: {}", ["word"; 100].join(" ")).chars().take(200).collect();
    assert_eq!(kick_reason(3, long.as_bytes()), Some(cut));
    assert_eq!(kick_reason(3, b"other"), None);
}

/// The session loop ends on whichever of the stream and the datagrams met
/// the server's close first; the game hears the same words either way.
#[test]
fn a_close_reads_the_same_whichever_side_meets_it_first() {
    fn closed(code: u32, reason: &'static [u8]) -> Option<quinn::ConnectionError> {
        let close = quinn::ApplicationClose {
            error_code: code.into(),
            reason: reason.into(),
        };
        Some(quinn::ConnectionError::ApplicationClosed(close))
    }
    let words = |close: &Option<quinn::ConnectionError>| close.as_ref().map(|c| c.to_string());
    let stopped = closed(4, b"the server stopped");
    // The datagrams met it: the loop ended on their words, which stand.
    assert_eq!(
        words(&stopped).unwrap(),
        "closed by peer: the server stopped (code 4)"
    );
    assert_eq!(server_close(stopped.clone(), false), None);
    // The stream met it and said "connection lost": the same words instead.
    assert_eq!(server_close(stopped.clone(), true), words(&stopped));
    let again = closed(2, b"the same player connected again");
    assert_eq!(server_close(again.clone(), true), words(&again));
    for failed in [false, true] {
        let kick = server_close(closed(3, b"kicked: spam"), failed);
        assert_eq!(kick.as_deref(), Some("kicked: spam"));
    }
    // Nothing the server said: the session's own error stands.
    assert_eq!(
        server_close(Some(quinn::ConnectionError::TimedOut), true),
        None
    );
    assert_eq!(server_close(None, true), None);
}

#[cfg(test)]
mod old_server_tests {
    use super::*;

    /// Servers from before build 185 sent every car and person in the welcome,
    /// over `MAX_MESSAGE` once busy: a game of today still gets in.
    #[test]
    fn a_busy_old_servers_long_welcome_is_taken() {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let (config, _, _) = tls::server_config(None, false).unwrap();
        let endpoint = rt.block_on(async { quinn::Endpoint::server(config, "127.0.0.1:0".parse().unwrap()) }).unwrap();
        let at = endpoint.local_addr().unwrap();
        let objects: Vec<NetObject> = (1..=9_000)
            .map(|id| NetObject { auto_place: false,
                id,
                owner: 1,
                kind: ObjectKind::Vehicle,
                model: u64::MAX - u64::from(id),
                pos: [1234.5, 678.25, 3.5],
                heading: 1.25,
                tag: crate::PARKED_TAG | id,
                parked_source: None,
                street: None,
                paint_epoch: None,
                paint: None,
                owner_epoch: 0,
                preset: None, looks: None,
            })
            .collect();
        let welcome = ServerMsg::Welcome { console: None, id: 2, players: Vec::new(), world: World::default(), objects, resources: Vec::new(), street_session: None, vehicle_looks: None, things: None, mod_v1: None, same_build: None, discord: None };
        let body = serde_json::to_vec(&welcome).unwrap();
        assert!(body.len() > crate::proto::MAX_MESSAGE && body.len() < crate::proto::MAX_WELCOME);
        rt.spawn(async move {
            let conn = endpoint.accept().await.unwrap().await.unwrap();
            let (mut send, mut recv) = conn.accept_bi().await.unwrap();
            assert!(matches!(read_msg::<ClientMsg>(&mut recv).await, Ok(Some(ClientMsg::Hello { .. }))));
            write_msg(&mut send, &ServerMsg::Challenge { nonce: tls::hex(&[7; 32]), fluxer_required: None, catalogue: None }).await.unwrap();
            assert!(matches!(read_msg::<ClientMsg>(&mut recv).await, Ok(Some(ClientMsg::Proof { .. }))));
            // As they wrote it: no look at its length.
            send.write_all(&(body.len() as u32).to_le_bytes()).await.unwrap();
            send.write_all(&body).await.unwrap();
            conn.closed().await;
        });
        let client = Client::connect(&at.to_string(), "late", Identity::generate().unwrap()).unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while !client.joined() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        let view = client.view();
        assert!(client.joined(), "{}", view.status);
        assert_eq!(view.objects.len(), 9_000);
    }
}

#[test]
fn a_table_of_round_trips_gives_each_ping() {
    let ms = Duration::from_millis;
    let mut v = View {
        id: Some(1),
        server_rtt: Some(ms(30)),
        ..View::default()
    };
    v.players.insert(
        2,
        PlayerInfo {
            id: 2,
            name: "Two".into(),
            key: "two".into(),
            fluxer: None,
        },
    );
    v.heard_rtts(&[(1, 20_000), (2, 45_000), (3, 9_000)]);
    // Ours as the server measures it and theirs; their ping is theirs alone.
    assert_eq!(v.player_rtt.get(&2), Some(&ms(65)));
    assert_eq!(v.ping_of(2), Some(ms(45)));
    // Nobody we know of: nothing kept.
    assert!(!v.player_rtt.contains_key(&3) && v.ping_of(3).is_none());
    v.heard_rtts(&[(1, 20_000)]);
    assert_eq!(v.ping_of(2), None);
    v.heard_rtts(&[(1, 20_000), (2, 45_000)]);
    v.clear_peer_samples(2);
    assert_eq!(v.ping_of(2), None);
}

#[test]
fn a_things_place_only_moves_forward() {
    use crate::proto::{Place, Prop, SmallThing, ThingMotion};
    let mut v = View { things_enabled: true, ..View::default() };
    let prop = Prop { model: 7, bone: 0, offset: None, rotation: None };
    v.things.insert(3, SmallThing { id: 3, rev: 2, prop, place: Place::Loose { pos: [0.0; 3], moving: true, seq: 0 } });
    let to = |rev, seq, x| ThingMotion { id: 3, rev, seq, pos: [x, 0.0, 0.0] };
    let x = |v: &View| match v.things[&3].place { Place::Loose { pos, .. } => pos[0], _ => -1.0 };
    v.thing_moved(&to(2, 2, 5.0));
    assert_eq!(x(&v), 5.0);
    for late in [to(2, 1, 9.0), to(2, 2, 9.0), to(1, 3, 9.0), to(2, 3, f32::NAN)] { v.thing_moved(&late); }
    assert_eq!(x(&v), 5.0);
}

#[test]
fn only_a_grip_on_a_supporting_server_uses_the_renewal_tag() {
    use crate::world::{GRAPPLE, GRAPPLE_RENEW};
    let both = GRAPPLE | GRAPPLE_RENEW;
    let mut pose = vec![7; 128];
    pose[..4].copy_from_slice(b"SXR2");
    let mut frame = crate::grapple::Frame {
        actor: 2,
        target: 3,
        seq: 4,
        offset: [0., 0.6],
        turn: 0.,
        pose: pose.into(),
    };
    let mut plain = frame.encode().unwrap();
    assert_eq!(grapple_datagram(GRAPPLE_RENEW, 2, &frame, true), None);
    assert_eq!(grapple_datagram(both, 3, &frame, true), None);
    assert_eq!(grapple_datagram(GRAPPLE, 2, &frame, true).unwrap(), plain);
    assert_eq!(grapple_datagram(both, 2, &frame, false).unwrap(), plain);
    plain[0] = crate::grapple::RENEW_TAG;
    assert_eq!(grapple_datagram(both, 2, &frame, true).unwrap(), plain);
    for other in [b"".as_slice(), b"HIT1SXR2", b"OUT1\0\0SXR2"] {
        frame.pose = other.into();
        assert_eq!(grapple_datagram(both, 2, &frame, true), frame.encode());
    }
}

#[cfg(test)]
mod voice_tests {
    use super::*;
    use crate::proto::VoiceKey::{Radio, Radio2};
    use crate::world::{COMPACT_POSE, COMPACT_STATE, RADIO_VOICE, RADIO2_VOICE};

    /// A frame taken with the Radio key held is sent as one only where both sides
    /// take it so, and never as a plain frame: that would reach those near.
    #[test]
    fn a_radio_frame_is_sent_only_where_the_server_takes_it() {
        let frame = [0x61, 128];
        let plain = crate::proto::encode_voice(0, 5, &frame);
        let radio = crate::proto::encode_voice_radio(0, 5, &frame);
        assert_ne!(plain, radio);
        // A server from before the bit answers a Hello with the bits it knows, not this one.
        let old_server = crate::world::accepted(Some(COMPACT_POSE | COMPACT_STATE)).unwrap();
        assert_eq!(old_server & RADIO_VOICE, 0);
        let new_server = crate::world::accepted(crate::world::offer()).unwrap();
        for (bits, key, sent) in [
            (old_server, None, Some(plain.clone())),
            (old_server, Some(Radio), None),
            (new_server, None, Some(plain.clone())),
            (new_server, Some(Radio), Some(radio)),
            (0, None, Some(plain)),
            (0, Some(Radio), None),
        ] {
            assert_eq!(
                voice_datagram(bits, 5, &frame, key),
                sent,
                "{bits:#b} {key:?}"
            );
        }
    }

    /// The second key's frame is sent only where both sides took its bit, whatever the first
    /// key's bit says: a server with one Radio key (the bit before) never gets the new tag, and
    /// the first key's frames are unchanged.
    #[test]
    fn a_second_key_frame_is_sent_only_where_the_server_takes_it() {
        let frame = [0x61, 128];
        let (radio, radio2) = (
            crate::proto::encode_voice_radio(0, 5, &frame),
            crate::proto::encode_voice_radio2(0, 5, &frame),
        );
        let new_server = crate::world::accepted(crate::world::offer()).unwrap();
        assert_eq!(
            new_server & (RADIO_VOICE | RADIO2_VOICE),
            RADIO_VOICE | RADIO2_VOICE
        );
        // The answer of a server that has the first key only (what a build before this one gives).
        let one_key = (COMPACT_POSE | COMPACT_STATE | RADIO_VOICE) & new_server;
        for (bits, key, sent) in [
            (new_server, Some(Radio2), Some(radio2)),
            (new_server, Some(Radio), Some(radio.clone())),
            (one_key, Some(Radio2), None),
            (one_key, Some(Radio), Some(radio)),
            (RADIO2_VOICE, Some(Radio), None),
            (0, Some(Radio2), None),
        ] {
            assert_eq!(
                voice_datagram(bits, 5, &frame, key),
                sent,
                "{bits:#b} {key:?}"
            );
        }
    }
}

#[cfg(test)]
mod shut_tests {
    use super::*;

    /// Closing waits for no more than its deadline, plus scheduling slack.
    const MOST: Duration = Duration::from_millis(SHUT_DEADLINE.as_millis() as u64 + 400);

    fn server(rt: &tokio::runtime::Runtime) -> crate::server::Server {
        let options = crate::server::ServerOptions { bind: ([127, 0, 0, 1], 0).into(), ..Default::default() };
        rt.block_on(crate::server::start(options, |_| {})).unwrap()
    }

    fn joined(server: &crate::server::Server) -> Client {
        let client = Client::connect(&server.addr.to_string(), "leaving", Identity::generate().unwrap()).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while !(client.joined() && server.players().len() == 1) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(client.joined(), "{}", client.view().status);
        client
    }

    #[test]
    fn waiting_for_the_task_ends_when_it_is_over_or_at_the_deadline() {
        let farewell = Farewell::default();
        let at = Instant::now();
        assert!(!farewell.wait_over(at + Duration::from_millis(50)));
        assert!(at.elapsed() >= Duration::from_millis(50) && at.elapsed() < Duration::from_millis(500));
        farewell.over.store(true, std::sync::atomic::Ordering::Release);
        let at = Instant::now();
        assert!(farewell.wait_over(at + Duration::from_secs(60)));
        assert!(at.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn workers_are_bounded_and_released_with_the_last_client() {
        let group = WorkerGroup::default();
        let batch: Vec<_> = (0..CLIENTS_PER_GROUP).map(|_| network_workers(Some(&group)).unwrap()).collect();
        assert!(batch.iter().all(|rt| Arc::ptr_eq(&batch[0], rt)));
        let next = network_workers(Some(&group)).unwrap();
        assert!(!Arc::ptr_eq(&batch[0], &next));
        assert!(!Arc::ptr_eq(&next, &network_workers(None).unwrap()));
        drop(next);
        assert!(group.lock().unwrap().upgrade().is_none());
    }

    #[test]
    fn another_client_keeps_receiving_when_its_neighbor_closes() {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let server = server(&rt);
        let plain = joined(&server);
        let other = Client::connect(&server.addr.to_string(), "staying", Identity::generate().unwrap()).unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        while !other.joined() && Instant::now() < until { std::thread::sleep(Duration::from_millis(5)); }
        assert!(other.joined());
        assert_eq!(other.with_view(|v| v.players.len()), 1);
        plain.close();
        let until = Instant::now() + Duration::from_secs(5);
        while !other.with_view(|v| v.players.is_empty()) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(other.joined() && other.with_view(|v| v.players.is_empty()));
        other.close();
    }

    #[test]
    fn cancelling_a_task_closes_its_connection_while_the_runtime_is_still_alive() {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let server = server(&rt);
        let client = joined(&server);
        client.task.abort();
        let until = Instant::now() + Duration::from_secs(3);
        while !server.players().is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(server.players().is_empty(), "a detached reader kept the connection alive");
        client.close();
    }

    /// A good link: the server has the bye before `close` returns, which is soon.
    #[test]
    fn a_close_on_a_good_link_is_quick_and_the_server_has_it() {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let server = server(&rt);
        let client = joined(&server);
        let at = Instant::now();
        client.close();
        assert!(at.elapsed() < Duration::from_millis(500), "{:?}", at.elapsed());
        let until = Instant::now() + Duration::from_secs(2);
        while !server.players().is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(server.players().is_empty(), "the server never heard the bye");
    }

    /// Nobody answers: still closed by the deadline, by `close`, by a drop
    /// and when asked again.
    #[test]
    fn a_dead_link_closes_by_the_deadline() {
        let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = silent.local_addr().unwrap().to_string();
        let client = Client::connect(&addr, "nobody", Identity::generate().unwrap()).unwrap();
        let at = Instant::now();
        client.close();
        assert!(at.elapsed() < MOST, "{:?}", at.elapsed());
        let client = Client::connect(&addr, "nobody", Identity::generate().unwrap()).unwrap();
        let at = Instant::now();
        drop(client);
        assert!(at.elapsed() < MOST, "{:?}", at.elapsed());
        let mut client = Client::connect(&addr, "nobody", Identity::generate().unwrap()).unwrap();
        client.shut();
        let at = Instant::now();
        client.shut();
        drop(client);
        assert!(at.elapsed() < Duration::from_millis(50), "{:?}", at.elapsed());
    }

    /// Closing in the background returns at once; the server still sees
    /// the player leave soon (not at the 15 s timeout), and `wait_closing`
    /// is over only once the close is.
    #[test]
    fn a_close_in_the_background_returns_at_once_and_the_server_has_it() {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let server = server(&rt);
        let client = joined(&server);
        let farewell = client.farewell();
        let at = Instant::now();
        client.close_in_background();
        assert!(at.elapsed() < Duration::from_millis(100), "{:?}", at.elapsed());
        let until = Instant::now() + Duration::from_secs(3);
        while !server.players().is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(server.players().is_empty(), "the server never heard the bye");
        wait_closing();
        // The client, its runtime and its task are gone.
        assert_eq!(Arc::strong_count(&farewell), 1);
    }

    /// A dead link: the background close still returns at once, and
    /// `wait_closing` waits for it, by the deadline.
    #[test]
    fn waiting_for_background_closes_waits_for_them() {
        let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = silent.local_addr().unwrap().to_string();
        let client = Client::connect(&addr, "nobody", Identity::generate().unwrap()).unwrap();
        let at = Instant::now();
        client.close_in_background();
        assert!(at.elapsed() < Duration::from_millis(100), "{:?}", at.elapsed());
        wait_closing();
        // Nobody answers, so the close runs to its deadline: `wait_closing`
        // waited that out, and no longer.
        let waited = at.elapsed();
        assert!(waited >= SHUT_DEADLINE - Duration::from_millis(100) && waited < MOST, "{waited:?}");
    }

    /// The server stops without a word while we are joined: closing waits no
    /// longer than its deadline.
    #[test]
    fn a_vanished_server_closes_by_the_deadline() {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let server = server(&rt);
        let client = joined(&server);
        drop(server);
        rt.shutdown_timeout(Duration::from_secs(1));
        let at = Instant::now();
        client.close();
        assert!(at.elapsed() < MOST, "{:?}", at.elapsed());
    }
}
