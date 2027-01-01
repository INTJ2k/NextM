//! `world.raycast`: what a line through the world hits first, ground and buildings
//! included, with the game's own synchronous probe
//! (`START_EXPENSIVE_SYNCHRONOUS_SHAPE_TEST_LOS_PROBE`, then `GET_SHAPE_TEST_RESULT`).
//! The FiveM `StartShapeTest*` calls stay as they are: an approximate search over
//! cars and people, never terrain.
//!
//! Not checked in the game yet: how the result native writes its answers. It is
//! read as an int for the hit, a packed vector (as our [`Vector3`]) for the point
//! and the normal, and a [`Guid`] for the entity, each into a buffer far larger
//! than that, so another layout reads wrong values but writes nothing out of
//! bounds.

use larp_mod_api::{Aligned16, Args, Guid, Mod, Vector3, game, natives as n};

/// The longest line, in metres.
pub(crate) const LONGEST: f32 = 1000.0;
/// What the probe collides with: everything (the game's map, buildings, objects,
/// cars, people, foliage).
const EVERYTHING: i32 = -1;
/// The probe's options: the game's usual value for "ignore glass and see-through".
const OPTIONS: i32 = 7;

/// What a line hit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Hit {
    pub at: Vector3,
    pub normal: Vector3,
    pub entity: Option<Guid>,
}

/// Checks a script's line: finite, not empty, at most [`LONGEST`].
pub(crate) fn line(from: [f64; 3], to: [f64; 3]) -> Result<(Vector3, Vector3), &'static str> {
    if from.iter().chain(to.iter()).any(|v| !v.is_finite() || v.abs() > 100_000.0) {
        return Err("world.raycast: from and to are {x, y, z} of finite numbers");
    }
    let d = ((to[0] - from[0]).powi(2) + (to[1] - from[1]).powi(2) + (to[2] - from[2]).powi(2)).sqrt();
    if d < 0.01 || d > f64::from(LONGEST) {
        return Err("world.raycast: the line is 0.01 to 1000 m long");
    }
    let v = |p: [f64; 3]| Vector3::new(p[0] as f32, p[1] as f32, p[2] as f32);
    Ok((v(from), v(to)))
}

fn vector_at(words: &[u64; 8]) -> Vector3 {
    Vector3::new(
        f32::from_bits(words[0] as u32),
        f32::from_bits((words[0] >> 32) as u32),
        f32::from_bits(words[1] as u32),
    )
}

/// The first thing on the line from `from` to `to`, our own player excepted;
/// `None` when nothing is hit or the game didn't answer.
pub(crate) fn cast(m: &Mod, from: Vector3, to: Vector3) -> Option<Hit> {
    let me = game::player_ped(m).unwrap_or(Guid::NONE);
    let args = Args::new().vector(from).vector(to).int(EVERYTHING).guid(me).int(OPTIONS);
    let handle = m.call(n::START_EXPENSIVE_SYNCHRONOUS_SHAPE_TEST_LOS_PROBE, &args)?.int();
    if handle == 0 {
        return None;
    }
    let (mut hit, mut at, mut normal, mut entity) = (
        Aligned16([0u64; 8]),
        Aligned16([0u64; 8]),
        Aligned16([0u64; 8]),
        Aligned16([0u64; 8]),
    );
    let args = Args::new()
        .int(handle)
        .ptr(hit.as_mut_ptr())
        .ptr(at.as_mut_ptr())
        .ptr(normal.as_mut_ptr())
        .ptr(entity.as_mut_ptr())
        .bool(false);
    let state = m.call(n::GET_SHAPE_TEST_RESULT, &args)?.int();
    if state != 2 || hit[0] as u32 == 0 {
        return None;
    }
    let point = vector_at(&at);
    if !(point.x.is_finite() && point.y.is_finite() && point.z.is_finite()) {
        return None;
    }
    let found = Guid { low: entity[0], high: entity[1] };
    Some(Hit { at: point, normal: vector_at(&normal), entity: (found != Guid::NONE).then_some(found) })
}

#[test]
fn a_line_is_finite_and_not_too_long() {
    assert!(line([0.0; 3], [0.0, 0.0, -50.0]).is_ok());
    assert!(line([0.0; 3], [0.0, 0.0, 0.001]).is_err(), "too short");
    assert!(line([0.0; 3], [0.0, 1001.0, 0.0]).is_err(), "too long");
    assert!(line([f64::NAN, 0.0, 0.0], [0.0, 1.0, 0.0]).is_err());
}
