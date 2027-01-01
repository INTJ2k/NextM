//! `world = "maps/<name>.world.json"`: the map this server runs on instead of the game's own
//! ([`sixm_script::world_file`]). Public, as map files are. One resource at a time gives it.

use super::{Manifest, Vm};
use sixm_script::world_file::{self, World};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// The world that runs now, for `world.map()` in every resource.
pub(super) type Now = Arc<Mutex<Option<Arc<World>>>>;

/// The bundle entry of `m`'s world file: read, checked and written again, so a game gets exactly
/// what was checked. Nothing for a resource without one.
pub(super) fn load(dir: &Path, m: &Manifest) -> Result<Option<(String, String)>, String> {
    let Some(p) = &m.world else { return Ok(None) };
    // As with maps: adding a world to a server-only resource must not publish its other files.
    if m.client_scripts.is_empty() && m.ui_page.is_none() && !m.files.is_empty() {
        return Err("a world-only client bundle cannot also declare files".into());
    }
    if !world_file::path_ok(p) {
        return Err(format!(
            "expected world = \"maps/<name>.world.json\", got {p:?}"
        ));
    }
    if m.files
        .iter()
        .chain(&m.server_scripts)
        .chain(&m.client_scripts)
        .chain(&m.ui_page)
        .chain(&m.maps)
        .chain(&m.models)
        .any(|s| s.replace('\\', "/").eq_ignore_ascii_case(p))
    {
        return Err(format!("{p}: already declared elsewhere"));
    }
    let bytes = super::bounded_file(
        dir,
        p,
        world_file::MAX_BYTES,
        "a world file is at most 64 KiB",
    )
    .map_err(|e| format!("{p}: {e}"))?;
    let text = String::from_utf8(bytes).map_err(|e| format!("{p}: {e}"))?;
    let world = world_file::read(&text).map_err(|e| format!("{p}: {e}"))?;
    if let Some(w) = &world.weather
        && !crate::weather::names().any(|n| n == w)
    {
        return Err(format!(
            "{p}: weather: no weather {w:?}: {}",
            crate::weather::names().collect::<Vec<_>>().join(" ")
        ));
    }
    Ok(Some((world_file::INDEX.into(), world_file::write(&world))))
}

/// The world `files` (resource `name`'s) give. Refused while another of `running` (the resources
/// that give one now) does.
pub(super) fn of<'a>(
    files: &BTreeMap<String, String>,
    name: &str,
    running: impl Iterator<Item = &'a str>,
) -> Result<Option<Arc<World>>, String> {
    let Some(world) = world_file::of_bundle(files) else {
        return Ok(None);
    };
    let mut others = running.filter(|n| *n != name);
    if let Some(other) = others.next() {
        return Err(format!(
            "{other} already gives this server's world, and a server runs on one: stop {other} first"
        ));
    }
    world.map(|w| Some(Arc::new(w)))
}

