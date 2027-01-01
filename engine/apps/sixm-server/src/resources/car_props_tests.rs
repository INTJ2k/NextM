//! `car_props` and `spawn_car` with `props`: a garage's round trip. What a
//! script saves of a shared car is what it makes again, for every game.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use larp_net::proto::{VehicleLooks, flags};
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
        local props = json.decode(table.concat(a, " ", 2))
        local ok, car = pcall(spawn_car, tonumber(a[1]), "3d45", {handoff = true, props = props})
        print("made", ok, car)
    end)
    register_command("bare", function(_, a)
        print("bare", pcall(spawn_car, tonumber(a[1]), "3d45", {props = {plate = "A"}}))
    end)
    register_command("tank", function(_, a)
        print("tank", entity_data.get(tonumber(a[1]), "tank"))
    end)
    register_command("props", function(_, a)
        print("props", json.encode(car_props(tonumber(a[1]))))
    end)
"#;

#[test]
fn a_saved_car_is_made_again_with_its_plate_tank_and_looks() {
    let own = own("carprops");
    let dir = own.0.join("garage");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(dir.join("server.luau"), SCRIPT).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, own.0.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let a = Client::connect(&server.addr.to_string(), "keeper", Identity::generate().unwrap()).unwrap();
    until("joined", || a.view().id.is_some());
    let me = a.view().id.unwrap();
    a.send_state(PlayerState { seq: 1, pos: [1., 0., 0.], ..Default::default() });
    let say = |line: &str| {
        lines.lock().unwrap().clear();
        r.console(line);
        lines.lock().unwrap().join("\n")
    };
    let props_of = |car: u32| -> Json {
        let said = say(&format!("props {car}"));
        let text = said.split("props ").nth(1).unwrap_or_else(|| panic!("{said}"));
        serde_json::from_str(text.lines().next().unwrap()).unwrap_or_else(|e| panic!("{e}: {said}"))
    };

    // Refused before any car is made: each says why.
    for (props, why) in [
        (r#"{"plate":"NO-PLATE"}"#, "plate"),
        (r#"{"plate":"TOOLONGPLATE"}"#, "plate"),
        (r#"{"fuel":2}"#, "fuel"),
        (r#"{"model":"3d46"}"#, "model"),
        (r#"{"kit":"5","parts":[["fdb508cb"]]}"#, "parts"),
        (r#"{"parts":[["fdb508cb","c3a1"]]}"#, "kit"),
    ] {
        let said = say(&format!("make {me} {props}"));
        assert!(said.contains("made false") && said.contains(why), "{props}: {said}");
    }
    assert!(server.objects().is_empty(), "no car for a refusal");
    let said = say(&format!("bare {me}"));
    assert!(said.contains("bare false") && said.contains("handoff"), "{said}");

    let saved = r#"{"model":"0000000000003d45","plate":"garage 1","fuel":0.25,"kit":"5","parts":[["fdb508cb","c3a1"],["8cb81681","2002"]],"dirt":0.5,"bodyHealth":900}"#;
    let mut car = None;
    until("a car", || {
        let said = say(&format!("make {me} {saved}"));
        car = said.split("made true ").nth(1).and_then(|t| t.trim().parse::<u32>().ok());
        if car.is_none() { eprintln!("{said}"); std::thread::sleep(Duration::from_millis(300)); }
        car.is_some()
    });
    let car = car.unwrap();
    // The plate and the tank are the server's at once, for every game.
    let p = props_of(car);
    assert_eq!(p["model"], "0000000000003d45");
    assert_eq!(p["plate"], "GARAGE 1");
    assert_eq!(p["fuel"], 0.25);
    assert!(p.get("kit").is_none(), "no looks before its game read the car: {p}");
    assert!(say(&format!("tank {car}")).contains("tank 0.25"));
    until("the owner has the car", || a.view().objects.contains_key(&car));

    // Its game reads the car and says how it looks: the saved looks go on.
    a.vehicle_looks(car, VehicleLooks {
        version: 1, model: 0x3d45, kit: 5, parts: vec![(0xfdb5_08cb, 0x1111), (0x1234, 0x5678)],
        ..Default::default()
    });
    until("the saved looks", || {
        server.handle().car_looks(car).is_some_and(|l| l.parts.contains(&(0xfdb5_08cb, 0xc3a1)))
    });
    let l = server.handle().car_looks(car).unwrap();
    assert!(l.parts.contains(&(0x8cb8_1681, 0x2002)), "{l:?}");
    assert_eq!(l.dirt_level, Some(128));
    let p = props_of(car);
    assert_eq!(p["kit"], "5");
    assert_eq!(p["dirt"].as_f64().map(|d| (d * 100.).round()), Some(50.));
    assert!(p["parts"].as_array().unwrap().iter().any(|x| x == &serde_json::json!(["fdb508cb", "c3a1"])), "{p}");

    // A driver burns fuel; once nobody sits in it, the car keeps their reading.
    let driving = PlayerState {
        seq: 2, health: 100, seat: -1, vehicle: 0x3d45, seat_parent: car, pos: [1., 0., 0.],
        flags: flags::DRIVER | flags::IN_VEHICLE, fuel: Some(0.75), ..Default::default()
    };
    a.send_state(driving);
    until("the driver's reading", || server.handle().object(car).and_then(|o| o.fuel) == Some(0.75));
    assert_eq!(props_of(car)["fuel"], 0.75, "the last reading is the car's fuel");
    a.send_state(PlayerState { seq: 3, seat: larp_net::proto::NO_SEAT, vehicle: 0, seat_parent: 0, flags: 0, fuel: None, ..driving });
    until("the tank follows its last driver", || say(&format!("tank {car}")).contains("tank 0.75"));
    a.close();
}
