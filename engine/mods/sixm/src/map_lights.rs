//! The `lights` of a resource's map files: point lights placed with its objects, drawn by
//! this player's game while they are near, with no client script.
//!
//! Each light is drawn the way `light.set` draws one ([`crate::script_lights`]: the game's own
//! `DRAW_LIGHT_WITH_RANGE`, once a frame), but these are not `light.set`'s: they have their own
//! limits and do not use up its 128 a resource and 256 in all.
//!
//! A map may hold thousands. What is drawn is bounded by [`MAX_DRAWN`], not by what a map holds:
//! once a frame every light is checked against its `distance` from the player (a handful of
//! multiplications each, nothing is allocated), and only the nearest [`MAX_DRAWN`] of those within
//! reach are drawn. Past that cap the farthest of them stay dark until a nearer one is out of
//! reach; they are never queued. A resource keeps at most [`MAX_PER_RESOURCE`] (the server
//! refuses a map with more, so this is only a backstop).

use std::collections::BTreeMap;
use std::sync::Mutex;

use larp_mod_api::{Mod, game};

use crate::script_lights::{self, Anchor, Scene, Spot};

/// Lights one resource's map files hold, as the server checks them.
pub(crate) const MAX_PER_RESOURCE: usize = 4096;
/// Lights drawn in one frame from all map files together.
pub(crate) const MAX_DRAWN: usize = 32;
/// How far from the player a light is drawn when it names no `distance`, and the most it may name.
pub(crate) const DEFAULT_DISTANCE: f32 = 100.0;
pub(crate) const MAX_DISTANCE: f32 = 500.0;

/// One light of a map file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MapLight {
    pub at: [f32; 3],
    pub spot: Spot,
    /// Drawn while the player is within this many metres of `at`.
    pub distance: f32,
}

/// The lights of every running resource's map files, by resource name.
#[derive(Default)]
pub(crate) struct MapLights {
    by_owner: BTreeMap<String, Vec<MapLight>>,
    /// The picks of the frame, kept to be used again so a frame allocates nothing.
    picked: Vec<(f32, MapLight)>,
}

impl MapLights {
    /// Keeps `lights` as `owner`'s, in place of any it had (a restart). Past
    /// [`MAX_PER_RESOURCE`] the rest are dropped; returns how many were.
    pub(crate) fn set(&mut self, owner: &str, mut lights: Vec<MapLight>) -> usize {
        let dropped = lights.len().saturating_sub(MAX_PER_RESOURCE);
        lights.truncate(MAX_PER_RESOURCE);
        if lights.is_empty() {
            self.by_owner.remove(owner);
        } else {
            self.by_owner.insert(owner.to_owned(), lights);
        }
        dropped
    }

    pub(crate) fn release(&mut self, owner: &str) {
        self.by_owner.remove(owner);
    }

    pub(crate) fn release_all(&mut self) {
        self.by_owner.clear();
    }

    pub(crate) fn len(&self) -> usize {
        self.by_owner.values().map(Vec::len).sum()
    }

    /// The nearest [`MAX_DRAWN`] lights that `me` is within the `distance` of, nearest first.
    fn near(&mut self, me: [f32; 3]) -> &[(f32, MapLight)] {
        self.picked.clear();
        for light in self.by_owner.values().flatten() {
            let d2: f32 = (0..3).map(|k| (light.at[k] - me[k]).powi(2)).sum();
            // Written so that a NaN is out of reach too.
            if !(d2 <= light.distance * light.distance) {
                continue;
            }
            if self.picked.len() == MAX_DRAWN {
                // Full: it must beat the farthest kept to get in.
                if d2 >= self.picked[MAX_DRAWN - 1].0 {
                    continue;
                }
                self.picked.pop();
            }
            let at = self.picked.partition_point(|(d, _)| *d <= d2);
            self.picked.insert(at, (d2, *light));
        }
        &self.picked
    }
}