/// `world.map()`: the world file that runs now, whichever resource gives it; nil when none does.
pub(super) fn bind(vm: &Vm, now: Now) -> Result<(), String> {
    vm.function("world", "map", move |lua, ()| {
        let world = now.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match world {
            Some(w) => sixm_script::to_lua(lua, &w.to_table()),
            None => Ok(mlua::Value::Nil),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORLD: &str = r#"{"version":1,"name":"Harbor","bounds":[[-100,-50,-10],[100,50,80]],
        "spawns":[{"pos":[1,2,3],"heading":90}],"weather":"rain"}"#;

    const BESIDE: &str = r#"{"version":1,"name":"Island","bounds":[[-100,-50,-10],[100,50,80]],
        "spawns":[{"pos":[1,2,3],"heading":90}],"stock_world":"beside","landings":[{"pos":[400,0,5],"heading":0}]}"#;

    #[test]
    fn a_map_beside_the_games_own_goes_out_with_its_landings_or_not_at_all() {
        let d = dir("beside", BESIDE);
        let (_, text) = load(&d.0, &manifest(PLAIN)).unwrap().unwrap();
        assert_eq!(world_file::read(&text).unwrap().landings[0].pos, [400.0, 0.0, 5.0]);
        for bad in ["[40000,0,5]", "[1e999,0,5]", "[90,0,5]", "[400,0,9999]"] {
            let d = dir("landing", &BESIDE.replace("[400,0,5]", bad));
            assert!(load(&d.0, &manifest(PLAIN)).is_err(), "{bad}");
        }
    }

    struct Dir(std::path::PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn dir(tag: &str, world: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("sixm-world-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("maps")).unwrap();
        std::fs::write(d.join("maps/harbor.world.json"), world).unwrap();
        Dir(d)
    }

    fn manifest(text: &str) -> Manifest {
        toml::from_str(text).unwrap()
    }

    const PLAIN: &str = "world = \"maps/harbor.world.json\"";

    #[test]
    fn a_world_file_goes_out_checked_and_refused_ones_say_why() {
        let d = dir("load", WORLD);
        let (at, text) = load(&d.0, &manifest(PLAIN)).unwrap().unwrap();
        assert_eq!(at, world_file::INDEX);
        assert_eq!(world_file::read(&text), world_file::read(WORLD));
        assert_eq!(load(&d.0, &manifest("")), Ok(None));
        for (m, why) in [
            ("world = \"harbor.world.json\"", "expected world"),
            (
                "world = \"maps/../maps/harbor.world.json\"",
                "expected world",
            ),
            ("world = \"maps/none.world.json\"", "none.world.json"),
            (
                "world = \"maps/harbor.world.json\"\nfiles = [\"secret.txt\"]",
                "cannot also declare files",
            ),
            (
                "world = \"maps/harbor.world.json\"\nclient_scripts = [\"c.luau\"]\nfiles = [\"MAPS/harbor.world.json\"]",
                "already declared",
            ),
        ] {
            let e = load(&d.0, &manifest(m)).unwrap_err();
            assert!(e.contains(why), "{m}: {e}");
        }
        let odd = dir("weather", &WORLD.replace("rain", "frogs"));
        assert!(
            load(&odd.0, &manifest(PLAIN))
                .unwrap_err()
                .contains("frogs")
        );
        let big = dir(
            "big",
            &format!("{WORLD}{}", " ".repeat(world_file::MAX_BYTES)),
        );
        assert!(
            load(&big.0, &manifest(PLAIN))
                .unwrap_err()
                .contains("64 KiB")
        );
    }

    #[test]
    fn one_resource_at_a_time_gives_the_world() {
        let files = BTreeMap::from([(world_file::INDEX.to_owned(), WORLD.to_owned())]);
        assert!(of(&files, "harbor", [].into_iter()).unwrap().is_some());
        // Restarting itself.
        assert!(
            of(&files, "harbor", ["harbor"].into_iter())
                .unwrap()
                .is_some()
        );
        let e = of(&files, "harbor", ["hills"].into_iter()).unwrap_err();
        assert!(e.contains("hills already gives"), "{e}");
        assert!(
            of(&BTreeMap::new(), "chat", ["hills"].into_iter())
                .unwrap()
                .is_none()
        );
    }

    /// On a running server: every game gets the checked file, any resource reads it, and a second
    /// world is refused by name until the first stops.
    #[test]
    fn a_server_runs_on_one_world_and_says_so() {
        use larp_net::{
            Client, Identity,
            server::{ServerOptions, start},
        };
        use std::time::{Duration, Instant};
        let root = Dir(std::env::temp_dir().join(format!("sixm-worlds-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&root.0);
        for (name, autostart) in [("harbor", true), ("hills", false)] {
            let d = root.0.join(name);
            std::fs::create_dir_all(d.join("maps")).unwrap();
            std::fs::write(
                d.join("resource.toml"),
                format!("world = \"maps/{name}.world.json\"\nautostart = {autostart}\n"),
            )
            .unwrap();
            std::fs::write(
                d.join(format!("maps/{name}.world.json")),
                WORLD.replace("Harbor", name),
            )
            .unwrap();
        }
        let reader = root.0.join("reader");
        std::fs::create_dir_all(&reader).unwrap();
        std::fs::write(
            reader.join("resource.toml"),
            "server_scripts = [\"server.luau\"]\n",
        )
        .unwrap();
        std::fs::write(reader.join("server.luau"), r#"
            register_command("which", function()
                local w = world.map()
                print("runs on", w and w.name, w and #w.spawns, w and w.high.z, w and w.weather, world.get().weather)
            end, {restricted = true})
        "#).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            max_players: 4,
            ..Default::default()
        };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let l = lines.clone();
        let r = super::super::Resources::start(
            &server,
            root.0.clone(),
            Default::default(),
            move |line| l.lock().unwrap().push(line),
        );
        let runs = |want: &str| {
            let end = Instant::now() + Duration::from_secs(10);
            loop {
                r.console("which");
                if lines.lock().unwrap().iter().any(|l| l.contains(want)) {
                    return;
                }
                assert!(
                    Instant::now() < end,
                    "never {want:?}: {:?}",
                    lines.lock().unwrap()
                );
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        runs("runs on harbor 1 80 rain rain");
        let c = Client::connect(
            &server.addr.to_string(),
            "alice",
            Identity::generate().unwrap(),
        )
        .unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        let mut got = None;
        while got.is_none() {
            assert!(Instant::now() < end, "no bundle");
            for e in c.events() {
                match e {
                    larp_net::Event::Resources(list) => {
                        assert!(!list.iter().any(|r| r.name == "reader" || r.name == "hills"));
                        c.fetch("harbor");
                    }
                    larp_net::Event::Bundle(b) if b.name == "harbor" => got = Some(b),
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            world_file::of_bundle(&got.unwrap().files)
                .unwrap()
                .unwrap()
                .name,
            "harbor"
        );
        let refused = r.console("start hills");
        assert!(
            refused.contains("hills not started") && refused.contains("harbor already gives"),
            "{refused}"
        );
        assert!(r.console("restart harbor").contains("harbor"));
        runs("runs on harbor");
        r.console("stop harbor");
        runs("runs on nil");
        assert!(r.console("start hills").contains("started"));
        runs("runs on hills");
    }

    /// The shipped `save` resource on a server with a map: positions are kept apart by map, only
    /// one inside its bounds is given back, and the game's own map keeps the record it had.
    #[test]
    fn saved_positions_are_kept_apart_by_map() {
        use larp_net::{
            Client, Event, Identity,
            proto::PlayerState,
            server::{ServerOptions, start},
        };
        use std::time::{Duration, Instant};
        let root = Dir(std::env::temp_dir().join(format!("sixm-saved-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&root.0);
        let resources = root.0.join("resources");
        for d in ["harbor/maps", "save"] {
            std::fs::create_dir_all(resources.join(d)).unwrap();
        }
        std::fs::write(
            resources.join("harbor/resource.toml"),
            "world = \"maps/harbor.world.json\"\n",
        )
        .unwrap();
        std::fs::write(resources.join("harbor/maps/harbor.world.json"), WORLD).unwrap();
        for (path, text) in crate::config::bundled_files() {
            if path.starts_with("save/") {
                std::fs::write(resources.join(path), text).unwrap();
            }
        }
        let key = root.0.join("player.key");
        let owner = Identity::load_or_create(&key).unwrap().public_hex();
        let old = serde_json::json!({(owner): {"x": 500, "y": 22, "z": 6, "ped": "abc"}});
        std::fs::write(resources.join("save/store.json"), old.to_string()).unwrap();

        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            max_players: 4,
            ..Default::default()
        };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let r = super::super::Resources::start(&server, resources, Default::default(), |_| {});
        let until = |what: &str, f: &dyn Fn() -> bool| {
            let end = Instant::now() + Duration::from_secs(15);
            while !f() {
                assert!(Instant::now() < end, "never: {what}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        until("started", &|| {
            r.console("resources").contains("harbor") && r.console("resources").contains("save")
        });
        // One stay: what the server gives back, then `walk` in turn, saved as they leave each.
        let stay = |walk: &[[f32; 3]]| {
            let c = Client::connect(
                &server.addr.to_string(),
                "alice",
                Identity::load_or_create(&key).unwrap(),
            )
            .unwrap();
            until("joined", &|| c.view().id.is_some());
            let id = c.view().id.unwrap();
            let end = Instant::now() + Duration::from_secs(15);
            let mut given = None;
            let mut asked = None::<Instant>;
            while given.is_none() {
                assert!(Instant::now() < end, "no answer from save");
                if asked.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
                    c.emit("save:hello", vec![]);
                    asked = Some(Instant::now());
                }
                for e in c.events() {
                    if let Event::Script { name, args, .. } = e
                        && name == "save:restore"
                    {
                        given = Some(args[0].clone());
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            for (i, pos) in walk.iter().enumerate() {
                c.send_state(PlayerState {
                    seq: i as u32 + 1,
                    pos: *pos,
                    ..PlayerState::default()
                });
                until("there", &|| {
                    server
                        .handle()
                        .player(id)
                        .and_then(|p| p.1)
                        .is_some_and(|p| (p[0] - pos[0]).abs() < 0.1)
                });
                c.emit(
                    "save:look",
                    vec![serde_json::json!({"ped": "abc", "preset": false, "outfit": false})],
                );
                // `save` writes every 5 s.
                std::thread::sleep(Duration::from_millis(5600));
            }
            c.close();
            until("left", &|| server.players().is_empty());
            given.unwrap()
        };
        // The record of the game's own map is no place on this one: a spawn. The look comes along.
        let first = stay(&[[10.0, 20.0, 5.0], [300.0, 0.0, 5.0]]);
        assert!(first.get("x").is_none(), "{first}");
        assert_eq!(first["ped"], "abc");
        // Where they were on the map, not where they were off it.
        let back = stay(&[]);
        assert_eq!(back["x"].as_f64(), Some(10.0), "{back}");
        // The map is taken away: the record from before it is as it was, and is kept up again.
        r.console("stop harbor");
        let stock = stay(&[[10.0, 20.0, 5.0], [700.0, 0.0, 5.0]]);
        assert_eq!(stock["x"].as_f64(), Some(500.0), "{stock}");
        // And it comes back: so does their place on it.
        assert!(r.console("start harbor").contains("started"));
        assert_eq!(stay(&[])["x"].as_f64(), Some(10.0));
        r.console("stop harbor");
        assert_eq!(stay(&[])["x"].as_f64(), Some(700.0));
        // The same map beside the game's own world: one place for both, where they were last.
        std::fs::write(root.0.join("resources/harbor/maps/harbor.world.json"), BESIDE).unwrap();
        assert!(r.console("start harbor").contains("started"));
        assert_eq!(stay(&[[10.0, 20.0, 5.0]])["x"].as_f64(), Some(700.0));
        assert_eq!(stay(&[[250.0, 0.0, 15.0]])["x"].as_f64(), Some(10.0));
        // On the bridge, then back in the game's own world.
        assert_eq!(stay(&[[900.0, 0.0, 5.0]])["x"].as_f64(), Some(250.0));
        assert_eq!(stay(&[[10.0, 20.0, 5.0]])["x"].as_f64(), Some(900.0));
        // Without the map there is nothing under its places: the last one off it.
        r.console("stop harbor");
        assert_eq!(stay(&[])["x"].as_f64(), Some(900.0));
        drop((r, server));
    }
}
