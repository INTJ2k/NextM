//! A player asking for a shared object (`ClientMsg::Take`): how far from its
//! stored place the ask may come, and the log of refusals.
//!
//! The new driver's game drives the car as soon as they sit at its wheel,
//! while the server's stored place only moves with the old owner's states.
//! A fixed 15 m would refuse a driver who moved off before the grant, every
//! time they asked again. The budget allows for how far they could have gone.
//!
//! A script's ask (FiveM's `NetworkRequestControlOfEntity`, a `Take` with
//! `script`) comes from a player who need not sit in the car: a car-key or
//! tow script on a car beside them. It has the same rules but the seat's,
//! plus its own: nobody may sit at the car's wheel ([`Refusal::OtherAtWheel`]),
//! the asker must be within [`SCRIPT_WITHIN`] of it, and a player gets at most
//! [`SCRIPT_GRANTS`] such cars in [`SCRIPT_WINDOW`] ([`ScriptGrants`]).
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// A player asking for an object gets it within this distance (m) of it,
/// plus [`budget`]'s allowance for motion and lag.
pub const TAKE_WITHIN: f32 = 15.0;
/// Never further than this (m), however fast or late: a seat link is only
/// admitted near the car, so a real driver is far inside it.
pub const TAKE_MOST: f32 = 200.0;
/// The lag counted for a moving asker, at most.
const LAG_MOST: Duration = Duration::from_secs(2);
/// A refused ask waits this long for the owner to leave the wheel, or for
/// the asker's own state at the wheel: the server tries it again then,
/// without waiting for the next ask (a second later).
pub const PENDING_FOR: Duration = Duration::from_millis(1500);
/// A script's ask is granted within this distance (m) of the object's
/// stored place, moving or not: the asker need not be at it, as a driver is.
pub const SCRIPT_WITHIN: f32 = 50.0;
/// A player's scripts get at most this many objects ...
pub const SCRIPT_GRANTS: usize = 10;
/// ... in this long.
pub const SCRIPT_WINDOW: Duration = Duration::from_secs(10);
/// The same refusal of the same ask is logged at most this often.
const LOG_EVERY: Duration = Duration::from_secs(5);

/// What the server knows of an ask.
#[derive(Clone, Copy, Debug)]
pub struct Ask {
    /// From the asker's own last place to the object's stored place.
    pub dist_m: f32,
    /// The asker's speed (m/s), from their last state.
    pub speed: f32,
    /// The asker's round trip.
    pub rtt: Duration,
    /// How old the asker's last place is.
    pub pose_age: Duration,
    /// How far the asker went since they sat at this car's wheel (m).
    pub moved_at_wheel: f32,
}

/// How far (m) the ask may come from the stored place: the base, what the
/// asker covers in their lag, and what they drove since taking the wheel.
pub fn budget(a: &Ask) -> f32 {
    let speed = if a.speed.is_finite() { a.speed.abs() } else { 0.0 };
    let moved = if a.moved_at_wheel.is_finite() { a.moved_at_wheel.max(0.0) } else { 0.0 };
    let lag = (a.rtt + a.pose_age).min(LAG_MOST).as_secs_f32();
    (TAKE_WITHIN + speed * lag + moved).min(TAKE_MOST)
}

/// None when the ask is near enough, else the refusal.
pub fn too_far(a: &Ask) -> Option<Refusal> {
    let allowed = budget(a);
    (a.dist_m.is_nan() || a.dist_m > allowed).then_some(Refusal::TooFar { dist_m: a.dist_m, allowed_m: allowed })
}

/// [`too_far`] for a script's ask: [`SCRIPT_WITHIN`], or a driver's budget
/// when that is more (a script asking for the car its player drives).
pub fn script_too_far(a: &Ask) -> Option<Refusal> {
    let allowed = budget(a).max(SCRIPT_WITHIN);
    (a.dist_m.is_nan() || a.dist_m > allowed).then_some(Refusal::TooFar { dist_m: a.dist_m, allowed_m: allowed })
}

/// Objects granted to each player's scripts lately: [`SCRIPT_GRANTS`] in
/// [`SCRIPT_WINDOW`] at most, so a script can't sweep up every car around.
#[derive(Default)]
pub struct ScriptGrants {
    given: HashMap<u32, Vec<Instant>>,
}

impl ScriptGrants {
    /// Whether player `who` may have one more now.
    pub fn allows(&mut self, who: u32, now: Instant) -> bool {
        if self.given.len() > 256 {
            self.given.retain(|_, t| t.iter().any(|t| now.saturating_duration_since(*t) < SCRIPT_WINDOW));
        }
        let given = self.given.entry(who).or_default();
        given.retain(|t| now.saturating_duration_since(*t) < SCRIPT_WINDOW);
        given.len() < SCRIPT_GRANTS
    }

