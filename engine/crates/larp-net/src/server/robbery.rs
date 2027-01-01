//! Shop robberies. Each game makes a shop's staff itself, so the game of
//! whoever starts a robbery runs it: the server gives them the shop, and lets
//! them share its staff even on a street another game supplies.
//!
//! A claim, like everything a game says: it needs a fresh position close by,
//! and gives no more than the right to share people inside that shop. It has to
//! name the interior, which the server can't check: it knows no interiors. The
//! games that hear of it do, each by its own.
use super::{Hub, ServerMsg, ShopRobbery, dist};
use crate::robbery::{EVENT, LOOT_MOST, Loot, RADIUS, SLID_MOST, Slid, inside, told};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

const FRESH: Duration = Duration::from_secs(2);
/// The robber stands within this (m) of the spot they name.
const REACH: f32 = 15.0;
/// With nobody within [`NEAR`] for this long, the shop is as before.
const EMPTY: Duration = Duration::from_secs(10);
const NEAR: f32 = 60.0;
/// No shop stays robbed longer than this after it began, or after the last
/// news from it (something taken, a drawer or door moved): a long job goes on
/// while things still happen in it, up to [`LONGEST_EVER`].
const LONGEST: Duration = Duration::from_secs(600);
/// Nor this long at all, news or not.
const LONGEST_EVER: Duration = Duration::from_secs(1800);
/// A player who had a shop for [`LONGEST`] leaves it to the others this long.
const REST: Duration = Duration::from_secs(300);
const MOST: usize = 64;
/// The shops one player may be robbing: the one they are in, and the last one,
/// while others are still there.
const MOST_EACH: usize = 2;

pub(super) struct Site {
    owner: u32,
    /// Since when it is theirs.
    theirs: Instant,
    zone: u32,
    at: [f32; 3],
    room: i32,
    since: Instant,
    last_near: Instant,
    /// When something there was last news (see [`LONGEST`]).
    last_news: Option<Instant>,
    /// What was used, emptied or taken there, for everyone.
    loot: Vec<Loot>,
    slid: Vec<Slid>,
}

impl Site {
    fn over(&self, now: Instant) -> bool {
        let busy = self.last_news.map_or(self.since, |news| news.max(self.since));
        now.saturating_duration_since(busy) >= LONGEST
            || now.saturating_duration_since(self.since) >= LONGEST_EVER
            || now.saturating_duration_since(self.last_near) >= EMPTY
    }

    fn message(&self) -> ServerMsg {
        ServerMsg::Event {
            name: EVENT.into(),
            args: told(self.owner, self.at, &self.loot, self.room, &self.slid),
        }
    }

    /// Whether a robbery starting at `at` could be in this shop.
    fn same_shop(&self, at: [f32; 3], room: i32) -> bool {
        self.room == room && dist(self.at, at) < RADIUS * 2.0
    }

    /// Whether that is news.
    fn take(&mut self, loot: Loot) -> bool {
        let full = self.loot.len() >= LOOT_MOST;
        match self.loot.iter_mut().find(|l| l.same(&loot)) {
            Some(l) if l.done >= loot.done => false,
            Some(l) => {
                l.done = loot.done;
                true
            }
            None if full => false,
            None => {
                self.loot.push(loot);
                true
            }
        }
    }
}

impl Site {
    /// Whether that is news.
    fn slide(&mut self, part: Slid) -> bool {
        let full = self.slid.len() >= SLID_MOST;
        match self.slid.iter_mut().find(|s| s.same(&part)) {
            Some(s) if s.rests_as(&part) => false,
            Some(s) => {
                *s = part;
                true
            }
            None if full => false,
            None => {
                self.slid.push(part);
                true
            }
        }
    }
}

/// How long a player had a shop that isn't theirs any more, kept for [`REST`].
pub(super) struct Had {
    player: u32,
    zone: u32,
    /// The interior alone: two spots in one can be too far apart for
    /// [`Site::same_shop`].
    room: i32,
    long: Duration,
    lost: Instant,
}

impl Had {
    fn of(site: &Site, now: Instant) -> Had {
        Had {
            player: site.owner,
            zone: site.zone,
            room: site.room,
            long: now.saturating_duration_since(site.theirs),
            lost: now,
        }
    }
}

