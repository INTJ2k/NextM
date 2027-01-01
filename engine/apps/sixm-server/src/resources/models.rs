//! Public, inert model data: shapes a player's game puts in place of stock ones (own models).
//! Checked here, checked again in every game before anything is used.
use super::Manifest;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

// No count of model files or parts per resource, and no byte cap of its own: the bundle bounds
// them all ([`larp_net::proto::MAX_BUNDLE`]), checked once the bundle is made. A resource past
// what released games read goes only to games that take more ([`sixm_script::content::within_released`]).
const MAX_BYTES: usize = larp_net::proto::MAX_BUNDLE;
/// Parts of one model file: the format's own limit (`own_models::format::MAX_PARTS` in the game).
const MAX_PARTS: usize = 64;

/// Use the validated emitted payload, not the size of the source models.
fn needs_large_model_packs(files: usize, parts: usize, bytes: usize) -> bool {
    files > 16 || parts > 64 || bytes > 16 * 1024 * 1024
}

fn account_pack(parts: &mut usize, bytes: &mut usize, n: usize, len: usize) -> Result<(), String> {
    let new_parts = parts.checked_add(n).ok_or("too many model parts")?;
    let new_bytes = bytes.checked_add(len).filter(|&n| n <= MAX_BYTES)
        .ok_or_else(|| format!("models exceed a resource's client files ({} MiB)", MAX_BYTES >> 20))?;
    (*parts, *bytes) = (new_parts, new_bytes);
    Ok(())
}
/// Pictures inside sidecars, as games that don't read shared picture files were given them (they
/// read no more): [`super::inline_pictures`].
pub(crate) const SIDECAR_BYTES: usize = sixm_script::content::RELEASED_SIDECAR_BYTES;
const MAX_CORNERS: usize = 65_535;
/// What one grown part can hold in the game (16-bit cluster starts).
const MAX_FACES: usize = 65_535;
const MAX_STOCK: u32 = 16 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Model {
    version: u8,
    /// Set by the server for a named model only: its own key and its template's.
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    like: Option<String>,
    /// Set by the server for a named model of levels only: the distances (m) up to which its
    /// levels 0, 1 and 2 are drawn ([`switch_ok`]).
    #[serde(default)]
    switch: Option<[f32; 3]>,
    /// Set by the server for a named model: how far (m) its objects are drawn ([`draw_ok`]).
    #[serde(default)]
    draw: Option<f32>,
    parts: Vec<Part>,
}

/// The nearest and farthest a named model may be drawn to (m): what an object keeps of it is a
/// whole number of metres up to 65535.
const DRAW_RANGE: (f32, f32) = (1., 6000.);

/// A draw distance a game can use: finite, in [`DRAW_RANGE`], and past the last level switch if
/// any in the whole metres an object keeps of it (`150.6` is drawn to 150 m: not past 150.2).
fn draw_ok(draw: f32, switch: Option<&[f32]>) -> bool {
    draw.is_finite() && (DRAW_RANGE.0..=DRAW_RANGE.1).contains(&draw)
        && switch.and_then(|s| s.last()).is_none_or(|&last| draw.floor() > last)
}

/// The draw distance of a model of levels without one of its own, whose last level switches at
/// `last`: twice that, within [`DRAW_LEAST`]..[`DRAW_MOST`], in whole metres. None when that is
/// not past `last` (a last switch of [`DRAW_MOST`] or more needs a `draw` of its own).
fn default_draw(last: f32) -> Option<f32> {
    Some((2. * last).clamp(DRAW_LEAST, DRAW_MOST).floor()).filter(|&d| draw_ok(d, Some(&[last])))
}

/// A model of levels without a draw distance of its own is drawn to twice its last switch, at
/// least this far (m)...
const DRAW_LEAST: f32 = 100.;
/// ...and at most this far.
const DRAW_MOST: f32 = 1500.;

/// The nearest and farthest a level may switch (m): the farthest under the farthest draw distance,
/// so a `draw` can always be past it.
const SWITCH_RANGE: (f32, f32) = (0.5, DRAW_RANGE.1 - 1.);

/// Level-switch distances a game can use: finite, in [`SWITCH_RANGE`], each farther than the one
/// before.
fn switch_ok(s: &[f32]) -> bool {
    s.len() == 3 && s.iter().all(|d| d.is_finite() && (SWITCH_RANGE.0..=SWITCH_RANGE.1).contains(d))
        && s.windows(2).all(|w| w[0] < w[1])
}

/// `template`'s distances for levels 0..2 scaled by `scale`, each at least 0.5 m past the one
/// before, from [`SWITCH_RANGE`]'s start up to `top` for the last (`top` at least 1.5).
fn scaled_switch(template: [f32; 4], scale: f32, top: f32) -> [f32; 3] {
    let scale = if scale.is_finite() { scale.clamp(0.25, 400.) } else { 1. };
    let top = top.clamp(SWITCH_RANGE.0 + 1., SWITCH_RANGE.1);
    let mut out = [0f32; 3];
    for i in 0..3 {
        let floor = if i == 0 { SWITCH_RANGE.0 } else { out[i - 1] + 0.5 };
        out[i] = (template[i] * scale).clamp(SWITCH_RANGE.0, top - 0.5 * (2 - i) as f32).max(floor);
    }
    out
}

/// Half the diagonal of the box from `low` to `high`: the radius of the sphere around it.
fn radius(low: [f32; 3], high: [f32; 3]) -> f32 {
    (0..3).map(|a| (high[a] - low[a]).powi(2)).sum::<f32>().sqrt() / 2.
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    part: u16,
    lod: u8,
    low: [f32; 3],
    high: [f32; 3],
    points: (u32, String),
    triangles: (u32, String),
    corners: Vec<[f32; 6]>,
    faces: Vec<[u32; 3]>,
}

fn fingerprint((len, sha): &(u32, String)) -> Result<(), &'static str> {
    if !(1..=MAX_STOCK).contains(len) || sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("points and triangles must be [length, 64 hex digit SHA-256]");
    }
    Ok(())
}

/// How far from the part's own origin a corner may be, in metres (the player's game's rule too).
const MOST_REACH: f32 = 1000.;

fn check(p: &Part) -> Result<(), &'static str> {
    if p.lod > 3 {
        return Err("lod must be 0..3");
    }
    fingerprint(&p.points)?;
    fingerprint(&p.triangles)?;
    if p.low.iter().chain(&p.high).any(|v| !v.is_finite()) || p.low.iter().zip(&p.high).any(|(l, h)| l > h) {
        return Err("low/high must be a finite box");
    }
    if !(3..=MAX_CORNERS).contains(&p.corners.len()) || !(1..=MAX_FACES).contains(&p.faces.len()) {
        return Err("expected 3..65535 corners and 1..65535 faces (what one part can hold in the game)");
    }
    for c in &p.corners {
        // Outside the stock part's box a part goes in grown, with a box of its own (the player's
        // game fits it in place only when it is inside).
        if c.iter().any(|v| !v.is_finite()) || (0..3).any(|a| c[a].abs() > MOST_REACH) {
            return Err("every corner must be within 1000 m of the part's origin");
        }
        let n = c[3] * c[3] + c[4] * c[4] + c[5] * c[5];
        if !(0.98..=1.02).contains(&n) {
            return Err("every corner needs a unit normal");
        }
    }
    if p.faces.iter().flatten().any(|&i| i as usize >= p.corners.len()) {
        return Err("a face names a missing corner");
    }
    Ok(())
}

/// Signed volume only when every geometric edge has one face in each direction.
/// Match positions rather than corner indices: a hard normal seam has two
/// corners at the same point, not a hole. Do not weld nearby positions.
fn closed_signed_volume(corners: &[[f32; 6]], faces: &[[u32; 3]]) -> Option<f64> {
    if !(3..=MAX_CORNERS).contains(&corners.len()) || !(4..=MAX_FACES).contains(&faces.len()) {
        return None;
    }
    let mut points = HashMap::new();
    let ids: Vec<_> = corners.iter().enumerate().map(|(i, p)| {
        let key = [p[0], p[1], p[2]].map(|x| if x == 0.0 { 0 } else { x.to_bits() });
        *points.entry(key).or_insert(i)
    }).collect();
    let origin = corners.get(faces[0][0] as usize)?;
    let mut edges = HashMap::new();
    let mut sum = 0.0;
    let mut abs_sum = 0.0;
    for [a, b, c] in faces.iter().map(|f| f.map(|i| i as usize)) {
        let [i, j, k] = [*ids.get(a)?, *ids.get(b)?, *ids.get(c)?];
        for (u, v) in [(i, j), (j, k), (k, i)] {
            if u == v { return None; }
            let (key, sign) = if u < v { ((u, v), 1) } else { ((v, u), -1) };
            match edges.entry(key) {
                std::collections::hash_map::Entry::Vacant(e) => { e.insert(sign); }
                std::collections::hash_map::Entry::Occupied(mut e) => {
                    if *e.get() != -sign { return None; }
                    e.insert(0);
                }
            }
        }
        let local = |i: usize| -> [f64; 3] {
            std::array::from_fn(|k| f64::from(corners[i][k]) - f64::from(origin[k]))
        };
        let ([ax, ay, az], [bx, by, bz], [cx, cy, cz]) = (local(a), local(b), local(c));
        let v = ax * (by * cz - bz * cy) + ay * (bz * cx - bx * cz) + az * (bx * cy - by * cx);
        sum += v;
        abs_sum += v.abs();
    }
    if edges.values().any(|&direction| direction != 0) { return None; }
    // Ignore cancellation at numerical noise scale, not small real volumes.
    Some(if sum.abs() <= abs_sum * 1e-10 { 0.0 } else { sum / 6.0 })
}

fn winding_warning(model: &str, part: u16, lod: u8, corners: &[[f32; 6]], faces: &[[u32; 3]]) -> Option<String> {
    closed_signed_volume(corners, faces).is_some_and(|v| v > 0.).then(|| format!(
        "{model}: part {part} LOD {lod}: faces wind the wrong way: it will show inside out (reverse each face, or convert with tools/convert_obj_model.py)"
    ))
}

/// [`winding_warning`] for a named model's part, whose corners may carry a
/// picture's U and V after place and normal: the winding needs the place.
fn named_winding_warning(model: &str, index: u16, part: &NamedPart) -> Option<String> {
    let corners: Vec<[f32; 6]> = part.corners.iter().map(|c| c.get(..6)?.try_into().ok()).collect::<Option<_>>()?;
    winding_warning(model, index, part.lod, &corners, &part.faces)
}

fn validated(text: &str) -> Result<Model, String> {
    let model: Model = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let shape: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if !shape["parts"].as_array().is_some_and(|rows| rows.iter().all(|r| r.is_object())) {
        return Err("model and parts must be JSON objects".into());
    }
    if model.version != 1 {
        return Err("expected model version 1".into());
    }
    if model.key.is_some() != model.like.is_some() {
        return Err("a key without its template".into());
    }
    if model.switch.is_some_and(|s| model.key.is_none() || !switch_ok(&s)) {
        return Err("switch distances belong to a named model and must rise within 0.5..5999 m".into());
    }
    if model.draw.is_some_and(|d| model.key.is_none() || !draw_ok(d, model.switch.as_ref().map(|s| &s[..]))) {
        return Err("a draw distance belongs to a named model, within 1..6000 m and in whole metres past its last switch".into());
    }
    if !(1..=MAX_PARTS).contains(&model.parts.len()) {
        return Err(format!("expected 1..={MAX_PARTS} parts"));
    }
    let mut seen = HashSet::new();
    for (i, p) in model.parts.iter().enumerate() {
        check(p).map_err(|e| format!("parts[{i}]: {e}"))?;
        if !seen.insert((p.part, p.lod)) {
            return Err(format!("parts[{i}]: part and lod listed twice"));
        }
    }
    Ok(model)
}

