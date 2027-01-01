//! `car_fuel` and `car_set_fuel`: a shared car's tank, kept by the server
//! across drivers and filled by a script for every game.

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
    register_command("make", function(_, a)
        print("made", spawn_car(tonumber(a[1]), "3d45", {handoff = true}))
    end)
    register_command("tank", function(_, a)
        print("tank", entity_data.get(tonumber(a[1]), "tank"))
    end)
    register_command("fuel", function(_, a)
        print("fuel", car_fuel(tonumber(a[1])))
    end)
    register_command("drop", function(_, a)
        entity_data.set(tonumber(a[1]), a[2], nil)
    end)
    register_command("pad", function(_, a)
        local car, i, n = tonumber(a[1]), 0, 0
        for _ in entity_data.get(car) do n += 1 end
        while n < tonumber(a[2]) do
            i += 1
            if entity_data.get(car, `pad{i}`) == nil then
                entity_data.set(car, `pad{i}`, i)
                n += 1
            end
        end
        n = 0
        for _ in entity_data.get(car) do n += 1 end
        print("keys", n)
    end)
    register_command("refuel", function(_, a)
        print("refuel", pcall(car_set_fuel, tonumber(a[1]), tonumber(a[2])))
        print("at", entity_data.get(tonumber(a[1]), "tank_at"))
    end)
"#;

