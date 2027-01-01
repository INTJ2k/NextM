//! Model files in a compact form: what a server gives games that read it (`compact_parts` in their
//! hello) in place of a model's JSON, the U and V of its corners and its collision mesh. The same
//! model in about a third of what the JSON comes to packed, and read in about a tenth of the time.
//!
//! A resource's files on disk stay as they are, and so do the paths: only the text at a path
//! changes. The compact text is [`MAGIC`], then base64 of the unpacked size (u32) and a zlib stream
//! of that size: the length of a JSON head (u32), the head, and the numbers taken out of it. The
//! head is the file itself with its long lists left empty, so everything else in it is checked by
//! the rules the JSON has, and the lists are held to those rules once they are back in.
//!
//! Numbers are kept as steps, each as how far it is from the one before, in bytes of 7 bits:
//! * a corner's place in tenths of a millimetre where that gives the very same numbers (what the
//!   tools write), else its numbers as they are;
//! * its normal in the 10 + 10 bits the game draws with ([`octahedral`]);
//! * its U and V in the 1/8192 the game draws with ([`crate::model_picture::uv_word`]);
//! * a face's corners as how far each is below the first one not named yet.
//!
//! Hostile input: the unpacked size is held to [`MAX_UNPACKED`] and to what the resource has left
//! before anything is unpacked, unpacking stops at it, and every count is held to what is there to
//! read and to the model rules before room is made for it.

use crate::model_collision::{self as collision, Mesh};
use crate::model_picture::{MAX_CORNERS, MAX_FACES, MAX_UV};
use std::io::{Read, Write};

/// How a compact text starts. No JSON file and no base64 of a mesh ([`collision::to_wire`]) does.
pub const MAGIC: &str = "SXB1";
/// The most one file unpacks to: more than the largest JSON a bundle holds does.
pub const MAX_UNPACKED: usize = 24 << 20;
/// The most a resource's compact files unpack to together. Their JSON is about three times that,
/// so this is far past what a bundle of JSON could bring.
pub const MAX_RESOURCE: usize = 64 << 20;
/// Parts a model has at most.
const MAX_PARTS: usize = 64;
/// Positions in tenths of a millimetre: 1000 m, the model rule, and a little.
const MOST_STEPS: i64 = 10_100_000;
const UV_STEPS: f64 = 8192.0;

type R<T> = Result<T, String>;

/// A part's corners (place and normal) and faces.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape {
    pub corners: Vec<[f32; 6]>,
    pub faces: Vec<[u32; 3]>,
}

/// Whether a file's text is compact.
pub fn is(text: &str) -> bool {
    text.starts_with(MAGIC)
}

/// A normal in the 20 bits the game keeps (X in the low ten), as it rounds them.
pub fn octahedral([x, y, z]: [f32; 3]) -> u32 {
    let len = x.abs() + y.abs() + z.abs();
    let (x, y) = (x / len, y / len);
    let (x, y) = if z < 0. {
        ((1. - y.abs()).copysign(x), (1. - x.abs()).copysign(y))
    } else {
        (x, y)
    };
    let enc = |v: f32| ((1. + v) * 512.).round().clamp(0., 1023.) as u32;
    enc(x) | (enc(y) << 10)
}

/// The unit normal of [`octahedral`]'s 20 bits.
fn normal(word: u32) -> [f32; 3] {
    let dec = |v: u32| f64::from(v & 1023) / 512. - 1.;
    let (x, y) = (dec(word), dec(word >> 10));
    let z = 1. - x.abs() - y.abs();
    let (x, y) = if z < 0. { ((1. - y.abs()).copysign(x), (1. - x.abs()).copysign(y)) } else { (x, y) };
    let len = (x * x + y * y + z * z).sqrt();
    [x, y, z].map(|v| (v / len) as f32)
}

// ---- writing -------------------------------------------------------------------------------

struct Writer(Vec<u8>);

