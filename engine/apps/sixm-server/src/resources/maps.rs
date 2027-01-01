//! Public, inert map data. Validation is not permission to call a native.
use super::{Manifest, Vm};
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

// No count of map files or entries per resource: the bundle bounds them all
// ([`larp_net::proto::MAX_BUNDLE`]), checked once the bundle is made.
const MAX_BYTES: usize = larp_net::proto::MAX_BUNDLE;
const MAX_ENTRIES: usize = usize::MAX;
// Lights are the one entry a game goes through every frame (to find the ones near the player),
// so a resource has a count of them. A bigger map is cut into resources by area.
const MAX_LIGHTS: usize = 4096;
// A light's limits are `light.set`'s (range, intensity) and the game's own draw distance for
// objects (distance); the client takes the same.
const MAX_RANGE: f64 = 50.0;
const MAX_INTENSITY: f64 = 20.0;
const MAX_DISTANCE: f64 = 500.0;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Map {
    version: u8,
    #[serde(default)]
    objects: Vec<Object>,
    #[serde(default)]
    hide: Vec<Hide>,
    #[serde(default)]
    lights: Vec<Light>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Object {
    model: String,
    pos: [f64; 3],
    rotation: [f64; 3],
    solid: bool,
    frozen: bool,
    /// How near a player must be for the object to be made. A far placement (`lod_of`) gives
    /// `lod_distance` instead, so games from before far placements skip its map file.
    #[serde(default)]
    distance: Option<f64>,
    #[serde(default)]
    lod_distance: Option<f64>,
    /// A far placement: the positions of the placements it stands in for (docs/modding/maps.md).
    #[serde(default)]
    lod_of: Option<Vec<[f64; 3]>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Hide {
    model: String,
    pos: [f64; 3],
    radius: f64,
}

/// A point light. Only these: no direction, cone or shadow (`deny_unknown_fields` refuses them).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Light {
    pos: [f64; 3],
    colour: [f64; 3],
    range: Option<f64>,
    intensity: Option<f64>,
    distance: Option<f64>,
}

fn place(pos: [f64; 3]) -> Result<(), &'static str> {
    if !pos.iter().all(|v| v.abs() <= 100_000.0) {
        return Err("pos components must be within +/-100000 m");
    }
    Ok(())
}

fn location(model: &str, pos: [f64; 3]) -> Result<(), &'static str> {
    let hash = model.strip_prefix("0x")
        .filter(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|s| u64::from_str_radix(s, 16).ok());
    if hash.is_none_or(|h| h == 0) {
        return Err("model must be a nonzero 0x + 16 hex digit string, or a model name of this resource");
    }
    place(pos)
}

/// [`validate_lit`] with a resource's whole light budget: one file on its own. Kept for the
/// tests that check a file's objects and hides, which take no lights into account.
#[cfg(test)]
fn validate(text: &str, remaining: usize) -> Result<usize, String> {
    validate_lit(text, remaining, &mut { MAX_LIGHTS })
}

