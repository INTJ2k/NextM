//! Players joining, before they are let in: the resources' `player_connecting`
//! event, `connecting.hold` / `connecting.done` to answer later, and who they
//! are for `connecting.is_admin` / `connecting.allowed`.
use std::collections::{BTreeMap, BTreeSet};

use larp_net::fluxer::Account;
use larp_net::server::Joining;
use tokio::sync::oneshot;

/// The answer the server waits for: `Err(why)` refuses the player.
pub type Verdict = oneshot::Sender<Result<(), String>>;

/// Shown when a handler refuses without a reason.
pub const REFUSED: &str = "you can't join this server right now";
/// Shown when too many joins wait for the scripts' thread.
pub const BUSY: &str = larp_net::proto::JOINING_BUSY;
/// Most joins queued for the scripts' thread at once.
pub const MOST_QUEUED: usize = 64;

/// Joins sent to the scripts' thread and not taken yet.
#[derive(Default)]
pub struct Queue(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl Queue {
    /// A place in the queue, or `None` when it is full.
    pub fn enter(&self) -> Option<Queued> {
        use std::sync::atomic::Ordering;
        self.0
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < MOST_QUEUED).then_some(n + 1)
            })
            .ok()
            .map(|_| Queued(self.0.clone()))
    }
}

/// A join's place in the [`Queue`], given back when dropped.
pub struct Queued(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl Drop for Queued {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

struct Pending {
    verdict: Verdict,
    /// Instance IDs keep the old and new copies of a restarting resource distinct.
    held: BTreeSet<u64>,
    /// Not every resource was asked yet: nobody is let in before.
    asking: bool,
}

/// The players waiting to be let in, by their join number (the server's
/// attempt number).
#[derive(Default)]
pub struct Joins {
    pending: BTreeMap<u32, Pending>,
    /// The joins the resources were asked about, until they end.
    asked: BTreeSet<u32>,
    /// Who they are: key and Fluxer account, as `Handle::who` has them later.
    who: BTreeMap<u32, (String, Option<Account>)>,
}

impl Joins {
    /// Join `n` begins. False (and `verdict` dropped) if `n` is already open.
    pub fn open(&mut self, n: u32, verdict: Verdict) -> bool {
        if !self.asked.insert(n) {
            return false;
        }
        self.pending.insert(
            n,
            Pending {
                verdict,
                held: BTreeSet::new(),
                asking: true,
            },
        );
        true
    }

    /// Keeps who joins, for [`Joins::who`].
    pub fn remember(&mut self, who: &Joining) {
        // A guest proved no key: no admin's entry and no rule is theirs.
        let key = who.key.clone().unwrap_or_else(|| "guest:".into());
        // Of the account only the id counts there.
        let account = who.fluxer.clone().map(|id| Account {
            id,
            username: String::new(),
            global_name: None,
            avatar: None,
        });
        self.who.insert(who.attempt, (key, account));
    }

    /// The key and Fluxer account of who joins by `n`, until that join ends.
    pub fn who(&self, n: u32) -> Option<&(String, Option<Account>)> {
        self.who.get(&n)
    }

    /// Join `n` ended (the player came in, was refused, or left): nothing
    /// more to answer. True when the resources were asked about it.
    pub fn ended(&mut self, n: u32) -> bool {
        self.pending.remove(&n);
        self.who.remove(&n);
        self.asked.remove(&n)
    }

    /// `owner` holds join `n` until it calls [`Joins::done`]. False when
    /// that join is already answered or over.
    pub fn hold(&mut self, n: u32, owner: u64) -> bool {
        match self.pending.get_mut(&n) {
            Some(p) if !p.verdict.is_closed() => {
                p.held.insert(owner);
                true
            }
            _ => false,
        }
    }

    /// `owner` is done with join `n`: `why` refuses the player at once,
    /// `None` lets them in once no other resource holds them. False when
    /// that join is already answered, or `owner` didn't hold it and
    /// doesn't refuse it.
    pub fn done(&mut self, n: u32, owner: u64, why: Option<String>) -> bool {
        let Some(p) = self.pending.get_mut(&n) else {
            return false;
        };
        if let Some(why) = why {
            let p = self.pending.remove(&n).expect("just found");
            let _ = p.verdict.send(Err(refusal(&why)));
            return true;
        }
        if !p.held.remove(&owner) {
            return false;
        }
        if p.held.is_empty() && !p.asking {
            let p = self.pending.remove(&n).expect("just found");
            let _ = p.verdict.send(Ok(()));
        }
        true
    }

    /// Every resource was asked about join `n`: `refused` (a handler's
    /// `return false, why`) refuses them, and with no resource holding them
    /// they are let in.
    pub fn asked(&mut self, n: u32, refused: Option<String>) {
        let Some(p) = self.pending.get_mut(&n) else {
            return;
        };
        p.asking = false;
        if refused.is_none() && !p.held.is_empty() {
            return;
        }
        let p = self.pending.remove(&n).expect("just found");
        let _ = p.verdict.send(match refused {
            Some(why) => Err(refusal(&why)),
            None => Ok(()),
        });
    }

    /// Release this instance's holds, admitting players with no other holders.
    pub fn stopped(&mut self, owner: u64) {
        let mut free = Vec::new();
        for (n, p) in &mut self.pending {
            if p.held.remove(&owner) && p.held.is_empty() && !p.asking {
                free.push(*n);
            }
        }
        for n in free {
            let p = self.pending.remove(&n).expect("just found");
            let _ = p.verdict.send(Ok(()));
        }
    }

    /// Forgets the joins that ended without an answer: the player left, or
    /// the server stopped waiting.
    pub fn sweep(&mut self) {
        self.pending.retain(|_, p| !p.verdict.is_closed());
    }

    /// How many players wait for an answer.
    #[cfg(test)]
    pub fn waiting(&self) -> usize {
        self.pending.len()
    }
}

/// A handler's reason, as the player is shown it: one line, at most 200
/// characters, or [`REFUSED`] for none.
fn refusal(why: &str) -> String {
    let why: String = larp_net::one_line(why).take(200).collect();
    let why = why.trim();
    if why.is_empty() {
        REFUSED.to_owned()
    } else {
        why.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUEUE: u64 = 1;
    const WHITELIST: u64 = 2;
    const OTHER: u64 = 3;

    fn join(j: &mut Joins) -> (u32, oneshot::Receiver<Result<(), String>>) {
        let (tx, rx) = oneshot::channel();
        let n = j.asked.iter().last().map_or(1, |n| n + 1);
        assert!(j.open(n, tx));
        (n, rx)
    }

    #[test]
    fn nobody_holding_lets_in_and_a_refusal_refuses() {
        let mut j = Joins::default();
        let (a, mut ra) = join(&mut j);
        j.asked(a, None);
        assert_eq!(ra.try_recv(), Ok(Ok(())));
        let (b, mut rb) = join(&mut j);
        j.asked(b, Some("not on the list".into()));
        assert_eq!(rb.try_recv(), Ok(Err("not on the list".into())));
        let (c, mut rc) = join(&mut j);
        j.asked(c, Some(" \n".into()));
        assert_eq!(rc.try_recv(), Ok(Err(REFUSED.into())));
        let (d, mut rd) = join(&mut j);
        j.asked(d, Some("You are banned.\nAppeal on the forum.\n".into()));
        assert_eq!(rd.try_recv(), Ok(Err("You are banned. Appeal on the forum.".into())));
        let (e, mut re) = join(&mut j);
        j.asked(e, Some("\nno".repeat(1000)));
        let cut: String = ["no"; 1000].join(" ").chars().take(200).collect();
        assert_eq!(re.try_recv(), Ok(Err(cut)));
        assert_eq!(j.waiting(), 0);
    }

    #[test]
    fn every_hold_must_be_done() {
        let mut j = Joins::default();
        let (n, mut rx) = join(&mut j);
        assert!(j.hold(n, QUEUE));
        assert!(j.hold(n, WHITELIST));
        j.asked(n, None);
        assert!(rx.try_recv().is_err(), "still held");
        assert!(!j.done(n, OTHER, None), "not held by it");
        assert!(j.done(n, QUEUE, None));
        assert!(rx.try_recv().is_err(), "the whitelist still holds");
        assert!(j.done(n, WHITELIST, None));
        assert_eq!(rx.try_recv(), Ok(Ok(())));
        assert!(!j.done(n, WHITELIST, None), "already answered");
    }

    #[test]
    fn a_refusal_while_held_refuses_at_once() {
        let mut j = Joins::default();
        let (n, mut rx) = join(&mut j);
        j.hold(n, QUEUE);
        j.hold(n, WHITELIST);
        j.asked(n, None);
        assert!(j.done(n, WHITELIST, Some("not whitelisted".into())));
        assert_eq!(rx.try_recv(), Ok(Err("not whitelisted".into())));
        assert!(!j.done(n, QUEUE, None));
    }

    #[test]
    fn done_while_asking_waits_for_the_other_resources() {
        let mut j = Joins::default();
        let (n, mut rx) = join(&mut j);
        assert!(j.hold(n, QUEUE));
        assert!(j.done(n, QUEUE, None));
        assert!(rx.try_recv().is_err(), "the others are not asked yet");
        j.asked(n, Some("not whitelisted".into()));
        assert_eq!(rx.try_recv(), Ok(Err("not whitelisted".into())));
    }

    #[test]
    fn a_stopped_resource_lets_go() {
        let mut j = Joins::default();
        let (n, mut rx) = join(&mut j);
        j.hold(n, QUEUE);
        j.asked(n, None);
        j.stopped(QUEUE);
        assert_eq!(rx.try_recv(), Ok(Ok(())));
    }

    #[test]
    fn stopping_the_old_copy_keeps_the_replacement_hold() {
        let mut j = Joins::default();
        let (n, mut rx) = join(&mut j);
        let (old, new) = (10, 11);
        assert!(j.hold(n, old));
        j.asked(n, None);
        assert!(j.hold(n, new));
        assert!(j.hold(n, new));
        j.stopped(old);
        assert!(rx.try_recv().is_err());
        assert!(!j.done(n, old, None));
        assert!(j.done(n, new, None));
        assert_eq!(rx.try_recv(), Ok(Ok(())));
    }

    #[test]
    fn a_number_opens_once_and_ends() {
        let mut j = Joins::default();
        let (n, _rx) = join(&mut j);
        let (tx, _) = oneshot::channel();
        assert!(!j.open(n, tx));
        assert!(j.ended(n), "asked about");
        assert_eq!(j.waiting(), 0);
        assert!(!j.hold(n, QUEUE));
        assert!(!j.ended(n), "told once");
        assert!(!j.ended(n + 1), "never asked about");
    }

    #[test]
    fn who_joins_is_known_until_the_join_ends() {
        let mut j = Joins::default();
        let (a, _ra) = join(&mut j);
        let (b, _rb) = join(&mut j);
        let who = |attempt, key: Option<&str>, fluxer: Option<&str>| Joining {
            attempt,
            name: "p".into(),
            key: key.map(Into::into),
            fluxer: fluxer.map(Into::into),
        };
        j.remember(&who(a, Some("ab12"), Some("42")));
        j.remember(&who(b, None, None));
        j.asked(a, None);
        // As permissions.txt and the admin list name them.
        let names = |j: &Joins, n| {
            let (key, account) = j.who(n)?;
            Some(crate::permissions::identifiers(key, account.as_ref()))
        };
        let keyed = vec!["ab12".to_owned(), "fluxer:42".to_owned()];
        assert_eq!(names(&j, a), Some(keyed), "let in, but not in yet");
        assert_eq!(names(&j, b), Some(Vec::new()), "a guest is nobody");
        j.ended(a);
        assert_eq!(names(&j, a), None);
    }

    #[test]
    fn the_queue_is_bounded_and_gives_places_back() {
        let q = Queue::default();
        let places: Vec<_> = (0..MOST_QUEUED)
            .map(|_| q.enter().expect("a place"))
            .collect();
        assert!(q.enter().is_none(), "full");
        drop(places);
        assert!(q.enter().is_some());
    }

    #[test]
    fn a_player_who_left_is_forgotten() {
        let mut j = Joins::default();
        let (n, rx) = join(&mut j);
        j.hold(n, QUEUE);
        drop(rx);
        assert!(!j.hold(n, OTHER));
        j.sweep();
        assert_eq!(j.waiting(), 0);
    }
}