fn validate(text: &str) -> Result<usize, String> {
    validated(text).map(|m| m.parts.len())
}

/// A model of a name of its own ([`super::names`]): its shape per detail level, no stock part.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Named {
    version: u8,
    name: String,
    #[serde(default)]
    picture: Option<String>,
    /// What its picture's alpha does ([`sixm_script::model_material`]): only a pictured model's
    /// is other than opaque.
    #[serde(default)]
    material: sixm_script::model_material::Material,
    /// `false`: collision only. No parts and no picture of its own; its collision sidecar is
    /// required and its shape is made here ([`Named::hide`]).
    #[serde(default)]
    visible: Option<bool>,
    /// `false`: its objects never collide, wherever a map places them: no collision mesh, no
    /// boxes ([`sixm_script::model_solid`]). For visible models whose collision comes from
    /// elsewhere (a converted city's collision-only tiles).
    #[serde(default)]
    solid: Option<bool>,
    /// The distances (m) up to which levels 0, 1 and 2 are drawn (level 3 beyond): for a model
    /// of two or more levels. Absent: the template's own, scaled to the model's size.
    #[serde(default)]
    switch: Option<Vec<f32>>,
    /// How far (m) its objects are drawn. Absent: the template's own for a model of one level;
    /// for one of levels, twice its last switch distance (100..1500 m).
    #[serde(default)]
    draw: Option<f32>,
    #[serde(default)]
    parts: Vec<NamedPart>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NamedPart {
    #[serde(default)]
    lod: u8,
    #[serde(default)]
    picture: Option<String>,
    corners: Vec<Vec<f32>>,
    faces: Vec<[u32; 3]>,
}

impl Named {
    fn read(text: &str) -> Result<Option<Named>, String> {
        let v: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if v.get("name").is_none() {
            return Ok(None);
        }
        let n: Named = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if n.version != 1 {
            return Err("expected model version 1".into());
        }
        if !super::names::valid(&n.name) {
            return Err("name must be 1-48 of a-z, 0-9 and _".into());
        }
        if n.hidden() && !n.solid() {
            return Err("a model with \"visible\": false is its collision: it can't also be \"solid\": false".into());
        }
        if n.hidden() {
            if !n.parts.is_empty() || n.picture.is_some() || n.material != Default::default() {
                return Err("a model with \"visible\": false has no parts and no picture: its shape is its collision".into());
            }
            if n.switch.is_some() {
                return Err("switch distances are for a model of two or more lods; a model with \"visible\": false has one".into());
            }
            if n.draw.is_some_and(|d| !draw_ok(d, None)) {
                return Err("draw: metres within 1..6000".into());
            }
            return Ok(Some(n));
        }
        if !(1..=4).contains(&n.parts.len()) || n.parts.iter().any(|p| p.lod > 3) {
            return Err("a named model has 1..4 parts, lod 0..3".into());
        }
        let mut lods: Vec<u8> = n.parts.iter().map(|p| p.lod).collect();
        lods.sort_unstable();
        lods.dedup();
        if lods.len() != n.parts.len() {
            return Err("a lod listed twice".into());
        }
        if let Some(s) = &n.switch {
            if n.parts.len() < 2 {
                return Err("switch distances are for a model of two or more lods".into());
            }
            if !switch_ok(s) {
                return Err("switch: three distances in metres, each farther than the one before, within 0.5..5999".into());
            }
            if n.draw.is_none() && default_draw(s[2]).is_none() {
                return Err(format!("switch: a last distance of {DRAW_MOST} m or more needs a draw of its own (whole metres past it, up to 6000)"));
            }
        }
        if n.draw.is_some_and(|d| !draw_ok(d, n.switch.as_deref())) {
            return Err("draw: metres within 1..6000, whole metres farther than the last switch distance".into());
        }
        if n.parts.len() >= 2 && n.switch.is_none() && n.draw.is_some_and(|d| d < 2.) {
            return Err("draw: a model of levels is drawn at least 2 m, past its levels' switch distances".into());
        }
        let picture = n.picture_path()?;
        if picture.is_none() && n.material != Default::default() {
            return Err("a material other than opaque needs a picture".into());
        }
        for p in &n.parts {
            if picture.is_some() {
                let corners: Vec<[f32; 8]> = p.corners.iter().map(|v| v.as_slice().try_into())
                    .collect::<Result<_, _>>().map_err(|_| "every pictured corner needs both U and V")?;
                sixm_script::model_picture::split(&corners, &p.faces)
                    .map_err(|e| format!("lod {}: {e}", p.lod))?;
            } else if p.corners.iter().any(|v| v.len() != 6) {
                return Err("UV corners require a picture".into());
            }
        }
        Ok(Some(n))
    }
    /// Collision only (`"visible": false`).
    fn hidden(&self) -> bool {
        self.visible == Some(false)
    }

    /// Whether its objects collide (`"solid"`, true unless set false).
    fn solid(&self) -> bool {
        self.solid != Some(false)
    }

    /// A collision-only model's shape: one triangle of no area (two corners at the same place)
    /// across the bottom of its collision mesh's box, from the low corner to the high x and y.
    /// Nothing is drawn, and the model's boxes, which grow to hold its shape, span the mesh across.
    /// Along the bottom, a game that makes boxes of it instead of the mesh (an older one, or the
    /// mesh refused) gets a thin line at the mesh's lowest point, not a wall through its middle.
    /// A game that knows the rule also hides its objects (`own_models::draws_nothing`).
    fn hide(&mut self, mesh: &sixm_script::model_collision::Mesh) {
        let mut low = [f32::MAX; 3];
        let mut high = [f32::MIN; 3];
        for v in &mesh.vertices {
            for k in 0..3 {
                low[k] = low[k].min(v[k]);
                high[k] = high[k].max(v[k]);
            }
        }
        let corner = |p: [f32; 3]| vec![p[0], p[1], p[2], 0., 0., 1.];
        let across = [high[0], high[1], low[2]];
        self.parts = vec![NamedPart { lod: 0, picture: None, corners: vec![corner(low), corner(across), corner(low)], faces: vec![[0, 1, 2]] }];
    }

    fn picture_path(&self) -> Result<Option<&str>, String> {
        let mut paths = self.parts.iter().map(|p| p.picture.as_deref().or(self.picture.as_deref()));
        let picture = paths.next().flatten();
        if paths.any(|p| p != picture) {
            return Err("one keyed drawable can use only one picture across its detail levels".into());
        }
        if picture.is_some_and(|p| super::lent::split(p).is_none() && (!p.ends_with(".png") || !sixm_script::nui::valid_path(p))) {
            return Err("picture must name a PNG beside the model or in its resource, or one another resource lends (@town/models/walls.png)".into());
        }
        Ok(picture)
    }

    fn at_lod(&self, lod: u8) -> Option<&NamedPart> {
        self.parts.iter().filter(|p| p.lod <= lod).max_by_key(|p| p.lod)
            .or_else(|| self.parts.iter().min_by_key(|p| p.lod))
    }

    fn sidecar(&self, donor: &super::names::Donor, key: u64, png: String) -> Result<String, String> {
        self.sidecar_as(donor, key, Some(png), None)
    }

    /// The sidecar with the picture named (`picture`, its SHA-256) or in it (`png`).
    fn sidecar_as(&self, donor: &super::names::Donor, key: u64, png: Option<String>, picture: Option<String>) -> Result<String, String> {
        use sixm_script::model_picture::{Sidecar, PartUv, MAX_SIDECAR_BYTES};
        let uv = donor.parts.iter().filter_map(|d| {
            let first = donor.parts.iter().filter(|o| o.lod == d.lod).map(|o| o.part).min() == Some(d.part);
            let p = first.then(|| self.at_lod(d.lod)).flatten()?;
            Some(PartUv { part: d.part, lod: d.lod, uv: p.corners.iter().map(|c| [c[6], c[7]]).collect() })
        }).collect();
        let wire = serde_json::to_string(&Sidecar { key, png, picture, from: None, uv }).map_err(|e| e.to_string())?;
        if wire.len() > MAX_SIDECAR_BYTES {
            return Err("picture plus UV data exceeds 12 MiB encoded".into());
        }
        Ok(wire)
    }

    /// The box of its finest part.
    #[cfg(test)]
    fn shape(&self) -> ([f32; 3], [f32; 3]) {
        let p = self.parts.iter().min_by_key(|p| p.lod).expect("1..4 parts");
        let mut b = ([f32::MAX; 3], [f32::MIN; 3]);
        for c in &p.corners {
            for k in 0..3 {
                b.0[k] = b.0[k].min(c[k]);
                b.1[k] = b.1[k].max(c[k]);
            }
        }
        b
    }
    /// The level-switch distances its copy of `donor` gets: for a model of levels on a template
    /// of four that knows its own, the model's (`switch`) or else the template's scaled by the
    /// model's size against the template's (the radius around all its levels against the one
    /// around the template's finest part). None otherwise: the drawable keeps its own.
    fn switch_for(&self, donor: &super::names::Donor) -> Option<[f32; 3]> {
        let template = donor.switch?;
        if self.parts.len() < 2 || donor.levels().is_none_or(|l| l.len() != 4) { return None; }
        if let Some(s) = &self.switch { return s.as_slice().try_into().ok(); }
        let finest = donor.parts.iter().find(|p| p.lod == 0)?;
        let mut b = ([f32::MAX; 3], [f32::MIN; 3]);
        for c in self.parts.iter().flat_map(|p| &p.corners) {
            for k in 0..3 {
                b.0[k] = b.0[k].min(c[k]);
                b.1[k] = b.1[k].max(c[k]);
            }
        }
        let theirs = radius(finest.low, finest.high);
        // Kept under how far it is drawn (in whole metres), its own or the most by default.
        let top = self.draw.map_or(DRAW_MOST, f32::floor) - 0.5;
        Some(scaled_switch(template, if theirs > 0. { radius(b.0, b.1) / theirs } else { 1. }, top))
    }

    /// How far its copy of `donor` is drawn: its own `draw`, else for a model of levels with
    /// switch distances [`default_draw`] of the last of them. None otherwise: the template's own.
    fn draw_for(&self, donor: &super::names::Donor) -> Option<f32> {
        if let Some(d) = self.draw { return Some(d); }
        default_draw(self.switch_for(donor)?[2])
    }

    /// The ordinary model file for `donor`: its finest part of each detail level gets the shape
    /// of that level (or the nearest finer one), every other part of the donor nothing.
    fn for_donor(&self, donor: &super::names::Donor) -> String {
        let nothing = (vec![[0f32, 0., 0., 0., 0., 1.]; 3], vec![[0u32, 1, 2]]);
        let parts: Vec<serde_json::Value> = donor
            .parts
            .iter()
            .map(|d| {
                let first = donor.parts.iter().filter(|o| o.lod == d.lod).map(|o| o.part).min() == Some(d.part);
                let shape = first.then(|| {
                    self.at_lod(d.lod).map(|p| {
                            let corners = p.corners.iter().map(|c| std::array::from_fn(|i| c[i])).collect();
                            (corners, p.faces.clone())
                        })
                });
                let (corners, faces): (Vec<[f32; 6]>, _) = shape.flatten().unwrap_or_else(|| nothing.clone());
                let corners: Vec<Vec<serde_json::Value>> = corners.iter().map(|c| c.iter().map(|&v| short(v)).collect()).collect();
                let three = |v: [f32; 3]| v.map(short);
                serde_json::json!({
                    "part": d.part, "lod": d.lod, "low": three(d.low), "high": three(d.high),
                    "points": [d.points.0, d.points.1], "triangles": [d.triangles.0, d.triangles.1],
                    "corners": corners, "faces": faces,
                })
            })
            .collect();
        let mut v = serde_json::json!({"version": 1, "parts": parts});
        if let Some(s) = self.switch_for(donor) { v["switch"] = serde_json::json!(s); }
        if let Some(d) = self.draw_for(donor) { v["draw"] = serde_json::json!(d); }
        v.to_string()
    }
}

