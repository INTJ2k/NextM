use super::*;
use serde_json::json;
use std::collections::BTreeMap;

fn all(text: &str) -> (String, Vec<Shape>) {
    read_model(text, &mut MAX_RESOURCE.clone()).unwrap()
}

/// A model as the server sends one: `n` x `n` corners of a bumpy sheet.
fn sheet(n: u32, scale: f64) -> serde_json::Value {
    let at = |x: u32, y: u32| {
        let z = f64::from((x * 7 + y * 13) % 5);
        let l = (1. + z * z).sqrt();
        json!([f64::from(x) * scale, f64::from(y) * scale, z * scale, z / l, 0, 1. / l])
    };
    let corners: Vec<_> = (0..n * n).map(|i| at(i % n, i / n)).collect();
    let faces: Vec<_> = (0..(n - 1) * (n - 1)).flat_map(|i| {
        let a = i / (n - 1) * n + i % (n - 1);
        [[a, a + 1, a + n], [a + 1, a + n + 1, a + n]]
    }).collect();
    json!({"version": 1, "key": "0x5a5a00000000a001", "like": "0x441b6c555b268ee6", "draw": 300.0, "parts": [
        {"part": 0, "lod": 0, "low": [-1, -1, 0], "high": [1, 1, 2], "points": [2400, "ab"], "triangles": [672, "cd"],
         "corners": corners, "faces": faces},
        {"part": 1, "lod": 2, "low": [-1, -1, 0], "high": [1, 1, 2], "points": [2400, "ab"], "triangles": [672, "cd"],
         "corners": [[0, 0, 0, 0, 0, 1], [1, 0, 0, 0, 0, -1], [0, 1, 0, 1, 0, 0]], "faces": [[2, 1, 0]]}]})
}

#[test]
fn a_model_comes_back_the_same() {
    // Tenths of a millimetre, and places no such step gives (kept as they are).
    for scale in [0.1234, 1. / 3.] {
        let v = sheet(40, scale);
        let json = v.to_string();
        let text = model(&json).unwrap();
        assert!(is(&text) && !is(&json) && text.len() * 4 < json.len(), "{} of {}", text.len(), json.len());
        let (head, shapes) = all(&text);
        let mut h: serde_json::Value = serde_json::from_str(&head).unwrap();
        assert_eq!((&h["key"], &h["draw"], &h["parts"][1]["points"]), (&v["key"], &v["draw"], &v["parts"][1]["points"]));
        assert_eq!(shapes.len(), 2);
        for (i, s) in shapes.iter().enumerate() {
            let part = &v["parts"][i];
            let corners: Vec<[f32; 6]> = serde_json::from_value(part["corners"].clone()).unwrap();
            let faces: Vec<[u32; 3]> = serde_json::from_value(part["faces"].clone()).unwrap();
            assert_eq!(s.faces, faces);
            for (a, b) in s.corners.iter().zip(&corners) {
                assert_eq!(a[..3], b[..3], "places are the very same numbers");
                assert_eq!(octahedral([a[3], a[4], a[5]]), octahedral([b[3], b[4], b[5]]), "and normals in the game's bits");
            }
            // The head is the file with its lists empty.
            assert_eq!((&h["parts"][i]["corners"], &h["parts"][i]["faces"]), (&json!([]), &json!([])));
            h["parts"][i]["corners"] = part["corners"].clone();
            h["parts"][i]["faces"] = part["faces"].clone();
        }
        assert_eq!(h, v);
    }
}

#[test]
fn every_normal_of_the_games_bits_comes_back_as_it_was() {
    let mut odd = 0;
    for word in 0..1u32 << 20 {
        let n = normal(word);
        assert!((n.iter().map(|x| x * x).sum::<f32>() - 1.).abs() < 1e-5, "{word}: {n:?}");
        // On the folded edges two codes are one direction; anywhere else the code is the same.
        if octahedral(n) != word {
            odd += 1;
            let m = normal(octahedral(n));
            assert!((0..3).map(|k| (m[k] - n[k]).abs()).fold(0., f32::max) < 0.01, "{word}: {n:?} {m:?}");
        }
    }
    assert!(odd < 6000, "{odd}");
}

