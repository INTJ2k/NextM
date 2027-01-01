//! Exercise Online through a separate server resource and disposable players.
use super::*;
use std::fs;

mod trades;

fn fixture(consumer: &str) -> OwnedTempDir {
    let dir = OwnedTempDir::new("online-garage");
    let root = dir.path().join("resources");
    for (name, text) in crate::config::ONLINE {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let shop = root.join("shop");
    fs::create_dir(&shop).unwrap();
    fs::write(
        shop.join("resource.toml"),
        "server_scripts = [\"shop.luau\"]",
    )
    .unwrap();
    fs::write(shop.join("shop.luau"), consumer).unwrap();
    let owner = Identity::load_or_create(&dir.path().join("first.key"))
        .unwrap()
        .public_hex();
    let seed = json!({"legacy_count":1,"legacy_id":"shop","legacy:1":{
        "owner":owner,"cash":41000,"xp":0,"daily":{},
        "cars":[{"model":"9132b1fa6b156c7c","name":"emerus","paid":35001,"looks":{"paint":42}}]
    },"dealers":[{"name":"Temporary","x":1,"y":2,"z":3}]});
    fs::write(root.join("online/store.json"), seed.to_string()).unwrap();
    dir
}

fn run_shop(
    dir: &OwnedTempDir,
    test: impl FnOnce(&dyn Fn(&str) -> Client, Client, Client, &dyn Fn(&str) -> String),
) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: (std::net::Ipv4Addr::LOCALHOST, 0).into(),
        max_players: 8,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = lines.clone();
    let resources = Resources::configured(
        crate::database::Engine::new(dir.path().join("data"), Default::default()),
        Default::default(),
        &server,
        dir.path().join("resources"),
        Admins::default(),
        Default::default(),
        true,
        move |line| log.lock().unwrap().push(line),
    );
    let connect = |name: &str| {
        let identity = Identity::load_or_create(&dir.path().join(format!("{name}.key"))).unwrap();
        let client = Client::connect(&server.addr.to_string(), name, identity).unwrap();
        until("joined", || client.view().id.is_some());
        client.emit("online:hello", vec![]);
        until("wallet ready", || {
            client
                .events()
                .iter()
                .any(|ev| matches!(ev, Event::Script { name, .. } if name == "wallet:balance"))
        });
        client
    };
    let first = connect("first");
    let other = connect("other");
    let ask = |command: &str| {
        lines.lock().unwrap().clear();
        resources.console(command);
        lines.lock().unwrap().join("\n")
    };
    test(&connect, first, other, &ask);
}

#[test]
fn online_garage_reads_are_copies() {
    let dir = fixture(
        r#"
        register_command("inspectshop", function(_, args)
            local id, other = tonumber(args[1]), tonumber(args[2])
            local function read(name, ...)
                local value, why = call("online", name, ...)
                assert(value, why)
                return value
            end
            local catalog = read("dealer_catalog")
            local price = catalog[1].price
            assert(#catalog > 1 and price > 0 and catalog[1].model and catalog[1].cat)
            catalog[1].price = -1
            assert(read("dealer_catalog")[1].price == price)
            local rules = read("dealer_rules")
            assert(rules.radius == 60)
            if args[3] == "saved" then
                assert(#rules.locations == 1 and rules.locations[1].name == "Temporary")
                rules.locations[1].x = 99
                assert(read("dealer_rules").locations[1].x == 1)
            elseif args[3] == "empty" then
                assert(#rules.locations == 0 and rules.buy_anywhere)
            else
                assert(#rules.locations > 1 and not rules.buy_anywhere)
            end
            local cars = read("garage_cars", id)
            assert(#cars == 1 and cars[1].name == "emerus" and cars[1].paid == 35001)
            assert(not cars[1].owner and not cars[1].looks and not cars[1].key)
            cars[1].paid = 0
            assert(read("garage_cars", id)[1].paid == 35001)
            assert(#read("garage_cars", other) == 0)
            local missing, reason = call("online", "garage_cars", 0)
            assert(missing == nil and reason == "unavailable")
            print("snapshots ok")
        end)
    "#,
    );
    run_shop(&dir, |_, first, other, ask| {
        let ids = format!("{} {}", first.view().id.unwrap(), other.view().id.unwrap());
        for (cmd, mode) in [
            ("", "saved"),
            ("dealer remove Temporary", "empty"),
            ("dealer reset", "default"),
        ] {
            if !cmd.is_empty() {
                ask(cmd);
            }
            let result = ask(&format!("inspectshop {ids} {mode}"));
            assert!(result.contains("snapshots ok"), "{mode}: {result}");
        }
    });
}