    /// Player `who`'s scripts got one.
    pub fn granted(&mut self, who: u32, now: Instant) {
        self.given.entry(who).or_default().push(now);
    }
}

/// Why an ask was refused.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    /// Placed by the server, or street traffic this player can't hold.
    NotTakeable,
    OtherZone,
    /// Its owner's last state has them at its wheel (the 2 s driver mark).
    OwnerDriving(u32),
    /// Its owner sits at its wheel by their latest place.
    OwnerAtWheel(u32),
    NoPlace,
    OldPlace(Duration),
    /// The asker's own state doesn't put them at its wheel.
    NoDriverSeat,
    /// A script's ask: another player sits at its wheel.
    OtherAtWheel(u32),
    /// A script's ask: this player's scripts had [`SCRIPT_GRANTS`] lately.
    TooMany,
    /// A server script locked it (`car_lock`).
    Locked,
    Gone,
    TooFar { dist_m: f32, allowed_m: f32 },
}

impl Refusal {
    /// Which refusal, for the log limit: a new reason is logged at once.
    pub fn kind(&self) -> &'static str {
        match self {
            Refusal::NotTakeable => "not takeable",
            Refusal::OtherZone => "zone",
            Refusal::OwnerDriving(_) => "owner driving",
            Refusal::OwnerAtWheel(_) => "owner at wheel",
            Refusal::NoPlace => "no place",
            Refusal::OldPlace(_) => "old place",
            Refusal::NoDriverSeat => "no driver seat",
            Refusal::OtherAtWheel(_) => "other at wheel",
            Refusal::TooMany => "too many",
            Refusal::Locked => "locked",
            Refusal::Gone => "gone",
            Refusal::TooFar { .. } => "too far",
        }
    }

    /// The server's log line.
    pub fn line(&self, who: u32, object: u32) -> String {
        match self {
            Refusal::Gone => format!("#{who} asked for object {object}, gone"),
            Refusal::TooFar { dist_m, allowed_m } => format!(
                "#{who} asked for object {object} from too far ({dist_m:.0} m, allowed {allowed_m:.0} m)"),
            Refusal::OwnerAtWheel(owner) => format!("#{who} may not take object {object}: #{owner} sits at its wheel"),
            Refusal::OwnerDriving(owner) => format!("#{who} may not take object {object}: #{owner} still drives it"),
            Refusal::NotTakeable => format!("#{who} may not take object {object}: not one a player takes"),
            Refusal::OtherZone => format!("#{who} may not take object {object}: in another zone"),
            Refusal::NoPlace => format!("#{who} may not take object {object}: no place of theirs yet"),
            Refusal::OldPlace(age) => format!("#{who} may not take object {object}: their place is {:.1} s old", age.as_secs_f32()),
            Refusal::NoDriverSeat => format!("#{who} may not take object {object}: not at its wheel"),
            Refusal::Locked => format!("#{who} may not take object {object}: it is locked"),
            Refusal::OtherAtWheel(other) => format!("#{who} may not take object {object} for a script: #{other} sits at its wheel"),
            Refusal::TooMany => format!("#{who} may not take object {object} for a script: {SCRIPT_GRANTS} taken in {} s already",
                SCRIPT_WINDOW.as_secs()),
        }
    }

    /// Refused only until a state that is on its way: the owner's saying
    /// they left the wheel, or the asker's own saying they sit at it (the
    /// ask and the state leave the game together; either may come first).
    pub fn waits(&self) -> bool {
        matches!(self, Refusal::OwnerDriving(_) | Refusal::OwnerAtWheel(_) | Refusal::NoDriverSeat)
    }
}

/// Refusals already logged, per asker and object: a game asks once a second.
#[derive(Default)]
pub struct RefusalLog {
    said: HashMap<(u32, u32), (Instant, &'static str, u32)>,
}

impl RefusalLog {
    /// The line to log for this refusal now, if any: the first, a new
    /// reason, or the same one [`LOG_EVERY`] later with how many were skipped.
    pub fn note(&mut self, who: u32, object: u32, why: &Refusal, now: Instant) -> Option<String> {
        if self.said.len() > 512 {
            self.said.retain(|_, (at, _, _)| now.saturating_duration_since(*at) < Duration::from_secs(60));
        }
        let kind = why.kind();
        let line = why.line(who, object);
        match self.said.get_mut(&(who, object)) {
            Some((at, k, skipped)) if *k == kind && now.saturating_duration_since(*at) < LOG_EVERY => {
                *skipped += 1;
                None
            }
            Some((at, k, skipped)) => {
                let (more, same) = (std::mem::take(skipped), *k == kind);
                (*at, *k) = (now, kind);
                Some(if more > 0 && same { format!("{line} ({more} more)") } else { line })
            }
            None => {
                self.said.insert((who, object), (now, kind, 0));
                Some(line)
            }
        }
    }

