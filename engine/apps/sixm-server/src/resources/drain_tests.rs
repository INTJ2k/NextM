//! Messages taken together ([`super::drain`]): a burst that leaves nothing
//! behind takes one pass, and the scripts see what a pass per message gave.
use super::drain::MOST;
use super::*;
use larp_net::server::{Server, ServerOptions, start};

struct Setup {
    host: Host,
    budget: Arc<PlayerQueueBudget>,
    root: PathBuf,
    _server: Server,
    _rt: tokio::runtime::Runtime,
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A folder of resources with one, `drain`, whose server script is `script`.
fn folder(tag: &str, script: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("sixm-drain-{tag}-{}-{nanos}", std::process::id()));
    let dir = root.join("resources").join("drain");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("resource.toml"),
        "server_scripts = [\"server.luau\"]\n",
    )
    .unwrap();
    std::fs::write(dir.join("server.luau"), script).unwrap();
    root
}

/// A host running one resource with `script` as its server script.
fn setup(tag: &str, script: &str) -> Setup {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: (std::net::Ipv4Addr::LOCALHOST, 0).into(),
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let root = folder(tag, script);
    let mut host = Host::new(
        crate::database::Engine::new(root.join("data"), Default::default()),
        Default::default(),
        server.handle(),
        root.join("resources"),
        Admins::default(),
        Default::default(),
        false,
        Box::new(|line| println!("{line}")),
    );
    let said = host.start("drain");
    assert!(host.running.contains_key("drain"), "{said}");
    let (budget, _) = PlayerQueueBudget::new();
    Setup {
        host,
        budget,
        root,
        _server: server,
        _rt: rt,
    }
}

impl Setup {
    fn event(&self, n: usize) -> In {
        In::Event {
            from: 1,
            name: "test:ev".into(),
            args: vec![Json::from(n)],
            _queued: self.budget.reserve(1, PLAYER_QUEUE_ITEM_BYTES).unwrap(),
        }
    }

    /// The part of the rest of a pass the scripts see: due timers, then
    /// the events put off.
    fn rest(&mut self) {
        for r in self.host.running.values() {
            assert!(r.vm.tick().is_empty());
        }
        self.host.do_later();
        self.host.send_player_data();
    }

    /// As before: a pass for each message. The passes it took.
    fn one_by_one(&mut self, burst: Vec<In>) -> usize {
        let n = burst.len();
        for i in burst {
            self.host.take(i);
            self.rest();
        }
        n
    }

    /// As now: each pass takes what waits ([`Host::take_waiting`]). How many
    /// events each pass took.
    fn together(&mut self, burst: Vec<In>) -> Vec<usize> {
        let (tx, rx) = mpsc::channel();
        for i in burst {
            tx.send(i).unwrap();
        }
        let mut passes = Vec::new();
        while let Ok(i) = rx.try_recv() {
            let before = self.queued();
            assert!(!self.host.take_waiting(i, &rx));
            passes.push(before - self.queued());
            self.rest();
        }
        passes
    }

    /// The events not taken yet: each holds its place in the budget.
    fn queued(&self) -> usize {
        self.budget.charges().players.get(&1).copied().unwrap_or(0) / PLAYER_QUEUE_ITEM_BYTES
    }

    fn log(&self) -> Json {
        self.host.running["drain"].vm.eval("return log").unwrap()
    }
}

/// The handler only counts: a burst of its events is one pass, not one each,
/// and every event is heard, in order.
#[test]
fn a_burst_that_leaves_nothing_behind_is_one_pass() {
    let script = "log = {} net.on('test:ev', function(_, n) table.insert(log, n) end)";
    let mut s = setup("quiet", script);
    let burst: Vec<In> = (1..=200).map(|n| s.event(n)).collect();
    let passes = s.together(burst);
    // A busy machine may end a pass at its time limit, not at the end.
    assert!(passes.len() <= 4, "{passes:?}");
    assert_eq!(passes.iter().sum::<usize>(), 200);
    assert_eq!(s.log(), Json::from((1..=200).collect::<Vec<_>>()));
}

