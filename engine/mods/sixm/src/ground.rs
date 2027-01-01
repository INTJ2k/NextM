//! The ground's height under a place, for `world.ground` and FiveM's
//! `GetGroundZFor_3dCoord`: the game's `GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD`
//! (a place, then where it writes the height and the slope), called as the
//! teleport, the race and the spawn placer already call it.

use larp_mod_api::{natives as n, Aligned16, Args, Mod, Vector3};

/// The farthest a place may be from the map's middle on any axis.
const FARTHEST: f64 = 100_000.0;
/// Where the look starts without a height: above the highest ground, as the
/// teleport looks from (`tp.rs`, `FAR_LOOK`). It finds the top: a roof too.
const FROM_ABOVE: f32 = 1000.0;

/// A script's place: x and y, and z or none, finite and on the map.
pub(crate) fn place(
    x: f64,
    y: f64,
    z: Option<f64>,
) -> Result<(f32, f32, Option<f32>), &'static str> {
    let fits = |v: f64| v.is_finite() && v.abs() <= FARTHEST;
    if fits(x) && fits(y) && z.is_none_or(fits) {
        Ok((x as f32, y as f32, z.map(|z| z as f32)))
    } else {
        Err("world.ground: x and y, and z or nil, finite numbers within 100000")
    }
}

/// What the game said, as a height. With nothing loaded there the game finds
/// nothing or reads 0, so within 0.1 m of 0 is none too, as the teleport and
/// getting up from the ground turn it away (`tp.rs` `far_ground`, `down.rs`
/// `stand_z`).
fn height(found: bool, z: f32) -> Option<f32> {
    (found && z.is_finite() && z.abs() >= 0.1 && f64::from(z.abs()) <= FARTHEST).then_some(z)
}

/// The ground at `x`, `y`, looked for from `z` down (from high above
/// without one); None when the game gives none (the area isn't loaded).
pub(crate) fn under(m: &Mod, x: f32, y: f32, z: Option<f32>) -> Option<f32> {
    let mut found = [f32::NAN; 8];
    let mut normal = Aligned16([0.0f32; 8]);
    let from = Vector3::new(x, y, z.unwrap_or(FROM_ABOVE));
    let ok = m
        .call(
            n::GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD,
            &Args::new().vector(from).ptr(found.as_mut_ptr()).ptr(normal.as_mut_ptr()),
        )?
        .bool();
    height(ok, found[0])
}

#[test]
fn places_and_heights() {
    assert_eq!(place(1.0, 2.0, None), Ok((1.0, 2.0, None)));
    assert_eq!(place(1.0, 2.0, Some(3.0)), Ok((1.0, 2.0, Some(3.0))));
    for (x, y, z) in [
        (f64::NAN, 0.0, None),
        (0.0, f64::INFINITY, None),
        (200_000.0, 0.0, None),
        (0.0, 0.0, Some(f64::NAN)),
        (0.0, 0.0, Some(-100_001.0)),
    ] {
        assert!(place(x, y, z).is_err(), "{x} {y} {z:?}");
    }
    assert_eq!(height(true, 31.5), Some(31.5));
    assert_eq!(height(true, -4.0), Some(-4.0), "below the sea is ground");
    assert_eq!(height(false, 31.5), None, "the game found none");
    assert_eq!(height(true, 0.0), None, "nothing loaded reads 0");
    assert_eq!(height(true, 0.05), None);
    assert_eq!(height(true, f32::NAN), None, "the cell was never written");
    assert_eq!(height(true, 1.0e9), None);
}
