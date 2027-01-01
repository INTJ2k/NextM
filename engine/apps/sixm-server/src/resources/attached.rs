//! Props on players' bodies: `props.attach(id, model, bone, offset?, rotation?)`
//! hangs an object on a bone of player `id` for every game to see (a pickaxe in
//! the right hand, a box against the chest), until `props.detach(prop)`, the
//! player leaving, or the resource that made it stopping or restarting.
//!
//! Nothing is made here: every game makes its own copy of the model and hangs
//! it on its copy of that player (its own player for the holder). Games get
//! event [`EVENT`], and only games that offered [`larp_net::world::ATTACHED_PROPS`]:
//! `("set", prop, holder, model, tag, offset, rotation)` and `("gone", prop)`.
//! `model` is 16 hex digits, `tag` the game's bone tag, `offset` metres and
//! `rotation` degrees, each `[x, y, z]` in the bone's own frame.
//!
//! A bone is given by one of the names in [`larp_net::bones::BONES`], by any
//! other skeleton bone name (the game's tag is computed from it), or by the tag.

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

use sixm_script::Json;

/// The event the games get props in; scripts may not send it.
pub const EVENT: &str = "sixm:attach";
/// Most props on one player, from all resources together.
pub const MOST_PER_PLAYER: usize = 8;
/// Most props one resource keeps at once.
pub const MOST_PER_RESOURCE: usize = 64;
/// Most attaches one resource may ask for in [`RATE_WINDOW`].
pub const RATE: usize = 20;
const RATE_WINDOW: Duration = Duration::from_secs(1);
/// Furthest from its bone a prop may hang (m), and the largest turn on one
/// axis (degrees): what every game takes (`larp_net::proto::Prop::bounded`).
pub const FURTHEST: f32 = 0.5;
pub const MOST_TURN: f32 = 180.;

/// The bone names and tags, shared with the client's `ped.bone`.
pub use larp_net::bones::bone;

/// A model as a script gives it: up to 16 hex digits, `0x` allowed, not 0.
pub fn model(hex: &str) -> Option<u64> {
    let digits = hex.strip_prefix("0x").unwrap_or(hex);
    if digits.is_empty() || digits.len() > 16 {
        return None;
    }
    u64::from_str_radix(digits, 16).ok().filter(|m| *m != 0)
}

