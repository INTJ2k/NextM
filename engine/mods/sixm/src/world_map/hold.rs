//! A player held still on the way to a place on the server's map: when they may be let go, and
//! where else they go when no ground comes. No natives here: [`super`] reads the game into a
//! [`Seen`] and does what an [`Act`] says.
//!
//! There is one hold at a time ([`super::State::hold`] puts a new one in the old one's place).
//! While anything is still to come around the place it waits, however long: a slow computer is no
//! missing map. A place is given up only once everything is there and there is still no ground;
//! then the map's other places take turns for as long as the map runs. Off the map it goes only
//! once the map itself is gone ([`RESTART`]).

use std::time::{Duration, Instant};

/// With ground, but not everything in: they stand on it after this long,
pub(super) const MOST: Duration = Duration::from_secs(120);
/// or after this long without anything coming in: something won't come.
pub(super) const STALL: Duration = Duration::from_secs(30);
/// Everything is in and there is still no ground: this long, then the next place.
pub(super) const NO_GROUND: Duration = Duration::from_secs(15);
/// Everything is in and there is still no ground: this long, then the map's water counts as it. The
/// game may read no ground on a street for some 7 s after the way in, though it is there; taken for
/// water at once, a player who came back was let go into the street, 7 m under it (live 2026-12-23).
pub(super) const WET: Duration = Duration::from_secs(10);
/// How often a place whose ground reads but doesn't carry is tried again, once everything is in.
const FALLS: u32 = 3;
/// How long the ground must read the same before it counts.
const STEADY: Duration = Duration::from_millis(400);
/// Ground far under a place asked for: this long, as what they stood on may only not read yet.
const DEEP: Duration = Duration::from_secs(3);
/// How long the player is watched once let go: ground that doesn't carry them shows here.
pub(super) const TRIAL: Duration = Duration::from_millis(1200);
/// How far below the ground they were put on they have fallen through it.
const FELL: f32 = 2.0;
/// How long a world may be gone (its resource restarts) before the player is taken off its map.
pub(super) const RESTART: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Goal {
    /// One of the world's spawns: `pos` is on the ground.
    Spawn(usize),
    /// Asked for: `pos` is where the body goes.
    Place,
    /// Asked for without a height: the top of what is there.
    Top,
    /// Where they last stood; `pos` is where the body was.
    Back,
    /// The same, off the map: needs no world.
    Out,
    /// Where a bridge to a map beside the game's own world stands on the game's own ground: `pos`
    /// is on it. Needs no world either.
    Landing(usize),
}

impl Goal {
    /// A place in the game's own world.
    pub(super) fn off_map(self) -> bool {
        matches!(self, Goal::Out | Goal::Landing(_))
    }

