//! `minimap = "maps/x.minimap.json"`: the file and its pictures, read and checked as the resource
//! starts ([`sixm_script::minimap`]), then sent to players in its bundle.
use super::{Manifest, bounded_file};
use sixm_script::minimap::{MAX_BYTES, MAX_TEXT, check, parse};
use std::path::Path;

/// The bundle entries of the resource's minimap: none when it declares none.
pub(super) fn load(dir: &Path, manifest: &Manifest) -> Result<Vec<(String, String)>, String> {
    let Some(path) = &manifest.minimap else {
        return Ok(Vec::new());
    };
    let wrong = |e: String| format!("minimap {path}: {e}");
    if !path.starts_with("maps/")
        || !path.ends_with(".minimap.json")
        || path.len() <= "maps/.minimap.json".len()
        || !sixm_script::nui::valid_path(path)
    {
        return Err(wrong("a path like maps/town.minimap.json".into()));
    }
    let text = bounded_file(dir, path, MAX_TEXT, "larger than 4 KiB").map_err(wrong)?;
    let text = String::from_utf8(text).map_err(|_| wrong("not UTF-8 text".into()))?;
    let map = parse(text.trim_start_matches('\u{feff}')).map_err(wrong)?;
    let mut left = MAX_BYTES;
    let mut pngs = Vec::new();
    for file in map.files() {
        let png = bounded_file(dir, &file, left, "the pictures come to more than 8 MiB")
            .map_err(|e| wrong(format!("{file}: {e}")))?;
        left -= png.len();
        pngs.push(png);
    }
    let checked = check(map, pngs).map_err(wrong)?;
    // Decoded once here, so that a picture no game could show stops the start and not the players.
    for (n, file) in checked.map.files().iter().enumerate() {
        checked
            .decode(n)
            .map_err(|e| wrong(format!("{file}: {e}")))?;
    }
    Ok(checked.entries())
}

#[cfg(test)]
mod tests {
    use super::super::{client_bundle, is_model_sidecar, legacy_bundle};
    use super::*;
    use std::collections::BTreeMap;

    struct Folder(std::path::PathBuf);
    impl Folder {
        fn new(name: &str) -> Folder {
            let dir =
                std::env::temp_dir().join(format!("sixm-minimap-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("maps")).unwrap();
            Folder(dir)
        }
        fn put(&self, path: &str, bytes: impl AsRef<[u8]>) -> &Self {
            std::fs::write(self.0.join(path), bytes).unwrap();
            self
        }
        fn bundle(&self, manifest: &str) -> Result<super::super::Bundle, String> {
            client_bundle(
                "town",
                &self.0,
                &toml::from_str(manifest).map_err(|e| e.to_string())?,
                None,
                &BTreeMap::new(),
            )
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn png(side: u32) -> Vec<u8> {
        super::super::models::tests::stored_png(side, side)
    }

    const FILE: &str = r#"{"version":1,"picture":"maps/a.png","bounds":[[0,0],[500,500]]}"#;
    const KEY: &str = "minimap = \"maps/a.minimap.json\"";

    #[test]
    fn a_resource_with_only_a_minimap_is_sent_to_players() {
        let f = Folder::new("sent");
        f.put("maps/a.minimap.json", FILE)
            .put("maps/a.png", png(32));
        let bundle = f.bundle(KEY).unwrap();
        let read = sixm_script::minimap::from_bundle(&bundle.files)
            .unwrap()
            .unwrap();
        assert_eq!(read.size, [32, 32]);
        assert!(super::super::has_client(&toml::from_str(KEY).unwrap()));
        // A game from before larger bundles gets the resource without it.
        assert!(bundle.files.keys().all(|p| is_model_sidecar(p)));
        let old = legacy_bundle(&bundle, &toml::from_str(KEY).unwrap(), false).unwrap();
        assert!(old.files.is_empty());
    }

    #[test]
    fn a_wrong_minimap_stops_the_start_and_says_why() {
        let f = Folder::new("wrong");
        f.put("maps/a.minimap.json", FILE);
        assert!(
            f.bundle(KEY).unwrap_err().contains("maps/a.png"),
            "no picture"
        );
        f.put("maps/a.png", "text");
        assert!(f.bundle(KEY).unwrap_err().contains("not a PNG"));
        let mut cut = png(64);
        cut.truncate(60);
        f.put("maps/a.png", cut);
        assert!(f.bundle(KEY).is_err(), "cut short");
        f.put("maps/a.png", png(32))
            .put("maps/a.minimap.json", FILE.replace("500", "5"));
        assert!(f.bundle(KEY).unwrap_err().contains("bounds"));
        f.put("maps/a.minimap.json", format!("\u{feff}{FILE}"));
        assert!(
            f.bundle(KEY).is_ok(),
            "with a byte order mark, as some editors save it"
        );
        for path in [
            "maps/a.json",
            "a.minimap.json",
            "maps/../a.minimap.json",
            "maps/.minimap.json",
        ] {
            assert!(
                f.bundle(&format!("minimap = \"{path}\"")).is_err(),
                "{path}"
            );
        }
    }

    #[test]
    fn a_large_minimap_leaves_room_for_the_resources_words() {
        let f = Folder::new("words");
        std::fs::create_dir_all(f.0.join("locales")).unwrap();
        // 1500 x 1500 stored pixels: more bytes than every game takes for the rest of a resource.
        f.put("maps/a.minimap.json", FILE)
            .put("maps/a.png", png(1500))
            .put("locales/en.json", r#"{"hello":"Hello"}"#);
        let bundle = f.bundle(KEY).unwrap();
        assert!(bundle.size() > larp_net::proto::LEGACY_BUNDLE);
        assert!(bundle.files.contains_key("locales/en.json"));
    }

    #[test]
    fn its_names_are_reserved_and_an_area_resource_has_none() {
        let f = Folder::new("reserved");
        assert!(
            f.bundle("files = [\".sixm-minimap-v1/minimap.json\"]")
                .unwrap_err()
                .contains("reserved")
        );
        let area: Manifest = toml::from_str(&format!(
            "area = true\nmaps = [\"maps/a.map.json\"]\nmodels = [\"m\"]\n{KEY}"
        ))
        .unwrap();
        assert!(
            super::super::area_rules(&area, false)
                .unwrap_err()
                .contains("minimap")
        );
    }
}