/// `v` as JSON in its shortest form: what a game reads back as the same `v`. (A JSON value of an
/// `f32` is its `f64`, printed with every digit of that: "-0.4918999969959259" for -0.4919, which
/// nearly tripled a city part's model text past what the converter had counted for it.)
fn short(v: f32) -> serde_json::Value {
    v.to_string().parse::<f64>().ok().and_then(serde_json::Number::from_f64).map_or(serde_json::Value::Null, serde_json::Value::Number)
}

/// The resource's model files, as every player's game gets them, and its model names with the
/// keys they stand for.
#[cfg(test)]
pub(super) fn load(resource: &str, dir: &Path, m: &Manifest, warnings: &mut Vec<String>) -> Result<(BTreeMap<String, String>, BTreeMap<String, u64>, bool), String> {
    load_in(resource, dir, m, warnings, super::names::table())
}

#[cfg(test)]
fn load_in(resource: &str, dir: &Path, m: &Manifest, warnings: &mut Vec<String>, table: &[super::names::Donor]) -> Result<(BTreeMap<String, String>, BTreeMap<String, u64>, bool), String> {
    load_worn(resource, dir, m, warnings, table, &mut Default::default())
}

/// The models with the templates of `table`. `worn`: gets the pictures they wear of other
/// resources ([`super::lent`]), which the files name and don't hold.
pub(super) fn load_worn(resource: &str, dir: &Path, m: &Manifest, warnings: &mut Vec<String>, table: &[super::names::Donor], worn: &mut super::lent::Worn) -> Result<(BTreeMap<String, String>, BTreeMap<String, u64>, bool), String> {
    if !m.models.is_empty() && m.client_scripts.is_empty() && m.ui_page.is_none() && !m.files.is_empty() {
        return Err("a models-only client bundle cannot also declare files".into());
    }
    let mut names = HashSet::new();
    for p in &m.models {
        if !p.starts_with("models/") || !p.ends_with(".model.json") || !sixm_script::nui::valid_path(p) {
            return Err(format!("expected models/<name>.model.json, got {p:?}"));
        }
        if !names.insert(p.to_ascii_lowercase()) || m.files.iter()
            .chain(&m.server_scripts).chain(&m.client_scripts).chain(&m.ui_page).chain(&m.maps)
            .any(|s| s.replace('\\', "/").eq_ignore_ascii_case(p)) {
            return Err(format!("{p}: duplicate model or already declared elsewhere"));
        }
    }
    let mut files = BTreeMap::new();
    let mut named = Vec::new();
    let mut model_names = HashSet::new();
    let (mut outgoing_parts, mut outgoing_bytes) = (0, 0);
    let mut remaining = MAX_BYTES;
    for p in &m.models {
        let bytes = super::bounded_file(dir, p, remaining, "models exceed a resource's client files (24 MiB)")
            .map_err(|e| format!("{p}: {e}"))?;
        remaining -= bytes.len();
        let text = String::from_utf8(bytes).map_err(|e| format!("{p}: {e}"))?;
        match Named::read(&text).map_err(|e| format!("{p}: {e}"))? {
            Some(n) => {
                if !model_names.insert(n.name.clone()) {
                    return Err(format!("{p}: model name {:?} used twice", n.name));
                }
                named.push((p.clone(), n));
            }
            None => {
                let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{p}: {e}"))?;
                if v.get("key").is_some() || v.get("like").is_some() {
                    return Err(format!("{p}: a model's own key is the server's to give: give the model a name"));
                }
                let model = validated(&text).map_err(|e| format!("{p}: {e}"))?;
                account_pack(&mut outgoing_parts, &mut outgoing_bytes, model.parts.len(), text.len())
                    .map_err(|e| format!("{p}: {e}"))?;
                for part in &model.parts {
                    warnings.extend(winding_warning(p, part.part, part.lod, &part.corners, &part.faces));
                }
                files.insert(p.clone(), text);
            }
        }
    }
    let mut names = BTreeMap::new();
    if !named.is_empty() {
        let mut sidecar_bytes = 0usize;
        for (p, n) in &mut named {
            // Read first: a collision-only model's shape is made from it.
            let collision = named_collision(dir, &n.name)?;
            if n.hidden() {
                let Some((mesh, _)) = &collision else {
                    return Err(format!("{p}: a model with \"visible\": false needs collision/{}.collision.json", n.name));
                };
                n.hide(mesh);
            }
            if !n.solid() && collision.is_some() {
                return Err(format!("{p}: a model with \"solid\": false has no collision: leave out collision/{}.collision.json", n.name));
            }
            let collision = collision.map(|(_, wire)| wire);
            // Every emitted part counts against the pack (64 before large packs): a model on the
            // four-level template is four parts, so only models with levels of their own go there.
            // A collision-only model has one level by now (`hide`): the one-level template.
            let like = template_for(n, table)?;
            let shape = n.for_donor(like);
            let borrowed = match n.picture_path()?.filter(|name| name.starts_with('@')) {
                Some(name) if !m.area || !m.server_scripts.is_empty() =>
                    return Err(format!("{p}: only an area resource without server scripts wears another resource's picture ({name})")),
                Some(name) => {
                    if !worn.contains_key(name) {
                        let got = super::lent::borrow(dir, name).map_err(|e| format!("{p}: {name}: {e}"))?;
                        worn.insert(name.to_owned(), got);
                    }
                    Some(worn[name].0.digest.clone())
                }
                None => None,
            };
            let picture = if borrowed.is_some() { None } else if let Some(name) = n.picture_path()? {
                use base64::Engine as _;
                use sixm_script::model_picture as pic;
                let relative = if name.starts_with("models/") { name.to_owned() } else {
                    format!("{}/{name}", p.rsplit_once('/').ok_or("missing model folder")?.0)
                };
                let bytes = super::bounded_file(dir, &relative, pic::MAX_PNG_BYTES, "picture exceeds 8 MiB")
                    .map_err(|e| format!("{relative}: {e}"))?;
                pic::picture(&bytes).map_err(|e| format!("{relative}: {e}"))?;
                Some((base64::engine::general_purpose::STANDARD.encode(&bytes), larp_net::update::sha256_hex(&bytes)))
            } else { None };
            // Mix UV and image content into the key. Republishing a name with
            // different pixels must not pick up a previous process-owned texture.
            let mut keyed_text = if let Some((png, _)) = picture.as_ref() {
                let uv_png = n.sidecar(like, 1, png.clone())?;
                let digest = larp_net::update::sha256_hex(uv_png.as_bytes());
                format!("{shape}\0{digest}")
            } else if let Some(digest) = &borrowed {
                // By its SHA-256: another page is another picture, and so another model.
                let uv = n.sidecar_as(like, 1, None, Some(digest.clone()))?;
                format!("{shape}\0{}", larp_net::update::sha256_hex(uv.as_bytes()))
            } else { shape.clone() };
            // A changed material is a changed model too (a game sets it when it makes the key).
            if n.material != Default::default() {
                keyed_text = format!("{keyed_text}\0material\0{}", n.material.name());
            }
            // Walk-through or not is a changed model too (a game keeps it per key).
            if !n.solid() {
                keyed_text = format!("{keyed_text}\0solid\0false");
            }
            // A changed collision mesh is a changed model: a key of its own.
            if let Some(wire) = &collision {
                keyed_text = format!("{keyed_text}\0collision\0{}", larp_net::update::sha256_hex(wire.as_bytes()));
            }
            let key = own_key(resource, &n.name, &keyed_text);
            if let Some(wire) = sixm_script::model_material::write(key, n.material) {
                account_pack(&mut outgoing_parts, &mut outgoing_bytes, 0, wire.len())
                    .map_err(|e| format!("{p}: {e}"))?;
                files.insert(sixm_script::model_material::sidecar_for(p), wire);
            }
            if let Some(wire) = sixm_script::model_solid::write(key, n.solid()) {
                account_pack(&mut outgoing_parts, &mut outgoing_bytes, 0, wire.len())
                    .map_err(|e| format!("{p}: {e}"))?;
                files.insert(sixm_script::model_solid::sidecar_for(p), wire);
            }
            if let Some(wire) = collision {
                account_pack(&mut outgoing_parts, &mut outgoing_bytes, 0, wire.len())
                    .map_err(|e| format!("{p}: {e}"))?;
                files.insert(sixm_script::model_collision::sidecar_for(p), wire);
            }
            if let Some(digest) = borrowed {
                let wire = n.sidecar_as(like, key, None, Some(digest))?;
                sidecar_bytes += wire.len();
                if sidecar_bytes > MAX_BYTES {
                    return Err("model pictures exceed a resource's client files (24 MiB)".into());
                }
                files.insert(sixm_script::model_picture::sidecar_for(p), wire);
            }
            if let Some((png, digest)) = picture {
                // Each picture once per resource; the sidecar names it. Games that don't read
                // shared pictures are given it inside the sidecar again (`model_picture::inline`).
                let wire = n.sidecar_as(like, key, None, Some(digest.clone()))?;
                sidecar_bytes += wire.len();
                let shared = sixm_script::model_picture::shared_for(&digest);
                if !files.contains_key(&shared) {
                    sidecar_bytes += png.len();
                    files.insert(shared, png);
                }
                if sidecar_bytes > MAX_BYTES {
                    return Err("model pictures exceed a resource's client files (24 MiB)".into());
                }
                files.insert(sixm_script::model_picture::sidecar_for(p), wire);
            }
            let text = keyed(&shape, key, like.key());
            let parts = validate(&text).map_err(|e| format!("{p}: {e}"))?;
            account_pack(&mut outgoing_parts, &mut outgoing_bytes, parts, text.len())
                .map_err(|e| format!("{p}: {e}"))?;
            // Named LODs may be copied to several donor LODs. Warn once per
            // authored part, not once for every copied or blank donor part.
            for (i, part) in n.parts.iter().enumerate() {
                warnings.extend(named_winding_warning(p, i as u16, part));
            }
            files.insert(p.clone(), text);
            names.insert(n.name.clone(), key);
        }
    }
    Ok((files, names, needs_large_model_packs(m.models.len(), outgoing_parts, outgoing_bytes)))
}

/// The most bytes of one collision sidecar's JSON read (the largest mesh, written out loosely).
const COLLISION_JSON_BYTES: usize = 32 * 1024 * 1024;

/// A named model's collision mesh, `collision/<name>.collision.json` in its resource (from the
/// city converter or written by hand), checked and in the form every game gets it in; `None`
/// when the resource has none for it.
fn named_collision(dir: &Path, name: &str) -> Result<Option<(sixm_script::model_collision::Mesh, String)>, String> {
    use sixm_script::model_collision as col;
    let relative = format!("collision/{name}.collision.json");
    if !dir.join(&relative).is_file() {
        return Ok(None);
    }
    let bytes = super::bounded_file(dir, &relative, COLLISION_JSON_BYTES, "collision sidecar exceeds 32 MiB")
        .map_err(|e| format!("{relative}: {e}"))?;
    let text = String::from_utf8(bytes).map_err(|e| format!("{relative}: {e}"))?;
    let mesh = col::from_json(&text).map_err(|e| format!("{relative}: {e}"))?;
    let wire = col::to_wire(&mesh);
    Ok(Some((mesh, wire)))
}

/// What every named model is shaped like in a game until its own shape goes in: a one-part prop
/// whose drawable is found and grown live. Its key's model info and file are copied; the prop
/// itself is never touched.
const TEMPLATE: u64 = 0x441b_6c55_5b26_8ee6;

#[cfg(test)]
fn template() -> Result<&'static super::names::Donor, String> {
    template_in(super::names::table())
}

fn template_in(table: &[super::names::Donor]) -> Result<&super::names::Donor, String> {
    table.iter().find(|d| d.key() == TEMPLATE).ok_or_else(|| "the model template is missing from the donor table".to_owned())
}