/// The entries of the map in `text` (objects, hides and lights); `lights` is how many more lights
/// the resource may hold, and has this file's taken off.
fn validate_lit(text: &str, remaining: usize, lights: &mut usize) -> Result<usize, String> {
    let map: Map = serde_json::from_str(text).map_err(|e| e.to_string())?;
    // serde also accepts positional arrays for structs. Require named JSON
    // objects on the wire, but retain the typed parse above for duplicate keys.
    let shape: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if !shape.is_object() || ["objects", "hide", "lights"].iter().any(|key|
        shape[*key].as_array().is_some_and(|rows| rows.iter().any(|row| !row.is_object()))) {
        return Err("map and entries must be JSON objects".into());
    }
    // A light's `range`, `intensity` and `distance` are numbers or left out. Not null: the typed
    // parse takes that for left out, and a game does not.
    if shape["lights"].as_array().into_iter().flatten().any(|row|
        ["range", "intensity", "distance"].iter().any(|k| row.get(*k).is_some_and(|v| !v.is_number()))) {
        return Err("lights: range, intensity and distance are numbers".into());
    }
    if map.version != 1 {
        return Err("expected map version 1".into());
    }
    let count = map.objects.len() + map.hide.len() + map.lights.len();
    if count == 0 || count > remaining {
        return Err("expected at least one entry".into());
    }
    for (i, o) in map.objects.iter().enumerate() {
        let _ = (o.solid, o.frozen); // Both are required booleans; neither is applied here.
        location(&o.model, o.pos).map_err(|e| format!("objects[{i}]: {e}"))?;
        if !o.rotation.iter().all(|v| v.abs() <= 360.0) {
            return Err(format!("objects[{i}]: rotation must be within +/-360 degrees"));
        }
        let (distance, most) = match (o.distance, o.lod_distance, &o.lod_of) {
            (Some(d), None, None) => (d, sixm_script::content::DISTANCE_MOST),
            (None, Some(d), Some(of)) => {
                if of.is_empty() || of.len() > sixm_script::content::LOD_OF_MOST {
                    return Err(format!("objects[{i}]: lod_of lists 1..{} positions", sixm_script::content::LOD_OF_MOST));
                }
                if !of.iter().all(|p| p.iter().all(|v| v.abs() <= 100_000.0)) {
                    return Err(format!("objects[{i}]: lod_of positions must be within +/-100000 m"));
                }
                if o.solid {
                    return Err(format!("objects[{i}]: a far placement (lod_of) is \"solid\": false"));
                }
                (d, sixm_script::content::LOD_DISTANCE_MOST)
            }
            _ => return Err(format!("objects[{i}]: give distance, or lod_distance with lod_of")),
        };
        if !(1.0..=most).contains(&distance) {
            let what = if o.lod_of.is_some() { "lod_distance" } else { "distance" };
            return Err(format!("objects[{i}]: {what} must be 1..{most} m"));
        }
    }
    for (i, h) in map.hide.iter().enumerate() {
        location(&h.model, h.pos).map_err(|e| format!("hide[{i}]: {e}"))?;
        if !(0.1..=25.0).contains(&h.radius) {
            return Err(format!("hide[{i}]: radius must be 0.1..25 m"));
        }
    }
    if map.lights.len() > *lights {
        return Err(format!("lights: at most {MAX_LIGHTS} lights in all of a resource's map files"));
    }
    *lights -= map.lights.len();
    for (i, l) in map.lights.iter().enumerate() {
        place(l.pos).map_err(|e| format!("lights[{i}]: {e}"))?;
        if !l.colour.iter().all(|c| c.fract() == 0.0 && (0.0..=255.0).contains(c)) {
            return Err(format!("lights[{i}]: colour must be [r, g, b], each a whole number 0..255"));
        }
        for (what, value, most) in [("range", l.range, MAX_RANGE), ("intensity", l.intensity, MAX_INTENSITY)] {
            if value.is_some_and(|v| !(v > 0.0 && v <= most)) {
                return Err(format!("lights[{i}]: {what} must be above 0 and at most {most}"));
            }
        }
        if l.distance.is_some_and(|d| !(1.0..=MAX_DISTANCE).contains(&d)) {
            return Err(format!("lights[{i}]: distance must be 1..{MAX_DISTANCE} m"));
        }
    }
    Ok(count)
}

/// Refuses far placements whose links lead back to themselves, across all of a resource's map
/// files: a far placement may stand in for far placements (a district's for its blocks'), but
/// never, through any chain, for itself. Positions are matched as games match them (as f32).
fn no_far_cycle<'a>(texts: impl IntoIterator<Item = &'a str>) -> Result<(), String> {
    let key = |p: [f64; 3]| p.map(|v| (v as f32).to_bits());
    let mut far: Vec<([u32; 3], Vec<[u32; 3]>)> = Vec::new();
    for text in texts {
        let map: Map = serde_json::from_str(text).map_err(|e| e.to_string())?;
        far.extend(map.objects.into_iter().filter_map(|o| o.lod_of.map(|of| (key(o.pos), of.into_iter().map(key).collect()))));
    }
    if far.is_empty() {
        return Ok(());
    }
    let mut at: std::collections::HashMap<[u32; 3], Vec<usize>> = std::collections::HashMap::new();
    for (i, (pos, _)) in far.iter().enumerate() {
        at.entry(*pos).or_default().push(i);
    }
    let next = |i: usize| -> Vec<usize> {
        let mut out: Vec<usize> = far[i].1.iter().filter_map(|q| at.get(q)).flatten().copied().collect();
        out.sort_unstable();
        out.dedup();
        out
    };
    // Iterative depth-first search: 1 on the path, 2 done.
    let mut mark = vec![0u8; far.len()];
    for start in 0..far.len() {
        if mark[start] != 0 { continue; }
        mark[start] = 1;
        let mut stack = vec![(start, next(start), 0usize)];
        while let Some((i, links, k)) = stack.last_mut() {
            if let Some(&j) = links.get(*k) {
                *k += 1;
                match mark[j] {
                    0 => { mark[j] = 1; let n = next(j); stack.push((j, n, 0)); }
                    1 => {
                        let p = far[j].0.map(f32::from_bits);
                        return Err(format!("far placements' lod_of links make a loop (through the far placement at {p:?}): \
                                            a far placement may not stand in for itself"));
                    }
                    _ => {}
                }
            } else {
                mark[*i] = 2;
                stack.pop();
            }
        }
    }
    Ok(())
}

