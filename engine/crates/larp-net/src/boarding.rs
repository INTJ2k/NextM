//! A player's own way into or out of a shared car, from the moment their
//! game starts it ([`Boarding`], the `"BD01"` extension of their state).
//!
//! A player's state says they are in a car only once they sit in it. Before
//! that, while they walk to the door, open it and climb in, it says they are
//! on foot. Other games learnt of the way in only then, and put their copy in
//! the seat at once: it slid or floated in. With this the others' games start
//! the same way in on their copy, at the door, while the player's own game
//! plays it; and the way out as it starts, while the player still sits.
//!
//! Agreed per connection, as the word is full: a game says [`READY`] once
//! connected, and a server that takes it says it back. Only then does the
//! game send the extension, and the server keeps it only from a game that
//! said it. A game or server from before it never says it; to it the
//! extension never goes, and a reader from before it stops at the tag with
//! every older extension read, so it plays the way in as it always did.

/// Said by a game once connected, argument-free, and said back by a server
/// that takes [`Boarding`] in states. An older server passes it to its scripts.
pub const READY: &str = "sixm:board:ok";

/// The furthest the car may be from the player's place (m) for the server to
/// pass a [`Boarding`] on: a way in starts a few steps from the door.
pub const REACH: f32 = 15.0;

/// The highest seat a [`Boarding`] names (the game takes 16 seats, -1 to 14).
pub const LAST_SEAT: i8 = 14;

/// Which way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    /// Getting in: sent while the player is still on foot.
    Enter,
    /// Getting out: sent while the player still sits.
    Leave,
}

/// A player's way into or out of a shared car, as their game started it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Boarding {
    pub phase: Phase,
    /// The car: a shared object's id.
    pub car: u32,
    /// The seat: -1 the driver's, 0 and up passengers'.
    pub seat: i8,
    /// When it started, on the sender's clock (ms, as [`crate::PlayerState::time`]).
    pub start: u32,
}

impl Boarding {
    /// Its bytes, the tag with them.
    pub const LEN: usize = 4 + 1 + 4 + 1 + 4;

    /// Whether a reader may act on it for a state that is `on_foot` or not:
    /// a car that is a car's id, a seat there is, a way in from on foot and
    /// a way out from a seat.
    pub fn holds_for(&self, on_foot: bool) -> bool {
        self.car != 0
            && self.car != crate::proto::UNRESOLVED_SEAT_PARENT
            && (-1..=LAST_SEAT).contains(&self.seat)
            && on_foot == (self.phase == Phase::Enter)
    }

    pub(crate) fn write(&self, b: &mut Vec<u8>) {
        b.extend_from_slice(b"BD01");
        b.push(match self.phase {
            Phase::Enter => 1,
            Phase::Leave => 2,
        });
        b.extend_from_slice(&self.car.to_le_bytes());
        b.push(self.seat as u8);
        b.extend_from_slice(&self.start.to_le_bytes());
    }

    /// The `"BD01"` extension (`tail` is at the tag): None if it is cut
    /// short, Some(None) for a way this build does not know.
    pub(crate) fn read(tail: &[u8]) -> Option<Option<Boarding>> {
        let body = tail.get(4..Self::LEN)?;
        let phase = match body[0] {
            1 => Phase::Enter,
            2 => Phase::Leave,
            _ => return Some(None),
        };
        Some(Some(Boarding {
            phase,
            car: u32::from_le_bytes(body[1..5].try_into().ok()?),
            seat: body[5] as i8,
            start: u32::from_le_bytes(body[6..10].try_into().ok()?),
        }))
    }
}

/// Whether the server passes on a player's [`Boarding`]: their game said
/// [`READY`], and the car is a shared vehicle (`car`: its place, whether it
/// is a vehicle, whether it is in the player's zone) within [`REACH`] of
/// where the player is.
pub(crate) fn admitted(
    said_ready: bool,
    car: Option<([f32; 3], bool, bool)>,
    at: [f32; 3],
) -> bool {
    let Some((pos, vehicle, same_zone)) = car else {
        return false;
    };
    let d = ((pos[0] - at[0]).powi(2) + (pos[1] - at[1]).powi(2) + (pos[2] - at[2]).powi(2)).sqrt();
    said_ready && vehicle && same_zone && d <= REACH
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_car_near_in_the_zone_from_a_game_that_said_so() {
        let near = Some(([3.0, 4.0, 0.0], true, true));
        assert!(admitted(true, near, [0.0; 3]));
        assert!(!admitted(false, near, [0.0; 3]), "never said it");
        assert!(!admitted(true, None, [0.0; 3]), "no such object");
        assert!(
            !admitted(true, Some(([3.0, 4.0, 0.0], false, true)), [0.0; 3]),
            "a person"
        );
        assert!(
            !admitted(true, Some(([3.0, 4.0, 0.0], true, false)), [0.0; 3]),
            "another zone"
        );
        assert!(admitted(
            true,
            Some(([15.0, 0.0, 0.0], true, true)),
            [0.0; 3]
        ));
        assert!(
            !admitted(true, Some(([15.1, 0.0, 0.0], true, true)), [0.0; 3]),
            "too far"
        );
    }

    #[test]
    fn a_way_in_holds_on_foot_and_a_way_out_in_a_seat() {
        let b = Boarding {
            phase: Phase::Enter,
            car: 7,
            seat: -1,
            start: 100,
        };
        assert!(b.holds_for(true) && !b.holds_for(false));
        let out = Boarding {
            phase: Phase::Leave,
            ..b
        };
        assert!(out.holds_for(false) && !out.holds_for(true));
        for bad in [
            Boarding { car: 0, ..b },
            Boarding { car: u32::MAX, ..b },
            Boarding { seat: -2, ..b },
            Boarding { seat: 15, ..b },
        ] {
            assert!(!bad.holds_for(true), "{bad:?}");
        }
        assert!(
            Boarding {
                seat: LAST_SEAT,
                ..b
            }
            .holds_for(true)
        );
    }

    #[test]
    fn it_reads_back_and_an_unknown_way_is_none() {
        let b = Boarding {
            phase: Phase::Leave,
            car: 0x0102_0304,
            seat: 2,
            start: 0xfeed,
        };
        let mut w = Vec::new();
        b.write(&mut w);
        assert_eq!(w.len(), Boarding::LEN);
        assert_eq!(Boarding::read(&w), Some(Some(b)));
        assert_eq!(Boarding::read(&w[..Boarding::LEN - 1]), None);
        w[4] = 9;
        assert_eq!(Boarding::read(&w), Some(None));
    }
}
