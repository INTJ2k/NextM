//! What the people a resource placed (`peds.place`) are asked to do: hands
//! up, cower, or a clip where they stand (`peds.act`, `peds.play`), or go
//! after a player (`peds.chase`, `peds.attack`), or ride in the car a player
//! is in (`peds.ride`). An act stays with a
//! person's place in the list, so one made again after the player walked
//! away and came back does it again. They stay unhurt and deaf to the world
//! as `race_organizers` has them, whatever they do; held where they stand
//! except while they go after someone, and held again where that ends.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod};

/// How long a clip's dictionary may take to load before it is given up, as
/// for the player's own.
const LOAD_WITHIN: Duration = Duration::from_secs(5);
/// A clip just started is not counted as ended before this: the game takes a
/// moment to report it playing.
const SETTLE: Duration = Duration::from_millis(500);
/// How long a play block is kept at least once its person does something else
/// or is no longer asked for: longer than one no longer asked for may stay in
/// sight. After that it is freed only once the game says the person is gone or
/// no longer plays its clip; on unload, never (see [`Acts::unload`]).
pub(crate) const KEEP_BLOCK: Duration = Duration::from_secs(40);
/// One 16-byte aligned play block, as the game reads it.
type Block = Box<crate::anim::PlayBlock>;

/// A clip by its names, checked by [`crate::anim::placed_clip`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Clip {
    pub dict: u32,
    pub clip: u32,
    pub once: bool,
    pub duration: Option<u32>,
}

/// Going after a player: keeping up with them (`chase`), or the game's
/// combat against them (`attack`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pursuit {
    /// The player's id.
    pub target: u32,
    pub attack: bool,
    /// Chase in the vehicle the person sits in, if any.
    pub car: bool,
    /// The game's pace: 1 walk, 2 run, 3 sprint.
    pub speed: f32,
    /// How near a chase keeps, in metres.
    pub distance: f32,
    /// A weapon (32-bit hash) put in hand first, with this many rounds.
    pub weapon: Option<(u32, u32)>,
}

/// Riding along: sat in the car player `target` is in (this game's copy),
/// in `seat` (a passenger seat, from 0) or, taken or none, the first free one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ride {
    pub target: u32,
    pub seat: Option<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Act {
    HandsUp,
    Cower,
    Clip(Clip),
    Pursue(Pursuit),
    Ride(Ride),
}

/// How often a pursuit is told again while it needs it: a chase that got
/// there and stopped while its target moved on, or an attack the game is not
/// fighting.
pub(crate) const REFRESH: Duration = Duration::from_secs(2);
/// How far past its distance a chase may fall behind before it is told again.
const SLACK: f32 = 1.0;
/// The game's own surrender pose, held in a loop. `TASK_HANDS_UP` with no one
/// to face showed nothing in the game (issue #966), so hands up is this clip,
/// played as `peds.play` plays one. Its name is from a public list of the
/// game's clips (XEL's `handsup` gesture uses it too).
fn surrender() -> Clip {
    Clip {
        dict: crate::script_markers::joaat("gameplay@interaction_ped@surrender@idle"),
        clip: crate::script_markers::joaat("idle"),
        once: false,
        duration: None,
    }
}

impl Act {
    /// Whether it ends by itself: such an act is done one time, and not again
    /// by a person made again.
    fn ends(&self) -> bool {
        matches!(self, Act::Clip(c) if c.once || c.duration.is_some())
    }

    /// The clip it plays, if it is one.
    fn clip(&self) -> Option<Clip> {
        match self {
            Act::HandsUp => Some(surrender()),
            Act::Cower => None,
            Act::Clip(c) => Some(*c),
            Act::Pursue(_) | Act::Ride(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    /// To be done once the person stands and the clip is in, which has been
    /// waited for since then.
    Due(Option<Instant>),
    /// Asked of the game then.
    On(Instant),
    /// Ended by itself, or given up.
    Over,
}

/// An act asked of one person, and how far it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Asked {
    act: Act,
    stage: Stage,
}

impl Asked {
    /// What is asked.
    #[cfg(test)]
    pub(crate) fn act(&self) -> Act {
        self.act
    }
}

/// Asks `act` of the person in `slot` (none: just stand). The same act again
/// changes nothing while it goes on, so a script may say it every frame.
pub(crate) fn ask(slot: &mut Option<Asked>, act: Option<Act>) {
    let same = slot
        .as_ref()
        .is_some_and(|a| Some(a.act) == act && a.stage != Stage::Over);
    if !same {
        *slot = act.map(|act| Asked {
            act,
            stage: Stage::Due(None),
        });
    }
}

/// What the acts ask of the game: implemented by it, and by the tests'
/// stand-in.
pub(crate) trait Game {
    fn now(&mut self) -> Instant;
    /// Asks for a clip dictionary: whether it is in.
    fn loaded(&mut self, dict: u32) -> bool;
    /// Starts `act` (a pursuit, against `target`'s ped): `Err` when the call
    /// did not reach the game; else the block the game may still read, for a
    /// clip.
    fn start(&mut self, ped: Guid, act: &Act, target: Option<Guid>) -> Result<Option<Block>, ()>;
    /// Player `id`'s ped here (our own, or their copy), if there is one.
    fn target(&mut self, id: u32) -> Option<Guid>;
    /// How far `ped` is from `target`, if it can be read.
    fn gap(&mut self, ped: Guid, target: Guid) -> Option<f32>;
    /// Whether the game has `ped` fighting (`None`: unread).
    fn fighting(&mut self, ped: Guid) -> Option<bool>;
    /// Puts a weapon in `ped`'s hand, giving it first when `give`.
    fn arm(&mut self, ped: Guid, weapon: u32, rounds: u32, give: bool);
    /// Holds `ped` where it stands again after a pursuit, as placed.
    fn hold(&mut self, ped: Guid);
    /// Ends whatever `ped` was asked to do: it stands again. Whether the call
    /// reached the game.
    fn stand(&mut self, ped: Guid) -> bool;
    fn plays(&mut self, ped: Guid, clip: &Clip) -> bool;
    /// Whether `ped` is still there (`None`: the read failed).
    fn exists(&mut self, ped: Guid) -> Option<bool>;
    fn log(&mut self, line: String);
    /// The car player `id` sits in here (our own, or their copy's), if any.
    fn car_of(&mut self, _id: u32) -> Option<Guid> {
        None
    }
    /// The car `ped` sits in, if any.
    fn sits_in(&mut self, _ped: Guid) -> Option<Guid> {
        None
    }
    /// Sits `ped` in `car`, in `seat` if free, else the first free passenger
    /// seat: whether there was one and the call reached the game.
    fn seat(&mut self, _ped: Guid, _car: Guid, _seat: Option<i32>) -> bool {
        false
    }
    /// Puts `ped` on its feet beside `car` and holds it there.
    fn get_out(&mut self, _ped: Guid, _car: Guid) {}
}

/// The game, and our own player's id (a pursuit of ourselves goes after our
/// own ped).
pub(crate) struct Live<'a>(pub &'a Mod, pub Option<u32>);

/// `TASK_COMBAT_PED`'s last four slots, as FiveM scripts pass its two
/// (`0, 16`) and zero for the two more this build reads. Not checked against
/// the title's reading of them.
const COMBAT_FLAGS: [i32; 4] = [0, 16, 0, 0];

impl Game for Live<'_> {
    fn now(&mut self) -> Instant {
        Instant::now()
    }