/// A pass takes at most [`MOST`] messages: a flood cannot keep the rest of
/// the pass from running.
#[test]
fn a_flood_still_lets_the_rest_of_the_pass_run() {
    let script = "log = {} net.on('test:ev', function(_, n) table.insert(log, n) end)";
    let mut s = setup("flood", script);
    let burst: Vec<In> = (1..=1000).map(|n| s.event(n)).collect();
    let passes = s.together(burst);
    assert!(passes.len() >= 1000usize.div_ceil(MOST), "{passes:?}");
    assert!(
        passes.iter().all(|&n| (1..=MOST).contains(&n)),
        "{passes:?}"
    );
    assert_eq!(passes.iter().sum::<usize>(), 1000);
    assert_eq!(s.log(), Json::from((1..=1000).collect::<Vec<_>>()));
}

/// Handlers that leave a timer for now, an event put off or player data to
/// send see the same as with a pass per message: those run or go before the
/// next event, every time.
#[test]
fn timers_put_off_events_and_data_keep_their_place() {
    let script = r#"
        log = {}
        register_command("mark", function(_, args) table.insert(log, "later " .. args[1]) end)
        net.on("test:ev", function(_, n)
            table.insert(log, "event " .. n)
            if n % 4 == 1 then
                set_timeout(0, function() table.insert(log, "timer " .. n) end)
            elseif n % 4 == 2 then
                execute("mark " .. n)
            elseif n % 4 == 3 then
                player_data.set(1, "n", n)
            end
        end)
    "#;
    let run = |together: bool| {
        let mut s = setup(if together { "kept-new" } else { "kept-old" }, script);
        let _ = s.host.player_data.borrow_mut().joined(1, "key");
        let burst: Vec<In> = (1..=40).map(|n| s.event(n)).collect();
        let passes = if together {
            s.together(burst).len()
        } else {
            s.one_by_one(burst)
        };
        (s.log(), passes)
    };
    let (before, passes_before) = run(false);
    let (now, passes_now) = run(true);
    assert_eq!(now, before);
    assert_eq!(passes_before, 40);
    // A timer for now (n % 4 == 1) and data to send (n % 4 == 3) end the
    // pass; the event put off runs at the end of its own message, as ever,
    // so its message (n % 4 == 2) is taken with the next, as is a quiet one
    // (n % 4 == 0): 1, then 2 and 3, 4 and 5, ... 40.
    assert!((21..40).contains(&passes_now), "{passes_now}");
    let log = now.as_array().unwrap();
    assert_eq!(
        log[..4],
        [
            Json::from("event 1"),
            Json::from("timer 1"),
            Json::from("event 2"),
            Json::from("later 2")
        ]
    );
}

/// A thread that waits a whole frame between steps (`set_timeout(0)` again
/// and again, as `Wait(0)` does) is due at every message: it runs between
/// each, as before.
#[test]
fn a_thread_waiting_a_frame_still_runs_between_events() {
    let script = r#"
        log = {}
        local function again() table.insert(log, "step") set_timeout(0, again) end
        set_timeout(0, again)
        net.on("test:ev", function(_, n) table.insert(log, n) end)
    "#;
    let mut s = setup("frame", script);
    s.rest();
    std::thread::sleep(Duration::from_millis(2));
    let burst: Vec<In> = (1..=5).map(|n| s.event(n)).collect();
    let passes = s.together(burst);
    assert_eq!(passes, [1, 1, 1, 1, 1]);
    let log = s.log();
    let log: Vec<&Json> = log.as_array().unwrap().iter().skip(1).collect();
    assert_eq!(log.len(), 10, "{log:?}");
    for (i, pair) in log.chunks(2).enumerate() {
        assert_eq!(pair, [&Json::from(i + 1), &Json::from("step")]);
    }
}

