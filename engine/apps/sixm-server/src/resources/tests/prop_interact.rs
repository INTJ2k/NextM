//! The game's interaction on a server prop (`prop.place` / `prop.set` with `interact`):
//! the words reach the games with the prop, a press from near the place the server gave it
//! reaches only the resource that placed it, with its data, and one from too far, of a
//! prop without words, or of another zone's doesn't.
use super::*;

#[test]
fn a_props_interaction_reaches_the_games_and_its_presses_the_owner() {
    let root = OwnedTempDir::new("sixm-prop-interact");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    for (name, script) in [
        (
            "stash",
            r#"
                on("prop_interact", function(p, id, data) print("pressed", p, id, data and data.item) end)
                local bag = prop.place({model = "0x29d36e3922988b3d", x = 10, y = 20, z = 30,
                    interact = "Pick up the bag", data = {item = "bag"}})
                local crate = prop.place({model = "0x29d36e3922988b3d", x = 12, y = 20, z = 30})
                local far = prop.place({model = "0x29d36e3922988b3d", x = 10, y = 20, z = 30,
                    zone = 7, interact = "Search"})
                print("ids", bag, crate, far)
                print("checks",
                    (pcall(prop.place, {model = "0x29d36e3922988b3d", x = 0, y = 0, z = 1, interact = string.rep("x", 61)})),
                    (pcall(prop.place, {model = "0x29d36e3922988b3d", x = 0, y = 0, z = 1, interact = false})),
                    (pcall(prop.set, bag, {interact = 5})))
                register_command("p", function(_, a)
                    if a[1] == "words" then
                        print("set", prop.set(crate, {interact = "Search the crate", data = {item = "crate"}}))
                    elseif a[1] == "off" then
                        print("set", prop.set(bag, {interact = false}))
                    end
                end, {restricted = true})
            "#,
        ),
        (
            "other",
            r#"
                on("prop_interact", function(p, id) print("other heard", p, id) end)
                register_command("steal", function()
                    print("steal", pcall(prop.set, 1, {interact = "Mine"}))
                end, {restricted = true})
            "#,
        ),
    ] {
        let dir = root.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(
            dir.join("resource.toml"),
            r#"server_scripts = ["server.luau"]"#,
        )
        .unwrap();
        std::fs::write(dir.join("server.luau"), script).unwrap();
    }
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = lines.clone();
    let host = Resources::start(
        &server,
        root.path().to_path_buf(),
        Admins::default(),
        move |line| {
            sink.lock().unwrap().push(line);
        },
    );
    let said = |line: &str| lines.lock().unwrap().iter().any(|l| l.contains(line));
    let count = |line: &str| {
        lines
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.contains(line))
            .count()
    };
    assert!(host.console("resources").contains("stash"));
    assert!(said("ids 1 2 3"), "{:?}", lines.lock().unwrap());
    assert!(
        said("checks false false false"),
        "{:?}",
        lines.lock().unwrap()
    );

    let addr = server.addr.to_string();
    let alice = Client::connect_game(
        &addr,
        "alice",
        Identity::generate().unwrap(),
        None,
        Some(larp_net::BUILD),
        false,
        root.path().join("cache-alice"),
    )
    .unwrap();
    let props_seen = |cli: &Client, ms: u64| -> Vec<Json> {
        wait(cli, ms)
            .into_iter()
            .filter_map(|e| match e {
                Event::Script { name, args } if name == "sixm:props1" => args.into_iter().next(),
                _ => None,
            })
            .collect()
    };
    let mut snap = Vec::new();
    let until = Instant::now() + Duration::from_secs(4);
    while snap.is_empty() && Instant::now() < until {
        snap = props_seen(&alice, 100)
            .into_iter()
            .filter(|m| m["op"] == "snap")
            .collect();
    }
    let items = snap[0]["items"].as_array().unwrap();
    let words: Vec<Json> = items
        .iter()
        .map(|i| i.get("i").cloned().unwrap_or(Json::Null))
        .collect();
    assert_eq!(
        words,
        [json!("Pick up the bag"), Json::Null],
        "zone 0's props, with their words"
    );
    assert!(
        !snap[0].to_string().contains("\"item\""),
        "data stays on the server"
    );

    let ia = alice.view().id.unwrap();
    // Alice stands by the bag and presses it: only its resource hears, with its data.
    alice.send_state(PlayerState {
        seq: 1,
        pos: [10.5, 20.0, 30.0],
        ..PlayerState::default()
    });
    wait(&alice, 200);
    alice.emit("sixm:prop", vec![json!(1)]);
    wait(&alice, 200);
    assert!(
        said(&format!("pressed {ia} 1 bag")),
        "{:?}",
        lines.lock().unwrap()
    );
    assert_eq!(count("other heard"), 0, "another resource never hears it");
    // A prop without words, another zone's prop: nothing.
    wait(&alice, 300);
    alice.emit("sixm:prop", vec![json!(2)]);
    alice.emit("sixm:prop", vec![json!(3)]);
    wait(&alice, 300);
    // The crate gets words and data: told to the game as a `set`, pressed, heard.
    host.console("p words");
    assert!(said("set true"), "{:?}", lines.lock().unwrap());
    let set: Vec<Json> = props_seen(&alice, 300)
        .into_iter()
        .filter(|m| m["op"] == "set")
        .collect();
    assert_eq!(
        set.first().map(|m| m["items"][0]["i"].clone()),
        Some(json!("Search the crate")),
        "{set:?}"
    );
    alice.emit("sixm:prop", vec![json!(2)]);
    wait(&alice, 200);
    assert!(
        said(&format!("pressed {ia} 2 crate")),
        "{:?}",
        lines.lock().unwrap()
    );
    // From too far, nothing.
    alice.send_state(PlayerState {
        seq: 2,
        pos: [40.0, 20.0, 30.0],
        ..PlayerState::default()
    });
    wait(&alice, 300);
    alice.emit("sixm:prop", vec![json!(1)]);
    wait(&alice, 200);
    // Words taken away: a press is no longer heard.
    alice.send_state(PlayerState {
        seq: 3,
        pos: [10.5, 20.0, 30.0],
        ..PlayerState::default()
    });
    host.console("p off");
    wait(&alice, 300);
    alice.emit("sixm:prop", vec![json!(1)]);
    wait(&alice, 200);
    assert_eq!(count("pressed"), 2, "{:?}", lines.lock().unwrap());
    // Another resource can't change stash's prop.
    host.console("steal");
    assert!(
        said("another resource owns this prop"),
        "{:?}",
        lines.lock().unwrap()
    );
}