/// Once a frame: draws the lights near `me`. Returns how many.
pub(crate) fn draw(lights: &mut MapLights, me: [f32; 3], scene: &mut impl Scene) -> usize {
    let near = lights.near(me);
    for (_, light) in near {
        scene.draw(light.at, &light.spot);
    }
    near.len()
}

static LIGHTS: Mutex<Option<MapLights>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut MapLights) -> R) -> R {
    let mut l = LIGHTS.lock().unwrap_or_else(|e| e.into_inner());
    f(l.get_or_insert_with(MapLights::default))
}

/// Reads the `lights` of one map file. `None` for a light this game does not take.
pub(crate) fn parse(text: &str) -> Option<Vec<MapLight>> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let Some(rows) = v.get("lights") else {
        return Some(Vec::new());
    };
    let num = |v: Option<&serde_json::Value>| v?.as_f64().filter(|x| x.is_finite());
    let mut out = Vec::new();
    for row in rows.as_array()? {
        let three = |key: &str| -> Option<[f64; 3]> {
            let a = row.get(key)?.as_array()?;
            Some([num(a.first())?, num(a.get(1))?, num(a.get(2))?]).filter(|_| a.len() == 3)
        };
        let [x, y, z] = three("pos")?;
        let colour = three("colour")?.map(|c| {
            if c.fract() == 0.0 && (0.0..=255.0).contains(&c) {
                Some(c as u8)
            } else {
                None
            }
        });
        let colour = [colour[0]?, colour[1]?, colour[2]?];
        let optional = |key: &str, default: f32| match row.get(key) {
            None => Some(default),
            some => num(some).map(|n| n as f32),
        };
        let distance = optional("distance", DEFAULT_DISTANCE)?;
        if !(1.0..=MAX_DISTANCE).contains(&distance) {
            return None;
        }
        let at = [x as f32, y as f32, z as f32];
        let spot = Spot::new(
            Anchor::Place(at),
            colour,
            optional("range", script_lights::DEFAULT_RANGE)?,
            optional("intensity", script_lights::DEFAULT_INTENSITY)?,
        )
        .ok()?;
        out.push(MapLight { at, spot, distance });
    }
    Some(out)
}

/// The lights of a resource's map files, read on any thread, and the files with one this game
/// does not take.
pub(crate) fn read_files<'a>(files: impl IntoIterator<Item = (&'a String, &'a String)>) -> (Vec<MapLight>, Vec<String>) {
    let (mut all, mut refused) = (Vec::new(), Vec::new());
    for (path, text) in files {
        match parse(text) {
            Some(lights) => all.extend(lights),
            None => refused.push(path.clone()),
        }
    }
    (all, refused)
}

/// The map files of a resource that starts ([`read_files`]): its lights from now on, in place of
/// any it had.
pub(crate) fn load(m: &Mod, owner: &str, (all, refused): (Vec<MapLight>, Vec<String>)) {
    for path in refused {
        m.log(&format!("map lights: [{owner}] {path} has a light this game does not take"));
    }
    let kept = all.len().min(MAX_PER_RESOURCE);
    let dropped = with(|l| l.set(owner, all));
    if kept > 0 {
        m.log(&format!("map lights: [{owner}] {kept} lights"));
    }
    if dropped > 0 {
        m.log(&format!(
            "map lights: [{owner}] {dropped} lights past {MAX_PER_RESOURCE} left out"
        ));
    }
}

/// A resource stops or fails to start: its lights are not drawn from the next frame.
pub fn release(owner: &str) {
    with(|l| l.release(owner));
}

/// The player leaves the server, or sixm unloads.
pub fn release_all() {
    with(|l| l.release_all());
}

