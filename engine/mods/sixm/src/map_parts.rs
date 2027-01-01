//! The game's own parts near the player, by model key: what a map file's
//! `hide` entry can take out (`mod sixm parts`).
//!
//! The parts come from the spatial query the game's model hide runs over its
//! sphere (title+0x637630, called as title+0x2761C20 calls it), with a callback
//! of ours that reads each part's model key the way the hide's own callback
//! does (`[part+20h]+60h`) and its type (`[part+B4h] >> 1 & 31`). Where a part
//! stands is read from its transform (`[part+38h]+90h`, else `[part+F0h]`),
//! found by scanning the parts of a pier against the query's sphere
//! (2026-12-17); a place that does not read as one is left out.

use crate::game_notice::{Code, holds};
use crate::pool;
use larp_mod_api::natives as n;
use larp_mod_api::{Args, Mod, Vector3, game};
use std::sync::Mutex;

const QUERY: Code = Code { rva: 0x63_7630, bytes: "E9 0B 00 00 00 CC" };
const QUERY_BODY: Code = Code { rva: 0x63_7640, bytes: "56 57 53 48 83 EC 50" };
/// The hide's own callback: the part layout we read is the one it reads.
const HIDE_CALLBACK: Code = Code { rva: 0x276_1CE0, bytes: "41 57 41 56 41 55 41 54 56 57 55 53 48 83 EC 28 48 85 C9" };
/// A table the hide passes to the query.
const QUERY_TABLE: usize = 0xAAD_4060;
/// The most parts one query keeps.
const MOST: usize = 4096;
/// The largest sphere asked about (m).
pub const MOST_RADIUS: f32 = 50.0;

/// One part of the game's own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub model: u64,
    /// 12: the map's own parts (posts, signs, piers); others the game's own
    /// types (the player's own body among them).
    pub kind: u32,
    pub pos: Option<[f32; 3]>,
}

#[repr(C, align(16))]
struct Shape {
    min: [f32; 4],
    max: [f32; 4],
    sphere: [f32; 4],
    rest: [u64; 8],
}

struct Seen {
    parts: Vec<usize>,
}

extern "win64" fn seen(part: usize, ctx: *mut Seen) -> u8 {
    if part != 0 && !ctx.is_null() {
        // SAFETY: ctx is the Seen that `near` passed to the query, alive for its call.
        let s = unsafe { &mut *ctx };
        if s.parts.len() < MOST {
            s.parts.push(part);
        }
    }
    1
}

/// Whether this build's query is where it is expected.
pub fn supported() -> bool {
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| pool::title().is_some() && [&QUERY, &QUERY_BODY, &HIDE_CALLBACK].into_iter().all(holds))
}

fn read<T: Copy>(at: usize) -> Option<T> {
    // SAFETY: checked readable first.
    pool::readable(at, std::mem::size_of::<T>()).then(|| unsafe { (at as *const T).read_unaligned() })
}

fn place_of(part: usize, center: [f32; 3], r: f32) -> Option<[f32; 3]> {
    let plausible = |v: [f32; 3]| v.iter().all(|x| x.is_finite() && x.abs() > 0.01) && dist(v, center) <= r + 300.0;
    [(0x38, 0x90), (0xF0, 0x0)].into_iter().find_map(|(ptr_at, off)| {
        let t: usize = read(part + ptr_at)?;
        (t > 0x1_0000).then_some(())?;
        let v: [f32; 3] = read(t + off)?;
        plausible(v).then_some(v)
    })
}

