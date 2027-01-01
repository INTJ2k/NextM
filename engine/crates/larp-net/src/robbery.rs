//! Shop robberies: what a game and the server say about them, as the
//! [`EVENT`] event. A server from before this passes a game's on to its
//! scripts, which ignore it; a game from before it ignores the server's.
use serde_json::Value;

pub const EVENT: &str = "sixm:robbery";
/// A game to the server: `START, x, y, z, room`, "our player robs this shop".
/// The room is the game's interior id, the same in every game. Outside, where it
/// is 0, there is nothing to rob.
pub const START: &str = "start";
/// A game to the server: `LOOT, [[model, x, y, z, done], ...]`, "our player did
/// this to these things in a robbed shop". The model is in hex, as JSON has no
/// 64 bits; `done` is [`USED`], [`EMPTIED`] or [`GONE`].
pub const LOOT: &str = "loot";
/// A game to the server: `SLID, [[model, x, y, z, bone, px, py, pz, qx, qy, qz,
/// qw], ...]`, "these parts of these things slid to here in our game", such as
/// a register's drawer: which bone, and its place and turn under its parent.
/// Where a charge blew it open, `cx, cy, cz` after those: where that was.
pub const SLID: &str = "slid";
/// The server to the games near it, every second while it lasts:
/// `SITE, robber, x, y, z, [[model, x, y, z, done], ...], room, [[model, x, y,
/// z, bone, ...], ...]`, the lists what was done there and what slid.
pub const SITE: &str = "site";
/// What was done to a thing, each more than the one before. Used: the camera's
/// recorder, the alarm's panel. It stays, and can't be used again.
pub const USED: u8 = 1;
/// Nothing left in it, and it stays: a register.
pub const EMPTIED: u8 = 2;
/// Taken: money.
pub const GONE: u8 = 3;
/// How far (m) a shop reaches from where its robbery began, on one floor.
pub const RADIUS: f32 = 18.0;
const FLOOR: f32 = 4.0;

/// Whether `at` is in the shop robbed at `site`.
pub fn inside(site: [f32; 3], at: [f32; 3]) -> bool {
    (site[0] - at[0]).hypot(site[1] - at[1]) <= RADIUS && (site[2] - at[2]).abs() <= FLOOR
}

/// The interior named, if one is.
fn room(arg: Option<&Value>) -> Option<i32> {
    i32::try_from(arg?.as_i64()?).ok().filter(|r| *r != 0)
}

fn spot(args: &[Value]) -> Option<[f32; 3]> {
    let mut at = [0.0; 3];
    for (to, from) in at.iter_mut().zip(args.get(..3)?) {
        *to = from.as_f64().filter(|v| v.abs() <= 100_000.0)? as f32;
    }
    Some(at)
}

pub fn ask(at: [f32; 3], room: i32) -> Vec<Value> {
    vec![
        START.into(),
        at[0].into(),
        at[1].into(),
        at[2].into(),
        room.into(),
    ]
}

/// Something used, emptied or taken: its model, where it stood, and which.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loot {
    pub model: u64,
    pub at: [f32; 3],
    pub done: u8,
}

/// The most such things one shop is told of. A bank's tellers and safe hold
/// about thirty.
pub const LOOT_MOST: usize = 64;

impl Loot {
    fn list(&self) -> Vec<Value> {
        vec![
            format!("{:x}", self.model).into(),
            millimetres(self.at[0]).into(),
            millimetres(self.at[1]).into(),
            millimetres(self.at[2]).into(),
            self.done.into(),
        ]
    }

    fn read(args: &[Value]) -> Option<Loot> {
        if args.len() != 5 {
            return None;
        }
        let model = u64::from_str_radix(args[0].as_str()?, 16)
            .ok()
            .filter(|m| *m != 0)?;
        Some(Loot {
            model,
            at: spot(&args[1..])?,
            done: args[4]
                .as_u64()
                .filter(|d| (USED.into()..=GONE.into()).contains(d))? as u8,
        })
    }

    /// The same thing, whatever was done to it. A bank's bundles of notes are
    /// all one model, stacked a centimetre or so apart.
    pub fn same(&self, other: &Loot) -> bool {
        self.model == other.model && (0..3).all(|i| (self.at[i] - other.at[i]).abs() <= 0.005)
    }
}

/// Finer than anything is told apart by, and a third as long as the number in full.
fn millimetres(v: f32) -> f64 {
    (f64::from(v) * 1000.0).round() / 1000.0
}

pub fn took(loot: &[Loot]) -> Vec<Value> {
    let list: Vec<Value> = loot.iter().map(|l| l.list().into()).collect();
    vec![LOOT.into(), list.into()]
}

/// A part of a thing in the shop that slid: which, and where under its parent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slid {
    pub model: u64,
    pub at: [f32; 3],
    pub bone: u8,
    pub to: [f32; 3],
    pub turn: [f32; 4],
    /// Where the charge was that blew it open.
    pub blown: Option<[f32; 3]>,
}

