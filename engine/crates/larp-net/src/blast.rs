//! Explosions shared between games: a blast one player's weapon made is shown on the
//! others' screens.
//!
//! Only the game whose weapon made it says so ([`crate::proto::ClientMsg::Explosion`]); the
//! server checks it ([`check`]), lets the scripts cancel it, and passes it on
//! ([`crate::proto::ServerMsg::Explosion`]) to the games near it that take blasts. Those show
//! it without damage: the damage it did still comes as an [`crate::proto::Impact`] from the
//! game that saw it hit, as for bullets.
//!
//! Negotiated per connection without a feature bit (the word is full): after joining, a game
//! that shows blasts says [`READY`]; the server answers [`EVENT`] with `[true]` (blasts on) or
//! `[false]`. A game sends none before `[true]`, and the server sends none to a game that did
//! not say [`READY`], so neither side ever gets a message it cannot read.
//!
//! Blasts the scripts make go the same way. A game's script blast ([`Blast::script`]) is sent
//! only when the answer's second boolean is `true` (`script_explosions` on); an older server
//! sends no second one, so it never gets the field. The server passes it on without the field,
//! so an older game reads it as any other. A blast the server's scripts make
//! ([`check_made`]) comes from player 0, in the message every game that said [`READY`] reads.
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Argument-free, from a game that shows others' blasts: said once a connection is up.
/// An older server passes it to its scripts and never answers.
pub const READY: &str = "sixm:blast:ok";
/// The server's answer to [`READY`]: one boolean, whether this server takes and passes on
/// blasts. Server scripts may not send it.
pub const EVENT: &str = "sixm:blast";

/// The game's explosion kinds a server takes by default: 0 frag grenade, 1 sticky bomb,
/// 2 molotov, 53 flash grenade (reported for this title, not all checked here). A server
/// takes others with `explosion_kinds` in its server.toml.
pub const DEFAULT_KINDS: [u8; 4] = [0, 1, 2, 53];

/// Blasts a player may send at once, and how fast more come back (4 a second).
pub const LIMIT: crate::server::Limit = crate::server::Limit {
    burst: 4.0,
    every: Duration::from_millis(250),
};

/// How far (m) from its sender's last place a blast of a thrown weapon (or of no weapon
/// known) may be.
pub const THROWN_REACH: f32 = 80.0;
/// How far (m) from its sender's last place a launcher's blast may be: as far as a bullet.
pub const LAUNCHER_REACH: f32 = 300.0;
/// The launchers' weapon hashes (seen on a server 2026-12-17, group 0x992827F7).
pub const LAUNCHERS: [u64; 2] = [0x1fef_3cbd, 0x5ddf_8e20];
/// A blast may still reach as far as a launcher's this long after its sender's states last showed
/// one. The game ties a blast to a shot up to 30 s old (`ARMED_FOR` in the mod's `blasts`), and the
/// launcher may be put away by then; the rest is for a slow line.
pub const LAUNCHER_SEEN: Duration = Duration::from_secs(40);
/// The largest scale and camera shake passed on.
pub const MOST_SCALE: f32 = 4.0;
/// Script blasts a player may send at once, and how fast more come back (2 a second): apart
/// from [`LIMIT`], so a script cannot use up a player's grenades.
pub const SCRIPT_LIMIT: crate::server::Limit = crate::server::Limit {
    burst: 4.0,
    every: Duration::from_millis(500),
};
/// How far (m) from its sender's last place a blast their game's scripts made may be.
pub const SCRIPT_REACH: f32 = 150.0;
/// Blasts the server's scripts may make at once, all resources together, and how fast more
/// come back (4 a second).
pub const MADE_LIMIT: crate::server::Limit = crate::server::Limit {
    burst: 8.0,
    every: Duration::from_millis(250),
};
/// The farthest from the middle of the world (m) a server-made blast may be, on each axis.
pub const WORLD: f32 = 100_000.0;

/// One blast, as its maker's game saw it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Blast {
    /// The game's explosion kind.
    pub kind: u8,
    /// Where, in the world.
    pub at: [f32; 3],
    /// Its damage scale where it was made (1: the weapon's own). Others show it without damage.
    #[serde(default = "one")]
    pub scale: f32,
    /// Heard.
    #[serde(default = "yes")]
    pub audible: bool,
    /// Not seen (only heard and felt).
    #[serde(default)]
    pub invisible: bool,
    /// How much it shakes the camera.
    #[serde(default = "one")]
    pub shake: f32,
    /// The weapon that made it; 0 for none known.
    #[serde(default)]
    pub weapon: u64,
    /// A script in its sender's game made it, not a weapon. Sent only to a server that said it
    /// takes them (see the module note), and never passed on.
    #[serde(default, skip_serializing_if = "is_false")]
    pub script: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn one() -> f32 {
    1.0
}