pub(crate) fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The game's own parts that reach into the sphere. `None` on a build whose
/// query is not where it is expected.
pub fn near(center: [f32; 3], r: f32) -> Option<Vec<Part>> {
    if !supported() || !center.iter().all(|x| x.is_finite()) || !(0.1..=MOST_RADIUS).contains(&r) {
        return None;
    }
    let mut seen_parts = Seen { parts: Vec::new() };
    let mut shape = Shape {
        min: [center[0] - r, center[1] - r, center[2] - r, 0.0],
        max: [center[0] + r, center[1] + r, center[2] + r, 0.0],
        sphere: [center[0], center[1], center[2], r],
        rest: [0, 0, 0, 0, 0, 0, 0, 0x1_0000_0000],
    };
    type Query = extern "win64" fn(*mut Shape, extern "win64" fn(usize, *mut Seen) -> u8, *mut Seen, u32, usize, u32, u32, u32, u32) -> usize;
    pool::with_native_lock(|base| {
        // SAFETY: the build-checked query, called with the arguments the model hide
        // passes it (title+0x2761C20), under the lock natives run under.
        unsafe {
            let query: Query = std::mem::transmute(base + QUERY.rva);
            query(&raw mut shape, seen, &raw mut seen_parts, 0x1012, base + QUERY_TABLE, 3, 3, 2, 0x20);
        }
        seen_parts
            .parts
            .iter()
            .filter_map(|&part| {
                let info: usize = read(part + 0x20)?;
                let model: u64 = if info == 0 { 0 } else { read(info + 0x60)? };
                let kind = (read::<u32>(part + 0xB4)? >> 1) & 31;
                (model != 0).then(|| Part { model, kind, pos: place_of(part, center, r) })
            })
            .collect()
    })
}

/// One line per model, nearest first: how many, its kind, the nearest place.
pub(crate) fn summary(parts: &[Part], center: [f32; 3]) -> Vec<(u64, u32, usize, Option<([f32; 3], f32)>)> {
    let mut by: Vec<(u64, u32, usize, Option<([f32; 3], f32)>)> = Vec::new();
    for p in parts {
        let at = p.pos.map(|v| (v, dist(v, center)));
        match by.iter_mut().find(|b| b.0 == p.model) {
            Some(b) => {
                b.2 += 1;
                if at.is_some_and(|(_, d)| b.3.is_none_or(|(_, bd)| d < bd)) {
                    b.3 = at;
                }
            }
            None => by.push((p.model, p.kind, 1, at)),
        }
    }
    by.sort_by(|a, b| a.3.map_or(f32::MAX, |x| x.1).total_cmp(&b.3.map_or(f32::MAX, |x| x.1)).then(a.0.cmp(&b.0)));
    by
}

fn kind_name(kind: u32) -> String {
    match kind {
        12 => "map part".into(),
        k => format!("type {k}"),
    }
}

/// The hide `parts hide` put up, to take back.
static TRIED: Mutex<Option<(u64, [f32; 3], f32)>> = Mutex::new(None);

fn hide(m: &Mod, model: u64, pos: [f32; 3], r: f32, on: bool) {
    let args = Args::new().vector(Vector3::new(pos[0], pos[1], pos[2])).float(r).u64(model).int(0);
    m.call(if on { n::CREATE_MODEL_HIDE_EXCLUDING_SCRIPT_OBJECTS } else { n::REMOVE_MODEL_HIDE }, &args);
}

/// `mod sixm parts [radius]` | `parts hide <key> [radius]` | `parts show`.
pub fn command(m: &Mod, words: &[&str]) -> String {
    let me = || game::player_ped(m).and_then(|p| game::coords(m, p)).map(|v| [v.x, v.y, v.z]);
    let radius = |w: Option<&&str>, default: f32| w.map_or(Some(default), |w| w.parse::<f32>().ok().filter(|r| (0.1..=MOST_RADIUS).contains(r)));
    match words {
        ["show", ..] => match TRIED.lock().unwrap_or_else(|e| e.into_inner()).take() {
            Some((model, pos, r)) => {
                hide(m, model, pos, r, false);
                format!("parts: {model:016x} back")
            }
            None => "parts: nothing hidden".into(),
        },
        ["hide", key, rest @ ..] => {
            let Some(model) = key.strip_prefix("0x").or(Some(key)).and_then(|k| u64::from_str_radix(k, 16).ok()).filter(|&k| k != 0) else {
                return "parts hide <16-hex key> [radius 0.1-50, default 5]".into();
            };
            let (Some(r), Some(pos)) = (radius(rest.first(), 5.0), me()) else { return "parts hide <16-hex key> [radius 0.1-50, default 5]".into() };
            let mut tried = TRIED.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((old, at, or)) = tried.take() {
                hide(m, old, at, or, false);
            }
            hide(m, model, pos, r, true);
            *tried = Some((model, pos, r));
            format!("parts: {model:016x} hidden within {r} m of you until `parts show` (or it streams out and in)")
        }
        rest => {
            let Some(r) = radius(rest.first(), 5.0) else { return "parts [radius 0.1-50, default 5] | parts hide <key> [radius] | parts show".into() };
            let Some(pos) = me() else { return "parts: no player".into() };
            let Some(parts) = near(pos, r) else { return "parts: not on this game build".into() };
            let lines = summary(&parts, pos);
            let mut out = vec![format!("parts: {} within {r} m, {} models", parts.len(), lines.len())];
            for (model, kind, count, at) in lines.iter().take(40) {
                let place = at.map_or("place unknown".into(), |(v, d)| format!("{d:.1} m away at [{:.2}, {:.2}, {:.2}]", v[0], v[1], v[2]));
                out.push(format!("  0x{model:016x} {} x{count}, {place}", kind_name(*kind)));
            }
            if let Some((model, _, _, Some((v, _)))) = lines.iter().find(|l| l.1 == 12 && l.3.is_some()) {
                out.push(format!(
                    "a hide entry for the nearest map part: {{\"model\":\"0x{model:016x}\",\"pos\":[{:.2},{:.2},{:.2}],\"radius\":1}}",
                    v[0], v[1], v[2]
                ));
            }
            out.join("\n")
        }
    }
}

