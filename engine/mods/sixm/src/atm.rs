//! The game's ATMs as places, for a server's own bank: `atm.near` finds the
//! closest one to our player, so a script shows its own prompt and opens its
//! own page, with the server's money, while `block_atms` keeps the game's
//! own ATM (and the game's money) out of it.
//!
//! The game's own ATMs are parts of the map, which `GET_CLOSEST_OBJECT_OF_TYPE`
//! does not return (checked in the game at a Fleeca, 2026-12-20: the map-part
//! query saw an ATM 6.4 m away, the object lookup none). So the map's parts are
//! read too, with the query `map_parts` uses; an ATM placed as a prop is still
//! found as an object, with its heading.
//!
//! The three ATM models and their 64-bit model keys are from Kerosene's
//! object database (<https://kerosene.gg/research/database/objects/>, MIT):
//! see docs/dev/attribution.md.

use crate::{game, map_parts, world};
use larp_mod_api::{Args, Guid, Mod, Vector3, natives as n};

/// `prop_am_atm_bankofliberty_01a`, `prop_am_atm_conv_01a`,
/// `prop_am_atm_generic_01a`.
const MODELS: [u64; 3] = [0x12a9_c71e_f5a2_36f6, 0xb04d_c47d_9f14_6a23, 0xbe6c_72b3_0fb3_c7ad];

/// Kinds of machine the player used that are not among those ([`learn`]).
static LEARNT: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());

/// The player uses an ATM of `model`: that kind is found from now on, until the
/// game ends. Whether it is a new one.
pub(crate) fn learn(model: u64) -> bool {
    let mut learnt = LEARNT.lock().unwrap_or_else(|e| e.into_inner());
    let new = model > u64::from(u32::MAX)
        && learnt.len() < 8
        && !MODELS.contains(&model)
        && !learnt.contains(&model);
    if new {
        learnt.push(model);
    }
    new
}

fn models() -> Vec<u64> {
    let learnt = LEARNT.lock().unwrap_or_else(|e| e.into_inner());
    MODELS.iter().chain(learnt.iter()).copied().collect()
}

/// The farthest `atm.near` looks.
pub(crate) const MOST: f32 = 10.0;
/// How far it looks when not told: an arm's length and a step.
pub(crate) const USUAL: f32 = 2.0;

/// A script's radius, in metres: (0, MOST], USUAL when not given.
pub(crate) fn radius(given: Option<f64>) -> Result<f32, &'static str> {
    match given {
        None => Ok(USUAL),
        Some(r) if r.is_finite() && r > 0.0 && r <= f64::from(MOST) => Ok(r as f32),
        Some(_) => Err("atm.near: a radius above 0, at most 10 m"),
    }
}

/// An ATM: where it stands, which way it faces (not known for one of the
/// map's) and its model.
pub(crate) struct Atm {
    pub at: Vector3,
    pub heading: Option<f32>,
    pub model: u64,
}

/// The closest ATM of the game's within `radius` of our player, if any: an
/// object first, else one of the map's parts.
pub(crate) fn near(m: &Mod, radius: f32) -> Option<Atm> {
    let me = game::coords(m, game::player_ped(m)?)?;
    as_object(m, me, radius).or_else(|| {
        let at = [me.x, me.y, me.z];
        on_map(&map_parts::near(at, radius)?, at, radius)
    })
}

/// The closest ATM among the map's `parts` within `radius` of `me`. A part
/// reaches into the query's sphere by its bounds, so its own place is checked too.
pub(crate) fn on_map(parts: &[map_parts::Part], me: [f32; 3], radius: f32) -> Option<Atm> {
    let models = models();
    parts
        .iter()
        .filter(|p| models.contains(&p.model))
        .filter_map(|p| {
            let at = p.pos?;
            let d = map_parts::dist(at, me);
            (d <= radius).then(|| (d, Atm { at: Vector3::new(at[0], at[1], at[2]), heading: None, model: p.model }))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, atm)| atm)
}

fn as_object(m: &Mod, me: Vector3, radius: f32) -> Option<Atm> {
    models()
        .into_iter()
        .filter_map(|model| {
            let args = Args::new().vector(me).float(radius).u64(model).bool(false).bool(false).bool(false);
            let g: Guid = m.call(n::GET_CLOSEST_OBJECT_OF_TYPE, &args)?.guid();
            if g == Guid::NONE {
                return None;
            }
            let at = game::coords(m, g)?;
            let d = at.distance(me);
            (d <= radius).then(|| (d, Atm { at, heading: world::heading(m, g), model }))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, atm)| atm)
}

#[test]
fn a_radius_is_a_short_reach() {
    assert_eq!(radius(None), Ok(USUAL));
    assert_eq!(radius(Some(5.0)), Ok(5.0));
    assert_eq!(radius(Some(10.0)), Ok(10.0));
    for bad in [0.0, -1.0, 10.5, f64::NAN, f64::INFINITY] {
        assert!(radius(Some(bad)).is_err(), "{bad}");
    }
    assert!(MODELS.iter().all(|m| *m > u64::from(u32::MAX)), "64-bit keys, not joaat names");
}

#[test]
fn an_atm_of_the_map_is_found_by_its_part() {
    use crate::map_parts::Part;
    let part = |model, pos| Part { model, kind: 15, pos };
    let me = [0.0, 0.0, 0.0];
    let parts = [
        part(0x1234, Some([0.5, 0.0, 0.0])),               // not an ATM
        part(MODELS[1], None),                             // no place read
        part(MODELS[0], Some([3.0, 0.0, 0.0])),            // 3 m
        part(MODELS[1], Some([0.0, 2.0, 0.0])),            // 2 m: the closest
        part(MODELS[2], Some([0.0, 0.0, 30.0])),           // out of reach
    ];
    let found = on_map(&parts, me, 4.0).unwrap();
    assert_eq!((found.model, found.at, found.heading), (MODELS[1], Vector3::new(0.0, 2.0, 0.0), None));
    assert!(on_map(&parts, me, 1.0).is_none());
}

#[test]
fn a_kind_of_atm_the_player_used_is_found_from_then_on() {
    use crate::map_parts::Part;
    let model = 0x5EED_0000_0000_0A7Au64;
    let here = [Part {
        model,
        kind: 12,
        pos: Some([1.0, 0.0, 0.0]),
    }];
    assert!(on_map(&here, [0.0; 3], 3.0).is_none());
    assert!(
        !learn(0) && !learn(MODELS[0]),
        "nothing, and one that is known"
    );
    assert!(learn(model) && !learn(model), "new once");
    assert_eq!(on_map(&here, [0.0; 3], 3.0).map(|a| a.model), Some(model));
}