    fn loaded(&mut self, dict: u32) -> bool {
        self.0.call(n::REQUEST_ANIM_DICT, &Args::new().hash(dict));
        self.0
            .call(n::HAS_ANIM_DICT_LOADED, &Args::new().hash(dict))
            .is_some_and(|r| r.bool())
    }

    fn start(&mut self, ped: Guid, act: &Act, target: Option<Guid>) -> Result<Option<Block>, ()> {
        // Until told otherwise, and from nobody: they keep facing
        // the way they were placed.
        const FOREVER: i32 = -1;
        match act {
            // Seated by `Acts::ride`, never started here.
            Act::Ride(_) => Err(()),
            // Not taken by the game: the block was never handed over.
            Act::HandsUp | Act::Clip(_) => {
                let c = act.clip().ok_or(())?;
                crate::anim::play_on(self.0, ped, &c).map(Some).ok_or(())
            }
            Act::Cower => {
                let args = Args::new().guid(ped).int(FOREVER).guid(Guid::NONE).int(0);
                self.0.call(n::TASK_COWER, &args).map(|_| None).ok_or(())
            }
            Act::Pursue(p) => {
                let m = self.0;
                let target = target.ok_or(())?;
                // There, alive and on its feet, as the title needs a ped to be
                // for a task (`world::can_take_task`), and its target there too.
                if !crate::world::can_take_task(m, ped)
                    || crate::world::existence(m, target) != Some(true)
                {
                    return Err(());
                }
                // Free to move: placed people are held where they stand.
                m.call(
                    n::FREEZE_ENTITY_POSITION,
                    &Args::new().guid(ped).bool(false),
                )
                .ok_or(())?;
                let called = if p.attack {
                    // In the group the player can fight: the one a ped made
                    // here starts in is liked, and the game's combat passes
                    // a liked ped by. Given back when it ends ([`Game::hold`]).
                    crate::world::make_fightable(m, ped);
                    let [a, b, c, d] = COMBAT_FLAGS;
                    let args = Args::new()
                        .guid(ped)
                        .guid(target)
                        .int(a)
                        .int(b)
                        .int(c)
                        .int(d);
                    m.call(n::TASK_COMBAT_PED, &args)
                } else if p.car && crate::world::vehicle_of(m, ped).is_some() {
                    m.call(
                        n::TASK_VEHICLE_CHASE,
                        &Args::new().guid(ped).guid(target).int(0),
                    )
                } else {
                    // Until told otherwise (-1), within `distance`, at `speed`.
                    let args = Args::new()
                        .guid(ped)
                        .guid(target)
                        .int(-1)
                        .float(p.distance)
                        .float(p.speed);
                    m.call(n::TASK_GO_TO_ENTITY, &args)
                };
                called.map(|_| None).ok_or(())
            }
        }
    }

    fn target(&mut self, id: u32) -> Option<Guid> {
        let ped = if self.1 == Some(id) {
            larp_mod_api::game::player_ped(self.0)
        } else {
            crate::puppets::ped_of(id)
        }?;
        (crate::world::existence(self.0, ped) == Some(true)).then_some(ped)
    }

    fn gap(&mut self, ped: Guid, target: Guid) -> Option<f32> {
        let a = larp_mod_api::game::coords(self.0, ped)?;
        let b = larp_mod_api::game::coords(self.0, target)?;
        Some(a.distance(b))
    }

    fn fighting(&mut self, ped: Guid) -> Option<bool> {
        crate::world::combat_read(self.0, ped)
    }

    fn arm(&mut self, ped: Guid, weapon: u32, rounds: u32, give: bool) {
        crate::world::equip_with(self.0, ped, u64::from(weapon), give, Some(rounds));
    }

    fn hold(&mut self, ped: Guid) {
        if crate::world::existence(self.0, ped) == Some(true) {
            let _ = crate::world::set_group(self.0, ped, crate::world::REL_GROUP_FRIEND);
            let _ = self
                .0
                .call(n::FREEZE_ENTITY_POSITION, &Args::new().guid(ped).bool(true));
        }
    }

    fn stand(&mut self, ped: Guid) -> bool {
        crate::world::end_tasks(self.0, ped).is_some()
    }

