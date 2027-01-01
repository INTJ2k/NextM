//! A resource's own minimap (`minimap = "maps/x.minimap.json"` in resource.toml): a picture seen
//! from above and where in the world it lies. The server checks the file and its pictures when the
//! resource starts and sends them in the resource's bundle; a player's game checks all of it again.
//!
//! In the bundle everything lies below [`PREFIX`], which no manifest path may use: the file's text
//! as [`INDEX`], and each picture as base64 of its PNG ([`entry`]). Games from before minimaps
//! don't read those names.

use std::collections::BTreeMap;

/// The bundle entries of a minimap start with this. Inert for games that don't know it.
pub const PREFIX: &str = ".sixm-minimap-v1/";
/// The entry with the minimap file's text.
pub const INDEX: &str = ".sixm-minimap-v1/minimap.json";
/// The minimap file's largest size: it names one picture and a few numbers.
pub const MAX_TEXT: usize = 4096;
/// The most tiles across and down.
pub const MAX_TILES: u32 = 4;
/// A picture's longest side, in pixels: what every runner's painter takes as one texture.
pub const MAX_SIDE: u32 = 2048;
pub const MIN_SIDE: u32 = 16;
/// The most pixels of all tiles together (64 MiB in a player's graphics memory).
pub const MAX_PIXELS: u64 = 4096 * 4096;
/// The most bytes of all the PNG files together.
pub const MAX_BYTES: usize = 8 << 20;
/// How far from the world's middle the bounds may reach, as a map's objects.
pub const MAX_REACH: f64 = 100_000.0;
/// The bounds' shortest side, in metres.
pub const MIN_SPAN: f64 = 10.0;

/// A minimap file, checked.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Minimap {
    version: u32,
    /// The picture's path in the resource. North (+y) is up, east (+x) to the right.
    pub picture: String,
    /// The world's x and y, in metres, of the picture's lower left and upper right corners.
    pub bounds: [[f64; 2]; 2],
    /// Columns and rows, when the picture is cut into files: see [`Minimap::files`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tiles: Option<[u32; 2]>,
}

/// Reads and checks a minimap file's text.
pub fn parse(text: &str) -> Result<Minimap, String> {
    if text.len() > MAX_TEXT {
        return Err(format!("a minimap file is at most {MAX_TEXT} bytes"));
    }
    let map: Minimap = serde_json::from_str(text).map_err(|e| e.to_string())?;
    // serde takes a list for a struct and null for a field left out: the file is an object, and
    // `tiles` is there with two numbers or not at all.
    let shape: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if !shape.is_object() {
        return Err("a minimap file is a JSON object".into());
    }
    if shape.get("tiles").is_some_and(serde_json::Value::is_null) {
        return Err("tiles: [columns, rows], or left out".into());
    }
    if map.version != 1 {
        return Err("expected minimap version 1".into());
    }
    if !map.picture.starts_with("maps/")
        || !map.picture.ends_with(".png")
        || map.picture.len() <= "maps/.png".len()
        || !crate::nui::valid_path(&map.picture)
    {
        return Err("picture: a path like maps/town.png".into());
    }
    let [low, high] = map.bounds;
    if !low
        .iter()
        .chain(&high)
        .all(|v| v.is_finite() && v.abs() <= MAX_REACH)
    {
        return Err(format!(
            "bounds: [[x0, y0], [x1, y1]] within +/-{MAX_REACH} m"
        ));
    }
    if (0..2).any(|k| high[k] - low[k] < MIN_SPAN) {
        return Err(format!(
            "bounds: the lower left corner first, then the upper right, at least {MIN_SPAN} m apart each way"
        ));
    }
    if map
        .tiles
        .is_some_and(|t| t.iter().any(|n| !(1..=MAX_TILES).contains(n)))
    {
        return Err(format!("tiles: 1 to {MAX_TILES} columns and rows"));
    }
    Ok(map)
}

impl Minimap {
    /// Columns and rows: one of each for a picture in one file.
    pub fn grid(&self) -> [u32; 2] {
        self.tiles.unwrap_or([1, 1])
    }

