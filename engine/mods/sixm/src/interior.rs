//! Whether our player, or a place, is inside one of the game's interiors,
//! for `world.interior` and FiveM's `GetInteriorFromEntity` and
//! `GetInteriorAtCoords`.
//!
//! The ids are the game's own (`GET_INTERIOR_FROM_ENTITY`, as the shop
//! robbery reads them, and `GET_INTERIOR_AT_COORDS`), 0 outside. A place
//! reads the interior's volume, which reaches past its walls: the steps of
//! a hotel under its canopy read the lobby. Our player's id is where the
//! game has the character, so that is the one to ask for "am I indoors".

use larp_mod_api::{Args, Guid, Mod, Vector3, natives as n};

/// The farthest a place may be from the map's middle on any axis.
const FARTHEST: f64 = 100_000.0;

/// A script's place: none (our own player), or all three numbers, finite
/// and on the map.
pub(crate) fn place(
    x: Option<f64>,
    y: Option<f64>,
    z: Option<f64>,
) -> Result<Option<Vector3>, &'static str> {
    match (x, y, z) {
        (None, None, None) => Ok(None),
        (Some(x), Some(y), Some(z))
            if [x, y, z]
                .iter()
                .all(|v| v.is_finite() && v.abs() <= FARTHEST) =>
        {
            Ok(Some(Vector3::new(x as f32, y as f32, z as f32)))
        }
        _ => Err("world.interior: x, y and z, finite numbers within 100000, or none"),
    }
}

/// The interior `g` is in; 0: outside, or the game would not answer.
pub(crate) fn of(m: &Mod, g: Guid) -> i32 {
    m.call(n::GET_INTERIOR_FROM_ENTITY, &Args::new().guid(g))
        .map_or(0, |r| r.int())
}

/// The interior whose volume holds `at`; 0: none, or the game would not answer.
pub(crate) fn at(m: &Mod, at: Vector3) -> i32 {
    m.call(n::GET_INTERIOR_AT_COORDS, &Args::new().vector(at))
        .map_or(0, |r| r.int())
}

/// The key of the room `g` is in, as hex; None outside a room.
pub(crate) fn room(m: &Mod, g: Guid) -> Option<String> {
    m.call(n::GET_ROOM_KEY_FROM_ENTITY, &Args::new().guid(g))
        .and_then(|r| key(r.0[0]))
}

/// A room key as a script gets it: hex, at least 8 digits; None for 0.
fn key(k: u64) -> Option<String> {
    (k != 0).then(|| format!("{k:08x}"))
}

#[test]
fn places_and_rooms() {
    assert_eq!(place(None, None, None), Ok(None));
    assert!(place(Some(1.0), Some(2.0), Some(3.0)).unwrap().is_some());
    for bad in [
        (Some(1.0), None, None),
        (None, None, Some(0.0)),
        (Some(f64::NAN), Some(0.0), Some(0.0)),
        (Some(200_000.0), Some(0.0), Some(0.0)),
    ] {
        assert!(place(bad.0, bad.1, bad.2).is_err(), "{bad:?}");
    }
    assert_eq!(key(0), None, "no room");
    assert_eq!(key(0x2a).as_deref(), Some("0000002a"));
    assert_eq!(key(0x8f3a_11c0).as_deref(), Some("8f3a11c0"));
    assert_eq!(
        key(0x1_0000_0000).as_deref(),
        Some("100000000"),
        "a key wider than 32 bits is kept whole"
    );
}