#[test]
fn a_sidecar_and_a_mesh_come_back_the_same() {
    use crate::model_picture as pic;
    let uv: Vec<[f32; 2]> = (0..500).map(|i| [i as f32 * 0.013 - 3., (i % 7) as f32 / 7. * 60.]).collect();
    let s = pic::Sidecar { key: 7, png: None, picture: Some("ab".repeat(32)), from: None, uv: vec![
        pic::PartUv { part: 0, lod: 1, uv: uv.clone() }, pic::PartUv { part: 3, lod: 0, uv: vec![] }] };
    let text = sidecar(&serde_json::to_string(&s).unwrap()).unwrap();
    let whole: pic::Sidecar = serde_json::from_str(&super::head(&text).unwrap()).unwrap();
    assert_eq!((whole.picture.as_ref(), whole.uv[0].uv.len()), (s.picture.as_ref(), 0));
    let (head, lists) = read_sidecar(&text, &mut MAX_RESOURCE.clone()).unwrap();
    let head: pic::Sidecar = serde_json::from_str(&head).unwrap();
    assert_eq!((head.key, head.picture, head.uv[1].part, head.uv[0].uv.len()), (7, s.picture, 3, 0));
    assert_eq!((lists.len(), lists[0].len(), lists[1].len()), (2, uv.len(), 0));
    for (a, b) in lists[0].iter().zip(&uv) {
        // Within the span a part keeps, the word the game draws with is the same.
        if b.iter().all(|x| x.abs() < 3.9) { assert_eq!(pic::uv_word(*a), pic::uv_word(*b)); }
        assert!((0..2).all(|k| (a[k] - b[k]).abs() <= 0.5 / 8192. + 1e-6));
    }

    let m = collision::Mesh { vertices: (0..300).map(|i| [i as f32 * 0.1, (i * i % 91) as f32 * 0.5, -3.25]).collect(),
        triangles: (0..298u16).map(|i| [i + 2, i, i + 1]).collect(), materials: (0..298).map(|i| (i % 3) as u8).collect() };
    let text = mesh(&collision::to_wire(&m)).unwrap();
    assert_eq!(read_mesh(&text, &mut MAX_RESOURCE.clone()).unwrap(), m);
}

#[test]
fn what_no_server_sends_is_left_as_it_is() {
    let mut v = sheet(4, 1.);
    v["parts"][0]["faces"][0] = json!([0, 1, 16]);
    assert!(model(&v.to_string()).is_none(), "a missing corner");
    let mut v = sheet(4, 1.);
    v["parts"][0]["corners"][0] = json!([0, 0, 0, 0, 0, 0]);
    assert!(model(&v.to_string()).is_none(), "no normal");
    for bad in ["", "{}", "[]", r#"{"parts":1}"#, r#"{"parts":[1]}"#, r#"{"parts":[{"corners":[]}]}"#] {
        assert!(model(bad).is_none() && sidecar(bad).is_none() && mesh(bad).is_none(), "{bad}");
    }
}

/// A compact text of `raw`, saying it unpacks to `size`.
fn forged(raw: &[u8], size: usize) -> String {
    let mut z = flate2::write::ZlibEncoder::new((size as u32).to_le_bytes().to_vec(), flate2::Compression::best());
    z.write_all(raw).unwrap();
    format!("{MAGIC}{}", data_encoding::BASE64.encode(&z.finish().unwrap()))
}

fn with_head(body: &[u8]) -> Vec<u8> {
    [&2u32.to_le_bytes()[..], b"{}", body].concat()
}

#[test]
fn a_hostile_text_is_refused_before_room_is_made_for_it() {
    let read = |t: &str| read_model(t, &mut MAX_RESOURCE.clone()).unwrap_err();
    // Unpacks to more than it says, to less, to more than a file or the resource may.
    let zeros = with_head(&vec![0; 1 << 20]);
    assert!(read(&forged(&zeros, 1000)).contains("another size"));
    assert!(read(&forged(&zeros, zeros.len() + 1)).contains("another size"));
    assert!(read(&forged(&zeros, MAX_UNPACKED + 1)).contains("too much"));
    let (mut left, one) = (zeros.len() - 1, forged(&zeros, zeros.len()));
    assert!(read_model(&one, &mut left).unwrap_err().contains("too much"));
    assert_eq!(left, zeros.len() - 1);
    // Counts past the model rules, or past what is there to read.
    let body = |f: &dyn Fn(&mut Writer)| { let mut w = Writer(Vec::new()); f(&mut w); let raw = with_head(&w.0); forged(&raw, raw.len()) };
    assert!(read(&body(&|w| w.number(65))).contains("names more"));
    assert!(read(&body(&|w| { w.number(1); w.number(65_536); w.0.extend(vec![0; 400_000]) })).contains("names more"));
    assert!(read(&body(&|w| { w.number(1); w.number(65_535); w.number(1); w.0.extend([0; 1000]) })).contains("names more"));
    assert!(read(&body(&|w| { w.number(1); w.number(u64::MAX >> 30); w.0.extend([0; 1000]) })).contains("names more"));
    // Steps out of range, a face naming a missing corner, numbers without end, bytes left over.
    let one = |step: i64, face: i64, more: usize| body(&move |w| {
        w.number(1); w.number(3); w.number(1); w.number(0);
        for i in 0..15 { w.signed(if i == 0 { step } else { 0 }); }
        for i in 0..3 { w.signed(if i == 2 { face } else { 0 }); }
        w.0.extend(vec![0; more]);
    });
    assert_eq!(all(&one(5, 1, 0)).1[0].faces, [[0, 1, 1]]);
    assert!(read(&one(MOST_STEPS + 1, 1, 0)).contains("out of range"));
    assert!(read(&one(0, 5, 0)).contains("missing corner"));
    assert!(read(&one(0, -5, 0)).contains("missing corner"));
    assert!(read(&one(0, 1, 1)).contains("more than it says"));
    assert!(read(&body(&|w| w.0.extend([255; 40]))).contains("too long"));
    // A head longer than the file, no head, not base64, not a stream.
    assert!(read(&forged(&[255, 255, 0, 0, 1], 5)).contains("cut short"));
    assert!(read(&forged(&[1], 1)).contains("cut short"));
    for t in ["", "SXB1", "SXB1!!!!", "SXB1AAAA", "SXB1AAAAAAAAAAAA", "{}"] { read(t); }
}

