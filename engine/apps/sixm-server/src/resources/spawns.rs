//! Shared objects coming and going: the `object_created` and
//! `object_removed` events, and `car_owner_changed` when a car goes to
//! another player's game, from the hub's objects looked at a few times a
//! second, and only while a resource listens for them. No game calls.
//!
//! A world car parked (kept by the server, taken from every game) is
//! `object_removed(id, kind, true)`, and made again `object_created(o)`
//! with `o.unparked`: the same car, not a new one. Taken away for good
//! while parked, it is `object_removed(id, "vehicle", false)` then.
use super::{Host, Json, object_json};
use larp_net::ObjectKind;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

/// How often the objects are looked at.
const EVERY: Duration = Duration::from_millis(200);

/// The objects seen at the last look, while anyone listens. The first look
/// after nobody did only learns them: what was there before is not new.
#[derive(Default)]
pub(super) struct Spawns {
    last: Option<Instant>,
    known: Option<BTreeMap<u32, ObjectKind>>,
    /// World cars told as parked, not yet made again or taken away.
    parked: BTreeSet<u32>,
}

/// What went, each with whether it was parked (`world` says whether an id
/// is still a world car), and the parked ones gone for good since: kept
/// in `parked` until made again or gone.
fn parked_or_gone(parked: &mut BTreeSet<u32>, went: Vec<(u32, ObjectKind)>, world: impl Fn(u32) -> bool) -> (Vec<(u32, ObjectKind, bool)>, Vec<u32>) {
    let gone: Vec<u32> = parked.iter().copied().filter(|id| !world(*id)).collect();
    for id in &gone {
        parked.remove(id);
    }
    let went = went
        .into_iter()
        .map(|(id, kind)| {
            let kept = world(id);
            if kept {
                parked.insert(id);
            }
            (id, kind, kept)
        })
        .collect();
    (went, gone)
}

/// The cars' owners seen at the last look, while anyone listens.
#[derive(Default)]
pub(super) struct Owners {
    last: Option<Instant>,
    known: Option<BTreeMap<u32, u32>>,
}

/// The cars that went to another player's game between two looks: the
/// car, its owner now and the one before. A car new or gone is neither.
fn owner_changes(before: &BTreeMap<u32, u32>, now: &BTreeMap<u32, u32>) -> Vec<(u32, u32, u32)> {
    now.iter()
        .filter_map(|(car, owner)| before.get(car).filter(|was| *was != owner).map(|was| (*car, *owner, *was)))
        .collect()
}

/// What came and what went between two looks.
fn diff(before: &BTreeMap<u32, ObjectKind>, now: &BTreeMap<u32, ObjectKind>) -> (Vec<u32>, Vec<(u32, ObjectKind)>) {
    let came = now.keys().filter(|id| !before.contains_key(id)).copied().collect();
    let went = before.iter().filter(|(id, _)| !now.contains_key(id)).map(|(id, k)| (*id, *k)).collect();
    (came, went)
}

/// One look: what to keep, the new ones as `read` gives them, and those
/// gone. Every new one is read before any script runs; one already gone
/// then is told as neither and not kept, so its removal isn't told either.
/// The first look (nothing kept) only learns them.
fn look<T>(
    before: Option<BTreeMap<u32, ObjectKind>>,
    mut now: BTreeMap<u32, ObjectKind>,
    read: impl Fn(u32) -> Option<T>,
) -> (BTreeMap<u32, ObjectKind>, Vec<T>, Vec<(u32, ObjectKind)>) {
    let Some(before) = before else {
        return (now, Vec::new(), Vec::new());
    };
    let (came, went) = diff(&before, &now);
    let mut created = Vec::new();
    for id in came {
        match read(id) {
            Some(o) => created.push(o),
            None => {
                now.remove(&id);
            }
        }
    }
    (now, created, went)
}

fn kind_name(kind: ObjectKind) -> &'static str {
    if kind == ObjectKind::Ped { "ped" } else { "vehicle" }
}

impl Host {
    /// Fires `car_owner_changed(car, owner, previous)` for each shared car
    /// whose game changed since the last look.
    pub(super) fn sample_car_owners(&mut self) {
        if !self.running.values().any(|r| r.vm.handles("car_owner_changed")) {
            self.owners = Owners::default();
            return;
        }
        if self.owners.last.is_some_and(|t| t.elapsed() < EVERY) {
            return;
        }
        self.owners.last = Some(Instant::now());
        let now: BTreeMap<u32, u32> = self.handle.car_owners().into_iter().collect();
        let changes = self.owners.known.as_ref().map(|before| owner_changes(before, &now)).unwrap_or_default();
        self.owners.known = Some(now);
        for (car, owner, previous) in changes {
            self.fire_all("car_owner_changed", &[Json::from(car), Json::from(owner), Json::from(previous)]);
        }
    }