/// A charge is this near (m) to what it blows open.
const CHARGED: f32 = 3.0;

/// The most such parts one shop is told of.
pub const SLID_MOST: usize = 32;

impl Slid {
    fn list(&self) -> Vec<Value> {
        let mut all = vec![format!("{:x}", self.model).into()];
        all.extend(self.at.map(|v| Value::from(millimetres(v))));
        all.push(self.bone.into());
        all.extend(self.to.map(|v| Value::from(millimetres(v))));
        all.extend(self.turn.map(|v| Value::from(millimetres(v))));
        all.extend(
            self.blown
                .iter()
                .flatten()
                .map(|v| Value::from(millimetres(*v))),
        );
        all
    }

    fn read(args: &[Value]) -> Option<Slid> {
        if !matches!(args.len(), 12 | 15) {
            return None;
        }
        let at = spot(&args[1..])?;
        let blown = spot(&args[12..]);
        if blown.is_some_and(|b| (0..3).any(|i| (b[i] - at[i]).abs() > CHARGED)) {
            return None;
        }
        let model = u64::from_str_radix(args[0].as_str()?, 16)
            .ok()
            .filter(|m| *m != 0)?;
        let mut turn = [0.0; 4];
        for (to, from) in turn.iter_mut().zip(&args[8..12]) {
            *to = from.as_f64().filter(|v| v.abs() <= 1.01)? as f32;
        }
        // Cut to three places: made whole again.
        let long = turn.iter().map(|v| v * v).sum::<f32>().sqrt();
        if !(0.9..1.1).contains(&long) {
            return None;
        }
        Some(Slid {
            model,
            at,
            bone: u8::try_from(args[4].as_u64()?).ok().filter(|b| *b != 0)?,
            // Nothing slides further out of a thing than it is big.
            to: spot(&args[5..]).filter(|to| to.iter().all(|v| v.abs() <= 3.0))?,
            turn: turn.map(|v| v / long),
            blown,
        })
    }

    /// The same part of the same thing, wherever it is.
    pub fn same(&self, other: &Slid) -> bool {
        self.model == other.model
            && self.bone == other.bone
            && (0..3).all(|i| (self.at[i] - other.at[i]).abs() <= 0.005)
    }

    /// Whether it is in the same place, too.
    pub fn rests_as(&self, other: &Slid) -> bool {
        (0..3).all(|i| (self.to[i] - other.to[i]).abs() <= 0.005)
    }
}

pub fn slid(parts: &[Slid]) -> Vec<Value> {
    let list: Vec<Value> = parts.iter().map(|s| s.list().into()).collect();
    vec![SLID.into(), list.into()]
}

fn slid_list(arg: &Value) -> Option<Vec<Slid>> {
    let list = arg.as_array()?.iter().take(SLID_MOST);
    Some(list.filter_map(|l| Slid::read(l.as_array()?)).collect())
}

/// What a game's [`slid`] names.
pub fn moved(args: &[Value]) -> Option<Vec<Slid>> {
    (args.len() == 2 && args[0] == SLID).then(|| slid_list(&args[1]))?
}

fn list(arg: &Value) -> Option<Vec<Loot>> {
    let list = arg.as_array()?.iter().take(LOOT_MOST);
    Some(list.filter_map(|l| Loot::read(l.as_array()?)).collect())
}

/// What a game's [`took`] names.
pub fn taken(args: &[Value]) -> Option<Vec<Loot>> {
    (args.len() == 2 && args[0] == LOOT).then(|| list(&args[1]))?
}

pub fn told(owner: u32, at: [f32; 3], loot: &[Loot], room: i32, slid: &[Slid]) -> Vec<Value> {
    let loot: Vec<Value> = loot.iter().map(|l| l.list().into()).collect();
    let slid: Vec<Value> = slid.iter().map(|s| s.list().into()).collect();
    vec![
        SITE.into(),
        owner.into(),
        at[0].into(),
        at[1].into(),
        at[2].into(),
        loot.into(),
        room.into(),
        slid.into(),
    ]
}

/// A robbery as the server tells of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Told {
    pub owner: u32,
    pub at: [f32; 3],
    pub loot: Vec<Loot>,
    /// The shop's interior id. Shops next door to each other, closer than
    /// [`RADIUS`] tells apart, differ in it.
    pub room: i32,
    pub slid: Vec<Slid>,
}

impl Told {
    /// Whether what stands at `at`, in interior `room`, is in this shop.
    pub fn holds(&self, at: [f32; 3], room: i32) -> bool {
        self.room == room && inside(self.at, at)
    }
}

/// The spot a game's [`ask`] names, and its interior.
pub fn asked(args: &[Value]) -> Option<([f32; 3], i32)> {
    (args.len() == 5 && args[0] == START).then(|| Some((spot(&args[1..])?, room(args.get(4))?)))?
}