/// Frame step on the real game.
pub fn step(m: &Mod) {
    if with(|l| l.len()) == 0 || !script_lights::supported(m) {
        return;
    }
    let Some(me) = game::player_ped(m).and_then(|ped| game::coords(m, ped)) else {
        return;
    };
    with(|l| draw(l, [me.x, me.y, me.z], &mut script_lights::game_scene(m)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake(Vec<([f32; 3], Spot)>);

    impl Scene for Fake {
        fn place(&mut self, _: &Anchor) -> Option<[f32; 3]> {
            None
        }
        fn draw(&mut self, at: [f32; 3], spot: &Spot) {
            self.0.push((at, *spot));
        }
    }

    fn light(x: f32, distance: f32) -> MapLight {
        let at = [x, 0.0, 0.0];
        MapLight {
            at,
            spot: Spot::new(Anchor::Place(at), [255, 0, 0], 10.0, 5.0).unwrap(),
            distance,
        }
    }

    fn drawn(l: &mut MapLights, me: [f32; 3]) -> Vec<f32> {
        let mut fake = Fake::default();
        assert_eq!(draw(l, me, &mut fake), fake.0.len());
        fake.0.iter().map(|(at, _)| at[0]).collect()
    }

    #[test]
    fn the_limits_the_docs_state() {
        assert_eq!((MAX_PER_RESOURCE, MAX_DRAWN), (4096, 32));
        assert_eq!((DEFAULT_DISTANCE, MAX_DISTANCE), (100.0, 500.0));
    }

    #[test]
    fn the_object_reader_takes_a_file_with_lights_and_leaves_them() {
        // What a game from before lights does with such a file: its objects and hides, no error.
        let text = r#"{"version":1,"lights":[{"pos":[1,2,3],"colour":[255,128,0]}],"hide":[]}"#;
        assert_eq!(crate::map_objects::parse(text), Some((vec![], vec![])));
    }

    #[test]
    fn a_file_without_lights_has_none_and_missing_fields_take_defaults() {
        assert_eq!(parse(r#"{"version":1,"hide":[]}"#), Some(vec![]));
        let got =
            parse(r#"{"version":1,"lights":[{"pos":[1,2,3],"colour":[255,128,0]}]}"#).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(
            (got[0].at, got[0].spot.colour),
            ([1.0, 2.0, 3.0], [255, 128, 0])
        );
        assert_eq!(
            (got[0].spot.range, got[0].spot.intensity, got[0].distance),
            (10.0, 5.0, 100.0)
        );
        let set = parse(r#"{"lights":[{"pos":[0,0,0],"colour":[0,0,1],"range":50,"intensity":20,"distance":500}]}"#).unwrap();
        assert_eq!(
            (set[0].spot.range, set[0].spot.intensity, set[0].distance),
            (50.0, 20.0, 500.0)
        );
    }

    #[test]
    fn a_light_this_game_does_not_take_makes_the_file_s_lights_none() {
        let ok = r#"{"pos":[0,0,0],"colour":[1,2,3]}"#;
        assert!(parse(&format!(r#"{{"lights":[{ok}]}}"#)).is_some());
        for bad in [
            r#"{"colour":[1,2,3]}"#,
            r#"{"pos":[0,0],"colour":[1,2,3]}"#,
            r#"{"pos":[0,0,0]}"#,
            r#"{"pos":[0,0,0],"colour":[256,0,0]}"#,
            r#"{"pos":[0,0,0],"colour":[1.5,0,0]}"#,
            r#"{"pos":[0,0,0],"colour":[1,2,3],"range":0}"#,
            r#"{"pos":[0,0,0],"colour":[1,2,3],"range":51}"#,
            r#"{"pos":[0,0,0],"colour":[1,2,3],"intensity":21}"#,
            r#"{"pos":[0,0,0],"colour":[1,2,3],"distance":0.5}"#,
            r#"{"pos":[0,0,0],"colour":[1,2,3],"distance":501}"#,
            r#"{"pos":[0,0,0],"colour":[1,2,3],"range":"big"}"#,
            r#"{"pos":[100001,0,0],"colour":[1,2,3]}"#,
            "7",
        ] {
            assert_eq!(
                parse(&format!(r#"{{"lights":[{ok},{bad}]}}"#)),
                None,
                "{bad}"
            );
        }
        assert_eq!(parse(r#"{"lights":{}}"#), None);
        assert_eq!(parse("nonsense"), None);
    }

    #[test]
    fn only_lights_within_their_distance_are_drawn() {
        let mut l = MapLights::default();
        l.set("jail", vec![light(0.0, 50.0), light(100.0, 50.0)]);
        assert_eq!(drawn(&mut l, [10.0, 0.0, 0.0]), vec![0.0]);
        assert_eq!(drawn(&mut l, [90.0, 0.0, 0.0]), vec![100.0]);
        assert_eq!(
            drawn(&mut l, [50.0, 0.0, 0.0]),
            vec![0.0, 100.0],
            "exactly at the distance counts"
        );
        assert!(
            drawn(&mut l, [500.0, 0.0, 0.0]).is_empty(),
            "walked away: none"
        );
        assert!(
            drawn(&mut l, [0.0, 0.0, 60.0]).is_empty(),
            "the height counts too"
        );
    }

    #[test]
    fn thousands_of_lights_draw_only_the_nearest_few() {
        let mut l = MapLights::default();
        let mut rows: Vec<MapLight> = (0..MAX_PER_RESOURCE)
            .map(|i| light(i as f32, 500.0))
            .collect();
        rows.reverse(); // not in order of distance
        assert_eq!(l.set("city", rows), 0);
        assert_eq!(l.len(), MAX_PER_RESOURCE);
        let got = drawn(&mut l, [1000.0, 0.0, 0.0]);
        assert_eq!(got.len(), MAX_DRAWN);
        // The nearest are drawn, nearest first; the others in reach stay dark.
        assert_eq!(got[0], 1000.0);
        assert!(
            got.windows(2)
                .all(|w| (w[0] - 1000.0).abs() <= (w[1] - 1000.0).abs())
        );
        assert!(got.iter().all(|x| (x - 1000.0).abs() <= 16.0));
        // Past the cap is the same however many are in reach.
        let mut two = MapLights::default();
        two.set("a", vec![light(0.0, 500.0); 100]);
        two.set("b", vec![light(1.0, 500.0); 100]);
        assert_eq!(drawn(&mut two, [0.0; 3]).len(), MAX_DRAWN);
        // Nothing in reach, nothing drawn.
        assert!(drawn(&mut l, [-10_000.0, 0.0, 0.0]).is_empty());
    }

    #[test]
    fn a_resource_keeps_at_most_its_limit_and_a_restart_replaces_its_lights() {
        let mut l = MapLights::default();
        assert_eq!(l.set("a", vec![light(0.0, 10.0); MAX_PER_RESOURCE + 5]), 5);
        assert_eq!(l.len(), MAX_PER_RESOURCE);
        l.set("b", vec![light(1.0, 10.0)]);
        assert_eq!(l.len(), MAX_PER_RESOURCE + 1);
        // Another resource's lights do not use up a's.
        assert_eq!(l.set("a", vec![light(2.0, 10.0)]), 0);
        assert_eq!(l.len(), 2);
        assert_eq!(l.set("a", vec![]), 0);
        assert_eq!(l.len(), 1);
    }

    #[test]
    fn stopping_gives_them_back() {
        let mut l = MapLights::default();
        l.set("a", vec![light(0.0, 50.0)]);
        l.set("b", vec![light(0.0, 50.0)]);
        assert_eq!(drawn(&mut l, [0.0; 3]).len(), 2);
        l.release("a");
        assert_eq!(drawn(&mut l, [0.0; 3]).len(), 1);
        l.release("nobody");
        l.release_all();
        assert_eq!((l.len(), drawn(&mut l, [0.0; 3]).len()), (0, 0));
    }

    #[test]
    fn a_frame_allocates_nothing_once_warm() {
        use crate::world_markers::tests::allocations;
        let mut l = MapLights::default();
        l.set("city", (0..2000).map(|i| light(i as f32, 500.0)).collect());
        let mut fake = Fake(Vec::with_capacity(MAX_DRAWN));
        draw(&mut l, [0.0; 3], &mut fake);
        let n = allocations(|| {
            for _ in 0..100 {
                fake.0.clear();
                draw(&mut l, [5.0, 0.0, 0.0], &mut fake);
            }
        });
        assert_eq!(n, 0);
    }
}
