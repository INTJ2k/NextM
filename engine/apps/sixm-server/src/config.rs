//! `server.toml` (the server's settings, as the flags; a flag given on the
//! command line wins), `admins.txt` (the admins' keys), `permissions.txt`
//! (who may do what, as FiveM's ACE: [`crate::permissions`]), and `init`,
//! which writes them and the default resources beside the program's working folder.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use clap::ArgMatches;
use clap::parser::ValueSource;
use serde::{Deserialize, Serialize};

use crate::Args;
use crate::reach::Who;

/// The template `init` writes.
pub const TEMPLATE: &str = include_str!("../server.toml");

/// The resources every server starts with (`init` writes them): all of
/// `resources/`, so the zip, Docker and a server set up by hand are the same.
const DEFAULT_RESOURCES: &[(&str, &str)] = &[
    ("voice/resource.toml", include_str!("../resources/voice/resource.toml")),
    ("voice/server.luau", include_str!("../resources/voice/server.luau")),
    ("voice/client.luau", include_str!("../resources/voice/client.luau")),
    ("weapons/resource.toml", include_str!("../resources/weapons/resource.toml")),
    ("weapons/server.luau", include_str!("../resources/weapons/server.luau")),
    ("weapons/client.luau", include_str!("../resources/weapons/client.luau")),
    ("weapons/weapons.txt", include_str!("../resources/weapons/weapons.txt")),
    ("car/resource.toml", include_str!("../resources/car/resource.toml")),
    ("car/server.luau", include_str!("../resources/car/server.luau")),
    ("car-tools/resource.toml", include_str!("../resources/car-tools/resource.toml")),
    ("car-tools/server.luau", include_str!("../resources/car-tools/server.luau")),
    ("car-tools/client.luau", include_str!("../resources/car-tools/client.luau")),
    ("chat/resource.toml", include_str!("../resources/chat/resource.toml")),
    ("chat/server.luau", include_str!("../resources/chat/server.luau")),
    ("chat/client.luau", include_str!("../resources/chat/client.luau")),
    ("chat/ui/index.html", include_str!("../resources/chat/ui/index.html")),
    ("chat/ui/fonts.css", include_str!("../resources/chat/ui/fonts.css")),
    ("chat/ui/OFL-BarlowCondensed.txt", include_str!("../resources/chat/ui/OFL-BarlowCondensed.txt")),
    ("chat/ui/OFL-Inter.txt", include_str!("../resources/chat/ui/OFL-Inter.txt")),
    ("chat/ui/menu.css", include_str!("../resources/chat/ui/menu.css")),
    ("chat/ui/chat.css", include_str!("../resources/chat/ui/chat.css")),
    ("chat/ui/chat.js", include_str!("../resources/chat/ui/chat.js")),
    ("chat/locales/en.json", include_str!("../resources/chat/locales/en.json")),
    ("chat/locales/fr.json", include_str!("../resources/chat/locales/fr.json")),
    ("peds/resource.toml", include_str!("../resources/peds/resource.toml")),
    ("peds/server.luau", include_str!("../resources/peds/server.luau")),
    ("peds/menu.luau", include_str!("../resources/peds/menu.luau")),
    ("peds/client.luau", include_str!("../resources/peds/client.luau")),
    ("peds/peds.txt", include_str!("../resources/peds/peds.txt")),
    ("peds/vehicles.txt", include_str!("../resources/peds/vehicles.txt")),
    ("peds/ui/index.html", include_str!("../resources/peds/ui/index.html")),
    ("peds/ui/fonts.css", include_str!("../resources/peds/ui/fonts.css")),
    ("peds/ui/OFL-BarlowCondensed.txt", include_str!("../resources/peds/ui/OFL-BarlowCondensed.txt")),
    ("peds/ui/OFL-Inter.txt", include_str!("../resources/peds/ui/OFL-Inter.txt")),
    ("peds/ui/menu.css", include_str!("../resources/peds/ui/menu.css")),
    ("peds/ui/menu.js", include_str!("../resources/peds/ui/menu.js")),
    ("roster/resource.toml", include_str!("../resources/roster/resource.toml")),
    ("roster/client.luau", include_str!("../resources/roster/client.luau")),
    ("roster/server.luau", include_str!("../resources/roster/server.luau")),
    ("roster/ui/index.html", include_str!("../resources/roster/ui/index.html")),
    ("roster/ui/fonts.css", include_str!("../resources/roster/ui/fonts.css")),
    ("roster/ui/OFL-BarlowCondensed.txt", include_str!("../resources/roster/ui/OFL-BarlowCondensed.txt")),
    ("roster/ui/OFL-Inter.txt", include_str!("../resources/roster/ui/OFL-Inter.txt")),
    ("roster/ui/roster.css", include_str!("../resources/roster/ui/roster.css")),
    ("roster/ui/roster.js", include_str!("../resources/roster/ui/roster.js")),
    ("anime/resource.toml", include_str!("../resources/anime/resource.toml")),
    ("anime/config.luau", include_str!("../resources/anime/config.luau")),
    ("anime/lang.luau", include_str!("../resources/anime/lang.luau")),
    ("anime/server.luau", include_str!("../resources/anime/server.luau")),
    ("anime/client.luau", include_str!("../resources/anime/client.luau")),
    ("anime/scenarios.txt", include_str!("../resources/anime/scenarios.txt")),
    ("anime/clips.txt", include_str!("../resources/anime/clips.txt")),
    ("anime/ui/index.html", include_str!("../resources/anime/ui/index.html")),
    ("anime/ui/anime.css", include_str!("../resources/anime/ui/anime.css")),
    ("anime/ui/anime.js", include_str!("../resources/anime/ui/anime.js")),
    ("dialogs/resource.toml", include_str!("../resources/dialogs/resource.toml")),
    ("dialogs/client.luau", include_str!("../resources/dialogs/client.luau")),
    ("dialogs/ui/index.html", include_str!("../resources/dialogs/ui/index.html")),
    ("dialogs/ui/dialogs.css", include_str!("../resources/dialogs/ui/dialogs.css")),
    ("dialogs/ui/fonts.css", include_str!("../resources/dialogs/ui/fonts.css")),
    ("dialogs/ui/OFL-BarlowCondensed.txt", include_str!("../resources/dialogs/ui/OFL-BarlowCondensed.txt")),
    ("dialogs/ui/OFL-Inter.txt", include_str!("../resources/dialogs/ui/OFL-Inter.txt")),
    ("dialogs/ui/dialogs.js", include_str!("../resources/dialogs/ui/dialogs.js")),
    ("bug/resource.toml", include_str!("../resources/bug/resource.toml")),
    ("bug/server.luau", include_str!("../resources/bug/server.luau")),
    ("moderation/resource.toml", include_str!("../resources/moderation/resource.toml")),
    ("moderation/client.luau", include_str!("../resources/moderation/client.luau")),
    ("moderation/server.luau", include_str!("../resources/moderation/server.luau")),
    ("crews/resource.toml", include_str!("../resources/crews/resource.toml")),
    ("crews/server.luau", include_str!("../resources/crews/server.luau")),
    ("crews/client.luau", include_str!("../resources/crews/client.luau")),
    ("crash/resource.toml", include_str!("../resources/crash/resource.toml")),
    ("crash/server.luau", include_str!("../resources/crash/server.luau")),
    ("events/resource.toml", include_str!("../resources/events/resource.toml")),
    ("events/server.luau", include_str!("../resources/events/server.luau")),
    ("events/client.luau", include_str!("../resources/events/client.luau")),
    ("flight/resource.toml", include_str!("../resources/flight/resource.toml")),
    ("flight/server.luau", include_str!("../resources/flight/server.luau")),
    ("god/resource.toml", include_str!("../resources/god/resource.toml")),
    ("god/server.luau", include_str!("../resources/god/server.luau")),
    ("god/client.luau", include_str!("../resources/god/client.luau")),
    ("passive/resource.toml", include_str!("../resources/passive/resource.toml")),
    ("passive/server.luau", include_str!("../resources/passive/server.luau")),
    ("passive/client.luau", include_str!("../resources/passive/client.luau")),
    ("playerblips/resource.toml", include_str!("../resources/playerblips/resource.toml")),
    ("playerblips/client.luau", include_str!("../resources/playerblips/client.luau")),
    ("race/resource.toml", include_str!("../resources/race/resource.toml")),
    ("race/races.luau", include_str!("../resources/race/races.luau")),
    ("race/server.luau", include_str!("../resources/race/server.luau")),
    ("race/client.luau", include_str!("../resources/race/client.luau")),
    ("race/models/race_ring.model.json", include_str!("../resources/race/models/race_ring.model.json")),
    ("radio/resource.toml", include_str!("../resources/radio/resource.toml")),
    ("radio/config.luau", include_str!("../resources/radio/config.luau")),
    ("radio/server.luau", include_str!("../resources/radio/server.luau")),
    ("radio/client.luau", include_str!("../resources/radio/client.luau")),
    ("save/resource.toml", include_str!("../resources/save/resource.toml")),
    ("save/server.luau", include_str!("../resources/save/server.luau")),
    ("save/client.luau", include_str!("../resources/save/client.luau")),
    ("sprint/resource.toml", include_str!("../resources/sprint/resource.toml")),
    ("sprint/server.luau", include_str!("../resources/sprint/server.luau")),
    ("sprint/client.luau", include_str!("../resources/sprint/client.luau")),
    ("stats/resource.toml", include_str!("../resources/stats/resource.toml")),
    ("stats/server.luau", include_str!("../resources/stats/server.luau")),
    ("traffic/resource.toml", include_str!("../resources/traffic/resource.toml")),
    ("traffic/server.luau", include_str!("../resources/traffic/server.luau")),
    ("traffic-cleanup/resource.toml", include_str!("../resources/traffic-cleanup/resource.toml")),
    ("traffic-cleanup/server.luau", include_str!("../resources/traffic-cleanup/server.luau")),
    ("waypoint/resource.toml", include_str!("../resources/waypoint/resource.toml")),
    ("waypoint/server.luau", include_str!("../resources/waypoint/server.luau")),
    ("waypoint/client.luau", include_str!("../resources/waypoint/client.luau")),
    ("wallet/resource.toml", include_str!("../resources/wallet/resource.toml")),
    ("wallet/client.luau", include_str!("../resources/wallet/client.luau")),
    ("world/resource.toml", include_str!("../resources/world/resource.toml")),
    ("world/server.luau", include_str!("../resources/world/server.luau")),
    ("README.md", include_str!("../resources/README.md")),
];

/// The bundled default resources, as (path in `resources/`, text).
pub fn bundled_files() -> &'static [(&'static str, &'static str)] {
    DEFAULT_RESOURCES
}

/// Only materialised at start for servers that explicitly opt in.
pub const ONLINE: &[(&str, &str)] = &[
    // Online's money is the game's own through the bundled `wallet` resource,
    // which an empty world doesn't install: Online brings it along.
    ("wallet/resource.toml", include_str!("../resources/wallet/resource.toml")),
    ("wallet/client.luau", include_str!("../resources/wallet/client.luau")),
    // What a player carries, kept across a rejoin: Online's purchases last.
    ("belongings/resource.toml", include_str!("../optional/belongings/resource.toml")),
    ("belongings/server.luau", include_str!("../optional/belongings/server.luau")),
    ("belongings/client.luau", include_str!("../optional/belongings/client.luau")),
    ("online/cars.luau", include_str!("../optional/online/cars.luau")),
    ("online/client.luau", include_str!("../optional/online/client.luau")),
    ("online/ui/index.html", include_str!("../optional/online/ui/index.html")),
    ("online/ui/rank.css", include_str!("../optional/online/ui/rank.css")),
    ("online/ui/rank.js", include_str!("../optional/online/ui/rank.js")),
    ("online/config.luau", include_str!("../optional/online/config.luau")),
    ("online/game.luau", include_str!("../optional/online/game.luau")),
    ("online/prices.luau", include_str!("../optional/online/prices.luau")),
    ("online/garage.luau", include_str!("../optional/online/garage.luau")),
    ("online/jobs.luau", include_str!("../optional/online/jobs.luau")),
    ("online/pumps.luau", include_str!("../optional/online/pumps.luau")),
    ("online/resource.toml", include_str!("../optional/online/resource.toml")),
    ("online/server.luau", include_str!("../optional/online/server.luau")),
];

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum OptionalResource {
    Online,
}

