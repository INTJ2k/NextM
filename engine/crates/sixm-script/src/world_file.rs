//! A world file (`world = "maps/<name>.world.json"` in a resource's manifest): this server runs on
//! another map than the game's own. It says where that map is, where players arrive on it, what
//! becomes of the game's own world meanwhile, and at what height its water is.
//!
//! The server checks it when the resource starts and sends the checked text as one inert extra
//! bundle file ([`INDEX`]); each game checks it again ([`of_bundle`]). A game from before it never
//! looks at that file: it runs the resource's maps and scripts as ever, on its own world.

use serde::{Deserialize, Serialize};

/// The bundle entry that holds the world file. No manifest path may use this name.
pub const INDEX: &str = ".sixm-world-v1";
/// What a manifest's `world` path starts and ends with.
pub const DIR: &str = "maps/";
pub const END: &str = ".world.json";
/// The largest world file either side reads.
pub const MAX_BYTES: usize = 64 * 1024;
/// The most places players arrive at.
pub const MAX_SPAWNS: usize = 256;
/// The longest name, in characters.
pub const MAX_NAME: usize = 64;
/// How far from the middle a map may reach on any axis (as map files' positions).
const FARTHEST: f64 = 100_000.0;
/// The least a map measures along any axis: a flat box has no inside.
const LEAST: f64 = 1.0;
/// The most landings of a map beside the game's own.
pub const MAX_LANDINGS: usize = 8;
/// Where a landing may be: the places the game itself has, as its ground is there.
const GROUND: [[f64; 3]; 2] = [[-32_768.0, -32_768.0, -1700.0], [32_768.0, 32_768.0, 2700.0]];
/// How far a landing is from the map, at least and at most (m).
const CROSSING: std::ops::RangeInclusive<f64> = 100.0..=20_000.0;
/// This near the way between a landing and the map (m), things on it are the map's.
const ON_WAY: f64 = 50.0;
/// This near a landing (m) is the game's own ground again.
const LANDED: f64 = 30.0;
/// Over this much (m) outside the map its water becomes the game's own again.
const WATER_EASE: f64 = 1000.0;

/// What becomes of the game's own world while this map is run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StockWorld {
    /// It stays as it is.
    #[default]
    Keep,
    /// It is taken out of sight.
    Hidden,
    /// It stays as it is and players join in it as ever: this map stands beside it, and they
    /// come and go over [`World::landings`]. What the file says counts on the map only.
    Beside,
}

/// A place players arrive at: the ground's height there, and the way they face (degrees).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spawn {
    pub pos: [f64; 3],
    pub heading: f64,
}

/// The map's own water.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Water {
    /// The height of its surface.
    pub level: f64,
}

/// A world file, checked ([`read`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct World {
    pub version: u8,
    pub name: String,
    /// The box the map is in: its low corner, then its high one.
    pub bounds: [[f64; 3]; 2],
    pub spawns: Vec<Spawn>,
    #[serde(default)]
    pub stock_world: StockWorld,
    /// `None`: the game's own water is left as it is.
    #[serde(default)]
    pub water: Option<Water>,
    /// The weather the server starts it with, as `world.set_weather` names them.
    #[serde(default)]
    pub weather: Option<String>,
    /// With [`StockWorld::Beside`] only: where the bridges to the map stand on the game's own
    /// ground. Not in the text of a map without, which reads as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub landings: Vec<Spawn>,
}

impl World {
    /// Whether the map stands beside the game's own world.
    pub fn beside(&self) -> bool {
        self.stock_world == StockWorld::Beside
    }