#[test]
fn a_cars_tank_follows_its_drivers_and_a_server_refuel_stays() {
    let own = own("carfuel");
    let dir = own.0.join("station");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(dir.join("server.luau"), SCRIPT).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, own.0.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let a = Client::connect(&server.addr.to_string(), "driver", Identity::generate().unwrap()).unwrap();
    until("joined", || a.view().id.is_some());
    let me = a.view().id.unwrap();
    a.send_state(PlayerState { seq: 1, pos: [1., 0., 0.], ..Default::default() });
    let say = |line: &str| {
        lines.lock().unwrap().clear();
        r.console(line);
        lines.lock().unwrap().join("\n")
    };

    let mut car = None;
    until("a car", || {
        let said = say(&format!("make {me}"));
        car = said.split("made ").nth(1).and_then(|t| t.trim().parse::<u32>().ok());
        if car.is_none() { std::thread::sleep(Duration::from_millis(300)); }
        car.is_some()
    });
    let car = car.unwrap();
    until("the owner has the car", || a.view().objects.contains_key(&car));
    assert!(say(&format!("fuel {car}")).contains("fuel nil"), "nobody drove it, no script filled it");
    assert!(say(&format!("tank {car}")).contains("tank nil"));

    // While driven, the driver's gauge.
    let driving = PlayerState {
        seq: 2, health: 100, seat: -1, vehicle: 0x3d45, seat_parent: car, pos: [1., 0., 0.],
        flags: flags::DRIVER | flags::IN_VEHICLE, fuel: Some(0.75), ..Default::default()
    };
    a.send_state(driving);
    until("the driver's reading", || server.handle().object(car).and_then(|o| o.fuel) == Some(0.75));
    until("car_fuel reads the gauge", || say(&format!("fuel {car}")).contains("fuel 0.75"));
    // Out of it: a car that had no tank keeps the last driver's.
    a.send_state(PlayerState { seq: 3, seat: larp_net::proto::NO_SEAT, vehicle: 0, seat_parent: 0, flags: 0, fuel: None, ..driving });
    until("the tank follows its last driver", || say(&format!("tank {car}")).contains("tank 0.75"));

    // A server refuel of the empty car stays: the old reading is not put back.
    let said = say(&format!("refuel {car} 1"));
    assert!(said.contains("refuel true true") && said.contains("at 1"), "{said}");
    std::thread::sleep(Duration::from_millis(300));
    a.send_state(PlayerState { seq: 4, seat: larp_net::proto::NO_SEAT, vehicle: 0, seat_parent: 0, flags: 0, fuel: None, ..driving });
    std::thread::sleep(Duration::from_millis(300));
    assert!(say(&format!("tank {car}")).contains("tank 1"), "refuelled");
    assert!(say(&format!("fuel {car}")).contains("fuel 1"));
    // The same share again counts again, so a driver's game fills again.
    assert!(say(&format!("refuel {car} 1")).contains("at 2"));
    let said = say(&format!("refuel {car} 2"));
    assert!(said.contains("refuel false") && said.contains("a share from 0 to 1"), "{said}");
    assert!(say("refuel 999999 0.5").contains("no such car"));

    // A refuel while someone still sits in the car stays too: the gauge
    // they read before it is not put back when the last one gets out.
    a.send_state(PlayerState { seq: 7, fuel: Some(0.3), ..driving });
    until("the seated reading", || server.handle().object(car).and_then(|o| o.fuel) == Some(0.3));
    until("seated", || server.handle().object(car).is_some_and(|o| o.riders > 0));
    assert!(say(&format!("refuel {car} 0.8")).contains("refuel true true"));
    a.send_state(PlayerState { seq: 8, seat: larp_net::proto::NO_SEAT, vehicle: 0, seat_parent: 0, flags: 0, fuel: None, ..driving });
    until("out of it", || server.handle().object(car).is_some_and(|o| o.riders == 0));
    std::thread::sleep(Duration::from_millis(300));
    assert!(say(&format!("tank {car}")).contains("tank 0.8"), "the refuel stays");

    // A new reading after the refuel is followed again once the car is empty.
    a.send_state(PlayerState { seq: 9, fuel: Some(0.5), ..driving });
    until("the new reading", || server.handle().object(car).and_then(|o| o.fuel) == Some(0.5));
    a.send_state(PlayerState { seq: 10, seat: larp_net::proto::NO_SEAT, vehicle: 0, seat_parent: 0, flags: 0, fuel: None, ..driving });
    until("the tank follows again", || say(&format!("tank {car}")).contains("tank 0.5"));

    // A car that can hold no more keys: a refuel changes nothing and says so,
    // never a tank without its stamp (which no driver's game would see).
    say(&format!("drop {car} tank"));
    assert!(say(&format!("pad {car} 64")).contains("keys 64"));
    let said = say(&format!("refuel {car} 0.9"));
    assert!(said.contains("refuel true false") && said.contains("at most 64 keys") && said.contains("at 3"), "{said}");
    assert!(say(&format!("tank {car}")).contains("tank nil"), "nothing changed");
    // Neither key there: the stamp is refused first, and nothing is kept.
    say(&format!("drop {car} tank_at"));
    assert!(say(&format!("pad {car} 64")).contains("keys 64"));
    let said = say(&format!("refuel {car} 0.9"));
    assert!(said.contains("refuel true false") && said.contains("at nil"), "{said}");
    assert!(say(&format!("tank {car}")).contains("tank nil"));
    // Room again: both are kept.
    say(&format!("drop {car} pad64"));
    say(&format!("drop {car} pad63"));
    let said = say(&format!("refuel {car} 0.9"));
    assert!(said.contains("refuel true true") && said.contains("at 1"), "{said}");
    assert!(say(&format!("tank {car}")).contains("tank 0.9"));
    a.close();
}

