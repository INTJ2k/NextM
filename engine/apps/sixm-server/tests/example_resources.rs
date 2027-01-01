use serde_json::json;
use sixm_script::{Limits, Vm};

fn start(name: &str, client: bool) -> Vm {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples").join(name);
    let source = std::fs::read_to_string(dir.join("resource.toml")).unwrap();
    let manifest: toml::Value = toml::from_str(&source).unwrap();
    let (side, limits) = if client { ("client_scripts", Limits::CLIENT) } else { ("server_scripts", Limits::SERVER) };
    let vm = Vm::new(name, limits, |_| {}).unwrap();
    vm.load("fixtures", if client { r#"
        ui = {page=function(p) page=p; return true end, notify=function(s) msg=s end}
    "# } else { r#"
        clock, x, points, zone = 0, 0, 0, 0
        function now() return clock end
        function player(id) return {id=id, zone=zone, key="test", pos={x=x,y=0,z=0}} end
        function notice(id,s) assert(id == 1); msg=s end
        function spawn_car(id,m,opt) assert(id==1 and m=="3d45e1e69ec09232" and opt.handoff); return 3 end
        function set_interval(ms,f) tick=f end
        store = {get=function(k) assert(k=="points:test"); return points end,
                 set=function(k,v) assert(k=="points:test"); points=v end}
    "# }).unwrap();
    let files = manifest[side].as_array().unwrap();
    assert!(!files.is_empty());
    for f in files {
        let file = f.as_str().unwrap();
        assert_eq!(file, if client { "client.luau" } else { "server.luau" });
        vm.load(file, &std::fs::read_to_string(dir.join(file)).unwrap()).unwrap();
    }
    assert!(vm.fire("resource_started", &[json!(name)]).is_empty());
    vm
}

fn run(vm: &Vm, command: &str, args: &[String], check: &str) {
    vm.command(command, 1, args, command).unwrap().unwrap();
    vm.load("check", check).unwrap();
}

#[test]
fn greetings_and_free_samples() {
    run(&start("hello", false), "demohello", &[], "assert(msg=='Hello from the server')");
    let vm = start("hello", true);
    vm.load("page", "assert(page.rows[1].id=='hello')").unwrap();
    assert!(vm.fire("menu_select", &[json!("hello")]).is_empty());
    vm.load("check", "assert(msg=='Hello from this screen')").unwrap();
    let shop = start("shop", false);
    run(&shop, "demoshop", &[], "assert(string.find(msg,'Free postcards'))");
    run(&shop, "demoshop", &["sky".into()], "assert(msg=='Blue skies!')");
}

#[test]
fn checkpoints_and_timeouts() {
    let vm = start("lap", false);
    run(&vm, "demolap", &[], r#"
        tick(); assert(string.find(msg,"Go 40"))
        x=40; tick(); assert(string.find(msg,"Checkpoint"))
        x=5; clock=10; tick(); assert(msg=="Lap: 10.00 seconds")
    "#);
    run(&vm, "demolap", &[], "clock=130; tick(); assert(msg=='Lap expired')");
    let vm = start("delivery", false);
    run(&vm, "demodeliver", &[], r#"
        x=59; tick(); assert(points==0)
        x=60; tick(); tick(); assert(points==1)
        clock=10
    "#);
    run(&vm, "demodeliver", &[], "x=0; clock=100; tick(); assert(points==1 and msg=='Time up')");
    run(&vm, "demodeliver", &[], "zone=1; tick(); zone=0; x=80; tick(); assert(points==1)");
}

/// The inventory's page and the keyboard (its tests/page.test.cjs), where
/// Node.js is installed.
#[test]
fn the_inventory_page_lets_you_type() {
    let test = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/phantominventory/tests/page.test.cjs");
    match std::process::Command::new("node")
        .arg("--test")
        .arg(&test)
        .output()
    {
        Ok(out) => assert!(
            out.status.success(),
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
        Err(e) => eprintln!("node not found ({e}): the page test did not run"),
    }
}

/// The game money example, with the server's net events and store faked.
fn game_money() -> Vm {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/game_money");
    let vm = Vm::new("game_money", Limits::SERVER, |_| {}).unwrap();
    vm.load("fixtures", r#"
        nets, sent, saved = {}, {}, {}
        net = {limit = function() return true end,
               on = function(n, f) nets[n] = f end,
               emit = function(id, n, a) table.insert(sent, {id = id, name = n, args = a}) end}
        function player(id) return id == 1 and {id = 1, key = "k1"} or nil end
        store = {get = function(k) return saved[k] and table.clone(saved[k]) end,
                 set = function(k, v) saved[k] = v end}
        function last() return sent[#sent] end
    "#).unwrap();
    vm.load("server.luau", &std::fs::read_to_string(dir.join("server.luau")).unwrap()).unwrap();
    vm
}

#[test]
fn the_game_money_example_books_what_the_game_does() {
    let vm = game_money();
    vm.load("hello", r#"
        nets["wallet:hello"](1)
        assert(last().name == "wallet:accounts" and last().args.cash == 500 and last().args.bank == 5000)
    "#).unwrap();
    vm.load("spend", r#"
        nets["wallet:game"](1, -200, 0, "Game")
        assert(saved["money:k1"].cash == 300 and saved["money:k1"].bank == 5000)
        nets["wallet:game"](1, -400, 0, "Game")
        assert(saved["money:k1"].cash == 0 and saved["money:k1"].bank == 4900, "the rest from the bank")
    "#).unwrap();
    vm.load("move", r#"
        nets["wallet:game"](1, 1000, -1000, "ATM")
        assert(saved["money:k1"].cash == 1000 and saved["money:k1"].bank == 3900)
    "#).unwrap();
    vm.load("earn", r#"
        nets["wallet:game"](1, 411, 0, "Game")
        assert(saved["money:k1"].cash == 1411)
        nets["wallet:game"](1, 9000, 0, "Game")
        assert(saved["money:k1"].cash == 1411, "over EARN_ONCE is refused")
        assert(last().name == "wallet:accounts" and last().args.cash == 1411, "and the balances go back")
        nets["wallet:game"](1, 1.5, 0, "Game")
        assert(saved["money:k1"].cash == 1411)
        nets["wallet:game"](2, 10, 0, "Game")
        assert(saved["money:"] == nil)
    "#).unwrap();
    vm.load("cap", r#"
        saved["money:k1"] = {cash = 19000, bank = 0}
        nets["wallet:game"](1, 3000, 0, "Game")
        assert(saved["money:k1"].cash == 20000 and saved["money:k1"].bank == 2000)
    "#).unwrap();
    vm.command("givemoney", 0, &["1".into(), "250".into()], "givemoney").unwrap().unwrap();
    vm.load("give", "assert(saved['money:k1'].bank == 2250 and last().args.bank == 2250)").unwrap();
    vm.command("givemoney", 1, &["1".into(), "250".into()], "givemoney").unwrap().unwrap();
    vm.load("players", "assert(saved['money:k1'].bank == 2250, 'console only')").unwrap();
}