/// What the server's [`told`] says.
pub fn heard(args: &[Value]) -> Option<Told> {
    if args.len() < 6 || args[0] != SITE {
        return None;
    }
    Some(Told {
        owner: u32::try_from(args[1].as_u64()?).ok()?,
        at: spot(&args[2..])?,
        loot: list(&args[5])?,
        room: room(args.get(6))?,
        slid: args.get(7).and_then(slid_list).unwrap_or_default(),
    })
}

#[test]
fn only_whole_messages_are_read() {
    assert_eq!(asked(&ask([1.0, 2.0, 3.0], 9)), Some(([1.0, 2.0, 3.0], 9)));
    assert_eq!(asked(&ask([1.0; 3], 9)[..4]), None, "no room named");
    assert_eq!(asked(&ask([1.0; 3], 0)), None, "outside");
    assert_eq!(heard(&told(3, [1.0; 3], &[], 0, &[])), None);
    assert_eq!(asked(&[START.into(), 1.0.into(), 2.0.into()]), None);
    assert_eq!(
        asked(&[START.into(), 1.0.into(), 2.0.into(), "x".into()]),
        None
    );
    assert_eq!(
        asked(&[START.into(), 1e9.into(), 2.0.into(), 3.0.into()]),
        None
    );
    let till = Loot {
        model: 0xf00d_0000_0000_0001,
        at: [2.0, 3.0, 4.0],
        done: USED,
    };
    assert_eq!(asked(&told(3, [1.0; 3], &[], 9, &[])), None);
    let drawer = Slid {
        model: 0xf00d_0000_0000_0002,
        at: [2.0, 3.0, 4.0],
        bone: 7,
        to: [0.0, -0.038, 0.05],
        turn: [0.0, 0.0, 1.0, 0.0],
        blown: None,
    };
    let safe = Slid {
        blown: Some([2.5, 3.0, 4.75]),
        ..drawer
    };
    assert_eq!(moved(&slid(&[drawer, safe])), Some(vec![drawer, safe]));
    let far_off = Slid {
        blown: Some([2.5, 9.0, 4.75]),
        ..drawer
    };
    assert_eq!(moved(&slid(&[far_off])), Some(vec![]), "a blast elsewhere");
    for (at, bad) in [
        (4, 0.into()),
        (4, 300.into()),
        (5, 9.0.into()),
        (10, 0.0.into()),
        (8, Value::from(5.0)),
    ] {
        let mut l = drawer.list();
        l[at] = bad;
        let args = [SLID.into(), vec![Value::from(l)].into()];
        assert_eq!(moved(&args), Some(vec![]), "{at}");
    }
    let shut = Slid {
        to: [0.0; 3],
        ..drawer
    };
    assert!(drawer.same(&shut) && !drawer.rests_as(&shut));
    assert_eq!(
        heard(&told(3, [1.0; 3], &[till], 9, &[drawer])),
        Some(Told {
            owner: 3,
            at: [1.0; 3],
            loot: vec![till],
            room: 9,
            slid: vec![drawer],
        })
    );
    let bill = Loot {
        done: GONE,
        at: [-2695.712, -6145.803, 4.611],
        ..till
    };
    assert_eq!(taken(&took(&[till, bill])), Some(vec![till, bill]));
    assert_eq!(taken(&ask([1.0; 3], 9)), None);
    assert_eq!(asked(&took(&[till])), None);
    let bad = |l: Value| taken(&[LOOT.into(), vec![l].into()]);
    for l in [
        serde_json::json!(["not hex", 1, 1, 1, 1]),
        serde_json::json!(["f00d", 1, 1, 1]),
        serde_json::json!(["f00d", 1, 1, 1, 0]),
        serde_json::json!(["f00d", 1, 1, 1, 4]),
        serde_json::json!(["f00d", 1, 1, "x", 1]),
        serde_json::json!(5),
    ] {
        assert_eq!(bad(l), Some(vec![]));
    }
    assert!(till.same(&Loot {
        at: [2.002, 3.0, 4.0],
        done: GONE,
        ..till
    }));
    assert!(
        !till.same(&Loot {
            at: [2.0, 3.0, 4.012],
            ..till
        }),
        "the bundle on top of it"
    );
    assert_eq!(heard(&ask([1.0; 3], 9)), None);
    let shop = Told {
        owner: 3,
        at: [0.0; 3],
        loot: vec![],
        room: 9,
        slid: vec![],
    };
    assert!(shop.holds([1.0; 3], 9) && !shop.holds([1.0; 3], 0));
    assert!(!shop.holds([1.0; 3], 8), "the shop next door");
    assert!(!shop.holds([30.0; 3], 9), "too far, whatever it says");
    assert!(inside([0.0; 3], [17.0, 0.0, 1.0]));
    assert!(!inside([0.0; 3], [19.0, 0.0, 1.0]));
    assert!(!inside([0.0; 3], [1.0, 0.0, 5.0]), "the floor above");
}