/// The template a named model is shaped like: the four-level one (`TEMPLATE_LODS`, marked in the
/// donor table once proven live) for a model that authors two or more levels, else [`TEMPLATE`].
/// A one-level model stays on [`TEMPLATE`] even when the four-level one is there: on it, the
/// same shape would go out four times (four parts, four times the bytes) for nothing.
fn template_for<'a>(n: &Named, table: &'a [super::names::Donor]) -> Result<&'a super::names::Donor, String> {
    // Named::read refuses a lod listed twice: parts are levels.
    match super::names::lod_template(table) {
        Some(lods) if n.parts.len() >= 2 => Ok(lods),
        _ => template_in(table),
    }
}

/// The top 16 bits of every own key: none of the game's keys seen has them, and a game that has
/// one anyway refuses the model rather than take it over.
const OWN: u64 = 0x5A5A << 48;

/// A named model's own key: from the resource, the name and the model itself, so the same model
/// has the same key in every game and on every start, and a changed one a new key (a game keeps a
/// key's shape until it exits).
fn own_key(resource: &str, name: &str, text: &str) -> u64 {
    let hex = larp_net::update::sha256_hex(format!("{resource}\0{name}\0{text}").as_bytes());
    OWN | u64::from_str_radix(&hex[..12], 16).unwrap_or(1).max(1)
}

/// The model file with its own key and its template.
fn keyed(text: &str, key: u64, like: u64) -> String {
    let mut v: serde_json::Value = serde_json::from_str(text).expect("for_donor writes JSON");
    v["key"] = format!("{key:#018x}").into();
    v["like"] = format!("{like:#018x}").into();
    v.to_string()
}

#[cfg(test)]
pub(super) mod tests {
    #[test]
    fn escalation_uses_the_emitted_declaration_file_and_byte_limits() {
        let bytes = 16 * 1024 * 1024;
        assert!(!super::needs_large_model_packs(16, 64, bytes));
        assert!(super::needs_large_model_packs(16, 64, bytes + 1));
        assert!(super::needs_large_model_packs(17, 17, 1000));
        assert!(super::needs_large_model_packs(2, 65, 1000));
    }

    #[test]
    fn outgoing_pack_counts_actual_parts_and_bytes_across_files() {
        let (mut parts, mut bytes) = (0, 0);
        // 9,000 parts (released games read 4,096): no count, only the bundle's bytes.
        for _ in 0..9000 { account_pack(&mut parts, &mut bytes, 1, 100).unwrap(); }
        assert_eq!((parts, bytes), (9000, 900_000));
        account_pack(&mut parts, &mut bytes, 1, MAX_BYTES - 900_000).unwrap();
        assert!(account_pack(&mut parts, &mut bytes, 0, 1).unwrap_err().contains("MiB"));
        assert_eq!((parts, bytes), (9001, MAX_BYTES));
    }
    #[test]
    fn winding_warning_requires_a_closed_consistently_wound_part() {
        // Hard-edged cube: each of the six sides has its own four corners.
        let xyz = [[0.,0.,0.], [1.,0.,0.], [1.,1.,0.], [0.,1.,0.],
                   [0.,0.,1.], [1.,0.,1.], [1.,1.,1.], [0.,1.,1.]];
        let mut corners = Vec::new();
        let mut faces = Vec::new();
        for quad in [[0,3,2,1], [4,5,6,7], [0,1,5,4],
                     [1,2,6,5], [2,3,7,6], [3,0,4,7]] {
            let i = corners.len() as u32;
            for k in quad {
                let [x,y,z] = xyz[k];
                corners.push([x + 100., y, z, 0., 0., 1.]);
            }
            faces.extend([[i,i+1,i+2], [i,i+2,i+3]]);
        }
        let warn = |f: &[[u32; 3]]| winding_warning("models/cube.model.json", 3, 1, &corners, f);
        assert_eq!(closed_signed_volume(&corners, &faces), Some(1.0));
        assert!(warn(&faces).unwrap().contains("cube.model.json: part 3 LOD 1: faces wind the wrong way"));
        assert!(warn(&faces[..2]).is_none(), "open quad");
        assert!(warn(&faces[..10]).is_none(), "open cube");
        faces.push(faces[0]);
        assert!(warn(&faces).is_none(), "nonmanifold edge");
        faces.pop();
        faces[0].swap(1,2);
        assert!(warn(&faces).is_none(), "inconsistent winding");
        faces[0].swap(1,2);
        for f in &mut faces { f.swap(1,2); }
        assert_eq!(closed_signed_volume(&corners, &faces), Some(-1.0));
        assert!(warn(&faces).is_none(), "clockwise");
        for f in &mut faces { f.swap(1,2); }

        // A pictured named part: U and V after each corner's place and
        // normal still give the warning.
        let pictured = NamedPart {
            lod: 1,
            picture: Some("models/cube.png".into()),
            corners: corners.iter().map(|c| [c.as_slice(), &[0.5, 0.5]].concat()).collect(),
            faces: faces.clone(),
        };
        assert!(named_winding_warning("models/cube.model.json", 3, &pictured).unwrap().contains("part 3 LOD 1: faces wind the wrong way"));
        for f in &mut faces { f.swap(1,2); }
        let pictured = NamedPart { faces: faces.clone(), ..pictured };
        assert!(named_winding_warning("models/cube.model.json", 3, &pictured).is_none(), "clockwise");
    }

    use super::*;

    const SHA: &str = "4505b9a7a2643c1d017b13a71b1fdec6a2c374cb7f70a3795dc7a8e48cd8c9f2";