impl Writer {
    fn number(&mut self, mut v: u64) {
        while v > 127 {
            self.0.push(v as u8 | 128);
            v >>= 7;
        }
        self.0.push(v as u8);
    }
    fn signed(&mut self, v: i64) {
        self.number(((v << 1) ^ (v >> 63)) as u64);
    }
    /// Steps, each from the one before.
    fn steps(&mut self, steps: impl Iterator<Item = i64>) {
        let mut last = 0;
        for v in steps {
            self.signed(v - last);
            last = v;
        }
    }
    fn places(&mut self, at: &[[f32; 3]]) {
        let steps = |v: f32| {
            let n = (f64::from(v) * 1e4).round() as i64;
            (n.abs() <= MOST_STEPS && place(n).to_bits() == v.to_bits()).then_some(n)
        };
        let exact = at.iter().flatten().all(|&v| steps(v).is_some());
        self.number(u64::from(!exact));
        for a in 0..3 {
            if exact {
                self.steps(at.iter().map(|p| steps(p[a]).unwrap_or(0)));
            } else {
                at.iter().for_each(|p| self.0.extend(p[a].to_le_bytes()));
            }
        }
    }
    fn faces<T: Copy + Into<u32>>(&mut self, faces: &[[T; 3]]) {
        let mut next = 0i64;
        for i in faces.iter().flatten() {
            let i = i64::from((*i).into());
            self.signed(next - i);
            next = next.max(i + 1);
        }
    }
    fn text(self, head: &str) -> Option<String> {
        let mut raw = Vec::with_capacity(4 + head.len() + self.0.len());
        raw.extend(u32::try_from(head.len()).ok()?.to_le_bytes());
        raw.extend(head.as_bytes());
        raw.extend(self.0);
        if raw.len() > MAX_UNPACKED {
            return None;
        }
        let mut z = flate2::write::ZlibEncoder::new((raw.len() as u32).to_le_bytes().to_vec(), flate2::Compression::best());
        z.write_all(&raw).ok()?;
        Some(format!("{MAGIC}{}", data_encoding::BASE64.encode(&z.finish().ok()?)))
    }
}

/// A place from its tenths of a millimetre.
fn place(steps: i64) -> f32 {
    (steps as f64 / 1e4) as f32
}

/// Takes the list `key` of every row of `rows` out, leaving it empty.
fn taken<T: serde::de::DeserializeOwned>(rows: &mut serde_json::Value, key: &str) -> Option<Vec<T>> {
    rows.as_array_mut()?.iter_mut()
        .map(|p| serde_json::from_value(std::mem::replace(p.get_mut(key)?, serde_json::json!([]))).ok())
        .collect()
}

/// A model's JSON, as the server sends it, in the compact form. `None`: it goes as it is (not a
/// model the server would send, or past a limit).
pub fn model(json: &str) -> Option<String> {
    let mut v: serde_json::Value = serde_json::from_str(json).ok()?;
    let parts = v.get_mut("parts")?;
    let corners: Vec<Vec<[f32; 6]>> = taken(parts, "corners")?;
    let faces: Vec<Vec<[u32; 3]>> = taken(parts, "faces")?;
    let mut w = Writer(Vec::new());
    w.number(corners.len() as u64);
    for (corners, faces) in corners.iter().zip(&faces) {
        let sound = corners.iter().all(|c| (0.98..=1.02).contains(&c[3..].iter().map(|x| x * x).sum::<f32>()));
        if corners.len() > MAX_CORNERS || faces.len() > MAX_FACES || !sound || faces.iter().flatten().any(|&i| i as usize >= corners.len()) {
            return None;
        }
        w.number(corners.len() as u64);
        w.number(faces.len() as u64);
        w.places(&corners.iter().map(|c| [c[0], c[1], c[2]]).collect::<Vec<_>>());
        let normals: Vec<u32> = corners.iter().map(|c| octahedral([c[3], c[4], c[5]])).collect();
        w.steps(normals.iter().map(|n| i64::from(n & 1023)));
        w.steps(normals.iter().map(|n| i64::from(n >> 10)));
        w.faces(faces);
    }
    w.text(&v.to_string())
}

