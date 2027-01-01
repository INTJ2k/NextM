//! The bag a player carries stolen goods in, as the others see it: what a game
//! and the server say about it, as the [`EVENT`] event. A server from before
//! this passes a game's on to its scripts, which ignore it; a game from before
//! it ignores the server's.
//!
//! The server keeps nothing: a game says it again every couple of seconds, so
//! whoever comes near later sees it too, and one not heard of is gone.
use serde_json::Value;

use crate::proto::Prop;

pub const EVENT: &str = "sixm:stash_bag";

/// A game to the server: `model, bone, x, y, z, rx, ry, rz`, "our player wears
/// this bag so" (m and degrees under the bone), or nothing: none any more.
pub fn wear(bag: Option<Prop>) -> Vec<Value> {
    let Some(p) = bag else { return Vec::new() };
    let mut all: Vec<Value> = vec![format!("{:016x}", p.model).into(), p.bone.into()];
    for v in [p.offset, p.rotation] {
        all.extend(v.unwrap_or_default().map(|v| Value::from(cut(v))));
    }
    all
}

/// Finer than anyone sees, and shorter than the number in full.
fn cut(v: f32) -> f64 {
    (f64::from(v) * 1000.0).round() / 1000.0
}

/// What a game's [`wear`] says: `None` when it makes no sense.
pub fn worn(args: &[Value]) -> Option<Option<Prop>> {
    if args.is_empty() {
        return Some(None);
    }
    let [model, bone, rest @ ..] = args else {
        return None;
    };
    let model = model.as_str().filter(|s| s.len() == 16)?;
    let numbers: Vec<f32> = rest
        .iter()
        .map(|v| v.as_f64().map(|v| v as f32))
        .collect::<Option<_>>()?;
    let [x, y, z, rx, ry, rz] = numbers[..] else {
        return None;
    };
    let prop = Prop {
        model: u64::from_str_radix(model, 16).ok()?,
        bone: u16::try_from(bone.as_u64()?).ok()?,
        offset: Some([x, y, z]),
        rotation: Some([rx, ry, rz]),
    };
    prop.bounded().then_some(Some(prop))
}

/// The server to a game: whose, then as [`wear`].
pub fn told(who: u32, bag: Option<Prop>) -> Vec<Value> {
    [who.into()].into_iter().chain(wear(bag)).collect()
}

/// What the server's [`told`] says.
pub fn heard(args: &[Value]) -> Option<(u32, Option<Prop>)> {
    let who = u32::try_from(args.first()?.as_u64()?).ok()?;
    Some((who, worn(&args[1..])?))
}

#[test]
fn a_bag_reads_as_it_was_said() {
    let bag = Prop {
        model: 0xcc8b_2ec5_037e_818d,
        bone: 24,
        offset: Some([0.1, -0.25, 0.125]),
        rotation: Some([90.0, -179.5, 0.0]),
    };
    assert_eq!(heard(&told(7, Some(bag))), Some((7, Some(bag))));
    assert_eq!(heard(&told(7, None)), Some((7, None)));
    assert_eq!(heard(&[]), None);
    let mut far = wear(Some(bag));
    far[3] = 2.0.into();
    assert_eq!(worn(&far), None, "nobody wears it that far off");
    assert_eq!(worn(&wear(Some(bag))[..7]), None);
    let mut bad = wear(Some(bag));
    bad[0] = "xyz".into();
    assert_eq!(worn(&bad), None);
}