/// Leaving or unloading: a part `parts hide` took out comes back, and so does
/// every part a script hid (`world.hide`); the scripts that are still running
/// hide them again with their next call.
pub fn clear(m: &Mod) {
    if let Some((model, pos, r)) = TRIED.lock().unwrap_or_else(|e| e.into_inner()).take() {
        hide(m, model, pos, r, false);
    }
    let all = std::mem::take(&mut *SCRIPT.lock().unwrap_or_else(|e| e.into_inner()));
    for h in all.into_iter().filter(|h| h.made.is_some()) {
        hide(m, h.model, h.pos, h.r, false);
    }
}

// ---------------------------------------------------------------------------
// Hides a script keeps (`world.hide` / `world.unhide`): what a map file's
// `hide` entry does, at any time, for a house a player clears of the game's
// own furniture. Kept up like a map file's: made while the player is within
// [`SCRIPT_RANGE`] of the sphere, made again every 2 s for parts that streamed
// in since, taken back past it.

/// The most hides all scripts keep in this game at once (map files keep theirs apart).
pub const SCRIPT_MOST: usize = 1024;
/// The largest sphere a script hides (m), as a map file's.
pub const SCRIPT_RADIUS: f32 = 25.0;
/// A script's hide is kept while the player is this close to its sphere (m).
const SCRIPT_RANGE: f32 = 500.0;
/// The most hides made or taken back in one tick.
const SCRIPT_A_TICK: usize = 32;

#[derive(Clone, Debug, PartialEq)]
struct ScriptHide {
    owner: String,
    id: String,
    model: u64,
    pos: [f32; 3],
    r: f32,
    made: Option<std::time::Instant>,
}

static SCRIPT: Mutex<Vec<ScriptHide>> = Mutex::new(Vec::new());

/// A script's hide checked: model key, place and radius.
pub(crate) fn script_spec(model: &str, pos: [f64; 3], r: f64) -> Result<(u64, [f32; 3], f32), &'static str> {
    let model = model
        .strip_prefix("0x")
        .filter(|k| k.len() == 16)
        .and_then(|k| u64::from_str_radix(k, 16).ok())
        .filter(|&k| k != 0)
        .ok_or("world.hide: model is \"0x\" and 16 hex digits")?;
    if !pos.iter().all(|v| v.is_finite() && v.abs() <= 100_000.0) {
        return Err("world.hide: x, y and z are numbers within 100000");
    }
    if !(r.is_finite() && (0.1..=f64::from(SCRIPT_RADIUS)).contains(&r)) {
        return Err("world.hide: radius is from 0.1 to 25");
    }
    Ok((model, [pos[0] as f32, pos[1] as f32, pos[2] as f32], r as f32))
}