/// The shop robbed at `at`: those next door to each other reach into one
/// another, so the nearer.
fn shop_at(sites: &[Site], zone: u32, at: [f32; 3]) -> Option<usize> {
    (0..sites.len())
        .filter(|&i| sites[i].zone == zone && inside(sites[i].at, at))
        .min_by(|&a, &b| dist(sites[a].at, at).total_cmp(&dist(sites[b].at, at)))
}

/// A new robbery at `at`, unless that shop is being robbed already.
fn open(
    sites: &mut Vec<Site>,
    owner: u32,
    zone: u32,
    (at, room): ([f32; 3], i32),
    now: Instant,
) -> bool {
    if sites.len() >= MOST
        || sites.iter().filter(|s| s.owner == owner).count() >= MOST_EACH
        || sites
            .iter()
            .any(|s| s.zone == zone && s.same_shop(at, room))
    {
        return false;
    }
    sites.push(Site {
        owner,
        theirs: now,
        zone,
        at,
        room,
        since: now,
        last_near: now,
        last_news: None,
        loot: Vec::new(),
        slid: Vec::new(),
    });
    true
}

/// [`open`] for a player who may have had that shop a little before: they go
/// on from there, and after all of [`LONGEST`] it is the others' turn.
/// Otherwise a game could ask again each time its ten minutes are up, and
/// nobody else would get the shop.
fn claim(
    sites: &mut Vec<Site>,
    had: &[Had],
    owner: u32,
    zone: u32,
    (at, room): ([f32; 3], i32),
    now: Instant,
) -> bool {
    let before = had
        .iter()
        .filter(|h| (h.player, h.zone, h.room) == (owner, zone, room))
        .map(|h| h.long)
        .max()
        .unwrap_or_default();
    if before >= LONGEST || !open(sites, owner, zone, (at, room), now) {
        return false;
    }
    if let (Some(site), Some(from)) = (sites.last_mut(), now.checked_sub(before)) {
        (site.since, site.theirs) = (from, from);
    }
    true
}

/// Puts `loot` to the shops it was in; which of them have news.
#[cfg(test)]
fn take(sites: &mut [Site], zone: u32, loot: &[Loot]) -> BTreeSet<usize> {
    took_news(sites, zone, loot, Instant::now())
        .into_iter()
        .map(|(i, _)| i)
        .collect()
}

/// Puts `loot` to the shops it was in: what of it is news, and in which.
/// Shops next door reach into one another, and the server can't tell which
/// interior a thing is in, so it goes to every one whose area holds it: each
/// game checks the interior itself ([`crate::robbery::Told::holds`]). Filed
/// under the nearer only, a thing in the other was left in every game there,
/// and taken in each (#1410).
fn took_news(sites: &mut [Site], zone: u32, loot: &[Loot], now: Instant) -> Vec<(usize, Loot)> {
    let mut news = Vec::new();
    for loot in loot {
        for i in shops_holding(sites, zone, loot.at) {
            if sites[i].take(*loot) {
                sites[i].last_news = Some(now);
                news.push((i, *loot));
            }
        }
    }
    news
}

/// Every shop being robbed whose area holds `at`.
fn shops_holding(sites: &[Site], zone: u32, at: [f32; 3]) -> Vec<usize> {
    (0..sites.len())
        .filter(|&i| sites[i].zone == zone && inside(sites[i].at, at))
        .collect()
}

/// What of `news` the resources hear, shop by shop: each thing once, under
/// the shop nearest it, though it went to every shop holding it, so that a
/// resource paying for loot pays once.
fn for_scripts(sites: &[Site], zone: u32, news: &[(usize, Loot)]) -> Vec<(usize, Vec<Loot>)> {
    let mut out: Vec<(usize, Vec<Loot>)> = Vec::new();
    for &(i, loot) in news {
        if shop_at(sites, zone, loot.at) != Some(i) {
            continue;
        }
        match out.iter_mut().find(|(at, _)| *at == i) {
            Some((_, things)) => things.push(loot),
            None => out.push((i, vec![loot])),
        }
    }
    out
}

