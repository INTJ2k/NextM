//! What `explosion.add` takes, on the server and in a game alike, and FiveM's explosion
//! types as this game's kinds.

use mlua::{Table, Value};

/// FiveM's explosion types (`eExplosionTag`) whose kind in this game is known, by name:
/// GRENADE, STICKYBOMB, MOLOTOV and FLASHGRENADE. The game's kinds 0, 1, 2 and 53 were seen to
/// be these in the game (`ADD_EXPLOSION` in `ours.json`). No other type has a known kind: not
/// checked.
pub const FIVEM_KINDS: [(i64, u8); 4] = [(0, 0), (2, 1), (3, 2), (78, 53)];

/// The largest damage scale and camera shake a script may ask for.
pub const MOST: f32 = 4.0;
/// The farthest from the middle of the world (m) a blast may be, on each axis.
pub const WORLD: f32 = 100_000.0;

/// This game's kind for FiveM's explosion type `t`, if it is known.
pub fn fivem_kind(t: i64) -> Option<u8> {
    FIVEM_KINDS.iter().find(|(f, _)| *f == t).map(|(_, k)| *k)
}

/// A blast a script asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Asked {
    pub at: [f32; 3],
    /// The game's own kind.
    pub kind: u8,
    /// The damage scale where it is made (1: the kind's own).
    pub damage: f32,
    pub audible: bool,
    pub invisible: bool,
    pub shake: f32,
    /// The zone (FiveM's routing bucket) it is shown in: the server's only.
    pub zone: u32,
}

/// What `name(at, kind, opts)` asks for. `at` is `{x =, y =, z =}` (a `vector3` too), `kind`
/// the game's kind (0 to 255), `opts` any of `audible`, `invisible` and `shake`, and
/// `damage` in a game or `zone` on the server. Anything else raises.
pub fn asked(
    name: &str,
    server: bool,
    at: &Value,
    kind: &Value,
    opts: Option<&Table>,
) -> mlua::Result<Asked> {
    let fail = |why: &str| mlua::Error::runtime(format!("{name}: {why}"));
    let Value::Table(at) = at else {
        return Err(fail("the place is {x = , y = , z = }"));
    };
    let mut place = [0.0; 3];
    for (i, k) in ["x", "y", "z"].into_iter().enumerate() {
        place[i] = number(&at.get::<Value>(k)?)
            .filter(|v| v.abs() <= f64::from(WORLD))
            .ok_or_else(|| fail("the place is {x = , y = , z = }, each within 100000"))?
            as f32;
    }
    let kind = number(kind)
        .filter(|k| k.fract() == 0.0 && (0.0..=255.0).contains(k))
        .ok_or_else(|| fail("the kind is the game's, a whole number 0 to 255"))?
        as u8;
    let mut out = Asked {
        at: place,
        kind,
        damage: 1.0,
        audible: true,
        invisible: false,
        shake: 1.0,
        zone: 0,
    };
    let Some(opts) = opts else { return Ok(out) };
    for pair in opts.clone().pairs::<Value, Value>() {
        let (key, value) = pair?;
        let key = match &key {
            Value::String(s) => s.to_str()?.to_owned(),
            _ => return Err(fail("an option's name is text")),
        };
        let flag = |what: &str| match value {
            Value::Boolean(b) => Ok(b),
            _ => Err(fail(&format!("{what} is true or false"))),
        };
        let scale = |what: &str| {
            number(&value)
                .filter(|v| (0.0..=f64::from(MOST)).contains(v))
                .map(|v| v as f32)
                .ok_or_else(|| fail(&format!("{what} is 0 to 4")))
        };
        match key.as_str() {
            "audible" => out.audible = flag("audible")?,
            "invisible" => out.invisible = flag("invisible")?,
            "shake" => out.shake = scale("shake")?,
            "damage" if !server => out.damage = scale("damage")?,
            "zone" if server => {
                out.zone = number(&value)
                    .filter(|z| z.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(z))
                    .ok_or_else(|| fail("zone is a whole number from 0"))?
                    as u32;
            }
            _ => {
                let known = if server {
                    "audible, invisible, shake and zone"
                } else {
                    "audible, invisible, shake and damage"
                };
                return Err(fail(&format!("no option {key} (there are {known})")));
            }
        }
    }
    Ok(out)
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) if n.is_finite() => Some(*n),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_known_fivem_types_have_a_kind() {
        assert_eq!(fivem_kind(0), Some(0), "grenade");
        assert_eq!(fivem_kind(2), Some(1), "sticky bomb");
        assert_eq!(fivem_kind(3), Some(2), "molotov");
        assert_eq!(fivem_kind(78), Some(53), "flash grenade");
        for t in [-1, 1, 4, 7, 29, 53, 83] {
            assert_eq!(fivem_kind(t), None, "{t}: not checked");
        }
    }

    #[test]
    fn a_scripts_blast_is_read_and_checked() {
        let lua = mlua::Lua::new();
        let read = |side: bool, code: &str| -> mlua::Result<Asked> {
            let (at, kind, opts): (Value, Value, Option<Table>) = lua.load(code).eval()?;
            asked("explosion.add", side, &at, &kind, opts.as_ref())
        };
        let plain = read(false, "return {x = 1, y = 2.5, z = -3}, 1").unwrap();
        assert_eq!(
            plain,
            Asked {
                at: [1.0, 2.5, -3.0],
                kind: 1,
                damage: 1.0,
                audible: true,
                invisible: false,
                shake: 1.0,
                zone: 0
            }
        );
        let all = read(false, "return {x = 0, y = 0, z = 0}, 53, {audible = false, invisible = true, shake = 0.5, damage = 0}").unwrap();
        assert_eq!(
            (all.audible, all.invisible, all.shake, all.damage),
            (false, true, 0.5, 0.0)
        );
        assert_eq!(
            read(true, "return {x = 0, y = 0, z = 0}, 2, {zone = 7}")
                .unwrap()
                .zone,
            7
        );
        for (side, code, says) in [
            (false, "return 1, 1", "the place is"),
            (false, "return {x = 1, y = 2}, 1", "the place is"),
            (false, "return {x = 0/0, y = 2, z = 3}, 1", "the place is"),
            (
                false,
                "return {x = 200000, y = 2, z = 3}, 1",
                "within 100000",
            ),
            (false, "return {x = 1, y = 2, z = 3}, 256", "0 to 255"),
            (false, "return {x = 1, y = 2, z = 3}, 1.5", "0 to 255"),
            (
                false,
                "return {x = 1, y = 2, z = 3}, 1, {shake = 5}",
                "shake is 0 to 4",
            ),
            (
                false,
                "return {x = 1, y = 2, z = 3}, 1, {audible = 1}",
                "audible is true or false",
            ),
            (
                false,
                "return {x = 1, y = 2, z = 3}, 1, {zone = 1}",
                "no option zone",
            ),
            (
                true,
                "return {x = 1, y = 2, z = 3}, 1, {damage = 1}",
                "no option damage",
            ),
            (
                true,
                "return {x = 1, y = 2, z = 3}, 1, {zone = -1}",
                "zone is a whole number",
            ),
        ] {
            let e = read(side, code).unwrap_err().to_string();
            assert!(
                e.contains("explosion.add: ") && e.contains(says),
                "{code}: {e}"
            );
        }
    }
}