    /// The picture's files in the resource, each row from west to east, the northern row first:
    /// `picture` itself, or with `tiles` `maps/town_<column>_<row>.png` for `maps/town.png`,
    /// counted from 0.
    pub fn files(&self) -> Vec<String> {
        let Some([columns, rows]) = self.tiles else {
            return vec![self.picture.clone()];
        };
        let stem = self.picture.strip_suffix(".png").unwrap_or(&self.picture);
        (0..rows)
            .flat_map(|r| (0..columns).map(move |c| (c, r)))
            .map(|(c, r)| format!("{stem}_{c}_{r}.png"))
            .collect()
    }
}

/// The bundle entry of picture `n` (as [`Minimap::files`] counts them).
pub fn entry(n: usize) -> String {
    format!("{PREFIX}{n}.png")
}

/// A PNG's width and height, from its header alone: nothing is decoded or made room for.
pub fn png_size(png: &[u8]) -> Result<[u32; 2], String> {
    let head = png
        .get(..24)
        .filter(|h| h.starts_with(b"\x89PNG\r\n\x1a\n") && &h[12..16] == b"IHDR");
    let head = head.ok_or("not a PNG")?;
    let number =
        |at: usize| u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    Ok([number(16), number(20)])
}

/// A minimap with its pictures (PNG files, as [`Minimap::files`] lists them), checked: each a PNG
/// of the same size, within the limits. The pictures themselves are not decoded here.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    pub map: Minimap,
    /// Each tile's width and height in pixels.
    pub size: [u32; 2],
    pub pngs: Vec<Vec<u8>>,
}

pub fn check(map: Minimap, pngs: Vec<Vec<u8>>) -> Result<Checked, String> {
    let files = map.files();
    if pngs.len() != files.len() {
        return Err(format!("{} pictures for {} tiles", pngs.len(), files.len()));
    }
    let bytes: usize = pngs.iter().map(Vec::len).sum();
    if bytes > MAX_BYTES {
        return Err(format!(
            "its pictures come to {} KiB, more than {} KiB",
            bytes / 1024,
            MAX_BYTES / 1024
        ));
    }
    let mut size = None;
    for (png, file) in pngs.iter().zip(&files) {
        let [w, h] = png_size(png).map_err(|e| format!("{file}: {e}"))?;
        if [w, h].iter().any(|n| !(MIN_SIDE..=MAX_SIDE).contains(n)) {
            return Err(format!(
                "{file}: {w}x{h} pixels; each side is {MIN_SIDE} to {MAX_SIDE} (cut a larger picture into tiles)"
            ));
        }
        if size.is_some_and(|s| s != [w, h]) {
            return Err(format!(
                "{file}: {w}x{h} pixels; every tile has the same size"
            ));
        }
        size = Some([w, h]);
    }
    let size = size.ok_or("no picture")?;
    let pixels = u64::from(size[0]) * u64::from(size[1]) * pngs.len() as u64;
    if pixels > MAX_PIXELS {
        return Err(format!("{pixels} pixels in all; at most {MAX_PIXELS}"));
    }
    Ok(Checked { map, size, pngs })
}

impl Checked {
    /// Picture `n` as RGBA, four bytes a pixel with straight alpha: fails on a PNG that is not
    /// whole. A picture is never larger than its header said, which [`check`] has bounded.
    pub fn decode(&self, n: usize) -> Result<Vec<u8>, String> {
        let bytes = self.pngs.get(n).ok_or("no such picture")?;
        let mut d = png::Decoder::new(std::io::Cursor::new(bytes));
        d.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = d.read_info().map_err(|e| format!("PNG: {e}"))?;
        if [reader.info().width, reader.info().height] != self.size {
            return Err("PNG: another size than its header's".into());
        }
        let mut raw = vec![0; reader.output_buffer_size().ok_or("PNG: too large")?];
        let info = reader
            .next_frame(&mut raw)
            .map_err(|e| format!("PNG: {e}"))?;
        let raw = &raw[..info.buffer_size()];
        let mut out = Vec::with_capacity(self.size[0] as usize * self.size[1] as usize * 4);
        match info.color_type {
            png::ColorType::Rgba => out.extend_from_slice(raw),
            png::ColorType::Rgb => raw
                .chunks_exact(3)
                .for_each(|c| out.extend([c[0], c[1], c[2], 255])),
            png::ColorType::Grayscale => raw.iter().for_each(|&g| out.extend([g, g, g, 255])),
            png::ColorType::GrayscaleAlpha => raw
                .chunks_exact(2)
                .for_each(|c| out.extend([c[0], c[0], c[0], c[1]])),
            png::ColorType::Indexed => return Err("PNG: its palette can't be read".into()),
        }
        Ok(out)
    }