/// A `Wake` (callbacks to run), a join and a shutdown each end the pass;
/// what comes after a shutdown is left.
#[test]
fn what_needs_the_rest_of_the_pass_ends_it() {
    let script = "log = {} net.on('test:ev', function(_, n) table.insert(log, n) end)";
    let mut s = setup("ends", script);
    let (tx, rx) = mpsc::channel();
    tx.send(s.event(1)).unwrap();
    tx.send(In::Wake).unwrap();
    tx.send(s.event(2)).unwrap();
    tx.send(In::Event {
        from: 1,
        name: npcs::READY.into(),
        args: vec![],
        _queued: s.budget.reserve(1, 1).unwrap(),
    })
    .unwrap();
    tx.send(s.event(3)).unwrap();
    let (done, settled) = mpsc::channel();
    tx.send(In::Settle(done)).unwrap();
    tx.send(s.event(4)).unwrap();
    let first = rx.try_recv().unwrap();
    assert!(!s.host.take_waiting(first, &rx));
    assert_eq!(s.log(), Json::from(vec![1]));
    let next = rx.try_recv().unwrap();
    assert!(!s.host.take_waiting(next, &rx));
    assert_eq!(s.log(), Json::from(vec![1, 2]));
    let next = rx.try_recv().unwrap();
    assert!(s.host.take_waiting(next, &rx), "the shutdown was taken");
    assert_eq!(s.log(), Json::from(vec![1, 2, 3]));
    assert!(settled.recv_timeout(Duration::from_secs(5)).is_ok());
    assert!(
        matches!(rx.try_recv(), Ok(In::Event { .. })),
        "the event after it is left"
    );
}

/// The resources' thread itself: a player's burst of events, each odd one
/// leaving a timer for now, is heard in order, each timer right after its
/// event, as with a pass per event.
#[test]
fn a_players_burst_keeps_its_order_on_the_thread() {
    let script = r#"
        log = {}
        net.on("test:ev", function(_, n)
            table.insert(log, n)
            if n % 2 == 1 then set_timeout(0, function() table.insert(log, -n) end) end
        end)
        register_command("drainlog", function() print("LOG:" .. json.encode(log)) end, {restricted = true})
    "#;
    let root = folder("thread", script);
    let rt = tokio::runtime::Runtime::new().unwrap();
    // No limit on the player's events: all of the burst is to come in.
    let options = ServerOptions {
        bind: (std::net::Ipv4Addr::LOCALHOST, 0).into(),
        event_limit: None,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = lines.clone();
    let r = Resources::start(
        &server,
        root.join("resources"),
        Admins::default(),
        move |l| sink.lock().unwrap().push(l),
    );
    let client = larp_net::Client::connect(
        &server.addr.to_string(),
        "burst",
        larp_net::Identity::generate().unwrap(),
    )
    .unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while server.players().is_empty() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!server.players().is_empty(), "joined");
    for n in 1..=60 {
        client.emit("test:ev", vec![Json::from(n)]);
    }
    let want: Vec<i64> = (1..=60)
        .flat_map(|n| if n % 2 == 1 { vec![n, -n] } else { vec![n] })
        .collect();
    let until = Instant::now() + Duration::from_secs(10);
    let got = loop {
        r.console("drainlog");
        let last = lines
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find_map(|l| l.split_once("LOG:").map(|(_, v)| v.to_owned()));
        let got: Vec<i64> = last
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default();
        if got.len() >= want.len() || Instant::now() > until {
            break got;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(got, want);
    assert!(r.settle(Duration::from_secs(5)));
    drop((client, r, server));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_scripted_ped_update_reaches_the_sampler_before_the_next_message() {
    let mut s = setup(
        "sync",
        r#"
        net.on("test:ev", function()
            world_ped.create({model="0c612b03bf8bde40",x=1,y=2,z=3})
        end)
    "#,
    );
    s.host.world_peds.borrow_mut().ready(1);
    assert!(s.host.quiet());
    s.host.take(s.event(1));
    assert!(!s.host.quiet());
    s.host.sample_world_peds();
    assert!(s.host.quiet());
}