/// A picture sidecar's JSON ([`crate::model_picture::Sidecar`]) in the compact form.
pub fn sidecar(json: &str) -> Option<String> {
    let mut v: serde_json::Value = serde_json::from_str(json).ok()?;
    let uv: Vec<Vec<[f32; 2]>> = taken(v.get_mut("uv")?, "uv")?;
    let mut w = Writer(Vec::new());
    w.number(uv.len() as u64);
    for uv in &uv {
        if uv.len() > MAX_CORNERS || uv.iter().flatten().any(|x| !x.is_finite() || x.abs() > MAX_UV) {
            return None;
        }
        w.number(uv.len() as u64);
        for k in 0..2 {
            w.steps(uv.iter().map(|p| (f64::from(p[k]) * UV_STEPS).round() as i64));
        }
    }
    w.text(&v.to_string())
}

/// A collision mesh as sent ([`collision::to_wire`]) in the compact form.
pub fn mesh(wire: &str) -> Option<String> {
    let m = collision::from_wire(wire).ok()?;
    let mut w = Writer(Vec::new());
    for n in [m.vertices.len(), m.triangles.len(), m.materials.len()] {
        w.number(n as u64);
    }
    w.places(&m.vertices);
    w.faces(&m.triangles);
    w.0.extend(&m.materials);
    w.text("{}")
}

// ---- reading -------------------------------------------------------------------------------

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn byte(&mut self) -> R<u8> {
        let (&b, rest) = self.0.split_first().ok_or("compact model cut short")?;
        self.0 = rest;
        Ok(b)
    }
    fn number(&mut self) -> R<u64> {
        let mut v = 0;
        for shift in (0..35).step_by(7) {
            let b = self.byte()?;
            v |= u64::from(b & 127) << shift;
            if b < 128 {
                return Ok(v);
            }
        }
        Err("compact model number too long".into())
    }
    fn signed(&mut self) -> R<i64> {
        let v = self.number()? as i64;
        Ok((v >> 1) ^ -(v & 1))
    }
    /// A count of things, at most `most`, each of at least `bytes` bytes still to come: so room is
    /// only made for what is there.
    fn count(&mut self, most: usize, bytes: usize) -> R<usize> {
        let n = self.number()? as usize;
        if n > most || n.saturating_mul(bytes) > self.0.len() {
            return Err("compact model names more than it holds".into());
        }
        Ok(n)
    }
    fn steps(&mut self, n: usize, most: i64, mut each: impl FnMut(usize, i64)) -> R<()> {
        let mut last = 0i64;
        for i in 0..n {
            last += self.signed()?;
            if last.abs() > most {
                return Err("compact model step out of range".into());
            }
            each(i, last);
        }
        Ok(())
    }
    fn places(&mut self, n: usize, mut each: impl FnMut(usize, usize, f32)) -> R<()> {
        match self.number()? {
            0 => (0..3).try_for_each(|a| self.steps(n, MOST_STEPS, |i, v| each(i, a, place(v)))),
            1 => {
                let at = self.0.get(..n * 12).ok_or("compact model cut short")?;
                self.0 = &self.0[n * 12..];
                for (i, b) in at.as_chunks::<4>().0.iter().enumerate() {
                    each(i % n, i / n, f32::from_le_bytes(*b));
                }
                Ok(())
            }
            _ => Err("compact model of an unknown kind".into()),
        }
    }
    fn faces(&mut self, faces: usize, corners: usize) -> R<Vec<[u32; 3]>> {
        let (mut out, mut next) = (Vec::with_capacity(faces), 0i64);
        for _ in 0..faces {
            let mut f = [0; 3];
            for f in &mut f {
                let i = next - self.signed()?;
                if !(0..corners as i64).contains(&i) {
                    return Err("compact model face names a missing corner".into());
                }
                next = next.max(i + 1);
                *f = i as u32;
            }
            out.push(f);
        }
        Ok(out)
    }
    fn end(&self) -> R<()> {
        if self.0.is_empty() { Ok(()) } else { Err("compact model has more than it says".into()) }
    }
}