/// `world.hide(id, spec)`: kept (or changed) for `owner`. The same values again do nothing.
pub(crate) fn script_hide(m: &Mod, owner: &str, id: &str, model: u64, pos: [f32; 3], r: f32) -> Result<(), &'static str> {
    let mut all = SCRIPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(h) = all.iter_mut().find(|h| h.owner == owner && h.id == id) {
        if h.model == model && h.pos == pos && h.r == r {
            return Ok(());
        }
        if h.made.is_some() {
            hide(m, h.model, h.pos, h.r, false);
        }
        (h.model, h.pos, h.r, h.made) = (model, pos, r, None);
        return Ok(());
    }
    if all.len() >= SCRIPT_MOST {
        return Err("world.hide: this game keeps 1024 script hides at most");
    }
    all.push(ScriptHide { owner: owner.to_owned(), id: id.to_owned(), model, pos, r, made: None });
    Ok(())
}

/// `world.unhide(id)`: the parts come back. Whether it was there.
pub(crate) fn script_unhide(m: &Mod, owner: &str, id: &str) -> bool {
    let mut all = SCRIPT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(i) = all.iter().position(|h| h.owner == owner && h.id == id) else { return false };
    let h = all.remove(i);
    if h.made.is_some() {
        hide(m, h.model, h.pos, h.r, false);
    }
    true
}

/// A resource stops: its hides go.
pub(crate) fn script_release(m: &Mod, owner: &str) {
    let mut all = SCRIPT.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|h| {
        if h.owner != owner {
            return true;
        }
        if h.made.is_some() {
            hide(m, h.model, h.pos, h.r, false);
        }
        false
    });
}

/// Each tick: the hides near the player made (and made again), the far ones taken back.
pub(crate) fn script_keep(m: &Mod, now: std::time::Instant) {
    let mut all = SCRIPT.lock().unwrap_or_else(|e| e.into_inner());
    if all.is_empty() {
        return;
    }
    let Some(me) = game::player_ped(m).and_then(|p| game::coords(m, p)).map(|v| [v.x, v.y, v.z]) else { return };
    let mut budget = SCRIPT_A_TICK;
    for h in all.iter_mut() {
        if budget == 0 {
            break;
        }
        let near = dist(me, h.pos) <= SCRIPT_RANGE + h.r;
        match crate::map_objects::hide_step(h.made, near, now) {
            crate::map_objects::HideStep::Nothing => continue,
            crate::map_objects::HideStep::Apply => {
                hide(m, h.model, h.pos, h.r, true);
                h.made = Some(now);
            }
            crate::map_objects::HideStep::Refresh => {
                hide(m, h.model, h.pos, h.r, false);
                hide(m, h.model, h.pos, h.r, true);
                h.made = Some(now);
            }
            crate::map_objects::HideStep::Withdraw => {
                hide(m, h.model, h.pos, h.r, false);
                h.made = None;
            }
        }
        budget -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_hide_is_checked() {
        assert!(script_spec("0x00000000000000ff", [1.0, 2.0, 3.0], 0.4).is_ok());
        assert!(script_spec("00000000000000ff", [1.0, 2.0, 3.0], 0.4).is_err());
        assert!(script_spec("0x0000000000000000", [1.0, 2.0, 3.0], 0.4).is_err());
        assert!(script_spec("0x00000000000000ff", [f64::NAN, 2.0, 3.0], 0.4).is_err());
        assert!(script_spec("0x00000000000000ff", [1.0, 2.0, 3.0], 30.0).is_err());
        assert_eq!(script_spec("0x00000000000000FF", [1.0, 2.0, 3.0], 1.0).map(|s| s.0), Ok(255));
    }

    #[test]
    fn parts_are_summed_by_model_nearest_first() {
        let c = [0.0, 0.0, 0.0];
        let parts = [
            Part { model: 2, kind: 12, pos: Some([10.0, 0.0, 0.0]) },
            Part { model: 1, kind: 12, pos: Some([3.0, 0.0, 0.0]) },
            Part { model: 2, kind: 12, pos: Some([2.0, 0.0, 0.0]) },
            Part { model: 3, kind: 4, pos: None },
        ];
        let s = summary(&parts, c);
        assert_eq!(s.iter().map(|l| (l.0, l.2)).collect::<Vec<_>>(), vec![(2, 2), (1, 1), (3, 1)]);
        assert_eq!(s[0].3.map(|x| x.1), Some(2.0));
        assert_eq!(s[2].3, None);
    }
}