    fn exists(&mut self, ped: Guid) -> Option<bool> {
        crate::world::existence(self.0, ped)
    }

    fn plays(&mut self, ped: Guid, clip: &Clip) -> bool {
        crate::anim::plays(self.0, ped, clip.dict, clip.clip)
    }

    fn log(&mut self, line: String) {
        self.0.log(&line);
    }

    fn car_of(&mut self, id: u32) -> Option<Guid> {
        let ped = self.target(id)?;
        crate::world::vehicle_of(self.0, ped)
    }

    fn sits_in(&mut self, ped: Guid) -> Option<Guid> {
        crate::world::vehicle_of(self.0, ped)
    }

    fn seat(&mut self, ped: Guid, car: Guid, seat: Option<i32>) -> bool {
        let m = self.0;
        let most = m
            .call(n::GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS, &Args::new().guid(car))
            .map(|r| r.int())
            .unwrap_or(1)
            .clamp(0, crate::world::MAX_PASSENGERS);
        let free = |s: i32| crate::world::seat_occupant(m, car, s) == Some(None);
        let Some(seat) = seat
            .filter(|&s| (0..most).contains(&s) && free(s))
            .or_else(|| (0..most).find(|&s| free(s)))
        else {
            return false;
        };
        // Free to sit: placed people are held where they stand.
        let _ = m.call(n::FREEZE_ENTITY_POSITION, &Args::new().guid(ped).bool(false));
        let _ = crate::world::end_tasks(m, ped);
        m.call(n::SET_PED_INTO_VEHICLE, &Args::new().guid(ped).guid(car).int(seat))
            .is_some()
    }

    fn get_out(&mut self, ped: Guid, car: Guid) {
        let m = self.0;
        // Beside the car on its right, then held there as placed people are.
        let (Some(at), Some(h)) = (
            larp_mod_api::game::coords(m, car),
            crate::world::heading(m, car),
        ) else {
            return;
        };
        let r = h.to_radians();
        let side = larp_mod_api::Vector3::new(at.x + 1.8 * r.cos(), at.y + 1.8 * r.sin(), at.z);
        let _ = crate::world::set_coords_no_offset(m, ped, side);
        let _ = m.call(n::FREEZE_ENTITY_POSITION, &Args::new().guid(ped).bool(true));
    }
}

/// What a person was last told to do, and the block the game may read; for
/// a pursuit, whose ped it went after and when it was last told.
struct Doing {
    act: Act,
    block: Option<Block>,
    target: Option<Guid>,
    told: Instant,
}

/// A play block no longer wanted: since when, and whose clip it played.
struct Spent {
    since: Instant,
    ped: Guid,
    clip: Clip,
    block: Block,
}

/// What every placed person is doing now.
#[derive(Default)]
pub(crate) struct Acts {
    doing: HashMap<Guid, Doing>,
    /// Blocks no longer wanted, kept until the game is done with them.
    spent: Vec<Spent>,
}

/// The spent block of `ped`'s act, if a clip.
fn spent(now: Instant, ped: Guid, d: Doing) -> Option<Spent> {
    match (d.act.clip(), d.block) {
        (Some(clip), Some(block)) => Some(Spent { since: now, ped, clip, block }),
        _ => None,
    }
}

/// Whether a pursuit needs telling again: an attack the game isn't
/// fighting, or a chase that fell behind (or can't be measured).
fn lagging(g: &mut impl Game, ped: Guid, target: Guid, p: &Pursuit) -> bool {
    if p.attack {
        g.fighting(ped) == Some(false)
    } else {
        g.gap(ped, target)
            .is_none_or(|gap| gap > p.distance + SLACK)
    }
}

impl Acts {
    /// One turn for a resource's people (`peds`, in the order of its list:
    /// none while not standing) and what it asked of them.
    pub(crate) fn turn(
        &mut self,
        g: &mut impl Game,
        peds: &[Option<Guid>],
        asked: &mut [Option<Asked>],
    ) {
        for (i, ped) in peds.iter().enumerate() {
            if let Some(ped) = *ped {
                self.person(g, ped, asked.get_mut(i).and_then(Option::as_mut));
            }
        }
    }

