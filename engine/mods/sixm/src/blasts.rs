//! Blasts shared between games ([`larp_net::blast`]): ours are told to the server, the
//! others' are shown here without damage.
//!
//! The game tells nothing when an explosion happens, nor whose it is, so ours are tied to
//! what our player did: each throw or shot of a thrown weapon or a launcher (the weapon's
//! ammo going down, or the game saying the player shoots, [`Throws`]) opens one [`Use`].
//! Only while one is open is the game asked whether an explosion is near us, and where, by
//! halving boxes ([`locate`]). A blast found then is ours only when it takes an open use
//! ([`Uses::claim`]): one that came before it, from a place within its weapon's reach. Each
//! use makes at most one blast, so a blast the world or a mission makes beside us is not
//! sent as ours unless we had just thrown one there and it has not gone off yet. Blasts
//! already there when we threw are left out. A blast shown here for another player, or one
//! already sent, is remembered for [`KEEP`] so it is never sent again, and a blast this mod
//! makes or relays itself ([`not_ours`]) is left out once, at its own place ([`Marks`]).
//!
//! `ADD_EXPLOSION` (others' blasts, damage scale 0) and `IS_EXPLOSION_IN_SPHERE` were seen
//! in the game on 2026-12-26: scale 0 hurt nobody, and the sphere sees a blast only for
//! about 0.1 to 0.3 s. `IS_EXPLOSION_IN_AREA` (ours) is still to be checked, so a server
//! shows others' blasts only when its host turns them on (`explosions`).
use larp_mod_api::natives as n;
use larp_mod_api::{Args, Mod, Vector3, game};
use larp_net::blast::Blast;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The weapon groups whose blasts are ours to tell (as `GET_WEAPONTYPE_GROUP` answers,
/// measured 2026-12-17): thrown weapons, launchers.
const GROUPS: [u32; 2] = [0x5c4c_5883, 0x9928_27f7];
/// How long a use stays open for its blast (a sticky bomb set off later).
pub(crate) const ARMED_FOR: Duration = Duration::from_secs(30);
/// The most uses open at once.
const USES_MOST: usize = 8;
/// The most uses one frame's ammo drop counts (a bundle thrown at once).
const DROP_MOST: i32 = 4;
/// A shot seen this long before the ammo goes down is the same throw.
const SHOT_THEN_DROP: Duration = Duration::from_secs(1);
/// How far around us (m) our blasts are looked for.
const SCAN: f32 = 150.0;
/// How close (m) a blast's place is found.
const LEAF: f32 = 2.0;
/// The most questions a frame asks while finding places.
const BUDGET: usize = 96;
/// A blast within this (m) of one sent or shown within [`KEEP`] is that one.
const SAME: f32 = 5.0;
pub(crate) const KEEP: Duration = Duration::from_secs(3);
/// A blast within this (m) of a [`not_ours`] place is that one: a found place is within
/// half a leaf's diagonal (1.7 m) of the blast.
const MARKED: f32 = 2.5;
/// The kinds asked about one by one in case -1 is not "any kind" in this game.
const KNOWN: [i32; 4] = [0, 1, 2, 53];
/// The kinds tried when telling what a blast was.
const MOST_KIND: u8 = 99;
/// The most of others' blasts shown in a second.
const SHOWN_EACH_SECOND: usize = 8;

/// Blasts sent, shown or seen lately, by place: each is one event, met again while it lasts.
#[derive(Default)]
pub(crate) struct Spots(Vec<([f32; 3], Instant)>);

impl Spots {
    /// Whether `at` is one of them (forgetting those older than [`KEEP`]).
    pub(crate) fn known(&mut self, at: [f32; 3], now: Instant) -> bool {
        self.0
            .retain(|(_, t)| now.saturating_duration_since(*t) < KEEP);
        self.0.iter().any(|(p, _)| distance(*p, at) <= SAME)
    }

    pub(crate) fn add(&mut self, at: [f32; 3], now: Instant) {
        if self.0.len() >= 64 {
            self.0.remove(0);
        }
        self.0.push((at, now));
    }
}

/// Places where a blast that is not ours will go off or just went off ([`not_ours`]). Each
/// leaves out one blast, at its own place, and only for [`KEEP`] after it was last marked: a
/// blast beside it, or a second one there, is not left out.
#[derive(Default)]
pub(crate) struct Marks(Vec<([f32; 3], Instant)>);

impl Marks {
    /// A place marked (again: one marked over and over takes a single place).
    pub(crate) fn mark(&mut self, at: [f32; 3], now: Instant) {
        self.0
            .retain(|(_, t)| now.saturating_duration_since(*t) < KEEP);
        match self.0.iter_mut().find(|(p, _)| distance(*p, at) <= 0.5) {
            Some(spot) => *spot = (at, now),
            None => {
                if self.0.len() >= 16 {
                    self.0.remove(0);
                }
                self.0.push((at, now));
            }
        }
    }

    /// Whether the blast at `at` is a marked one; the mark is then used up.
    pub(crate) fn take(&mut self, at: [f32; 3], now: Instant) -> bool {
        self.0
            .retain(|(_, t)| now.saturating_duration_since(*t) < KEEP);
        let nearest = self
            .0
            .iter()
            .enumerate()
            .map(|(i, (p, _))| (i, distance(*p, at)))
            .filter(|(_, d)| *d <= MARKED)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        nearest.map(|(i, _)| self.0.remove(i)).is_some()
    }
}

/// One throw or shot of ours that may make one blast.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Use {
    /// Where our player stood.
    pub(crate) from: [f32; 3],
    pub(crate) weapon: u64,
    pub(crate) when: Instant,
}

