//! Players coming into and leaving each other's scope reach sixm's scripts as
//! `player_scope` and FiveM's as `playerEnteredScope` / `playerLeftScope`:
//! near, far, another zone, and no event for one who left.
use super::*;

#[test]
fn scope_comes_and_goes_with_distance_and_zone() {
    let root = OwnedTempDir::new("sixm-scope");
    for (name, manifest, file, script) in [
        (
            "native",
            ("resource.toml", r#"server_scripts = ["server.luau"]"#),
            "server.luau",
            r#"on("player_scope", function(viewer, player, entered) print(`scope {viewer} {player} {tostring(entered)}`) end)"#,
        ),
        (
            "fx",
            (
                "fxmanifest.lua",
                "fx_version 'cerulean'\nserver_script 'server.lua'",
            ),
            "server.lua",
            r#"
            AddEventHandler("playerEnteredScope", function(data) print("entered " .. data.player .. " for " .. data["for"]) end)
            AddEventHandler("playerLeftScope", function(data) print("left " .. data.player .. " for " .. data["for"]) end)
            "#,
        ),
    ] {
        let dir = root.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join(manifest.0), manifest.1).unwrap();
        std::fs::write(dir.join(file), script).unwrap();
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 8,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let handle = server.handle();
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = lines.clone();
    let _host = Resources::start(
        &server,
        root.path().to_path_buf(),
        Admins::default(),
        move |line| sink.lock().unwrap().push(line),
    );
    let count = |what: &str| {
        lines
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.ends_with(what))
            .count()
    };
    let said = |what: &str, n: usize| {
        let until = Instant::now() + Duration::from_secs(10);
        while count(what) < n && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(count(what), n, "{what}: {:?}", lines.lock().unwrap());
    };
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "a", Identity::generate().unwrap()).unwrap();
    let b = Client::connect(&addr, "b", Identity::generate().unwrap()).unwrap();
    let (ia, ib) = (wait_id(&a), wait_id(&b));
    let place = |c: &Client, seq, x: f32| {
        c.send_state(PlayerState {
            seq,
            pos: [x, 0.0, 0.0],
            ..Default::default()
        })
    };
    place(&a, 1, 0.0);
    place(&b, 1, 100.0);
    said(&format!("scope {ia} {ib} true"), 1);
    said(&format!("scope {ib} {ia} true"), 1);
    said(&format!("entered {ib} for {ia}"), 1);
    said(&format!("entered {ia} for {ib}"), 1);
    // Just past the edge: still in. Well past it: out, both ways.
    place(&b, 2, 410.0);
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(
        count(&format!("scope {ia} {ib} false")),
        0,
        "{:?}",
        lines.lock().unwrap()
    );
    place(&b, 3, 1000.0);
    said(&format!("scope {ia} {ib} false"), 1);
    said(&format!("left {ia} for {ib}"), 1);
    said(&format!("left {ib} for {ia}"), 1);
    // Back near, then into another zone: out at once.
    place(&b, 4, 50.0);
    said(&format!("scope {ia} {ib} true"), 2);
    assert!(handle.set_zone(ib, 5));
    said(&format!("scope {ia} {ib} false"), 2);
    said(&format!("scope {ib} {ia} false"), 2);
    assert!(handle.set_zone(ib, 0));
    said(&format!("scope {ib} {ia} true"), 3);
    // One who leaves goes without a scope event, as in FiveM.
    drop(b);
    let until = Instant::now() + Duration::from_secs(10);
    while handle.players().len() > 1 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(
        count(&format!("scope {ia} {ib} false")),
        2,
        "{:?}",
        lines.lock().unwrap()
    );
    assert_eq!(
        count(&format!("left {ib} for {ia}")),
        2,
        "{:?}",
        lines.lock().unwrap()
    );
    drop(a);
}

fn wait_id(c: &Client) -> u32 {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(id) = c.view().id {
            return id;
        }
        assert!(Instant::now() < until, "no id");
        std::thread::sleep(Duration::from_millis(20));
    }
}
