//! The game's fuel pumps as places, for a server's own gas stations:
//! `pump.near` finds the closest one to our player, so a script shows its own
//! prompt, charges the server's money and fills the car with `car.set_fuel`.
//!
//! The pumps are parts of the map, not objects: `GET_CLOSEST_OBJECT_OF_TYPE`
//! does not see them (checked in the game, 2026-12-20: it found a pump a
//! server placed, but none of the station's own). So they are looked up with
//! the map-part query `map_parts` uses for `parts`.
//!
//! The marina pump and charging point names are from Kerosene's object database
//! (<https://kerosene.gg/research/database/objects/>, MIT): see
//! docs/dev/attribution.md. The five road pump names were tried in the game with
//! `IS_MODEL_VALID` (2026-12-20). A key is MurmurHash3 of the lower-case name.

use crate::{game, map_parts};
use larp_mod_api::Mod;

/// The pump models and what each fills: `car`, `boat` or `ev`.
const MODELS: [(u64, &str); 7] = [
    (0x6a61_e442_3a0a_6a79, "car"),  // prop_am_gaspump_01a
    (0xae20_043b_2591_d6b2, "car"),  // prop_am_gaspump_globe_01a
    (0x8333_f4b8_4ae5_634e, "car"),  // prop_am_gaspump_ltd_01a
    (0xf255_6000_a1aa_b612, "car"),  // prop_am_gaspump_ron_01a
    (0x7b26_4d1a_2b57_ec04, "car"),  // prop_am_gaspump_xero_01a
    (0x7db8_c4d4_a216_3e56, "boat"), // prop_am_marina_gaspump_01a
    (0xe9ac_bd08_a9aa_8d46, "ev"),   // prop_am_chargingpoint_01a
];

/// The farthest `pump.near` looks.
pub(crate) const MOST: f32 = 10.0;
/// How far it looks when not told: a car's length beside the pump.
pub(crate) const USUAL: f32 = 4.0;

/// A script's radius, in metres: (0, MOST], USUAL when not given.
pub(crate) fn radius(given: Option<f64>) -> Result<f32, &'static str> {
    match given {
        None => Ok(USUAL),
        Some(r) if r.is_finite() && r > 0.0 && r <= f64::from(MOST) => Ok(r as f32),
        Some(_) => Err("pump.near: a radius above 0, at most 10 m"),
    }
}

/// A pump: where it stands, its model and what it fills.
#[derive(Debug, PartialEq)]
pub(crate) struct Pump {
    pub at: [f32; 3],
    pub model: u64,
    pub kind: &'static str,
}

/// The closest pump among `parts` within `radius` of `me`. A part reaches into
/// the query's sphere by its bounds, so its own place is checked too.
pub(crate) fn closest(parts: &[map_parts::Part], me: [f32; 3], radius: f32) -> Option<Pump> {
    parts
        .iter()
        .filter_map(|p| {
            let (_, kind) = MODELS.iter().find(|(model, _)| *model == p.model)?;
            let at = p.pos?;
            let d = map_parts::dist(at, me);
            (d <= radius).then_some((
                d,
                Pump {
                    at,
                    model: p.model,
                    kind,
                },
            ))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, pump)| pump)
}

/// The closest of the game's pumps within `radius` of our player, if any.
pub(crate) fn near(m: &Mod, radius: f32) -> Option<Pump> {
    let me = game::coords(m, game::player_ped(m)?)?;
    let me = [me.x, me.y, me.z];
    closest(&map_parts::near(me, radius)?, me, radius)
}

#[cfg(test)]
mod tests {
    use super::*;
    use map_parts::Part;

    #[test]
    fn a_radius_is_a_short_reach() {
        assert_eq!(radius(None), Ok(USUAL));
        assert_eq!(radius(Some(2.5)), Ok(2.5));
        assert_eq!(radius(Some(10.0)), Ok(10.0));
        for bad in [0.0, -1.0, 10.5, f64::NAN, f64::INFINITY] {
            assert!(radius(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn each_key_is_its_name() {
        let names = [
            "prop_am_gaspump_01a",
            "prop_am_gaspump_globe_01a",
            "prop_am_gaspump_ltd_01a",
            "prop_am_gaspump_ron_01a",
            "prop_am_gaspump_xero_01a",
            "prop_am_marina_gaspump_01a",
            "prop_am_chargingpoint_01a",
        ];
        for ((model, _), name) in MODELS.iter().zip(names) {
            assert_eq!(*model, crate::game_picture::key_for(name), "{name}");
        }
    }

    #[test]
    fn the_closest_pump_in_reach_is_found() {
        let part = |model, pos| Part {
            model,
            kind: 12,
            pos,
        };
        let me = [0.0, 0.0, 0.0];
        let parts = [
            part(0x1234, Some([0.5, 0.0, 0.0])),                 // not a pump
            part(0x6a61_e442_3a0a_6a79, None),                   // no place read
            part(0x7b26_4d1a_2b57_ec04, Some([3.0, 0.0, 0.0])),  // a road pump, 3 m
            part(0x7db8_c4d4_a216_3e56, Some([0.0, 2.0, 0.0])),  // the marina pump, 2 m
            part(0xe9ac_bd08_a9aa_8d46, Some([0.0, 0.0, 30.0])), // a charger out of reach
        ];
        let found = closest(&parts, me, 4.0).unwrap();
        assert_eq!((found.model, found.kind), (0x7db8_c4d4_a216_3e56, "boat"));
        assert_eq!(closest(&parts[..3], me, 4.0).map(|p| p.kind), Some("car"));
        assert_eq!(closest(&parts, me, 1.0), None);
        assert_eq!(closest(&[], me, 4.0), None);
    }
}