    /// How far ground point `at` is from the ways between the landings and the map. A way is all
    /// that lies between its landing and any part of the map's box: narrow at the landing, as wide
    /// as the map where it meets it, so it holds a bridge wherever that meets the map.
    pub fn from_way(&self, at: [f64; 2]) -> f64 {
        let to = |l: &Spawn| {
            // The box drawn in to the landing by 1 - t is one slice of the way; how far `at` is
            // from it has one lowest point over t.
            let off = |t: f64| {
                let out = |k: usize| {
                    let side = |c: usize| l.pos[k] + t * (self.bounds[c][k] - l.pos[k]);
                    (side(0) - at[k]).max(at[k] - side(1)).max(0.0)
                };
                out(0).hypot(out(1))
            };
            let (mut a, mut b) = (0.0, 1.0);
            for _ in 0..60 {
                let third = (b - a) / 3.0;
                if off(a + third) <= off(b - third) {
                    b -= third;
                } else {
                    a += third;
                }
            }
            off((a + b) / 2.0)
        };
        self.landings.iter().map(to).fold(f64::INFINITY, f64::min)
    }

    /// Whether `at` is on the way over to a map beside the game's own, and neither over the map
    /// nor at a landing.
    pub fn on_way(&self, at: [f64; 2]) -> bool {
        let landed = |l: &Spawn| (l.pos[0] - at[0]).hypot(l.pos[1] - at[1]) <= LANDED;
        self.beside() && !self.over(at) && !self.landings.iter().any(landed) && self.from_way(at) <= ON_WAY
    }

    /// The landing nearest to `at`.
    pub fn landing(&self, at: [f64; 2]) -> Option<(usize, &Spawn)> {
        let far = |l: &Spawn| (l.pos[0] - at[0]).hypot(l.pos[1] - at[1]);
        self.landings.iter().enumerate().min_by(|a, b| far(a.1).total_cmp(&far(b.1)))
    }

    /// Where the way to waypoint `to` leads along this map's roads for a player at `here`: to a
    /// landing when they are on the map or on the way over and it is in the game's own world,
    /// where those roads end; else to `to` itself.
    pub fn toward(&self, here: [f64; 2], to: [f64; 2]) -> [f64; 2] {
        let mine = |p| self.over(p) || self.on_way(p);
        match self.landing(to) {
            Some((_, l)) if self.beside() && mine(here) && !mine(to) => [l.pos[0], l.pos[1]],
            _ => to,
        }
    }