    fn data() -> String {
        format!(r#"{{"version":1,"parts":[{{"part":0,"lod":0,"low":[-1,-1,0],"high":[1,1,2],
            "points":[2400,"{SHA}"],"triangles":[672,"{SHA}"],
            "corners":[[0,0,0,0,0,1],[1,0,0,0,0,1],[0,1,2,0,0,1]],"faces":[[0,1,2]]}}]}}"#)
    }

    #[test]
    fn named_pictures_require_uvs_on_every_corner_and_a_resource_png() {
        let text = r#"{"version":1,"name":"tile","picture":"models/tile.png","parts":[
            {"corners":[[0,0,0,0,0,1,-1,0],[2,0,0,0,0,1,1,0],[0,1,0,0,0,1,-1,1]],"faces":[[0,1,2]]}]}"#;
        assert!(Named::read(text).unwrap().is_some());
        assert!(Named::read(&text.replace("models/tile.png", "../tile.png")).is_err());
        assert!(Named::read(&text.replace(",-1,0]", "]")).is_err());
    }

    #[test]
    fn strict_schema() {
        assert_eq!(validate(&data()), Ok(1));
        for (from, to) in [
            ("\"version\":1", "\"version\":2"),
            ("\"lod\":0", "\"lod\":4"),
            ("[2400,", "[0,"),
            (SHA, "abc"),
            ("[0,1,2,0,0,1]", "[0,1,3000,0,0,1]"),
            ("[0,1,2,0,0,1]", "[0,1,2,0,0,2]"),
            ("[[0,1,2]]", "[[0,1,3]]"),
            ("\"high\":[1,1,2]", "\"high\":[1,1,-1]"),
            ("\"faces\"", "\"script\":1,\"faces\""),
        ] {
            assert!(validate(&data().replacen(from, to, 1)).is_err(), "{to}");
        }
        let mut twice: serde_json::Value = serde_json::from_str(&data()).unwrap();
        let part = twice["parts"][0].clone();
        twice["parts"].as_array_mut().unwrap().push(part);
        assert!(validate(&twice.to_string()).unwrap_err().contains("twice"));
    }

    #[test]
    fn declarations_checked_before_io() {
        let path = "models/kiosk.model.json";
        let mut m = Manifest { models: vec![path.into(), "models/Kiosk.model.json".into()], ..Default::default() };
        let dir = Path::new("missing");
        assert!(load("t", dir, &m, &mut Vec::new()).unwrap_err().contains("duplicate"));
        m.models.pop();
        m.files.push(path.into());
        assert!(load("t", dir, &m, &mut Vec::new()).unwrap_err().contains("models-only"));
        m.client_scripts.push("client.luau".into());
        assert!(load("t", dir, &m, &mut Vec::new()).unwrap_err().contains("duplicate"));
        m.files.clear();
        for p in ["../a.model.json", "models/a.json", "maps/a.model.json"] {
            m.models = vec![p.into()];
            assert!(load("t", dir, &m, &mut Vec::new()).unwrap_err().contains("expected models/"));
        }
    }

    #[test]
    fn only_declared_files_are_content_in_the_bundle() {
        let dir = std::env::temp_dir().join(format!("sixm-models-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::write(dir.join("models/kiosk.model.json"), data()).unwrap();
        std::fs::write(dir.join("models/extra.model.json"), data()).unwrap();
        std::fs::write(dir.join("client.luau"), "").unwrap();
        let mut m = Manifest {
            models: vec!["models/kiosk.model.json".into()],
            client_scripts: vec!["client.luau".into()],
            files: vec!["models/extra.model.json".into()],
            ..Default::default()
        };
        let bundle = super::super::client_bundle("demo", &dir, &m, None, &Default::default()).unwrap();
        assert!(bundle.files.contains_key("models/extra.model.json"));
        let (maps, models) = sixm_script::content::declared(&bundle.files).unwrap();
        assert!(maps.is_empty());
        assert_eq!(models.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), ["models/kiosk.model.json"]);
        m.files = vec![sixm_script::content::INDEX.into()];
        assert!(super::super::client_bundle("demo", &dir, &m, None, &Default::default()).unwrap_err().contains("reserved"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn older_games_get_the_bundle_without_models_past_their_limit() {
        let dir = std::env::temp_dir().join(format!("sixm-legacy-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::write(dir.join("client.luau"), "print(1)").unwrap();
        // A small model: everyone gets the same files.
        std::fs::write(dir.join("models/small.model.json"), data()).unwrap();
        let m = Manifest { models: vec!["models/small.model.json".into()], client_scripts: vec!["client.luau".into()], ..Default::default() };
        let bundle = super::super::client_bundle("demo", &dir, &m, None, &Default::default()).unwrap();
        assert!(super::super::legacy_bundle(&bundle, &m, false).is_none());
        // Past 2 MiB of models: older games get the script and no models.
        let big = format!("{}{}", data(), " ".repeat(2_200_000));
        assert!(big.len() > 2 * 1024 * 1024);
        std::fs::write(dir.join("models/small.model.json"), &big).unwrap();
        let bundle = super::super::client_bundle("demo", &dir, &m, None, &Default::default()).unwrap();
        let legacy = super::super::legacy_bundle(&bundle, &m, false).expect("a legacy bundle");
        assert!(legacy.files.contains_key("client.luau") && !legacy.files.contains_key("models/small.model.json"));
        assert!(legacy.is_whole() && legacy.hash != bundle.hash && legacy.size() <= larp_net::proto::LEGACY_BUNDLE);
        assert!(sixm_script::content::declared(&legacy.files).map_or(true, |(maps, models)| maps.is_empty() && models.is_empty()));
        // With a map: kept for older games, unless it places named models, whose model files
        // they don't get (it would show the donors' stock props).
        std::fs::create_dir_all(dir.join("maps")).unwrap();
        std::fs::write(dir.join("maps/a.map.json"), r#"{"version":1,"objects":[{"model":"0x29d36e3922988b3d","pos":[0,0,0],"rotation":[0,0,0],"distance":150,"solid":true,"frozen":false}]}"#).unwrap();
        let m = Manifest { maps: vec!["maps/a.map.json".into()], ..m };
        let bundle = super::super::client_bundle("demo", &dir, &m, None, &Default::default()).unwrap();
        let plain = super::super::legacy_bundle(&bundle, &m, false).expect("a legacy bundle");
        assert!(plain.files.contains_key("maps/a.map.json") && !plain.files.contains_key("models/small.model.json"));
        let named = super::super::legacy_bundle(&bundle, &m, true).expect("a legacy bundle");
        assert!(!named.files.contains_key("maps/a.map.json") && named.files.contains_key("client.luau"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn small_keyed_bundle_strips_only_keyed_content_for_an_unkeyed_client() {
        let (owned, stock, map, empty) = ("models/owned.model.json", "models/stock.model.json", "maps/a.map.json", "maps/b.map.json");
        let key = "0x5a5a000000000001";
        let files = BTreeMap::from([
            (owned.into(), format!(r#"{{"key":"{key}","like":"0x0000000000000002"}}"#)),
            (stock.into(), "{}".into()),
            ("client.luau".into(), "".into()),
            (map.into(), format!(r#"{{"version":1,"objects":[{{"model":"{key}"}},{{"model":"0x0000000000000002"}}]}}"#)),
            (empty.into(), format!(r#"{{"version":1,"hide":[{{"model":"{key}"}}]}}"#)),
        ]);
        let m = Manifest { models: vec![owned.into(), stock.into()], maps: vec![map.into(), empty.into()], ..Default::default() };
        let full = larp_net::proto::Bundle::new("demo", vec!["client.luau".into()], files);
        assert!(super::super::legacy_bundle(&full, &m, true).is_none());
        let fallback = super::super::keyless_bundle(&full, &m).unwrap();
        let (maps, models) = sixm_script::content::declared(&fallback.files).unwrap();
        assert_eq!(maps.len(), 1);
        assert_eq!(models.len(), 1);
        assert!(!fallback.files.contains_key(owned) && !fallback.files.contains_key(empty));
        assert!(fallback.files.contains_key(stock) && fallback.files.contains_key("client.luau"));
        let map: serde_json::Value = serde_json::from_str(&fallback.files[map]).unwrap();
        assert_eq!(map["objects"].as_array().unwrap().len(), 1);
        assert_eq!(map["objects"][0]["model"], "0x0000000000000002");
    }

    #[test]
    fn a_keyless_bundle_keeps_a_map_s_lights_and_a_map_of_only_lights() {
        let (owned, mixed, lit) = ("models/owned.model.json", "maps/a.map.json", "maps/b.map.json");
        let key = "0x5a5a000000000001";
        let light = r#"{"pos":[1,2,3],"colour":[255,0,0]}"#;
        let files = BTreeMap::from([
            (owned.into(), format!(r#"{{"key":"{key}","like":"0x0000000000000002"}}"#)),
            ("client.luau".into(), "".into()),
            (mixed.into(), format!(r#"{{"version":1,"objects":[{{"model":"{key}"}}],"lights":[{light}]}}"#)),
            (lit.into(), format!(r#"{{"version":1,"lights":[{light}]}}"#)),
        ]);
        let m = Manifest { models: vec![owned.into()], maps: vec![mixed.into(), lit.into()], ..Default::default() };
        let full = larp_net::proto::Bundle::new("demo", vec!["client.luau".into()], files);
        let fallback = super::super::keyless_bundle(&full, &m).unwrap();
        let (maps, _) = sixm_script::content::declared(&fallback.files).unwrap();
        assert_eq!(maps.len(), 2, "the keyed object goes, the lights stay");
        let mixed: serde_json::Value = serde_json::from_str(&fallback.files[mixed]).unwrap();
        assert_eq!((mixed["objects"].as_array().unwrap().len(), mixed["lights"].as_array().unwrap().len()), (0, 1));
        assert!(fallback.files.contains_key(lit));
    }

    #[test]
    fn an_area_resource_is_maps_and_named_models_and_its_area_comes_from_its_maps() {
        let dir = std::env::temp_dir().join(format!("sixm-area-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::create_dir_all(dir.join("maps")).unwrap();
        std::fs::write(dir.join("models/slab.model.json"), r#"{"version":1,"name":"slab","parts":[
            {"corners":[[0,0,0,0,0,1],[4,0,0,0,0,1],[4,4,0,0,0,1]],"faces":[[0,1,2]]}]}"#).unwrap();
        std::fs::write(dir.join("maps/a.map.json"), r#"{"version":1,"objects":[
            {"model":"slab","pos":[100,200,0],"rotation":[0,0,0],"distance":50,"solid":true,"frozen":true},
            {"model":"slab","pos":[-300,210,0],"rotation":[0,0,0],"distance":20,"solid":true,"frozen":true}]}"#).unwrap();
        let m = Manifest { models: vec!["models/slab.model.json".into()], maps: vec!["maps/a.map.json".into()],
            area: true, ..Default::default() };
        assert_eq!(super::super::area_rules(&m, false), Ok(()));
        let (bundle, picks, _) = super::super::client_bundle_picked("city_1", &dir, &m, None, &Default::default(), &mut Vec::new()).unwrap();
        let area = super::super::bundle_area(&bundle, &m).unwrap();
        // Where the slabs stand; how far they are drawn is the reach, not part of the box.
        assert_eq!(area, sixm_script::content::Area { low: [-300., 200.], high: [100., 210.], reach: 50. });
        // The maps name the model by its key, which games turn into the model's own.
        assert!(bundle.files["maps/a.map.json"].contains(&format!("{:#018x}", picks["slab"])));
        // Not an area resource: client scripts, a page, a FiveM manifest, no maps.
        for bad in [
            Manifest { client_scripts: vec!["c.luau".into()], ..Manifest { area: true, ..m.clone() } },
            Manifest { ui_page: Some("ui/index.html".into()), ..Manifest { area: true, ..m.clone() } },
            Manifest { maps: Vec::new(), ..Manifest { area: true, ..m.clone() } },
        ] {
            assert!(super::super::area_rules(&bad, false).unwrap_err().contains("area"));
        }
        assert!(super::super::area_rules(&m, true).is_err());
        // A stock model changed: refused, since games near and far must agree on stock parts.
        std::fs::write(dir.join("models/cone.model.json"), data()).unwrap();
        let stock = Manifest { models: vec!["models/slab.model.json".into(), "models/cone.model.json".into()], ..m.clone() };
        let (bundle, _, _) = super::super::client_bundle_picked("city_1", &dir, &stock, None, &Default::default(), &mut Vec::new()).unwrap();
        assert!(super::super::bundle_area(&bundle, &stock).unwrap_err().contains("models/cone.model.json"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pictures_and_collision_count_with_models_not_with_what_every_game_takes() {
        use sixm_script::model_collision as col;
        let dir = std::env::temp_dir().join(format!("sixm-sidecars-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::create_dir_all(dir.join("collision")).unwrap();
        // Five meshes of 60,000 corners and triangles: about 7 MiB of sidecars, past the 6 MiB
        // every game takes, which older games never get (they take no sidecar).
        let n = 60_000usize;
        let vertices: Vec<String> = (0..n).map(|i| format!("[{},{},{}]", (i % 300) as f32, (i / 300) as f32, (i % 7) as f32)).collect();
        let triangles: Vec<String> = (0..n).map(|i| format!("[{},{},{}]", i % (n - 2), i % (n - 2) + 1, i % (n - 2) + 2)).collect();
        let mesh = format!(r#"{{"version":1,"vertices":[{}],"triangles":[{}],"materials":[]}}"#, vertices.join(","), triangles.join(","));
        let mut models = Vec::new();
        for i in 0..5 {
            let path = format!("models/m{i}.model.json");
            std::fs::write(dir.join(&path), format!(r#"{{"version":1,"name":"m{i}","parts":[
                {{"corners":[[0,0,0,0,0,1],[4,0,0,0,0,1],[4,4,0,0,0,1]],"faces":[[0,1,2]]}}]}}"#)).unwrap();
            std::fs::write(dir.join(format!("collision/m{i}.collision.json")), &mesh).unwrap();
            models.push(path);
        }
        let m = Manifest { models, ..Default::default() };
        let bundle = super::super::client_bundle("demo", &dir, &m, None, &Default::default()).unwrap();
        let sidecars: usize = bundle.files.iter().filter(|(p, _)| p.starts_with(col::SIDECAR_PREFIX)).map(|(_, t)| t.len()).sum();
        assert!(sidecars > larp_net::proto::LEGACY_BUNDLE, "{sidecars}");
        let legacy = super::super::legacy_bundle(&bundle, &m, true).expect("a legacy bundle");
        assert!(legacy.size() <= larp_net::proto::LEGACY_BUNDLE);
        assert!(!legacy.files.keys().any(|p| p.starts_with(col::SIDECAR_PREFIX)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_named_models_collision_sidecar_ships_checked_and_compact() {
        use sixm_script::model_collision as col;
        let dir = std::env::temp_dir().join(format!("sixm-collision-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::create_dir_all(dir.join("collision")).unwrap();
        let path = "models/slab.model.json";
        std::fs::write(dir.join(path), r#"{"version":1,"name":"slab","parts":[
            {"corners":[[0,0,0,0,0,1],[4,0,0,0,0,1],[4,4,0,0,0,1],[0,4,0,0,0,1]],"faces":[[0,1,2],[0,2,3]]}]}"#).unwrap();
        let m = Manifest { models: vec![path.into()], ..Default::default() };
        let load_it = || load("r", &dir, &m, &mut Vec::new());
        // No sidecar: no collision file.
        let (plain, names, _) = load_it().unwrap();
        assert!(!plain.contains_key(&col::sidecar_for(path)));
        // A good one: the mesh, compact, beside the model, under a key of its own.
        let quad = r#"{"version":1,"vertices":[[0,0,0],[4,0,0],[4,4,0],[0,4,0]],"triangles":[[0,1,2],[0,2,3]],"materials":[]}"#;
        std::fs::write(dir.join("collision/slab.collision.json"), quad).unwrap();
        let (files, with, _) = load_it().unwrap();
        let wire = &files[&col::sidecar_for(path)];
        let mesh = col::from_wire(wire).unwrap();
        assert_eq!((mesh.vertices.len(), mesh.triangles.len()), (4, 2));
        assert_eq!(wire.len(), (16 + 4 * 12 + 2 * 6usize).div_ceil(3) * 4, "binary: 12 bytes a vertex, 6 a triangle");
        assert_ne!(names["slab"], with["slab"], "collision changes the model's key");
        // Every refusal refuses the resource, naming the file.
        for bad in [quad.replace("\"version\":1", "\"version\":2"), quad.replace("[0,2,3]", "[0,2,9]"),
            quad.replace("[4,4,0]", "[4,4,1200]"), quad.replace("\"materials\":[]", "\"materials\":[1]")] {
            std::fs::write(dir.join("collision/slab.collision.json"), bad).unwrap();
            assert!(load_it().unwrap_err().contains("collision/slab.collision.json"));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A resource folder of named models (name -> file text) and an ordinary one, for [`load_in`].
    fn resource_of(tag: &str, files: &[(String, String)]) -> (std::path::PathBuf, Manifest) {
        let dir = std::env::temp_dir().join(format!("sixm-lodtpl-{tag}-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        let mut m = Manifest::default();
        for (name, text) in files {
            let path = format!("models/{name}.model.json");
            std::fs::write(dir.join(&path), text).unwrap();
            m.models.push(path);
        }
        (dir, m)
    }

    fn named_levels(name: &str, lods: &[u8]) -> String {
        let parts: Vec<String> = lods.iter().map(|l| {
            let s = 1.0 + f32::from(*l);
            format!(r#"{{"lod":{l},"corners":[[0,0,0,0,0,1],[{s},0,0,0,0,1],[0,{s},1,0,0,1]],"faces":[[0,1,2]]}}"#)
        }).collect();
        format!(r#"{{"version":1,"name":"{name}","parts":[{}]}}"#, parts.join(","))
    }

    #[test]
    fn a_model_of_several_levels_goes_on_the_four_level_template() {
        let table = super::super::names::test_templates();
        let (dir, m) = resource_of("pick", &[
            ("flat".into(), named_levels("flat", &[0])),
            ("tower".into(), named_levels("tower", &[0, 1, 3])),
        ]);
        let (files, names, large) = load_in("r", &dir, &m, &mut Vec::new(), &table).unwrap();
        let flat: serde_json::Value = serde_json::from_str(&files["models/flat.model.json"]).unwrap();
        let tower: serde_json::Value = serde_json::from_str(&files["models/tower.model.json"]).unwrap();
        // One level: the one-level template, one part.
        assert_eq!(flat["like"], "0x441b6c555b268ee6");
        assert_eq!(flat["parts"].as_array().unwrap().len(), 1);
        // Three levels: the four-level template, each of its levels a part, with the template's
        // fingerprints; its lod 2 is the authored lod 1 (the nearest finer one).
        assert_eq!(tower["like"], "0x00000000000004d4");
        let parts = tower["parts"].as_array().unwrap();
        assert_eq!(parts.iter().map(|p| p["lod"].as_u64().unwrap()).collect::<Vec<_>>(), [0, 1, 2, 3]);
        assert_eq!(parts.iter().map(|p| p["points"][0].as_u64().unwrap()).collect::<Vec<_>>(), [27560, 13780, 6890, 3445]);
        assert_eq!(parts.iter().map(|p| p["corners"][1][0].as_f64().unwrap()).collect::<Vec<_>>(), [1.0, 2.0, 2.0, 4.0]);
        assert!(!large);
        assert_eq!(validate(&files["models/tower.model.json"]), Ok(4));
        // Its own key, and another than on the one-level template: a stale shape is never reused.
        let one_level = load_in("r", &dir, &m, &mut Vec::new(), &table[..1]).unwrap();
        assert_ne!(names["tower"], one_level.1["tower"]);
        assert_eq!(names["flat"], one_level.1["flat"], "a one-level model is untouched by the four-level template");
        // Without TEMPLATE_LODS the levels model stays where it was: lod 0 on the one-level template.
        let old: serde_json::Value = serde_json::from_str(&one_level.0["models/tower.model.json"]).unwrap();
        assert_eq!(old["like"], "0x441b6c555b268ee6");
        assert_eq!(old["parts"].as_array().unwrap().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_built_in_levels_template_fills_its_four_levels() {
        // 0xdff5922bb7bdffa2: all four levels grew live (lodpass, 2026-12-21, 7e81844c).
        let (dir, m) = resource_of("builtin", &[
            ("flat".into(), named_levels("flat", &[0])),
            ("tower".into(), named_levels("tower", &[0, 1, 3])),
        ]);
        let (files, _, large) = load_in("r", &dir, &m, &mut Vec::new(), super::super::names::table()).unwrap();
        let flat: serde_json::Value = serde_json::from_str(&files["models/flat.model.json"]).unwrap();
        let tower: serde_json::Value = serde_json::from_str(&files["models/tower.model.json"]).unwrap();
        assert_eq!(flat["like"], "0x441b6c555b268ee6");
        assert_eq!(flat["parts"].as_array().unwrap().len(), 1);
        assert_eq!(tower["like"], "0xdff5922bb7bdffa2");
        // Every level filled: the authored one at or finer than it (lod 2 gets the authored lod 1).
        let parts = tower["parts"].as_array().unwrap();
        assert_eq!(parts.iter().map(|p| (p["part"].as_u64().unwrap(), p["lod"].as_u64().unwrap())).collect::<Vec<_>>(), [(0, 0), (0, 1), (0, 2), (0, 3)]);
        assert_eq!(parts.iter().map(|p| p["points"][0].as_u64().unwrap()).collect::<Vec<_>>(), [38864, 20648, 10544, 5888]);
        assert_eq!(parts.iter().map(|p| p["corners"][1][0].as_f64().unwrap()).collect::<Vec<_>>(), [1.0, 2.0, 2.0, 4.0]);
        assert_eq!(validate(&files["models/tower.model.json"]), Ok(4), "four parts");
        assert!(!large);
        // Its switch distances: 0xdff5's own (a 1.5 m prop) scaled to the tower (4 x 4 x 1 m),
        // level 3's beyond (9998) left to the game; the one-level model keeps its template's.
        let scale = 33f32.sqrt() / 2. / 0.763_213;
        let got: Vec<f32> = tower["switch"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect();
        for (g, t) in got.iter().zip([3.580396f32, 5.049732, 7.1372595]) {
            assert!((g - t * scale).abs() < 0.01, "{got:?}");
        }
        assert!(flat.get("switch").is_none());
        // Drawn to twice its last switch (about 50 m here, so the least: 100 m); the one-level
        // model as its template is.
        assert_eq!(tower["draw"], serde_json::json!(100.0));
        assert!(flat.get("draw").is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_model_s_own_switch_distances_win_and_are_checked() {
        let with = |name: &str, lods: &[u8], switch: &str| named_levels(name, lods)
            .replacen(r#""parts""#, &format!(r#""switch":{switch},"parts""#), 1);
        let (dir, m) = resource_of("switch", &[("tower".into(), with("tower", &[0, 1, 3], "[20, 60, 150]"))]);
        let (files, names, _) = load_in("r", &dir, &m, &mut Vec::new(), super::super::names::table()).unwrap();
        let tower: serde_json::Value = serde_json::from_str(&files["models/tower.model.json"]).unwrap();
        assert_eq!(tower["switch"], serde_json::json!([20.0, 60.0, 150.0]));
        assert_eq!(tower["draw"], serde_json::json!(300.0), "twice the last switch");
        assert_eq!(validate(&files["models/tower.model.json"]), Ok(4));
        // Other distances, another key: a game keeps a key's distances as it keeps its shape.
        let (other_dir, other) = resource_of("switch2", &[("tower".into(), with("tower", &[0, 1, 3], "[20, 60, 151]"))]);
        assert_ne!(load_in("r", &other_dir, &other, &mut Vec::new(), super::super::names::table()).unwrap().1["tower"], names["tower"]);
        // Its own draw distance wins, on one level too; one not past its last switch is refused.
        let drawn = with("tower", &[0, 1, 3], "[20, 60, 150]").replacen(r#""parts""#, r#""draw":900,"parts""#, 1);
        let flat = named_levels("flat", &[0]).replacen(r#""parts""#, r#""draw":250,"parts""#, 1);
        let (draw_dir, dm) = resource_of("draw", &[("tower".into(), drawn), ("flat".into(), flat)]);
        let (files, ..) = load_in("r", &draw_dir, &dm, &mut Vec::new(), super::super::names::table()).unwrap();
        for (name, want) in [("tower", 900.0), ("flat", 250.0)] {
            let v: serde_json::Value = serde_json::from_str(&files[&format!("models/{name}.model.json")]).unwrap();
            assert_eq!(v["draw"], serde_json::json!(want), "{name}");
            assert!(validate(&files[&format!("models/{name}.model.json")]).is_ok());
        }
        std::fs::remove_dir_all(draw_dir).unwrap();
        for bad in [r#""draw":140,"switch":[20,60,150],"#, r#""draw":0.5,"#, r#""draw":7000,"#,
            // Past the last switch only before it is whole metres.
            r#""draw":150.9,"switch":[20,60,150.5],"#,
            // A last switch at the most a default draw reaches: it needs a draw of its own.
            r#""switch":[20,60,1500],"#, r#""switch":[20,60,6000],"#,
            // Levels drawn nearer than 2 m: no room for their switches.
            r#""draw":1.5,"#] {
            assert!(Named::read(&named_levels("t", &[0, 1]).replacen(r#""parts""#, &format!(r#"{bad}"parts""#), 1)).is_err(), "{bad}");
        }
        assert!(validated(r#"{"version":1,"draw":100,"parts":[]}"#).is_err(), "a draw distance only with a key");
        // Far switches with a draw past them pass, and the generated file reads back.
        for ok in [r#""switch":[20,60,1499.5],"#, r#""switch":[20,60,5998.5],"draw":6000,"#] {
            let n = Named::read(&named_levels("t", &[0, 1]).replacen(r#""parts""#, &format!(r#"{ok}"parts""#), 1)).unwrap().unwrap();
            let table = super::super::names::table();
            let donor = template_for(&n, table).unwrap();
            let text = keyed(&n.for_donor(donor), 0x5a5a_0000_0000_0001, donor.key());
            assert!(validate(&text).is_ok(), "{ok}: {text:.200}");
        }
        // A large model's scaled switches stay under its own draw distance.
        let near = named_levels("t", &[0, 1]).replacen(r#""parts""#, r#""draw":3.7,"parts""#, 1);
        let n = Named::read(&near).unwrap().unwrap();
        let donor = template_for(&n, super::super::names::table()).unwrap();
        assert!(validate(&keyed(&n.for_donor(donor), 0x5a5a_0000_0000_0001, donor.key())).is_ok());
        // Refused: not rising, out of range, not three, on one level.
        for (lods, bad) in [(&[0u8, 1][..], "[20, 20, 150]"), (&[0, 1], "[0.1, 60, 150]"), (&[0, 1], "[20, 60, 9000]"),
            (&[0, 1], "[20, 60]"), (&[0], "[20, 60, 150]")] {
            assert!(Named::read(&with("t", lods, bad)).is_err(), "{bad} on {lods:?}");
        }
        // The server's own field only rides with a key, and rising.
        let plain = r#"{"version":1,"switch":[1,2,3],"parts":[]}"#;
        assert!(validated(plain).is_err());
        let keyed_bad = tower.to_string().replacen("[20.0,60.0,150.0]", "[60.0,20.0,150.0]", 1);
        assert!(validate(&keyed_bad).is_err());
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(other_dir).unwrap();
    }

    #[test]
    fn keyed_games_before_level_distances_get_the_same_models_without_them() {
        // An under-cap resource mixing a named model of levels (switch + draw), a named model of
        // one level with a draw, a plain one and a stock model file.
        let (dir, m) = resource_of("mixed", &[
            ("tower".into(), named_levels("tower", &[0, 1, 3]).replacen(r#""parts""#, r#""switch":[20,60,150],"parts""#, 1)),
            ("flat".into(), named_levels("flat", &[0]).replacen(r#""parts""#, r#""draw":250,"parts""#, 1)),
            ("plain".into(), named_levels("plain", &[0])),
        ]);
        let (mut files, ..) = load_in("r", &dir, &m, &mut Vec::new(), super::super::names::table()).unwrap();
        files.insert("models/stock.model.json".into(), data());
        let m = Manifest { models: m.models.iter().cloned().chain(["models/stock.model.json".to_owned()]).collect(), ..m };
        let full = larp_net::proto::Bundle::new("mixed", vec![], files);
        assert!(full.size() <= larp_net::proto::LEGACY_BUNDLE, "under the cap");
        let older = super::super::levelless_bundle(&full, &m).expect("a variant without level distances");
        assert_ne!(older.hash, full.hash);
        // What a keyed game before them reads: version, key, like and parts only.
        for name in ["tower", "flat", "plain"] {
            let path = format!("models/{name}.model.json");
            let (was, now): (serde_json::Value, serde_json::Value) =
                (serde_json::from_str(&full.files[&path]).unwrap(), serde_json::from_str(&older.files[&path]).unwrap());
            let fields: Vec<&str> = now.as_object().unwrap().keys().map(String::as_str).collect();
            assert!(fields.iter().all(|f| ["version", "key", "like", "parts"].contains(f)), "{name}: {fields:?}");
            assert_eq!((&now["key"], &now["like"], &now["parts"]), (&was["key"], &was["like"], &was["parts"]), "{name}: same key and shape");
            assert!(validate(&older.files[&path]).is_ok());
        }
        assert!(full.files["models/tower.model.json"].contains("switch") && full.files["models/flat.model.json"].contains("draw"));
        assert_eq!(older.files["models/plain.model.json"], full.files["models/plain.model.json"], "nothing to leave out: unchanged");
        assert_eq!(older.files["models/stock.model.json"], full.files["models/stock.model.json"]);
        // Without level distances anywhere there is no variant.
        let (plain_dir, pm) = resource_of("plain", &[("plain".into(), named_levels("plain", &[0]))]);
        let (plain_files, ..) = load_in("r", &plain_dir, &pm, &mut Vec::new(), super::super::names::table()).unwrap();
        assert!(super::super::levelless_bundle(&larp_net::proto::Bundle::new("plain", vec![], plain_files), &pm).is_none());
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(plain_dir).unwrap();
    }

    #[test]
    fn a_draw_distance_is_past_the_last_switch_and_in_range() {
        assert!(draw_ok(100., Some(&[10., 20., 50.])) && !draw_ok(50., Some(&[10., 20., 50.])));
        assert!(draw_ok(1., None) && draw_ok(6000., None) && !draw_ok(0.9, None) && !draw_ok(f32::NAN, None));
        // In the whole metres an object keeps: 50.9 is 50 m, not past 50.2.
        assert!(!draw_ok(50.9, Some(&[10., 20., 50.2])) && draw_ok(51.2, Some(&[10., 20., 50.2])));
        // The default: twice the last switch, 100..1500, whole, past it; none from 1500 on.
        assert_eq!(default_draw(20.), Some(100.));
        assert_eq!(default_draw(150.25), Some(300.));
        assert_eq!(default_draw(1000.), Some(1500.));
        assert_eq!(default_draw(1499.5), Some(1500.));
        assert_eq!(default_draw(1500.), None);
        assert_eq!(default_draw(5999.), None);
    }

    #[test]
    fn scaled_switch_distances_stay_sane() {
        assert_eq!(scaled_switch([2., 4., 8., 9998.], 2., DRAW_MOST - 0.5), [4., 8., 16.]);
        // A tiny model: never nearer than 0.5 m, each 0.5 m past the last.
        assert_eq!(scaled_switch([0.1, 0.2, 0.3, 9998.], 1., DRAW_MOST - 0.5), [0.5, 1., 1.5]);
        // A huge one: the scale is capped, and the distances stay under the draw distance, so
        // the default one is past them.
        let far = scaled_switch([30., 40., 50., 9998.], 1e9, DRAW_MOST - 0.5);
        assert_eq!(far, [1498.5, 1499., 1499.5]);
        assert!(switch_ok(&far) && default_draw(far[2]) == Some(1500.), "{far:?}");
        // Under an own draw distance too, in its whole metres.
        let under = scaled_switch([30., 40., 50., 9998.], 400., 250.9_f32.floor() - 0.5);
        assert!(switch_ok(&under) && draw_ok(250.9, Some(&under)), "{under:?}");
        assert!(switch_ok(&scaled_switch([3.58, 5.05, 7.14, 9998.], f32::NAN, DRAW_MOST - 0.5)));
    }

    #[test]
    fn four_level_models_count_four_parts_each_toward_the_pack() {
        let table = super::super::names::test_templates();
        // 16 models of two levels on the four-level template: 64 parts, the most without large packs.
        let files: Vec<(String, String)> = (0..16).map(|i| (format!("m{i:02}"), named_levels(&format!("m{i:02}"), &[0, 1]))).collect();
        let (dir, m) = resource_of("count", &files);
        let (out, _, large) = load_in("r", &dir, &m, &mut Vec::new(), &table).unwrap();
        assert_eq!(out.values().map(|t| validate(t).unwrap()).sum::<usize>(), 64);
        assert!(!large, "64 parts in 16 files");
        std::fs::remove_dir_all(&dir).unwrap();
        // One part more: an ordinary five-part file in place of a named one is 60 + 5 = 65 parts
        // in the same 16 files.
        let mut files = files;
        let mut five: serde_json::Value = serde_json::from_str(&data()).unwrap();
        let first = five["parts"][0].clone();
        for (part, lod) in [(0, 1), (0, 2), (0, 3), (1, 0)] {
            let mut p = first.clone();
            (p["part"], p["lod"]) = (part.into(), lod.into());
            five["parts"].as_array_mut().unwrap().push(p);
        }
        files[15] = ("stock".into(), five.to_string());
        let (dir, m) = resource_of("count2", &files);
        let (_, _, large) = load_in("r", &dir, &m, &mut Vec::new(), &table).unwrap();
        assert!(large, "65 parts in 16 files asks for large packs");
        // The same files on the one-level template: 15 + 5 parts, never large.
        let (_, _, large) = load_in("r", &dir, &m, &mut Vec::new(), &table[..1]).unwrap();
        assert!(!large);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_collision_only_model_ships_its_mesh_and_a_shape_of_no_area() {
        use sixm_script::model_collision as col;
        let dir = std::env::temp_dir().join(format!("sixm-hidden-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::create_dir_all(dir.join("collision")).unwrap();
        let path = "models/ground.model.json";
        let hidden = r#"{"version":1,"name":"ground","visible":false}"#;
        std::fs::write(dir.join(path), hidden).unwrap();
        let m = Manifest { models: vec![path.into()], ..Default::default() };
        let load_it = || load("r", &dir, &m, &mut Vec::new());
        // No collision: refused, naming what is missing.
        assert!(load_it().unwrap_err().contains("collision/ground.collision.json"));
        let quad = r#"{"version":1,"vertices":[[-3,-2,0],[5,-2,0],[5,6,1],[-3,6,1]],"triangles":[[0,1,2],[0,2,3]],"materials":[]}"#;
        std::fs::write(dir.join("collision/ground.collision.json"), quad).unwrap();
        let (files, names, _) = load_it().unwrap();
        assert!(names.contains_key("ground"));
        assert_eq!(col::from_wire(&files[&col::sidecar_for(path)]).unwrap().triangles.len(), 2);
        // The model file every game gets: valid, keyed, one triangle of no area across the bottom of the mesh's box.
        assert_eq!(validate(&files[path]), Ok(1));
        let v: serde_json::Value = serde_json::from_str(&files[path]).unwrap();
        assert!(v.get("visible").is_none(), "older games refuse unknown fields: none is sent");
        // One level: the one-level template, even where the four-level one is in the table.
        assert_eq!(v["like"], format!("{TEMPLATE:#018x}"));
        let part = &v["parts"][0];
        assert_eq!(part["faces"], serde_json::json!([[0, 1, 2]]));
        let c = |i: usize| -> Vec<f64> { (0..3).map(|k| part["corners"][i][k].as_f64().unwrap()).collect() };
        assert_eq!((c(0), c(1), c(2)), (vec![-3., -2., 0.], vec![5., 6., 0.], vec![-3., -2., 0.]));
        // A changed mesh is a changed key.
        std::fs::write(dir.join("collision/ground.collision.json"), quad.replace("[5,6,1]", "[5,7,1]")).unwrap();
        assert_ne!(load_it().unwrap().1["ground"], names["ground"]);
        // Parts or a picture with visible false are refused; visible true is an ordinary model.
        let part_json = r#""parts":[{"corners":[[0,0,0,0,0,1],[1,0,0,0,0,1],[0,1,0,0,0,1]],"faces":[[0,1,2]]}]"#;
        assert!(Named::read(&hidden.replace("false", &format!("false,{part_json}"))).is_err());
        assert!(Named::read(&hidden.replace("false", "false,\"picture\":\"a.png\"")).is_err());
        assert!(Named::read(&hidden.replace("false", &format!("true,{part_json}"))).unwrap().is_some());
        assert!(Named::read(&hidden.replace("false", "true")).is_err(), "a visible model needs parts");
        // It has one level: no switch distances; a draw of its own within range is fine.
        assert!(Named::read(&hidden.replace("false", "false,\"switch\":[10,20,30]")).is_err());
        assert!(Named::read(&hidden.replace("false", "false,\"draw\":300")).unwrap().is_some());
        assert!(Named::read(&hidden.replace("false", "false,\"draw\":0.5")).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_walk_through_model_ships_its_flag_and_no_collision() {
        use sixm_script::model_solid as sol;
        let dir = std::env::temp_dir().join(format!("sixm-walk-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        let path = "models/tree.model.json";
        let parts = r#""parts":[{"corners":[[0,0,0,0,0,1],[1,0,0,0,0,1],[0,1,0,0,0,1]],"faces":[[0,1,2]]}]"#;
        let solid = format!(r#"{{"version":1,"name":"tree",{parts}}}"#);
        let walk = format!(r#"{{"version":1,"name":"tree","solid":false,{parts}}}"#);
        let m = Manifest { models: vec![path.into()], ..Default::default() };
        let load_it = || load("r", &dir, &m, &mut Vec::new());
        std::fs::write(dir.join(path), &solid).unwrap();
        let (files, before, _) = load_it().unwrap();
        assert!(!files.contains_key(&sol::sidecar_for(path)), "a solid model has no flag");
        std::fs::write(dir.join(path), &walk).unwrap();
        let (files, names, _) = load_it().unwrap();
        assert_eq!(sol::read(&files[&sol::sidecar_for(path)], u64::from_str_radix(
            serde_json::from_str::<serde_json::Value>(&files[path]).unwrap()["key"].as_str().unwrap().trim_start_matches("0x"), 16).unwrap()), Ok(false));
        assert_ne!(names["tree"], before["tree"], "walk-through is a key of its own");
        let v: serde_json::Value = serde_json::from_str(&files[path]).unwrap();
        assert!(v.get("solid").is_none(), "older games refuse unknown fields: none is sent");
        // `"solid": true` is the default, and the same key as no field.
        std::fs::write(dir.join(path), walk.replace("false", "true")).unwrap();
        assert_eq!(load_it().unwrap().1["tree"], before["tree"]);
        // A walk-through model with a collision sidecar contradicts itself: refused.
        std::fs::write(dir.join(path), &walk).unwrap();
        std::fs::create_dir_all(dir.join("collision")).unwrap();
        std::fs::write(dir.join("collision/tree.collision.json"),
            r#"{"version":1,"vertices":[[0,0,0],[1,0,0],[0,1,0]],"triangles":[[0,1,2]],"materials":[]}"#).unwrap();
        assert!(load_it().unwrap_err().contains("\"solid\": false has no collision"));
        // Collision only and walk-through is nothing at all: refused.
        assert!(Named::read(r#"{"version":1,"name":"g","visible":false,"solid":false}"#).is_err());
        assert!(Named::read(r#"{"version":1,"name":"g","visible":false,"solid":true}"#).unwrap().is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A PNG of `w` x `h` RGB noise in stored (uncompressed) deflate blocks.
    pub(in crate::resources) fn stored_png(w: u32, h: u32) -> Vec<u8> {
        fn crc(bytes: &[u8]) -> u32 {
            let mut c = !0u32;
            for &b in bytes {
                c ^= u32::from(b);
                for _ in 0..8 { c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 }; }
            }
            !c
        }
        fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
            out.extend((data.len() as u32).to_be_bytes());
            let start = out.len();
            out.extend(kind);
            out.extend(data);
            let c = crc(&out[start..]);
            out.extend(c.to_be_bytes());
        }
        let mut seed = 0x2545_F491u32;
        let mut raw = Vec::new();
        for _ in 0..h {
            raw.push(0);
            for _ in 0..w * 3 { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; raw.push(seed as u8); }
        }
        let mut z = vec![0x78, 0x01];
        let blocks: Vec<_> = raw.chunks(65_535).collect();
        for (i, b) in blocks.iter().enumerate() {
            z.push(u8::from(i + 1 == blocks.len()));
            z.extend((b.len() as u16).to_le_bytes());
            z.extend((!(b.len() as u16)).to_le_bytes());
            z.extend(*b);
        }
        let (mut a, mut b) = (1u32, 0u32);
        for &x in &raw { a = (a + u32::from(x)) % 65_521; b = (b + a) % 65_521; }
        z.extend(((b << 16) | a).to_be_bytes());
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend(w.to_be_bytes());
        ihdr.extend(h.to_be_bytes());
        ihdr.extend([8, 2, 0, 0, 0]);
        chunk(&mut out, b"IHDR", &ihdr);
        chunk(&mut out, b"IDAT", &z);
        chunk(&mut out, b"IEND", &[]);
        out
    }

    #[test]
    fn a_picture_worn_by_many_models_is_sent_once() {
        use base64::Engine as _;
        use sixm_script::model_picture as pic;
        let dir = std::env::temp_dir().join(format!("sixm-shared-pictures-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        // A synthetic 64 x 64 picture of noise, stored without compression: 12 KiB.
        let png = stored_png(64, 64);
        std::fs::write(dir.join("models/wall.png"), &png).unwrap();
        let mut models = Vec::new();
        for i in 0..3 {
            let path = format!("models/w{i}.model.json");
            std::fs::write(dir.join(&path), format!(r#"{{"version":1,"name":"w{i}","picture":"wall.png","parts":[
                {{"corners":[[0,0,0,0,0,1,0,0],[{},0,0,0,0,1,1,0],[0,1,0,0,0,1,0,1]],"faces":[[0,1,2]]}}]}}"#, i + 1)).unwrap();
            models.push(path);
        }
        let m = Manifest { models, ..Default::default() };
        let bundle = super::super::client_bundle("walls", &dir, &m, None, &Default::default()).unwrap();
        let digest = larp_net::update::sha256_hex(&png);
        let shared: Vec<_> = bundle.files.keys().filter(|p| p.starts_with(pic::SHARED_PREFIX)).collect();
        assert_eq!(shared, [&pic::shared_for(&digest)], "the picture once");
        let mut keys = std::collections::BTreeSet::new();
        for i in 0..3 {
            let s: pic::Sidecar = serde_json::from_str(&bundle.files[&pic::sidecar_for(&format!("models/w{i}.model.json"))]).unwrap();
            assert_eq!((s.png, s.picture.as_deref()), (None, Some(digest.as_str())));
            keys.insert(s.key);
        }
        assert_eq!(keys.len(), 3, "a key per model");
        // What a game's model worker gets of this bundle (`content::declared`, then
        // `content::model_inputs`, as own_models::serve does): the shared picture, once. The game
        // once took only each model's own sidecars, and every picture was refused as missing.
        let (_, declared) = sixm_script::content::declared(&bundle.files).unwrap();
        assert_eq!(declared.len(), 3);
        let (input, said) = sixm_script::content::model_inputs(&declared, &bundle.files, 16 << 20);
        assert!(said.is_empty(), "{said:?}");
        let carried: Vec<_> = input.iter().filter(|(p, _)| p.starts_with(pic::SHARED_PREFIX)).collect();
        assert_eq!(carried.len(), 1, "the picture once");
        assert_eq!((carried[0].0.as_str(), carried[0].1.as_str()), (pic::shared_for(&digest).as_str(), bundle.files[&pic::shared_for(&digest)].as_str()));
        assert_eq!(input.iter().filter(|(p, _)| p.starts_with(pic::SIDECAR_PREFIX) && !p.starts_with(pic::SHARED_PREFIX)).count(), 3);
        // Older games: the picture in each sidecar again, the same keys, no shared file.
        let old = super::super::inline_pictures(&bundle).expect("an inline form");
        assert!(!old.files.keys().any(|p| p.starts_with(pic::SHARED_PREFIX)));
        for i in 0..3 {
            let s: pic::Sidecar = serde_json::from_str(&old.files[&pic::sidecar_for(&format!("models/w{i}.model.json"))]).unwrap();
            assert!(keys.contains(&s.key) && s.picture.is_none());
            assert_eq!(base64::engine::general_purpose::STANDARD.decode(s.png.unwrap()).unwrap(), png);
        }
        // Three wearers: about a third of the picture bytes.
        let pictures = |b: &larp_net::proto::Bundle| b.files.iter().filter(|(p, _)| p.starts_with(pic::SIDECAR_PREFIX)).map(|(_, t)| t.len()).sum::<usize>();
        assert!(pictures(&bundle) * 5 < pictures(&old) * 2, "{} {}", pictures(&bundle), pictures(&old));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_see_through_model_gets_a_material_sidecar_and_a_key_of_its_own() {
        use sixm_script::model_material as mat;
        let dir = std::env::temp_dir().join(format!("sixm-materials-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::write(dir.join("models/leaf.png"), stored_png(16, 16)).unwrap();
        let model = |material: &str| format!(r#"{{"version":1,"name":"card","picture":"leaf.png"{material},"parts":[
            {{"corners":[[0,0,0,0,0,1,0,0],[1,0,0,0,0,1,1,0],[0,1,0,0,0,1,0,1]],"faces":[[0,1,2]]}}]}}"#);
        let m = Manifest { models: vec!["models/card.model.json".into()], ..Default::default() };
        let mut keys = Vec::new();
        for (field, want) in [("", None), (r#","material":"opaque""#, None),
                              (r#","material":"cutout""#, Some(mat::Material::Cutout)),
                              (r#","material":"blend""#, Some(mat::Material::Blend))] {
            std::fs::write(dir.join("models/card.model.json"), model(field)).unwrap();
            let (files, names, _) = load("trees", &dir, &m, &mut Vec::new()).unwrap();
            let key = names["card"];
            let side = files.get(&mat::sidecar_for("models/card.model.json"));
            assert_eq!(side.map(|t| mat::read(t, key).unwrap()), want, "{field}");
            keys.push(key);
        }
        assert_eq!(keys[0], keys[1], "opaque is the default: the same model");
        assert!(keys[1] != keys[2] && keys[2] != keys[3], "a material makes a model of its own: {keys:x?}");
        // Without a picture there is no alpha to test or blend.
        let plain = r#"{"version":1,"name":"card","material":"cutout","parts":[
            {"corners":[[0,0,0,0,0,1],[1,0,0,0,0,1],[0,1,0,0,0,1]],"faces":[[0,1,2]]}]}"#;
        assert!(Named::read(plain).err().is_some_and(|e| e.contains("needs a picture")));
        assert!(Named::read(&model(r#","material":"glow""#)).is_err());
        // A game that strips keyed models strips their materials too; it is a model sidecar.
        assert!(super::super::is_model_sidecar(&mat::sidecar_for("models/card.model.json")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_named_model_is_its_donors_model() {
        let text = r#"{"version":1,"name":"my_bench","parts":[
            {"corners":[[0,0,0,0,0,1],[1.5,0,0,0,0,1],[0,1.5,3,0,0,1]],"faces":[[0,1,2]]}]}"#;
        let n = Named::read(text).unwrap().expect("named");
        let ([lx, _, _], [hx, _, hz]) = n.shape();
        assert_eq!((lx, hx, hz), (0., 1.5, 3.));
        let table = super::super::names::test_table();
        let out = n.for_donor(&table[1]);
        // An ordinary model file: both detail levels of the donor, its fingerprints, our shape.
        assert_eq!(validate(&out), Ok(2));
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["parts"][1]["lod"], 1);
        assert_eq!(v["parts"][1]["corners"][1][0], 1.5);
        assert_eq!(v["parts"][0]["points"][0], 2400);
        // Ordinary files are not named; bad names and twice-listed lods are refused.
        assert!(Named::read(&data()).unwrap().is_none());
        // On the server, a named model is the template's file under a key of its own: the same
        // key for the same model, another for another resource or a changed model.
        let like = template().unwrap();
        let k = own_key("r1", "my_bench", &out);
        assert_eq!((k >> 48, k), (0x5A5A, own_key("r1", "my_bench", &out)));
        assert_ne!(k, own_key("r2", "my_bench", &out));
        assert_ne!(k, own_key("r1", "my_bench", &out.replace("1.5", "1.25")));
        let keyed = keyed(&n.for_donor(like), k, like.key());
        assert_eq!(validate(&keyed), Ok(1));
        let v: serde_json::Value = serde_json::from_str(&keyed).unwrap();
        assert_eq!((v["key"].as_str(), v["like"].as_str()), (Some(format!("{k:#018x}").as_str()), Some("0x441b6c555b268ee6")));
        let mut half = v.clone();
        half.as_object_mut().unwrap().remove("like");
        assert!(validate(&half.to_string()).is_err(), "a key without its template");
        assert!(Named::read(&text.replace("my_bench", "My Bench")).is_err());
        assert!(Named::read(&text.replace("{\"corners\"", "{\"lod\":0,\"corners\"").replace("]]}]}", "]]},{\"corners\":[[0,0,0,0,0,1],[1,0,0,0,0,1],[0,1,0,0,0,1]],\"faces\":[[0,1,2]]}]}")).is_err());
    }

    #[test]
    fn a_named_models_numbers_go_out_as_short_as_they_came_in() {
        // Corners as a converter writes them (4-5 decimals): the model the games get is no longer
        // than the file plus its key, and every number reads back as the same f32.
        let text = r#"{"version":1,"name":"wall","parts":[
            {"corners":[[3.4556,0.0255,0.2602,-0.4919,0,0.8706],[2.522,0.9058,-0.2696,-0.4919,0,0.8706],[1e-7,-1.2319,1,0.1,0.2,0.3]],"faces":[[0,1,2]]}]}"#;
        let n = Named::read(text).unwrap().expect("named");
        let out = n.for_donor(super::template().unwrap());
        assert!(!out.contains("0.4918999"), "{out}");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        let corners = &v["parts"][0]["corners"];
        let read: Vec<Vec<f32>> = serde_json::from_value(corners.clone()).unwrap();
        assert_eq!(read[0], [3.4556f32, 0.0255, 0.2602, -0.4919, 0., 0.8706]);
        assert_eq!(read[2][0], 1e-7f32);
        let written: usize = text.split("\"corners\":").nth(1).unwrap().split("],\"faces\"").next().unwrap().len();
        assert!(corners.to_string().len() <= written + 3 * 6 * 2, "{} vs {written}", corners.to_string().len());
    }

    #[test]
    fn a_named_model_stays_within_what_bake_map_counts() {
        // tools/bake-map.py packs a city into resources by its own count of what the server sends
        // (tools/testdata/served-model.json, checked against the tool by tools/test_bake_map.py).
        // The server writing more than that put live city parts over the 24 MiB a bundle may be.
        use sixm_script::model_picture as pic;
        let fx: serde_json::Value = serde_json::from_str(include_str!("../../../../tools/testdata/served-model.json")).unwrap();
        let n = |k: &str| fx[k].as_u64().unwrap() as usize;
        let path = fx["path"].as_str().unwrap();
        let dir = std::env::temp_dir().join(format!("sixm-served-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::write(dir.join("models/wall.png"), stored_png(16, 16)).unwrap();
        std::fs::write(dir.join(path), fx["model"].to_string()).unwrap();
        let m = Manifest { models: vec![path.to_owned()], ..Default::default() };
        let bundle = super::super::client_bundle("walls", &dir, &m, None, &Default::default()).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        let model = &bundle.files[path];
        assert!(model.len() <= n("served_model"), "model {} > {}: {model}", model.len(), n("served_model"));
        let sidecar = &bundle.files[&pic::sidecar_for(path)];
        assert!(sidecar.len() <= n("served_sidecar"), "sidecar {} > {}: {sidecar}", sidecar.len(), n("served_sidecar"));
        let (shared, png) = bundle.files.iter().find(|(p, _)| p.starts_with(pic::SHARED_PREFIX)).unwrap();
        assert_eq!(shared.len(), n("shared_picture_path"));
        assert_eq!(png.len(), stored_png(16, 16).len().div_ceil(3) * 4, "bake-map's picture_cost");
        let rest = bundle.size() - shared.len() - png.len();
        let counted = n("served_model") + n("served_sidecar") + n("paths") + n("resource_frame");
        assert!(rest <= counted, "bundle {rest} > counted {counted}");
    }
}
