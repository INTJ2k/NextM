//! The game's own money in Online: what the game spends and earns, and the pumps.
use super::*;
use larp_net::PlayerState;
use larp_net::proto::flags;
use std::fs;

const HELPER: &str = r#"
    register_command("make", function(_, a)
        print("made", spawn_car(tonumber(a[1]), "3d45", {handoff = true}))
    end)
    register_command("sale", function(_, a)
        local price = if a[2] == "back" then false else tonumber(a[2])
        print("sale", call("online", "set_prices", {[a[1]] = price}))
        local now = call("online", "prices")
        print("now", now[string.lower(a[1])])
    end)
    register_command("tank", function(_, a)
        print("tank", entity_data.get(tonumber(a[1]), "tank"))
    end)
"#;

fn fixture() -> OwnedTempDir {
    fixture_with("")
}

/// Online with `death` as its GAME_MONEY.death setting ("" keeps the default).
fn fixture_with(death: &str) -> OwnedTempDir {
    fixture_set(death, "", "")
}

/// Online with `death` as GAME_MONEY.death, `prices` in SHOP_PRICES and
/// `price_changed` as GAME_MONEY.price_changed ("" keeps each).
fn fixture_set(death: &str, prices: &str, price_changed: &str) -> OwnedTempDir {
    let dir = OwnedTempDir::new("online-game-money");
    let root = dir.path().join("resources");
    for (name, text) in crate::config::ONLINE {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let default = "death = {on = false, from = \"cash\", amount = 0, percent = 0, most = 0},";
        let none = "-- [\"1a2b3c4d\"] = 150,";
        let changed = "price_changed = \"log\",";
        let text = if *name == "online/config.luau" {
            assert!(text.contains(default), "the default death setting moved");
            assert!(text.contains(changed), "the default price_changed moved");
            let text = if death.is_empty() {
                text.to_string()
            } else {
                text.replace(default, death)
            };
            if price_changed.is_empty() {
                text
            } else {
                text.replace(changed, price_changed)
            }
        } else if *name == "online/prices.luau" && !prices.is_empty() {
            assert!(text.contains(none), "the price list's example moved");
            text.replace(none, prices)
        } else {
            text.to_string()
        };
        fs::write(path, text).unwrap();
    }
    let helper = root.join("helper");
    fs::create_dir(&helper).unwrap();
    fs::write(
        helper.join("resource.toml"),
        "server_scripts = [\"server.luau\"]",
    )
    .unwrap();
    fs::write(helper.join("server.luau"), HELPER).unwrap();
    let owner = Identity::load_or_create(&dir.path().join("p.key"))
        .unwrap()
        .public_hex();
    let seed = json!({"legacy_count":1,"legacy_id":"money","legacy:1":{
        "owner":owner,"cash":5000,"xp":0,"daily":{},"cars":[]}});
    fs::write(root.join("online/store.json"), seed.to_string()).unwrap();
    dir
}

/// Turns the game's earnings on in a fixture's config: as shipped,
/// `GAME_MONEY.earn` is off.
fn earn_on(dir: &OwnedTempDir) {
    let config = dir.path().join("resources/online/config.luau");
    let text = fs::read_to_string(&config).unwrap();
    assert!(
        text.contains("earn = false,"),
        "the default earn setting moved"
    );
    fs::write(&config, text.replace("earn = false,", "earn = true,")).unwrap();
}