const ADMINS_HEADER: &str = "\
# The players who may run restricted commands (such as /say): a player's key
# a line, with what follows a # ignored. On a server that requires Fluxer, a
# line can also be a Fluxer account, fluxer:<id>, which counts from any PC.
# `admin add <player>` and `admin remove <player>`, typed into the running
# server, change this file.
";

const PERMISSIONS_HEADER: &str = "\
# Who may do what beyond everyone, as FiveM's add_ace and add_principal:
#   add_ace <principal> <object> allow|deny
#   add_principal <child> <parent>       (child has every rule of parent)
# A principal is identifier.<key> (a player's key, as in admins.txt),
# identifier.fluxer:<id> (on a server that requires Fluxer), group.<name> or
# builtin.everyone. A rule on `command` covers `command.kick` and the rest:
# the most specific rule wins, and deny wins at the same level. A restricted
# command /<name> is open to whoever is allowed command.<name>. Admins
# (admins.txt) are in group.admin, which has `command` built in. Typed into
# the running server, add_ace, remove_ace, add_principal and remove_principal
# change this file, and test_ace, list_aces and list_principals show it.
# There, a player in can be named #<id>: add_principal #7 group.moderator.
#
# For example, moderators who may kick but not ban:
# add_ace group.moderator command.kick allow
# add_ace group.moderator command.ban deny
# add_principal identifier.<their key> group.moderator
";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum OldBuilds {
    Warn,
    Refuse,
}

fn deserialize_max_wanted<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u8>, D::Error> {
    let value = i64::deserialize(d)?;
    if (0..=i64::from(larp_net::MAX_WANTED_LEVEL)).contains(&value) {
        Ok(Some(value as u8))
    } else {
        Err(serde::de::Error::custom(format!(
            "max_wanted: expected an integer from 0 to {}",
            larp_net::MAX_WANTED_LEVEL,
        )))
    }
}

/// A whole number within `range` for the setting `name`.
fn street_number<'de, D: serde::Deserializer<'de>>(d: D, name: &str, range: std::ops::RangeInclusive<u16>) -> Result<Option<u16>, D::Error> {
    match u16::try_from(i64::deserialize(d)?) {
        Ok(n) if range.contains(&n) => Ok(Some(n)),
        _ => Err(serde::de::Error::custom(format!("{name}: expected an integer from {} to {}", range.start(), range.end()))),
    }
}

fn deserialize_street_drivers<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u16>, D::Error> {
    street_number(d, "street_drivers", larp_net::proto::StreetLimits::DRIVERS)
}

fn deserialize_street_people<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u16>, D::Error> {
    street_number(d, "street_people", larp_net::proto::StreetLimits::PEOPLE)
}

fn deserialize_street_radius<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u16>, D::Error> {
    street_number(d, "street_share_radius / street_copy_radius", larp_net::proto::StreetLimits::RADIUS)
}

fn deserialize_map_marks_per_resource<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u16>, D::Error> {
    let most = larp_net::proto::MAP_MARKS_TOTAL;
    match u16::try_from(i64::deserialize(d)?) {
        Ok(n) if (1..=most).contains(&n) => Ok(Some(n)),
        _ => Err(serde::de::Error::custom(format!("map_marks_per_resource: expected an integer from 1 to {most}"))),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum Anticheat {
    #[default]
    Off,
    Log,
    #[value(alias = "on")]
    Kick,
}

impl From<Anticheat> for larp_net::server::AnticheatMode {
    fn from(v: Anticheat) -> Self {
        match v {
            Anticheat::Off => Self::Off,
            Anticheat::Log => Self::Log,
            Anticheat::Kick => Self::Kick,
        }
    }
}

impl<'de> serde::Deserialize<'de> for Anticheat {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Bool(bool),
            Str(String),
        }
        match Raw::deserialize(deserializer)? {
            Raw::Bool(false) => Ok(Self::Off),
            Raw::Bool(true) => Ok(Self::Kick),
            Raw::Str(s) => match s.as_str() {
                "off" => Ok(Self::Off),
                "log" => Ok(Self::Log),
                "on" | "kick" => Ok(Self::Kick),
                _ => Err(serde::de::Error::custom(format!(
                    "anticheat must be false, true, \"off\", \"log\", \"on\", or \"kick\", got `{s}`"
                ))),
            },
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    server_population: PopulationSettings,
    #[serde(default)] pub database: crate::database::Settings,
    /// `[network]`: the hosts server scripts may reach. Without it, none.
    #[serde(default)]
    network: Option<crate::network::Settings>,
    who: Option<Who>,
    open_port: Option<bool>,
    introduce: Option<bool>,
    bind: Option<String>,
    max_players: Option<usize>,
    same_build: Option<bool>,
    stream_player_kib: Option<u32>,
    stream_server_kib: Option<u32>,
    min_build: Option<u32>,
    old_builds: Option<OldBuilds>,
    time: Option<String>,
    minute_ms: Option<u32>,
    weather: Option<String>,
    ambient: Option<bool>,
    empty_world: Option<bool>,
    nameplates: Option<bool>,
    cops: Option<bool>,
    /// Ped models every updated game hides. Hashes, not names: this title's
    /// model hashes are 64-bit.
    blocked_peds: Option<Vec<String>>,
    empty_world_parts: Option<EmptyWorldParts>,
    npc_punches: Option<bool>,
    hide_cash: Option<bool>,
    adult_content: Option<bool>,
    block_atms: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_street_drivers")]
    street_drivers: Option<u16>,
    #[serde(default, deserialize_with = "deserialize_street_people")]
    street_people: Option<u16>,
    #[serde(default, deserialize_with = "deserialize_street_radius")]
    street_share_radius: Option<u16>,
    #[serde(default, deserialize_with = "deserialize_street_radius")]
    street_copy_radius: Option<u16>,
    street_trim: Option<bool>,
    car_catch_up: Option<bool>,
    foot_clock_blend: Option<bool>,
    fuel_empty_stops_engine: Option<bool>,
    wanted: Option<bool>,
    idle_heartbeat: Option<bool>,
    compact_voice: Option<bool>,
    explosions: Option<bool>,
    explosion_kinds: Option<Vec<u8>>,
    script_explosions: Option<bool>,
    traffic: Option<larp_net::proto::Density>,
    people: Option<larp_net::proto::Density>,
    #[serde(default, deserialize_with = "deserialize_max_wanted")]
    max_wanted: Option<u8>,
    #[serde(default, deserialize_with = "deserialize_map_marks_per_resource")]
    map_marks_per_resource: Option<u16>,
    first_join: Option<bool>,
    welcome: Option<String>,
    name_filter: Option<bool>,
    anticheat: Option<Anticheat>,
    anticheat_ban: Option<String>,
    resources: Option<String>,
    update_resources: Option<bool>,
    #[serde(default)]
    optional: Vec<OptionalResource>,
    key: Option<String>,
    #[serde(default)]
    list: ListConfig,
    #[serde(default)]
    fluxer: FluxerConfig,
    #[serde(default)]
    admin_tag: AdminTagConfig,
    /// `[convars]`: settings the server's scripts read with `GetConvar`. They
    /// never leave the server.
    #[serde(default)]
    convars: std::collections::BTreeMap<String, ConvarValue>,
    /// `[convars_players]`: settings a player's game may read too.
    #[serde(default)]
    convars_players: std::collections::BTreeMap<String, ConvarValue>,
    /// `[console]`: who may use the F9 console's tools (each family "all",
    /// "admin" or "off"; all by default).
    #[serde(default)]
    console: larp_net::proto::ConsoleAccess,
    /// `[discord]`: the server's own Discord application, if any.
    #[serde(default)]
    discord: DiscordConfig,
    /// `[sync]`: how far and to whom the server sends.
    #[serde(default)]
    sync: SyncConfig,
}

/// `[sync]`: `distance`, how far (m) players are sent each other and shared
/// cars and people; `street_scope`, whether a game is told only of the street
/// life near it: from that many players on, or always, or never.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct SyncConfig {
    #[serde(default, deserialize_with = "deserialize_sync_distance")]
    distance: Option<f32>,
    street_scope: Option<StreetScope>,
}

fn deserialize_sync_distance<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<f32>, D::Error> {
    let m = f32::deserialize(d)?;
    let range = larp_net::server::SYNC_DISTANCES;
    if range.contains(&m) { Ok(Some(m)) } else {
        Err(serde::de::Error::custom(format!("[sync] distance is {} to {} m", range.start(), range.end())))
    }
}

#[derive(Deserialize, Clone, Copy)]
#[serde(untagged)]
enum StreetScope {
    Always(bool),
    From(u16),
}

/// `[discord]`: `app`, the server's Discord application ID, lets its client
/// scripts set what players' Discord shows (`discord.presence`).
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct DiscordConfig {
    app: Option<String>,
}

/// `[admin_tag]`: what admins show before their name in chat.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct AdminTagConfig {
    enabled: Option<bool>,
    text: Option<String>,
    color: Option<String>,
    brackets: Option<bool>,
    bold: Option<bool>,
}

/// One `[convars]` value as written: text, or a number or true/false that is
/// kept as its text, as a FiveM convar is.
#[derive(Deserialize)]
#[serde(untagged)]
enum ConvarValue {
    Text(String),
    Whole(i64),
    Float(f64),
    Flag(bool),
}

/// The most `[convars]` keys, the longest key and the longest value (bytes).
pub const CONVARS_MOST: usize = 256;
pub const CONVAR_NAME_MOST: usize = 64;
pub const CONVAR_VALUE_MOST: usize = 1024;
/// A name that starts like this stays on the server, as in FiveM, so
/// `[convars_players]` refuses it.
const PRIVATE_PREFIX: &str = "sv_";

/// `[convars]` and `[convars_players]`, checked: the settings `GetConvar`
/// reads. Only the second table is ever sent to a player's game.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Convars {
    server: std::collections::BTreeMap<String, String>,
    players: std::collections::BTreeMap<String, String>,
}

impl Convars {
    /// Every setting, for the server's own scripts.
    pub fn all(&self) -> std::collections::BTreeMap<String, String> {
        let mut all = self.server.clone();
        all.extend(self.players.clone());
        all
    }

    /// Whether a name is one `[convars_players]` refuses: it starts with `sv_`
    /// (any case).
    pub fn is_private(name: &str) -> bool {
        name.get(..PRIVATE_PREFIX.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(PRIVATE_PREFIX))
    }

    /// What a player's game may be given: only what the host put in
    /// `[convars_players]`.
    pub fn public(&self) -> std::collections::BTreeMap<String, String> {
        self.players.clone()
    }
}

/// The colours a tag can be given by name (`[admin_tag]` and `/tag colour`).
pub const COLOURS: &[(&str, [u8; 3])] = &[
    ("red", [230, 60, 60]),
    ("orange", [255, 150, 50]),
    ("yellow", [250, 220, 80]),
    ("green", [90, 210, 110]),
    ("blue", [80, 150, 255]),
    ("purple", [170, 110, 240]),
    ("pink", [245, 120, 200]),
    ("white", [245, 245, 245]),
    ("grey", [160, 160, 160]),
];

/// The longest a tag's word may be, in characters.
pub const TAG_LENGTH: usize = 16;

