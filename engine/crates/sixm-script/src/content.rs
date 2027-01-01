//! Which files of a resource's client bundle are game content (map files and model files). The
//! server writes [`INDEX`] from the resource's manifest; a player's game reads only what it
//! names, within the limits here, and nothing else as content, whatever a file is called.

use std::collections::BTreeMap;

/// The bundle entry that lists the content files. No manifest path may use this name.
pub const INDEX: &str = ".sixm-content-v1";
// A resource's content has no count of its own: map files, map entries, model files, parts and
// their bytes are bounded only by its bundle (larp-net `MAX_BUNDLE`, which protects a game from a
// server that would send it anything), and what a game takes of it by what it really has room for
// (its model store, memory, pictures). The numbers below are what games released before that
// read per resource: a server gives a resource past them only to games that say
// `uncapped_content` in their hello, and tells the others to update ([`within_released`]).

/// Map files and their bytes per resource, as released games read them.
pub const RELEASED_MAPS: usize = 16;
pub const RELEASED_MAP_BYTES: usize = 4 * 1024 * 1024;
/// Map entries (objects and hides) per resource, as released games read them.
pub const RELEASED_MAP_ENTRIES: usize = 32_768;
/// Model files, parts and their bytes per resource, as released games read them.
pub const RELEASED_MODELS: usize = 4096;
pub const RELEASED_MODEL_PARTS: usize = 4096;
pub const RELEASED_MODEL_BYTES: usize = 20 * 1024 * 1024;
/// Model sidecars, meshes and pictures per resource, as released games read them.
pub const RELEASED_SIDECAR_BYTES: usize = 16 * 1024 * 1024;
/// A game takes an area resource while the player is within this many metres of its area, and
/// lets it go once they are more than [`AREA_KEEP`] away (so a player on its edge doesn't make it
/// come and go).
pub const AREA_TAKE: f32 = 300.0;
pub const AREA_KEEP: f32 = 500.0;
/// The farthest from its area a game takes an area resource for its objects' draw distance
/// ([`Area::reach`]): past this, objects drawn from farther (a city's tall buildings, up to
/// 1000 m) come in only as the player gets this close.
pub const AREA_REACH_MOST: f32 = 600.0;

/// The most placements one far placement (a map row's `lod_of`) stands in for.
pub const LOD_OF_MOST: usize = 512;

/// The farthest a placement shows from (a map row's `distance`), metres.
pub const DISTANCE_MOST: f64 = 1000.0;

/// And a far placement (`lod_distance`): as far as an own model's `draw` can go, so that a map
/// kilometres across has something standing at its far end. Games and servers up to build 198
/// refuse the whole map file for one past [`DISTANCE_MOST`]: such rows go in a file (and a
/// resource) of their own, which is all those lose.
pub const LOD_DISTANCE_MOST: f64 = 6000.0;

/// Where an area resource's map is, on the ground (x, y): the box around every object's position
/// and every hide's position grown by its radius, and how far from it its objects are drawn
/// (`reach`: the farthest draw distance, at most [`AREA_REACH_MOST`]). Worked out by the server
/// from the resource's maps, sent to games with the resource's name.
///
/// The box once held every object grown by its draw distance: a city part's baked cells are drawn
/// from up to 1000 m, so every box spanned kilometres and a player 1.5 km from a part still had
/// it running. Now the box is where things stand, and the draw distance only decides how near
/// the player must be ([`Area::take`]), capped.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Area {
    pub low: [f32; 2],
    pub high: [f32; 2],
    #[serde(default)]
    pub reach: f32,
}

impl Area {
    /// A game takes the area resource while the player is within this of its box: its reach, at
    /// least [`AREA_TAKE`], at most [`AREA_REACH_MOST`].
    pub fn take(&self) -> f32 {
        if self.reach.is_finite() { AREA_TAKE.max(self.reach.min(AREA_REACH_MOST)) } else { AREA_TAKE }
    }

    /// And keeps it until the player is farther than this: [`Area::take`] and the same slack as
    /// between [`AREA_TAKE`] and [`AREA_KEEP`].
    pub fn keep(&self) -> f32 {
        self.take() + (AREA_KEEP - AREA_TAKE)
    }

    /// How far ground point `at` is from the area (0 inside).
    pub fn distance(&self, at: [f32; 2]) -> f32 {
        let dx = (self.low[0] - at[0]).max(at[0] - self.high[0]).max(0.0);
        let dy = (self.low[1] - at[1]).max(at[1] - self.high[1]).max(0.0);
        (dx * dx + dy * dy).sqrt()
    }

