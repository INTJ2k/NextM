//! Cars from a resource: `world_car.*` (cars the
//! server keeps in the world), `spawn_car` at an exact place without a
//! handoff, reading a shared car (`object`), `car_owner_changed`, and
//! `car_lock` for everyone.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use larp_net::proto::flags;
use larp_net::server::{ServerOptions, start};
use larp_net::{Client, Identity, PlayerState};

use super::*;

fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(15);
    while !ok() {
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A folder this test made, new, and so may remove.
struct Own(std::path::PathBuf);
impl Drop for Own {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn own(tag: &str) -> Own {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let path = std::env::temp_dir().join(format!("sixm-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    Own(path)
}

const SCRIPT: &str = r#"
    local function args(a) return json.decode(table.concat(a, " ")) end
    register_command("wc", function(_, a)
        local ok, car, why = pcall(world_car.create, args(a))
        print("wc", ok, car, why)
    end)
    register_command("wcget", function(_, a) print("wcget", json.encode(world_car.get(tonumber(a[1])))) end)
    register_command("wclist", function() print("wclist", #world_car.list(), #world_car.list(7)) end)
    register_command("wcrm", function(_, a) print("wcrm", world_car.remove(tonumber(a[1]))) end)
    register_command("edata", function(_, a) print("edata", json.encode(entity_data.get(tonumber(a[1])))) end)
    register_command("props", function(_, a) print("props", json.encode(car_props(tonumber(a[1])))) end)
    register_command("fuel", function(_, a) print("fuel", car_fuel(tonumber(a[1]))) end)
    register_command("fill", function(_, a) print("fill", car_set_fuel(tonumber(a[1]), 1)) end)
    register_command("obj", function(_, a) print("obj", json.encode(object(tonumber(a[1])))) end)
    register_command("lock", function(_, a) print("lock", car_lock(tonumber(a[1]), a[2] == "on")) end)
    register_command("locked", function(_, a) print("locked", car_locked(tonumber(a[1]))) end)
    register_command("plain", function(_, a)
        local id, x = tonumber(a[1]), tonumber(a[2])
        print("plain", spawn_car(id, "3d45", {at = {x, 0, 0}, heading = 90}))
    end)
    on("car_owner_changed", function(car, owner, previous) print("owner", car, owner, previous) end)
    on("car_fuel_empty", function(car, driver) print("fuel empty", car, driver) end)
"#;

struct Bench {
    _own: Own,
    _rt: tokio::runtime::Runtime,
    server: larp_net::server::Server,
    r: Resources,
    lines: Arc<Mutex<Vec<String>>>,
    /// Every line, never cleared.
    all: Arc<Mutex<Vec<String>>>,
}

impl Bench {
    fn new(tag: &str) -> Bench {
        Bench::with(tag, &[])
    }

    /// With more resources: each a name and its files.
    fn with(tag: &str, more: &[(&str, &[(&str, &str)])]) -> Bench {
        let own = own(tag);
        let dir = own.0.join("fleet");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
        std::fs::write(dir.join("server.luau"), SCRIPT).unwrap();
        for (name, files) in more {
            let dir = own.0.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            for (file, text) in *files {
                std::fs::write(dir.join(file), text).unwrap();
            }
        }
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let all = Arc::new(Mutex::new(Vec::<String>::new()));
        let (l, everything) = (lines.clone(), all.clone());
        let r = Resources::start(&server, own.0.clone(), Admins::default(), move |line| {
            everything.lock().unwrap().push(line.clone());
            l.lock().unwrap().push(line);
        });
        Bench { _own: own, _rt: rt, server, r, lines, all }
    }

    fn join(&self, name: &str, pos: [f32; 3]) -> (Client, u32) {
        let c = Client::connect(&self.server.addr.to_string(), name, Identity::generate().unwrap()).unwrap();
        until("joined", || c.view().id.is_some());
        let id = c.view().id.unwrap();
        c.send_state(PlayerState { seq: 1, pos, ..Default::default() });
        until("placed", || self.server.handle().player(id).is_some_and(|(_, p)| p == Some(pos)));
        (c, id)
    }

    fn say(&self, line: &str) -> String {
        self.lines.lock().unwrap().clear();
        self.r.console(line);
        self.lines.lock().unwrap().join("\n")
    }

    /// The JSON a command printed after `tag `.
    fn json(&self, line: &str, tag: &str) -> Json {
        let said = self.say(line);
        let text = said.split(&format!("{tag} ")).nth(1).unwrap_or_else(|| panic!("{said}"));
        serde_json::from_str(text.lines().next().unwrap()).unwrap_or_else(|e| panic!("{e}: {said}"))
    }

    fn heard(&self, what: &str) -> bool {
        self.all.lock().unwrap().iter().any(|l| l.contains(what))
    }
}

#[test]
fn a_resources_car_stays_in_the_world_with_its_plate_and_tank() {
    let b = Bench::new("worldcar");
    let (a, me) = b.join("keeper", [0., 0., 0.]);
    // Refused before anything is kept: each says why.
    for (args, why) in [
        (r#"{"x":1,"y":2,"z":3}"#, "model"),
        (r#"{"model":"3d45","y":2,"z":3}"#, "x"),
        (r#"{"model":"3d45","x":1,"y":2,"z":3,"props":{"plate":"NO-PLATE"}}"#, "plate"),
    ] {
        let said = b.say(&format!("wc {args}"));
        assert!(said.contains("wc false") && said.contains(why), "{args}: {said}");
    }
    assert!(b.server.handle().world_cars().is_empty());

    let said = b.say(r#"wc {"model":"3d45","x":10,"y":20,"z":1,"heading":90,"props":{"plate":"ab 1","fuel":0.4,"kit":"5","parts":[["fdb508cb","c3a1"]]}}"#);
    let car: u32 = said.split("wc true ").nth(1).and_then(|t| t.split_whitespace().next()).and_then(|t| t.parse().ok())
        .unwrap_or_else(|| panic!("{said}"));
    // The plate and tank are the car's at once, made or not.
    let data = b.json(&format!("edata {car}"), "edata");
    assert_eq!((data["plate"].as_str(), data["tank"].as_f64()), (Some("AB 1"), Some(0.4)), "{data}");
    // The keeper's game makes it, exactly there.
    until("made", || a.view().objects.get(&car).is_some_and(|o| o.owner == me));
    let o = b.json(&format!("obj {car}"), "obj");
    assert_eq!((o["heading"].as_f64(), o["world"].as_bool()), (Some(90.), Some(true)), "{o}");
    let w = b.json(&format!("wcget {car}"), "wcget");
    assert_eq!((w["x"].as_f64(), w["heading"].as_f64(), w["holder"].as_u64(), w["parked"].as_bool()), (Some(10.), Some(90.), Some(u64::from(me)), Some(false)), "{w}");
    assert_eq!(w["resource"], "fleet");
    assert!(b.say("wclist").contains("wclist 1 0"));

    // The keeper goes away: parked, and still a car with its data.
    a.send_state(PlayerState { seq: 2, pos: [5000., 0., 0.], ..Default::default() });
    until("parked", || !a.view().objects.contains_key(&car));
    let w = b.json(&format!("wcget {car}"), "wcget");
    assert_eq!((w["parked"].as_bool(), w.get("holder")), (Some(true), None), "{w}");
    std::thread::sleep(Duration::from_millis(300));
    let data = b.json(&format!("edata {car}"), "edata");
    assert_eq!(data["plate"].as_str(), Some("AB 1"), "kept while parked: {data}");
    let p = b.json(&format!("props {car}"), "props");
    assert_eq!((p["model"].as_str(), p["plate"].as_str(), p["kit"].as_str()), (Some("0000000000003d45"), Some("AB 1"), Some("5")), "{p}");
    // Locked while parked: still locked when made again.
    assert!(b.say(&format!("lock {car} on")).contains("lock true"));
    a.send_state(PlayerState { seq: 3, pos: [12., 20., 1.], ..Default::default() });
    until("made again", || a.view().objects.contains_key(&car));
    assert!(b.say(&format!("locked {car}")).contains("locked true"));
    assert!(b.server.handle().car_locked(car), "the server holds a parked car's lock too");

    // Taken away by its resource: gone for good.
    assert!(b.say(&format!("wcrm {car}")).contains("wcrm true"));
    until("gone", || !a.view().objects.contains_key(&car));
    assert!(b.say(&format!("wcget {car}")).contains("wcget null"));

    // Creating directly with `looks` (without `props`) also stores kit + parts cleanly.
    let said = b.say(r#"wc {"model":"3d45","x":14,"y":20,"z":1,"looks":{"kit":"e94c8542","parts":[["fdb508cb","c3a1"]]}}"#);
    let looks_car: u32 = said.split("wc true ").nth(1).and_then(|t| t.split_whitespace().next()).and_then(|t| t.parse().ok())
        .unwrap_or_else(|| panic!("{said}"));
    let w = b.json(&format!("wcget {looks_car}"), "wcget");
    assert_eq!(w["kit"].as_str(), Some("e94c8542"), "{w}");
    assert_eq!(w["parts"], serde_json::json!([["fdb508cb", "c3a1"]]), "{w}");
    assert!(b.say(&format!("wcrm {looks_car}")).contains("wcrm true"));
    a.close();
}

#[test]
fn a_world_car_keeps_its_last_gauge_when_parked_with_the_driver_still_in_it() {
    let b = Bench::new("parkedfuel");
    let h = b.server.handle();
    let pos = [1., 0., 0.];
    let (a, _) = b.join("driver", pos);
    let said = b.say(r#"wc {"model":"3d45","x":1,"y":0,"z":0,"props":{"fuel":0.75}}"#);
    let car: u32 = said
        .split("wc true ")
        .nth(1)
        .and_then(|t| t.split_whitespace().next())
        .and_then(|t| t.parse().ok())
        .unwrap_or_else(|| panic!("{said}"));
    let drive = |c: &Client, fuel| {
        until("made", || c.view().objects.contains_key(&car));
        c.send_state(PlayerState {
            seq: 3,
            pos,
            health: 100,
            seat: -1,
            vehicle: 0x3d45,
            seat_parent: car,
            flags: flags::DRIVER | flags::IN_VEHICLE,
            fuel: Some(fuel),
            ..Default::default()
        });
        until("driving", || {
            h.object(car)
                .is_some_and(|o| o.riders > 0 && o.fuel == Some(fuel))
        });
    };
    drive(&a, 0.25);
    assert_eq!(b.json(&format!("edata {car}"), "edata")["tank"], 0.75);
    a.close();
    until("parked", || {
        h.object(car).is_none() && h.world_car(car).is_some()
    });
    until("last gauge saved", || {
        b.json(&format!("edata {car}"), "edata")["tank"] == 0.25
    });
    assert!(b.say(&format!("fuel {car}")).contains("fuel 0.25"));
    assert_eq!(b.json(&format!("props {car}"), "props")["fuel"], 0.25);

    // A new player gets the saved tank even before coming near the car.
    let (c, id) = b.join("next", [5000., 0., 0.]);
    until("tank sent", || {
        c.events().iter().any(|e| matches!(e, larp_net::Event::Script { name, args }
        if name == entity_data::EVENT && args[0] == "set" && args[1] == car && args[2] == "tank" && args[3] == 0.25))
    });
    c.send_state(PlayerState {
        seq: 2,
        pos,
        ..Default::default()
    });
    drive(&c, 0.);
    assert!(h.set_zone(id, 1));
    until("empty tank saved", || {
        b.json(&format!("edata {car}"), "edata")["tank"] == 0.
    });
    // Told once, whether a turn read the empty gauge before the car was
    // parked or only got it with the parking.
    let told = b.all.lock().unwrap().iter().filter(|l| l.contains(&format!("fuel empty {car} "))).count();
    assert_eq!(told, 1, "{:?}", b.all.lock().unwrap());

    // A later refuel wins over the gauge that preceded it, even across parking.
    let (d, _) = b.join("last", pos);
    drive(&d, 0.5);
    assert!(b.say(&format!("fill {car}")).contains("fill true"));
    d.close();
    until("parked again", || h.object(car).is_none());
    let (e, _) = b.join("return", pos);
    until("made again", || e.view().objects.contains_key(&car));
    assert!(b.say(&format!("fuel {car}")).contains("fuel 1"));
    assert_eq!(b.json(&format!("props {car}"), "props")["fuel"], 1.);
    assert!(b.say(&format!("wcrm {car}")).contains("wcrm true"));
    assert!(h.car_fuels().is_empty());
    e.close();
    c.close();
}

#[test]
fn a_plain_car_goes_where_asked_and_a_server_follows_its_cars() {
    let b = Bench::new("plaincar");
    let (a, me) = b.join("driver", [0., 0., 0.]);
    let (c, other) = b.join("rider", [3., 0., 0.]);
    // Exactly there, without a handoff, and two of them.
    let first: u32 = b.say(&format!("plain {me} 40")).split("plain ").nth(1).and_then(|t| t.trim().parse().ok()).unwrap();
    let second: u32 = b.say(&format!("plain {me} 50")).split("plain ").nth(1).and_then(|t| t.trim().parse().ok()).unwrap();
    until("both", || a.view().objects.contains_key(&first) && a.view().objects.contains_key(&second));
    let o = &a.view().objects[&first];
    assert_eq!((o.pos, o.heading, o.auto_place), ([40., 0., 0.], 90., false));

    // Who sits in it.
    c.send_state(PlayerState { seq: 2, pos: [40., 0., 0.], seat: 0, vehicle: 0x3d45, seat_parent: first,
        flags: flags::IN_VEHICLE, health: 100, ..Default::default() });
    until("seated", || b.json(&format!("obj {first}"), "obj")["occupants"] == serde_json::json!([{"player": other, "seat": 0}]));

    // Its owner leaves: the server hands it to the player there, and says so.
    // The server looks at the cars 5 times a second: it saw this one.
    std::thread::sleep(Duration::from_millis(500));
    assert!(!b.heard("owner "), "{:?}", b.all.lock().unwrap());
    a.close();
    until("told", || b.heard(&format!("owner {first} {other} {me}")));
    c.close();
}

#[test]
fn a_lock_is_the_servers_for_every_game() {
    let b = Bench::new("carlock");
    let (a, me) = b.join("owner", [0., 0., 0.]);
    let car: u32 = b.say(&format!("plain {me} 10")).split("plain ").nth(1).and_then(|t| t.trim().parse().ok()).unwrap();
    assert!(b.say(&format!("locked {car}")).contains("locked false"));
    assert!(b.say(&format!("lock {car} on")).contains("lock true"));
    assert!(b.say(&format!("locked {car}")).contains("locked true"));
    let data = b.json(&format!("edata {car}"), "edata");
    assert_eq!(data["locked"], true, "every game gets it as entity data: {data}");
    assert!(b.server.handle().car_locked(car), "and the server holds it: no take, no new driver");
    assert!(b.say(&format!("lock {car} off")).contains("lock true"));
    assert!(b.say(&format!("locked {car}")).contains("locked false"));
    assert!(!b.server.handle().car_locked(car));
    let said = b.say("lock 999999 on");
    assert!(said.contains("lock false") && said.contains("no such car"), "{said}");
    a.close();
}

/// Parking a world car and making it again is the same car: sixm's
/// `object_removed` says `parked` and `object_created` `unparked`, FiveM's
/// entityRemoved / entityCreated are not fired for it. Another resource's
/// `remove_object` (and so `DeleteEntity`) is refused, as `world_car.remove`.
#[test]
fn a_parked_world_car_is_not_a_deleted_one() {
    let watch = r#"
        on("object_created", function(o) print(`oc {o.id} {o.unparked}`) end)
        on("object_removed", function(id, kind, parked) print(`or {id} {kind} {parked}`) end)
        register_command("rmobj", function(_, a) print("rmobj", remove_object(tonumber(a[1]))) end)
    "#;
    let fx = r#"
        AddEventHandler('entityCreated', function(e) print('fx created ' .. NetworkGetNetworkIdFromEntity(e)) end)
        AddEventHandler('entityRemoved', function(e) print('fx removed ' .. (e - 0x40000000)) end)
    "#;
    let b = Bench::with("worldcar-events", &[
        ("watch", &[("resource.toml", "server_scripts = [\"server.luau\"]\n"), ("server.luau", watch)]),
        ("fxwatch", &[("fxmanifest.lua", "fx_version 'cerulean'\ngame 'gta5'\nserver_script 'server.lua'"), ("server.lua", fx)]),
    ]);
    let (a, _) = b.join("keeper", [0., 0., 0.]);
    // The first look only learns what is there.
    std::thread::sleep(Duration::from_millis(500));
    let said = b.say(r#"wc {"model":"3d45","x":10,"y":20,"z":1}"#);
    let car: u32 = said.split("wc true ").nth(1).and_then(|t| t.split_whitespace().next()).and_then(|t| t.parse().ok())
        .unwrap_or_else(|| panic!("{said}"));
    let count = |what: &str| b.all.lock().unwrap().iter().filter(|l| l.contains(what)).count();
    until("made, a new car", || b.heard(&format!("oc {car} nil")) && b.heard(&format!("fx created {car}")));

    // Not the watching resource's to take away.
    assert!(b.say(&format!("rmobj {car}")).contains("rmobj false"));
    assert!(b.server.handle().world_car(car).is_some_and(|w| w.holder.is_some()));

    // Parked: removed with `parked`, and no entityRemoved.
    a.send_state(PlayerState { seq: 2, pos: [5000., 0., 0.], ..Default::default() });
    until("parked", || b.heard(&format!("or {car} vehicle true")));
    // Made again: created with `unparked`, and no second entityCreated.
    a.send_state(PlayerState { seq: 3, pos: [12., 20., 1.], ..Default::default() });
    until("made again", || b.heard(&format!("oc {car} true")));
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!((count(&format!("fx created {car}")), count(&format!("fx removed {car}"))), (1, 0), "{:?}", b.all.lock().unwrap());

    // Parked again, then taken away for good while parked: removed once
    // more, not parked now, and entityRemoved.
    a.send_state(PlayerState { seq: 4, pos: [5000., 0., 0.], ..Default::default() });
    until("parked again", || count(&format!("or {car} vehicle true")) == 2);
    assert!(b.say(&format!("wcrm {car}")).contains("wcrm true"));
    until("gone for good", || b.heard(&format!("or {car} vehicle false")) && b.heard(&format!("fx removed {car}")));
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(count(&format!("fx removed {car}")), 1);
    a.close();
}

/// FiveM's `GetAllVehicles` from `vehicle_ids` is the list it made from every
/// object and world car before: the shared cars of every zone in id order,
/// no peds, then the parked world cars, each as an entity.
#[test]
fn get_all_vehicles_is_the_shared_cars_then_the_parked_world_cars() {
    let fx = r#"
        RegisterCommand('allcars', function()
            local out = {}
            for _, v in ipairs(GetAllVehicles()) do table.insert(out, tostring(v)) end
            print('allcars [' .. table.concat(out, ',') .. ']')
        end, true)
    "#;
    let b = Bench::with(
        "allcars",
        &[(
            "fxcars",
            &[
                (
                    "fxmanifest.lua",
                    "fx_version 'cerulean'\nserver_script 'server.lua'",
                ),
                ("server.lua", fx),
            ],
        )],
    );
    let h = b.server.handle();
    let (a, _) = b.join("keeper", [0., 0., 0.]);
    let (c, other) = b.join("elsewhere", [3., 0., 0.]);
    assert!(h.set_zone(other, 1));
    let count = |kind| h.objects().iter().filter(|o| o.kind == kind).count();
    a.spawn_object(larp_net::ObjectKind::Vehicle, 0x3d45, [1., 0., 0.], 0.);
    a.spawn_object(larp_net::ObjectKind::Ped, 0x1234, [2., 0., 0.], 0.);
    until("a car and a ped", || {
        count(larp_net::ObjectKind::Vehicle) == 1 && count(larp_net::ObjectKind::Ped) == 1
    });
    assert!(
        b.say(r#"wc {"model":"3d45","x":5000,"y":0,"z":0}"#)
            .contains("wc true")
    );
    assert!(
        b.say(r#"wc {"model":"3d45","x":1,"y":1,"z":0}"#)
            .contains("wc true")
    );
    c.spawn_object(larp_net::ObjectKind::Vehicle, 0x3d45, [3., 1., 0.], 0.);
    until("three cars made", || {
        count(larp_net::ObjectKind::Vehicle) == 3
    });
    let before: Vec<u32> = h
        .objects()
        .iter()
        .filter(|o| o.kind == larp_net::ObjectKind::Vehicle)
        .map(|o| o.id)
        .chain(
            h.world_cars()
                .iter()
                .filter(|w| w.holder.is_none())
                .map(|w| w.id),
        )
        .map(|id| 0x4000_0000 + id)
        .collect();
    assert_eq!(before.len(), 4, "{before:?}");
    assert_eq!(b.json("allcars", "allcars"), serde_json::json!(before));
    a.close();
    c.close();
}