/// The admins' tag in chat, as `[admin_tag]` sets it: what the chat resource
/// gets from `chat.admin_tag()`, with the colours it may be given by name.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AdminTag {
    pub enabled: bool,
    pub text: String,
    pub color: [u8; 3],
    pub brackets: bool,
    pub bold: bool,
    pub colours: std::collections::BTreeMap<&'static str, [u8; 3]>,
    pub length: usize,
}

impl Default for AdminTag {
    fn default() -> Self {
        AdminTag {
            enabled: true,
            text: "Admin".into(),
            color: COLOURS[0].1,
            brackets: true,
            bold: false,
            colours: COLOURS.iter().copied().collect(),
            length: TAG_LENGTH,
        }
    }
}

/// A colour by name (`red`) or as `#rrggbb`.
pub fn colour(s: &str) -> Option<[u8; 3]> {
    let s = s.trim().to_ascii_lowercase();
    let s = if s == "gray" { "grey".to_owned() } else { s };
    if let Some(&(_, c)) = COLOURS.iter().find(|(name, _)| *name == s) {
        return Some(c);
    }
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// `[fluxer]`. A game server needs no Fluxer secret (the server list holds
/// the only one), so a `secret` key is refused rather than kept.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct FluxerConfig {
    required: Option<bool>,
    trust: Option<Vec<String>>,
}

/// `[empty_world_parts]`: which parts of an empty world are on. A part
/// left out stays on, so `empty_world = true` alone is every part.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct EmptyWorldParts {
    hide_cash: Option<bool>,
    hide_map_icons: Option<bool>,
    hide_map_tabs: Option<bool>,
    hide_story_feeds: Option<bool>,
    block_weapon_wheel: Option<bool>,
    block_phone: Option<bool>,
    block_shops: Option<bool>,
    unlimited_stamina: Option<bool>,
    disable_focus: Option<bool>,
    unlock_doors: Option<bool>,
    block_atms: Option<bool>,
    block_rentals: Option<bool>,
    block_car_storage: Option<bool>,
    block_lockon: Option<bool>,
    block_world_systems: Option<bool>,
    block_personal_vehicles: Option<bool>,
}

impl EmptyWorldParts {
    fn bits(&self) -> larp_net::proto::EmptyParts {
        use larp_net::proto::EmptyParts as P;
        let mut bits = P::ALL.0;
        for (on, part) in [
            (self.hide_cash, P::HIDE_CASH),
            (self.hide_map_icons, P::HIDE_MAP_ICONS),
            (self.hide_map_tabs, P::HIDE_MAP_TABS),
            (self.hide_story_feeds, P::HIDE_STORY_FEEDS),
            (self.block_weapon_wheel, P::BLOCK_WEAPON_WHEEL),
            (self.block_phone, P::BLOCK_PHONE),
            (self.block_shops, P::BLOCK_SHOPS),
            (self.unlimited_stamina, P::UNLIMITED_STAMINA),
            (self.disable_focus, P::DISABLE_FOCUS),
            (self.unlock_doors, P::UNLOCK_DOORS),
            (self.block_atms, P::BLOCK_ATMS),
            (self.block_rentals, P::BLOCK_RENTALS),
            (self.block_car_storage, P::BLOCK_CAR_STORAGE),
            (self.block_lockon, P::BLOCK_LOCKON),
            (self.block_world_systems, P::BLOCK_WORLD_SYSTEMS),
            (self.block_personal_vehicles, P::BLOCK_PERSONAL_VEHICLES),
        ] {
            if on == Some(false) {
                bits &= !part;
            }
        }
        P(bits)
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ListConfig {
    #[serde(default)]
    enabled: bool,
    site: Option<String>,
    name: Option<String>,
    description: Option<String>,
    tags: Option<Vec<String>>,
    /// A PNG file the list shows for the server (`--icon`).
    icon: Option<String>,
    public: Option<String>,
    /// Listed twice: free roam and story mode.
    story: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct PopulationSettings {
    enabled: bool,
    discover: bool,
    seed_file: Option<PathBuf>,
    traffic_per_area: Option<usize>,
    peds_per_area: Option<usize>,
}

impl Config {
    pub fn population(&self, config: &Path) -> Result<Option<larp_net::server::auto_population::Director>, String> {
        use std::io::Read;
        let options = &self.server_population;
        if !options.enabled {
            return Ok(None);
        }
        let path = config.parent().unwrap_or(Path::new("")).join(options.seed_file.as_deref().unwrap_or(Path::new("world_spots_seed.json")));
        let mut text = String::new();
        let file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(e) if options.discover && options.seed_file.is_none() && e.kind()==std::io::ErrorKind::NotFound => {
                return larp_net::server::auto_population::Director::with_discovery(
                    "[]", options.traffic_per_area.unwrap_or(2), options.peds_per_area.unwrap_or(2), true
                ).map(Some);
            }
            Err(e) => return Err(format!("[server_population] {}: {e}", path.display())),
        };
        let bytes = file.take(1_048_577).read_to_string(&mut text)
            .map_err(|e| format!("[server_population] {}: {e}", path.display()))?;
        if bytes > 1_048_576 {
            return Err("[server_population] seed file exceeds 1 MiB".into());
        }
        larp_net::server::auto_population::Director::with_discovery(
            &text, options.traffic_per_area.unwrap_or(2), options.peds_per_area.unwrap_or(2), options.discover,
        ).map(Some).map_err(|e| format!("[server_population] {}: {e}", path.display()))
    }

    /// `[console]`: who may use the F9 console's tools.
    pub fn console(&self) -> larp_net::proto::ConsoleAccess {
        self.console
    }

    /// `[discord] app` checked: a Discord application ID (digits) or none.
    /// `[network]`, its entries and limits checked: an error stops the start.
    pub fn network(&self) -> Result<Option<crate::network::Settings>, String> {
        if let Some(n) = &self.network {
            n.policy()?;
        }
        Ok(self.network.clone())
    }

    pub fn discord(&self) -> Result<Option<u64>, String> {
        let Some(app) = self.discord.app.as_deref().map(str::trim) else {
            return Ok(None);
        };
        match app.parse::<u64>() {
            Ok(id) if id != 0 && app.bytes().all(|b| b.is_ascii_digit()) => Ok(Some(id)),
            _ => Err(format!(
                "[discord] app: the application ID from Discord's developer portal (digits), not \"{app}\""
            )),
        }
    }

    /// `[admin_tag]` checked: a colour it can't read or a word that is
    /// empty, too long or has control characters stops the start.
    pub fn admin_tag(&self) -> Result<AdminTag, String> {
        let t = &self.admin_tag;
        let mut tag = AdminTag::default();
        if let Some(on) = t.enabled {
            tag.enabled = on;
        }
        if let Some(text) = &t.text {
            let text = text.trim();
            if text.is_empty()
                || text.chars().count() > TAG_LENGTH
                || text.chars().any(char::is_control)
            {
                return Err(format!(
                    "[admin_tag] text: 1 to {TAG_LENGTH} characters, on one line"
                ));
            }
            tag.text = text.to_owned();
        }
        if let Some(c) = &t.color {
            tag.color = colour(c).ok_or_else(|| {
                let names: Vec<&str> = COLOURS.iter().map(|(n, _)| *n).collect();
                format!(
                    "[admin_tag] color: {} or \"#rrggbb\", not \"{c}\"",
                    names.join(", ")
                )
            })?;
        }
        if let Some(b) = t.brackets {
            tag.brackets = b;
        }
        if let Some(b) = t.bold {
            tag.bold = b;
        }
        Ok(tag)
    }

    /// `[convars]` and `[convars_players]` checked: more than 256 keys in a
    /// table, a name that is empty, over 64 characters or has anything but
    /// letters, digits and `_ . : -`, or a value over 1 KiB stops the start;
    /// so does an `sv_` name in `[convars_players]` and a name in both tables.
    /// The messages name a setting, never its value.
    pub fn convars(&self) -> Result<Convars, String> {
        let server = Self::convar_table("[convars]", &self.convars)?;
        let players = Self::convar_table("[convars_players]", &self.convars_players)?;
        for name in players.keys() {
            if Convars::is_private(name) {
                return Err(format!(
                    "[convars_players] \"{name}\": a name starting with sv_ stays on the server; put it in [convars]"
                ));
            }
            if server.contains_key(name) {
                return Err(format!(
                    "\"{name}\" is in both [convars] and [convars_players]: keep it in one"
                ));
            }
        }
        Ok(Convars { server, players })
    }

    fn convar_table(
        table: &str,
        set: &std::collections::BTreeMap<String, ConvarValue>,
    ) -> Result<std::collections::BTreeMap<String, String>, String> {
        if set.len() > CONVARS_MOST {
            return Err(format!("{table}: at most {CONVARS_MOST} keys"));
        }
        let mut out = std::collections::BTreeMap::new();
        for (name, value) in set {
            if name.is_empty()
                || name.len() > CONVAR_NAME_MOST
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
            {
                return Err(format!(
                    "{table} \"{name}\": 1 to {CONVAR_NAME_MOST} letters, digits and _ . : -"
                ));
            }
            let text = match value {
                ConvarValue::Text(t) => t.clone(),
                ConvarValue::Whole(n) => n.to_string(),
                ConvarValue::Float(f) => f.to_string(),
                ConvarValue::Flag(b) => b.to_string(),
            };
            if text.len() > CONVAR_VALUE_MOST {
                return Err(format!("{table} {name}: at most {CONVAR_VALUE_MOST} bytes"));
            }
            out.insert(name.clone(), text);
        }
        Ok(out)
    }

    pub fn rules(&self, path: &Path) -> Result<larp_net::server::HostRules, String> {
        use std::io::Read;
        let mut words = String::new();
        let enabled = self.name_filter.unwrap_or(false);
        if enabled {
            let file = std::fs::File::open(path.with_file_name("names.txt"))
                .map_err(|_| "Cannot open names.txt beside the settings file.")?;
            file.take(65537).read_to_string(&mut words).map_err(|_| "Cannot read names.txt as UTF-8.")?;
            if words.len() > 65536 { return Err("names.txt exceeds 64 KiB.".into()); }
        }
        larp_net::server::HostRules::new(self.welcome.as_deref().unwrap_or(""), &words, enabled)
    }
}

/// Reads `path`. A missing file is no settings, unless it was asked for
/// (`--config` given).
pub fn read(path: &Path, asked: bool) -> Result<Option<Config>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str(&text).map(Some).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !asked => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Whether only this server's own build gets in: as the host set it, else
/// yes, unless they chose which older builds are welcome (`min_build`). For
/// after [`apply`].
pub fn same_build(args: &Args, given: &ArgMatches) -> bool {
    args.same_build.unwrap_or(given.value_source("min_build") != Some(ValueSource::CommandLine))
}

/// Puts `c`'s settings into `args` where the command line gave none.
pub fn apply(args: &mut Args, given: &ArgMatches, c: Config) {
    let flag = |id: &str| given.value_source(id) == Some(ValueSource::CommandLine);
    macro_rules! take {
        ($field:ident) => {
            if let Some(v) = c.$field
                && !flag(stringify!($field))
            {
                args.$field = v;
            }
        };
    }
    take!(bind);
    take!(max_players);
    if c.same_build.is_some() && !flag("same_build") {
        args.same_build = c.same_build;
    }
    // A host who chose which older builds are welcome keeps that.
    if args.same_build.is_none() && c.min_build.is_some() {
        args.same_build = Some(false);
    }
    take!(stream_player_kib);
    take!(stream_server_kib);
    take!(min_build);
    take!(old_builds);
    take!(time);
    take!(minute_ms);
    take!(resources);
    take!(empty_world);
    if let Some(parts) = &c.empty_world_parts {
        args.empty_world_parts = parts.bits();
    }
    take!(first_join);
    if let Some(ac) = c.anticheat
        && !flag("anticheat")
    {
        args.anticheat = Some(ac);
    }
    if let Some(length) = c.anticheat_ban
        && !flag("anticheat_ban")
    {
        args.anticheat_ban = Some(length);
    }
    take!(introduce);
    take!(key);
    take!(max_wanted);
    take!(map_marks_per_resource);
    if let Some(w) = c.weather
        && !flag("weather")
    {
        args.weather = (!w.trim().is_empty()).then_some(w);
    }
    if let Some(v) = c.traffic && !flag("traffic") { args.traffic = v; }
    if let Some(v) = c.people && !flag("people") { args.people = v; }
    if let Some(a) = c.ambient
        && !flag("no_ambient")
    {
        args.no_ambient = !a;
    }
    if let Some(v) = c.nameplates
        && !flag("no_nameplates")
    {
        args.no_nameplates = !v;
    }
    if let Some(v) = c.npc_punches
        && !flag("npc_punches")
    {
        args.npc_punches = v;
    }
    if let Some(v) = c.hide_cash
        && !flag("hide_cash")
    {
        args.hide_cash = v;
    }
    if let Some(v) = c.adult_content
        && !flag("adult_content")
    {
        args.adult_content = v;
    }
    if let Some(v) = c.block_atms
        && !flag("block_atms")
    {
        args.block_atms = v;
    }
    take!(street_drivers);
    take!(street_people);
    take!(street_share_radius);
    take!(street_copy_radius);
    if let Some(v) = c.street_trim
        && !flag("no_street_trim")
    {
        args.no_street_trim = !v;
    }
    if let Some(v) = c.car_catch_up
        && !flag("no_car_catch_up")
    {
        args.no_car_catch_up = !v;
    }
    if let Some(v) = c.foot_clock_blend
        && !flag("foot_clock_blend")
    {
        args.foot_clock_blend = v;
    }
    if let Some(v) = c.fuel_empty_stops_engine
        && !flag("fuel_empty_stops_engine")
    {
        args.fuel_empty_stops_engine = v;
    }
    if let Some(v) = c.cops
        && !flag("no_cops")
    {
        args.no_cops = !v;
    }
    if let Some(v) = c.blocked_peds {
        args.blocked_peds = v;
    }
    if let Some(w) = c.wanted
        && !flag("no_wanted")
    {
        args.no_wanted = !w;
    }
    if let Some(m) = c.sync.distance {
        args.sync.distance = m;
    }
    // NextM: always, unless it says otherwise. With two players, a street one of
    // them left 3 km ago was kept in the other's game too, and met again as leftovers.
    {
        args.sync.scope_players = match c.sync.street_scope.unwrap_or(StreetScope::Always(true)) {
            StreetScope::Always(true) => 0,
            StreetScope::Always(false) => usize::MAX,
            StreetScope::From(n) => usize::from(n),
        };
    }
    if let Some(v) = c.idle_heartbeat
        && !flag("no_idle_heartbeat")
    {
        args.no_idle_heartbeat = !v;
    }
    if let Some(v) = c.compact_voice
        && !flag("no_compact_voice")
    {
        args.no_compact_voice = !v;
    }
    if let Some(v) = c.explosions
        && !flag("explosions")
    {
        args.explosions = v;
    }
    if c.explosion_kinds.is_some() {
        args.explosion_kinds = c.explosion_kinds;
    }
    if let Some(v) = c.script_explosions
        && !flag("script_explosions")
    {
        args.script_explosions = v;
    }
    args.online = c.optional.iter().any(|v| matches!(v, OptionalResource::Online));
    if let Some(u) = c.update_resources
        && !flag("no_update_resources")
    {
        args.no_update_resources = !u;
    }
    if let Some(o) = c.open_port
        && !flag("no_open_port")
    {
        args.no_open_port = !o;
    }
    if let Some(v) = c.fluxer.required
        && !flag("fluxer_required")
    {
        args.fluxer_required = v;
    }
    if let Some(v) = c.fluxer.trust
        && !flag("fluxer_trust")
    {
        args.fluxer_trust = v;
    }
    let l = c.list;
    // `who` says it all; `enabled` is how older files said "everyone".
    if !flag("who") && !flag("list") {
        args.who = c.who;
    }
    let listed = if flag("who") || c.who.is_some() { args.who == Some(Who::Everyone) } else { l.enabled };
    if listed && !flag("list") {
        args.list = Some(l.site.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| larp_net::list::DEFAULT_LIST.to_owned()));
    }
    if let Some(v) = l.name
        && !flag("name")
    {
        args.name = v;
    }
    if let Some(v) = l.description
        && !flag("description")
    {
        args.description = v;
    }
    if let Some(v) = l.tags
        && !flag("tags")
    {
        args.tags = v.join(",");
    }
    if let Some(v) = l.icon.filter(|f| !f.trim().is_empty())
        && !flag("icon")
    {
        args.icon = Some(v);
    }
    if let Some(v) = l.story
        && !flag("list_story")
    {
        args.list_story = v;
    }
    if let Some(v) = l.public.filter(|p| !p.trim().is_empty())
        && !flag("public")
    {
        args.public = Some(v);
    }
}

/// `server.toml`'s text with `key` (at the top, or in `[list]`) set to the
/// string `value`, the rest as it was.
fn with_setting(text: &str, key: &str, value: &str) -> String {
    let line = format!("{key} = {}", toml::Value::String(value.to_owned()));
    let is = |l: &str| l.trim_start().strip_prefix(key).is_some_and(|r| r.trim_start().starts_with('='));
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    if let Some(l) = lines.iter_mut().find(|l| is(l)) {
        *l = line;
    } else if key == "name" {
        match lines.iter().position(|l| l.trim() == "[list]") {
            Some(i) => lines.insert(i + 1, line),
            None => lines.extend(["[list]".to_owned(), line]),
        }
    } else {
        lines.insert(0, line);
    }
    lines.join("\n") + "\n"
}

/// How long a rename waits for another process that holds the old file open for a moment.
const RENAME_TRIES: usize = 10;
const RENAME_WAIT: std::time::Duration = std::time::Duration::from_millis(50);

/// Writes `text` to `path` whole or not at all: beside it first, then renamed
/// over it, as the bans are kept. A crash, a power cut or a full disk halfway
/// leaves the old file as it was. On Windows the rename is refused while
/// another process holds the old file open, which a virus scanner does for a
/// moment after the file was written; that one refusal is waited out, and
/// anything else is said at once.
fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut beside = path.as_os_str().to_os_string();
    beside.push(".new");
    let beside = Path::new(&beside);
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(beside)
    {
        Ok(file) => file,
        // One a run that died between the two steps left behind.
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            std::fs::remove_file(beside)?;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(beside)?
        }
        Err(e) => return Err(e),
    };
    let written = file
        .write_all(text.as_bytes())
        .and_then(|_| file.sync_all());
    drop(file);
    if let Err(e) = written {
        let _ = std::fs::remove_file(beside);
        return Err(e);
    }
    let mut settled = std::fs::rename(beside, path);
    if cfg!(windows) {
        for _ in 0..RENAME_TRIES {
            // Access denied (5) and a sharing violation (32): someone has the old file for a moment.
            if !settled
                .as_ref()
                .is_err_and(|e| matches!(e.raw_os_error(), Some(5) | Some(32)))
            {
                break;
            }
            std::thread::sleep(RENAME_WAIT);
            settled = std::fs::rename(beside, path);
        }
    }
    if let Err(e) = settled {
        let _ = std::fs::remove_file(beside);
        return Err(e);
    }
    Ok(())
}