    /// Whether it is a box a game can use: finite, low below high, within the map's +-100 km.
    pub fn valid(&self) -> bool {
        (0..2).all(|k| {
            let (l, h) = (self.low[k], self.high[k]);
            l.is_finite() && h.is_finite() && l <= h && l >= -101_000.0 && h <= 101_000.0
        })
    }
}

/// The area of maps (their texts): `None` when they have no entries or one can't be read.
pub fn area_of<'a>(maps: impl IntoIterator<Item = &'a str>) -> Option<Area> {
    #[derive(serde::Deserialize)]
    // A far placement gives `lod_distance` in place of `distance`.
    struct Object { pos: [f64; 3], #[serde(default)] distance: f64, #[serde(default)] lod_distance: f64 }
    #[derive(serde::Deserialize)]
    struct Hide { pos: [f64; 3], #[serde(default)] radius: f64 }
    #[derive(serde::Deserialize)]
    struct Light { pos: [f64; 3], #[serde(default = "light_distance")] distance: f64 }
    fn light_distance() -> f64 { 100.0 }
    #[derive(serde::Deserialize)]
    struct Map { #[serde(default)] objects: Vec<Object>, #[serde(default)] hide: Vec<Hide>, #[serde(default)] lights: Vec<Light> }
    let (mut low, mut high) = ([f64::MAX; 2], [f64::MIN; 2]);
    let mut reach = 0f64;
    for text in maps {
        let m: Map = serde_json::from_str(text).ok()?;
        // Objects: where they stand (their draw distance is the reach). Hides: the ground they clear.
        let rows = m.objects.iter().map(|o| (o.pos, 0.0)).chain(m.hide.iter().map(|h| (h.pos, h.radius)))
            .chain(m.lights.iter().map(|l| (l.pos, 0.0)));
        for (pos, grow) in rows {
            let grow = if grow.is_finite() { grow.max(0.0) } else { 0.0 };
            for k in 0..2 {
                low[k] = low[k].min(pos[k] - grow);
                high[k] = high[k].max(pos[k] + grow);
            }
        }
        for o in &m.objects {
            for d in [o.distance, o.lod_distance] {
                if d.is_finite() { reach = reach.max(d); }
            }
        }
        // A light is drawn within its `distance` of the player (default 100 m), as an object is made.
        for l in &m.lights {
            if l.distance.is_finite() { reach = reach.max(l.distance); }
        }
    }
    let area = Area { low: low.map(|v| v as f32), high: high.map(|v| v as f32), reach: reach.min(f64::from(AREA_REACH_MOST)) as f32 };
    (low[0] <= high[0] && area.valid()).then_some(area)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declared {
    pub maps: Vec<String>,
    pub models: Vec<String>,
}

impl Declared {
    /// The index text for a bundle, `None` when there's no content.
    pub fn index(&self) -> Option<String> {
        (!self.maps.is_empty() || !self.models.is_empty()).then(|| serde_json::to_string(self).unwrap_or_default())
    }
}

/// The declared content files of a bundle as (path, text), maps then models. A bundle without a
/// readable index, or whose index breaks any rule (wrong folder or ending, duplicates, a missing
/// file), has no content at all: the reason comes back instead. No count or byte cap of its own:
/// the bundle's size bounds it.
#[allow(clippy::type_complexity)]
pub fn declared(files: &BTreeMap<String, String>) -> Result<(Vec<(&String, &String)>, Vec<(&String, &String)>), String> {
    let Some(index) = files.get(INDEX) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let d: Declared = serde_json::from_str(index).map_err(|_| "its content list can't be read")?;
    let take = |list: &[String], dir: &str, end: &str| {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::with_capacity(list.len());
        for p in list {
            if !p.starts_with(dir) || !p.ends_with(end) || !seen.insert(p.to_ascii_lowercase()) {
                return Err(format!("{p}: not a {dir}<name>{end} or listed twice"));
            }
            let (path, text) = files.get_key_value(p).ok_or_else(|| format!("{p}: listed but not sent"))?;
            out.push((path, text));
        }
        Ok(out)
    };
    Ok((
        take(&d.maps, "maps/", ".map.json")?,
        take(&d.models, "models/", ".model.json")?,
    ))
}

/// Whether a bundle's content is within what games released before `uncapped_content` read per
/// resource ([`RELEASED_MAPS`] and the rest): `Err` names the first number it is past. A server
/// gives a resource past them only to games that take more.
pub fn within_released(files: &BTreeMap<String, String>) -> Result<(), String> {
    let (maps, models) = declared(files)?;
    let over = |what: &str, n: usize, most: usize| if n > most { Err(format!("{n} {what} (released games read {most})")) } else { Ok(()) };
    over("map files", maps.len(), RELEASED_MAPS)?;
    over("bytes of map files", maps.iter().map(|(_, t)| t.len()).sum(), RELEASED_MAP_BYTES)?;
    let entries = maps.iter().map(|(_, t)| {
        #[derive(serde::Deserialize)]
        struct Rows { #[serde(default)] objects: Vec<serde::de::IgnoredAny>, #[serde(default)] hide: Vec<serde::de::IgnoredAny> }
        serde_json::from_str::<Rows>(t).map_or(0, |r| r.objects.len() + r.hide.len())
    }).sum();
    over("map entries", entries, RELEASED_MAP_ENTRIES)?;
    over("model files", models.len(), RELEASED_MODELS)?;
    over("bytes of model files", models.iter().map(|(_, t)| t.len()).sum(), RELEASED_MODEL_BYTES)?;
    let parts = models.iter().map(|(_, t)| {
        #[derive(serde::Deserialize)]
        struct Parts { #[serde(default)] parts: Vec<serde::de::IgnoredAny> }
        serde_json::from_str::<Parts>(t).map_or(0, |m| m.parts.len())
    }).sum();
    over("model parts", parts, RELEASED_MODEL_PARTS)?;
    let sidecars = files.iter()
        .filter(|(p, _)| p.starts_with(crate::model_picture::SIDECAR_PREFIX) || p.starts_with(crate::model_collision::SIDECAR_PREFIX)
            || p.starts_with(crate::model_material::SIDECAR_PREFIX) || p.starts_with(crate::model_solid::SIDECAR_PREFIX))
        .map(|(_, t)| t.len()).sum();
    over("bytes of model sidecars and pictures", sidecars, RELEASED_SIDECAR_BYTES)
}

/// What a game reads of a started resource's models: its declared model files (`declared`, from
/// [`declared`]), each one's picture sidecar, material, walk-through flag and collision mesh from
/// the bundle, and every shared
/// picture a sidecar names ([`crate::model_picture::SHARED_PREFIX`]: each once, however many
/// models wear it). Sidecars, meshes and pictures together stay within `budget` bytes; what doesn't
/// fit is left out and said (its model is then untextured, or collides as boxes).
pub fn model_inputs(declared: &[(&String, &String)], bundle: &BTreeMap<String, String>, budget: usize)
    -> (Vec<(String, String)>, Vec<String>) {
    use crate::model_picture as pic;
    let mut input: Vec<_> = declared.iter().map(|(p, t)| ((*p).clone(), (*t).clone())).collect();
    let mut said = Vec::new();
    let mut bytes = 0usize;
    let mut shared = std::collections::BTreeSet::new();
    for (p, _) in declared {
        let path = pic::sidecar_for(p);
        if let Some(text) = bundle.get(&path) {
            if text.len() <= pic::MAX_SIDECAR_BYTES && bytes + text.len() <= budget {
                bytes += text.len();
                if let Some(digest) = named_picture(text).filter(|d| !shared.contains(d)) {
                    let file = pic::shared_for(&digest);
                    match bundle.get(&file) {
                        Some(png) if bytes + png.len() <= budget => {
                            bytes += png.len();
                            shared.insert(digest);
                            input.push((file, png.clone()));
                        }
                        Some(_) => said.push(format!("{p}: its shared picture is over the bundle limit")),
                        None => {}
                    }
                }
                input.push((path, text.clone()));
            } else {
                said.push(format!("{p}: picture is over the bundle limit"));
            }
        }
        let path = crate::model_material::sidecar_for(p);
        if let Some(text) = bundle.get(&path) {
            if text.len() <= crate::model_material::MAX_SIDECAR_BYTES && bytes + text.len() <= budget {
                bytes += text.len();
                input.push((path, text.clone()));
            } else {
                said.push(format!("{p}: material is over the bundle limit: opaque"));
            }
        }
        let path = crate::model_solid::sidecar_for(p);
        if let Some(text) = bundle.get(&path) {
            if text.len() <= crate::model_solid::MAX_SIDECAR_BYTES && bytes + text.len() <= budget {
                bytes += text.len();
                input.push((path, text.clone()));
            } else {
                said.push(format!("{p}: its walk-through flag is over the bundle limit: solid"));
            }
        }
        let path = crate::model_collision::sidecar_for(p);
        if let Some(text) = bundle.get(&path) {
            if text.len() <= crate::model_collision::MAX_WIRE_BYTES && bytes + text.len() <= budget {
                bytes += text.len();
                input.push((path, text.clone()));
            } else {
                said.push(format!("{p}: collision mesh is over the bundle limit: boxes"));
            }
        }
    }
    (input, said)
}

/// The shared picture a sidecar names (its `"picture"`), found without reading its UVs: the
/// server writes the name before them. The whole sidecar is checked when it is read.
pub(crate) fn named_picture(sidecar: &str) -> Option<String> {
    if crate::compact::is(sidecar) {
        let head: crate::model_picture::Sidecar = serde_json::from_str(&crate::compact::head(sidecar)?).ok()?;
        return head.picture.filter(|d| crate::model_picture::valid_digest(d));
    }
    const FIELD: &str = "\"picture\":\"";
    let at = sidecar.find(FIELD)? + FIELD.len();
    let digest = sidecar.get(at..at + 64)?;
    crate::model_picture::valid_digest(digest).then(|| digest.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle(index: Option<&Declared>, extra: &[(&str, usize)]) -> BTreeMap<String, String> {
        let mut f = BTreeMap::new();
        if let Some(i) = index.and_then(Declared::index) {
            f.insert(INDEX.into(), i);
        }
        for (p, n) in extra {
            f.insert((*p).into(), " ".repeat(*n));
        }
        f
    }
    fn d(maps: &[&str], models: &[&str]) -> Declared {
        Declared { maps: maps.iter().map(|s| (*s).into()).collect(), models: models.iter().map(|s| (*s).into()).collect() }
    }

    #[test]
    fn only_listed_files_are_content() {
        let decl = d(&["maps/a.map.json"], &["models/k.model.json"]);
        let f = bundle(Some(&decl), &[("maps/a.map.json", 3), ("models/k.model.json", 3), ("maps/sneaky.map.json", 3), ("models/x.model.json", 3)]);
        let (maps, models) = declared(&f).unwrap();
        assert_eq!(maps.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), ["maps/a.map.json"]);
        assert_eq!(models.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), ["models/k.model.json"]);
        // No index: nothing is content, whatever the names.
        let plain = bundle(None, &[("maps/a.map.json", 3), ("models/k.model.json", 3)]);
        let (maps, models) = declared(&plain).unwrap();
        assert!(maps.is_empty() && models.is_empty());
    }

    #[test]
    fn an_area_holds_every_object_with_its_distance_and_every_hide() {
        let a = r#"{"version":1,"objects":[{"model":"x","pos":[100,200,5],"rotation":[0,0,0],"solid":true,"frozen":true,"distance":50}]}"#;
        let b = r#"{"version":1,"hide":[{"model":"0x1","pos":[-10,0,0],"radius":5}]}"#;
        let area = area_of([a, b]).unwrap();
        assert_eq!(area, Area { low: [-15., -5.], high: [100., 200.], reach: 50. });
        assert_eq!(area.distance([0., 0.]), 0.);
        assert_eq!(area.distance([100., 240.]), 40.);
        assert_eq!(area.distance([-18., -9.]), 5.);
        assert_eq!(area.take(), AREA_TAKE, "a short reach takes at the usual distance");
        // A light counts as a place with its distance (100 m when it names none), like an object.
        let lit = r#"{"version":1,"lights":[{"pos":[300,-20,3],"colour":[1,2,3],"distance":250},{"pos":[0,0,0],"colour":[1,2,3]}]}"#;
        let area = area_of([lit]).unwrap();
        assert_eq!(area, Area { low: [0., -20.], high: [300., 0.], reach: 250. }, "an explicit distance above the default is the reach");
        let plain = r#"{"version":1,"lights":[{"pos":[0,0,0],"colour":[1,2,3]},{"pos":[5,5,0],"colour":[1,2,3],"distance":80}]}"#;
        assert_eq!(area_of([plain]).unwrap().reach, 100., "a light with no distance reaches the 100 m default");
        assert_eq!(area_of([r#"{"version":1}"#]), None, "no entries, no area");
        assert_eq!(area_of(["not json"]), None);
        assert!(!Area { low: [0., 0.], high: [f32::NAN, 1.], reach: 0. }.valid());
        assert!(!Area { low: [5., 0.], high: [1., 1.], reach: 0. }.valid());
    }

    #[test]
    fn a_city_part_drawn_from_far_is_where_it_stands_and_taken_within_a_capped_reach() {
        // A 200 m part of baked cells drawn from 1000 m (live, 2026-12-21: boxes grown by that
        // kept every part running 1.5 km away).
        let row = |x: f64, y: f64| format!(r#"{{"model":"c","pos":[{x},{y},0],"rotation":[0,0,0],"distance":1000}}"#);
        let map = format!(r#"{{"version":1,"objects":[{},{}]}}"#, row(0., 0.), row(200., 200.));
        let area = area_of([map.as_str()]).unwrap();
        assert_eq!((area.low, area.high), ([0., 0.], [200., 200.]), "the placements themselves");
        assert_eq!(area.take(), AREA_REACH_MOST);
        assert!(area.keep() < 1500.0 - 200.0, "let go well before 1.5 km");
        assert!(area.distance([1700., 100.]) > area.keep(), "1.5 km past its edge: let go");
    }

    #[test]
    fn a_far_placement_reaches_by_its_lod_distance() {
        let map = r#"{"version":1,"objects":[{"model":"c","pos":[0,0,0],"rotation":[0,0,0],"solid":false,
            "frozen":true,"lod_distance":450,"lod_of":[[5,5,0]]}]}"#;
        assert_eq!(area_of([map]).unwrap().reach, 450.);
    }

    #[test]
    fn a_city_pack_can_declare_any_number_of_files() {
        // 9,000 model files and 40 map files in one resource: past what released games read
        // (4,096 and 16), taken by today's, and marked for the server to keep from older ones.
        let models: Vec<_> = (0..9000).map(|i| format!("models/{i}.model.json")).collect();
        let maps: Vec<_> = (0..40).map(|i| format!("maps/{i}.map.json")).collect();
        let decl = Declared { maps: maps.clone(), models: models.clone() };
        let files: Vec<_> = models.iter().chain(&maps).map(|p| (p.as_str(), 1)).collect();
        let b = bundle(Some(&decl), &files);
        let (m, md) = declared(&b).unwrap();
        assert_eq!((m.len(), md.len()), (40, 9000));
        assert!(within_released(&b).unwrap_err().contains("40 map files"));
        // Within every released number: fine for every game.
        let small = d(&["maps/a.map.json"], &["models/a.model.json"]);
        let b = bundle(Some(&small), &[("maps/a.map.json", 4), ("models/a.model.json", 4)]);
        assert_eq!(within_released(&b), Ok(()));
    }

    #[test]
    fn released_numbers_are_checked_by_entries_parts_and_bytes() {
        let decl = d(&["maps/a.map.json"], &["models/a.model.json"]);
        let mut b = bundle(Some(&decl), &[]);
        let rows = vec![serde_json::json!({"model": "x", "pos": [0, 0, 0]}); RELEASED_MAP_ENTRIES + 1];
        b.insert("maps/a.map.json".into(), serde_json::json!({ "objects": rows }).to_string());
        b.insert("models/a.model.json".into(), "{}".into());
        assert!(within_released(&b).unwrap_err().contains("map entries"));
        b.insert("maps/a.map.json".into(), "{}".into());
        b.insert("models/a.model.json".into(), serde_json::json!({ "parts": vec![0; RELEASED_MODEL_PARTS + 1] }).to_string());
        assert!(within_released(&b).unwrap_err().contains("model parts"));
        b.insert("models/a.model.json".into(), " ".repeat(RELEASED_MODEL_BYTES + 1));
        assert!(within_released(&b).unwrap_err().contains("bytes of model files"));
    }

    #[test]
    fn a_broken_list_gives_no_content() {
        let bad = [
            (d(&["maps/a.map.json"], &[]), vec![]),                                        // listed, not sent
            (d(&["scripts/a.map.json"], &[]), vec![("scripts/a.map.json", 1)]),           // wrong folder
            (d(&[], &["models/a.json"]), vec![("models/a.json", 1)]),                     // wrong ending
            (d(&[], &["models/a.model.json", "models/A.model.json"]), vec![("models/a.model.json", 1), ("models/A.model.json", 1)]),
        ];
        for (decl, files) in bad {
            assert!(declared(&bundle(Some(&decl), &files)).is_err(), "{decl:?}");
        }
        let mut f = BTreeMap::new();
        f.insert(INDEX.to_string(), "{\"maps\":[],\"models\":[],\"more\":1}".to_string());
        assert!(declared(&f).is_err());
    }

    #[test]
    fn model_inputs_carry_each_named_shared_picture_once() {
        use crate::model_picture as pic;
        let digest = "ab".repeat(32);
        let sidecar = |key: u64| serde_json::to_string(&pic::Sidecar { key, png: None, picture: Some(digest.clone()), from: None,
            uv: vec![pic::PartUv { part: 0, lod: 0, uv: vec![[0., 0.]; 3] }] }).unwrap();
        let mut bundle = BTreeMap::new();
        let (a, b) = ("models/a.model.json".to_owned(), "models/b.model.json".to_owned());
        bundle.insert(a.clone(), "A".to_owned());
        bundle.insert(b.clone(), "B".to_owned());
        bundle.insert(pic::sidecar_for(&a), sidecar(1));
        bundle.insert(pic::sidecar_for(&b), sidecar(2));
        bundle.insert(pic::shared_for(&digest), "UE5H".to_owned());
        bundle.insert(crate::model_collision::sidecar_for(&a), "Q09M".to_owned());
        let declared: Vec<_> = [&a, &b].into_iter().map(|p| bundle.get_key_value(p).unwrap()).collect();
        let (input, said) = model_inputs(&declared, &bundle, 1 << 20);
        assert!(said.is_empty(), "{said:?}");
        let paths: Vec<&str> = input.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(paths.iter().filter(|p| **p == pic::shared_for(&digest)).count(), 1, "{paths:?}");
        assert_eq!(input.len(), 6, "two models, two sidecars, one picture, one mesh: {paths:?}");
        // No room for the picture: the sidecar still goes (its model untextured), and it is said.
        let room = sidecar(1).len() + 3;
        let (input, said) = model_inputs(&declared, &bundle, room);
        assert!(!input.iter().any(|(p, _)| p.starts_with(pic::SHARED_PREFIX)));
        assert!(said.iter().any(|s| s.contains("shared picture")), "{said:?}");
    }

    #[test]
    fn model_inputs_carry_a_models_material_and_nothing_else_of_its_prefix() {
        use crate::model_material as mat;
        let mut bundle = BTreeMap::new();
        let (a, b) = ("models/a.model.json".to_owned(), "models/b.model.json".to_owned());
        bundle.insert(a.clone(), "A".to_owned());
        bundle.insert(b.clone(), "B".to_owned());
        bundle.insert(mat::sidecar_for(&a), mat::write(1, mat::Material::Cutout).unwrap());
        // Undeclared, or too long: never read.
        bundle.insert(mat::sidecar_for("models/c.model.json"), mat::write(3, mat::Material::Blend).unwrap());
        bundle.insert(mat::sidecar_for(&b), " ".repeat(mat::MAX_SIDECAR_BYTES + 1));
        let declared: Vec<_> = [&a, &b].into_iter().map(|p| bundle.get_key_value(p).unwrap()).collect();
        let (input, said) = model_inputs(&declared, &bundle, 1 << 20);
        let paths: Vec<&str> = input.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(paths, ["models/a.model.json", "models/b.model.json", mat::sidecar_for(&a).as_str()]);
        assert!(said.iter().any(|s| s.contains("b.model.json: material")), "{said:?}");
    }

    #[test]
    fn model_inputs_carry_a_models_walk_through_flag() {
        use crate::model_solid as solid;
        let mut bundle = BTreeMap::new();
        let (a, b) = ("models/a.model.json".to_owned(), "models/b.model.json".to_owned());
        bundle.insert(a.clone(), "A".to_owned());
        bundle.insert(b.clone(), "B".to_owned());
        bundle.insert(solid::sidecar_for(&a), solid::write(1, false).unwrap());
        bundle.insert(solid::sidecar_for("models/c.model.json"), solid::write(3, false).unwrap());
        bundle.insert(solid::sidecar_for(&b), " ".repeat(solid::MAX_SIDECAR_BYTES + 1));
        let declared: Vec<_> = [&a, &b].into_iter().map(|p| bundle.get_key_value(p).unwrap()).collect();
        let (input, said) = model_inputs(&declared, &bundle, 1 << 20);
        let paths: Vec<&str> = input.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(paths, ["models/a.model.json", "models/b.model.json", solid::sidecar_for(&a).as_str()]);
        assert!(said.iter().any(|s| s.contains("b.model.json: its walk-through flag")), "{said:?}");
    }
}