    /// Granted: the next refusal of the same ask is news again.
    pub fn granted(&mut self, who: u32, object: u32) {
        self.said.remove(&(who, object));
    }
}

/// Asks refused for a state still on its way ([`Refusal::waits`]), by
/// object: tried again as soon as it comes.
#[derive(Default)]
pub struct Pending {
    asks: HashMap<u32, (u32, Asked, Instant)>,
}

/// How an ask was made: `keeps` and `script` as it said
/// ([`crate::proto::ClientMsg::Take`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    pub keeps: Option<bool>,
    pub script: Option<bool>,
}

impl Pending {
    pub fn wait(&mut self, object: u32, who: u32, asked: Asked, now: Instant) {
        self.asks.insert(object, (who, asked, now));
    }

    pub fn is_empty(&self) -> bool {
        self.asks.is_empty()
    }

    /// The asks (asker, object, how) still worth trying that `which` picks, taken off the list.
    pub fn due(&mut self, mut which: impl FnMut(u32, u32) -> bool, now: Instant) -> Vec<(u32, u32, Asked)> {
        self.asks.retain(|_, (_, _, at)| now.saturating_duration_since(*at) < PENDING_FOR);
        let due: Vec<u32> = self.asks.iter().filter(|&(&o, &(who, _, _))| which(who, o)).map(|(&o, _)| o).collect();
        due.into_iter().filter_map(|o| self.asks.remove(&o).map(|(who, asked, _)| (who, o, asked))).collect()
    }
}

