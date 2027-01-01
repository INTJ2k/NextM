//! Collision meshes of named models: the `collision/<name>.collision.json` a resource may carry
//! beside a named model, checked, and the compact form it goes to every game in.
//!
//! The server checks the JSON ([`from_json`]) and sends the mesh as an inert extra bundle file
//! ([`sidecar_for`]): base64 of a little-endian block ([`encode`]). Every game checks it again
//! ([`from_wire`]) before anything is built from it. Older games never look at the file.
//!
//! The block: `b"SXC1"`, the vertex count (u32), the triangle count (u32), the material count
//! (u32: 0 or the triangle count), then every vertex as three f32, every triangle as three u16
//! indices, and one u8 material per triangle when there are any.

/// Inert extra bundle files, one per named model with a collision mesh.
pub const SIDECAR_PREFIX: &str = ".sixm-model-collision/";
/// What the game's mesh bound holds: vertex and polygon counts below 0xFFFF.
pub const MAX_VERTICES: usize = 65_534;
pub const MAX_TRIANGLES: usize = 65_534;
/// How far from the model's origin a vertex may be, in metres (the model rule).
pub const MOST_REACH: f32 = 1000.;
/// The largest sidecar file a game takes: the largest mesh, base64.
pub const MAX_WIRE_BYTES: usize = (HEADER + MAX_VERTICES * 12 + MAX_TRIANGLES * 7).div_ceil(3) * 4;
const MAGIC: &[u8; 4] = b"SXC1";
const HEADER: usize = 16;

/// The bundle file holding the collision of the model file at `model_path`.
pub fn sidecar_for(model_path: &str) -> String {
    format!("{SIDECAR_PREFIX}{model_path}.b64")
}

/// A checked collision mesh, in the model's own space.
#[derive(Clone, Debug, PartialEq)]
pub struct Mesh {
    pub vertices: Vec<[f32; 3]>,
    pub triangles: Vec<[u16; 3]>,
    /// One per triangle, or none.
    pub materials: Vec<u8>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    version: u8,
    vertices: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
    #[serde(default)]
    materials: Vec<u8>,
}

/// The checks every mesh passes, on the server and in the game.
fn check(vertices: &[[f32; 3]], triangles: &[[u32; 3]], materials: &[u8]) -> Result<(), String> {
    if !(3..=MAX_VERTICES).contains(&vertices.len()) {
        return Err(format!("expected 3..={MAX_VERTICES} vertices"));
    }
    if !(1..=MAX_TRIANGLES).contains(&triangles.len()) {
        return Err(format!("expected 1..={MAX_TRIANGLES} triangles"));
    }
    if vertices.iter().flatten().any(|v| !v.is_finite() || v.abs() > MOST_REACH) {
        return Err("every vertex must be finite and within 1000 m of the model's origin".into());
    }
    if triangles.iter().flatten().any(|&i| i as usize >= vertices.len()) {
        return Err("a triangle names a missing vertex".into());
    }
    if !materials.is_empty() && materials.len() != triangles.len() {
        return Err("materials must be one per triangle, or none".into());
    }
    Ok(())
}

/// A `collision/<name>.collision.json`, checked.
pub fn from_json(text: &str) -> Result<Mesh, String> {
    let s: Source = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if s.version != 1 {
        return Err("expected collision version 1".into());
    }
    check(&s.vertices, &s.triangles, &s.materials)?;
    Ok(Mesh {
        vertices: s.vertices,
        // In range: below 65,534 vertices (checked).
        triangles: s.triangles.iter().map(|t| t.map(|i| i as u16)).collect(),
        materials: s.materials,
    })
}

/// A mesh of these, checked as [`from_json`] checks one.
pub fn checked(vertices: Vec<[f32; 3]>, triangles: Vec<[u32; 3]>, materials: Vec<u8>) -> Result<Mesh, String> {
    check(&vertices, &triangles, &materials)?;
    // In range: below 65,534 vertices (checked).
    Ok(Mesh { vertices, triangles: triangles.iter().map(|t| t.map(|i| i as u16)).collect(), materials })
}

/// The compact block (see the module's notes).
pub fn encode(m: &Mesh) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + m.vertices.len() * 12 + m.triangles.len() * 6 + m.materials.len());
    out.extend_from_slice(MAGIC);
    for n in [m.vertices.len(), m.triangles.len(), m.materials.len()] {
        out.extend_from_slice(&(n as u32).to_le_bytes());
    }
    for v in m.vertices.iter().flatten() {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for i in m.triangles.iter().flatten() {
        out.extend_from_slice(&i.to_le_bytes());
    }
    out.extend_from_slice(&m.materials);
    out
}