/// A player, for who may run a robbery.
#[derive(Clone, Copy)]
struct There {
    id: u32,
    zone: u32,
    alive: bool,
    at: [f32; 3],
}

/// Ends what is over. One whose robber left, died or went to another copy of
/// the world goes to whoever stands nearest in the shop, so that what was taken
/// stays taken for them; with nobody in it, it ends. Who had it until now goes
/// into `had`.
fn keep(sites: &mut Vec<Site>, had: &mut Vec<Had>, players: &[There], now: Instant) {
    had.retain(|h| now.saturating_duration_since(h.lost) < REST);
    for s in sites.iter_mut() {
        if players
            .iter()
            .any(|p| p.zone == s.zone && dist(p.at, s.at) <= NEAR)
        {
            s.last_near = now;
        }
    }
    let over = sites.iter().filter(|s| s.over(now));
    had.extend(over.map(|s| Had::of(s, now)));
    sites.retain(|s| !s.over(now));
    let mut i = 0;
    while let Some(s) = sites.get(i) {
        let here = || players.iter().filter(|p| p.zone == s.zone && p.alive);
        if here().any(|p| p.id == s.owner) {
            i += 1;
            continue;
        }
        // Counted over all of them, also those not looked at yet.
        let heir = here()
            .filter(|p| inside(s.at, p.at))
            .filter(|p| sites.iter().filter(|o| o.owner == p.id).count() < MOST_EACH)
            .min_by(|a, b| dist(a.at, s.at).total_cmp(&dist(b.at, s.at)))
            .map(|p| p.id);
        had.push(Had::of(s, now));
        match heir {
            Some(id) => {
                (sites[i].owner, sites[i].theirs) = (id, now);
                i += 1;
            }
            None => {
                sites.remove(i);
            }
        }
    }
}

impl Hub {
    /// `id` says it robs a shop, or took things in one being robbed.
    pub(super) fn report_robbery(&mut self, id: u32, args: &[serde_json::Value]) {
        let now = Instant::now();
        let Some(me) = self.peers.get(&id).filter(|p| p.alive) else {
            return;
        };
        let zone = me.zone;
        let pos = me
            .raw_pose
            .filter(|(_, t)| now.saturating_duration_since(*t) <= FRESH)
            .map(|(pos, _)| pos);
        let near = |at| pos.is_some_and(|pos| dist(pos, at) <= REACH);
        if !self.world.ambient || self.quiet_zones.contains(&zone) {
            return;
        }
        if let Some(mut loot) = crate::robbery::taken(args) {
            loot.retain(|l| near(l.at));
            let news = took_news(&mut self.robberies, zone, &loot, now);
            let sites: BTreeSet<usize> = news.iter().map(|(i, _)| *i).collect();
            for &i in &sites {
                self.tell_site(&self.robberies[i]);
            }
            // The scripts hear what is news, shop by shop.
            let Some(info) = self.peers.get(&id).map(|p| p.info.clone()) else {
                return;
            };
            let told: Vec<ShopRobbery> = for_scripts(&self.robberies, zone, &news)
                .into_iter()
                .map(|(i, things)| {
                    let s = &self.robberies[i];
                    ShopRobbery::Took {
                        at: s.at,
                        room: s.room,
                        robber: s.owner,
                        things,
                    }
                })
                .collect();
            for told in told {
                self.queue_shop_robbery(info.clone(), told);
            }
            return;
        }
        if let Some(parts) = crate::robbery::moved(args) {
            let mut news = BTreeSet::new();
            for part in parts.into_iter().filter(|p| near(p.at)) {
                for i in shops_holding(&self.robberies, zone, part.at) {
                    if self.robberies[i].slide(part) {
                        self.robberies[i].last_news = Some(now);
                        news.insert(i);
                    }
                }
            }
            for i in news {
                self.tell_site(&self.robberies[i]);
            }
            return;
        }
        let Some((at, room)) = crate::robbery::asked(args).filter(|(at, _)| near(*at)) else {
            return;
        };
        if claim(&mut self.robberies, &self.robbed, id, zone, (at, room), now)
            && let Some(info) = self.peers.get(&id).map(|p| p.info.clone())
        {
            self.queue_shop_robbery(info, ShopRobbery::Started { at, room });
        }
        // New, theirs already or another's: told which it is.
        if let Some(site) = self
            .robberies
            .iter()
            .find(|s| s.zone == zone && s.same_shop(at, room))
        {
            self.tell_site(site);
        }
    }