fn yes() -> bool {
    true
}

impl Blast {
    /// A blast of `kind` at `at` by `weapon`, as a weapon makes it.
    pub fn of(kind: u8, at: [f32; 3], weapon: u64) -> Blast {
        Blast {
            kind,
            at,
            scale: 1.0,
            audible: true,
            invisible: false,
            shake: 1.0,
            weapon,
            script: false,
        }
    }
}

/// What a server does with blasts (`explosions` and `explosion_kinds` in server.toml).
#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    /// Taken and passed on at all.
    pub on: bool,
    /// The kinds taken.
    pub kinds: Vec<u8>,
    /// Blasts the scripts make are passed on too (`script_explosions`): a game's, and the
    /// server's own. Apart from [`Rules::on`].
    pub scripts: bool,
}

/// Off unless the host turns them on: the game's replay of a blast ([`Blast::scale`] 0 where
/// it is shown) is not yet confirmed to do no damage for every kind.
impl Default for Rules {
    fn default() -> Self {
        Rules {
            on: false,
            kinds: DEFAULT_KINDS.to_vec(),
            scripts: false,
        }
    }
}

/// Why a blast was not passed on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    /// The server takes none.
    Off,
    /// Not a kind this server takes.
    Kind(u8),
    NotANumber,
    /// The sender has no known place, or watches someone unseen.
    Unplaced,
    /// This far (m) from the sender.
    TooFar(f32),
    /// Out of the world ([`WORLD`]).
    OutOfWorld,
    /// More than [`MADE_LIMIT`] allows.
    TooMany,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Off => f.write_str("explosions are off"),
            Refusal::OutOfWorld => f.write_str("out of the world"),
            Refusal::TooMany => f.write_str("too many at once"),
            Refusal::Kind(k) => write!(f, "kind {k} is not taken (explosion_kinds in server.toml)"),
            Refusal::NotANumber => f.write_str("not a number"),
            Refusal::Unplaced => f.write_str("no place known for its sender"),
            Refusal::TooFar(d) => write!(f, "{d:.0} m from its sender"),
        }
    }
}

/// How far from its sender a blast of `weapon` may be.
pub fn reach(weapon: u64) -> f32 {
    if LAUNCHERS.contains(&weapon) {
        LAUNCHER_REACH
    } else {
        THROWN_REACH
    }
}

/// Whether the server passes on `blast` from a sender last at `sender` (`None`: not known, or
/// out of sight), and the blast as it goes on (scale and shake within bounds). `launcher`: how
/// long ago the sender's states last showed one, if ever. The blast's own weapon is only its
/// game's word, so a launcher's reach takes both. A script's blast needs `script_explosions`
/// and may be [`SCRIPT_REACH`] away; it goes on with no weapon (the mark is for the scripts,
/// [`passed_on`] leaves it off).
pub fn check(
    rules: &Rules,
    sender: Option<[f32; 3]>,
    launcher: Option<Duration>,
    blast: &Blast,
) -> Result<Blast, Refusal> {
    if !(if blast.script {
        rules.scripts
    } else {
        rules.on
    }) {
        return Err(Refusal::Off);
    }
    let mut out = bounded(rules, blast)?;
    let Some(from) = sender else {
        return Err(Refusal::Unplaced);
    };
    let most = match launcher {
        _ if blast.script => SCRIPT_REACH,
        Some(ago) if ago <= LAUNCHER_SEEN => reach(blast.weapon),
        _ => THROWN_REACH,
    };
    let far = distance(from, blast.at);
    if far > most {
        return Err(Refusal::TooFar(far));
    }
    if out.script {
        out.weapon = 0;
    }
    Ok(out)
}

/// `blast` as the other games are sent it: without the script's mark, which a game from
/// before it never saw.
pub fn passed_on(blast: Blast) -> Blast {
    Blast {
        script: false,
        ..blast
    }
}