#[test]
fn online_takes_what_the_game_spends_and_limits_what_it_earns() {
    let dir = fixture();
    earn_on(&dir);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 8,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::configured(
        crate::database::Engine::new(dir.path().join("data"), Default::default()),
        Default::default(),
        &server,
        dir.path().join("resources"),
        Admins::default(),
        Default::default(),
        true,
        move |s| l.lock().unwrap().push(s),
    );
    let c = Client::connect(
        &server.addr.to_string(),
        "p",
        Identity::load_or_create(&dir.path().join("p.key")).unwrap(),
    )
    .unwrap();
    until("joined", || c.view().id.is_some());
    let me = c.view().id.unwrap();
    c.send_state(PlayerState {
        seq: 1,
        pos: [1., 0., 0.],
        ..Default::default()
    });
    // Every script event from now on, kept: (name, first argument).
    let seen = std::cell::RefCell::new(Vec::<(String, serde_json::Value)>::new());
    let wait = |what: &str, ok: &dyn Fn(&str, &serde_json::Value) -> bool| {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            for ev in c.events() {
                if let Event::Script { name, args, .. } = ev {
                    seen.borrow_mut()
                        .push((name, args.first().cloned().unwrap_or_default()));
                }
            }
            let found = seen.borrow().iter().position(|(n, a)| ok(n, a));
            if let Some(i) = found {
                seen.borrow_mut().drain(..=i);
                return;
            }
            assert!(
                Instant::now() < end,
                "never {what}: {}",
                lines.lock().unwrap().join("\n")
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let cash = |n: i64| {
        move |name: &str, a: &serde_json::Value| {
            name == "wallet:balance" && a.as_f64() == Some(n as f64)
        }
    };
    let say = |line: &str| {
        lines.lock().unwrap().clear();
        r.console(line);
        lines.lock().unwrap().join("\n")
    };

    let accounts = |c0: i64, b0: i64| {
        move |name: &str, a: &serde_json::Value| {
            name == "wallet:accounts" && a["cash"] == c0 && a["bank"] == b0
        }
    };
    wait("the balance", &cash(5000));
    wait("both accounts", &accounts(0, 5000));
    c.emit("online:hello", vec![]);
    wait("the pump prices", &|n, a| {
        n == "online:pumps" && a["fuel"] == 120 && a["repair"] == 400
    });

    let game = |cash: f64, bank: i64, what: &str| {
        c.emit("wallet:game", vec![json!(cash), json!(bank), json!(what)]);
    };
    let logged = |text: &str| lines.lock().unwrap().iter().any(|l| l.contains(text));

    // The game paid cash in hand: booked, within the limits.
    game(1000., 0, "Game");
    wait("an earning", &accounts(1000, 5000));
    game(50001., 0, "Game");
    wait("a refused earning", &accounts(1000, 5000));
    assert!(logged("wallet:game refused") && logged("amount"));
    game(0.5, 0, "Game");
    wait("a refused fraction", &accounts(1000, 5000));

    // A spend over the cash in hand: the rest from the account.
    game(-3000., 0, "Game");
    wait("a spend over the cash", &accounts(0, 3000));
    // An ATM: the money moves, nothing is earned or spent.
    game(500., -500, "ATM");
    wait("a withdrawal", &accounts(500, 2500));
    // More than both hold: what's missing is logged.
    game(0., -4000, "Game");
    wait("a short spend", &accounts(0, 0));
    assert!(
        logged("was $1000 short"),
        "{}",
        lines.lock().unwrap().join("\n")
    );
    // The cash in hand keeps to the game's limit; the account takes the rest.
    game(0., 30000, "Game");
    wait("money in the account", &accounts(0, 30000));
    game(25000., -25000, "ATM");
    wait("the cash limit", &accounts(20000, 10000));
    game(0., -9000, "Game");
    wait("money for the pump", &cash(1000));

    // Pumps: only for the driver, priced by the server, charged to the
    // account, filled after the charge.
    c.emit("online:pump", vec![json!("fuel")]);
    let mut car = None;
    until("a car", || {
        let said = say(&format!("make {me}"));
        car = said
            .split("made ")
            .nth(1)
            .and_then(|t| t.trim().parse::<u32>().ok());
        if car.is_none() {
            std::thread::sleep(Duration::from_millis(300));
        }
        car.is_some()
    });
    let car = car.unwrap();
    until("the car is here", || c.view().objects.contains_key(&car));
    let driving = PlayerState {
        seq: 3,
        health: 100,
        seat: -1,
        vehicle: 0x3d45,
        seat_parent: car,
        pos: [1., 0., 0.],
        flags: flags::DRIVER | flags::IN_VEHICLE,
        fuel: Some(0.5),
        ..Default::default()
    };
    // No gauge from the driver yet, and no tank kept: how full is not known,
    // so nothing is sold (not a full tank's price for what may be full).
    std::thread::sleep(Duration::from_millis(3100)); // the pump's rate limit
    c.send_state(PlayerState {
        seq: 2,
        fuel: None,
        ..driving
    });
    std::thread::sleep(Duration::from_millis(200));
    c.emit("online:pump", vec![json!("fuel")]);
    until("the unknown tank logged", || logged("how full"));
    c.emit("online:hello", vec![]);
    wait("nothing charged for an unknown tank", &cash(1000));
    c.send_state(driving);
    until("the gauge", || {
        server.handle().object(car).and_then(|o| o.fuel) == Some(0.5)
    });
    std::thread::sleep(Duration::from_millis(3100)); // the pump's rate limit
    // A game sends its state all the time; "driving" lasts 2 s after the last.
    let seq = std::cell::Cell::new(3);
    let pump = |what: &str| {
        seq.set(seq.get() + 1);
        c.send_state(PlayerState {
            seq: seq.get(),
            ..driving
        });
        std::thread::sleep(Duration::from_millis(200));
        c.emit("online:pump", vec![json!(what)]);
    };
    pump("fuel");
    wait("half a tank, $60", &cash(940));
    until("the tank is full", || {
        say(&format!("tank {car}")).contains("tank 1")
    });
    // A second tap before the driver's gauge shows the fill: the old gauge
    // (still half) would price another half tank, so nothing is sold (#1400).
    std::thread::sleep(Duration::from_millis(1600));
    pump("fuel");
    until("a second fill refused", || logged("isn't on the gauge yet"));
    c.emit("online:hello", vec![]);
    wait("no second fill charged", &cash(940));
    std::thread::sleep(Duration::from_millis(1600));
    pump("repair");
    wait("a repair, $400", &cash(540));
    wait("the repair order", &|n, _| n == "online:repair");
    // One repair at a time: none sold while the last isn't done.
    std::thread::sleep(Duration::from_millis(1600));
    pump("repair");
    until("a second repair refused", || logged("the last one isn't done yet"));
    c.emit("online:repaired", vec![json!(true)]);
    std::thread::sleep(Duration::from_millis(1600));
    pump("repair");
    wait("a second repair", &cash(140));
    wait("the second repair order", &|n, _| n == "online:repair");
    // The game couldn't repair: paid back, once.
    c.emit("online:repaired", vec![json!(false), json!("no car")]);
    wait("the repair paid back", &cash(540));
    until("the payback logged", || logged("paid back: no car"));
    std::thread::sleep(Duration::from_millis(1600));
    pump("repair");
    wait("a third repair", &cash(140));
    wait("the third repair order", &|n, _| n == "online:repair");
    c.emit("online:repaired", vec![json!(true)]);
    std::thread::sleep(Duration::from_millis(1600));
    pump("repair");
    std::thread::sleep(Duration::from_millis(500));
    c.emit("online:hello", vec![]);
    wait("no repair without the money", &cash(140));
    assert!(
        !seen.borrow().iter().any(|(n, _)| n == "online:repair"),
        "no repair order without the money"
    );

    // At most earn_hour an hour: 31,000 so far, then 2 x 50,000, then refused.
    for _ in 0..2 {
        game(0., 50000, "Game");
    }
    wait("two big earnings", &cash(100140));
    game(0., 50000, "Game");
    wait("the hour's limit", &cash(100140));
    assert!(logged("hour limit"));
    c.close();
}

/// As shipped, and on a config.luau from before GAME_MONEY, what the game
/// earns is put back: a changed game could claim up to the limits. Spends and
/// moves are still booked.
#[test]
fn the_games_earnings_are_put_back_unless_the_host_turns_them_on() {
    for old in [false, true] {
        let which = if old {
            "an old config"
        } else {
            "the shipped config"
        };
        let dir = fixture();
        if old {
            let config = dir.path().join("resources/online/config.luau");
            let text = fs::read_to_string(&config).unwrap();
            assert!(text.contains("GAME_MONEY = {"), "GAME_MONEY moved");
            fs::write(&config, text.replace("GAME_MONEY = {", "local OLD = {")).unwrap();
        }
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            max_players: 8,
            ..Default::default()
        };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let l = lines.clone();
        let _r = Resources::configured(
            crate::database::Engine::new(dir.path().join("data"), Default::default()),
            Default::default(),
            &server,
            dir.path().join("resources"),
            Admins::default(),
            Default::default(),
            true,
            move |s| l.lock().unwrap().push(s),
        );
        let c = Client::connect(
            &server.addr.to_string(),
            "p",
            Identity::load_or_create(&dir.path().join("p.key")).unwrap(),
        )
        .unwrap();
        until("joined", || c.view().id.is_some());
        let wait = |what: &str, pocket: i64, bank: i64| {
            let end = Instant::now() + Duration::from_secs(10);
            loop {
                for ev in c.events() {
                    if let Event::Script { name, args, .. } = ev
                        && name == "wallet:accounts"
                        && args[0]["cash"] == pocket
                        && args[0]["bank"] == bank
                    {
                        return;
                    }
                }
                assert!(
                    Instant::now() < end,
                    "{which}: never {what}: {}",
                    lines.lock().unwrap().join("\n")
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let game = |cash: i64, bank: i64, what: &str| {
            c.emit("wallet:game", vec![json!(cash), json!(bank), json!(what)]);
        };
        wait("the account", 0, 5000);
        game(0, -1000, "Game");
        wait("a spend", 0, 4000);
        // Refused, and the balances sent back take it out of the game again.
        game(1000, 0, "Game");
        wait("the earning put back", 0, 4000);
        until("the refusal logged", || {
            lines
                .lock()
                .unwrap()
                .iter()
                .any(|l| l.contains("earnings off"))
        });
        // Booked, it would show here as 1,500 in hand.
        game(500, -500, "ATM");
        wait("a withdrawal", 500, 3500);
        let said = lines.lock().unwrap().join("\n");
        assert_eq!(
            said.contains("config.luau has no GAME_MONEY"),
            old,
            "{which}: {said}"
        );
        c.close();
    }
}

#[test]
fn a_death_costs_what_the_server_sets() {
    let dir = fixture_with(
        "death = {on = true, from = \"both\", amount = 100, percent = 10, most = 500},",
    );
    earn_on(&dir);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 8,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let _r = Resources::configured(
        crate::database::Engine::new(dir.path().join("data"), Default::default()),
        Default::default(),
        &server,
        dir.path().join("resources"),
        Admins::default(),
        Default::default(),
        true,
        move |s| l.lock().unwrap().push(s),
    );
    let c = Client::connect(
        &server.addr.to_string(),
        "p",
        Identity::load_or_create(&dir.path().join("p.key")).unwrap(),
    )
    .unwrap();
    until("joined", || c.view().id.is_some());
    c.send_state(PlayerState {
        seq: 1,
        health: 100,
        pos: [1., 0., 0.],
        ..Default::default()
    });
    let wait = |what: &str, pocket: i64, bank: i64| {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            for ev in c.events() {
                if let Event::Script { name, args, .. } = ev
                    && name == "wallet:accounts"
                    && args[0]["cash"] == pocket
                    && args[0]["bank"] == bank
                {
                    return;
                }
            }
            assert!(
                Instant::now() < end,
                "never {what}: {}",
                lines.lock().unwrap().join("\n")
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    wait("the account", 0, 5000);
    c.emit("wallet:game", vec![json!(300), json!(0), json!("Game")]);
    wait("cash in hand", 300, 5000);
    // $100 and 10% of $5,300 is $630, at most $500: the cash first, then the bank.
    c.died(None, 0);
    wait("the first death's cost", 0, 4800);
    c.respawned();
    // $100 and 10% of $4,800, at most $500: all from the bank now.
    c.died(None, 0);
    wait("the second death's cost", 0, 4300);
    // A wallet started late asks for the balances.
    c.emit("wallet:hello", vec![]);
    wait("the balances again", 0, 4300);
    c.close();
}

#[test]
fn the_servers_shop_prices_go_to_each_game() {
    let dir = fixture_set(
        "",
        "[\"0A1B2C3D\"] = 150, [\"00000001\"] = 2.5, [\"nothex\"] = 5,",
        "",
    );
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 8,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let _r = Resources::configured(
        crate::database::Engine::new(dir.path().join("data"), Default::default()),
        Default::default(),
        &server,
        dir.path().join("resources"),
        Admins::default(),
        Default::default(),
        true,
        move |s| l.lock().unwrap().push(s),
    );
    let c = Client::connect(
        &server.addr.to_string(),
        "p",
        Identity::load_or_create(&dir.path().join("p.key")).unwrap(),
    )
    .unwrap();
    until("joined", || c.view().id.is_some());
    c.emit("wallet:hello", vec![]);
    let end = Instant::now() + Duration::from_secs(10);
    'found: loop {
        for ev in c.events() {
            if let Event::Script { name, args, .. } = ev
                && name == "wallet:prices"
            {
                assert_eq!(args[0], json!({"0a1b2c3d": 150}), "only the valid ones");
                break 'found;
            }
        }
        assert!(
            Instant::now() < end,
            "never the prices: {}",
            lines.lock().unwrap().join("\n")
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let said = lines.lock().unwrap().join("\n");
    assert!(
        said.contains("00000001 = 2.5 left out") && said.contains("nothex = 5 left out"),
        "{said}"
    );
    c.close();
}

#[test]
fn an_online_database_from_before_the_pocket_keeps_its_money() {
    let dir = fixture();
    let db = dir.path().join("data/db");
    fs::create_dir_all(&db).unwrap();
    let owner = Identity::load_or_create(&dir.path().join("p.key"))
        .unwrap()
        .public_hex();
    {
        let conn = rusqlite::Connection::open(db.join("online.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE wallets(owner TEXT PRIMARY KEY, cash BIGINT NOT NULL, xp BIGINT NOT NULL, daily TEXT NOT NULL, nick TEXT NOT NULL);
             CREATE TABLE imports(slot INTEGER PRIMARY KEY, source TEXT NOT NULL, cursor_no BIGINT NOT NULL);
             INSERT INTO imports VALUES(1, 'money', 1);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO wallets VALUES(?1, 7777, 0, '{}', 'p')",
            [&owner],
        )
        .unwrap();
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 8,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let _r = Resources::configured(
        crate::database::Engine::new(dir.path().join("data"), Default::default()),
        Default::default(),
        &server,
        dir.path().join("resources"),
        Admins::default(),
        Default::default(),
        true,
        move |s| l.lock().unwrap().push(s),
    );
    let c = Client::connect(
        &server.addr.to_string(),
        "p",
        Identity::load_or_create(&dir.path().join("p.key")).unwrap(),
    )
    .unwrap();
    until("joined", || c.view().id.is_some());
    let end = Instant::now() + Duration::from_secs(10);
    'found: loop {
        for ev in c.events() {
            if let Event::Script { name, args, .. } = ev
                && name == "wallet:accounts"
                && args[0]["bank"] == 7777
                && args[0]["cash"] == 0
            {
                break 'found;
            }
        }
        assert!(
            Instant::now() < end,
            "never the old balance: {}",
            lines.lock().unwrap().join("\n")
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    c.close();
}

/// A game that says its prices were changed under it, with
/// `GAME_MONEY.price_changed` set to `setting`: what the server window says,
/// and whether the player was kicked.
fn prices_changed_with(setting: &str) -> (String, bool) {
    let dir = fixture_set("", "", setting);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 8,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let _r = Resources::configured(
        crate::database::Engine::new(dir.path().join("data"), Default::default()),
        Default::default(),
        &server,
        dir.path().join("resources"),
        Admins::default(),
        Default::default(),
        true,
        move |s| l.lock().unwrap().push(s),
    );
    let c = Client::connect(
        &server.addr.to_string(),
        "p",
        Identity::load_or_create(&dir.path().join("p.key")).unwrap(),
    )
    .unwrap();
    until("joined", || c.view().id.is_some());
    c.emit("wallet:prices_changed", vec![json!(["0a1b2c3d", "zz<b>"])]);
    let end = Instant::now() + Duration::from_secs(3);
    let mut kicked = false;
    while Instant::now() < end {
        kicked |= c
            .events()
            .iter()
            .any(|e| matches!(e, Event::Disconnected(_)));
        if kicked {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let said = lines.lock().unwrap().join("\n");
    c.close();
    (said, kicked)
}

#[test]
fn a_game_whose_prices_were_changed_is_logged_or_kicked_as_the_server_says() {
    let (said, kicked) = prices_changed_with("");
    assert!(
        said.contains("shop prices were changed under it: 0a1b2c3d, b"),
        "{said}"
    );
    assert!(!kicked, "log, the default, kicks nobody");
    let (said, kicked) = prices_changed_with("price_changed = \"kick\",");
    assert!(said.contains("0a1b2c3d"), "{said}");
    assert!(kicked, "kick");
    let (said, kicked) = prices_changed_with("price_changed = false,");
    assert!(!said.contains("0a1b2c3d") && !kicked, "{said}");
}

#[test]
fn another_resource_changes_the_shop_prices_while_the_server_runs() {
    let dir = fixture_set("", "[\"0A1B2C3D\"] = 150,", "");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 8,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::configured(
        crate::database::Engine::new(dir.path().join("data"), Default::default()),
        Default::default(),
        &server,
        dir.path().join("resources"),
        Admins::default(),
        Default::default(),
        true,
        move |s| l.lock().unwrap().push(s),
    );
    let c = Client::connect(
        &server.addr.to_string(),
        "p",
        Identity::load_or_create(&dir.path().join("p.key")).unwrap(),
    )
    .unwrap();
    until("joined", || c.view().id.is_some());
    let prices = |what: &str| {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            for ev in c.events() {
                if let Event::Script { name, args, .. } = ev
                    && name == "wallet:prices"
                {
                    return args[0].clone();
                }
            }
            assert!(
                Instant::now() < end,
                "never {what}: {}",
                lines.lock().unwrap().join("\n")
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let say = |line: &str| {
        lines.lock().unwrap().clear();
        r.console(line);
        lines.lock().unwrap().join("\n")
    };
    let said = say("sale 0000ABCD 20");
    assert!(
        said.contains("sale 1") && said.contains("now 20"),
        "{said}"
    );
    assert_eq!(
        prices("the new price, sent at once"),
        json!({"0a1b2c3d": 150, "0000abcd": 20})
    );
    say("sale 0A1B2C3D 99");
    assert_eq!(
        prices("prices.luau's item changed"),
        json!({"0a1b2c3d": 99, "0000abcd": 20})
    );
    say("sale 0a1b2c3d back");
    assert_eq!(
        prices("prices.luau's put back"),
        json!({"0a1b2c3d": 150, "0000abcd": 20})
    );
    c.emit("wallet:hello", vec![]);
    assert_eq!(
        prices("the same for a game that starts later"),
        json!({"0a1b2c3d": 150, "0000abcd": 20})
    );
    let said = say("sale nothex 5");
    assert!(said.contains("sale 0"), "a bad item is left out: {said}");
    c.close();
}

#[test]
fn a_config_from_before_game_money_still_starts_online_with_the_defaults() {
    // An update keeps a config.luau the host changed: it has no GAME_MONEY.
    let dir = fixture();
    let config = dir.path().join("resources/online/config.luau");
    let text = fs::read_to_string(&config).unwrap();
    assert!(text.contains("GAME_MONEY = {"), "GAME_MONEY moved");
    fs::write(&config, text.replace("GAME_MONEY = {", "local OLD = {")).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 8,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let _r = Resources::configured(
        crate::database::Engine::new(dir.path().join("data"), Default::default()),
        Default::default(),
        &server,
        dir.path().join("resources"),
        Admins::default(),
        Default::default(),
        true,
        move |s| l.lock().unwrap().push(s),
    );
    until("online started", || {
        lines.lock().unwrap().iter().any(|s| s.contains("online") && s.contains("started"))
    });
    let said = lines.lock().unwrap().join("\n");
    assert!(said.contains("config.luau has no GAME_MONEY"), "{said}");
    assert!(!said.contains("failed"), "{said}");
}