/// Whether an offset and a turn are ones every game takes.
pub fn fits(offset: [f32; 3], rotation: [f32; 3]) -> bool {
    offset.iter().chain(&rotation).all(|v| v.is_finite())
        && offset.iter().map(|v| v * v).sum::<f32>() <= FURTHEST * FURTHEST
        && rotation.iter().all(|v| v.abs() <= MOST_TURN)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prop {
    pub holder: u32,
    pub model: u64,
    pub tag: u16,
    pub offset: [f32; 3],
    pub rotation: [f32; 3],
}

struct Row {
    /// The running copy of the resource that made it (a restart is a new one).
    owner: u64,
    prop: Prop,
}

/// What to send: event [`EVENT`] with `args`, to every game (`to` None) or to
/// one player's.
#[derive(Debug, Clone, PartialEq)]
pub struct Out {
    pub to: Option<u32>,
    pub args: Vec<Json>,
}

/// Every prop on every player, on the scripts' thread.
#[derive(Default)]
pub struct Props {
    last: u64,
    rows: BTreeMap<u64, Row>,
    /// When each resource last attached, for [`RATE`].
    asked: BTreeMap<u64, VecDeque<Instant>>,
}

fn floats(v: [f32; 3]) -> Json {
    Json::from(
        v.iter()
            .map(|x| Json::from(f64::from(*x)))
            .collect::<Vec<_>>(),
    )
}

fn set_args(id: u64, p: &Prop) -> Vec<Json> {
    vec![
        Json::from("set"),
        Json::from(id),
        Json::from(p.holder),
        Json::from(format!("{:016x}", p.model)),
        Json::from(p.tag),
        floats(p.offset),
        floats(p.rotation),
    ]
}

fn gone(id: u64) -> Out {
    Out {
        to: None,
        args: vec![Json::from("gone"), Json::from(id)],
    }
}

impl Props {
    /// Hangs `prop` on its holder for resource copy `owner`. The new prop's
    /// number and what to send, or why not.
    pub fn attach(&mut self, owner: u64, prop: Prop, now: Instant) -> Result<(u64, Out), String> {
        if !fits(prop.offset, prop.rotation) {
            return Err(format!(
                "offset within {FURTHEST} m and turns within {MOST_TURN} degrees"
            ));
        }
        if self
            .rows
            .values()
            .filter(|r| r.prop.holder == prop.holder)
            .count()
            >= MOST_PER_PLAYER
        {
            return Err(format!("a player carries at most {MOST_PER_PLAYER} props"));
        }
        if self.rows.values().filter(|r| r.owner == owner).count() >= MOST_PER_RESOURCE {
            return Err(format!(
                "a resource keeps at most {MOST_PER_RESOURCE} props"
            ));
        }
        let asked = self.asked.entry(owner).or_default();
        while asked
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= RATE_WINDOW)
        {
            asked.pop_front();
        }
        if asked.len() >= RATE {
            return Err(format!("at most {RATE} attaches a second"));
        }
        asked.push_back(now);
        self.last += 1;
        let id = self.last;
        let out = Out {
            to: None,
            args: set_args(id, &prop),
        };
        self.rows.insert(id, Row { owner, prop });
        Ok((id, out))
    }

    /// Takes prop `id` off, if resource copy `owner` made it.
    pub fn detach(&mut self, owner: u64, id: u64) -> Option<Out> {
        self.rows.get(&id).filter(|r| r.owner == owner)?;
        self.rows.remove(&id);
        Some(gone(id))
    }

    /// Resource copy `owner` stopped (or was started again): its props go.
    pub fn stopped(&mut self, owner: u64) -> Vec<Out> {
        self.asked.remove(&owner);
        self.take(|r| r.owner == owner)
    }

    /// Player `id` left: what they carried goes.
    pub fn left(&mut self, id: u32) -> Vec<Out> {
        self.take(|r| r.prop.holder == id)
    }

    fn take(&mut self, which: impl Fn(&Row) -> bool) -> Vec<Out> {
        let ids: Vec<u64> = self
            .rows
            .iter()
            .filter(|(_, r)| which(r))
            .map(|(id, _)| *id)
            .collect();
        ids.into_iter()
            .map(|id| {
                self.rows.remove(&id);
                gone(id)
            })
            .collect()
    }

    /// Player `id` is in: every prop now on, for their game.
    pub fn joined(&self, id: u32) -> Vec<Out> {
        self.rows
            .iter()
            .map(|(p, r)| Out {
                to: Some(id),
                args: set_args(*p, &r.prop),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use larp_net::bones::tag_of;

    fn hand(holder: u32) -> Prop {
        Prop {
            holder,
            model: 0x1234,
            tag: tag_of("SKEL_R_Hand"),
            offset: [0.; 3],
            rotation: [0.; 3],
        }
    }

    #[test]
    fn models_and_places() {
        assert_eq!(model("0x00000000000000ff"), Some(255));
        assert_eq!(model("e50a171b5f9e0e4b"), Some(0xe50a171b5f9e0e4b));
        for bad in ["", "0", "0x", "zz", "11112222333344445"] {
            assert_eq!(model(bad), None, "{bad}");
        }
        assert!(fits([0.28, 0.28, 0.28], [180., -180., 90.]));
        assert!(!fits([0.4, 0.4, 0.], [0.; 3]));
        assert!(!fits([f32::NAN, 0., 0.], [0.; 3]));
        assert!(!fits([0.; 3], [181., 0., 0.]));
    }

    #[test]
    fn everyone_is_told_and_only_its_resource_takes_it_off() {
        let mut p = Props::default();
        let now = Instant::now();
        let (a, out) = p.attach(1, hand(7), now).unwrap();
        assert_eq!(out.to, None);
        assert_eq!(out.args[0], "set");
        assert_eq!(out.args[2], 7);
        assert_eq!(out.args[3], "0000000000001234");
        assert_eq!(out.args[4], 22798);
        assert_eq!(
            p.joined(9),
            vec![Out {
                to: Some(9),
                args: out.args.clone()
            }]
        );
        assert!(p.detach(2, a).is_none(), "another resource's");
        assert_eq!(p.detach(1, a), Some(gone(a)));
        assert!(p.detach(1, a).is_none(), "once");
        assert!(p.joined(9).is_empty());
    }

    #[test]
    fn limits() {
        let mut p = Props::default();
        let now = Instant::now();
        for _ in 0..MOST_PER_PLAYER {
            p.attach(1, hand(7), now).unwrap();
        }
        assert!(p.attach(1, hand(7), now).is_err(), "a player is full");
        let far = Prop {
            offset: [0.6, 0., 0.],
            ..hand(8)
        };
        assert!(p.attach(1, far, now).is_err());
        // The rate: 20 a second for one resource, the others apart.
        for i in MOST_PER_PLAYER..RATE {
            p.attach(1, hand(100 + i as u32), now).unwrap();
        }
        assert!(p.attach(1, hand(50), now).unwrap_err().contains("a second"));
        assert!(p.attach(2, hand(50), now).is_ok());
        let later = now + RATE_WINDOW;
        for i in 0..(MOST_PER_RESOURCE - RATE) {
            p.attach(
                1,
                hand(200 + i as u32),
                later + Duration::from_secs((i / RATE) as u64),
            )
            .unwrap();
        }
        assert!(
            p.attach(1, hand(60), later + Duration::from_secs(60))
                .unwrap_err()
                .contains("resource")
        );
    }

    #[test]
    fn a_stop_or_a_leave_takes_them_off() {
        let mut p = Props::default();
        let now = Instant::now();
        let (a, _) = p.attach(1, hand(7), now).unwrap();
        let (b, _) = p.attach(2, hand(7), now).unwrap();
        let (c, _) = p.attach(2, hand(8), now).unwrap();
        assert_eq!(p.stopped(1), vec![gone(a)]);
        assert_eq!(p.left(7), vec![gone(b)]);
        assert_eq!(p.joined(1).len(), 1);
        assert_eq!(p.stopped(2), vec![gone(c)]);
        assert!(p.stopped(2).is_empty() && p.left(8).is_empty());
    }
}