/// Whether the owner's 2 s driver mark still holds the car: only while their
/// latest state has them at a wheel of a car of its model. An owner out of
/// the seat (a passenger, on foot, in another car) holds it no more.
pub fn owner_holds(mark: Option<(u32, Duration)>, car: u32, latest: Option<(u64, i8)>, model: u64) -> bool {
    mark.is_some_and(|(id, age)| id == car && age < Duration::from_secs(2))
        && latest.is_some_and(|(m, seat)| m == model && seat == -1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(dist_m: f32, speed: f32, rtt_ms: u64, age_ms: u64, moved: f32) -> Ask {
        Ask { dist_m, speed, rtt: Duration::from_millis(rtt_ms), pose_age: Duration::from_millis(age_ms), moved_at_wheel: moved }
    }

    #[test]
    fn a_still_asker_has_the_old_fifteen_metres() {
        assert_eq!(budget(&ask(0., 0., 300, 500, 0.)), TAKE_WITHIN);
        assert!(too_far(&ask(14.9, 0., 0, 0, 0.)).is_none());
        assert!(matches!(too_far(&ask(15.1, 0., 0, 0, 0.)), Some(Refusal::TooFar { .. })));
    }

    #[test]
    fn a_rolling_swap_is_allowed_its_lag_at_its_speed() {
        // 25 m/s, 160 ms round trip, a place 90 ms old: 15 + 25 * 0.25 = 21.25 m.
        let a = ask(20., 25., 160, 90, 0.);
        assert!((budget(&a) - 21.25).abs() < 0.01);
        assert!(too_far(&a).is_none());
        // Before: 20 m was refused.
        assert!(a.dist_m > TAKE_WITHIN);
        // The lag counts for 2 s at most.
        assert!((budget(&ask(0., 10., 5000, 1900, 0.)) - 35.).abs() < 0.01);
    }

    #[test]
    fn a_passenger_who_moved_to_the_wheel_and_drove_off_is_never_refused_for_it() {
        // Shuffled over at the stored place, drove 40 m, then stopped at a light:
        // a speed-only budget would refuse every later ask.
        assert!(too_far(&ask(41., 0., 100, 50, 40.)).is_none());
        // Still the same with any speed.
        assert!(too_far(&ask(57., 20., 100, 50, 40.)).is_none());
        // But a seat link far from the car is not a licence: 200 m at most.
        assert!(matches!(too_far(&ask(250., 30., 900, 1900, 300.)),
            Some(Refusal::TooFar { allowed_m, .. }) if allowed_m == TAKE_MOST));
    }

    #[test]
    fn nonsense_numbers_never_widen_the_budget() {
        assert_eq!(budget(&ask(0., f32::NAN, 100, 0, f32::INFINITY)), TAKE_WITHIN);
        assert!(too_far(&ask(f32::NAN, 0., 0, 0, 0.)).is_some());
    }

    #[test]
    fn the_owner_holds_the_car_only_while_their_latest_state_is_at_its_wheel() {
        let mark = Some((7, Duration::from_millis(300)));
        assert!(owner_holds(mark, 7, Some((99, -1)), 99));
        // Left the wheel: a passenger, on foot, in another model's driver seat.
        assert!(!owner_holds(mark, 7, Some((99, 0)), 99));
        assert!(!owner_holds(mark, 7, None, 99));
        assert!(!owner_holds(mark, 7, Some((12, -1)), 99));
        // Another car's mark, or an old one.
        assert!(!owner_holds(mark, 8, Some((99, -1)), 99));
        assert!(!owner_holds(Some((7, Duration::from_secs(2))), 7, Some((99, -1)), 99));
    }

    #[test]
    fn every_refusal_is_logged_once_then_counted() {
        let mut log = RefusalLog::default();
        let t = Instant::now();
        let far = Refusal::TooFar { dist_m: 31., allowed_m: 19. };
        let first = log.note(3, 40, &far, t).expect("first");
        assert!(first.contains("from too far (31 m, allowed 19 m)"), "{first}");
        for s in 1..5 {
            assert!(log.note(3, 40, &far, t + Duration::from_secs(s)).is_none());
        }
        // Another asker or another car is its own line.
        assert!(log.note(4, 40, &far, t).is_some());
        assert!(log.note(3, 41, &far, t).is_some());
        // A new reason is said at once.
        let seat = log.note(3, 40, &Refusal::NoDriverSeat, t + Duration::from_secs(4)).expect("new reason");
        assert!(seat.ends_with("not at its wheel"), "{seat}");
        assert!(log.note(3, 40, &Refusal::NoDriverSeat, t + Duration::from_secs(5)).is_none());
        let again = log.note(3, 40, &Refusal::NoDriverSeat, t + Duration::from_secs(10)).expect("later");
        assert!(again.ends_with("(1 more)"), "{again}");
        // Granted: news again.
        log.granted(3, 40);
        assert!(log.note(3, 40, &Refusal::NoDriverSeat, t + Duration::from_secs(11)).is_some());
    }

    #[test]
    fn a_scripts_ask_reaches_fifty_metres_or_a_drivers_budget() {
        assert!(script_too_far(&ask(49., 0., 100, 50, 0.)).is_none());
        assert!(matches!(script_too_far(&ask(51., 0., 100, 50, 0.)),
            Some(Refusal::TooFar { allowed_m, .. }) if allowed_m == SCRIPT_WITHIN));
        // Its own player drove the car 80 m: a driver's budget.
        assert!(script_too_far(&ask(79., 0., 100, 50, 80.)).is_none());
        assert!(script_too_far(&ask(f32::NAN, 0., 0, 0, 0.)).is_some());
    }

    #[test]
    fn a_players_scripts_get_ten_cars_in_ten_seconds() {
        let mut g = ScriptGrants::default();
        let t = Instant::now();
        for i in 0..SCRIPT_GRANTS {
            assert!(g.allows(3, t), "grant {i}");
            g.granted(3, t);
        }
        assert!(!g.allows(3, t + Duration::from_secs(9)));
        assert!(g.allows(4, t), "another player's are their own");
        assert!(g.allows(3, t + SCRIPT_WINDOW));
    }

    #[test]
    fn every_refusal_has_a_reason_in_its_line() {
        for r in [Refusal::NotTakeable, Refusal::OtherZone, Refusal::OwnerDriving(2), Refusal::OwnerAtWheel(2),
            Refusal::NoPlace, Refusal::OldPlace(Duration::from_millis(2500)), Refusal::NoDriverSeat, Refusal::Gone,
            Refusal::OtherAtWheel(2), Refusal::TooMany] {
            let line = r.line(1, 9);
            assert!(line.starts_with("#1 ") && line.contains("object 9"), "{line}");
        }
    }

    #[test]
    fn a_refused_ask_waits_for_the_owner_a_moment_only() {
        let mut p = Pending::default();
        let t = Instant::now();
        let keeps = Asked { keeps: Some(true), script: None };
        let script = Asked { keeps: Some(true), script: Some(true) };
        p.wait(40, 3, keeps, t);
        p.wait(41, 4, Asked::default(), t);
        // Only the cars of the owner who left.
        assert_eq!(p.due(|_, o| o == 40, t + Duration::from_millis(200)), vec![(3, 40, keeps)]);
        assert!(p.due(|_, o| o == 40, t + Duration::from_millis(300)).is_empty());
        // Or the asker's own state; a script's ask stays one.
        p.wait(42, 5, script, t);
        assert_eq!(p.due(|who, _| who == 5, t + Duration::from_millis(100)), vec![(5, 42, script)]);
        // Too old: forgotten.
        assert!(p.due(|_, _| true, t + PENDING_FOR).is_empty());
        assert!(p.is_empty());
    }
}