    /// The people going after a player now: they move, so they aren't held.
    pub(crate) fn moving(&self) -> impl Iterator<Item = Guid> + '_ {
        self.doing
            .iter()
            .filter(|(_, d)| matches!(d.act, Act::Pursue(_)))
            .map(|(g, _)| *g)
    }

    /// Forgets the people not `here`: one made again is told again.
    pub(crate) fn keep(&mut self, now: Instant, here: &HashSet<Guid>) {
        let gone = self.doing.extract_if(|ped, _| !here.contains(ped));
        self.spent.extend(gone.filter_map(|(ped, d)| spent(now, ped, d)));
    }

    /// Frees the spent blocks the game is done with: kept [`KEEP_BLOCK`], and
    /// then until the game says their person is gone or plays something else.
    /// An unread answer keeps the block.
    pub(crate) fn free(&mut self, g: &mut impl Game) {
        let now = g.now();
        self.spent.retain(|s| {
            if now.saturating_duration_since(s.since) < KEEP_BLOCK {
                return true;
            }
            match g.exists(s.ped) {
                Some(false) => false,
                Some(true) => g.plays(s.ped, &s.clip),
                None => true,
            }
        });
    }

    /// FasterMP unloading: the blocks the game may still read are left to it
    /// (a few hundred bytes each), never freed under a task that may run on.
    pub(crate) fn unload(&mut self) {
        for d in self.doing.drain().map(|(_, d)| d) {
            if let Some(block) = d.block {
                std::mem::forget(block);
            }
        }
        for s in self.spent.drain(..) {
            std::mem::forget(s.block);
        }
    }

    /// A person asked to ride: sat in their player's car while the player is
    /// in one here, on their feet beside it once the player got out; asked
    /// again at most every [`REFRESH`] while a seat can't be had.
    fn ride(&mut self, g: &mut impl Game, ped: Guid, asked: &mut Asked, r: Ride) {
        let now = g.now();
        let car = g.car_of(r.target);
        let sits = g.sits_in(ped);
        match (car, sits) {
            (Some(c), Some(v)) if c == v => {
                if !matches!(asked.stage, Stage::On(_)) {
                    asked.stage = Stage::On(now);
                }
                self.put(now, ped, Some(Doing { act: asked.act, block: None, target: Some(c), told: now }));
            }
            (Some(c), _) => {
                if let Some(v) = sits {
                    g.get_out(ped, v);
                }
                // A try for this car a moment ago that found no seat: not again yet.
                let told = self.doing.get(&ped).filter(|d| d.act == asked.act && d.target == Some(c)).map(|d| d.told);
                if told.is_some_and(|t| now.saturating_duration_since(t) < REFRESH) {
                    return;
                }
                let sat = g.seat(ped, c, r.seat);
                self.put(now, ped, Some(Doing { act: asked.act, block: None, target: Some(c), told: now }));
                if !sat && told.is_none() {
                    g.log("people: a placed person found no free seat to ride in".into());
                }
                asked.stage = Stage::Due(None);
            }
            (None, Some(v)) => {
                g.get_out(ped, v);
                self.put(now, ped, Some(Doing { act: asked.act, block: None, target: None, told: now }));
                asked.stage = Stage::Due(None);
            }
            // Their player on foot or not here: they wait where they are.
            (None, None) => {
                if self.doing.get(&ped).is_some_and(|d| d.act != asked.act) && self.end(g, ped) {
                    self.put(now, ped, None);
                }
                asked.stage = Stage::Due(None);
            }
        }
    }

    fn person(&mut self, g: &mut impl Game, ped: Guid, mut asked: Option<&mut Asked>) {
        let now = g.now();
        let ride = asked.as_ref().and_then(|a| match a.act {
            Act::Ride(r) => Some(r),
            _ => None,
        });
        if let (Some(r), Some(asked)) = (ride, asked.as_deref_mut()) {
            return self.ride(g, ped, asked, r);
        }
        let Some(asked) = asked else {
            // Kept until the game took the stand: tried again next turn.
            if self.doing.contains_key(&ped) && self.end(g, ped) {
                self.put(now, ped, None);
            }
            return;
        };
        if let (Stage::On(_), Act::Pursue(p)) = (asked.stage, asked.act)
            && let Some((told_target, told)) = self.doing.get(&ped).map(|d| (d.target, d.told))
        {
            match g.target(p.target) {
                // Their player is not here (gone out of range, left, or
                // between two copies): held where they got to, and off again
                // once the player is back.
                None => {
                    if self.end(g, ped) {
                        self.put(now, ped, None);
                        asked.stage = Stage::Due(None);
                    }
                    return;
                }
                // The player's copy was made again: after the new one.
                Some(t) if Some(t) != told_target => asked.stage = Stage::Due(None),
                Some(t) => {
                    if now.saturating_duration_since(told) >= REFRESH && lagging(g, ped, t, &p) {
                        if let Some((weapon, rounds)) = p.weapon {
                            g.arm(ped, weapon, rounds, false);
                        }
                        if g.start(ped, &asked.act, Some(t)).is_ok()
                            && let Some(d) = self.doing.get_mut(&ped)
                        {
                            d.told = now;
                        }
                    }
                    return;
                }
            }
        }
        if let Stage::On(since) = asked.stage {
            if !self.doing.contains_key(&ped) {
                // Another person in the same place: made again.
                asked.stage = if asked.act.ends() {
                    Stage::Over
                } else {
                    Stage::Due(None)
                };
            } else if let Act::Clip(clip) = &asked.act
                && asked.act.ends()
                && now.saturating_duration_since(since) > SETTLE
                && !g.plays(ped, clip)
            {
                self.put(now, ped, None);
                asked.stage = Stage::Over;
            }
        }
        let Stage::Due(since) = asked.stage else {
            return;
        };
        // Waited for since then (the clip to load, or the game to take the
        // act): given up after `LOAD_WITHIN`, said in the log.
        let waited = |g: &mut dyn FnMut(String), why: &str| {
            let since = since.unwrap_or(now);
            if now.saturating_duration_since(since) > LOAD_WITHIN {
                g(format!("people: a placed person's {why} within {} s", LOAD_WITHIN.as_secs()));
                Stage::Over
            } else {
                Stage::Due(Some(since))
            }
        };
        if let Some(clip) = asked.act.clip()
            && !g.loaded(clip.dict)
        {
            let why = format!("clip {:08X}/{:08X} not loaded", clip.dict, clip.clip);
            asked.stage = waited(&mut |l| g.log(l), &why);
            return;
        }
        // A pursuit waits for its player to be here, for as long as it takes:
        // that is no failure of the game's.
        let target = match asked.act {
            Act::Pursue(p) => match g.target(p.target) {
                Some(t) => Some(t),
                None => return,
            },
            _ => None,
        };
        // One clip takes over from another, as on the player, and a pursuit
        // from the same one (after a new copy of its player); anything else
        // ends first. The old act stays theirs until the game took the stand.
        let goes_on = |a: &Act, b: &Act| (a.clip().is_some() && b.clip().is_some()) || a == b;
        if self
            .doing
            .get(&ped)
            .is_some_and(|d| !goes_on(&d.act, &asked.act))
        {
            if !self.end(g, ped) {
                asked.stage = waited(&mut |l| g.log(l), "act not ended");
                return;
            }
            self.put(now, ped, None);
        }
        if let Act::Pursue(Pursuit {
            weapon: Some((weapon, rounds)),
            ..
        }) = asked.act
        {
            g.arm(ped, weapon, rounds, true);
        }
        match g.start(ped, &asked.act, target) {
            Ok(block) => {
                self.put(
                    now,
                    ped,
                    Some(Doing {
                        act: asked.act,
                        block,
                        target,
                        told: now,
                    }),
                );
                asked.stage = Stage::On(now);
            }
            // Not taken: what went on before goes on, and it is tried again.
            Err(()) => asked.stage = waited(&mut |l| g.log(l), "act not taken"),
        }
    }

    /// Asks the game to end what `ped` does: whether it took it. One that
    /// went after someone is held again where it got to.
    fn end(&mut self, g: &mut impl Game, ped: Guid) -> bool {
        let was = self.doing.get(&ped).map(|d| d.act);
        if !g.stand(ped) {
            return false;
        }
        if matches!(was, Some(Act::Pursue(_))) {
            g.hold(ped);
        }
        // A rider asked something else gets out first.
        if matches!(was, Some(Act::Ride(_)))
            && let Some(v) = g.sits_in(ped)
        {
            g.get_out(ped, v);
        }
        true
    }

    /// Whether `ped` is pursuing someone now (a walk leaves it alone).
    pub(crate) fn pursuing(&self, ped: Guid) -> bool {
        self.doing
            .get(&ped)
            .is_some_and(|d| matches!(d.act, Act::Pursue(_)))
    }

    /// `ped` does this now, or nothing: what it did before.
    fn put(&mut self, now: Instant, ped: Guid, doing: Option<Doing>) -> Option<Act> {
        let before = match doing {
            Some(d) => self.doing.insert(ped, d),
            None => self.doing.remove(&ped),
        }?;
        let act = before.act;
        self.spent.extend(spent(now, ped, before));
        Some(act)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Guid = Guid { low: 1, high: 1 };
    const B: Guid = Guid { low: 2, high: 1 };
    const LOOP: Clip = Clip {
        dict: 7,
        clip: 8,
        once: false,
        duration: None,
    };
    const ONCE: Clip = Clip { once: true, ..LOOP };

    struct Fake {
        now: Instant,
        loaded: bool,
        plays: bool,
        /// Calls that do not reach the game.
        failing: bool,
        exists: Option<bool>,
        /// Each player's ped here.
        targets: HashMap<u32, Guid>,
        gap: Option<f32>,
        fighting: Option<bool>,
        calls: Vec<String>,
        /// The dictionaries asked for.
        dicts: Vec<u32>,
        /// Each player's car here, and the car the person sits in.
        cars: HashMap<u32, Guid>,
        sitting: Option<Guid>,
        /// Whether a seat is free.
        free: bool,
    }

    impl Fake {
        fn new() -> Fake {
            Fake {
                now: Instant::now(),
                loaded: true,
                plays: true,
                failing: false,
                exists: Some(true),
                targets: HashMap::new(),
                gap: None,
                fighting: None,
                cars: HashMap::new(),
                sitting: None,
                free: true,
                calls: Vec::new(),
                dicts: Vec::new(),
            }
        }
        fn later(&mut self, ms: u64) {
            self.now += Duration::from_millis(ms);
        }
        fn took(&mut self) -> Vec<String> {
            std::mem::take(&mut self.calls)
        }
    }

    impl Game for Fake {
        fn now(&mut self) -> Instant {
            self.now
        }
        fn loaded(&mut self, dict: u32) -> bool {
            self.dicts.push(dict);
            self.loaded
        }
        fn start(
            &mut self,
            ped: Guid,
            act: &Act,
            target: Option<Guid>,
        ) -> Result<Option<Block>, ()> {
            let chase;
            let name = match act {
                Act::HandsUp => "hands up",
                Act::Cower => "cower",
                Act::Clip(_) => "clip",
                Act::Ride(_) => "ride",
                Act::Pursue(p) => {
                    let what = if p.attack { "attack" } else { "chase" };
                    chase = format!("{what} {}", target.map_or(0, |t| t.low));
                    chase.as_str()
                }
            };
            let block = act.clip().map(|_| crate::anim::PlayBlock::zeroed());
            if self.failing {
                self.calls.push(format!("{} {name} failed", ped.low));
                return Err(());
            }
            self.calls.push(format!("{} {name}", ped.low));
            Ok(block)
        }
        fn stand(&mut self, ped: Guid) -> bool {
            if self.failing {
                self.calls.push(format!("{} stand failed", ped.low));
                return false;
            }
            self.calls.push(format!("{} stand", ped.low));
            true
        }
        fn exists(&mut self, _: Guid) -> Option<bool> {
            self.exists
        }
        fn plays(&mut self, _: Guid, _: &Clip) -> bool {
            self.plays
        }
        fn log(&mut self, _: String) {
            self.calls.push("log".into());
        }
        fn target(&mut self, id: u32) -> Option<Guid> {
            self.targets.get(&id).copied()
        }
        fn gap(&mut self, _: Guid, _: Guid) -> Option<f32> {
            self.gap
        }
        fn fighting(&mut self, _: Guid) -> Option<bool> {
            self.fighting
        }
        fn arm(&mut self, ped: Guid, weapon: u32, rounds: u32, give: bool) {
            let how = if give { "give" } else { "draw" };
            self.calls
                .push(format!("{} {how} {weapon:x} {rounds}", ped.low));
        }
        fn hold(&mut self, ped: Guid) {
            self.calls.push(format!("{} hold", ped.low));
        }
        fn car_of(&mut self, id: u32) -> Option<Guid> {
            self.cars.get(&id).copied()
        }
        fn sits_in(&mut self, _: Guid) -> Option<Guid> {
            self.sitting
        }
        fn seat(&mut self, ped: Guid, car: Guid, _: Option<i32>) -> bool {
            if !self.free {
                self.calls.push(format!("{} no seat", ped.low));
                return false;
            }
            self.calls.push(format!("{} sits in {}", ped.low, car.low));
            self.sitting = Some(car);
            true
        }
        fn get_out(&mut self, ped: Guid, car: Guid) {
            self.calls.push(format!("{} out of {}", ped.low, car.low));
            self.sitting = None;
        }
    }

    /// One frame for one person's place: `ped` stands there, or nobody.
    fn frame(acts: &mut Acts, g: &mut Fake, ped: Option<Guid>, slot: &mut Option<Asked>) {
        acts.turn(g, &[ped], std::slice::from_mut(slot));
        acts.keep(g.now, &ped.into_iter().collect());
        acts.free(g);
    }

    #[test]
    fn an_act_is_told_once_and_standing_ends_it() {
        let (mut acts, mut g, mut slot) = (Acts::default(), Fake::new(), None);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert!(g.took().is_empty(), "nobody asked anything: left alone");
        for _ in 0..3 {
            ask(&mut slot, Some(Act::HandsUp));
            frame(&mut acts, &mut g, Some(A), &mut slot);
        }
        assert_eq!(g.took(), ["1 hands up"]);
        ask(&mut slot, Some(Act::Cower));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 stand", "1 cower"]);
        for _ in 0..3 {
            ask(&mut slot, None);
            frame(&mut acts, &mut g, Some(A), &mut slot);
        }
        assert_eq!(g.took(), ["1 stand"]);
    }

    #[test]
    fn hands_up_is_the_games_surrender_clip_held_until_they_stand() {
        let (mut acts, mut g, mut slot) = (Acts::default(), Fake::new(), None);
        g.loaded = false;
        ask(&mut slot, Some(Act::HandsUp));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert!(g.took().is_empty(), "waits for the surrender clip's dictionary");
        let surrender = crate::script_markers::joaat("gameplay@interaction_ped@surrender@idle");
        assert_eq!(g.dicts, [surrender]);
        g.loaded = true;
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 hands up"]);
        // A loop: it never ends by itself, and asking again changes nothing.
        g.plays = false;
        g.later(10_000);
        ask(&mut slot, Some(Act::HandsUp));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert!(g.took().is_empty());
        // Standing ends it; its block is left for the game to finish with.
        ask(&mut slot, None);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 stand"]);
        assert_eq!(acts.spent.len(), 1);
    }

    #[test]
    fn a_person_made_again_does_it_again() {
        let (mut acts, mut g) = (Acts::default(), Fake::new());
        for (act, name) in [(Act::HandsUp, "hands up"), (Act::Clip(LOOP), "clip")] {
            let mut slot = None;
            ask(&mut slot, Some(act));
            // Asked before they came: done when they stand.
            frame(&mut acts, &mut g, None, &mut slot);
            assert!(g.took().is_empty());
            frame(&mut acts, &mut g, Some(A), &mut slot);
            assert_eq!(g.took(), [format!("1 {name}")]);
            frame(&mut acts, &mut g, None, &mut slot);
            frame(&mut acts, &mut g, Some(B), &mut slot);
            assert_eq!(g.took(), [format!("2 {name}")]);
            frame(&mut acts, &mut g, None, &mut slot);
        }
    }

    #[test]
    fn an_act_that_ends_is_done_one_time_and_again_when_asked_again() {
        let (mut acts, mut g, mut slot) = (Acts::default(), Fake::new(), None);
        ask(&mut slot, Some(Act::Clip(ONCE)));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        g.plays = false;
        g.later(100);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert!(
            matches!(
                slot,
                Some(Asked {
                    stage: Stage::On(_),
                    ..
                })
            ),
            "just started"
        );
        g.later(1000);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert!(matches!(
            slot,
            Some(Asked {
                stage: Stage::Over,
                ..
            })
        ));
        assert_eq!(g.took(), ["1 clip"]);
        ask(&mut slot, Some(Act::Clip(ONCE)));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 clip"]);
        // Gone in the middle of it: the next one doesn't do it.
        frame(&mut acts, &mut g, None, &mut slot);
        frame(&mut acts, &mut g, Some(B), &mut slot);
        assert!(g.took().is_empty());
        assert!(
            Act::Clip(Clip {
                duration: Some(5),
                ..LOOP
            })
            .ends()
                && !Act::HandsUp.ends()
        );
    }

    #[test]
    fn a_clip_that_never_loads_is_given_up_and_what_went_on_goes_on() {
        let (mut acts, mut g, mut slot) = (Acts::default(), Fake::new(), None);
        ask(&mut slot, Some(Act::HandsUp));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        g.took();
        g.loaded = false;
        ask(&mut slot, Some(Act::Clip(LOOP)));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        g.later(5001);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["log"]);
        ask(&mut slot, None);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 stand"]);
    }

    #[test]
    fn a_play_block_outlives_its_clip_until_the_game_is_done_with_it() {
        let (mut acts, mut g, mut slot) = (Acts::default(), Fake::new(), None);
        ask(&mut slot, Some(Act::Clip(LOOP)));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        frame(&mut acts, &mut g, None, &mut slot);
        assert_eq!((acts.doing.len(), acts.spent.len()), (0, 1));
        g.later(KEEP_BLOCK.as_millis() as u64);
        // Still playing it, or unread: kept.
        frame(&mut acts, &mut g, None, &mut slot);
        g.exists = None;
        frame(&mut acts, &mut g, None, &mut slot);
        assert_eq!(acts.spent.len(), 1);
        g.exists = Some(true);
        g.plays = false;
        frame(&mut acts, &mut g, None, &mut slot);
        assert!(acts.spent.is_empty());
        // Gone: freed too.
        let mut slot = None;
        ask(&mut slot, Some(Act::Clip(LOOP)));
        frame(&mut acts, &mut g, Some(B), &mut slot);
        frame(&mut acts, &mut g, None, &mut slot);
        g.later(KEEP_BLOCK.as_millis() as u64);
        g.plays = true;
        g.exists = Some(false);
        frame(&mut acts, &mut g, None, &mut slot);
        assert!(acts.spent.is_empty());
    }

    #[test]
    fn unloading_leaves_every_block_to_the_game() {
        let (mut acts, mut g) = (Acts::default(), Fake::new());
        let (mut one, mut two) = (None, None);
        ask(&mut one, Some(Act::Clip(LOOP)));
        ask(&mut two, Some(Act::Clip(LOOP)));
        acts.turn(&mut g, &[Some(A), Some(B)], &mut [one, two]);
        // B goes: its block is spent, A's still in use.
        acts.keep(g.now, &[A].into());
        assert_eq!((acts.doing.len(), acts.spent.len()), (1, 1));
        acts.unload();
        assert_eq!((acts.doing.len(), acts.spent.len()), (0, 0));
    }

    #[test]
    fn a_start_the_game_did_not_take_is_tried_again_and_the_old_act_goes_on() {
        let (mut acts, mut g, mut slot) = (Acts::default(), Fake::new(), None);
        ask(&mut slot, Some(Act::HandsUp));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        g.took();
        // The stand fails: hands stay up, still theirs, nothing started.
        g.failing = true;
        ask(&mut slot, Some(Act::Cower));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 stand failed"]);
        assert!(matches!(acts.doing.get(&A), Some(Doing { act: Act::HandsUp, .. })));
        // The stand goes through, the start does not: tried again next turn.
        g.failing = false;
        let mut once = true;
        acts.turn(&mut FailStart { g: &mut g, once: &mut once }, &[Some(A)], std::slice::from_mut(&mut slot));
        assert_eq!(g.took(), ["1 stand", "1 cower failed"]);
        assert!(matches!(slot, Some(Asked { stage: Stage::Due(Some(_)), .. })));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 cower"]);
        assert!(matches!(slot, Some(Asked { stage: Stage::On(_), .. })));
        // A stand to nothing that fails keeps the act, and is tried again.
        g.failing = true;
        ask(&mut slot, None);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert!(acts.doing.contains_key(&A));
        g.failing = false;
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert!(!acts.doing.contains_key(&A));
        assert_eq!(g.took(), ["1 stand failed", "1 stand"]);
    }

    #[test]
    fn a_start_the_game_never_takes_is_given_up() {
        let (mut acts, mut g, mut slot) = (Acts::default(), Fake::new(), None);
        g.failing = true;
        ask(&mut slot, Some(Act::HandsUp));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        g.later(LOAD_WITHIN.as_millis() as u64 + 1);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert!(matches!(slot, Some(Asked { stage: Stage::Over, .. })));
        assert_eq!(g.took(), ["1 hands up failed", "1 hands up failed", "log"]);
    }

    /// `Fake`, with the next start failing once.
    struct FailStart<'a> {
        g: &'a mut Fake,
        once: &'a mut bool,
    }

    impl Game for FailStart<'_> {
        fn now(&mut self) -> Instant {
            self.g.now()
        }
        fn loaded(&mut self, dict: u32) -> bool {
            self.g.loaded(dict)
        }
        fn start(
            &mut self,
            ped: Guid,
            act: &Act,
            target: Option<Guid>,
        ) -> Result<Option<Block>, ()> {
            if std::mem::take(self.once) {
                self.g.failing = true;
                let r = self.g.start(ped, act, target);
                self.g.failing = false;
                return r;
            }
            self.g.start(ped, act, target)
        }
        fn stand(&mut self, ped: Guid) -> bool {
            self.g.stand(ped)
        }
        fn plays(&mut self, ped: Guid, clip: &Clip) -> bool {
            self.g.plays(ped, clip)
        }
        fn exists(&mut self, ped: Guid) -> Option<bool> {
            self.g.exists(ped)
        }
        fn log(&mut self, line: String) {
            self.g.log(line)
        }
        fn target(&mut self, id: u32) -> Option<Guid> {
            self.g.target(id)
        }
        fn gap(&mut self, ped: Guid, target: Guid) -> Option<f32> {
            self.g.gap(ped, target)
        }
        fn fighting(&mut self, ped: Guid) -> Option<bool> {
            self.g.fighting(ped)
        }
        fn arm(&mut self, ped: Guid, weapon: u32, rounds: u32, give: bool) {
            self.g.arm(ped, weapon, rounds, give)
        }
        fn hold(&mut self, ped: Guid) {
            self.g.hold(ped)
        }
    }

    const PLAYER: u32 = 7;
    const THEM: Guid = Guid { low: 70, high: 1 };
    const THEM_AGAIN: Guid = Guid { low: 71, high: 1 };
    const CHASE: Pursuit = Pursuit {
        target: PLAYER,
        attack: false,
        car: false,
        speed: 2.0,
        distance: 2.0,
        weapon: None,
    };
    const ATTACK: Pursuit = Pursuit {
        attack: true,
        weapon: Some((0x1b06d571, 50)),
        ..CHASE
    };

    #[test]
    fn a_chase_waits_for_its_player_and_goes_after_their_ped() {
        let (mut acts, mut g, mut slot) = (Acts::default(), Fake::new(), None);
        ask(&mut slot, Some(Act::Pursue(CHASE)));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        g.later(LOAD_WITHIN.as_millis() as u64 * 3);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert!(
            g.took().is_empty(),
            "no player here: nothing told, and never given up"
        );
        assert!(matches!(
            slot,
            Some(Asked {
                stage: Stage::Due(_),
                ..
            })
        ));
        g.targets.insert(PLAYER, THEM);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 chase 70"]);
        assert!(acts.pursuing(A));
        assert_eq!(acts.moving().collect::<Vec<_>>(), [A], "on the move: turned at once, never held");
    }

    #[test]
    fn a_chase_is_told_again_only_when_it_fell_behind() {
        let (mut acts, mut g, mut slot) = (Acts::default(), Fake::new(), None);
        g.targets.insert(PLAYER, THEM);
        ask(&mut slot, Some(Act::Pursue(CHASE)));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        g.took();
        g.gap = Some(10.0);
        g.later(REFRESH.as_millis() as u64 - 1);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert!(g.took().is_empty(), "told a moment ago");
        g.later(1);
        g.gap = Some(CHASE.distance + SLACK);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert!(g.took().is_empty(), "close enough");
        g.gap = Some(10.0);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(
            g.took(),
            ["1 chase 70"],
            "behind: told again once, then not before REFRESH"
        );
    }

    #[test]
    fn an_attack_arms_first_and_is_told_again_when_the_game_stops_fighting() {
        let (mut acts, mut g, mut slot) = (Acts::default(), Fake::new(), None);
        g.targets.insert(PLAYER, THEM);
        ask(&mut slot, Some(Act::Pursue(ATTACK)));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 give 1b06d571 50", "1 attack 70"]);
        g.later(REFRESH.as_millis() as u64);
        g.fighting = Some(true);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        g.fighting = None;
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert!(g.took().is_empty(), "fighting, or unread: left to the game");
        g.fighting = Some(false);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(
            g.took(),
            ["1 draw 1b06d571 50", "1 attack 70"],
            "never given twice"
        );
    }

    #[test]
    fn a_new_copy_of_the_player_is_gone_after_without_a_stand() {
        let (mut acts, mut g, mut slot) = (Acts::default(), Fake::new(), None);
        g.targets.insert(PLAYER, THEM);
        ask(&mut slot, Some(Act::Pursue(CHASE)));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        g.took();
        g.targets.insert(PLAYER, THEM_AGAIN);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 chase 71"]);
    }

    #[test]
    fn a_pursuit_whose_player_goes_is_held_and_starts_again_when_they_are_back() {
        let (mut acts, mut g, mut slot) = (Acts::default(), Fake::new(), None);
        g.targets.insert(PLAYER, THEM);
        ask(&mut slot, Some(Act::Pursue(CHASE)));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        g.took();
        g.targets.clear();
        frame(&mut acts, &mut g, Some(A), &mut slot);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 stand", "1 hold"]);
        assert!(!acts.pursuing(A));
        g.targets.insert(PLAYER, THEM);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 chase 70"]);
    }

    #[test]
    fn standing_ends_a_pursuit_and_holds_them_where_they_got_to() {
        let (mut acts, mut g, mut slot) = (Acts::default(), Fake::new(), None);
        g.targets.insert(PLAYER, THEM);
        ask(&mut slot, Some(Act::Pursue(CHASE)));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        g.took();
        ask(&mut slot, None);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 stand", "1 hold"]);
        // From a chase to an attack: the chase ends first.
        ask(&mut slot, Some(Act::Pursue(CHASE)));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        ask(&mut slot, Some(Act::Pursue(ATTACK)));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(
            g.took(),
            [
                "1 chase 70",
                "1 stand",
                "1 hold",
                "1 give 1b06d571 50",
                "1 attack 70"
            ]
        );
        // Hands up after: no hold for a stand that ends hands up.
        ask(&mut slot, Some(Act::HandsUp));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        ask(&mut slot, None);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 stand", "1 hold", "1 hands up", "1 stand"]);
    }

    const CAR: Guid = Guid { low: 90, high: 1 };

    /// A rider waits on foot while their player walks, sits in the player's car once
    /// they're in one, gets out beside it when the player does, and gets in again.
    #[test]
    fn a_rider_sits_in_their_players_car_and_gets_out_with_them() {
        let (mut acts, mut g, mut slot) = (Acts::default(), Fake::new(), None);
        g.targets.insert(PLAYER, THEM);
        ask(&mut slot, Some(Act::Ride(Ride { target: PLAYER, seat: Some(0) })));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert!(g.took().is_empty(), "player on foot: they wait");
        g.cars.insert(PLAYER, CAR);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 sits in 90"], "in once, then left sitting");
        g.cars.clear();
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 out of 90"], "the player got out: so do they");
        g.cars.insert(PLAYER, CAR);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 sits in 90"], "and back in with them");
    }

    /// No free seat: tried again every REFRESH, said in the log once.
    #[test]
    fn a_rider_with_no_seat_tries_again_now_and_then() {
        let (mut acts, mut g, mut slot) = (Acts::default(), Fake::new(), None);
        g.targets.insert(PLAYER, THEM);
        g.cars.insert(PLAYER, CAR);
        g.free = false;
        ask(&mut slot, Some(Act::Ride(Ride { target: PLAYER, seat: None })));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 no seat", "log"]);
        g.later(REFRESH.as_millis() as u64);
        g.free = true;
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 sits in 90"]);
    }

    /// Asked to stand while riding: out of the car first.
    #[test]
    fn a_rider_told_to_stand_gets_out() {
        let (mut acts, mut g, mut slot) = (Acts::default(), Fake::new(), None);
        g.targets.insert(PLAYER, THEM);
        g.cars.insert(PLAYER, CAR);
        ask(&mut slot, Some(Act::Ride(Ride { target: PLAYER, seat: None })));
        frame(&mut acts, &mut g, Some(A), &mut slot);
        g.took();
        ask(&mut slot, None);
        frame(&mut acts, &mut g, Some(A), &mut slot);
        assert_eq!(g.took(), ["1 stand", "1 out of 90"]);
    }

}