    /// `pos` is on the ground, not where the body goes.
    pub(super) fn on_ground(self) -> bool {
        matches!(self, Goal::Spawn(_) | Goal::Landing(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Dest {
    pub pos: [f32; 3],
    pub heading: Option<f32>,
    pub goal: Goal,
}

/// What the game reads now.
#[derive(Clone, Copy, Debug)]
pub(super) struct Seen {
    pub alive: bool,
    /// The body's height.
    pub z: f32,
    /// What is still to come around the place; `None` before that is known.
    pub left: Option<usize>,
    pub ground: Option<f32>,
    /// A world runs.
    pub world: bool,
    /// The body is far from the place, on ground: something else put it there.
    pub elsewhere: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Act {
    Wait,
    /// Move there, still held.
    Go(Dest),
    /// The ground didn't carry them, or they were taken away over none: back to the same place,
    /// still held.
    Again,
    /// Let go: on the ground at this height, or (`None`) at the height asked for, over it.
    LetGo(Option<f32>),
    /// Standing. Over.
    Done,
    /// Dead: the respawn takes it from here.
    Dead,
    /// The map is gone, and no place off it has ground.
    GiveUp,
}

#[derive(Clone, Debug)]
pub(super) struct Hold {
    pub dest: Dest,
    /// Where to next on the map, in order.
    next: Vec<Dest>,
    /// Where to off the map, once that is gone.
    out: Vec<Dest>,
    /// The places on the map it went on from: what loads there is kept.
    been: Vec<[f32; 3]>,
    /// How often ground here read and didn't carry.
    falls: u32,
    /// Since it is held for `dest`.
    since: Instant,
    left: Option<usize>,
    changed: Instant,
    all_in: Option<Instant>,
    ground: Option<(f32, Instant)>,
    /// Let go on ground at this height, then.
    trial: Option<(f32, Instant)>,
    lost: Option<Instant>,
}

impl Hold {
    /// `next`: the places to try when `dest` has no ground, in order.
    pub(super) fn new(dest: Dest, next: Vec<Dest>, now: Instant) -> Self {
        let (out, next) = next.into_iter().partition(|d| d.goal.off_map());
        Self {
            dest,
            next,
            out,
            been: Vec::new(),
            falls: 0,
            since: now,
            left: None,
            changed: now,
            all_in: None,
            ground: None,
            trial: None,
            lost: None,
        }
    }

    /// Whether the body is let go and only watched.
    pub(super) fn watched(&self) -> bool {
        self.trial.is_some()
    }

    /// Whether what has no ground here by now is water.
    pub(super) fn wet(&self, now: Instant) -> bool {
        self.all_in.is_some_and(|t| now.duration_since(t) >= WET)
    }

    /// Where they last stood before this, for a hold that takes this one's place.
    pub(super) fn back(&self) -> Option<Dest> {
        self.next
            .iter()
            .chain([&self.dest])
            .find(|d| d.goal == Goal::Back)
            .copied()
    }

    /// Other places to try after this one (a world came back while it was held).
    pub(super) fn then(&mut self, next: Vec<Dest>) {
        (self.out, self.next) = next.into_iter().partition(|d| d.goal.off_map());
    }

    /// The places on the map it was held at before this one.
    pub(super) fn been(&self) -> &[[f32; 3]] {
        &self.been
    }

    /// On to the next place. `world`: the map runs.
    fn go(&mut self, now: Instant, world: bool) -> Act {
        let off = self.dest.goal.off_map();
        if matches!(self.dest.goal, Goal::Spawn(_)) {
            // The map's spawns take turns: ground may come there yet.
            self.next.push(self.dest);
        }
        let dest = if off && !self.out.is_empty() || !world {
            (!self.out.is_empty()).then(|| self.out.remove(0))
        } else {
            (!self.next.is_empty()).then(|| self.next.remove(0))
        };
        let Some(dest) = dest else {
            return Act::GiveUp;
        };
        let mut been = std::mem::take(&mut self.been);
        if !off && !been.contains(&self.dest.pos) {
            been.push(self.dest.pos);
        }
        *self = Self {
            next: std::mem::take(&mut self.next),
            out: std::mem::take(&mut self.out),
            been,
            lost: self.lost,
            ..Self::new(dest, Vec::new(), now)
        };
        Act::Go(dest)
    }

    /// Let go in vain: held at the same place again, and next time not before the ground has read
    /// the same for longer.
    fn again(&mut self, now: Instant, world: bool) -> Act {
        self.falls += 1;
        (self.trial, self.ground) = (None, None);
        if self.falls >= FALLS && self.left == Some(0) {
            return self.go(now, world);
        }
        Act::Again
    }

    /// Where the player is put down over ground at `ground`.
    fn put(&self, ground: f32) -> Option<f32> {
        match self.dest.goal {
            Goal::Spawn(_) | Goal::Landing(_) | Goal::Top => Some(ground),
            // Asked for in the air: from there, as asked, now that there is ground to fall on.
            Goal::Place | Goal::Back | Goal::Out => (-1.5..=3.0)
                .contains(&(self.dest.pos[2] - ground))
                .then_some(ground),
        }
    }

    pub(super) fn step(&mut self, now: Instant, seen: &Seen) -> Act {
        if !seen.alive {
            return Act::Dead;
        }
        if seen.world || self.dest.goal.off_map() {
            self.lost = None;
        } else {
            let lost = *self.lost.get_or_insert(now);
            if now.duration_since(lost) < RESTART {
                // Nothing to wait for here yet: the limits start again with the world.
                (self.since, self.changed, self.all_in) = (now, now, None);
                return Act::Wait;
            }
            return self.go(now, false);
        }
        if let Some((stand, at)) = self.trial {
            if seen.elsewhere {
                // A script or the staff moved them: they stand where those want them.
                return Act::Done;
            }
            if seen.z < stand - FELL {
                return self.again(now, seen.world);
            }
            return if now.duration_since(at) >= TRIAL {
                Act::Done
            } else {
                Act::Wait
            };
        }
        if seen.left != self.left {
            (self.left, self.changed) = (seen.left, now);
        }
        if seen.left == Some(0) {
            self.all_in.get_or_insert(now);
        } else {
            self.all_in = None;
        }
        self.ground = match (seen.ground, self.ground) {
            (Some(g), Some((was, at))) if (g - was).abs() < 0.2 => Some((was, at)),
            (Some(g), _) => Some((g, now)),
            (None, _) => None,
        };
        let since = |t: Instant| now.duration_since(t);
        let ground = self
            .ground
            .filter(|(g, at)| {
                let steady = if self.put(*g).is_some() { STEADY } else { DEEP };
                since(*at) >= steady * (1 << self.falls.min(5))
            })
            .map(|(g, _)| g);
        let late = since(self.since) >= MOST || since(self.changed) >= STALL;
        // The last place there is gets more time: after it they are let go wherever they are.
        let last = self.dest.goal.off_map()
            && self.out.is_empty()
            && (self.next.is_empty() || !seen.world);
        let enough = if last { MOST } else { NO_GROUND };
        let none = self.all_in.is_some_and(|t| since(t) >= enough);
        match ground {
            // Late with ground but not everything in: something won't come, and they can stand.
            Some(g) if self.all_in.is_some() || late => {
                let put = self.put(g);
                self.trial = Some((put.unwrap_or(g), now));
                Act::LetGo(put)
            }
            None if none => self.go(now, seen.world),
            _ => Act::Wait,
        }
    }
}

/// The spawn to arrive at: away from the others, players spread over what is equally free by
/// `seed` (their id). `not`: which are no choice now.
pub(super) fn choose(
    spawns: &[[f32; 3]],
    others: &[[f32; 3]],
    seed: usize,
    not: impl Fn(usize) -> bool,
) -> Option<usize> {
    /// From here on, further off is no better.
    const ENOUGH: f32 = 40.0;
    let n = spawns.len();
    let room = |i: usize| {
        others
            .iter()
            .map(|o| {
                (0..3)
                    .map(|k| (o[k] - spawns[i][k]).powi(2))
                    .sum::<f32>()
                    .sqrt()
            })
            .fold(ENOUGH, f32::min)
    };
    (0..n)
        .map(|k| (seed % n + k) % n)
        .filter(|i| !not(*i))
        .fold(None, |best: Option<(usize, f32)>, i| {
            match (best, room(i)) {
                (Some((_, had)), r) if r <= had => best,
                (_, r) => Some((i, r)),
            }
        })
        .map(|(i, _)| i)
}

/// The height that tells whether a body let go fell through: its own `z`, unless it is `off`
/// metres to the side. A few are a step, a jump or a slide off something; [`FAR`] off, the game
/// took them back to where they last stood, as it does with a body under the ground, or something
/// else moved them.
pub(super) fn height(off: f32, z: f32) -> f32 {
    match off {
        o if o < 1.5 => z,
        o if o < FAR => f32::INFINITY,
        _ => f32::NEG_INFINITY,
    }
}

/// A body let go and this far off (m) didn't walk there.
pub(super) const FAR: f32 = 25.0;

/// A body this near its place (m) is left alone there.
pub(super) const DRIFT: f32 = 5.0;

/// A body this near a new place (m) isn't moved to it.
const HERE: f32 = 0.75;

/// One thing to do to the body. Never two at one look (they are 100 ms apart).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Step {
    Thaw,
    Put,
    Freeze,
}

/// Ways to move the player there on the way in, by [`Keep::how`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum How {
    /// As it is, its tasks kept.
    Plain,
    /// Its tasks ended first.
    Tasks,
}

/// What brings a body to its place and keeps it there.
///
/// Moved 22 km to where nothing solid is yet, the game says the body is frozen by the next look,
/// before we froze it, and reads it 20 m and more off, on the line back to where it came from, some
/// 300 m further every second (live). Why isn't known. It is there once the ground is. So it is
/// moved free, frozen only where the game reads it at its place, and moved again after every
/// [`PAUSE`] while it isn't.
#[derive(Default)]
pub(super) struct Keep {
    freed: bool,
    /// When it was moved last, and how often in vain before that.
    put: Option<Instant>,
    again: u32,
}

impl Keep {
    /// How often it was moved in vain.
    pub(super) fn again(&self) -> u32 {
        self.again
    }

    /// How to move it now. Joining, the player is in the scenario their save wakes them in: a task that
    /// takes the body back to its place at some 300 m/s for as long as it runs, whatever is
    /// asked with tasks kept (seen in the game 2026-12-23: 6 s of it, over at once with the tasks
    /// ended). So they end first there, and anywhere a move was in vain.
    pub(super) fn how(&self, joining: bool) -> How {
        if joining || self.again > 0 { How::Tasks } else { How::Plain }
    }

    /// The next thing to do; `off` is how far the game reads the body from its place.
    pub(super) fn step(
        &mut self,
        now: Instant,
        off: Option<f32>,
        frozen: Option<bool>,
    ) -> Option<Step> {
        let away = off.is_some_and(|d| d > DRIFT || d.is_nan());
        if self.put.is_none() && off.is_some_and(|d| d <= HERE) {
            // Where they stand (their map restarts): no move, and still at once.
            self.put = Some(now);
        }
        if let Some(t) = self.put {
            if !away {
                return (off.is_some() && frozen == Some(false)).then_some(Step::Freeze);
            }
            if now.saturating_duration_since(t) < PAUSE {
                // Nothing pulls at a free one.
                return (frozen == Some(true)).then_some(Step::Thaw);
            }
            self.again += 1;
            (self.put, self.freed) = (None, false);
        }
        if frozen != Some(false) && !std::mem::replace(&mut self.freed, true) {
            return Some(Step::Thaw);
        }
        self.put = Some(now);
        Some(Step::Put)
    }
}

/// Everything around the place is in and the game still has no collision there: from when.
#[derive(Default)]
pub(super) struct Asleep {
    since: Option<Instant>,
    asked: bool,
}

/// That long, and the game is asked for the scene.
const ASLEEP: Duration = Duration::from_millis(500);
/// Our own scene load lasts this long at most.
const SCENE_MOST: Duration = Duration::from_secs(2);

impl Asleep {
    /// Whether the scene is asked for now: once a hold.
    pub(super) fn due(&mut self, now: Instant, asleep: bool) -> bool {
        if !asleep {
            self.since = None;
            return false;
        }
        let since = *self.since.get_or_insert(now);
        !self.asked && now.saturating_duration_since(since) >= ASLEEP && !std::mem::replace(&mut self.asked, true)
    }
}

/// Whether our own scene load ends now.
pub(super) fn scene_over(ran: Duration, collision: bool) -> bool {
    collision || ran >= SCENE_MOST
}

/// After the way in from the save, the game once more turns the picture dark, loads the scene
/// around the player and frees them, some 6 s in (live 2026-12-23): our solids are made again then,
/// and a player let go before that would fall. This long they are held again when it does.
const SECOND: Duration = Duration::from_secs(15);

/// This long after the way in began, with the picture `dark` or not: hold them again (`true`), stop
/// looking (`false`), or look on.
pub(super) fn second(since: Duration, held: bool, dark: bool) -> Option<bool> {
    match () {
        _ if since >= SECOND => Some(false),
        _ if dark && !held => Some(true),
        _ => None,
    }
}

/// How long a body gets to be there. At 300 m/s it is some 100 m off by then: the game takes an
/// object let go past 223 m of the player, and the ground made at the place must stay.
const PAUSE: Duration = Duration::from_millis(300);

/// The time a hold counts: the game's own frames, each as at most [`FRAME`]. A game that stands
/// still for many seconds (it does, taken to a far place) loads nothing meanwhile, and the
/// player it holds has not waited in vain.
#[derive(Clone, Copy, Debug)]
pub(super) struct Clock {
    now: Instant,
    seen: Instant,
}

/// The longest a frame counts for.
const FRAME: Duration = Duration::from_secs(1);

impl Clock {
    pub(super) fn new(now: Instant) -> Self {
        Self { now, seen: now }
    }

    /// The hold's time, now that it is `now`.
    pub(super) fn at(&mut self, now: Instant) -> Instant {
        self.now += now.saturating_duration_since(self.seen).min(FRAME);
        self.seen = now;
        self.now
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: fn(u64) -> Duration = Duration::from_secs;
    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn a_street_that_does_not_read_yet_is_neither_water_nor_what_lies_under_it() {
        let t = Instant::now();
        let place = Dest { pos: [0.0, 0.0, 6.9], heading: None, goal: Goal::Place };
        let mut h = Hold::new(place, vec![], t);
        let seen = |ground| Seen { alive: true, z: 6.9, left: Some(0), ground, world: true, elsewhere: false };
        for ms in (0..9900).step_by(100) {
            assert!(!h.wet(t + MS(ms)), "{ms}");
            assert_eq!(h.step(t + MS(ms), &seen(None)), Act::Wait);
        }
        assert!(h.wet(t + S(10)), "nothing but water there");
        // Something 7 m down reads first, then the street.
        let mut h = Hold::new(place, vec![], t);
        for ms in (0..2900).step_by(100) {
            assert_eq!(h.step(t + MS(ms), &seen(Some(0.0))), Act::Wait);
        }
        for ms in (2900..3300).step_by(100) {
            assert_eq!(h.step(t + MS(ms), &seen(Some(6.1))), Act::Wait);
        }
        assert_eq!(h.step(t + MS(3300), &seen(Some(6.1))), Act::LetGo(Some(6.1)));
        // Really in the air over it: let go there, and falling through that ground still shows.
        let mut h = Hold::new(place, vec![], t);
        h.step(t, &seen(Some(0.0)));
        assert_eq!(h.step(t + S(3), &seen(Some(0.0))), Act::LetGo(None));
        assert_eq!(h.step(t + MS(3500), &Seen { z: -2.5, ..seen(None) }), Act::Again);
    }

    #[test]
    fn let_go_before_the_games_second_scene_load_they_are_held_again() {
        assert_eq!(second(S(3), false, false), None);
        assert_eq!(second(S(6), true, true), None, "still held from before");
        assert_eq!(second(S(6), false, true), Some(true));
        assert_eq!(second(S(15), false, true), Some(false), "a script's own fade later on is its own");
    }

    #[test]
    fn the_scene_is_asked_for_once_when_all_is_in_and_nothing_is_solid() {
        let t = Instant::now();
        let mut a = Asleep::default();
        // Things still come in, then it is asleep for a moment only.
        assert!(!a.due(t, false) && !a.due(t + MS(100), true) && !a.due(t + MS(400), true));
        assert!(!a.due(t + MS(500), false) && !a.due(t + MS(600), true) && !a.due(t + MS(1000), true));
        assert!(a.due(t + MS(1100), true));
        assert!(!a.due(t + MS(1200), true) && !a.due(t + S(9), true), "once");
        assert!(!scene_over(MS(1900), false) && scene_over(MS(100), true) && scene_over(S(2), false));
    }

    fn spawn(i: usize) -> Dest {
        Dest {
            pos: [10.0 * i as f32, 0.0, 5.0],
            heading: Some(90.0),
            goal: Goal::Spawn(i),
        }
    }

    fn back() -> Dest {
        Dest {
            pos: [900.0, 0.0, 30.0],
            heading: None,
            goal: Goal::Out,
        }
    }

    fn seen(left: impl Into<Option<usize>>, ground: impl Into<Option<f32>>) -> Seen {
        Seen {
            alive: true,
            z: 6.0,
            left: left.into(),
            ground: ground.into(),
            world: true,
            elsewhere: false,
        }
    }

    /// Steps every 100 ms from `from` until something other than waiting comes, at most `most`.
    fn until(
        h: &mut Hold,
        from: Instant,
        most: Duration,
        seen: impl Fn(Duration) -> Seen,
    ) -> (Act, Duration) {
        let mut t = Duration::ZERO;
        while t <= most {
            let act = h.step(from + t, &seen(t));
            if act != Act::Wait {
                return (act, t);
            }
            t += MS(100);
        }
        (Act::Wait, t)
    }

    #[test]
    fn a_body_is_moved_free_and_frozen_only_once_it_is_there() {
        let t = Instant::now();
        let at = |ms: u64| t + Duration::from_millis(ms);
        let mut k = Keep::default();
        // Frozen where it was: free first, moved at the next look, frozen at the one after.
        assert_eq!(k.step(at(0), Some(22e3), Some(true)), Some(Step::Thaw));
        assert_eq!(k.step(at(100), Some(22e3), Some(false)), Some(Step::Put));
        assert_eq!(k.step(at(200), Some(0.1), Some(false)), Some(Step::Freeze));
        for ms in [300, 5_000, 60_000] {
            assert_eq!(k.step(at(ms), Some(4.9), Some(true)), None);
        }
        // Something else let it go, or can't be read: only frozen again where it is seen.
        assert_eq!(
            k.step(at(61_000), Some(0.1), Some(false)),
            Some(Step::Freeze)
        );
        assert_eq!(k.step(at(61_100), None, Some(false)), None);
        // A free one is moved at once.
        assert_eq!(
            Keep::default().step(t, Some(9.0), Some(false)),
            Some(Step::Put)
        );
        // One that stands there already is only held.
        assert_eq!(
            Keep::default().step(t, Some(0.2), Some(false)),
            Some(Step::Freeze)
        );
        assert_eq!(Keep::default().step(t, Some(0.2), Some(true)), None);
    }

    #[test]
    fn a_move_in_vain_is_tried_again_soon_and_never_frozen_there() {
        let t = Instant::now();
        let mut k = Keep::default();
        let mut puts = vec![];
        for ms in (0..40_000).step_by(100) {
            match k.step(t + Duration::from_millis(ms), Some(34.0), Some(false)) {
                Some(Step::Put) => puts.push(ms),
                None => {}
                s => panic!("{s:?}"),
            }
        }
        assert!(puts.iter().copied().eq((0..40_000).step_by(300)), "{puts:?}");
        assert_eq!(k.again(), 133);
        // Frozen by something else while it is pulled away: free.
        assert_eq!(
            k.step(t + Duration::from_secs(40), Some(34.0), Some(true)),
            Some(Step::Thaw)
        );
        // A game that never says whether it is frozen is asked to free it once, then moved.
        let mut k = Keep::default();
        assert_eq!(k.step(t, None, None), Some(Step::Thaw));
        assert_eq!(k.step(t, None, None), Some(Step::Put));
    }

    #[test]
    fn tasks_end_first_on_the_way_in_and_after_a_move_in_vain() {
        let how = |again, joining| Keep { again, ..Keep::default() }.how(joining);
        assert_eq!(
            [how(0, true), how(5, true), how(0, false), how(1, false)],
            [How::Tasks, How::Tasks, How::Plain, How::Tasks]
        );
    }

    #[test]
    fn a_body_the_game_took_back_has_not_arrived() {
        let t = Instant::now();
        let mut h = Hold::new(spawn(0), vec![back()], t);
        h.step(t, &seen(0, 5.0));
        assert_eq!(h.step(t + STEADY, &seen(0, 5.0)), Act::LetGo(Some(5.0)));
        let gone = Seen {
            z: height(104.0, 1.0),
            ..seen(0, 5.0)
        };
        // Held there again, not somewhere else, and still held while it comes back.
        assert_eq!(h.step(t + STEADY + MS(100), &gone), Act::Again);
        assert!(!h.watched());
        assert_eq!(h.dest, spawn(0));
        assert_eq!((height(1.0, 6.0), height(5.0, 0.0)), (6.0, f32::INFINITY));
    }

    #[test]
    fn who_is_moved_by_something_else_once_let_go_stands_where_that_put_them() {
        // As it went live: a script's plain move 55 ms after the player was let go read as a fall.
        let t = Instant::now();
        let mut h = Hold::new(spawn(1), vec![spawn(0), back()], t);
        h.step(t, &seen(0, 6.0));
        assert_eq!(h.step(t + STEADY, &seen(0, 6.0)), Act::LetGo(Some(6.0)));
        let moved = Seen {
            z: height(750.0, 6.0),
            elsewhere: true,
            // Things around that other place are still to come.
            ..seen(1, None)
        };
        assert_eq!(h.step(t + STEADY + MS(100), &moved), Act::Done);
    }

    #[test]
    fn a_game_that_stands_still_uses_up_none_of_the_limits() {
        let t = Instant::now();
        let mut clock = Clock::new(t);
        let mut h = Hold::new(spawn(0), vec![spawn(1)], t);
        h.step(clock.at(t), &seen(0, None));
        // One frame of a minute: four times what a place without ground gets.
        assert_eq!(h.step(clock.at(t + S(60)), &seen(0, None)), Act::Wait);
        // That long in frames: over.
        let act = (1..=80)
            .map(|k| h.step(clock.at(t + S(60) + MS(200 * k)), &seen(0, None)))
            .find(|a| *a != Act::Wait);
        assert_eq!(act, Some(Act::Go(spawn(1))));
    }

    #[test]
    fn held_until_everything_is_in_and_the_ground_is_there() {
        let t = Instant::now();
        let mut h = Hold::new(spawn(0), vec![spawn(1), back()], t);
        // Ground alone doesn't do: the house around it is still to come.
        let (act, at) = until(&mut h, t, S(60), |t| {
            seen(
                if t < S(3) { 4 } else { 0 },
                if t < S(5) { None } else { Some(5.0) },
            )
        });
        assert_eq!(act, Act::LetGo(Some(5.0)));
        assert!((S(5)..S(6)).contains(&at), "{at:?}");
        assert!(h.watched());
        let (act, on) = until(&mut h, t + at, S(5), |_| seen(0, 5.0));
        assert_eq!(act, Act::Done);
        assert!(on >= TRIAL);
    }

    #[test]
    fn not_let_go_before_it_is_known_what_is_to_come() {
        let t = Instant::now();
        let mut h = Hold::new(spawn(0), vec![back()], t);
        assert_eq!(until(&mut h, t, S(29), |_| seen(None, 5.0)).0, Act::Wait);
        // Nor sent on, however long it takes to know.
        let mut h = Hold::new(spawn(0), vec![spawn(1), back()], t);
        assert_eq!(until(&mut h, t, S(900), |_| seen(None, None)).0, Act::Wait);
    }

    #[test]
    fn slow_parts_are_waited_for_however_long() {
        let t = Instant::now();
        // As it went live: five things that take their time, and no ground before they are there.
        for (left, most) in [(5, S(37)), (1, S(900))] {
            let mut h = Hold::new(spawn(0), vec![spawn(1), back()], t);
            assert_eq!(until(&mut h, t, most, |_| seen(left, None)).0, Act::Wait);
            assert_eq!(h.dest, spawn(0));
            // Then everything is there, and the ground a little later.
            let (act, on) = until(&mut h, t + most, S(60), |t| {
                seen(0, (t >= S(5)).then_some(5.0))
            });
            assert_eq!(act, Act::LetGo(Some(5.0)));
            assert!(on < S(6));
        }
    }

    #[test]
    fn with_ground_a_part_that_never_comes_is_not_waited_for_for_ever() {
        let t = Instant::now();
        let mut h = Hold::new(spawn(0), vec![back()], t);
        let (act, at) = until(&mut h, t, S(200), |_| seen(7, 5.0));
        assert_eq!((act, at), (Act::LetGo(Some(5.0)), STALL));
        // One thing every 20 s.
        let mut h = Hold::new(spawn(0), vec![back()], t);
        let (act, at) = until(&mut h, t, S(200), |t| {
            seen(100 - (t.as_secs() / 20) as usize, 5.0)
        });
        assert_eq!((act, at), (Act::LetGo(Some(5.0)), MOST));
    }

    #[test]
    fn while_the_map_runs_no_ground_never_takes_them_off_it() {
        let t = Instant::now();
        let mut h = Hold::new(spawn(0), vec![spawn(1), back(), spawn(2)], t);
        let (mut at, mut went) = (Duration::ZERO, Vec::new());
        for _ in 0..7 {
            let (act, on) = until(&mut h, t + at, S(200), |_| seen(0, None));
            assert_eq!(on, NO_GROUND);
            at += on;
            match act {
                Act::Go(d) => went.push(d),
                other => panic!("{other:?}"),
            }
        }
        let [a, b, c] = [spawn(0), spawn(1), spawn(2)];
        assert_eq!(went, [b, c, a, b, c, a, b]);
        // What it went on from is kept loaded, each place once.
        assert_eq!(h.been(), [a.pos, b.pos, c.pos]);
        // One spawn is all there is: that one again.
        let mut h = Hold::new(spawn(0), vec![back()], t);
        assert_eq!(
            until(&mut h, t, S(60), |_| seen(0, None)).0,
            Act::Go(spawn(0))
        );
        // The map goes for good meanwhile: off it, and only then.
        let gone = |_| Seen {
            world: false,
            ..seen(0, None)
        };
        assert_eq!(
            until(&mut h, t + S(60), S(60), gone),
            (Act::Go(back()), RESTART)
        );
        // The last place there is: longer, then let go.
        assert_eq!(until(&mut h, t + S(90), S(200), gone), (Act::GiveUp, MOST));
    }

    #[test]
    fn a_place_off_the_map_without_ground_leads_on() {
        let t = Instant::now();
        let landing = Dest {
            goal: Goal::Landing(0),
            ..back()
        };
        let mut h = Hold::new(back(), vec![spawn(0), landing], t);
        assert_eq!(
            until(&mut h, t, S(200), |_| seen(0, None)),
            (Act::Go(landing), NO_GROUND)
        );
        // The map runs still: rather that than nowhere.
        let on = until(&mut h, t + S(20), S(200), |_| seen(0, None));
        assert_eq!(on, (Act::Go(spawn(0)), NO_GROUND));
        assert!(
            h.been().is_empty(),
            "the game's own ground needs no keeping"
        );
    }

    #[test]
    fn ground_that_does_not_carry_is_tried_again_and_only_then_left() {
        let t = Instant::now();
        let falling = |left: usize| {
            move |t: Duration| Seen {
                z: 6.0 - 20.0 * t.as_secs_f32().powi(2),
                ..seen(left, 5.0)
            }
        };
        let mut h = Hold::new(spawn(0), vec![spawn(1)], t);
        let (mut at, mut waits) = (Duration::ZERO, Vec::new());
        for last in [false, false, true] {
            let (act, on) = until(&mut h, t + at, S(9), |_| seen(0, 5.0));
            assert_eq!(act, Act::LetGo(Some(5.0)));
            waits.push(on);
            at += on;
            let (act, on) = until(&mut h, t + at, S(5), falling(0));
            assert_eq!(act, if last { Act::Go(spawn(1)) } else { Act::Again });
            assert!(on < TRIAL && !h.watched());
            at += on;
        }
        // Each time the ground must have read the same for longer.
        assert_eq!(waits, [MS(400), MS(800), MS(1600)]);
        // While things are still to come it stays the same place, however often.
        let mut h = Hold::new(spawn(0), vec![spawn(1)], t);
        let mut at = Duration::ZERO;
        for _ in 0..5 {
            let (act, on) = until(&mut h, t + at, S(60), |_| seen(3, 5.0));
            assert_eq!(act, Act::LetGo(Some(5.0)));
            at += on;
            let (act, on) = until(&mut h, t + at, S(5), falling(3));
            assert_eq!(act, Act::Again);
            at += on;
        }
    }

    #[test]
    fn a_flickering_ground_does_not_count() {
        let t = Instant::now();
        let mut h = Hold::new(spawn(0), vec![spawn(1)], t);
        let (act, at) = until(&mut h, t, S(60), |t| {
            seen(0, (t.as_millis() / 100 % 3 != 0).then_some(5.0))
        });
        assert_eq!((act, at), (Act::Go(spawn(1)), NO_GROUND));
    }

    #[test]
    fn a_place_in_the_air_keeps_its_height_and_one_by_the_ground_stands_on_it() {
        let t = Instant::now();
        let at = |z: f32, goal| Dest {
            pos: [0.0, 0.0, z],
            heading: None,
            goal,
        };
        for (dest, put) in [
            (at(6.0, Goal::Place), Some(5.0)),
            (at(80.0, Goal::Place), None),
            (at(80.0, Goal::Top), Some(5.0)),
            (at(4.0, Goal::Place), Some(5.0)),
        ] {
            let mut h = Hold::new(dest, vec![], t);
            assert_eq!(
                until(&mut h, t, S(5), |_| seen(0, 5.0)).0,
                Act::LetGo(put),
                "{dest:?}"
            );
            // One let go high up isn't told off for falling, only for falling through that ground.
            if put.is_none() {
                for (z, act) in [(20.0, Act::Done), (-20.0, Act::Again)] {
                    let fall = |_| Seen { z, ..seen(0, 5.0) };
                    assert_eq!(until(&mut h.clone(), t + S(5), S(5), fall).0, act);
                }
            }
        }
    }

    #[test]
    fn dead_while_held_ends_it() {
        let t = Instant::now();
        let mut h = Hold::new(spawn(0), vec![back()], t);
        assert_eq!(
            h.step(
                t,
                &Seen {
                    alive: false,
                    ..seen(3, None)
                }
            ),
            Act::Dead
        );
    }

    #[test]
    fn a_restart_while_held_goes_on_and_a_stop_takes_them_off_the_map() {
        let t = Instant::now();
        let mut h = Hold::new(spawn(0), vec![spawn(1), back()], t);
        until(&mut h, t, S(20), |_| seen(5, None));
        // Gone for 5 s and back: the limits count from there.
        let gone = |_| Seen {
            world: false,
            ..seen(None, 5.0)
        };
        assert_eq!(until(&mut h, t + S(20), S(5), gone).0, Act::Wait);
        let (act, at) = until(&mut h, t + S(26), S(60), |t| {
            seen(
                if t < S(20) { 5 } else { 0 },
                if t < S(20) { None } else { Some(5.0) },
            )
        });
        assert_eq!(act, Act::LetGo(Some(5.0)));
        assert!(at >= S(20));
        // Gone for good: not to another spawn of a map that isn't there.
        let mut h = Hold::new(spawn(0), vec![spawn(1), back()], t);
        let (act, at) = until(&mut h, t, S(60), gone);
        assert_eq!((act, at), (Act::Go(back()), RESTART));
        // And off the map no world is needed.
        assert_eq!(
            until(&mut h, t + at, S(5), |_| Seen {
                world: false,
                ..seen(0, 29.0)
            })
            .0,
            Act::LetGo(Some(29.0))
        );
    }

    #[test]
    fn the_way_back_is_kept_for_the_next_hold() {
        let t = Instant::now();
        let stood = Dest {
            goal: Goal::Back,
            ..back()
        };
        assert_eq!(
            Hold::new(spawn(0), vec![stood, spawn(1), back()], t).back(),
            Some(stood)
        );
        assert_eq!(Hold::new(stood, vec![], t).back(), Some(stood));
        assert_eq!(Hold::new(spawn(0), vec![back()], t).back(), None);
    }

    #[test]
    fn players_are_spread_over_the_spawns() {
        let spawns = [[0.0; 3], [100.0, 0.0, 0.0], [200.0, 0.0, 0.0]];
        // Nobody there: by the seed.
        assert_eq!(
            [0, 1, 2, 3].map(|s| choose(&spawns, &[], s, |_| false).unwrap()),
            [0, 1, 2, 0]
        );
        // Somebody at the seed's one: the next free one.
        assert_eq!(choose(&spawns, &[[101.0, 0.0, 0.0]], 1, |_| false), Some(2));
        // Somebody at each: the one with the most room.
        assert_eq!(
            choose(
                &spawns,
                &[[1.0, 0.0, 0.0], [105.0, 0.0, 0.0], [203.0, 0.0, 0.0]],
                0,
                |_| false
            ),
            Some(1)
        );
        assert_eq!(choose(&spawns, &[], 1, |i| i == 1), Some(2));
        assert_eq!(choose(&spawns[..1], &[], 5, |i| i == 0), None);
    }
}