/// Keeps who can join (and the name) in the settings file, if there is one.
pub fn save(path: &Path, who: Who, name: Option<&str>) -> Result<(), String> {
    let say = |e: String| format!("{}: {e}", path.display());
    let mut text = with_setting(&std::fs::read_to_string(path).map_err(|e| say(e.to_string()))?, "who", who.name());
    if let Some(n) = name {
        text = with_setting(&text, "name", n);
    }
    // Never leave a file the next start would refuse.
    toml::from_str::<Config>(&text).map_err(|e| say(e.to_string()))?;
    write_whole(path, &text).map_err(|e| say(e.to_string()))
}

/// The keys in an admins file (none if it is missing). A key is ASCII, so it
/// counts whatever encoding an editor saved the comments in.
pub fn read_admins(path: &Path) -> HashSet<String> {
    let bytes = std::fs::read(path).unwrap_or_default();
    // UTF-16, as Windows PowerShell's `>` writes it, starts with these two.
    let text = String::from_utf8_lossy(bytes.strip_prefix(b"\xff\xfe").unwrap_or(&bytes));
    text.lines()
        .map(admin_key)
        .filter(|k| !k.is_empty())
        .collect()
}

/// The key a line of the admins file starts with, empty if there is none.
fn admin_key(line: &str) -> String {
    // No part of a key: a byte-order mark, and the zero bytes of UTF-16.
    // PowerShell's `>>` adds a UTF-16 line to a file that is something else.
    let line = line.replace(['\u{feff}', '\0'], "");
    line.split('#').next().unwrap_or("").trim().to_lowercase()
}