    /// `id` runs the robbery this spot is in.
    pub(super) fn robs_at(&self, id: u32, at: [f32; 3]) -> bool {
        let Some(me) = self.peers.get(&id).filter(|p| p.alive) else {
            return false;
        };
        let zone = me.zone;
        self.robberies
            .iter()
            .any(|s| s.owner == id && s.zone == zone && inside(s.at, at))
    }

    fn tell_site(&self, site: &Site) {
        for p in self.peers.values() {
            if p.zone == site.zone && p.pos.is_some_and(|at| dist(at, site.at) <= super::RELEVANT) {
                let _ = p.tx.send(site.message());
            }
        }
    }

    /// Once a second: ends what is over, and says the rest again, so whoever
    /// comes near later knows too and a game forgets one it no longer hears of.
    pub(super) fn keep_robberies(&mut self, now: Instant) {
        if self.robberies.is_empty() && self.robbed.is_empty() {
            return;
        }
        let players: Vec<There> = self
            .peers
            .iter()
            .filter_map(|(id, p)| {
                Some(There {
                    id: *id,
                    zone: p.zone,
                    alive: p.alive,
                    at: p.pos?,
                })
            })
            .collect();
        keep(&mut self.robberies, &mut self.robbed, &players, now);
        for s in &self.robberies {
            self.tell_site(s);
        }
    }
}

#[test]
fn each_thing_is_taken_once_in_its_own_shop() {
    use crate::robbery::{EMPTIED, GONE, USED};
    let now = Instant::now();
    let mut sites = Vec::new();
    open(&mut sites, 1, 0, ([0.0; 3], 1), now);
    open(&mut sites, 1, 0, ([20.0, 0.0, 0.0], 2), now);
    let bill = |x: f32, done| Loot {
        model: 9,
        at: [x, 0.0, 0.0],
        done,
    };
    let both = [bill(1.0, USED), bill(1.02, USED), bill(17.0, GONE)];
    assert_eq!(take(&mut sites, 0, &both), BTreeSet::from([0, 1]));
    // 17 m is in both: each has it.
    assert_eq!((sites[0].loot.len(), sites[1].loot.len()), (3, 1));
    assert!(take(&mut sites, 0, &both).is_empty(), "said again");
    assert_eq!(
        take(&mut sites, 0, &[bill(1.0, GONE)]),
        BTreeSet::from([0]),
        "used, then taken"
    );
    assert!(take(&mut sites, 0, &[bill(1.0, EMPTIED)]).is_empty());
    assert_eq!(sites[0].loot[0].done, GONE);
    assert!(
        take(&mut sites, 5, &both).is_empty(),
        "another copy of the world"
    );
    assert!(take(&mut sites, 0, &[bill(60.0, GONE)]).is_empty());
    for i in 0..LOOT_MOST + 9 {
        sites[0].take(bill(i as f32 * 0.1, GONE));
    }
    assert_eq!(sites[0].loot.len(), LOOT_MOST);
}

#[test]
fn a_drawer_is_where_it_last_slid_to() {
    let mut sites = Vec::new();
    open(&mut sites, 1, 0, ([0.0; 3], 1), Instant::now());
    let drawer = |bone, y| Slid {
        model: 9,
        at: [1.0, 0.0, 0.0],
        bone,
        to: [0.0, y, 0.0],
        turn: [0.0, 0.0, 0.0, 1.0],
        blown: None,
    };
    assert!(sites[0].slide(drawer(7, -0.04)));
    assert!(!sites[0].slide(drawer(7, -0.041)), "said again");
    assert!(sites[0].slide(drawer(7, 0.2)), "shut again");
    assert_eq!(sites[0].slid, [drawer(7, 0.2)]);
    for bone in 1..=SLID_MOST as u8 + 9 {
        sites[0].slide(drawer(bone, 0.5));
    }
    assert_eq!(sites[0].slid.len(), SLID_MOST);
}