#[test]
fn a_damaged_text_never_panics() {
    let text = model(&sheet(12, 0.5).to_string()).unwrap();
    let raw = {
        let (head, body) = unpacked(&text, &mut MAX_RESOURCE.clone()).unwrap();
        [&(head.len() as u32).to_le_bytes()[..], head.as_bytes(), &body].concat()
    };
    let mut seed = 0x9E37_79B9u32;
    let mut next = || { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; seed as usize };
    let mut read = 0;
    for _ in 0..4000 {
        let mut r = raw.clone();
        for _ in 0..1 + next() % 3 { let at = next() % r.len(); r[at] = next() as u8; }
        if next() % 4 == 0 { r.truncate(next() % r.len()); }
        let t = forged(&r, r.len());
        read += usize::from(read_model(&t, &mut MAX_RESOURCE.clone()).is_ok());
        let _ = (read_sidecar(&t, &mut MAX_RESOURCE.clone()), read_mesh(&t, &mut MAX_RESOURCE.clone()));
    }
    assert!(read > 0, "some damage only moves a corner");
}

#[test]
fn a_resource_keeps_every_path_and_gets_shorter() {
    let path = "models/a.model.json".to_owned();
    let m = collision::Mesh { vertices: vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], triangles: vec![[0, 1, 2]], materials: vec![] };
    let mut f: BTreeMap<String, String> = [
        (path.clone(), sheet(40, 0.25).to_string()),
        (collision::sidecar_for(&path), collision::to_wire(&m)),
        ("maps/a.map.json".into(), r#"{"version":1}"#.into()),
        ("models/not-listed.model.json".into(), sheet(40, 0.25).to_string()),
    ].into();
    let index = crate::content::Declared { maps: vec!["maps/a.map.json".into()], models: vec![path.clone()] };
    f.insert(crate::content::INDEX.into(), index.index().unwrap());
    let short = files(&f, &Default::default()).unwrap();
    assert_eq!(short.keys().collect::<Vec<_>>(), f.keys().collect::<Vec<_>>());
    assert!(is(&short[&path]));
    let col = collision::sidecar_for(&path);
    assert!(short[&col].len() < f[&col].len());
    assert_eq!(read_mesh(&short[&col], &mut MAX_RESOURCE.clone()).unwrap(), m);
    for same in ["maps/a.map.json", "models/not-listed.model.json", crate::content::INDEX] { assert_eq!(short[same], f[same]); }
    assert_eq!(files(&short, &Default::default()), None, "once is enough");
    // The smallest picture sidecar goes compact all the same: only then may its picture be apart.
    let (uv, digest) = (crate::model_picture::sidecar_for(&path), "cd".repeat(32));
    let shared = crate::model_picture::shared_for(&digest);
    let mut pictured = f.clone();
    pictured.extend([(uv.clone(), format!(r#"{{"key":1,"picture":"{digest}","uv":[]}}"#)), (shared.clone(), "QQ==".into())]);
    // Whose picture it is, when it isn't its own.
    let said = files(&pictured, &[(digest.as_str(), "town")].into()).unwrap();
    let side: crate::model_picture::Sidecar = serde_json::from_str(&head(&said[&uv]).unwrap()).unwrap();
    assert_eq!((side.picture.as_deref(), side.from.as_deref()), (Some(digest.as_str()), Some("town")));
    let mut small = files(&pictured, &Default::default()).unwrap();
    assert!(is(&small[&uv]));
    assert_eq!(take_pictures(&mut pictured), [], "a sidecar in JSON names it");
    assert_eq!(take_pictures(&mut small), [(digest, "QQ==".to_owned())]);
    // Its pictures apart, by their names; what isn't one stays.
    let (a, odd) = (crate::model_picture::shared_for(&"ab".repeat(32)), format!("{}x.b64", crate::model_picture::SHARED_PREFIX));
    f.extend([(a.clone(), "QQ==".into()), (odd.clone(), "Qg==".into())]);
    assert_eq!(take_pictures(&mut f), [("ab".repeat(32), "QQ==".to_owned())]);
    assert!(!f.contains_key(&a) && f.contains_key(&odd));
}

/// `COMPACT_DIR=<a folder of resources>`: what real models come to, and the time each form takes
/// to read. `cargo test -p sixm-script --release compact::tests::real -- --ignored --nocapture`.
#[test]
#[ignore]
fn real() {
    let dir = std::path::PathBuf::from(std::env::var("COMPACT_DIR").unwrap());
    let (mut n, mut tris, mut bytes, mut packed, mut times, mut raw) = (0, 0, [0usize; 2], [0usize; 2], [std::time::Duration::ZERO; 3], 0);
    let zip = |t: &str| {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(t.as_bytes()).unwrap();
        z.finish().unwrap().len()
    };
    for part in std::fs::read_dir(dir).unwrap().flatten() {
        for f in std::fs::read_dir(part.path().join("models")).into_iter().flatten().flatten() {
            if !f.file_name().to_string_lossy().ends_with(".model.json") { continue; }
            let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(f.path()).unwrap()).unwrap();
            // The tools' eight numbers a corner: the place and normal, then U and V.
            let mut uvs = Vec::new();
            for p in v["parts"].as_array_mut().into_iter().flatten() {
                let mut uv = Vec::new();
                for c in p["corners"].as_array_mut().unwrap() {
                    let c = c.as_array_mut().unwrap();
                    if c.len() == 8 { uv.push([c[6].as_f64().unwrap() as f32, c[7].as_f64().unwrap() as f32]); c.truncate(6); }
                }
                uvs.push(crate::model_picture::PartUv { part: 0, lod: 0, uv });
            }
            if uvs.is_empty() { continue; }
            let side = serde_json::to_string(&crate::model_picture::Sidecar { key: 1, png: None, picture: Some("ab".repeat(32)), from: None, uv: uvs }).unwrap();
            let json = v.to_string();
            let t = std::time::Instant::now();
            let (Some(a), Some(b)) = (model(&json), sidecar(&side)) else { println!("left: {:?}", f.path().file_name()); continue };
            times[0] += t.elapsed();
            let t = std::time::Instant::now();
            #[derive(serde::Deserialize)] #[allow(dead_code)] struct P { corners: Vec<[f32; 6]>, faces: Vec<[u32; 3]> }
            #[derive(serde::Deserialize)] #[allow(dead_code)] struct M { parts: Vec<P> }
            let m: M = serde_json::from_str(&json).unwrap();
            let _: crate::model_picture::Sidecar = serde_json::from_str(&side).unwrap();
            times[1] += t.elapsed();
            let t = std::time::Instant::now();
            let (_, shapes) = all(&a);
            read_sidecar(&b, &mut MAX_RESOURCE.clone()).unwrap();
            times[2] += t.elapsed();
            for (s, p) in shapes.iter().zip(&m.parts) {
                assert_eq!(s.faces, p.faces);
                assert!(s.corners.iter().zip(&p.corners).all(|(a, b)| a[..3] == b[..3]));
                tris += s.faces.len();
            }
            n += 1;
            raw += size(&a).unwrap() + size(&b).unwrap();
            for (i, (x, y)) in [(&json, &side), (&a, &b)].into_iter().enumerate() {
                bytes[i] += x.len() + y.len();
                packed[i] += zip(x) + zip(y);
            }
        }
    }
    let per = |x: usize| x as f64 / tris as f64;
    println!("{n} models, {tris} triangles; bytes a triangle: json {:.1}, packed {:.2}; compact {:.2}, packed {:.2}, unpacked {:.1}",
        per(bytes[0]), per(packed[0]), per(bytes[1]), per(packed[1]), per(raw));
    println!("making {:?}; reading json {:?}, compact {:?}", times[0], times[1], times[2]);
}