    /// Fires `object_created(o)` for each shared object that came since the
    /// last look, and `object_removed(id, kind)` for each that went.
    pub(super) fn sample_objects(&mut self) {
        let wanted = self.running.values().any(|r| r.vm.handles("object_created") || r.vm.handles("object_removed"));
        if !wanted {
            self.spawns = Spawns::default();
            return;
        }
        if self.spawns.last.is_some_and(|t| t.elapsed() < EVERY) {
            return;
        }
        self.spawns.last = Some(Instant::now());
        let now: BTreeMap<u32, ObjectKind> = self.handle.object_kinds().into_iter().collect();
        let handle = &self.handle;
        let (known, mut created, went) = look(self.spawns.known.take(), now, |id| handle.object(id).map(|o| object_json(&o)));
        self.spawns.known = Some(known);
        for o in &mut created {
            if let Some(id) = o["id"].as_u64().and_then(|id| u32::try_from(id).ok())
                && self.spawns.parked.remove(&id)
            {
                o["unparked"] = Json::from(true);
            }
        }
        let world: BTreeSet<u32> = if went.is_empty() && self.spawns.parked.is_empty() {
            BTreeSet::new()
        } else {
            self.handle.world_car_ids()
        };
        let (went, gone) = parked_or_gone(&mut self.spawns.parked, went, |id| world.contains(&id));
        for o in created {
            self.fire_all("object_created", &[o]);
        }
        for (id, kind, parked) in went {
            self.fire_all("object_removed", &[Json::from(id), Json::from(kind_name(kind)), Json::from(parked)]);
        }
        for id in gone {
            self.fire_all("object_removed", &[Json::from(id), Json::from(kind_name(ObjectKind::Vehicle)), Json::from(false)]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_car_changes_hands_between_two_looks() {
        let before = BTreeMap::from([(1, 7), (2, 7), (3, 8)]);
        let now = BTreeMap::from([(1, 9), (2, 7), (4, 8)]);
        assert_eq!(owner_changes(&before, &now), vec![(1, 9, 7)]);
    }

    #[test]
    fn what_came_and_what_went_between_two_looks() {
        let before = BTreeMap::from([(1, ObjectKind::Vehicle), (2, ObjectKind::Ped)]);
        let now = BTreeMap::from([(2, ObjectKind::Ped), (3, ObjectKind::Vehicle)]);
        assert_eq!(diff(&before, &now), (vec![3], vec![(1, ObjectKind::Vehicle)]));
        assert_eq!(diff(&now, &now), (vec![], vec![]));
    }

    #[test]
    fn the_first_look_learns_and_a_creation_lost_is_no_removal() {
        let seen = BTreeMap::from([(1, ObjectKind::Vehicle)]);
        // Nobody listened before: what is there is not new.
        assert_eq!(look(None, seen.clone(), |id| Some(id)), (seen.clone(), vec![], vec![]));
        // Two came; one was gone by the time it was read (taken away while
        // the batch was looked at): only the other is told, and only it is kept.
        let now = BTreeMap::from([(1, ObjectKind::Vehicle), (2, ObjectKind::Vehicle), (3, ObjectKind::Vehicle)]);
        let (known, created, went) = look(Some(seen), now, |id| (id != 2).then_some(id));
        assert_eq!(created, vec![3]);
        assert!(went.is_empty());
        assert!(!known.contains_key(&2));
        // The next look, without it: no removal of a creation never told.
        let next = BTreeMap::from([(1, ObjectKind::Vehicle), (3, ObjectKind::Vehicle)]);
        assert_eq!(look(Some(known), next, |id| Some(id)).2, vec![]);
    }

    #[test]
    fn a_parked_world_car_is_told_apart_and_told_again_when_it_goes_for_good() {
        let mut parked = BTreeSet::new();
        let world = BTreeSet::from([7]);
        // 7 is a world car parked, 8 an ordinary car gone.
        let (went, gone) = parked_or_gone(&mut parked, vec![(7, ObjectKind::Vehicle), (8, ObjectKind::Vehicle)], |id| world.contains(&id));
        assert_eq!(went, vec![(7, ObjectKind::Vehicle, true), (8, ObjectKind::Vehicle, false)]);
        assert!(gone.is_empty());
        assert_eq!(parked, BTreeSet::from([7]));
        // Still parked: nothing more.
        assert_eq!(parked_or_gone(&mut parked, vec![], |id| world.contains(&id)), (vec![], vec![]));
        // Taken away while parked: gone, once.
        assert_eq!(parked_or_gone(&mut parked, vec![], |_| false), (vec![], vec![7]));
        assert!(parked.is_empty());
        assert_eq!(parked_or_gone(&mut parked, vec![], |_| false), (vec![], vec![]));
    }
}