#[test]
fn a_shop_has_one_robber_and_is_given_back() {
    let now = Instant::now();
    let mut sites = Vec::new();
    assert!(open(&mut sites, 1, 0, ([0.0; 3], 9), now));
    assert!(
        !open(&mut sites, 2, 0, ([6.0, 0.0, 0.0], 9), now),
        "the same shop"
    );
    assert!(
        open(&mut sites, 2, 5, ([6.0, 0.0, 0.0], 9), now),
        "another copy of the world"
    );
    assert!(
        open(&mut sites, 2, 0, ([200.0, 0.0, 0.0], 9), now),
        "another shop"
    );
    // The Mini-Mart and the Shrimp and Save beside it, as the game places them.
    let (mart, shrimp) = (
        ([-2806.6, -6295.4, 4.0], 588545),
        ([-2817.0, -6315.0, 4.0], 34561),
    );
    assert!(open(&mut sites, 1, 0, mart, now));
    assert!(open(&mut sites, 3, 0, shrimp, now), "next door, 22 m away");
    assert!(!open(
        &mut sites,
        2,
        0,
        ([-2810.0, -6300.0, 4.0], 588545),
        now
    ));
    assert!(!sites[0].over(now + EMPTY - Duration::from_millis(1)));
    assert!(sites[0].over(now + EMPTY), "nobody near it any more");
    sites[0].last_near = now + LONGEST;
    assert!(
        sites[0].over(now + LONGEST),
        "someone standing there can't hold it for good"
    );
}

#[test]
fn a_player_robs_two_shops_at_most() {
    let now = Instant::now();
    let mut sites = Vec::new();
    let shop = |i: i32| ([i as f32 * 100.0, 0.0, 0.0], i);
    assert!(open(&mut sites, 1, 0, shop(1), now));
    assert!(open(&mut sites, 1, 0, shop(2), now));
    assert!(!open(&mut sites, 1, 0, shop(3), now));
    assert!(open(&mut sites, 2, 0, shop(3), now), "another player");
}

#[test]
fn a_robbery_goes_on_with_who_is_in_the_shop() {
    let now = Instant::now();
    let there = |id, zone, alive, x: f32| There {
        id,
        zone,
        alive,
        at: [x, 0.0, 0.0],
    };
    let after = |players: &[There]| {
        let mut sites = Vec::new();
        open(&mut sites, 1, 0, ([0.0; 3], 9), now);
        keep(&mut sites, &mut Vec::new(), players, now);
        sites.first().map(|s| s.owner)
    };
    let (friend, outside) = (there(2, 0, true, 5.0), there(3, 0, true, 30.0));
    let robber = there(1, 0, true, 40.0);
    assert_eq!(after(&[robber, friend]), Some(1), "only stepped out");
    for gone in [
        vec![],
        vec![there(1, 0, false, 1.0)],
        vec![there(1, 4, true, 1.0)],
    ] {
        let with = |more: &[There]| after(&[&gone[..], more].concat());
        assert_eq!(with(&[outside]), None, "nobody in there");
        assert_eq!(with(&[there(2, 0, false, 5.0)]), None);
        assert_eq!(with(&[there(2, 4, true, 5.0)]), None);
        assert_eq!(with(&[there(4, 0, true, 9.0), friend, outside]), Some(2));
    }
}

#[test]
fn an_heir_has_no_more_shops_than_anyone() {
    let now = Instant::now();
    // The shop left by its robber comes first: the heir's own two are later.
    let mut sites = Vec::new();
    for (owner, x) in [(1, 0.0), (2, 100.0), (2, 200.0)] {
        assert!(open(&mut sites, owner, 0, ([x, 0.0, 0.0], 9), now));
    }
    let heir = There {
        id: 2,
        zone: 0,
        alive: true,
        at: [1.0, 0.0, 0.0],
    };
    keep(&mut sites, &mut Vec::new(), &[heir], now);
    let left: Vec<_> = sites.iter().map(|s| (s.owner, s.at[0])).collect();
    assert_eq!(left, [(2, 100.0), (2, 200.0)]);
}