/// The head and the bytes after it, unpacked. `left`: what the resource's files may still unpack to
/// ([`MAX_RESOURCE`] at first), less this one after.
fn unpacked(text: &str, left: &mut usize) -> R<(String, Vec<u8>)> {
    let packed = text.strip_prefix(MAGIC).ok_or("not a compact model")?;
    let packed = data_encoding::BASE64.decode(packed.as_bytes()).map_err(|_| "compact model not base64")?;
    let (size, z) = packed.split_first_chunk::<4>().ok_or("compact model cut short")?;
    let size = u32::from_le_bytes(*size) as usize;
    if size > MAX_UNPACKED || size > *left {
        return Err("compact model unpacks to too much".into());
    }
    *left -= size;
    // Room is made as it comes, not for what the size says; one byte past it is seen, never more.
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(z).take(size as u64 + 1).read_to_end(&mut raw).map_err(|_| "compact model damaged")?;
    if raw.len() != size {
        return Err("compact model of another size than it says".into());
    }
    let (head, rest) = raw.split_first_chunk::<4>().ok_or("compact model cut short")?;
    let head = u32::from_le_bytes(*head) as usize;
    if head > rest.len() {
        return Err("compact model cut short".into());
    }
    let rest = rest[head..].to_vec();
    raw.truncate(4 + head);
    raw.drain(..4);
    Ok((String::from_utf8(raw).map_err(|_| "compact model head not text")?, rest))
}

/// Only the head of a compact text: what the file says besides its long lists.
pub fn head(text: &str) -> Option<String> {
    let packed = data_encoding::BASE64.decode(text.strip_prefix(MAGIC)?.as_bytes()).ok()?;
    let mut z = flate2::read::ZlibDecoder::new(packed.get(4..)?);
    let mut n = [0; 4];
    z.read_exact(&mut n).ok()?;
    let n = u64::from(u32::from_le_bytes(n)).min(MAX_UNPACKED as u64);
    let mut head = String::new();
    z.take(n).read_to_string(&mut head).ok()?;
    (head.len() as u64 == n).then_some(head)
}

/// A compact [`model`]: its JSON with every part's corners and faces empty, and each part's.
pub fn read_model(text: &str, left: &mut usize) -> R<(String, Vec<Shape>)> {
    let (head, body) = unpacked(text, left)?;
    let mut r = Reader(&body);
    let parts = r.count(MAX_PARTS, 3)?;
    let mut out = Vec::with_capacity(parts);
    for _ in 0..parts {
        let n = r.count(MAX_CORNERS, 5)?;
        let faces = r.count(MAX_FACES, 3)?;
        let mut corners = vec![[0f32; 6]; n];
        r.places(n, |i, a, v| corners[i][a] = v)?;
        let mut words = vec![0u32; n];
        r.steps(n, 1023, |i, v| words[i] = v as u32 & 1023)?;
        r.steps(n, 1023, |i, v| words[i] |= (v as u32 & 1023) << 10)?;
        for (c, w) in corners.iter_mut().zip(words) {
            c[3..].copy_from_slice(&normal(w));
        }
        out.push(Shape { corners, faces: r.faces(faces, n)? });
    }
    r.end()?;
    Ok((head, out))
}

/// A compact [`sidecar`]: its JSON with every part's list empty, and each part's.
pub fn read_sidecar(text: &str, left: &mut usize) -> R<(String, Vec<Vec<[f32; 2]>>)> {
    let (head, body) = unpacked(text, left)?;
    let mut r = Reader(&body);
    let parts = r.count(MAX_PARTS, 1)?;
    let mut out = Vec::with_capacity(parts);
    for _ in 0..parts {
        let n = r.count(MAX_CORNERS, 2)?;
        let mut uv = vec![[0f32; 2]; n];
        for k in 0..2 {
            r.steps(n, (f64::from(MAX_UV) * UV_STEPS) as i64, |i, v| uv[i][k] = (v as f64 / UV_STEPS) as f32)?;
        }
        out.push(uv);
    }
    r.end()?;
    Ok((head, out))
}

/// A compact [`mesh`], checked as any collision mesh is.
pub fn read_mesh(text: &str, left: &mut usize) -> R<Mesh> {
    let (_, body) = unpacked(text, left)?;
    let mut r = Reader(&body);
    let n = r.count(collision::MAX_VERTICES, 3)?;
    let faces = r.count(collision::MAX_TRIANGLES, 3)?;
    let materials = r.count(collision::MAX_TRIANGLES, 1)?;
    let mut vertices = vec![[0f32; 3]; n];
    r.places(n, |i, a, v| vertices[i][a] = v)?;
    let triangles = r.faces(faces, n)?;
    if r.0.len() != materials {
        return Err("compact model has more than it says".into());
    }
    collision::checked(vertices, triangles, r.0.to_vec())
}