/// A tank a hair above empty (nearer to it than a write needs) and a last
/// gauge at empty: the tank is written empty, as the gauge read it.
#[test]
fn a_last_gauge_at_empty_empties_a_nearly_empty_tank() {
    let own = own("fuelhair");
    let dir = own.0.join("station");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(dir.join("server.luau"), SCRIPT).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, own.0.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let a = Client::connect(&server.addr.to_string(), "driver", Identity::generate().unwrap()).unwrap();
    until("joined", || a.view().id.is_some());
    let me = a.view().id.unwrap();
    a.send_state(PlayerState { seq: 1, pos: [1., 0., 0.], ..Default::default() });
    let say = |line: &str| {
        lines.lock().unwrap().clear();
        r.console(line);
        lines.lock().unwrap().join("\n")
    };
    let mut car = None;
    until("a car", || {
        let said = say(&format!("make {me}"));
        car = said.split("made ").nth(1).and_then(|t| t.trim().parse::<u32>().ok());
        if car.is_none() { std::thread::sleep(Duration::from_millis(300)); }
        car.is_some()
    });
    let car = car.unwrap();
    until("the owner has the car", || a.view().objects.contains_key(&car));
    assert!(say(&format!("refuel {car} 0.004")).contains("refuel true true"));
    assert!(say(&format!("tank {car}")).contains("tank 0.004"));
    let driving = PlayerState {
        seq: 2, health: 100, seat: -1, vehicle: 0x3d45, seat_parent: car, pos: [1., 0., 0.],
        flags: flags::DRIVER | flags::IN_VEHICLE, fuel: Some(0.0), ..Default::default()
    };
    a.send_state(driving);
    until("the empty reading", || server.handle().object(car).and_then(|o| o.fuel) == Some(0.0));
    a.send_state(PlayerState { seq: 3, seat: larp_net::proto::NO_SEAT, vehicle: 0, seat_parent: 0, flags: 0, fuel: None, ..driving });
    until("the tank reads empty", || say(&format!("tank {car}")).lines().any(|l| l.ends_with("tank 0")));
    a.close();
}

/// `car_fuel_empty(car, driver)`: told once when a driver's gauge runs a
/// shared car's tank empty, and again only after it had fuel.
#[test]
fn a_tank_running_empty_is_told_to_the_scripts() {
    let own = own("fuelempty");
    let dir = own.0.join("pump");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(dir.join("server.luau"), r#"
        register_command("plain", function(_, a)
            print("plain", spawn_car(tonumber(a[1]), "3d45", {}))
        end)
        on("car_fuel_empty", function(car, driver) print("fuel empty", car, driver) end)
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, own.0.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let a = Client::connect(&server.addr.to_string(), "driver", Identity::generate().unwrap()).unwrap();
    until("joined", || a.view().id.is_some());
    let me = a.view().id.unwrap();
    a.send_state(PlayerState { seq: 1, pos: [1., 0., 0.], ..Default::default() });
    let mut car = None;
    until("a car", || {
        r.console(&format!("plain {me}"));
        std::thread::sleep(Duration::from_millis(100));
        car = lines.lock().unwrap().iter().find_map(|l| l.split("plain ").nth(1).and_then(|t| t.trim().parse::<u32>().ok()));
        car.is_some()
    });
    let car = car.unwrap();
    until("the owner has the car", || a.view().objects.contains_key(&car));
    let told = || lines.lock().unwrap().iter().filter(|l| l.contains("fuel empty")).cloned().collect::<Vec<_>>();
    let driving = |seq, fuel| PlayerState {
        seq, health: 100, seat: -1, vehicle: 0x3d45, seat_parent: car, pos: [1., 0., 0.],
        flags: flags::DRIVER | flags::IN_VEHICLE, fuel: Some(fuel), ..Default::default()
    };
    a.send_state(driving(2, 0.5));
    until("the reading", || server.handle().object(car).and_then(|o| o.fuel) == Some(0.5));
    a.send_state(driving(3, 0.0));
    until("told", || !told().is_empty());
    assert!(told()[0].contains(&format!("fuel empty {car} {me}")), "{:?}", told());
    // Still empty: not told again. Filled and empty again: told again.
    a.send_state(driving(4, 0.0));
    std::thread::sleep(Duration::from_millis(400));
    a.send_state(driving(5, 0.4));
    until("filled", || server.handle().object(car).and_then(|o| o.fuel) == Some(0.4));
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(told().len(), 1, "once while empty");
    a.send_state(driving(6, 0.0));
    until("told again", || told().len() == 2);
    a.close();
}