/// A shop and who had it, second by second as the server keeps them.
#[cfg(test)]
struct Shop {
    sites: Vec<Site>,
    had: Vec<Had>,
    now: Instant,
}

#[cfg(test)]
impl Shop {
    fn new() -> Shop {
        Shop {
            sites: Vec::new(),
            had: Vec::new(),
            now: Instant::now(),
        }
    }

    fn claim(&mut self, player: u32) -> bool {
        let shop = ([0.0; 3], 9);
        claim(&mut self.sites, &self.had, player, 0, shop, self.now)
    }

    /// Who has it after `secs` with these players in there, and nobody else about.
    fn pass(&mut self, secs: u64, players: &[u32]) -> Option<u32> {
        let there = |&id: &u32| There {
            id,
            zone: 0,
            alive: true,
            at: [1.0, 0.0, 0.0],
        };
        let players: Vec<There> = players.iter().map(there).collect();
        for _ in 0..secs {
            self.now += Duration::from_secs(1);
            keep(&mut self.sites, &mut self.had, &players, self.now);
        }
        self.sites.first().map(|s| s.owner)
    }
}

#[test]
fn who_had_a_shop_to_the_end_leaves_it_to_the_others() {
    let mut shop = Shop::new();
    assert!(shop.claim(1));
    assert_eq!(shop.pass(599, &[1, 2]), Some(1));
    assert_eq!(shop.pass(1, &[1, 2]), None);
    assert!(!shop.claim(1));
    let (had, now) = (&shop.had, shop.now);
    let from = |x, room| claim(&mut Vec::new(), had, 1, 0, ([x, 0.0, 0.0], room), now);
    assert!(!from(40.0, 9), "the far end of it");
    assert!(from(40.0, 8), "next door");
    assert!(shop.claim(2), "another player, at once");
    assert_eq!(shop.pass(1, &[]), None);
    shop.pass(REST.as_secs() - 2, &[1]);
    assert!(!shop.claim(1));
    shop.pass(1, &[1]);
    assert!(shop.claim(1));
    assert_eq!(shop.pass(599, &[1]), Some(1), "all of it again");
}

#[test]
fn letting_go_of_a_shop_early_gives_no_new_ten_minutes() {
    // Gone with nobody else in there, or with someone who has it from then on.
    for with in [&[][..], &[2]] {
        let mut shop = Shop::new();
        assert!(shop.claim(1));
        assert_eq!(shop.pass(540, &[1, 2]), Some(1));
        assert_eq!(shop.pass(1, with), with.first().copied());
        assert_eq!(shop.pass(9, &[]), None);
        assert!(shop.claim(1), "for what is left of it");
        assert_eq!(shop.pass(58, &[1]), Some(1));
        assert_eq!(shop.pass(1, &[1]), None);
        assert!(!shop.claim(1));
    }
}

#[test]
fn an_heir_answers_for_their_own_time_only() {
    let mut shop = Shop::new();
    assert!(shop.claim(1));
    shop.pass(540, &[1, 2]);
    assert_eq!(shop.pass(59, &[2]), Some(2));
    assert_eq!(shop.pass(1, &[2]), None);
    assert!(shop.claim(2));
    assert_eq!(shop.pass(540, &[2]), Some(2));
    assert_eq!(shop.pass(1, &[2]), None, "the minute before counts");
}