/// A block back to a mesh, checked as the server checked it.
pub fn decode(b: &[u8]) -> Result<Mesh, String> {
    let word = |at: usize| b.get(at..at + 4).map(|w| u32::from_le_bytes(w.try_into().unwrap()) as usize);
    if b.get(..4) != Some(MAGIC.as_slice()) {
        return Err("not a collision block".into());
    }
    let (Some(nv), Some(nt), Some(nm)) = (word(4), word(8), word(12)) else {
        return Err("collision block cut short".into());
    };
    if nv > MAX_VERTICES || nt > MAX_TRIANGLES || nm > MAX_TRIANGLES {
        return Err("collision block too large".into());
    }
    if b.len() != HEADER + nv * 12 + nt * 6 + nm {
        return Err("collision block has the wrong length".into());
    }
    let f = |at: usize| f32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    let vertices: Vec<[f32; 3]> = (0..nv).map(|i| std::array::from_fn(|k| f(HEADER + i * 12 + k * 4))).collect();
    let at = HEADER + nv * 12;
    let triangles: Vec<[u32; 3]> = (0..nt)
        .map(|i| std::array::from_fn(|k| u32::from(u16::from_le_bytes([b[at + i * 6 + k * 2], b[at + i * 6 + k * 2 + 1]]))))
        .collect();
    let materials = b[at + nt * 6..].to_vec();
    check(&vertices, &triangles, &materials)?;
    Ok(Mesh { vertices, triangles: triangles.iter().map(|t| t.map(|i| i as u16)).collect(), materials })
}

/// The sidecar file's text: the block in base64.
pub fn to_wire(m: &Mesh) -> String {
    data_encoding::BASE64.encode(&encode(m))
}

/// A sidecar file's text back to a mesh, checked.
pub fn from_wire(text: &str) -> Result<Mesh, String> {
    if text.len() > MAX_WIRE_BYTES {
        return Err("collision sidecar over its limit".into());
    }
    let b = data_encoding::BASE64.decode(text.as_bytes()).map_err(|e| e.to_string())?;
    decode(&b)
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUAD: &str = r#"{"version":1,"vertices":[[0,0,0],[4,0,0],[4,4,0],[0,4,0]],"triangles":[[0,1,2],[0,2,3]],"materials":[3,7]}"#;

    #[test]
    fn a_good_sidecar_goes_through_the_wire_unchanged() {
        let m = from_json(QUAD).unwrap();
        assert_eq!((m.vertices.len(), m.triangles.len(), m.materials.clone()), (4, 2, vec![3, 7]));
        let wire = to_wire(&m);
        assert_eq!(encode(&m).len(), HEADER + 4 * 12 + 2 * 6 + 2);
        assert_eq!(from_wire(&wire).unwrap(), m);
        let bare = from_json(&QUAD.replace(r#","materials":[3,7]"#, "")).unwrap();
        assert!(bare.materials.is_empty());
        assert_eq!(from_wire(&to_wire(&bare)).unwrap(), bare);
    }

    #[test]
    fn every_bad_sidecar_is_refused() {
        for (from, to, why) in [
            (r#""version":1"#, r#""version":2"#, "version"),
            ("[0,2,3]", "[0,2,4]", "missing vertex"),
            ("[0,4,0]]", "[0,4,1001]]", "within 1000 m"),
            ("[0,4,0]]", "[0,-1000.5,0]]", "within 1000 m"),
            ("[3,7]", "[3]", "one per triangle"),
            ("[3,7]", "[3,300]", ""),
            (r#""triangles""#, r#""script":1,"triangles""#, ""),
            (r#""triangles":[[0,1,2],[0,2,3]]"#, r#""triangles":[]"#, "triangles"),
        ] {
            let e = from_json(&QUAD.replacen(from, to, 1)).unwrap_err();
            assert!(e.contains(why), "{to}: {e}");
        }
        // Non-finite numbers are not JSON; a block can still carry them.
        let mut m = from_json(QUAD).unwrap();
        m.vertices[1][2] = f32::NAN;
        assert!(decode(&encode(&m)).unwrap_err().contains("finite"));
        // Past the counts the game's bound holds.
        let many = |n: usize| (0..n).map(|i| [i as f32 * 0.01, 0., 0.]).collect::<Vec<_>>();
        assert!(check(&many(MAX_VERTICES + 1), &[[0, 1, 2]], &[]).unwrap_err().contains("vertices"));
        assert!(check(&many(3), &vec![[0, 1, 2]; MAX_TRIANGLES + 1], &[]).unwrap_err().contains("triangles"));
        assert!(check(&many(MAX_VERTICES), &vec![[0, 1, 2]; MAX_TRIANGLES], &[]).is_ok());
    }

    #[test]
    fn a_damaged_block_is_refused() {
        let b = encode(&from_json(QUAD).unwrap());
        assert!(decode(&b[..b.len() - 1]).is_err());
        assert!(decode(&[b.as_slice(), &[0]].concat()).is_err());
        let mut bad = b.clone();
        bad[0] = b'X';
        assert!(decode(&bad).is_err());
        let mut far = b.clone();
        far[HEADER + 4 * 12 + 2 * 6 - 2] = 9; // the last index: vertex 9 of 4
        assert!(decode(&far).unwrap_err().contains("missing"));
        assert!(from_wire("not base64!").is_err());
        assert!(from_wire(&"A".repeat(MAX_WIRE_BYTES + 4)).is_err());
    }
}