/// Whether the server's scripts may make `blast` (`script_explosions` and the kinds), and the
/// blast as it goes on: from no weapon, shake within bounds, and a damage scale of 0, as every
/// game shows it.
pub fn check_made(rules: &Rules, blast: &Blast) -> Result<Blast, Refusal> {
    if !rules.scripts {
        return Err(Refusal::Off);
    }
    let mut out = bounded(rules, blast)?;
    if out.at.iter().any(|v| v.abs() > WORLD) {
        return Err(Refusal::OutOfWorld);
    }
    out.scale = 0.0;
    out.weapon = 0;
    out.script = false;
    Ok(out)
}

/// A kind taken, with numbers only, scale and shake brought within bounds.
fn bounded(rules: &Rules, blast: &Blast) -> Result<Blast, Refusal> {
    if !rules.kinds.contains(&blast.kind) {
        return Err(Refusal::Kind(blast.kind));
    }
    if !blast
        .at
        .iter()
        .chain([&blast.scale, &blast.shake])
        .all(|v| v.is_finite())
    {
        return Err(Refusal::NotANumber);
    }
    let mut out = *blast;
    out.scale = out.scale.clamp(0.0, MOST_SCALE);
    out.shake = out.shake.clamp(0.0, MOST_SCALE);
    Ok(out)
}

/// A rate as a [`crate::server::Limit`] sets it: `burst` at once, one more back each `every`.
#[derive(Clone, Copy, Debug)]
pub struct Bucket {
    limit: crate::server::Limit,
    left: f32,
    at: Instant,
}

impl Bucket {
    /// Full at `now`.
    pub fn new(limit: crate::server::Limit, now: Instant) -> Bucket {
        Bucket {
            limit,
            left: limit.burst,
            at: now,
        }
    }

    /// Takes one at `now`, if there is one.
    pub fn take(&mut self, now: Instant) -> bool {
        let grown = now.saturating_duration_since(self.at).as_secs_f32()
            / self.limit.every.as_secs_f32().max(0.001);
        self.left = (self.left + grown).min(self.limit.burst);
        self.at = self.at.max(now);
        if self.left >= 1.0 {
            self.left -= 1.0;
            true
        } else {
            false
        }
    }
}