/// A resource's files with every model, its U and V and its collision in the compact form where
/// that is shorter: what a game that reads it is given. `None`: nothing gets shorter, or the files
/// would unpack to more than a game takes. `from`: who lends each picture (SHA-256) that isn't the
/// resource's own ([`crate::model_picture::Sidecar::from`]).
pub fn files(files: &std::collections::BTreeMap<String, String>, from: &std::collections::BTreeMap<&str, &str>) -> Option<std::collections::BTreeMap<String, String>> {
    let (_, models) = crate::content::declared(files).ok()?;
    let mut out = std::collections::BTreeMap::new();
    let mut unpacked = 0;
    for (path, _) in models {
        let uv = crate::model_picture::sidecar_for(path);
        let col = collision::sidecar_for(path);
        for (path, make) in [(path, model as fn(&str) -> Option<String>), (&uv, sidecar), (&col, mesh)] {
            let Some(text) = files.get(path) else { continue };
            let said = if *path == uv && !from.is_empty() { lent(text, from) } else { None };
            let text = said.as_ref().unwrap_or(text);
            // A picture sidecar always: only a compact one may name a picture that isn't there.
            if let Some(short) = make(text).filter(|s| s.len() < text.len() || *path == uv && !is(text)) {
                unpacked += size(&short)?;
                out.insert(path.clone(), short);
            }
        }
    }
    if out.is_empty() || unpacked > MAX_RESOURCE {
        return None;
    }
    for (path, text) in files {
        if !out.contains_key(path) {
            out.insert(path.clone(), text.clone());
        }
    }
    Some(out)
}

/// A picture sidecar's JSON with who lends its picture in it: `None` when nobody does.
fn lent(json: &str, from: &std::collections::BTreeMap<&str, &str>) -> Option<String> {
    let mut v: serde_json::Value = serde_json::from_str(json).ok()?;
    let owner = *from.get(v.get("picture")?.as_str()?)?;
    v.as_object_mut()?.insert("from".into(), owner.into());
    Some(v.to_string())
}

/// The shared pictures taken out of a resource's `files`: (SHA-256, base64 PNG) of each. Only
/// those whose name is what they are, and that no sidecar left in JSON names: any other stays.
pub fn take_pictures(files: &mut std::collections::BTreeMap<String, String>) -> Vec<(String, String)> {
    use crate::model_picture as pic;
    let plain: std::collections::BTreeSet<String> = files.iter()
        .filter(|(p, t)| p.starts_with(pic::SIDECAR_PREFIX) && !p.starts_with(pic::SHARED_PREFIX) && !is(t))
        .filter_map(|(_, t)| crate::content::named_picture(t)).collect();
    let named: Vec<(String, String)> = files.keys()
        .filter_map(|p| Some((p.strip_prefix(pic::SHARED_PREFIX)?.strip_suffix(".b64")?.to_owned(), p.clone())))
        .filter(|(digest, path)| !plain.contains(digest) && pic::valid_digest(digest) && *path == pic::shared_for(digest))
        .collect();
    named.into_iter().filter_map(|(digest, path)| Some((digest, files.remove(&path)?))).collect()
}

/// The bytes of a file kept as base64 (a shared picture), and back.
pub fn from_base64(text: &str) -> Option<Vec<u8>> {
    data_encoding::BASE64.decode(text.as_bytes()).ok()
}
pub fn to_base64(bytes: &[u8]) -> String {
    data_encoding::BASE64.encode(bytes)
}

/// What a compact text says it unpacks to.
fn size(text: &str) -> Option<usize> {
    let four = data_encoding::BASE64.decode(text.strip_prefix(MAGIC)?.get(..8)?.as_bytes()).ok()?;
    Some(u32::from_le_bytes(four.get(..4)?.try_into().ok()?) as usize)
}

#[cfg(test)]
#[path = "compact_tests.rs"]
mod tests;