/// Our open uses, oldest first.
#[derive(Default)]
pub(crate) struct Uses(Vec<Use>);

impl Uses {
    pub(crate) fn add(&mut self, u: Use) {
        self.forget(u.when);
        if self.0.len() >= USES_MOST {
            self.0.remove(0);
        }
        self.0.push(u);
    }

    /// Whether one is still open (forgetting those older than [`ARMED_FOR`]).
    pub(crate) fn open(&mut self, now: Instant) -> bool {
        self.forget(now);
        !self.0.is_empty()
    }

    fn forget(&mut self, now: Instant) {
        self.0
            .retain(|u| now.saturating_duration_since(u.when) < ARMED_FOR);
    }

    /// The use the blast at `at`, seen at `now`, is: the oldest open one made before it, from
    /// within its weapon's reach ([`larp_net::blast::reach`]). It is used up; none: the blast
    /// is not ours.
    pub(crate) fn claim(&mut self, at: [f32; 3], now: Instant) -> Option<Use> {
        self.forget(now);
        let i = self.0.iter().position(|u| {
            u.when <= now && distance(u.from, at) <= larp_net::blast::reach(u.weapon)
        })?;
        Some(self.0.remove(i))
    }
}

/// Counts our throws and shots of the explosive weapon last held, from two signs that may
/// both come for one throw: the game saying the player shoots, and the weapon's ammo going
/// down (in the same frame or a little later).
#[derive(Default)]
pub(crate) struct Throws {
    /// The weapon and its ammo when last read.
    ammo: Option<(u64, i32)>,
    /// A shot counted that no drop in ammo has matched yet.
    shot_at: Option<Instant>,
}

impl Throws {
    /// How many throws or shots of `weapon` this frame shows: `shot` (the game says the
    /// player shoots it now), `ammo` (its ammo now, when read).
    pub(crate) fn seen(&mut self, weapon: u64, shot: bool, ammo: Option<i32>, now: Instant) -> u32 {
        let mut n = 0;
        if shot {
            n += 1;
            self.shot_at = Some(now);
        }
        let mut dropped = match (self.ammo, ammo) {
            (Some((w, before)), Some(after)) if w == weapon => (before - after).clamp(0, DROP_MOST),
            // The last one left the hand, and the weapon with it.
            (Some((w, before)), None) if w == weapon && before > 0 => 1,
            _ => 0,
        };
        if dropped > 0
            && self
                .shot_at
                .take()
                .is_some_and(|t| now.saturating_duration_since(t) <= SHOT_THEN_DROP)
        {
            dropped -= 1;
        }
        n += dropped as u32;
        self.ammo = ammo.map(|a| (weapon, a));
        n
    }
}