/// Whether a player last at `place` is shown `blast`: within [`crate::server::RELEVANT`].
pub fn shown_to(place: Option<[f32; 3]>, blast: &Blast) -> bool {
    place.is_some_and(|p| distance(p, blast.at) <= crate::server::RELEVANT)
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{ClientMsg, ServerMsg};

    const GRENADE: u64 = 0xc24e_18bf;

    #[test]
    fn a_blast_goes_there_and_back() {
        let b = Blast {
            kind: 53,
            at: [1.5, -2.0, 30.25],
            scale: 0.5,
            audible: false,
            invisible: true,
            shake: 2.0,
            weapon: GRENADE,
            script: false,
        };
        let up = ClientMsg::Explosion { blast: b };
        let wire = serde_json::to_string(&up).unwrap();
        assert_eq!(serde_json::from_str::<ClientMsg>(&wire).unwrap(), up);
        let down = ServerMsg::Explosion { from: 7, blast: b };
        let wire = serde_json::to_string(&down).unwrap();
        assert_eq!(serde_json::from_str::<ServerMsg>(&wire).unwrap(), down);
    }

    #[test]
    fn a_bare_blast_takes_the_weapons_defaults() {
        let m: ClientMsg =
            serde_json::from_str(r#"{"t":"explosion","blast":{"kind":0,"at":[1,2,3]}}"#).unwrap();
        assert_eq!(
            m,
            ClientMsg::Explosion {
                blast: Blast::of(0, [1., 2., 3.], 0)
            }
        );
    }

    /// An older reader does not know the message: it is never sent to one (see the module
    /// note), and the server's answer to READY is a plain event an older game passes on.
    #[test]
    fn older_readers_never_see_it() {
        #[derive(Deserialize)]
        #[serde(tag = "t", rename_all = "snake_case")]
        #[allow(dead_code)]
        enum Older {
            Event {
                name: String,
                args: Vec<serde_json::Value>,
            },
        }
        let wire = serde_json::to_string(&ServerMsg::Explosion {
            from: 1,
            blast: Blast::of(0, [0.; 3], 0),
        })
        .unwrap();
        assert!(
            serde_json::from_str::<Older>(&wire).is_err(),
            "so it must never be sent to an older game"
        );
        let answer = serde_json::to_string(&ServerMsg::Event {
            name: EVENT.into(),
            args: vec![true.into()],
        })
        .unwrap();
        assert!(serde_json::from_str::<Older>(&answer).is_ok());
    }

    /// A script's mark goes on the wire only when set, and a blast without it (an older
    /// game's) is a weapon's. The answer's second boolean is one more argument of an event an
    /// older game reads by its first.
    #[test]
    fn a_scripts_mark_is_sent_only_when_set() {
        let plain = Blast::of(1, [1.0, 2.0, 3.0], 0);
        let wire = serde_json::to_string(&ClientMsg::Explosion { blast: plain }).unwrap();
        assert!(!wire.contains("script"), "{wire}");
        let marked = Blast {
            script: true,
            ..plain
        };
        let wire = serde_json::to_string(&ClientMsg::Explosion { blast: marked }).unwrap();
        assert!(wire.contains(r#""script":true"#), "{wire}");
        assert_eq!(
            serde_json::from_str::<ClientMsg>(&wire).unwrap(),
            ClientMsg::Explosion { blast: marked }
        );
        let answer: serde_json::Value = serde_json::to_value(ServerMsg::Event {
            name: EVENT.into(),
            args: vec![false.into(), true.into()],
        })
        .unwrap();
        assert_eq!(answer["args"][0], false, "an older game reads only this");
    }

    #[test]
    fn a_scripts_blast_needs_its_own_switch_and_reach() {
        let here = Some([0.0, 0.0, 0.0]);
        let ours = Blast {
            script: true,
            weapon: LAUNCHERS[0],
            ..Blast::of(1, [140.0, 0.0, 0.0], 0)
        };
        let weapons_only = Rules {
            on: true,
            ..Rules::default()
        };
        assert_eq!(check(&weapons_only, here, None, &ours), Err(Refusal::Off));
        let scripts_only = Rules {
            scripts: true,
            ..Rules::default()
        };
        // Further than a throw, with no launcher seen; as no weapon's, unmarked to the others.
        let out = check(&scripts_only, here, None, &ours).unwrap();
        assert_eq!((out.weapon, out.script, out.at), (0, true, ours.at));
        assert!(!passed_on(out).script);
        assert_eq!(
            check(
                &scripts_only,
                here,
                None,
                &Blast {
                    script: false,
                    ..ours
                }
            ),
            Err(Refusal::Off),
            "a weapon's needs `explosions`"
        );
        let far = Blast {
            at: [SCRIPT_REACH + 10.0, 0.0, 0.0],
            ..ours
        };
        assert_eq!(
            check(&scripts_only, here, Some(Duration::ZERO), &far),
            Err(Refusal::TooFar(SCRIPT_REACH + 10.0)),
            "a launcher in hand does not stretch it"
        );
        assert_eq!(
            check(&scripts_only, here, None, &Blast { kind: 7, ..ours }),
            Err(Refusal::Kind(7))
        );
        assert_eq!(
            check(&scripts_only, None, None, &ours),
            Err(Refusal::Unplaced)
        );
    }

    #[test]
    fn the_servers_own_blast_does_no_damage_and_stays_in_the_world() {
        let blast = Blast {
            scale: 3.0,
            shake: 9.0,
            weapon: 5,
            script: true,
            ..Blast::of(2, [10.0, 20.0, 30.0], 0)
        };
        assert_eq!(
            check_made(
                &Rules {
                    on: true,
                    ..Rules::default()
                },
                &blast
            ),
            Err(Refusal::Off),
            "`explosions` alone is not enough"
        );
        let rules = Rules {
            scripts: true,
            ..Rules::default()
        };
        let out = check_made(&rules, &blast).unwrap();
        assert_eq!(
            (out.scale, out.shake, out.weapon, out.script),
            (0.0, MOST_SCALE, 0, false)
        );
        assert_eq!(
            check_made(&rules, &Blast { kind: 9, ..blast }),
            Err(Refusal::Kind(9))
        );
        assert_eq!(
            check_made(
                &rules,
                &Blast {
                    at: [0.0, WORLD + 1.0, 0.0],
                    ..blast
                }
            ),
            Err(Refusal::OutOfWorld)
        );
        assert_eq!(
            check_made(
                &rules,
                &Blast {
                    at: [0.0, f32::NAN, 0.0],
                    ..blast
                }
            ),
            Err(Refusal::NotANumber)
        );
    }

    #[test]
    fn a_bucket_gives_a_burst_then_its_rate() {
        let t = Instant::now();
        let mut b = Bucket::new(MADE_LIMIT, t);
        let taken = (0..20).filter(|_| b.take(t)).count();
        assert_eq!(taken, 8);
        assert!(!b.take(t + Duration::from_millis(200)));
        assert!(b.take(t + Duration::from_millis(260)));
        assert!(!b.take(t + Duration::from_millis(260)));
        // Never more than a burst, however long it waited.
        let later = t + Duration::from_secs(60);
        assert_eq!((0..20).filter(|_| b.take(later)).count(), 8);
    }

    #[test]
    fn the_server_checks_what_it_can() {
        assert!(!Rules::default().on, "off unless the host turns them on");
        let rules = Rules {
            on: true,
            ..Rules::default()
        };
        let here = Some([100.0, 100.0, 10.0]);
        let near = Blast::of(0, [130.0, 100.0, 10.0], GRENADE);
        let check = |rules: &Rules, sender, blast: &Blast| check(rules, sender, None, blast);
        assert_eq!(check(&rules, here, &near), Ok(near));
        assert_eq!(
            check(
                &Rules {
                    on: false,
                    ..Rules::default()
                },
                here,
                &near
            ),
            Err(Refusal::Off)
        );
        assert_eq!(
            check(&rules, here, &Blast { kind: 7, ..near }),
            Err(Refusal::Kind(7))
        );
        assert_eq!(
            check(
                &Rules {
                    kinds: vec![7],
                    ..rules.clone()
                },
                here,
                &Blast { kind: 7, ..near }
            )
            .map(|b| b.kind),
            Ok(7)
        );
        assert_eq!(check(&rules, None, &near), Err(Refusal::Unplaced));
        assert_eq!(
            check(
                &rules,
                here,
                &Blast {
                    at: [f32::NAN, 0., 0.],
                    ..near
                }
            ),
            Err(Refusal::NotANumber)
        );
        assert_eq!(
            check(
                &rules,
                here,
                &Blast {
                    shake: f32::INFINITY,
                    ..near
                }
            ),
            Err(Refusal::NotANumber)
        );
        // A thrown weapon's (or an unknown one's) reach.
        let far = Blast {
            at: [100.0, 300.0, 10.0],
            ..near
        };
        assert_eq!(check(&rules, here, &far), Err(Refusal::TooFar(200.0)));
        assert_eq!(
            check(&rules, here, &Blast { weapon: 0, ..far }),
            Err(Refusal::TooFar(200.0))
        );
        // Huge or negative scale and shake are brought within bounds.
        let loud = check(
            &rules,
            here,
            &Blast {
                scale: 50.0,
                shake: -3.0,
                ..near
            },
        )
        .unwrap();
        assert_eq!((loud.scale, loud.shake), (MOST_SCALE, 0.0));
    }

    #[test]
    fn a_launchers_reach_is_for_who_was_seen_with_one() {
        let rules = Rules {
            on: true,
            ..Rules::default()
        };
        let taken = |weapon, far, seen| {
            let blast = Blast::of(0, [far, 0.0, 0.0], weapon);
            check(&rules, Some([0.0; 3]), seen, &blast).is_ok()
        };
        let (now, late) = (Duration::ZERO, LAUNCHER_SEEN + Duration::from_millis(1));
        for launcher in LAUNCHERS {
            assert!(taken(launcher, 290.0, Some(now)));
            assert!(
                taken(launcher, 290.0, Some(LAUNCHER_SEEN)),
                "put away since"
            );
            assert!(!taken(launcher, 310.0, Some(now)));
            // Only its game says it was a launcher: a thrown weapon's reach.
            for seen in [None, Some(late)] {
                assert!(!taken(launcher, 290.0, seen));
                assert!(taken(launcher, 70.0, seen));
            }
        }
        assert!(
            !taken(GRENADE, 290.0, Some(now)),
            "one in hand throws no further"
        );
    }

    #[test]
    fn only_players_near_it_are_shown_it() {
        let b = Blast::of(0, [0.0, 0.0, 0.0], GRENADE);
        assert!(shown_to(Some([300.0, 0.0, 0.0]), &b));
        assert!(!shown_to(Some([401.0, 0.0, 0.0]), &b));
        assert!(!shown_to(None, &b));
    }

    #[test]
    fn refusals_say_why() {
        assert_eq!(
            Refusal::Kind(9).to_string(),
            "kind 9 is not taken (explosion_kinds in server.toml)"
        );
        assert_eq!(Refusal::TooFar(120.4).to_string(), "120 m from its sender");
    }
}
