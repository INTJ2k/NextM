//! Aiming and shooting from a vehicle (a drive-by), seen by the others as on foot.
//!
//! An older build puts a car's damage and its driver's steering in
//! [`PlayerState::aim`] (`mods/sixm`'s `damage` and `drive`), so a seated
//! player's state has no room for where they aim. Between a game and a server
//! that both said so, that payload goes in [`PlayerState::vehicle_damage`]
//! instead (the `"VD01"` extension), and a seated player's `aim`,
//! [`flags::AIMING`], [`flags::SHOOTING`] and [`flags::RELOADING`] mean what
//! they mean on foot: driver and passengers alike.
//!
//! Negotiated per connection without a feature bit (the word is full), as
//! [`crate::blast`] is: after joining, a game that sends and shows drive-bys
//! says [`READY`]; the server answers [`EVENT`] with `[true]`. A game sends
//! the new form only after `[true]` ([`crate::Client::send_state`] turns
//! anything else into [`legacy`]), and the server sends it only to a game
//! that said [`READY`]: every other game gets [`legacy`], the bytes it got
//! before. So neither side ever gets a state it reads differently.
use crate::proto::{PlayerState, flags};

/// Argument-free, from a game that sends and shows drive-bys: said once a connection is up.
/// An older server passes it to its scripts and never answers.
pub const READY: &str = "sixm:driveby:ok";
/// The server's answer to [`READY`]: one boolean, whether this server passes drive-bys on.
/// Server scripts may not send it.
pub const EVENT: &str = "sixm:driveby";

/// What a game says of a weapon in its player's hands. An older build never
/// sends them for a seated player.
pub const WEAPON: u16 = flags::AIMING | flags::SHOOTING | flags::RELOADING;

/// `s` as an older build sends it: a seated player's car payload back in
/// `aim`, and nothing said of their weapon. A state without
/// [`PlayerState::vehicle_damage`] is one already.
pub fn legacy(mut s: PlayerState) -> PlayerState {
    if let Some(car) = s.vehicle_damage.take() {
        s.aim = car;
        s.flags &= !WEAPON;
    }
    s
}

/// Keep a quiet car on the pre-drive-by wire layout even on a current server.
/// Aiming, firing and reloading keep the full form and its shot history.
pub(crate) fn outgoing(s: PlayerState, agreed: bool) -> PlayerState {
    if agreed && (s.flags & WEAPON != 0 || s.aim != [0.0; 3]) {
        s
    } else {
        legacy(s)
    }
}

/// Whether `s.aim` is a place in the world (while [`flags::AIMING`] or
/// [`flags::SHOOTING`]): on foot, or seated in the new form.
pub fn aim_is_a_place(s: &PlayerState) -> bool {
    s.vehicle == 0 || s.vehicle_damage.is_some()
}