/// The places of the explosions in the box `lo..hi`, each to within `leaf` m, asking
/// `inside(lo, hi)` at most `budget` times. A box that holds one is halved along its longest
/// side, depth first; a small box around a `known` place is not looked into further.
pub(crate) fn locate(
    lo: [f32; 3],
    hi: [f32; 3],
    leaf: f32,
    budget: usize,
    known: &mut dyn FnMut([f32; 3]) -> bool,
    inside: &mut dyn FnMut([f32; 3], [f32; 3]) -> bool,
) -> Vec<[f32; 3]> {
    let mut found = Vec::new();
    let mut boxes = vec![(lo, hi)];
    let mut asked = 0;
    while let Some((lo, hi)) = boxes.pop() {
        if asked >= budget {
            break;
        }
        asked += 1;
        if !inside(lo, hi) {
            continue;
        }
        let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
        let middle = [
            lo[0] + size[0] / 2.0,
            lo[1] + size[1] / 2.0,
            lo[2] + size[2] / 2.0,
        ];
        let longest = (0..3)
            .max_by(|a, b| size[*a].total_cmp(&size[*b]))
            .unwrap_or(0);
        if size[longest] <= leaf {
            if !known(middle) {
                found.push(middle);
            }
            continue;
        }
        if size[longest] <= SAME && known(middle) {
            continue;
        }
        let (mut a_hi, mut b_lo) = (hi, lo);
        a_hi[longest] = middle[longest];
        b_lo[longest] = middle[longest];
        boxes.push((b_lo, hi));
        boxes.push((lo, a_hi));
    }
    found
}

/// The first kind `is(kind)` says it is: the known ones first, then 0 to [`MOST_KIND`].
pub(crate) fn kind_of(mut is: impl FnMut(u8) -> bool) -> Option<u8> {
    KNOWN
        .iter()
        .map(|k| *k as u8)
        .chain(0..=MOST_KIND)
        .find(|k| is(*k))
}

/// Whether a weapon of `group` makes blasts we tell.
pub(crate) fn explosive(group: u32) -> bool {
    GROUPS.contains(&group)
}

/// What becomes of a blast found while a use is open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Found {
    /// Ours: sent, made by this weapon.
    Ours(u64),
    /// One this mod made or relays itself ([`not_ours`]).
    Marked,
    /// Not one our player's throws can have made.
    NotOurs,
}

/// What the blast at `place`, found at `now`, is. Marked first, so a relayed blast never
/// uses up one of our throws.
pub(crate) fn sort(marks: &mut Marks, uses: &mut Uses, place: [f32; 3], now: Instant) -> Found {
    if marks.take(place, now) {
        return Found::Marked;
    }
    match uses.claim(place, now) {
        Some(u) => Found::Ours(u.weapon),
        None => Found::NotOurs,
    }
}

struct Watch {
    armed_until: Option<Instant>,
    weapon: u64,
    throws: Throws,
    uses: Uses,
    spots: Spots,
    marks: Marks,
    shown: Vec<Instant>,
    dropped: u32,
    sent: u32,
    not_ours: u32,
    kinds_told: Vec<u8>,
}

static WATCH: Mutex<Watch> = Mutex::new(Watch {
    armed_until: None,
    weapon: 0,
    throws: Throws {
        ammo: None,
        shot_at: None,
    },
    uses: Uses(Vec::new()),
    spots: Spots(Vec::new()),
    marks: Marks(Vec::new()),
    shown: Vec::new(),
    dropped: 0,
    sent: 0,
    not_ours: 0,
    kinds_told: Vec::new(),
});

fn watch() -> std::sync::MutexGuard<'static, Watch> {
    WATCH.lock().unwrap_or_else(|e| e.into_inner())
}

/// A blast at `at` that is not ours to send, though our watcher may see it: one this mod
/// makes or relays itself (another's robbery blast shown here), or a safe's charge about to
/// go off (the shop robbery shares its blast itself, `shop_things`). It leaves out one blast
/// there, within [`KEEP`] of the last call.
pub(crate) fn not_ours(at: [f32; 3]) {
    watch().marks.mark(at, Instant::now());
}