    /// The bundle entries that carry it.
    pub fn entries(&self) -> Vec<(String, String)> {
        let mut out = vec![(
            INDEX.to_owned(),
            serde_json::to_string(&self.map).unwrap_or_default(),
        )];
        out.extend(
            self.pngs
                .iter()
                .enumerate()
                .map(|(n, png)| (entry(n), data_encoding::BASE64.encode(png))),
        );
        out
    }
}

/// The minimap in a started resource's bundle, checked as the server checks it. `None`: it has none.
pub fn from_bundle(files: &BTreeMap<String, String>) -> Result<Option<Checked>, String> {
    let Some(text) = files.get(INDEX) else {
        return Ok(None);
    };
    let map = parse(text)?;
    let mut left = MAX_BYTES;
    let mut pngs = Vec::new();
    for n in 0..map.files().len() {
        let text = files
            .get(&entry(n))
            .ok_or_else(|| format!("picture {n}: not sent"))?;
        // Checked before any room is made for it: base64 is 4 characters for 3 bytes.
        if text.len() / 4 * 3 > left + 3 {
            return Err(format!(
                "its pictures come to more than {} KiB",
                MAX_BYTES / 1024
            ));
        }
        let png = data_encoding::BASE64
            .decode(text.as_bytes())
            .map_err(|_| format!("picture {n}: not base64"))?;
        left = left.saturating_sub(png.len());
        pngs.push(png);
    }
    check(map, pngs).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Rgb);
        let mut w_ = e.write_header().unwrap();
        w_.write_image_data(&vec![90; (w * h * 3) as usize])
            .unwrap();
        w_.finish().unwrap();
        out
    }

    const PLAIN: &str =
        r#"{"version":1,"picture":"maps/town.png","bounds":[[-100,-50],[300,150]]}"#;

    #[test]
    fn a_minimap_names_its_picture_and_where_it_lies() {
        let m = parse(PLAIN).unwrap();
        assert_eq!(m.bounds, [[-100.0, -50.0], [300.0, 150.0]]);
        assert_eq!(m.grid(), [1, 1]);
        assert_eq!(m.files(), ["maps/town.png"]);
        let m = parse(
            r#"{"version":1,"picture":"maps/town.png","bounds":[[0,0],[10,10]],"tiles":[2,3]}"#,
        )
        .unwrap();
        assert_eq!(
            m.files(),
            [
                "maps/town_0_0.png",
                "maps/town_1_0.png",
                "maps/town_0_1.png",
                "maps/town_1_1.png",
                "maps/town_0_2.png",
                "maps/town_1_2.png"
            ]
        );
    }

    #[test]
    fn what_is_not_the_format_is_refused() {
        let with = |bounds: &str, rest: &str| {
            format!(r#"{{"version":1,"picture":"maps/a.png","bounds":{bounds}{rest}}}"#)
        };
        assert!(parse(&with("[[0,0],[10,10]]", "")).is_ok());
        for (text, why) in [
            (with("[[0,0],[10,10]]", r#","zoom":2"#), "an unknown field"),
            (with("[[0,0],[10,10]]", r#","version":1"#), "a field twice"),
            (with("[[0,0],[10,10]]", r#","tiles":null"#), "tiles null"),
            (with("[[0,0],[10,10]]", r#","tiles":[0,1]"#), "no columns"),
            (
                with("[[0,0],[10,10]]", r#","tiles":[5,1]"#),
                "too many columns",
            ),
            (with("[[0,0],[10,10]]", r#","tiles":[1]"#), "one number"),
            (with("[[0,0],[1e999,10]]", ""), "not finite"),
            (with("[[0,0],[100001,10]]", ""), "too far"),
            (with("[[10,10],[0,0]]", ""), "corners swapped"),
            (with("[[0,0],[10,9.5]]", ""), "too small"),
            (r#"[1,"maps/a.png",[[0,0],[10,10]],null]"#.into(), "a list"),
            (PLAIN.replace("\"version\":1", "\"version\":2"), "version"),
            (PLAIN.replace("maps/town.png", "town.png"), "not in maps/"),
            (PLAIN.replace("maps/town.png", "maps/../a.png"), "outside"),
            (PLAIN.replace("maps/town.png", "maps/town.jpg"), "not a PNG"),
            (PLAIN.replace("maps/town.png", "maps/.png"), "no name"),
            (format!("{PLAIN}{}", " ".repeat(MAX_TEXT)), "too long"),
        ] {
            assert!(parse(&text).is_err(), "{why}: {text:.120}");
        }
    }

    #[test]
    fn pictures_are_counted_and_measured_by_their_headers() {
        let map = parse(PLAIN).unwrap();
        let ok = check(map.clone(), vec![png(64, 32)]).unwrap();
        assert_eq!(ok.size, [64, 32]);
        assert_eq!(ok.decode(0).unwrap().len(), 64 * 32 * 4);
        assert!(check(map.clone(), Vec::new()).is_err(), "none");
        assert!(
            check(
                map.clone(),
                vec![b"GIF89a and more than twenty four bytes".to_vec()]
            )
            .unwrap_err()
            .contains("not a PNG")
        );
        assert!(check(map.clone(), vec![png(8, 64)]).is_err(), "too small");
        // A header that says more than a texture may have is refused with nothing decoded.
        let mut huge = png(16, 16);
        huge[16..20].copy_from_slice(&60_000u32.to_be_bytes());
        assert!(
            check(map.clone(), vec![huge])
                .unwrap_err()
                .contains("60000x16")
        );
        let tiled = parse(&PLAIN.replace("}", ",\"tiles\":[2,1]}")).unwrap();
        assert!(
            check(tiled.clone(), vec![png(32, 32), png(32, 16)])
                .unwrap_err()
                .contains("same size")
        );
        assert!(check(tiled, vec![png(32, 32), png(32, 32)]).is_ok());
        // 16 tiles of the largest side are more than all of them may have together.
        let grid = parse(&PLAIN.replace("}", ",\"tiles\":[4,4]}")).unwrap();
        let mut big = png(16, 16);
        big[16..20].copy_from_slice(&MAX_SIDE.to_be_bytes());
        big[20..24].copy_from_slice(&MAX_SIDE.to_be_bytes());
        assert!(
            check(grid, vec![big; 16])
                .unwrap_err()
                .contains("pixels in all")
        );
        assert!(
            check(map, vec![[png(16, 16), vec![0; MAX_BYTES]].concat()])
                .unwrap_err()
                .contains("KiB")
        );
    }

    #[test]
    fn a_picture_cut_short_is_not_decoded() {
        let map = parse(PLAIN).unwrap();
        let mut cut = png(64, 64);
        cut.truncate(50);
        assert!(check(map, vec![cut]).unwrap().decode(0).is_err());
    }

    #[test]
    fn what_a_server_sends_is_what_a_game_reads() {
        let tiled = parse(&PLAIN.replace("}", ",\"tiles\":[2,1]}")).unwrap();
        let sent = check(tiled, vec![png(32, 16), png(32, 16)]).unwrap();
        let mut files: BTreeMap<String, String> = sent.entries().into_iter().collect();
        assert!(files.keys().all(|p| p.starts_with(PREFIX)));
        assert_eq!(from_bundle(&files).unwrap(), Some(sent));
        files.insert(entry(1), "not base64!".into());
        assert!(from_bundle(&files).is_err());
        files.remove(&entry(1));
        assert!(from_bundle(&files).unwrap_err().contains("not sent"));
        files.insert(entry(1), "A".repeat(MAX_BYTES * 2));
        assert!(from_bundle(&files).unwrap_err().contains("more than"));
        files.insert(INDEX.into(), "{}".into());
        assert!(from_bundle(&files).is_err());
        files.remove(INDEX);
        assert_eq!(from_bundle(&files), Ok(None), "a resource with none");
    }
}