/// The car payload a seated state carries (damage, and the driver's legacy
/// steering in its middle number): [`PlayerState::vehicle_damage`], else
/// `aim` from an older build unless it aims (then `aim` is no payload).
pub fn car_payload(s: &PlayerState) -> Option<[f32; 3]> {
    s.vehicle_damage
        .or_else(|| (s.flags & (flags::AIMING | flags::SHOOTING) == 0).then_some(s.aim))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{Datagram, counts_a_shot, next_shot_count};

    /// A driver of the new form firing out of the window.
    fn firing_driver() -> PlayerState {
        PlayerState {
            seq: 3,
            pos: [10.0, 20.0, 30.0],
            vehicle: 0x3d45_e1e6_9ec0_9232,
            seat: -1,
            seat_parent: 7,
            flags: flags::IN_VEHICLE
                | flags::DRIVER
                | flags::ENGINE
                | flags::AIMING
                | flags::SHOOTING,
            weapon: 0x362c_337e,
            aim: [40.0, 25.0, 31.0],
            vehicle_damage: Some([0.75, 257.0, 65_539.0]),
            shot_count: Some(4),
            ..PlayerState::default()
        }
    }

    #[test]
    fn the_legacy_form_is_what_an_older_build_sends() {
        let old = legacy(firing_driver());
        assert_eq!(old.aim, [0.75, 257.0, 65_539.0]);
        assert_eq!(old.flags, flags::IN_VEHICLE | flags::DRIVER | flags::ENGINE);
        assert_eq!(old.vehicle_damage, None);
        // Byte for byte what a driver of an older build sends.
        let before = PlayerState {
            aim: [0.75, 257.0, 65_539.0],
            flags: old.flags,
            vehicle_damage: None,
            ..firing_driver()
        };
        assert_eq!(
            Datagram::State {
                from: 1,
                state: old
            }
            .encode(),
            Datagram::State {
                from: 1,
                state: before
            }
            .encode()
        );
        // A passenger's payload is empty, as an older passenger's aim is.
        let rider = PlayerState {
            seat: 0,
            flags: flags::IN_VEHICLE | flags::AIMING,
            vehicle_damage: Some([0.0; 3]),
            ..firing_driver()
        };
        assert_eq!(
            (legacy(rider).aim, legacy(rider).flags),
            ([0.0; 3], flags::IN_VEHICLE)
        );
        // On foot, and already legacy: untouched.
        let foot = PlayerState {
            flags: flags::AIMING,
            aim: [1.0, 2.0, 3.0],
            ..PlayerState::default()
        };
        assert_eq!(legacy(foot), foot);
        let seated = legacy(firing_driver());
        assert_eq!(legacy(seated), seated);
    }

    #[test]
    fn a_quiet_drive_needs_no_extra_bytes_and_the_first_shot_keeps_its_aim() {
        let shot = firing_driver();
        let quiet = PlayerState { flags: shot.flags & !WEAPON, aim: [0.0; 3], ..shot };
        let encode = |state| Datagram::State { from: 7, state }.encode();
        assert_eq!(encode(outgoing(quiet, true)), encode(legacy(quiet)));
        assert_eq!(encode(quiet).len() - encode(outgoing(quiet, true)).len(), 16);
        for bit in [flags::AIMING, flags::SHOOTING, flags::RELOADING] {
            let active = PlayerState { flags: quiet.flags | bit, ..quiet };
            assert_eq!(outgoing(active, true), active);
            assert_eq!(outgoing(active, false), legacy(active));
        }
        assert_eq!(outgoing(shot, true), shot);
        assert_eq!(outgoing(shot, false), legacy(shot));
    }

    #[test]
    fn the_payload_and_the_aim_are_read_from_either_form() {
        let new = firing_driver();
        assert!(aim_is_a_place(&new));
        assert_eq!(car_payload(&new), Some([0.75, 257.0, 65_539.0]));
        let old = legacy(new);
        assert!(!aim_is_a_place(&old));
        assert_eq!(car_payload(&old), Some([0.75, 257.0, 65_539.0]));
        // An older build's state that says it aims carries no payload in aim.
        assert_eq!(
            car_payload(&PlayerState {
                flags: flags::AIMING,
                ..old
            }),
            None
        );
        assert!(aim_is_a_place(&PlayerState::default()));
    }

    #[test]
    fn the_payload_rides_last_and_an_older_reader_keeps_the_rest() {
        let s = PlayerState {
            carry: None,
            sit: None,
            armour: Some(5.0),
            max_health: Some(300),
            ..firing_driver()
        };
        let b = Datagram::State { from: 2, state: s }.encode();
        assert_eq!(
            &b[b.len() - 16..b.len() - 12],
            b"VD01",
            "after every older extension"
        );
        assert_eq!(
            Datagram::decode(&b),
            Some(Datagram::State { from: 2, state: s })
        );
        // A reader from before VD01 stops at it with everything else read.
        let mut old = b.clone();
        let at = old.len() - 16;
        old[at..at + 4].copy_from_slice(b"ZZ99");
        assert_eq!(
            Datagram::decode(&old),
            Some(Datagram::State {
                from: 2,
                state: PlayerState {
                    vehicle_damage: None,
                    ..s
                }
            })
        );
        // Cut short: refused, as the other extensions are.
        assert_eq!(Datagram::decode(&b[..b.len() - 1]), None);
        // Not a number: dropped, the state kept.
        let mut nan = b.clone();
        nan[at + 4..at + 8].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(
            Datagram::decode(&nan),
            Some(Datagram::State {
                from: 2,
                state: PlayerState {
                    vehicle_damage: None,
                    ..s
                }
            })
        );
        // Never on foot, nor on a shared object.
        let foot = PlayerState {
            vehicle: 0,
            seat_parent: 0,
            flags: flags::AIMING,
            ..s
        };
        assert!(
            !Datagram::State {
                from: 2,
                state: foot
            }
            .encode()
            .windows(4)
            .any(|w| w == b"VD01")
        );
        assert!(
            !Datagram::Object { id: 4, state: s }
                .encode()
                .windows(4)
                .any(|w| w == b"VD01")
        );
        // On foot a forged one is not read.
        let mut forged = Datagram::State {
            from: 2,
            state: foot,
        }
        .encode();
        forged.extend_from_slice(b"VD01");
        forged.extend_from_slice(&[0; 12]);
        assert_eq!(
            Datagram::decode(&forged),
            Some(Datagram::State {
                from: 2,
                state: PlayerState {
                    vehicle_damage: None,
                    ..foot
                }
            })
        );
    }

    #[test]
    fn a_shot_from_a_seat_counts_only_in_the_new_form() {
        let new = firing_driver();
        assert!(counts_a_shot(&new));
        assert_eq!(next_shot_count(Some(4), &new), Some(5));
        // Seated in the old form (an older build, or a server that did not agree): as before.
        let old = PlayerState {
            flags: new.flags,
            vehicle_damage: None,
            ..new
        };
        assert!(!counts_a_shot(&old));
        assert_eq!(next_shot_count(Some(4), &old), Some(4));
        assert!(!counts_a_shot(&legacy(new)));
    }
}