/// Shows player `from`'s blast here: seen, heard and felt as they chose, without damage (that
/// comes from their game as an impact).
pub fn show(m: &Mod, from: u32, blast: &Blast) {
    let now = Instant::now();
    let mut w = watch();
    w.shown
        .retain(|t| now.saturating_duration_since(*t) < Duration::from_secs(1));
    if w.shown.len() >= SHOWN_EACH_SECOND {
        w.dropped += 1;
        if w.dropped == 1 || w.dropped % 50 == 0 {
            m.log(&format!("blast: too many at once, {} not shown", w.dropped));
        }
        return;
    }
    w.shown.push(now);
    w.spots.add(blast.at, now);
    drop(w);
    let [x, y, z] = blast.at;
    m.call(
        n::ADD_EXPLOSION,
        &Args::new()
            .vector(Vector3::new(x, y, z))
            .int(i32::from(blast.kind))
            .float(0.0)
            .bool(blast.audible)
            .bool(blast.invisible)
            .float(blast.shake),
    );
    static SHOWN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let shown = SHOWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    if shown <= 10 || shown % 50 == 0 {
        m.log(&format!(
            "blast: #{from}'s kind {} at ({x:.1}, {y:.1}, {z:.1}) shown ({shown} so far)",
            blast.kind
        ));
    }
}

/// The places of the explosions within [`SCAN`] of `at` that are not `known`.
fn scan(
    m: &Mod,
    at: Vector3,
    known: &mut dyn FnMut([f32; 3]) -> bool,
) -> Vec<[f32; 3]> {
    let sphere = |kind: i32, c: Vector3, r: f32| {
        m.call(
            n::IS_EXPLOSION_IN_SPHERE,
            &Args::new().int(kind).vector(c).float(r),
        )
        .is_some_and(|r| r.bool())
    };
    // -1 is "any kind" in the older title; the known kinds too, in case it is not here.
    let Some(probe) = std::iter::once(-1).chain(KNOWN).find(|k| sphere(*k, at, SCAN)) else {
        return Vec::new();
    };
    let lo = [at.x - SCAN, at.y - SCAN, at.z - SCAN];
    let hi = [at.x + SCAN, at.y + SCAN, at.z + SCAN];
    locate(lo, hi, LEAF, BUDGET, known, &mut |lo, hi| {
        let v = |p: [f32; 3]| Vector3::new(p[0], p[1], p[2]);
        m.call(
            n::IS_EXPLOSION_IN_AREA,
            &Args::new().int(probe).vector(v(lo)).vector(v(hi)),
        )
        .is_some_and(|r| r.bool())
    })
}

