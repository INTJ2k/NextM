//! A body's recent states, shared between copies of the view.

use std::collections::VecDeque;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use std::time::Instant;

use crate::proto::PlayerState;

/// The last [`super::HISTORY`] states of a player or object, each with when
/// it came. The game copies the view every frame: a copy shares these and
/// costs a count, not the states. A write to a queue a copy still holds
/// copies that one queue first, so a copy never changes.
#[derive(Clone, Default)]
pub struct Samples(Arc<VecDeque<(PlayerState, Instant)>>);

impl Deref for Samples {
    type Target = VecDeque<(PlayerState, Instant)>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Samples {
    fn deref_mut(&mut self) -> &mut Self::Target {
        Arc::make_mut(&mut self.0)
    }
}

impl From<VecDeque<(PlayerState, Instant)>> for Samples {
    fn from(states: VecDeque<(PlayerState, Instant)>) -> Self {
        Self(Arc::new(states))
    }
}

impl<'a> IntoIterator for &'a Samples {
    type Item = &'a (PlayerState, Instant);
    type IntoIter = std::collections::vec_deque::Iter<'a, (PlayerState, Instant)>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl std::fmt::Debug for Samples {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::time::{Duration, Instant};

    use super::super::{HISTORY, View};
    use crate::proto::{NetObject, ObjectKind, PlayerInfo, PlayerState, VehicleLights};

    fn view() -> View {
        let mut v = View::default();
        for id in [4, 5] {
            v.players.insert(
                id,
                PlayerInfo {
                    id,
                    name: "Peer".into(),
                    key: id.to_string(),
                    fluxer: None,
                },
            );
        }
        v.objects.insert(
            9,
            NetObject {
                auto_place: false,
                id: 9,
                owner: 2,
                kind: ObjectKind::Vehicle,
                model: 3,
                pos: [0.; 3],
                heading: 0.,
                tag: 0,
                parked_source: None,
                street: None,
                paint_epoch: None,
                paint: None,
                owner_epoch: 0,
                preset: None,
                looks: None,
            },
        );
        v
    }

    fn state(seq: u32) -> PlayerState {
        let lights = Some(VehicleLights { flags: 1, siren: 0 });
        PlayerState {
            seq,
            time: seq * 50,
            pos: [seq as f32, 0.0, 0.0],
            lights,
            ..Default::default()
        }
    }

    fn seqs(h: &VecDeque<(PlayerState, Instant)>) -> Vec<u32> {
        h.iter().map(|(s, _)| s.seq).collect()
    }

    #[test]
    fn a_copy_shares_the_histories_and_keeps_what_it_saw() {
        let mut v = view();
        let t = Instant::now();
        for seq in 1..=40 {
            for (id, object) in [(4, false), (5, false), (9, true)] {
                v.heard_motion_at(id, state(seq), object, t);
            }
        }
        let copy = v.clone();
        // Nothing new yet: the copy reads the same queues, not copies of them.
        for id in [4, 5] {
            assert!(std::ptr::eq(&*copy.history[&id], &*v.history[&id]));
        }
        assert!(std::ptr::eq(
            &*copy.object_history[&9],
            &*v.object_history[&9]
        ));

        v.heard_motion_at(4, state(41), false, t);
        v.owner_changed(9, t);
        // The copy is the view as it was when taken.
        assert_eq!(seqs(&copy.history[&4]), (11..=40).collect::<Vec<_>>());
        assert_eq!(seqs(&v.history[&4]), (12..=41).collect::<Vec<_>>());
        assert!(
            copy.object_history[&9]
                .iter()
                .all(|(s, _)| s.lights.is_some())
        );
        assert!(v.object_history[&9].iter().all(|(s, _)| s.lights.is_none()));
        // Only what was written was copied.
        assert!(!std::ptr::eq(&*copy.history[&4], &*v.history[&4]));
        assert!(std::ptr::eq(&*copy.history[&5], &*v.history[&5]));
        assert_eq!(*copy.history[&5], *v.history[&5]);
    }

    #[test]
    fn full_histories_never_grow_to_the_next_power_of_two() {
        let mut v = view();
        let t = Instant::now();
        let mut old = VecDeque::new();
        for seq in 1..=100 {
            let at = t + Duration::from_millis(u64::from(seq) * 50);
            v.heard_motion_at(4, state(seq), false, at);
            v.heard_motion_at(9, state(seq), true, at);
            if old.len() >= HISTORY {
                old.pop_front();
            }
            old.push_back((state(seq), at));
            for h in [&v.history[&4], &v.object_history[&9]] {
                assert_eq!(seqs(h), seqs(&old));
                assert!(h.capacity() <= HISTORY);
            }
        }
        println!(
            "history slots old={} new={} sample_bytes={}",
            old.capacity(),
            v.history[&4].capacity(),
            std::mem::size_of::<(PlayerState, Instant)>()
        );
    }

    #[test]
    fn the_history_keeps_the_last_states_whatever_copies_were_taken() {
        let mut v = view();
        let t = Instant::now();
        let mut was = VecDeque::new();
        let mut copies = VecDeque::new();
        for seq in 1..=500 {
            let at = t + Duration::from_millis(u64::from(seq) * 50);
            v.heard_motion_at(9, state(seq), true, at);
            // As it was kept before: in, then the oldest out.
            was.push_back((state(seq), at));
            while was.len() > HISTORY {
                was.pop_front();
            }
            assert_eq!(*v.object_history[&9], was);
            assert_eq!(v.object_states[&9], (state(seq), at));
            // A queue copied from a shared one is not grown past its size.
            assert!(v.object_history[&9].capacity() <= HISTORY);
            if seq % 3 == 0 {
                copies.push_back((seq, v.clone()));
            }
            if copies.len() > 4 {
                copies.pop_front();
            }
        }
        for (seq, c) in &copies {
            assert_eq!(
                seqs(&c.object_history[&9]),
                (seq - 29..=*seq).collect::<Vec<_>>()
            );
        }
        // One the server never named, or removed, gets nothing kept.
        v.heard_motion_at(10, state(501), true, t);
        v.heard_motion_at(6, state(501), false, t);
        assert_eq!((v.object_history.len(), v.object_states.len()), (1, 1));
        assert!(!v.history.contains_key(&6) && !v.states.contains_key(&6));
    }
}