/// `text` with every entry's model that is one of `names` given its key; unchanged when none is.
/// A model that is neither a key nor one of the names is left for [`validate`] to refuse.
fn resolve(text: &str, names: &BTreeMap<String, u64>) -> Result<String, String> {
    if names.is_empty() {
        return Ok(text.to_owned());
    }
    let mut v: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut changed = false;
    for list in ["objects", "hide"] {
        let Some(rows) = v.get_mut(list).and_then(|r| r.as_array_mut()) else { continue };
        for row in rows {
            let Some(model) = row.get_mut("model") else { continue };
            if let Some(key) = model.as_str().and_then(|n| names.get(n)) {
                *model = serde_json::Value::String(format!("0x{key:016x}"));
                changed = true;
            }
        }
    }
    Ok(if changed { v.to_string() } else { text.to_owned() })
}

/// The resource's map files, as every player's game gets them. `names`: the resource's model
/// names ([`super::models::load`]), which map entries may use for a model.
pub(super) fn load(dir: &Path, m: &Manifest, names: &BTreeMap<String, u64>) -> Result<BTreeMap<String, String>, String> {
    // Adding maps to a server-only resource must not publish its other files.
    if !m.maps.is_empty() && m.client_scripts.is_empty() && m.ui_page.is_none() && !m.files.is_empty() {
        return Err("a maps-only client bundle cannot also declare files".into());
    }
    let mut paths = HashSet::new();
    for p in &m.maps {
        if !p.starts_with("maps/") || !p.ends_with(".map.json") || !sixm_script::nui::valid_path(p) {
            return Err(format!("expected maps/<name>.map.json, got {p:?}"));
        }
        if !paths.insert(p.to_ascii_lowercase()) || m.files.iter()
            .chain(&m.server_scripts).chain(&m.client_scripts).chain(&m.ui_page)
            .any(|s| s.replace('\\', "/").eq_ignore_ascii_case(p)) {
            return Err(format!("{p}: duplicate map or already declared elsewhere"));
        }
    }
    let mut files = BTreeMap::new();
    let mut remaining = MAX_BYTES;
    let mut entries = MAX_ENTRIES;
    let mut lights = MAX_LIGHTS;
    for p in &m.maps {
        let bytes = super::bounded_file(dir, p, remaining, "maps exceed a resource's client files (24 MiB)")
            .map_err(|e| format!("{p}: {e}"))?;
        remaining -= bytes.len();
        let text = String::from_utf8(bytes).map_err(|e| format!("{p}: {e}"))?;
        let text = resolve(&text, names).map_err(|e| format!("{p}: {e}"))?;
        entries -= validate_lit(&text, entries, &mut lights).map_err(|e| format!("{p}: {e}"))?;
        files.insert(p.clone(), text);
    }
    no_far_cycle(files.values().map(String::as_str))?;
    if files.values().map(String::len).sum::<usize>() > MAX_BYTES {
        return Err(format!("maps exceed {} MiB per resource once model names are keys", MAX_BYTES >> 20));
    }
    Ok(files)
}

