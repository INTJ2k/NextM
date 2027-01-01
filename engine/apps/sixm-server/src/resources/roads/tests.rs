use std::collections::BTreeSet;

use larp_net::server::{Server, ServerOptions, start};
use larp_net::{Client, Identity};

use super::super::{Admins, Resources, client_bundle, legacy_bundle};
use super::*;

fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !ok() {
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A made-up town: streets 120 m apart, `n` each way.
fn town(n: u32) -> String {
    let (mut nodes, mut edges) = (Vec::new(), Vec::new());
    for y in 0..n {
        for x in 0..n {
            nodes.push(format!("[{},{},{}]", x * 120, y * 120, 5));
            let at = y * n + x;
            let mut edge = |to: u32| edges.push(format!(r#"{{"a":{at},"b":{to},"lanes":[1,1],"speed":50,"width":7}}"#));
            if x + 1 < n { edge(at + 1); }
            if y + 1 < n { edge(at + n); }
        }
    }
    format!(r#"{{"version":1,"nodes":[{}],"edges":[{}]}}"#, nodes.join(","), edges.join(","))
}

struct Own(std::path::PathBuf);
impl Drop for Own {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A new folder with these files.
fn own(tag: &str, files: &[(&str, &str)]) -> Own {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let own = Own(std::env::temp_dir().join(format!("sixm-roads-{tag}-{}-{nanos}", std::process::id())));
    for (path, text) in files {
        let at = own.0.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    own
}

const MANIFEST: &str = "roads = \"maps/town.roads.json\"\nserver_scripts = [\"server.luau\"]\n";
const SCRIPT: &str = r#"
    register_command("traffic", function(_, a)
        print("traffic", pcall(roads.traffic, a[1] ~= "off" and json.decode(table.concat(a, " ")) or nil))
    end)
    register_command("way", function() print("way", roads.route({x = 0, y = 0}, {x = 240, y = 120}).distance, roads.nearest(60, 4).speed) end)
"#;

struct Bench { _own: Own, _rt: tokio::runtime::Runtime, server: Server, r: Resources, lines: Arc<Mutex<Vec<String>>> }

impl Bench {
    fn new(tag: &str, files: &[(&str, &str)]) -> Bench {
        let own = own(tag, files);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let lines = Arc::new(Mutex::new(Vec::new()));
        let l = lines.clone();
        let r = Resources::start(&server, own.0.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
        Bench { _own: own, _rt: rt, server, r, lines }
    }

    fn say(&self, line: &str) -> String {
        self.lines.lock().unwrap().clear();
        let answer = self.r.console(line);
        self.lines.lock().unwrap().join("\n") + "\n" + &answer
    }

    fn join(&self, name: &str, pos: [f32; 3]) -> (Client, u32) {
        let c = Client::connect(&self.server.addr.to_string(), name, Identity::generate().unwrap()).unwrap();
        until("joined", || c.view().id.is_some());
        let id = c.view().id.unwrap();
        c.send_state(PlayerState { seq: 1, pos, ..Default::default() });
        until("placed", || self.server.handle().player(id).is_some_and(|(_, p)| p == Some(pos)));
        (c, id)
    }
}

fn cars(c: &Client) -> BTreeSet<u32> {
    c.view().objects.values().filter(|o| o.tag == road_cars::TAG).map(|o| o.id).collect()
}

#[test]
fn traffic_runs_only_when_asked_and_every_player_has_the_same_cars() {
    let b = Bench::new("run", &[("city/resource.toml", MANIFEST), ("city/server.luau", SCRIPT), ("city/maps/town.roads.json", &town(6))]);
    let (a, _) = b.join("A", [300.0, 300.0, 5.0]);
    let (c, _) = b.join("C", [330.0, 300.0, 5.0]);
    assert!(b.say("way").contains("way 360 50"), "{:?}", b.lines);
    std::thread::sleep(Duration::from_millis(500));
    assert!(cars(&a).is_empty(), "not asked for");
    assert!(b.say(r#"traffic {"density": 1}"#).contains("traffic true"));
    until("cars", || cars(&a).len() >= 10);
    assert!(cars(&a).len() <= 40, "no more than street_drivers");
    until("the same", || cars(&a) == cars(&c));
    // They drive, at the wheel of a listed car, and both players are told the same places.
    let id = *cars(&a).first().unwrap();
    let places = |c: &Client| c.view().object_states.iter().filter(|(id, _)| cars(c).contains(id)).map(|(id, s)| (*id, s.0.pos)).collect::<BTreeMap<_, _>>();
    until("where they are", || places(&a).len() >= 8 && places(&a).contains_key(&id));
    let before = places(&a);
    until("they move", || {
        let v = a.view();
        before.iter().filter(|(id, p)| v.object_states.get(id).is_some_and(|s| dist2(s.0.pos, **p) > 10.0)).count() >= 5
    });
    let s = a.view().object_states[&id].0;
    assert_eq!((s.seat, s.flags & flags::DRIVER), (-1, flags::DRIVER));
    assert!(listed(CARS, |_, _| true).any(|m| m == s.vehicle) && listed(PEDS, |_, _| true).any(|m| m == s.model));
    let (one, two) = (a.view(), c.view());
    for (id, (s, _)) in one.object_states.iter().filter(|(id, _)| cars(&a).contains(id)) {
        let Some((t, _)) = two.object_states.get(id) else { continue };
        if s.time == t.time { assert_eq!((s.pos, s.heading, s.vehicle), (t.pos, t.heading, t.vehicle)); }
        assert!(dist2(s.pos, t.pos) < 12.0, "{:?} and {:?}", s.pos, t.pos);
    }
    // Asked again with less: the old cars go, fewer come. Then none.
    assert!(b.say(r#"traffic {"density": 1, "most": 3, "cars": ["futo", {"model": "4c4015feb328af2c", "length": 4.2}]}"#).contains("traffic true"));
    until("three", || cars(&a).len() == 3 && !cars(&a).contains(&id));
    until("both futos", || a.view().object_states.iter().filter(|(id, _)| cars(&a).contains(id)).all(|(_, s)| s.0.vehicle == 0x4c40_15fe_b328_af2c));
    assert!(b.say("traffic off").contains("traffic true"));
    until("none", || cars(&a).is_empty() && cars(&c).is_empty());
    // It ends with its resource.
    assert!(b.say(r#"traffic {"density": 1}"#).contains("traffic true"));
    until("cars again", || !cars(&a).is_empty());
    b.say("restart city");
    until("gone", || cars(&a).is_empty() && b.server.handle().road_car_count() == 0);
    a.close();
    c.close();
}

#[test]
fn bad_options_raise_and_start_nothing() {
    let b = Bench::new("bad", &[("city/resource.toml", MANIFEST), ("city/server.luau", SCRIPT), ("city/maps/town.roads.json", &town(3))]);
    for (options, why) in [
        ("{}", "density"), (r#"{"density": 2}"#, "density"), (r#"{"density": "1"}"#, "density"),
        (r#"{"density": 1, "speed": 3}"#, "no option"), (r#"{"density": 1, "most": 201}"#, "most"),
        (r#"{"density": 1, "zone": -1}"#, "zone"), (r#"{"density": 1, "cars": []}"#, "cars"),
        (r#"{"density": 1, "cars": ["no such car"]}"#, "no model"), (r#"{"density": 1, "cars": [{"model": "futo", "length": 40}]}"#, "length"),
        (r#"{"density": 1, "drivers": ["futo"]}"#, "no model"),
    ] {
        let said = b.say(&format!("traffic {options}"));
        assert!(said.contains("traffic false") && said.contains(why), "{options}: {said}");
    }
    assert_eq!(b.server.handle().road_car_count(), 0);
}

#[test]
fn one_resource_gives_the_roads_and_any_reads_them() {
    let other = r#"register_command("other", function() print("other", roads.nearest(60, 4) ~= nil, pcall(roads.traffic, {density = 1})) end)"#;
    let b = Bench::new("two", &[("city/resource.toml", MANIFEST), ("city/server.luau", SCRIPT), ("city/maps/town.roads.json", &town(3)),
        ("reader/resource.toml", "server_scripts = [\"server.luau\"]\n"), ("reader/server.luau", other),
        ("second/resource.toml", "autostart = false\nroads = \"maps/b.roads.json\"\n"), ("second/maps/b.roads.json", &town(2))]);
    let said = b.say("other");
    assert!(said.contains("other true false") && said.contains("only the resource with the roads"), "{said}");
    let said = b.say("start second");
    assert!(said.contains("city already gives"), "{said}");
    b.say("stop city");
    until("gone with it", || b.say("other").contains("other false"));
    let said = b.say("start second");
    assert!(!said.contains("already"), "{said}");
    until("the other's now", || b.say("other").contains("other true"));
}

#[test]
fn the_file_is_checked_and_goes_to_games_that_know_it() {
    let dir = own("load", &[("maps/town.roads.json", &town(3)), ("maps/bad.roads.json", r#"{"version":1,"nodes":[[0,0,0]],"edges":[]}"#), ("notes.txt", "x")]);
    let bundle = |text: &str| client_bundle("city", &dir.0, &toml::from_str::<Manifest>(text).unwrap(), None, &BTreeMap::new());
    let b = bundle("roads = \"maps/town.roads.json\"").unwrap();
    assert_eq!(Roads::parse(&b.files[ENTRY]).unwrap().edges().len(), 12);
    assert_eq!(b.files.len(), 1, "nothing a game from before roads reads");
    // Games from before large bundles are never sent it.
    let manifest: Manifest = toml::from_str("roads = \"maps/town.roads.json\"").unwrap();
    assert!(legacy_bundle(&b, &manifest, false).unwrap().files.is_empty());
    for (text, why) in [
        ("roads = \"maps/bad.roads.json\"", "no edges"),
        ("roads = \"maps/none.roads.json\"", "maps/none.roads.json"),
        ("roads = \"town.json\"", "expected maps/"),
        ("roads = \"maps/../notes.txt\"", "expected maps/"),
        ("roads = \"maps/town.roads.json\"\nfiles = [\"notes.txt\"]", "cannot also declare files"),
        ("roads = \"maps/town.roads.json\"\nclient_scripts = [\"maps/town.roads.json\"]", "declared elsewhere"),
        ("client_scripts = [\"a.luau\"]\nfiles = [\".sixm-roads-v1\"]", "reserved"),
    ] {
        let said = bundle(text).map(|_| ()).unwrap_err();
        assert!(said.contains(why), "{text}: {said}");
    }
}

/// `cargo test --release -p sixm-server --bin sixm-server roads -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn two_hundred_cars_sent_measured() {
    let b = Bench::new("measure", &[("none/resource.toml", "")]);
    let h = b.server.handle();
    let players: Vec<_> = (0..8).map(|i| b.join(&format!("P{i}"), [(i % 4) as f32 * 600.0 + 200.0, (i / 4) as f32 * 900.0 + 300.0, 5.0])).collect();
    let roads = Roads::parse(&town(22)).unwrap();
    let mut fleet = Fleet::new(&roads, Plan {
        options: Options { density: 1.0, most: 200, seed: 1, lengths: vec![CAR_LENGTH] }, zone: 0, cars: vec![1], drivers: vec![2],
    });
    let mine = Arc::new(());
    assert!(h.keep_road_cars(&mine, 0));
    let mut each = Vec::new();
    for tick in 0..60 * 20 {
        if tick % 40 == 0 {
            for (i, (c, _)) in players.iter().enumerate() {
                c.send_state(PlayerState { seq: tick + 2, pos: [(i % 4) as f32 * 600.0 + 200.0, (i / 4) as f32 * 900.0 + 300.0, 5.0], ..Default::default() });
            }
        }
        let t = Instant::now();
        fleet.step(&h, &mine);
        each.push(t.elapsed().as_secs_f64() * 1e3);
        std::thread::sleep(Duration::from_millis(50).saturating_sub(t.elapsed()));
    }
    let mut last = each.split_off(each.len() / 2);
    last.sort_by(f64::total_cmp);
    let mean = last.iter().sum::<f64>() / last.len() as f64;
    println!("{} cars to {} players: driving and sending {mean:.3} ms a step on average, {:.3} ms at the 99th, {:.3} at worst: {:.2} % of one core",
        fleet.traffic.len(), players.len(), last[last.len() * 99 / 100], last[last.len() - 1], mean * 2.0);
}