/// Once a frame while joined: tells the server of the blasts our throws and shots made.
pub fn tick(m: &Mod, client: &larp_net::Client) {
    if !client.takes_blasts() {
        return;
    }
    let Some(me) = game::player_ped(m) else {
        return;
    };
    let now = Instant::now();
    let held = crate::world::weapon(m, me);
    let mut guard = watch();
    let w = &mut *guard;
    let holding = held != 0 && explosive(crate::world::group(m, held as u32));
    if holding {
        w.armed_until = Some(now + ARMED_FOR);
        w.weapon = held;
    }
    let armed = w.armed_until.is_some_and(|t| now < t);
    if !armed && !w.uses.open(now) {
        return;
    }
    let Some(at) = game::coords(m, me) else {
        return;
    };
    let here = Vector3::new(at.x, at.y, at.z);
    if armed {
        let weapon = w.weapon;
        let shot = holding && crate::world::shooting(m, me);
        let ammo = crate::world::ammo_of(m, me, weapon as u32).map(|(count, _)| count);
        let thrown = w.throws.seen(weapon, shot, ammo, now);
        if thrown > 0 {
            // Blasts already going off are not this throw's.
            let spots = &mut w.spots;
            for place in scan(m, here, &mut |p| spots.known(p, now)) {
                spots.add(place, now);
            }
            for _ in 0..thrown {
                w.uses.add(Use {
                    from: [at.x, at.y, at.z],
                    weapon,
                    when: now,
                });
            }
        }
    }
    if !w.uses.open(now) {
        return;
    }
    let spots = &mut w.spots;
    let places = scan(m, here, &mut |p| spots.known(p, now));
    for place in places {
        // Seen: never looked at again while it lasts, whatever it is.
        w.spots.add(place, now);
        let weapon = match sort(&mut w.marks, &mut w.uses, place, now) {
            Found::Ours(weapon) => weapon,
            Found::Marked => continue,
            Found::NotOurs => {
                w.not_ours += 1;
                if w.not_ours <= 5 || w.not_ours % 50 == 0 {
                    m.log(&format!(
                        "blast: one at ({:.1}, {:.1}, {:.1}) is not from our throws, not sent ({} so far)",
                        place[0], place[1], place[2], w.not_ours
                    ));
                }
                continue;
            }
        };
        let spot = Vector3::new(place[0], place[1], place[2]);
        let sphere = |kind: i32| {
            m.call(
                n::IS_EXPLOSION_IN_SPHERE,
                &Args::new().int(kind).vector(spot).float(LEAF * 1.5),
            )
            .is_some_and(|r| r.bool())
        };
        let Some(kind) = kind_of(|k| sphere(i32::from(k))) else {
            continue;
        };
        if !larp_net::blast::DEFAULT_KINDS.contains(&kind)
            && !w.kinds_told.contains(&kind)
            && w.kinds_told.len() < 32
        {
            w.kinds_told.push(kind);
            m.log(&format!(
                "blast: seen kind {kind} (weapon {weapon:08x}), not one of the known weapon kinds"
            ));
        }
        if client.explosion(Blast::of(kind, place, weapon)) {
            w.sent += 1;
            if w.sent <= 10 || w.sent % 50 == 0 {
                m.log(&format!(
                    "blast: ours, kind {kind} at ({:.1}, {:.1}, {:.1}), sent ({} so far)",
                    place[0], place[1], place[2], w.sent
                ));
            }
        }
    }
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: [f32; 3], b: [f32; 3], within: f32) -> bool {
        distance(a, b) <= within
    }

    /// A box holds a blast when one of `blasts` is in it.
    fn oracle(
        blasts: Vec<[f32; 3]>,
        asked: &mut usize,
    ) -> impl FnMut([f32; 3], [f32; 3]) -> bool + '_ {
        move |lo, hi| {
            *asked += 1;
            blasts
                .iter()
                .any(|b| (0..3).all(|i| lo[i] <= b[i] && b[i] <= hi[i]))
        }
    }

    #[test]
    fn one_blast_is_found_to_within_a_leaf() {
        let mut asked = 0;
        let blast = [37.3, -81.9, 4.2];
        let found = locate(
            [-150.0; 3],
            [150.0; 3],
            LEAF,
            BUDGET,
            &mut |_| false,
            &mut oracle(vec![blast], &mut asked),
        );
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(near(found[0], blast, LEAF), "{found:?}");
        assert!(asked <= 64, "{asked} questions");
    }

    #[test]
    fn two_blasts_are_both_found_and_a_known_one_is_left_out() {
        let blasts = vec![[10.0, 10.0, 0.5], [-60.0, 120.0, 2.0]];
        let mut asked = 0;
        let found = locate(
            [-150.0; 3],
            [150.0; 3],
            LEAF,
            BUDGET,
            &mut |_| false,
            &mut oracle(blasts.clone(), &mut asked),
        );
        assert_eq!(found.len(), 2, "{found:?}");
        for b in &blasts {
            assert!(
                found.iter().any(|f| near(*f, *b, LEAF)),
                "{b:?} in {found:?}"
            );
        }
        let mut asked = 0;
        let mut spots = Spots::default();
        let now = Instant::now();
        spots.add([10.5, 9.5, 0.0], now);
        let found = locate(
            [-150.0; 3],
            [150.0; 3],
            LEAF,
            BUDGET,
            &mut |p| spots.known(p, now),
            &mut oracle(blasts.clone(), &mut asked),
        );
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(near(found[0], blasts[1], LEAF));
    }

    #[test]
    fn nothing_there_costs_one_question() {
        let mut asked = 0;
        assert!(
            locate(
                [-150.0; 3],
                [150.0; 3],
                LEAF,
                BUDGET,
                &mut |_| false,
                &mut oracle(vec![], &mut asked)
            )
            .is_empty()
        );
        assert_eq!(asked, 1);
    }

    #[test]
    fn the_budget_is_kept() {
        let mut asked = 0;
        let many: Vec<[f32; 3]> = (0..20)
            .map(|i| [i as f32 * 14.0 - 140.0, 0.0, 0.0])
            .collect();
        locate(
            [-150.0; 3],
            [150.0; 3],
            LEAF,
            40,
            &mut |_| false,
            &mut oracle(many, &mut asked),
        );
        assert_eq!(asked, 40);
    }

    #[test]
    fn a_spot_is_known_for_a_while_and_nearby() {
        let mut s = Spots::default();
        let t = Instant::now();
        s.add([0.0, 0.0, 0.0], t);
        assert!(s.known([3.0, 3.0, 0.0], t + Duration::from_secs(1)));
        assert!(!s.known([20.0, 0.0, 0.0], t + Duration::from_secs(1)));
        assert!(!s.known([0.0, 0.0, 0.0], t + KEEP));
    }

    #[test]
    fn a_charge_seen_again_and_again_takes_one_mark_and_leaves_out_only_its_own_blast() {
        let t = Instant::now();
        let mut marks = Marks::default();
        for k in 0..100 {
            marks.mark([10.0, 0.0, 0.0], t + Duration::from_millis(100 * k));
        }
        assert_eq!(marks.0.len(), 1);
        let late = t + Duration::from_millis(10_000);
        // A blast 4 m beside the charge is another's, not the charge's.
        assert!(!marks.take([14.0, 0.0, 0.0], late));
        // 9.9 s after the first sight, 0.1 s after the last: the charge's blast, once.
        assert!(marks.take([11.0, 0.5, 0.0], late));
        assert!(!marks.take([11.0, 0.5, 0.0], late), "a second blast there is not left out");
        marks.mark([10.0, 0.0, 0.0], t);
        assert!(!marks.take([10.0, 0.0, 0.0], t + KEEP), "nor one after the mark went stale");
    }

    fn a_throw(from: [f32; 3], weapon: u64, when: Instant) -> Use {
        Use { from, weapon, when }
    }

    const GRENADE: u64 = 0xc24e_18bf;

    #[test]
    fn a_blast_with_no_throw_of_ours_is_not_ours() {
        let t = Instant::now();
        let (mut marks, mut uses) = (Marks::default(), Uses::default());
        assert!(!uses.open(t));
        assert_eq!(sort(&mut marks, &mut uses, [3.0, 0.0, 0.0], t), Found::NotOurs);
    }

    #[test]
    fn each_throw_makes_one_blast_near_where_it_was_thrown_after_it() {
        let t = Instant::now();
        let (mut marks, mut uses) = (Marks::default(), Uses::default());
        let soon = t + Duration::from_secs(2);
        uses.add(a_throw([0.0; 3], GRENADE, t));
        // Too far from where it was thrown: a blast of the world's, the throw stays open.
        let far = [larp_net::blast::THROWN_REACH + 5.0, 0.0, 0.0];
        assert_eq!(sort(&mut marks, &mut uses, far, soon), Found::NotOurs);
        assert_eq!(sort(&mut marks, &mut uses, [20.0, 0.0, 0.0], soon), Found::Ours(GRENADE));
        // A second blast beside it: the throw made one already.
        assert_eq!(sort(&mut marks, &mut uses, [26.0, 0.0, 0.0], soon), Found::NotOurs);
        // A throw after the blast did not make it.
        uses.add(a_throw([0.0; 3], GRENADE, soon + Duration::from_secs(1)));
        assert_eq!(sort(&mut marks, &mut uses, [20.0, 0.0, 0.0], soon), Found::NotOurs);
        // Nor does a throw past ARMED_FOR.
        let mut uses = Uses::default();
        uses.add(a_throw([0.0; 3], GRENADE, t));
        assert_eq!(sort(&mut marks, &mut uses, [20.0, 0.0, 0.0], t + ARMED_FOR), Found::NotOurs);
    }

    #[test]
    fn a_launcher_reaches_further_than_a_throw() {
        let t = Instant::now();
        let launcher = larp_net::blast::LAUNCHERS[0];
        let (mut marks, mut uses) = (Marks::default(), Uses::default());
        uses.add(a_throw([0.0; 3], GRENADE, t));
        uses.add(a_throw([0.0; 3], launcher, t));
        let at = [140.0, 0.0, 0.0];
        assert_eq!(sort(&mut marks, &mut uses, at, t), Found::Ours(launcher));
        assert!(uses.open(t), "the grenade is still to go off");
        // The server goes by the launcher our states showed, and remembers it for longer than a
        // shot stays open here.
        assert!(larp_net::blast::LAUNCHER_SEEN > ARMED_FOR);
    }

    #[test]
    fn a_marked_blast_never_takes_a_throw_and_one_beside_it_still_does() {
        let t = Instant::now();
        let (mut marks, mut uses) = (Marks::default(), Uses::default());
        uses.add(a_throw([0.0; 3], GRENADE, t));
        marks.mark([10.0, 0.0, 0.0], t);
        assert_eq!(sort(&mut marks, &mut uses, [10.5, 0.5, 0.0], t), Found::Marked);
        assert!(uses.open(t), "the relayed blast left our throw open");
        assert_eq!(sort(&mut marks, &mut uses, [14.0, 0.0, 0.0], t), Found::Ours(GRENADE));
    }

    #[test]
    fn a_throw_seen_both_as_a_shot_and_as_ammo_counts_once() {
        let t = Instant::now();
        let later = |ms| t + Duration::from_millis(ms);
        let mut th = Throws::default();
        assert_eq!(th.seen(GRENADE, false, Some(5), t), 0, "the first read only sets the count");
        // Shot and drop in the same frame.
        assert_eq!(th.seen(GRENADE, true, Some(4), later(10)), 1);
        // Shot, then the drop a few frames later.
        assert_eq!(th.seen(GRENADE, true, Some(4), later(1000)), 1);
        assert_eq!(th.seen(GRENADE, false, Some(3), later(1100)), 0);
        // A drop with no shot seen: thrown all the same.
        assert_eq!(th.seen(GRENADE, false, Some(2), later(3000)), 1);
        // Shots with ammo that never goes down.
        assert_eq!(th.seen(GRENADE, true, Some(2), later(5000)), 1);
        assert_eq!(th.seen(GRENADE, true, Some(2), later(5100)), 1);
        // More ammo picked up is no throw; the last one leaving the hand is.
        assert_eq!(th.seen(GRENADE, false, Some(9), later(7000)), 0);
        let mut th = Throws::default();
        th.seen(GRENADE, false, Some(1), t);
        assert_eq!(th.seen(GRENADE, false, None, later(100)), 1);
        // Another weapon's count is not a drop.
        let mut th = Throws::default();
        th.seen(GRENADE, false, Some(5), t);
        assert_eq!(th.seen(0x1234, false, Some(1), later(100)), 0);
        // A bundle of many at once counts at most DROP_MOST.
        let mut th = Throws::default();
        th.seen(GRENADE, false, Some(20), t);
        assert_eq!(th.seen(GRENADE, false, Some(0), later(100)), DROP_MOST as u32);
    }

    #[test]
    fn open_throws_are_kept_to_a_few() {
        let t = Instant::now();
        let mut uses = Uses::default();
        for i in 0..20 {
            uses.add(a_throw([i as f32, 0.0, 0.0], GRENADE, t));
        }
        assert_eq!(uses.0.len(), USES_MOST);
        assert_eq!(uses.0[0].from[0], 12.0, "the oldest went first");
    }

    #[test]
    fn the_kind_is_the_first_that_answers() {
        assert_eq!(kind_of(|k| k == 53), Some(53));
        assert_eq!(kind_of(|k| k == 7), Some(7));
        assert_eq!(kind_of(|k| k == 7 || k == 1), Some(1), "known kinds first");
        assert_eq!(kind_of(|_| false), None);
    }

    #[test]
    fn thrown_weapons_and_launchers_are_explosive() {
        assert!(explosive(0x5c4c_5883) && explosive(0x9928_27f7));
        // Pistols, melee, the stun gun.
        assert!(
            !explosive(0x18d5_fa97)
                && !explosive(0xd493_21d4)
                && !explosive(0x2926_8262)
                && !explosive(0)
        );
    }
}