#[test]
fn a_game_whose_time_is_up_asks_for_the_shop_in_vain() {
    use crate::{Client, Identity};
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = super::ServerOptions {
        bind: (std::net::Ipv4Addr::LOCALHOST, 0).into(),
        ..Default::default()
    };
    let server = rt.block_on(super::start(options, |_| {})).unwrap();
    let join = |name| {
        let me = Identity::generate().unwrap();
        let c = Client::connect(&server.addr.to_string(), name, me).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while c.view().id.is_none() {
            assert!(Instant::now() < end, "{name} never got in");
            std::thread::sleep(Duration::from_millis(10));
        }
        (c.view().id.unwrap(), c)
    };
    let ((first, _a), (next, _b)) = (join("first"), join("next"));
    // Held to the end, so that the server's own second doesn't come between.
    let mut h = super::hub(&server.hub);
    let ask = |h: &mut Hub, id| {
        let at = [1.0, 0.0, 0.0];
        let me = h.peers.get_mut(&id).unwrap();
        (me.alive, me.raw_pose) = (true, Some((at, Instant::now())));
        h.report_robbery(id, &crate::robbery::ask(at, 9));
        h.robberies.first().map(|s| s.owner)
    };
    assert_eq!(ask(&mut h, first), Some(first));
    h.keep_robberies(Instant::now() + LONGEST);
    assert_eq!(ask(&mut h, first), None);
    assert_eq!(ask(&mut h, next), Some(next));
    h.keep_robberies(Instant::now() + LONGEST);
    // With no shop being robbed, it still forgets.
    h.keep_robberies(Instant::now() + LONGEST + REST);
    assert_eq!(ask(&mut h, first), Some(first));
}

/// Shops next door: a thing in the area of both goes to both, as each game
/// checks the interior itself; the resources hear it once, under the nearer.
#[test]
fn a_thing_between_two_shops_is_shared_in_both_and_paid_once() {
    use crate::robbery::GONE;
    let now = Instant::now();
    let mut sites = Vec::new();
    // The Mini-Mart and the Shrimp and Save beside it, as the game places them.
    let (mart, shrimp) = (
        ([-2806.6, -6295.4, 4.0], 588545),
        ([-2817.0, -6315.0, 4.0], 34561),
    );
    assert!(open(&mut sites, 1, 0, mart, now));
    assert!(open(&mut sites, 2, 0, shrimp, now));
    // By the shared wall, nearer the Shrimp's spot but in the Mini-Mart.
    let cash = Loot {
        model: 9,
        at: [-2809.0, -6307.0, 4.0],
        done: GONE,
    };
    assert!(dist(cash.at, shrimp.0) < dist(cash.at, mart.0));
    let news = took_news(&mut sites, 0, &[cash], now);
    assert_eq!(news, [(0, cash), (1, cash)], "in both robberies");
    assert!(sites.iter().all(|s| s.loot == [cash]));
    assert_eq!(for_scripts(&sites, 0, &news), [(1, vec![cash])], "heard once");
    assert!(took_news(&mut sites, 0, &[cash], now).is_empty(), "said again");
}

/// A long job goes on while things still happen in it; a quiet one ends ten
/// minutes after it began, and none lasts past LONGEST_EVER (#1410).
#[test]
fn a_robbery_lasts_ten_minutes_from_its_last_news() {
    use crate::robbery::GONE;
    let now = Instant::now();
    let mut sites = Vec::new();
    assert!(open(&mut sites, 1, 0, ([0.0; 3], 9), now));
    let min = |m: u64| now + Duration::from_secs(m * 60);
    let near_all_along = |s: &mut Site, at| s.last_near = at;
    near_all_along(&mut sites[0], min(9));
    let bill = |x: f32| Loot {
        model: 9,
        at: [x, 0.0, 0.0],
        done: GONE,
    };
    took_news(&mut sites, 0, &[bill(1.0)], min(9));
    near_all_along(&mut sites[0], min(18));
    assert!(!sites[0].over(min(10)), "taking things at minute 9");
    assert!(!sites[0].over(min(18)));
    assert!(sites[0].over(min(19)), "ten quiet minutes");
    // Something new every nine minutes: still not past half an hour.
    for (i, m) in [18, 27].into_iter().enumerate() {
        took_news(&mut sites, 0, &[bill(2.0 + i as f32)], min(m));
    }
    near_all_along(&mut sites[0], min(30));
    assert!(!sites[0].over(min(29)));
    assert!(sites[0].over(min(30)), "LONGEST_EVER");
    // Said again is no news.
    let mut quiet = Vec::new();
    assert!(open(&mut quiet, 1, 0, ([0.0; 3], 9), now));
    took_news(&mut quiet, 0, &[bill(1.0)], now);
    took_news(&mut quiet, 0, &[bill(1.0)], min(9));
    near_all_along(&mut quiet[0], min(10));
    assert!(quiet[0].over(min(10)));
}
