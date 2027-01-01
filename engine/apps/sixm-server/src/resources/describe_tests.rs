//! `player_describe(id)`: what the server knows of a player, for a script
//! that sends someone after them: which way they face, and the shared car
//! they are in, its model and plate.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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

const SCRIPT: &str = r#"
    register_command("describe", function(_, a)
        print("described", json.encode(player_describe(tonumber(a[1])) or {none = true}))
    end)
    register_command("car", function(_, a)
        print("car", spawn_car(tonumber(a[1]), "3d45", {handoff = true, props = {plate = "seen 1"}}))
    end)
"#;

#[test]
fn a_player_is_described_by_heading_and_shared_car() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let own =
        Own(std::env::temp_dir().join(format!("sixm-describe-{}-{nanos}", std::process::id())));
    let dir = own.0.join("dispatch");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("resource.toml"),
        "server_scripts = [\"server.luau\"]\n",
    )
    .unwrap();
    std::fs::write(dir.join("server.luau"), SCRIPT).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 8,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, own.0.clone(), Admins::default(), move |line| {
        l.lock().unwrap().push(line)
    });
    let a = Client::connect(
        &server.addr.to_string(),
        "seen",
        Identity::generate().unwrap(),
    )
    .unwrap();
    until("joined", || a.view().id.is_some());
    let me = a.view().id.unwrap();
    let say = |line: &str| {
        lines.lock().unwrap().clear();
        r.console(line);
        lines.lock().unwrap().join("\n")
    };
    let described = |id: u32| -> Json {
        let said = say(&format!("describe {id}"));
        let text = said
            .split("described ")
            .nth(1)
            .unwrap_or_else(|| panic!("{said}"));
        serde_json::from_str(text.lines().next().unwrap()).unwrap_or_else(|e| panic!("{e}: {said}"))
    };
    assert_eq!(
        described(me + 50),
        serde_json::json!({"none": true}),
        "nobody: nil"
    );

    a.send_state(PlayerState {
        seq: 1,
        pos: [1., 2., 3.],
        heading: 90.,
        velocity: [0., 0., 0.],
        ..Default::default()
    });
    until("a state", || described(me).get("direction").is_some());
    let d = described(me);
    assert_eq!(d["direction"], "west", "{d}");
    assert_eq!(d["heading"].as_f64(), Some(90.0), "{d}");
    assert_eq!(d["pos"]["y"].as_f64(), Some(2.0), "{d}");
    assert_eq!(d["vehicle"], Json::Bool(false), "in no shared car: {d}");
    assert!(
        d.get("outfit").is_none() && d.get("street").is_none(),
        "nothing the server can't know: {d}"
    );

    let mut car = None;
    until("a car", || {
        let said = say(&format!("car {me}"));
        car = said
            .split("car ")
            .nth(1)
            .and_then(|t| t.trim().parse::<u32>().ok());
        if car.is_none() {
            std::thread::sleep(Duration::from_millis(300));
        }
        car.is_some()
    });
    let car = car.unwrap();
    let mut seq = 2;
    until("seated", || {
        seq += 1;
        a.send_state(PlayerState {
            seq,
            pos: [1., 2., 3.],
            heading: 180.,
            velocity: [0., 0., 0.],
            flags: larp_net::proto::flags::IN_VEHICLE | larp_net::proto::flags::DRIVER,
            vehicle: 0x3d45,
            seat_parent: car,
            seat: -1,
            ..Default::default()
        });
        std::thread::sleep(Duration::from_millis(50));
        described(me)["vehicle"].is_object()
    });
    let d = described(me);
    assert_eq!(d["direction"], "south", "{d}");
    assert_eq!(d["vehicle"]["object"].as_u64(), Some(u64::from(car)), "{d}");
    assert_eq!(d["vehicle"]["model"], "0000000000003d45", "{d}");
    assert_eq!(d["vehicle"]["plate"], "SEEN 1", "{d}");
}