// Bind only the bytes validated for this resource, never a filesystem lookup.
pub(super) fn bind(vm: &Vm, m: &Manifest, files: &BTreeMap<String, String>) -> Result<(), String> {
    if m.maps.is_empty() {
        return Ok(());
    }
    let maps: BTreeMap<_, _> = m.maps.iter().map(|p| (p.clone(), files[p].clone())).collect();
    vm.function("maps", "read", move |_, path: String| Ok(maps.get(&path).cloned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(text: &str, remaining: usize) -> Result<usize, String> {
        validate_lit(text, remaining, &mut { MAX_LIGHTS })
    }

    const DATA: &str = r#"{"version":1,
        "objects":[{"model":"0xffffffffffffffff","pos":[1,2,3],"rotation":[0,0,90],
                    "distance":150,"solid":true,"frozen":false}],
        "hide":[{"model":"0x0000000000000001","pos":[1,2,3],"radius":1}]}"#;

    fn far_row(pos: [f64; 3], of: &[[f64; 3]]) -> String {
        format!(r#"{{"model":"0x0000000000000001","pos":{pos:?},"rotation":[0,0,0],"solid":false,"frozen":true,"lod_distance":600,"lod_of":{of:?}}}"#)
    }

    #[test]
    fn far_placement_loops_are_refused_also_across_files() {
        let map = |rows: &[String]| format!(r#"{{"version":1,"objects":[{}]}}"#, rows.join(","));
        let near = r#"{"model":"0x0000000000000001","pos":[0.0,0.0,0.0],"rotation":[0,0,0],"solid":true,"frozen":true,"distance":150}"#.to_owned();
        // A chain is fine: a district's far one for its blocks', theirs for the near one.
        let chain = map(&[near.clone(), far_row([1., 0., 0.], &[[0., 0., 0.]]), far_row([2., 0., 0.], &[[1., 0., 0.]])]);
        assert_eq!(no_far_cycle([chain.as_str()]), Ok(()));
        // Itself, a pair, and a pair split over two files.
        let own = map(&[far_row([1., 0., 0.], &[[1., 0., 0.]])]);
        assert!(no_far_cycle([own.as_str()]).is_err());
        let pair = map(&[far_row([1., 0., 0.], &[[2., 0., 0.]]), far_row([2., 0., 0.], &[[1., 0., 0.]])]);
        assert!(no_far_cycle([pair.as_str()]).is_err());
        let (a, b) = (map(&[far_row([1., 0., 0.], &[[2., 0., 0.]])]), map(&[far_row([2., 0., 0.], &[[3., 0., 0.]]), far_row([3., 0., 0.], &[[1., 0., 0.]])]));
        assert!(validate(&a, 9).is_ok() && validate(&b, 9).is_ok(), "each file alone is well formed");
        assert!(no_far_cycle([a.as_str(), b.as_str()]).is_err());
    }

    #[test]
    fn null_and_absent_optional_keys_are_the_same() {
        let row = |rest: &str| format!(r#"{{"version":1,"objects":[{{"model":"0x0000000000000001","pos":[1,2,3],"rotation":[0,0,0],"solid":false,"frozen":true{rest}}}]}}"#);
        for ok in [r#","distance":150"#, r#","distance":150,"lod_of":null"#, r#","distance":150,"lod_distance":null,"lod_of":null"#,
                   r#","distance":null,"lod_distance":600,"lod_of":[[1,2,3]]"#, r#","lod_distance":600,"lod_of":[[1,2,3]]"#] {
            assert_eq!(validate(&row(ok), 9), Ok(1), "{ok}");
        }
        for bad in [r#","distance":null"#, r#","lod_distance":600,"lod_of":null"#, r#","distance":null,"lod_of":[[1,2,3]]"#] {
            assert!(validate(&row(bad), 9).is_err(), "{bad}");
        }
    }

    #[test]
    fn strict_schema_and_shared_entry_budget() {
        assert_eq!(check(DATA, 2), Ok(2));
        assert!(check(DATA, 1).is_err());
        assert!(check(r#"[1,[],[["0x0000000000000001",[0,0,0],1]]]"#, 1).is_err());
        for (from, to) in [
            ("ffffffffffffffff", "0000000000000000"),
            ("ffffffffffffffff", "1234"),
            ("\"0xffffffffffffffff\"", "18446744073709551615"),
            ("1,2,3", "1,2"),
            ("1,2,3", "1,2,100001"),
            ("90", "361"),
            ("150", "1e999"),
            ("150", "0"),
            ("true", "1"),
            ("false", "null"),
            ("\"radius\":1", "\"radius\":26"),
            ("\"version\":1", "\"version\":2"),
            ("\"version\":1", "\"version\":1,\"version\":1"),
            ("\"version\":1", "\"version\":1,\"script\":true"),
        ] {
            assert!(check(&DATA.replace(from, to), MAX_ENTRIES).is_err(), "{to}");
        }
    }

    #[test]
    fn only_a_far_placement_shows_from_past_1000_m() {
        let row = |rest: &str| format!(r#"{{"version":1,"objects":[{{"model":"0x0000000000000001","pos":[1,2,3],"rotation":[0,0,0],"solid":false,"frozen":true{rest}}}]}}"#);
        let check = |rest: &str| validate(&row(rest), 9);
        assert_eq!(check(r#","lod_distance":6000,"lod_of":[[4,5,6]]"#), Ok(1));
        assert_eq!(check(r#","lod_distance":6000.5,"lod_of":[[4,5,6]]"#), Err("objects[0]: lod_distance must be 1..6000 m".into()));
        assert_eq!(check(r#","distance":1000"#), Ok(1));
        assert_eq!(check(r#","distance":1001"#), Err("objects[0]: distance must be 1..1000 m".into()));
    }

    #[test]
    fn far_placements_give_lod_distance_and_lod_of() {
        let far = |rest: &str| format!(r#"{{"version":1,"objects":[{{"model":"0xffffffffffffffff","pos":[1,2,3],
            "rotation":[0,0,0],"solid":false,"frozen":true{rest}}}]}}"#);
        assert_eq!(check(&far(r#","lod_distance":900,"lod_of":[[1,2,3],[4,5,6]]"#), 9), Ok(1));
        for bad in [
            r#","lod_distance":900"#,                                  // no lod_of
            r#","lod_of":[[1,2,3]]"#,                                  // no distance at all
            r#","distance":900,"lod_of":[[1,2,3]]"#,                   // distance, not lod_distance
            r#","distance":150,"lod_distance":900,"lod_of":[[1,2,3]]"#,
            r#","lod_distance":900,"lod_of":[]"#,
            r#","lod_distance":6001,"lod_of":[[1,2,3]]"#,
            r#","lod_distance":900,"lod_of":[[1,2,300000]]"#,
            r#","lod_distance":900,"lod_of":[[1,2]]"#,
            r#","lod_distance":900,"lod_of":[[1,2,3]],"lod_level":1"#,
        ] {
            assert!(check(&far(bad), 9).is_err(), "{bad}");
        }
        let solid = far(r#","lod_distance":900,"lod_of":[[1,2,3]]"#).replace("\"solid\":false", "\"solid\":true");
        assert!(check(&solid, 9).unwrap_err().contains("solid"));
        let many = (0..=sixm_script::content::LOD_OF_MOST).map(|i| format!("[{i},0,0]")).collect::<Vec<_>>().join(",");
        assert!(check(&far(&format!(r#","lod_distance":900,"lod_of":[{many}]"#)), 9).is_err());
    }

    #[test]
    fn declarations_checked_before_io() {
        let path = "maps/demo.map.json";
        let mut m = Manifest { maps: vec![path.into(), "maps/Demo.map.json".into()], ..Default::default() };
        let dir = Path::new("missing");
        assert!(load(dir, &m, &BTreeMap::new()).unwrap_err().contains("duplicate"));
        m.maps.pop();
        m.files.push(path.into());
        assert!(load(dir, &m, &BTreeMap::new()).unwrap_err().contains("maps-only"));
        m.client_scripts.push("client.luau".into());
        assert!(load(dir, &m, &BTreeMap::new()).unwrap_err().contains("duplicate"));
        for p in ["../a.map.json", "maps/../a.map.json", "maps/a.json", "maps/CON.map.json"] {
            m.maps = vec![p.into()];
            assert!(load(dir, &m, &BTreeMap::new()).unwrap_err().contains("expected maps/"));
        }
    }

    #[test]
    fn any_number_of_map_files_and_entries() {
        let dir = std::env::temp_dir().join(format!("sixm-maps-many-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(dir.join("maps")).unwrap();
        // 40 map files (released games read 16), 40,000 entries in one (they read 32,768).
        let mut m = Manifest { maps: (0..40).map(|i| format!("maps/m{i}.map.json")).collect(), ..Default::default() };
        m.client_scripts.push("client.luau".into());
        let v: serde_json::Value = serde_json::from_str(DATA).unwrap();
        let row = v["objects"][0].clone();
        let mut big = v.clone();
        big["objects"] = serde_json::Value::Array(vec![row; 40_000]);
        big["hide"] = serde_json::Value::Array(vec![]);
        for (i, p) in m.maps.iter().enumerate() {
            std::fs::write(dir.join(p), if i == 0 { big.to_string() } else { DATA.to_owned() }).unwrap();
        }
        assert_eq!(load(&dir, &m, &BTreeMap::new()).unwrap().len(), 40);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn validated_bytes_are_bundled_as_data_only() {
        let dir = std::env::temp_dir().join(format!("sixm-maps-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::create_dir(dir.join("maps")).unwrap();
        let p = "maps/demo.map.json";
        let m: Manifest = toml::from_str(r#"maps = ["maps/demo.map.json"]"#).unwrap();
        let build = || super::super::client_bundle("demo", &dir, &m, None, &Default::default());
        std::fs::write(dir.join(p), DATA).unwrap();
        let bundle = build().unwrap();
        assert_eq!(bundle.files[p], DATA);
        assert!(bundle.is_whole() && bundle.scripts.is_empty());
        std::fs::write(dir.join(p), "{}").unwrap();
        assert!(build().unwrap_err().contains(p));
        // A map file past what released games read (4 MiB) is fine; past the bundle it is not.
        std::fs::write(dir.join(p), vec![b' '; MAX_BYTES + 1]).unwrap();
        assert!(build().unwrap_err().contains("24 MiB"));
        std::fs::remove_file(dir.join(p)).unwrap();
        std::fs::remove_dir(dir.join("maps")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn model_names_become_keys() {
        let names = BTreeMap::from([("my_bench".to_owned(), 0xb2u64)]);
        let text = DATA.replace("\"0xffffffffffffffff\"", "\"my_bench\"");
        let out = resolve(&text, &names).unwrap();
        assert!(out.contains("0x00000000000000b2") && !out.contains("my_bench"));
        assert!(check(&out, MAX_ENTRIES).is_ok());
        // An unknown name stays and is refused; without names the text is untouched.
        let unknown = DATA.replace("\"0xffffffffffffffff\"", "\"other\"");
        assert!(check(&resolve(&unknown, &names).unwrap(), MAX_ENTRIES).unwrap_err().contains("model name"));
        assert_eq!(resolve(DATA, &BTreeMap::new()).unwrap(), DATA);
    }

    const LIGHTS: &str = r#"{"version":1,
        "lights":[{"pos":[1,2,3],"colour":[255,128,0]},
                  {"pos":[4,5,6],"colour":[0,0,255],"range":50,"intensity":20,"distance":500}]}"#;

    #[test]
    fn a_map_of_only_lights_is_a_map() {
        assert_eq!(check(LIGHTS, MAX_ENTRIES), Ok(2));
        // Lights count as entries of the shared budget, and a map with none of any kind is refused.
        assert!(check(LIGHTS, 1).is_err());
        assert!(check(r#"{"version":1,"lights":[]}"#, MAX_ENTRIES).is_err());
        let with_both = DATA.replace("\"hide\"", r#""lights":[{"pos":[0,0,0],"colour":[1,2,3]}],"hide""#);
        assert_eq!(check(&with_both, MAX_ENTRIES), Ok(3));
    }

    #[test]
    fn every_light_rule_has_a_refusal() {
        let row = r#"{"pos":[1,2,3],"colour":[255,128,0]}"#;
        for (from, to, says) in [
            ("[1,2,3]", "[1,2]", "invalid length"),
            ("[1,2,3]", "[1,2,100001]", "lights[0]: pos"),
            ("[1,2,3]", r#"{"x":1}"#, "invalid type"),
            ("[255,128,0]", "[255,128]", "invalid length"),
            ("[255,128,0]", "[256,0,0]", "lights[0]: colour"),
            ("[255,128,0]", "[-1,0,0]", "lights[0]: colour"),
            ("[255,128,0]", "[1.5,0,0]", "lights[0]: colour"),
            ("[255,128,0]", "\"red\"", "invalid type"),
            ("\"range\":50", "\"range\":50.5", "lights[1]: range"),
            ("\"range\":50", "\"range\":0", "lights[1]: range"),
            ("\"range\":50", "\"range\":-1", "lights[1]: range"),
            ("\"range\":50", "\"range\":null", "numbers"),
            ("\"range\":50", "\"range\":\"50\"", "invalid type"),
            ("\"range\":50", "\"range\":1e999", "out of range"),
            ("\"intensity\":20", "\"intensity\":20.5", "lights[1]: intensity"),
            ("\"intensity\":20", "\"intensity\":0", "lights[1]: intensity"),
            ("\"intensity\":20", "\"intensity\":null", "numbers"),
            ("\"distance\":500", "\"distance\":501", "lights[1]: distance"),
            ("\"distance\":500", "\"distance\":0.5", "lights[1]: distance"),
            ("\"distance\":500", "\"distance\":null", "numbers"),
            // Point lights only: nothing that would make one a spot or a shadow caster.
            ("\"distance\":500", "\"distance\":500,\"direction\":[0,0,-1]", "unknown field"),
            ("\"distance\":500", "\"distance\":500,\"cone\":45", "unknown field"),
            ("\"distance\":500", "\"distance\":500,\"colour\":[1,2,3]", "duplicate field"),
            (row, "[1,2,3]", "invalid type"),
            (row, r#"{"colour":[255,128,0]}"#, "missing field"),
            (row, r#"{"pos":[1,2,3]}"#, "missing field"),
            ("\"lights\":[", "\"lights\":{\"a\":[", "invalid type"),
        ] {
            let err = check(&LIGHTS.replace(from, to), MAX_ENTRIES).unwrap_err();
            assert!(err.contains(says), "{to}: {err}");
        }
    }

    #[test]
    fn a_resource_holds_at_most_its_lights_across_all_its_map_files() {
        let many = |n: usize| {
            let row = r#"{"pos":[0,0,0],"colour":[1,2,3]}"#;
            format!(r#"{{"version":1,"lights":[{}]}}"#, vec![row; n].join(","))
        };
        let mut left = MAX_LIGHTS;
        assert_eq!(validate_lit(&many(MAX_LIGHTS - 1), MAX_ENTRIES, &mut left), Ok(MAX_LIGHTS - 1));
        assert_eq!(left, 1);
        // The second file takes the last one, and then there is no room for another.
        assert_eq!(validate_lit(&many(1), MAX_ENTRIES, &mut left), Ok(1));
        let err = validate_lit(&many(1), MAX_ENTRIES, &mut left).unwrap_err();
        assert!(err.contains("at most 4096 lights"), "{err}");
        assert!(check(&many(MAX_LIGHTS + 1), MAX_ENTRIES).is_err());
        assert_eq!(check(&many(MAX_LIGHTS), MAX_ENTRIES), Ok(MAX_LIGHTS));
    }

    #[test]
    fn lights_ride_in_the_bundle_beside_objects() {
        let dir = std::env::temp_dir().join(format!("sixm-maps-lights-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(dir.join("maps")).unwrap();
        let p = "maps/glow.map.json";
        let m: Manifest = toml::from_str(r#"maps = ["maps/glow.map.json"]"#).unwrap();
        std::fs::write(dir.join(p), LIGHTS).unwrap();
        let bundle = super::super::client_bundle("glow", &dir, &m, None, &Default::default()).unwrap();
        assert_eq!(bundle.files[p], LIGHTS);
        // A bad light stops the resource's bundle, naming the file and the light.
        std::fs::write(dir.join(p), LIGHTS.replace("[255,128,0]", "[300,0,0]")).unwrap();
        let err = super::super::client_bundle("glow", &dir, &m, None, &Default::default()).unwrap_err();
        assert!(err.contains(p) && err.contains("lights[0]: colour"), "{err}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