/// Adds `key` (with `name`, as a comment) to the admins file.
pub fn add_admin(path: &Path, key: &str, name: &str) -> Result<(), String> {
    let mut text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => ADMINS_HEADER.to_owned(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    // A line of its own, whatever the name holds: another line would be another admin.
    let name: String = name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    text.push_str(&format!("{key}  # {name}\n"));
    write_whole(path, &text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Takes `key`'s lines out of the admins file.
pub fn remove_admin(path: &Path, key: &str) -> Result<(), String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let kept: String = text
        .lines()
        .filter(|l| admin_key(l) != key)
        .map(|l| format!("{l}\n"))
        .collect();
    write_whole(path, &kept).map_err(|e| format!("{}: {e}", path.display()))
}

/// Adds `line` to the permissions file (made, with its header, if missing).
pub fn add_permission(path: &Path, line: &crate::permissions::Line) -> Result<(), String> {
    let mut text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => PERMISSIONS_HEADER.to_owned(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!("{line}\n"));
    write_whole(path, &text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Takes the lines that say `line` out of the permissions file; comments and
/// lines that are not understood stay.
pub fn remove_permission(path: &Path, line: &crate::permissions::Line) -> Result<(), String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let kept: String = text
        .lines()
        .filter(|l| crate::permissions::parse_line(l).ok().flatten().as_ref() != Some(line))
        .map(|l| format!("{l}\n"))
        .collect();
    write_whole(path, &kept).map_err(|e| format!("{}: {e}", path.display()))
}

/// Writes what a new server needs into `dir`: `server.toml`, `admins.txt`,
/// `permissions.txt` and the default resources. Leaves alone what is there, except bundled
/// resource files a newer build may update ([`crate::bundled`], unless
/// `update_resources` is off). Says what it did.
pub fn init(dir: &Path, update_resources: bool, empty_world: bool) -> Result<Vec<String>, String> {
    let mut did = Vec::new();
    let mut write = |path: PathBuf, text: &str| -> Result<(), String> {
        if path.exists() {
            did.push(format!("kept {}", path.display()));
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        did.push(format!("wrote {}", path.display()));
        Ok(())
    };
    write(dir.join("server.toml"), TEMPLATE)?;
    write(dir.join("admins.txt"), ADMINS_HEADER)?;
    write(dir.join("permissions.txt"), PERMISSIONS_HEADER)?;
    let resources = dir.join("resources");
    if empty_world {
        std::fs::create_dir_all(&resources).map_err(|e| format!("resources: {e}"))?;
        return Ok(did);
    }
    // A resource update that can't be done is said, not a failed init: the
    // Docker entrypoint runs init before every start, and the server must
    // still start (the update left the folder as it was).
    let r = match crate::bundled::update(&resources, larp_net::BUILD, DEFAULT_RESOURCES, crate::bundled::HISTORY, update_resources, crate::bundled::When::Init) {
        Ok(r) => r,
        Err(e) => {
            did.push(format!("resources: the default resources in {} were not updated: {e}", resources.display()));
            return Ok(did);
        }
    };
    for (path, _) in DEFAULT_RESOURCES {
        if crate::bundled::moved(&resources, path.split('/').next().unwrap_or(path)) {
            continue;
        }
        let at = resources.join(path).display().to_string();
        let has = |list: &[String]| list.iter().any(|p| p == path);
        did.push(if has(&r.written) {
            format!("wrote {at}")
        } else if has(&r.replaced) {
            format!("updated {at}")
        } else {
            format!("kept {at}")
        });
    }
    did.extend(r.summary(&resources, larp_net::BUILD).filter(|_| !r.replaced.is_empty() || !r.edited.is_empty() || r.newer));
    Ok(did)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::{CommandFactory, FromArgMatches};

    fn parse(line: &[&str]) -> (Args, ArgMatches) {
        let m = Args::command().get_matches_from(line);
        (Args::from_arg_matches(&m).unwrap(), m)
    }

    #[test]
    fn empty_world_parts_left_out_stay_on() {
        use larp_net::proto::EmptyParts as P;
        let c: Config = toml::from_str("empty_world = true\n").unwrap();
        assert!(c.empty_world_parts.is_none());
        let c: Config = toml::from_str("empty_world = true\n[empty_world_parts]\n").unwrap();
        assert_eq!(c.empty_world_parts.unwrap().bits(), P::ALL);
        let c: Config = toml::from_str(
            "empty_world = true\n[empty_world_parts]\nblock_weapon_wheel = false\nhide_map_icons = false\nhide_cash = true\n",
        )
        .unwrap();
        let bits = c.empty_world_parts.unwrap().bits();
        assert!(!bits.has(P::BLOCK_WEAPON_WHEEL) && !bits.has(P::HIDE_MAP_ICONS));
        assert!(bits.has(P::HIDE_CASH) && bits.has(P::HIDE_MAP_TABS) && bits.has(P::UNLIMITED_STAMINA));
        assert!(toml::from_str::<Config>("[empty_world_parts]\nhide_money = false\n").is_err(), "a misspelt part is refused");
        // The stock ATMs, rentals and trunk storage are parts too, on unless set off.
        assert!(bits.has(P::BLOCK_ATMS) && bits.has(P::BLOCK_RENTALS) && bits.has(P::BLOCK_CAR_STORAGE));
        let c: Config = toml::from_str("[empty_world_parts]\nblock_atms = false\nblock_car_storage = false\n").unwrap();
        let bits = c.empty_world_parts.unwrap().bits();
        assert!(!bits.has(P::BLOCK_ATMS) && !bits.has(P::BLOCK_CAR_STORAGE) && bits.has(P::BLOCK_RENTALS));
        // So are the lock-on interactions and the other world systems, each off on its own.
        assert!(bits.has(P::BLOCK_LOCKON) && bits.has(P::BLOCK_WORLD_SYSTEMS));
        let c: Config = toml::from_str("[empty_world_parts]\nblock_lockon = false\n").unwrap();
        let bits = c.empty_world_parts.unwrap().bits();
        assert!(!bits.has(P::BLOCK_LOCKON) && bits.has(P::BLOCK_WORLD_SYSTEMS) && bits.has(P::BLOCK_SHOPS));
        let c: Config = toml::from_str("[empty_world_parts]\nblock_world_systems = false\n").unwrap();
        let bits = c.empty_world_parts.unwrap().bits();
        assert!(!bits.has(P::BLOCK_WORLD_SYSTEMS) && bits.has(P::BLOCK_LOCKON) && bits.has(P::BLOCK_ATMS));
        // The personal vehicles part: on unless set off, on its own.
        assert!(bits.has(P::BLOCK_PERSONAL_VEHICLES));
        let c: Config = toml::from_str("[empty_world_parts]\nblock_personal_vehicles = false\n").unwrap();
        let bits = c.empty_world_parts.unwrap().bits();
        assert!(!bits.has(P::BLOCK_PERSONAL_VEHICLES) && bits.has(P::BLOCK_WORLD_SYSTEMS));
        // Every part in ALL has its own key.
        let keys = ["hide_cash", "hide_map_icons", "hide_map_tabs", "hide_story_feeds", "block_weapon_wheel"]
            .into_iter()
            .chain(["block_phone", "block_shops", "unlimited_stamina", "disable_focus", "unlock_doors"])
            .chain(["block_atms", "block_rentals", "block_car_storage", "block_lockon", "block_world_systems"])
            .chain(["block_personal_vehicles"]);
        let text: String = keys.map(|k| format!("{k} = false\n")).collect();
        let c: Config = toml::from_str(&format!("[empty_world_parts]\n{text}")).unwrap();
        assert_eq!(c.empty_world_parts.unwrap().bits().0, 0);
    }

    #[test]
    fn adult_content_is_off_until_the_owner_turns_it_on() {
        let on = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            a.adult_content
        };
        let server = ["sixm-server"];
        assert!(!on(&server, ""));
        assert!(!on(&server, TEMPLATE));
        assert!(!on(&server, "adult_content = false"));
        assert!(on(&server, "adult_content = true"));
        assert!(on(&["sixm-server", "--adult-content"], "adult_content = false"), "the flag wins");
    }

    #[test]
    fn game_atms_can_be_switched_off_without_an_empty_world() {
        let off = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            a.block_atms
        };
        let server = ["sixm-server"];
        assert!(!off(&server, ""), "servers keep the game's ATMs");
        assert!(!off(&server, TEMPLATE));
        assert!(off(&server, "block_atms = true"));
        assert!(!off(&server, "block_atms = false"));
        assert!(off(&["sixm-server", "--block-atms"], "block_atms = false"), "the flag wins");
    }

    #[test]
    fn the_games_peoples_punches_hurt_only_when_asked() {
        let hurt = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            a.npc_punches
        };
        let server = ["sixm-server"];
        assert!(!hurt(&server, ""), "servers stay as they were");
        assert!(!hurt(&server, TEMPLATE));
        assert!(hurt(&server, "npc_punches = true"));
        assert!(!hurt(&server, "npc_punches = false"));
        assert!(hurt(&["sixm-server", "--npc-punches"], "npc_punches = false"), "the flag wins");
    }

    #[test]
    fn game_cash_can_be_hidden_without_an_empty_world() {
        let hidden = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            a.hide_cash
        };
        let server = ["sixm-server"];
        assert!(!hidden(&server, ""), "servers keep the game's money shown");
        assert!(!hidden(&server, TEMPLATE));
        assert!(hidden(&server, "hide_cash = true"));
        assert!(!hidden(&server, "hide_cash = false"));
        assert!(hidden(&["sixm-server", "--hide-cash"], "hide_cash = false"), "the flag wins");
        assert!(!hidden(&server, "empty_world = true"), "the empty-world part is separate");
    }

    #[test]
    fn fluxer_settings_apply_and_a_secret_is_refused_in_the_file() {
        let key = "ab".repeat(32);
        let c: Config = toml::from_str(&format!("[fluxer]\nrequired = true\ntrust = [\"{key}\"]\n")).unwrap();
        let (mut a, m) = parse(&["sixm-server"]);
        apply(&mut a, &m, c);
        assert!(a.fluxer_required);
        assert_eq!(a.fluxer_trust, vec![key]);
        assert!(toml::from_str::<Config>("[fluxer]\nsecret = \"x\"\n").is_err(), "the secret only comes from the environment");
        assert!(toml::from_str::<Config>(TEMPLATE).is_ok());
    }

    #[test]
    fn a_discord_app_is_digits_or_stops_the_start() {
        let read = |t: &str| toml::from_str::<Config>(t).unwrap().discord();
        assert_eq!(read(""), Ok(None));
        let app = "[discord]\napp = \" 1374503052933075015 \"\n";
        assert_eq!(read(app), Ok(Some(1374503052933075015)));
        for bad in [
            "\"\"",
            "\"0\"",
            "\"+12\"",
            "\"12a\"",
            "\"99999999999999999999\"",
        ] {
            let said = read(&format!("[discord]\napp = {bad}\n")).unwrap_err();
            assert!(said.contains("[discord] app"), "{bad}");
        }
        assert!(toml::from_str::<Config>("[discord]\nname = \"x\"\n").is_err());
    }

    #[test]
    fn the_admin_tag_defaults_to_a_red_admin_and_bad_values_stop_the_start() {
        let none: Config = toml::from_str("").unwrap();
        let tag = none.admin_tag().unwrap();
        assert_eq!(tag, AdminTag::default());
        assert_eq!(
            (
                tag.enabled,
                tag.text.as_str(),
                tag.color,
                tag.brackets,
                tag.bold
            ),
            (true, "Admin", [230, 60, 60], true, false)
        );
        let set: Config = toml::from_str("[admin_tag]\nenabled = false\ntext = \" Dev \"\ncolor = \"#3080FF\"\nbrackets = false\nbold = true\n").unwrap();
        let tag = set.admin_tag().unwrap();
        assert_eq!(
            (
                tag.enabled,
                tag.text.as_str(),
                tag.color,
                tag.brackets,
                tag.bold
            ),
            (false, "Dev", [0x30, 0x80, 0xff], false, true)
        );
        assert_eq!(colour("Blue"), Some([80, 150, 255]));
        assert_eq!(colour("gray"), colour("grey"));
        for bad in ["\"#12345\"", "\"#gggggg\"", "\"crimson\""] {
            let c: Config = toml::from_str(&format!("[admin_tag]\ncolor = {bad}\n")).unwrap();
            assert!(c.admin_tag().unwrap_err().contains("color"), "{bad}");
        }
        for bad in ["\"\"", "\"   \"", "\"ABCDEFGHIJKLMNOPQ\""] {
            let c: Config = toml::from_str(&format!("[admin_tag]\ntext = {bad}\n")).unwrap();
            assert!(c.admin_tag().is_err(), "{bad}");
        }
        assert!(
            toml::from_str::<Config>("[admin_tag]\ncolour = \"red\"\n").is_err(),
            "an unknown key"
        );
    }

    #[test]
    fn convars_default_to_none_and_keep_each_value_as_text() {
        let none: Config = toml::from_str("").unwrap();
        assert_eq!(none.convars().unwrap(), Convars::default());
        let set: Config = toml::from_str(
            "[convars]\nsv_key = \"x\"\nmysql_connection_string = \"z\"\n[convars_players]\nname = \"Corner\"\ncap = 12\nrate = 1.5\nopen = true\n\"a.b:c-d\" = \"y\"\n",
        )
        .unwrap();
        let all = set.convars().unwrap().all();
        let got: Vec<(&str, &str)> = all.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(
            got,
            [
                ("a.b:c-d", "y"),
                ("cap", "12"),
                ("mysql_connection_string", "z"),
                ("name", "Corner"),
                ("open", "true"),
                ("rate", "1.5"),
                ("sv_key", "x")
            ]
        );
        assert!(
            toml::from_str::<Config>(TEMPLATE)
                .unwrap()
                .convars()
                .is_ok()
        );
        for bad in ["x = [1]", "x = { y = 1 }", "x = 2024-01-01"] {
            assert!(
                toml::from_str::<Config>(&format!("[convars]\n{bad}\n")).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn only_convars_players_may_reach_a_players_game() {
        // A name with no sv_ prefix in [convars] is still the server's alone.
        let set: Config = toml::from_str(
            "[convars]\nmysql_connection_string = \"secret\"\nsv_a = \"1\"\nshop = \"2\"\n[convars_players]\nopen = true\nmy_sv_d = \"6\"\nsv = \"4\"\n",
        )
        .unwrap();
        let convars = set.convars().unwrap();
        assert_eq!(convars.all().len(), 6);
        let public: Vec<String> = convars.public().into_keys().collect();
        assert_eq!(public, ["my_sv_d", "open", "sv"]);
        // No [convars_players] table: nothing is public, whatever [convars] holds.
        let none: Config = toml::from_str("[convars]\nshop = \"x\"\n").unwrap();
        assert!(none.convars().unwrap().public().is_empty());
        // A short or non-ASCII name must not panic the prefix test.
        assert!(!Convars::is_private("s") && !Convars::is_private("é"));
        assert!(Convars::is_private("sv_é"));
    }

    #[test]
    fn convars_players_refuses_an_sv_name_and_a_name_in_both_tables() {
        let check = |toml: &str| toml::from_str::<Config>(toml).unwrap().convars();
        for name in ["sv_a", "SV_B", "Sv_c"] {
            let e = check(&format!("[convars_players]\n{name} = \"hidden-value\"\n")).unwrap_err();
            assert!(e.contains(name) && e.contains("[convars]"), "{e}");
            assert!(!e.contains("hidden-value"), "{e}");
        }
        let e = check("[convars]\nshop = \"first-value\"\n[convars_players]\nshop = \"second-value\"\n").unwrap_err();
        assert!(e.contains("shop") && e.contains("both"), "{e}");
        assert!(!e.contains("first-value") && !e.contains("second-value"), "{e}");
        // The same name in another case is another name, as GetConvar reads it.
        assert!(check("[convars]\nShop = \"a\"\n[convars_players]\nshop = \"b\"\n").is_ok());
        // The name, value and count rules hold for the players' table too.
        assert!(check("[convars_players]\n\"a b\" = \"x\"\n").unwrap_err().contains("[convars_players]"));
        let value = "v".repeat(CONVAR_VALUE_MOST + 1);
        assert!(check(&format!("[convars_players]\nk = \"{value}\"\n")).is_err());
        let keys: String = (0..=CONVARS_MOST).map(|i| format!("k{i} = \"v\"\n")).collect();
        assert!(check(&format!("[convars_players]\n{keys}")).unwrap_err().contains("256"));
    }

    #[test]
    fn convars_over_a_limit_or_with_a_bad_name_stop_the_start() {
        let check = |toml: &str| toml::from_str::<Config>(toml).unwrap().convars();
        let name = "n".repeat(CONVAR_NAME_MOST);
        assert!(check(&format!("[convars]\n{name} = \"ok\"\n")).is_ok());
        let long = "n".repeat(CONVAR_NAME_MOST + 1);
        assert!(
            check(&format!("[convars]\n{long} = \"x\"\n"))
                .unwrap_err()
                .contains("[convars]")
        );
        for bad in ["\"\"", "\"a b\"", "\"a\\nb\"", "\"é\"", "\"a=b\""] {
            assert!(
                check(&format!("[convars]\n{bad} = \"x\"\n")).is_err(),
                "{bad}"
            );
        }
        let value = "v".repeat(CONVAR_VALUE_MOST);
        assert!(check(&format!("[convars]\nk = \"{value}\"\n")).is_ok());
        assert!(
            check(&format!("[convars]\nk = \"{value}v\"\n"))
                .unwrap_err()
                .contains("1024")
        );
        let keys = |n: usize| {
            (0..n)
                .map(|i| format!("k{i} = \"v\"\n"))
                .collect::<String>()
        };
        assert!(check(&format!("[convars]\n{}", keys(CONVARS_MOST))).is_ok());
        assert!(
            check(&format!("[convars]\n{}", keys(CONVARS_MOST + 1)))
                .unwrap_err()
                .contains("256")
        );
    }

    #[test]
    fn population_limits_and_overrides() {
        let (defaults, _) = parse(&["sixm-server"]);
        assert_eq!((defaults.traffic.value(), defaults.people.value()), (0.6, 1.0));
        for bad in ["-0.1", "1.001", "nan", "inf", "true", "'high'"] {
            assert!(toml::from_str::<Config>(&format!("traffic = {bad}")).is_err());
            assert!(bad.parse::<larp_net::proto::Density>().is_err());
        }
        let (mut args, flags) = parse(&["sixm-server", "--traffic", "0.25"]);
        apply(&mut args, &flags, toml::from_str("traffic = 1\npeople = 0").unwrap());
        assert_eq!((args.traffic.value(), args.people.value()), (0.25, 0.0));
    }

    #[test]
    fn max_wanted_settings_and_overrides() {
        let (defaults, _) = parse(&["sixm-server"]);
        assert!(!defaults.no_wanted);
        assert_eq!(defaults.max_wanted, larp_net::MAX_WANTED_LEVEL);

        let (mut a, m) = parse(&["sixm-server"]);
        apply(&mut a, &m, toml::from_str(TEMPLATE).unwrap());
        assert!(!a.no_wanted);
        assert_eq!(a.max_wanted, larp_net::MAX_WANTED_LEVEL);

        let (mut a, m) = parse(&["sixm-server"]);
        apply(
            &mut a,
            &m,
            toml::from_str("wanted = true\nmax_wanted = 3\n").unwrap(),
        );
        assert!(!a.no_wanted);
        assert_eq!(a.max_wanted, 3);

        for ok in [0u8, larp_net::MAX_WANTED_LEVEL] {
            let (mut a, m) = parse(&["sixm-server"]);
            apply(
                &mut a,
                &m,
                toml::from_str(&format!("max_wanted = {ok}\n")).unwrap(),
            );
            assert_eq!(a.max_wanted, ok);
        }

        let (mut a, m) = parse(&["sixm-server", "--no-wanted", "--max-wanted", "2"]);
        apply(
            &mut a,
            &m,
            toml::from_str("wanted = true\nmax_wanted = 4\n").unwrap(),
        );
        assert!(a.no_wanted);
        assert_eq!(a.max_wanted, 2);

        for bad in ["7", "-1", "256", "2.5", "true", "'high'"] {
            assert!(
                toml::from_str::<Config>(&format!("max_wanted = {bad}")).is_err(),
                "{bad}"
            );
        }
        assert!(
            toml::from_str::<Config>("max_wanted = 7")
                .err()
                .unwrap()
                .to_string()
                .contains("0 to 6")
        );
        assert!(
            Args::command()
                .try_get_matches_from(["sixm-server", "--max-wanted", "7"])
                .is_err()
        );
    }

    #[test]
    fn street_settings_default_to_the_new_street_and_server_toml_or_flags_change_them() {
        let street = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            (a.street_drivers, a.street_people, a.street_share_radius, a.street_copy_radius, !a.no_street_trim)
        };
        let server = ["sixm-server"];
        assert_eq!(street(&server, ""), (40, 90, 200, 200, true));
        assert_eq!(street(&server, TEMPLATE), (40, 90, 200, 200, true), "the template keeps the defaults");
        assert_eq!(street(&server, "street_drivers = 20\nstreet_people = 60\nstreet_share_radius = 150\nstreet_copy_radius = 250\nstreet_trim = false"),
            (20, 60, 150, 250, false));
        // The command line wins over the file.
        assert_eq!(street(&["sixm-server", "--street-drivers", "10", "--no-street-trim"], "street_drivers = 30\nstreet_trim = true"),
            (10, 90, 200, 200, false));
        for bad in ["street_drivers = 121", "street_people = 0", "street_share_radius = 49", "street_copy_radius = 401", "street_drivers = -1", "street_trim = 1"] {
            assert!(toml::from_str::<Config>(bad).is_err(), "{bad}");
        }
        for bad in [["--street-drivers", "121"], ["--street-people", "0"], ["--street-copy-radius", "10"]] {
            assert!(Args::command().try_get_matches_from(["sixm-server", bad[0], bad[1]]).is_err(), "{bad:?}");
        }
        // Nothing is sent while every one is the default; any other value sends all.
        let (a, _) = parse(&server);
        assert_eq!(crate::street_limits(&a), None);
        let (a, _) = parse(&["sixm-server", "--street-copy-radius", "120"]);
        assert_eq!(crate::street_limits(&a), Some(larp_net::proto::StreetLimits { copy_radius: 120, ..Default::default() }));
    }

    #[test]
    fn map_marks_per_resource_defaults_to_100_and_server_toml_raises_it() {
        let each = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            a.map_marks_per_resource
        };
        let server = ["sixm-server"];
        assert_eq!(each(&server, ""), 100);
        assert_eq!(each(&server, TEMPLATE), 100, "the template keeps the default");
        assert_eq!(each(&server, "map_marks_per_resource = 250"), 250);
        assert_eq!(each(&server, "map_marks_per_resource = 500"), 500);
        // The command line wins over the file.
        assert_eq!(each(&["sixm-server", "--map-marks-per-resource", "50"], "map_marks_per_resource = 250"), 50);
        for bad in ["0", "501", "-1", "70000", "2.5", "true"] {
            let e = toml::from_str::<Config>(&format!("map_marks_per_resource = {bad}")).err();
            assert!(e.is_some_and(|e| bad.contains(['.', 't']) || e.to_string().contains("1 to 500")), "{bad}");
        }
        for bad in ["0", "501"] {
            assert!(Args::command().try_get_matches_from(["sixm-server", "--map-marks-per-resource", bad]).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_icon_comes_from_the_file_unless_a_flag_says() {
        let c = || toml::from_str::<Config>("[list]\nicon = \"icon.png\"\n").unwrap();
        let (mut a, m) = parse(&["sixm-server"]);
        apply(&mut a, &m, c());
        assert_eq!(a.icon.as_deref(), Some("icon.png"));
        let (mut a, m) = parse(&["sixm-server", "--icon", "other.png"]);
        apply(&mut a, &m, c());
        assert_eq!(a.icon.as_deref(), Some("other.png"));
        let (mut a, m) = parse(&["sixm-server"]);
        apply(
            &mut a,
            &m,
            toml::from_str("[list]\nicon = \" \"\n").unwrap(),
        );
        assert!(a.icon.is_none(), "blank is no icon");
    }

    #[test]
    fn anticheat_defaults_off_and_flags_win() {
        let state = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            a.anticheat.unwrap_or_default()
        };
        assert_eq!(state(&["sixm-server"], ""), Anticheat::Off);
        assert_eq!(state(&["sixm-server"], TEMPLATE), Anticheat::Off);
        assert_eq!(state(&["sixm-server"], "anticheat = true\n"), Anticheat::Kick);
        assert_eq!(state(&["sixm-server"], "anticheat = \"kick\"\n"), Anticheat::Kick);
        assert_eq!(state(&["sixm-server"], "anticheat = \"on\"\n"), Anticheat::Kick);
        assert_eq!(state(&["sixm-server"], "anticheat = \"log\"\n"), Anticheat::Log);
        assert_eq!(state(&["sixm-server"], "anticheat = \"off\"\n"), Anticheat::Off);
        assert_eq!(state(&["sixm-server", "--anticheat"], "anticheat = false\n"), Anticheat::Kick);
        assert_eq!(state(&["sixm-server", "--anticheat", "log"], "anticheat = false\n"), Anticheat::Log);
        assert_eq!(state(&["sixm-server", "--anticheat=off"], "anticheat = \"log\"\n"), Anticheat::Off);
        assert!(toml::from_str::<Config>("anticheat = \"yes\"").is_err());
    }

    #[test]
    fn anticheat_ban_comes_from_the_file_and_the_flag_wins() {
        let ban = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            a.anticheat_ban
        };
        assert_eq!(ban(&["sixm-server"], ""), None);
        assert_eq!(ban(&["sixm-server"], TEMPLATE), None);
        assert_eq!(ban(&["sixm-server"], "anticheat_ban = \"30m\"\n").as_deref(), Some("30m"));
        assert_eq!(ban(&["sixm-server", "--anticheat-ban", "7d"], "anticheat_ban = \"30m\"\n").as_deref(), Some("7d"));
    }

    #[test]
    fn server_population_checks_seeds_relative_to_config_only_when_enabled() {
        let dir = std::env::temp_dir().join(format!("sixm-population-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let config = dir.join("server.toml");
        let settings = |s: &str| toml::from_str::<Config>(&format!("[server_population]\n{s}")).unwrap();
        assert!(settings("enabled = false").population(&config).unwrap().is_none());
        assert!(settings("enabled = true").population(&config).is_err());
        assert!(settings("enabled=true\ndiscover=true").population(&config).unwrap().is_some());
        assert!(settings("enabled=true\ndiscover=true\nseed_file='missing.json'").population(&config).is_err());
        assert!(settings("enabled=true\ndiscover=true\ntraffic_per_area=8").population(&config).is_err());
        let path = dir.join("world_spots_seed.json");
        std::fs::write(&path, r#"[{"kind":"road","pos":[1,2,3],"heading":5}]"#).unwrap();
        assert!(settings("enabled = true").population(&config).unwrap().is_some());
        assert!(settings("enabled = true\ntraffic_per_area = 0").population(&config).is_err());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn the_template_reads_and_flags_win() {
        let c: Config = toml::from_str(TEMPLATE).expect("the template is valid");
        let (mut a, m) = parse(&["sixm-server", "--max-players", "5"]);
        apply(&mut a, &m, c);
        assert_eq!(a.max_players, 5, "the flag wins");
        assert_eq!(a.bind, "0.0.0.0:30120");
        assert!(a.weather.is_none() && !a.no_ambient && a.list.is_none());
        assert!(!a.no_wanted, "wanted levels are on by default");

        let c: Config = toml::from_str("weather = \"rain\"\nambient = false\n[list]\nenabled = true\nname = \"x\"\ntags = [\"a\", \"b\"]\n").unwrap();
        let (mut a, m) = parse(&["sixm-server"]);
        apply(&mut a, &m, c);
        assert_eq!(a.weather.as_deref(), Some("rain"));
        assert!(a.no_ambient);
        assert!(!a.no_wanted, "no `wanted` line: on");
        assert_eq!(a.list.as_deref(), Some(larp_net::list::DEFAULT_LIST));
        assert_eq!((a.name.as_str(), a.tags.as_str()), ("x", "a,b"));

        assert!(toml::from_str::<Config>("bnid = \"x\"").is_err(), "a misspelt setting is an error, not ignored");
    }

    #[test]
    fn names_over_heads_stay_unless_the_file_or_a_flag_says_off() {
        let no_names = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            a.no_nameplates
        };
        let server = ["sixm-server"];
        assert!(!no_names(&server, ""));
        assert!(!no_names(&server, TEMPLATE), "the template leaves names on");
        assert!(!no_names(&server, "nameplates = true"));
        assert!(no_names(&server, "nameplates = false"));
        assert!(no_names(&["sixm-server", "--no-nameplates"], "nameplates = true"), "the flag wins");
        assert!(toml::from_str::<Config>("nameplates = 1").is_err());
    }

    #[test]
    fn street_police_stay_unless_the_file_or_a_flag_says_off() {
        let no_cops = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            a.no_cops
        };
        let server = ["sixm-server"];
        assert!(!no_cops(&server, ""));
        assert!(!no_cops(&server, TEMPLATE), "the template leaves the game's police on");
        assert!(!no_cops(&server, "cops = true"));
        assert!(no_cops(&server, "cops = false"));
        assert!(no_cops(&["sixm-server", "--no-cops"], "cops = true"), "the flag wins");
        assert!(toml::from_str::<Config>("cops = 1").is_err());
    }

    #[test]
    fn blocked_peds_are_the_hashes_the_file_names() {
        let listed = |text: &str| {
            let (mut a, m) = parse(&["sixm-server"]);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            a.blocked_peds
        };
        assert!(listed("").is_empty());
        assert!(listed(TEMPLATE).is_empty(), "the template hides no ped models");
        assert_eq!(listed("blocked_peds = [\"397adc12ac14eee3\", \"0x212d3bab98251ffb\"]"), ["397adc12ac14eee3", "0x212d3bab98251ffb"]);
        assert!(toml::from_str::<Config>("blocked_peds = true").is_err());
        let parsed = larp_net::proto::BlockedPeds::parse(&listed("blocked_peds = [\"397adc12ac14eee3\"]")).unwrap().unwrap();
        assert!(parsed.contains(0x397a_dc12_ac14_eee3));
        assert!(larp_net::proto::BlockedPeds::parse(&["guard".into()]).is_err());
    }

    #[test]
    fn wanted_levels_are_on_unless_the_file_or_a_flag_says_off() {
        let no_wanted = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            a.no_wanted
        };
        let server = ["sixm-server"];
        assert!(!no_wanted(&server, ""));
        assert!(!no_wanted(&server, TEMPLATE));
        assert!(!no_wanted(&server, "wanted = true"));
        assert!(no_wanted(&server, "wanted = false"));
        assert!(no_wanted(&["sixm-server", "--no-wanted"], "wanted = true"), "the flag wins");
        assert!(toml::from_str::<Config>("wanted = 1").is_err());
    }

    #[test]
    fn car_catch_up_is_on_and_foot_clock_blend_off_unless_the_file_or_a_flag_says_otherwise() {
        let on = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            (!a.no_car_catch_up, a.foot_clock_blend)
        };
        let server = ["sixm-server"];
        assert_eq!(on(&server, ""), (true, false), "as before unless asked");
        assert_eq!(on(&server, TEMPLATE), (true, false));
        assert_eq!(on(&server, "car_catch_up = false"), (false, false));
        assert_eq!(on(&server, "foot_clock_blend = true"), (true, true));
        assert_eq!(on(&server, "car_catch_up = true\nfoot_clock_blend = false"), (true, false));
        assert_eq!(
            on(&["sixm-server", "--no-car-catch-up", "--foot-clock-blend"], "car_catch_up = true"),
            (false, true),
            "the flag wins"
        );
        assert!(toml::from_str::<Config>("car_catch_up = 1").is_err());
    }

    #[test]
    fn an_empty_tank_stops_the_engine_only_when_the_file_or_a_flag_says_so() {
        let on = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            a.fuel_empty_stops_engine
        };
        let server = ["sixm-server"];
        assert!(!on(&server, ""), "engines run on as before unless asked");
        assert!(!on(&server, TEMPLATE));
        assert!(on(&server, "fuel_empty_stops_engine = true"));
        assert!(!on(&server, "fuel_empty_stops_engine = false"));
        assert!(on(&["sixm-server", "--fuel-empty-stops-engine"], "fuel_empty_stops_engine = false"), "the flag wins");
        assert!(toml::from_str::<Config>("fuel_empty_stops_engine = 1").is_err());
    }

    #[test]
    fn sync_is_read_and_kept_within_reason() {
        let read = |text: &str| {
            let (mut a, m) = parse(&["sixm-server"]);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            (a.sync.distance, a.sync.scope_players)
        };
        let usual = larp_net::server::SyncOptions::default();
        assert_eq!(read(""), (usual.distance, 0));
        assert_eq!(read(TEMPLATE), (usual.distance, 0));
        assert_eq!(read("[sync]\ndistance = 300\nstreet_scope = 64"), (300.0, 64));
        assert_eq!(read("[sync]\nstreet_scope = true"), (usual.distance, 0));
        assert_eq!(read("[sync]\nstreet_scope = false"), (usual.distance, usize::MAX));
        for bad in ["distance = 49", "distance = 2001", "distance = nan", "distance = \"far\"", "street_scope = -1", "street_scope = \"on\"", "far = 1"] {
            assert!(toml::from_str::<Config>(&format!("[sync]\n{bad}")).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_idle_heartbeat_is_on_unless_the_file_or_a_flag_says_off() {
        let off = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            a.no_idle_heartbeat
        };
        let server = ["sixm-server"];
        assert!(!off(&server, ""));
        assert!(!off(&server, TEMPLATE));
        assert!(!off(&server, "idle_heartbeat = true"));
        assert!(off(&server, "idle_heartbeat = false"));
        assert!(off(&["sixm-server", "--no-idle-heartbeat"], "idle_heartbeat = true"), "the flag wins");
        assert!(toml::from_str::<Config>("idle_heartbeat = \"off\"").is_err());
    }

    #[test]
    fn explosions_are_off_unless_the_file_or_a_flag_turns_them_on() {
        let read = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            (a.explosions, a.explosion_kinds)
        };
        let server = ["sixm-server"];
        assert_eq!(read(&server, ""), (false, None));
        assert_eq!(read(&server, TEMPLATE), (false, None));
        assert_eq!(read(&server, "explosions = true"), (true, None));
        assert_eq!(read(&server, "explosions = false"), (false, None));
        assert!(read(&["sixm-server", "--explosions"], "explosions = false").0, "the flag wins");
        assert_eq!(read(&server, "explosion_kinds = [0, 7]"), (false, Some(vec![0, 7])));
        assert!(toml::from_str::<Config>("explosions = \"no\"").is_err());
        assert!(toml::from_str::<Config>("explosion_kinds = [300]").is_err(), "a kind is 0 to 255");
    }

    #[test]
    fn script_explosions_are_off_unless_the_file_or_a_flag_turns_them_on() {
        let read = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            (a.script_explosions, a.explosions)
        };
        let server = ["sixm-server"];
        assert_eq!(read(&server, ""), (false, false));
        assert_eq!(read(&server, TEMPLATE), (false, false));
        assert_eq!(
            read(&server, "script_explosions = true"),
            (true, false),
            "apart from players' weapons"
        );
        assert!(
            read(
                &["sixm-server", "--script-explosions"],
                "script_explosions = false"
            )
            .0,
            "the flag wins"
        );
        assert!(toml::from_str::<Config>("script_explosions = 1").is_err());
    }

    #[test]
    fn compact_voice_is_on_unless_the_file_or_a_flag_says_off() {
        let off = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            a.no_compact_voice
        };
        let server = ["sixm-server"];
        assert!(!off(&server, ""));
        assert!(!off(&server, TEMPLATE));
        assert!(!off(&server, "compact_voice = true"));
        assert!(off(&server, "compact_voice = false"));
        assert!(off(&["sixm-server", "--no-compact-voice"], "compact_voice = true"), "the flag wins");
        assert!(toml::from_str::<Config>("compact_voice = \"no\"").is_err());
    }

    #[test]
    fn build_settings_follow_the_release_then_the_file_then_flags() {
        let settings = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            (a.min_build, a.old_builds)
        };
        let file = "min_build = 1\nold_builds = \"refuse\"";
        let server = ["sixm-server"];
        assert_eq!(settings(&server, ""), (larp_net::BUILD, OldBuilds::Warn));
        assert_eq!(settings(&server, TEMPLATE), (larp_net::BUILD, OldBuilds::Warn));
        assert_eq!(settings(&server, file), (1, OldBuilds::Refuse));
        assert_eq!(settings(&["sixm-server", "--min-build", "0", "--old-builds", "warn"], file), (0, OldBuilds::Warn));
        assert!(toml::from_str::<Config>("old_builds = \"block\"").is_err());
        assert!(toml::from_str::<Config>("min_build = -1").is_err());
    }

    #[test]
    fn one_build_for_everyone_unless_the_host_chose_older_ones() {
        let same = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            same_build(&a, &m)
        };
        let server = ["sixm-server"];
        assert!(same(&server, ""));
        assert!(same(&server, TEMPLATE), "a new server lets in its own build only");
        assert!(!same(&server, "same_build = false"));
        // Choosing older builds, in the file or by flag, keeps them welcome.
        assert!(!same(&server, "min_build = 0"));
        assert!(!same(&["sixm-server", "--min-build", "190"], ""));
        assert!(same(&server, "min_build = 190\nsame_build = true"), "unless both are set");
        assert!(same(&["sixm-server", "--same-build", "true"], "same_build = false"), "the flag wins");
        assert!(!same(&["sixm-server", "--same-build", "false"], "same_build = true"));
        assert!(same(&["sixm-server", "--same-build", "true"], "min_build = 0"));
        assert!(toml::from_str::<Config>("same_build = \"yes\"").is_err());
    }

    #[test]
    fn who_can_join_is_settled_by_flag_then_file() {
        let of = |line: &[&str], text: &str| {
            let (mut a, m) = parse(line);
            apply(&mut a, &m, toml::from_str(text).unwrap());
            a.settle();
            (a.who, a.list.is_some())
        };
        let me = ["sixm-server"];
        assert_eq!(of(&me, "who = \"everyone\""), (Some(Who::Everyone), true));
        assert_eq!(of(&me, "who = \"friends\"\n[list]\nenabled = true"), (Some(Who::Friends), false));
        assert_eq!(of(&me, "[list]\nenabled = true"), (Some(Who::Everyone), true), "an older file");
        assert_eq!(of(&me, ""), (None, false), "never said");
        assert_eq!(of(&me, "who = \"private\"\n[list]\nenabled = true"), (Some(Who::Friends), false));
        assert_eq!(of(&["sixm-server", "--who", "private"], "who = \"everyone\""), (Some(Who::Friends), false));
        assert_eq!(of(&["sixm-server", "--who", "home"], "who = \"everyone\""), (Some(Who::Home), false));
        assert_eq!(of(&["sixm-server", "--list"], "who = \"home\""), (Some(Who::Everyone), true));
        assert_eq!(of(&["sixm-server", "--who", "everyone"], ""), (Some(Who::Everyone), true));
        assert_eq!(of(&me, TEMPLATE), (Some(Who::Home), false));
    }

    #[test]
    fn who_and_the_name_are_saved_in_place() {
        let dir = std::env::temp_dir().join(format!("sixm-who-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("server.toml");
        let odd = "Bob's \"best\" \\ server";
        for before in [TEMPLATE, "bind = \"0.0.0.0:1\"\n", "[list]\nenabled = true\nname = \"old\"\n"] {
            std::fs::write(&f, before).unwrap();
            save(&f, Who::Friends, Some(odd)).unwrap();
            save(&f, Who::Everyone, None).unwrap();
            let c = read(&f, true).unwrap().unwrap();
            assert_eq!((c.who, c.list.name.as_deref()), (Some(Who::Everyone), Some(odd)));
        }
        std::fs::write(&f, TEMPLATE).unwrap();
        save(&f, Who::Home, None).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), TEMPLATE.replace("\r\n", "\n"), "nothing else moves");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_is_written_whole_or_not_at_all() {
        let dir = std::env::temp_dir().join(format!("sixm-whole-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("server.toml");
        std::fs::write(&f, "before").unwrap();
        write_whole(&f, "after").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "after");
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            1,
            "nothing is left beside it"
        );
        // A half file a run that died between the two steps left behind is no reason to refuse.
        let beside = dir.join("server.toml.new");
        std::fs::write(&beside, "hal").unwrap();
        write_whole(&f, "third").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "third");
        assert!(!beside.exists());
        // Where the rename cannot land, the old file stays and nothing is left behind.
        let blocked = dir.join("blocked");
        std::fs::create_dir_all(blocked.join("inside")).unwrap();
        assert!(write_whole(&blocked, "no").is_err());
        assert!(!dir.join("blocked.new").exists());
        assert!(blocked.join("inside").exists());
        // The admins file goes the same way: an admin added, the file whole, nothing beside it.
        let admins = dir.join("admins.txt");
        add_admin(&admins, "abc123", "Ada").unwrap();
        add_admin(&admins, "def456", "Grace").unwrap();
        remove_admin(&admins, "abc123").unwrap();
        assert_eq!(
            read_admins(&admins).into_iter().collect::<Vec<_>>(),
            ["def456"]
        );
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            3,
            "the settings, the blocked folder and the admins file"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_file_another_process_holds_is_written_once_it_lets_go() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("sixm-held-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("server.toml");
        std::fs::write(&f, "before").unwrap();
        // Another process holding the old file without sharing, as a virus scanner does for a moment.
        let held = f.clone();
        let other = std::thread::spawn(move || {
            let _open = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&held)
                .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(150));
        });
        std::thread::sleep(std::time::Duration::from_millis(30));
        write_whole(&f, "after").unwrap();
        other.join().unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "after");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every resource in the repository is one a new server gets, with all its
    /// files: not its tests, its notes or what it saved while running here.
    #[test]
    fn every_resource_is_a_default_one() {
        fn files(dir: &Path, root: &Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if path.is_dir() {
                    if name != "tests" {
                        files(&path, root, found);
                    }
                } else if name != "store.json" && (name != "README.md" || dir == root) {
                    found.push(path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources");
        let mut found = Vec::new();
        files(&root, &root, &mut found);
        found.sort();
        let mut given: Vec<String> = DEFAULT_RESOURCES.iter().map(|(path, _)| (*path).to_owned()).collect();
        given.sort();
        assert_eq!(given, found, "DEFAULT_RESOURCES and resources/ differ");
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("optional");
        found.clear();
        files(&root, &root, &mut found);
        found.sort();
        let mut optional: Vec<String> =
            ONLINE.iter().map(|(path, _)| (*path).to_owned()).filter(|p| !p.starts_with("wallet/")).collect();
        optional.sort();
        assert_eq!(optional, found, "ONLINE and optional/ differ");
    }

    #[test]
    fn admin_edits_preserve_unreadable_files() {
        let dir = std::env::temp_dir().join(format!("sixm-admin-edit-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let f = dir.join("admins.txt");
        remove_admin(&f, "ab12").unwrap();
        assert!(!f.exists());
        add_admin(&f, "ab12", "").unwrap();
        assert!(read_admins(&f).contains("ab12"));
        let original = b"ab12\n# \xff\n";
        std::fs::write(&f, original).unwrap();
        assert!(add_admin(&f, "cd34", "").is_err());
        assert_eq!(std::fs::read(&f).unwrap().as_slice(), original);
        assert!(remove_admin(&f, "ab12").is_err());
        assert_eq!(std::fs::read(&f).unwrap().as_slice(), original);
        std::fs::remove_file(f).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn admins_count_whichever_way_windows_saved_the_file() {
        let dir = std::env::temp_dir().join(format!("sixm-admins-saved-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let f = dir.join("admins.txt");
        let both = HashSet::from(["ab12".to_owned(), "cd34".to_owned()]);
        let utf16 = |s: &str| -> Vec<u8> { s.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        let marked = "\u{feff}ab12  # José\r\ncd34\r\n";
        let appended = [b"ab12\r\n".to_vec(), utf16("cd34  # José\r\n")].concat();
        for (how, saved) in [
            ("ANSI", b"ab12  # Jos\xe9\r\ncd34\r\n".to_vec()),
            ("UTF-8 with a mark", marked.into()),
            ("PowerShell's >", utf16(marked)),
            ("PowerShell's >>", appended),
        ] {
            std::fs::write(&f, saved).unwrap();
            assert_eq!(read_admins(&f), both, "{how}");
        }
        // Taken out of the file too, or they'd be back at the next start.
        std::fs::write(&f, marked).unwrap();
        remove_admin(&f, "ab12").unwrap();
        assert_eq!(read_admins(&f), HashSet::from(["cd34".to_owned()]));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn empty_world_init_leaves_resources_under_owner_control() {
        let dir = std::env::temp_dir().join(format!("sixm-init-empty-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        init(&dir, true, true).unwrap();
        let resources = dir.join("resources");
        assert_eq!(std::fs::read_dir(&resources).unwrap().count(), 0);
        let custom = resources.join("custom");
        std::fs::create_dir(&custom).unwrap();
        let script = custom.join("server.luau");
        std::fs::write(&script, "-- custom resource").unwrap();
        init(&dir, true, true).unwrap();
        assert_eq!(std::fs::read_dir(&resources).unwrap().count(), 1);
        assert_eq!(std::fs::read_to_string(&script).unwrap(), "-- custom resource");
        std::fs::remove_file(script).unwrap();
        std::fs::remove_dir(custom).unwrap();
        std::fs::remove_dir(resources).unwrap();
        std::fs::remove_file(dir.join("server.toml")).unwrap();
        std::fs::remove_file(dir.join("admins.txt")).unwrap();
        std::fs::remove_file(dir.join("permissions.txt")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn init_and_admins() {
        let dir = std::env::temp_dir().join(format!("sixm-init-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let did = init(&dir, true, false).unwrap();
        assert!(did.iter().all(|d| d.starts_with("wrote")), "{did:?}");
        assert!(dir.join("resources/chat/client.luau").exists());
        assert!(dir.join("resources/voice/server.luau").exists());
        assert!(dir.join("resources/peds/server.luau").exists());
        assert!(dir.join("resources/playerblips/client.luau").exists());
        assert!(dir.join("resources/world/server.luau").exists());
        assert!(dir.join("resources/race/server.luau").exists());
        assert!(dir.join("resources/roster/client.luau").exists());
        assert!(dir.join("resources/roster/ui/roster.js").exists());
        // Only comments: a new server grants nothing beyond the admins.
        let (perms, warnings) = crate::permissions::Permissions::load(&dir.join("permissions.txt"));
        assert!(warnings.is_empty() && perms.list_principals().is_empty() && perms.list_aces().len() == 1, "{warnings:?}");
        assert!(init(&dir, true, false).unwrap().iter().all(|d| d.starts_with("kept")), "a second init changes nothing");
        // The Docker entrypoint runs init on every start: a host's edits must survive it.
        let edited = "max_players = 5\n";
        std::fs::write(dir.join("server.toml"), edited).unwrap();
        std::fs::write(dir.join("resources/chat/client.luau"), "-- mine\n").unwrap();
        init(&dir, true, false).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("server.toml")).unwrap(), edited);
        assert_eq!(std::fs::read_to_string(dir.join("resources/chat/client.luau")).unwrap(), "-- mine\n");
        // A resource update that can't be done doesn't fail init (Docker runs it before every start).
        std::fs::remove_file(dir.join("resources/chat/server.luau")).unwrap();
        std::fs::create_dir_all(dir.join("resources/chat/server.luau/x")).unwrap();
        let did = init(&dir, true, false).unwrap();
        assert!(did.iter().any(|d| d.contains("were not updated") && d.contains("can't read")), "{did:?}");
        std::fs::remove_dir_all(dir.join("resources/chat/server.luau")).unwrap();

        let admins = dir.join("admins.txt");
        assert!(read_admins(&admins).is_empty());
        add_admin(&admins, "ab12", "alice").unwrap();
        add_admin(&admins, "cd34", "bob").unwrap();
        assert_eq!(read_admins(&admins), HashSet::from(["ab12".to_owned(), "cd34".to_owned()]));
        remove_admin(&admins, "ab12").unwrap();
        assert_eq!(read_admins(&admins), HashSet::from(["cd34".to_owned()]));
        // A Fluxer account is a line of its own, kept and taken out the same way.
        add_admin(&admins, "fluxer:42", "Fluxer account").unwrap();
        assert!(read_admins(&admins).contains("fluxer:42"));
        remove_admin(&admins, "fluxer:42").unwrap();
        add_admin(&admins, "fluxer:43", "Sam\nfluxer:44").unwrap();
        assert!(!read_admins(&admins).contains("fluxer:44"), "a name makes no admin");
        remove_admin(&admins, "fluxer:43").unwrap();
        assert_eq!(read_admins(&admins), HashSet::from(["cd34".to_owned()]));
        assert!(std::fs::read_to_string(&admins).unwrap().starts_with("# The players"), "the header stays");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