    /// How much of the map's own water height counts at `at`: all of it over the map, none at the
    /// landings and beyond, and evenly less in between.
    pub fn water_share(&self, at: [f64; 2]) -> f64 {
        let nearest = self.landings.iter().map(|l| self.beyond([l.pos[0], l.pos[1]])).fold(WATER_EASE, f64::min);
        let t = 1.0 - (self.beyond(at) / nearest).min(1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// Whether `at` is in the box.
    pub fn holds(&self, at: [f64; 3]) -> bool {
        (0..3).all(|k| (self.bounds[0][k]..=self.bounds[1][k]).contains(&at[k]))
    }

    /// Whether `at` is over (or under) the map, whatever its height.
    pub fn over(&self, at: [f64; 2]) -> bool {
        self.beyond(at) == 0.0
    }

    /// What `world.map()` gives scripts, on both sides: places as `{x, y, z}`.
    pub fn to_table(&self) -> serde_json::Value {
        let at = |p: &[f64; 3]| serde_json::json!({"x": p[0], "y": p[1], "z": p[2]});
        let spawns: Vec<_> = self.spawns.iter()
            .map(|s| serde_json::json!({"x": s.pos[0], "y": s.pos[1], "z": s.pos[2], "heading": s.heading}))
            .collect();
        let mut t = serde_json::json!({
            "name": self.name,
            "low": at(&self.bounds[0]),
            "high": at(&self.bounds[1]),
            "spawns": spawns,
            "stock_world": self.stock_world,
        });
        if self.beside() {
            t["landings"] = self.landings.iter()
                .map(|s| serde_json::json!({"x": s.pos[0], "y": s.pos[1], "z": s.pos[2], "heading": s.heading}))
                .collect();
        }
        if let Some(w) = self.water {
            t["water"] = w.level.into();
        }
        if let Some(w) = &self.weather {
            t["weather"] = w.as_str().into();
        }
        t
    }

    /// How far ground point `at` is outside the map's sides (0 over it).
    pub fn beyond(&self, at: [f64; 2]) -> f64 {
        let out = |k: usize| {
            (self.bounds[0][k] - at[k])
                .max(at[k] - self.bounds[1][k])
                .max(0.0)
        };
        out(0).hypot(out(1))
    }
}

/// Whether a manifest's `world` is a path a world file may have.
pub fn path_ok(path: &str) -> bool {
    path.starts_with(DIR)
        && path.ends_with(END)
        && path.len() > DIR.len() + END.len()
        && crate::nui::valid_path(path)
}

/// `text` as a world file: every rule here, on the server and again in each game.
pub fn read(text: &str) -> Result<World, String> {
    if text.len() > MAX_BYTES {
        return Err(format!("a world file is at most {} KiB", MAX_BYTES >> 10));
    }
    let w: World = serde_json::from_str(text).map_err(|e| e.to_string())?;
    // serde also takes positional arrays for structs: only named fields here, as in map files.
    let shape: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let named = |key: &str| {
        shape[key]
            .as_array()
            .is_none_or(|rows| rows.iter().all(|r| r.is_object()))
    };
    if !shape.is_object()
        || !named("spawns")
        || !named("landings")
        || !(shape["water"].is_null() || shape["water"].is_object())
    {
        return Err("a world file, its spawns, landings and water are JSON objects".into());
    }
    if w.version != 1 {
        return Err("expected world version 1".into());
    }
    if w.name.trim().is_empty()
        || w.name.trim() != w.name
        || w.name.chars().count() > MAX_NAME
        || w.name.chars().any(char::is_control)
    {
        return Err(format!(
            "name: 1 to {MAX_NAME} characters, no control characters and no spaces around it"
        ));
    }
    let place = |p: &[f64; 3]| p.iter().all(|v| v.is_finite() && v.abs() <= FARTHEST);
    let [low, high] = &w.bounds;
    if !place(low) || !place(high) {
        return Err("bounds: numbers within +/-100000 m".into());
    }
    if (0..3).any(|k| high[k] - low[k] < LEAST) {
        return Err("bounds: [[low x, low y, low z], [high x, high y, high z]], at least 1 m along each axis".into());
    }
    if w.spawns.is_empty() || w.spawns.len() > MAX_SPAWNS {
        return Err(format!("spawns: 1 to {MAX_SPAWNS} places"));
    }
    for (i, s) in w.spawns.iter().enumerate() {
        if !place(&s.pos) || !w.holds(s.pos) {
            return Err(format!("spawns[{i}]: pos must be inside bounds"));
        }
        if !(s.heading.is_finite() && s.heading.abs() <= 360.0) {
            return Err(format!(
                "spawns[{i}]: heading must be within +/-360 degrees"
            ));
        }
    }
    if w.beside() != !w.landings.is_empty() || w.landings.len() > MAX_LANDINGS {
        return Err(format!(
            "landings: 1 to {MAX_LANDINGS} places with stock_world \"beside\", and none without it"
        ));
    }
    for (i, l) in w.landings.iter().enumerate() {
        if !(0..3).all(|k| (GROUND[0][k]..=GROUND[1][k]).contains(&l.pos[k])) {
            return Err(format!(
                "landings[{i}]: pos must be a place in the game's own world"
            ));
        }
        if !CROSSING.contains(&w.beyond([l.pos[0], l.pos[1]])) {
            return Err(format!(
                "landings[{i}]: pos must be {} to {} m outside bounds",
                CROSSING.start(),
                CROSSING.end()
            ));
        }
        if !(l.heading.is_finite() && l.heading.abs() <= 360.0) {
            return Err(format!(
                "landings[{i}]: heading must be within +/-360 degrees"
            ));
        }
    }
    if w.water
        .is_some_and(|l| !(l.level.is_finite() && l.level.abs() <= FARTHEST))
    {
        return Err("water: level must be within +/-100000 m".into());
    }
    if w.weather.as_ref().is_some_and(|n| {
        n.is_empty() || n.len() > 32 || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    }) {
        return Err("weather: a weather's name, as sunny or rain".into());
    }
    Ok(w)
}

/// The text a checked world file is sent as.
pub fn write(w: &World) -> String {
    serde_json::to_string(w).expect("plain JSON")
}

/// The world a bundle's files carry: `None` for a resource that gives none.
pub fn of_bundle(
    files: &std::collections::BTreeMap<String, String>,
) -> Option<Result<World, String>> {
    files.get(INDEX).map(|t| read(t))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORLD: &str = r#"{"version":1,"name":"Harbor","bounds":[[-100,-50,-10],[100,50,80]],
        "spawns":[{"pos":[1,2,3],"heading":90},{"pos":[-5,0,3],"heading":-45.5}],
        "stock_world":"hidden","water":{"level":-1.5},"weather":"rain"}"#;

    #[test]
    fn a_world_file_reads_and_is_sent_as_the_same() {
        let w = read(WORLD).unwrap();
        assert_eq!(
            (w.name.as_str(), w.spawns.len(), w.stock_world),
            ("Harbor", 2, StockWorld::Hidden)
        );
        assert_eq!(
            (w.water, w.weather.as_deref()),
            (Some(Water { level: -1.5 }), Some("rain"))
        );
        assert_eq!(read(&write(&w)), Ok(w));
        // The last three may be null; stock_world, water and weather may be left out.
        let least = read(r#"{"version":1,"name":"a","bounds":[[0,0,0],[1,1,1]],"spawns":[{"pos":[0,0,0],"heading":0}]}"#).unwrap();
        assert_eq!(
            (least.stock_world, least.water, least.weather.clone()),
            (StockWorld::Keep, None, None)
        );
        assert_eq!(read(&write(&least)), Ok(least));
        assert!(
            read(
                &WORLD
                    .replace(r#"{"level":-1.5}"#, "null")
                    .replace(r#""rain""#, "null")
            )
            .is_ok()
        );
    }

    #[test]
    fn what_breaks_a_rule_is_refused() {
        for (from, to) in [
            ("\"version\":1", "\"version\":2"),
            ("\"version\":1", "\"version\":1,\"version\":1"),
            ("\"version\":1", "\"version\":1,\"script\":true"),
            ("\"heading\":90", "\"heading\":90,\"team\":1"),
            ("{\"pos\":[1,2,3],\"heading\":90}", "[[1,2,3],90]"),
            ("{\"level\":-1.5}", "[-1.5]"),
            ("{\"level\":-1.5}", "-1.5"),
            ("{\"level\":-1.5}", "{\"level\":-1.5,\"waves\":1}"),
            ("{\"level\":-1.5}", "{\"level\":1e999}"),
            ("{\"level\":-1.5}", "{\"level\":100001}"),
            ("\"hidden\"", "\"gone\""),
            ("\"hidden\"", "null"),
            ("Harbor", ""),
            ("Harbor", " Harbor"),
            ("Harbor", "Har\\u0007bor"),
            ("[-100,-50,-10],[100,50,80]", "[100,50,80],[-100,-50,-10]"),
            ("[-100,-50,-10],[100,50,80]", "[-100,-50,3],[100,50,3]"),
            (
                "[-100,-50,-10],[100,50,80]",
                "[-100001,-50,-10],[100,50,80]",
            ),
            ("[-100,-50,-10],[100,50,80]", "[-100,-50],[100,50]"),
            ("[-100,-50,-10],[100,50,80]", "[-100,-50,-10]"),
            ("[1,2,3]", "[1,2,81]"),
            ("[1,2,3]", "[101,2,3]"),
            ("\"heading\":90", "\"heading\":361"),
            ("\"rain\"", "\"\""),
            ("\"rain\"", "\"ra in\""),
        ] {
            let text = WORLD.replace(from, to);
            assert_ne!(text, WORLD, "{from}");
            assert!(read(&text).is_err(), "{to}");
        }
        assert!(read("[1]").is_err() && read("").is_err());
        assert!(read(&WORLD.replace("Harbor", &"x".repeat(MAX_NAME + 1))).is_err());
        let none = r#"{"version":1,"name":"a","bounds":[[0,0,0],[1,1,1]],"spawns":[]}"#;
        assert!(read(none).unwrap_err().contains("spawns"));
        let many = vec![r#"{"pos":[0,0,0],"heading":0}"#; MAX_SPAWNS + 1].join(",");
        assert!(
            read(&none.replace("[]", &format!("[{many}]")))
                .unwrap_err()
                .contains("spawns")
        );
        assert!(
            read(&format!("{WORLD}{}", " ".repeat(MAX_BYTES)))
                .unwrap_err()
                .contains("KiB")
        );
    }

    const BESIDE: &str = r#"{"version":1,"name":"Island","bounds":[[1000,-500,-10],[2000,500,80]],
        "spawns":[{"pos":[1500,0,3],"heading":90}],"stock_world":"beside",
        "landings":[{"pos":[0,0,5],"heading":270},{"pos":[1500,3000,8],"heading":0}]}"#;

    #[test]
    fn a_map_beside_the_games_own_says_where_its_bridges_land() {
        let w = read(BESIDE).unwrap();
        assert!(w.beside() && w.landings.len() == 2);
        assert_eq!(read(&write(&w)), Ok(w.clone()));
        let t = w.to_table();
        assert_eq!(
            (t["stock_world"].as_str(), t["landings"][1]["y"].as_f64()),
            (Some("beside"), Some(3000.0))
        );
        for (from, to) in [
            ("\"beside\"", "\"keep\""),
            ("\"beside\"", "\"hidden\""),
            ("[0,0,5]", "[0,0]"),
            ("[0,0,5]", "[1e999,0,5]"),
            ("[0,0,5]", "[-32769,0,5]"),
            ("[0,0,5]", "[0,0,2701]"),
            ("[0,0,5]", "[0,0,-1701]"),
            ("[0,0,5]", "[1200,0,5]"),
            ("[0,0,5]", "[901,0,5]"),
            ("[0,0,5]", "[-19001,0,5]"),
            ("\"heading\":270", "\"heading\":-361"),
            ("\"heading\":270", "\"heading\":270,\"name\":\"a\""),
            ("{\"pos\":[0,0,5],\"heading\":270}", "[[0,0,5],270]"),
        ] {
            let text = BESIDE.replace(from, to);
            assert_ne!(text, BESIDE, "{from}");
            assert!(read(&text).is_err(), "{to}");
        }
        let (head, _) = BESIDE.split_once("\"landings\"").unwrap();
        let with = |rows: &str| read(&format!("{head}\"landings\":[{rows}]}}"));
        assert!(with("").unwrap_err().contains("landings"));
        let row = r#"{"pos":[0,0,5],"heading":0}"#;
        assert!(with(&[row; MAX_LANDINGS].join(",")).is_ok());
        assert!(with(&[row; MAX_LANDINGS + 1].join(",")).is_err());
    }

    #[test]
    fn maps_from_before_landings_read_and_are_sent_as_before() {
        for mode in ["keep", "hidden"] {
            let w = read(&WORLD.replace("hidden", mode)).unwrap();
            assert!(!w.beside() && w.landings.is_empty());
            assert!(!write(&w).contains("landings"));
            assert!(w.to_table().get("landings").is_none());
            assert_eq!(w.from_way([0.0, 0.0]), f64::INFINITY);
            assert!(!w.on_way([150.0, 0.0]) && w.landing([0.0, 0.0]).is_none());
        }
    }

    #[test]
    fn the_way_over_is_what_lies_between_a_landing_and_the_map() {
        let w = read(BESIDE).unwrap();
        // Wherever a straight bridge meets the box it is on the way.
        for y in [-500.0, 0.0, 500.0] {
            for k in 1..10 {
                let t = f64::from(k) / 10.0;
                assert!(w.from_way([1000.0 * t, y * t]) < 1e-6, "{y} {t}");
            }
        }
        assert!((w.from_way([500.0, -1250.0]) - 894.4).abs() < 0.1, "square to its side");
        assert!(w.on_way([500.0, 0.0]) && w.on_way([1500.0, 2000.0]));
        assert!(!w.on_way([20.0, 0.0]), "at the landing");
        assert!(!w.on_way([1500.0, 0.0]), "over the map");
        assert!(!w.on_way([-200.0, 0.0]) && !w.on_way([200.0, 900.0]) && !w.on_way([2300.0, 0.0]));
        assert_eq!(w.landing([400.0, 0.0]).unwrap().0, 0);
        assert_eq!(w.landing([1500.0, 1700.0]).unwrap().0, 1);
    }

    #[test]
    fn the_way_to_the_games_own_world_leads_to_the_landing_nearest_the_waypoint() {
        let w = read(BESIDE).unwrap();
        let (map, bridge, city, north) = ([1500.0, 0.0], [500.0, 0.0], [-900.0, 40.0], [1400.0, 4000.0]);
        assert_eq!(w.toward(map, city), [0.0, 0.0]);
        assert_eq!(w.toward(bridge, city), [0.0, 0.0]);
        assert_eq!(w.toward(map, north), [1500.0, 3000.0]);
        // On the map, or from the game's own world: the waypoint itself.
        for (here, to) in [(map, [1900.0, 300.0]), (bridge, map), (city, map), (city, north), ([10.0, 0.0], city)] {
            assert_eq!(w.toward(here, to), to);
        }
        let hidden = read(WORLD).unwrap();
        assert_eq!(hidden.toward([0.0, 0.0], [900.0, 0.0]), [900.0, 0.0]);
    }

    #[test]
    fn the_maps_water_ends_before_the_landings() {
        let w = read(BESIDE).unwrap();
        assert_eq!(w.water_share([1500.0, 0.0]), 1.0);
        assert_eq!(w.water_share([0.0, 0.0]), 0.0);
        assert_eq!(w.water_share([500.0, 0.0]), 0.5);
        let mut last = 1.0;
        for x in (0..=1000).rev().step_by(10) {
            let share = w.water_share([f64::from(x), 0.0]);
            assert!(share <= last && last - share < 0.02, "{x}");
            last = share;
        }
        // A landing nearer than that: none left there all the same.
        let near = read(&BESIDE.replace("[0,0,5]", "[600,0,5]")).unwrap();
        assert_eq!(near.water_share([600.0, 0.0]), 0.0);
    }

    #[test]
    fn paths_and_places() {
        assert!(path_ok("maps/harbor.world.json"));
        for bad in [
            "maps/.world.json",
            "harbor.world.json",
            "maps/harbor.json",
            "maps/../x.world.json",
            "maps/a.map.json",
            "../maps/a.world.json",
        ] {
            assert!(!path_ok(bad), "{bad}");
        }
        let w = read(WORLD).unwrap();
        assert!(w.holds([100.0, 50.0, 80.0]) && !w.holds([0.0, 0.0, 81.0]));
        assert!(w.over([0.0, 0.0]) && !w.over([0.0, 51.0]));
        assert_eq!(w.beyond([103.0, 54.0]), 5.0);
        let t = w.to_table();
        assert_eq!(
            (
                t["low"]["x"].as_f64(),
                t["high"]["z"].as_f64(),
                t["spawns"][0]["heading"].as_f64()
            ),
            (Some(-100.0), Some(80.0), Some(90.0))
        );
        assert_eq!(
            (
                t["stock_world"].as_str(),
                t["water"].as_f64(),
                t["weather"].as_str()
            ),
            (Some("hidden"), Some(-1.5), Some("rain"))
        );
    }

    #[test]
    fn a_bundle_gives_its_world_only_under_the_reserved_name() {
        let mut files =
            std::collections::BTreeMap::from([("maps/a.world.json".to_owned(), WORLD.to_owned())]);
        assert!(of_bundle(&files).is_none());
        files.insert(INDEX.into(), WORLD.into());
        assert!(of_bundle(&files).unwrap().is_ok());
        files.insert(INDEX.into(), "{}".into());
        assert!(of_bundle(&files).unwrap().is_err());
    }
}
