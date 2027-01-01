//! The default chat resource, run for real: its server script in this
//! host with a live server and clients, its client script in a VM with the
//! game's functions stood in for.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use larp_net::server::{ServerOptions, start};
use larp_net::{Client, Event, Identity, PlayerState};
use serde_json::json;

use super::*;

#[test]
fn player_queue_budget_is_bounded_and_released() {
    let (budget, _) = PlayerQueueBudget::new();
    assert!(budget.reserve(0, usize::MAX).is_none());
    let permits: Vec<_> = (0..15).map(|id| budget.reserve(id, PLAYER_SHARE).unwrap()).collect();
    assert!(budget.reserve(17, FIRST_ITEM + 1).is_none());
    let first: Vec<_> = (100..356).map(|id| budget.reserve(id, FIRST_ITEM).unwrap()).collect();
    assert_eq!(budget.charges().total, PLAYER_QUEUE_BYTES);
    assert!(budget.reserve(17, 1).is_none());
    drop(first);
    drop(permits);
    assert_eq!(budget.charges().total, 0);
    assert!(budget.charges().players.is_empty());
    assert!(budget.reserve(17, 1).is_some());
}

#[test]
fn one_players_full_queue_still_serves_another() {
    let (player_queue, warnings) = PlayerQueueBudget::new();
    let (tx, rx) = mpsc::channel();
    let scripts = ToThread { tx, player_queue, pending_wanted: Mutex::default(), connecting: Default::default(), admitted: Default::default() };
    let name = "chat:message";
    let args = vec![json!("hello")];
    let charge = event_queue_bytes(name, &args);
    let held = scripts.player_queue.reserve(1, PLAYER_SHARE - charge).unwrap();
    scripts.event(1, name.into(), args.clone());
    scripts.session_command(1, 1, "first".into());
    scripts.session_command(1, 2, "reconnect".into());
    scripts.event(2, name.into(), args);
    scripts.session_command(2, 3, "normal".into());
    assert_eq!(warnings.try_iter().collect::<Vec<_>>(), [1]);
    assert!(matches!(rx.try_recv(), Ok(In::Event { from: 1, .. })));
    assert!(matches!(rx.try_recv(), Ok(In::Event { from: 2, .. })));
    assert!(matches!(rx.try_recv(), Ok(In::Command { from: 2, .. })));
    assert!(rx.try_recv().is_err());
    drop(held);
    assert_eq!(scripts.player_queue.charges().total, 0);
    drop(rx);
    scripts.session_command(2, 3, "closed".into());
    assert_eq!(scripts.player_queue.charges().total, 0);
}

/// A join turned away at the scripts' queue was never seen there: its end
/// is not told. One that got in is told once.
#[test]
fn only_joins_the_thread_took_have_their_end_told() {
    let (player_queue, _) = PlayerQueueBudget::new();
    let (tx, rx) = mpsc::channel();
    let scripts = ToThread { tx, player_queue, pending_wanted: Mutex::default(), connecting: Default::default(), admitted: Default::default() };
    let who = |attempt| larp_net::server::Joining { attempt, name: "p".into(), key: None, fluxer: None };
    let mut answers = Vec::new();
    for n in 1..=connecting::MOST_QUEUED as u32 + 1 {
        let (verdict, answer) = tokio::sync::oneshot::channel();
        scripts.connecting(who(n), verdict);
        answers.push(answer);
    }
    let busy = answers.pop().unwrap().try_recv();
    assert_eq!(busy, Ok(Err(connecting::BUSY.into())), "the queue is full");
    let queued: Vec<_> = rx.try_iter().collect();
    assert_eq!(queued.len(), connecting::MOST_QUEUED);
    scripts.connect_ended(connecting::MOST_QUEUED as u32 + 1);
    assert!(rx.try_recv().is_err(), "never taken: no end told");
    scripts.connect_ended(1);
    assert!(matches!(rx.try_recv(), Ok(In::ConnectEnded(1))));
    scripts.connect_ended(1);
    assert!(rx.try_recv().is_err(), "told once");
    let p = larp_net::PlayerInfo { id: 5, name: "p".into(), key: "k5".into(), fluxer: None };
    scripts.joined_after(&p, Some(2));
    assert!(matches!(rx.try_recv(), Ok(In::Joined(_, Some(2)))));
    scripts.joined_after(&p, Some(999));
    assert!(matches!(rx.try_recv(), Ok(In::Joined(_, None))), "a join the thread never had has no number");
}

#[test]
fn retired_guest_work_stays_charged_until_dropped() {
    let (budget, _) = PlayerQueueBudget::new();
    let mut held = Vec::new();
    for id in 0..7 {
        budget.charges().guests.insert(id);
        held.push(budget.reserve(id, PLAYER_SHARE).unwrap());
        budget.charges().guests.remove(&id);
    }
    budget.charges().guests.insert(8);
    held.push(budget.reserve(8, PLAYER_SHARE / 2).unwrap());
    budget.charges().guests.insert(9);
    assert!(budget.reserve(9, FIRST_ITEM + 1).is_none());
    assert!(budget.reserve(9, 1).is_some());
    assert!(budget.reserve(10, 1).is_some());
    drop(held);
    assert!(budget.reserve(9, 1).is_some());
}

#[test]
fn unknown_event_logs_are_escaped_and_sampled() {
    assert_eq!(log_event_name("forged\nline"), "\"forged\\nline\"");
    let now = Instant::now();
    let mut sample = UnknownEventLog::new(now);
    for _ in 0..UNKNOWN_EVENT_LOG_BURST {
        assert_eq!(sample.sample(now), (true, None));
    }
    assert_eq!(sample.sample(now), (false, None));
    assert_eq!(sample.sample(now + UNKNOWN_EVENT_LOG_WINDOW), (true, Some(1)));
}

#[test]
fn door_policy_reaches_late_join_and_clears_on_stop() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    server.set_world(|w| w.empty_world = true);
    let dir = std::env::temp_dir().join(format!("sixm-doors-{}-{}", std::process::id(), server.addr.port()));
    std::fs::create_dir(&dir).unwrap();
    let resource = dir.join("building");
    std::fs::create_dir(&resource).unwrap();
    std::fs::write(resource.join("resource.toml"), r#"server_scripts = ["server.luau"]"#).unwrap();
    std::fs::write(resource.join("server.luau"), "SixM.SetDoorLocked('6812ab5a722ab8ad', true)").unwrap();
    let host = Resources::start(&server, dir.clone(), Admins::default(), |line| println!("{line}"));
    assert!(host.console("resources").contains("building"));
    let client = Client::connect(&server.addr.to_string(), "alice", Identity::generate().unwrap()).unwrap();
    let received = |expected: Json| {
        let until = Instant::now() + Duration::from_secs(4);
        while Instant::now() < until {
            if wait(&client, 50).iter().any(|e| matches!(e, Event::Script { name, args }
                if name == "sixm:doors1" && args.first() == Some(&expected))) { return true; }
        }
        false
    };
    assert!(received(json!({"6812ab5a722ab8ad":true})));
    host.console("stop building");
    assert!(received(json!({})));
    drop(client);
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_fivem_resource_starts_and_stops_another() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let dir = std::env::temp_dir().join(format!("sixm-startres-{}-{}", std::process::id(), server.addr.port()));
    std::fs::create_dir(&dir).unwrap();
    let worker = dir.join("worker");
    std::fs::create_dir(&worker).unwrap();
    std::fs::write(worker.join("resource.toml"), "server_scripts = [\"server.luau\"]\nautostart = false").unwrap();
    std::fs::write(worker.join("server.luau"), "").unwrap();
    let panel = dir.join("panel");
    std::fs::create_dir(&panel).unwrap();
    std::fs::write(panel.join("fxmanifest.lua"), "fx_version 'cerulean'\ngame 'gta5'\nserver_script 'server.lua'").unwrap();
    std::fs::write(
        panel.join("server.lua"),
        r#"
        local function say(...) local t = {} for i, v in ipairs({...}) do t[i] = tostring(v) end print("panel: " .. table.concat(t, " ")) end
        RegisterCommand("up", function() say("up", StartResource("worker"), GetResourceState("worker")) end, true)
        RegisterCommand("down", function() say("down", StopResource("worker")) end, true)
        RegisterCommand("odd", function()
            say("odd", StartResource("nothere"), StartResource("worker; quit"), StartResource(5), StopResource("nothere"),
                GetResourceState("nothere"), StartResource("panel"))
        end, true)
        "#,
    )
    .unwrap();
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let log = lines.clone();
    let host = Resources::start(&server, dir.clone(), Admins::default(), move |line| log.lock().unwrap().push(line.to_owned()));
    let said = |what: &str| {
        let until = Instant::now() + Duration::from_secs(4);
        while Instant::now() < until {
            if let Some(l) = lines.lock().unwrap().iter().find(|l| l.contains(what)) {
                return l.clone();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("no line with {what}: {:?}", lines.lock().unwrap());
    };
    let running = |name: &str| host.console("resources").lines().any(|l| l.trim_start().starts_with(&format!("{name} ")) && l.contains("running"));
    assert!(running("panel") && !running("worker"));
    host.console("odd");
    // Not installed, not a name, not a string, not running, and itself: refused, nothing run.
    assert!(said("panel: odd").ends_with("odd false false false false missing false"), "{}", said("panel: odd"));
    host.console("up");
    // Installed but stopped when asked; it starts after the call.
    assert!(said("panel: up").ends_with("up true stopped"), "{}", said("panel: up"));
    let until = Instant::now() + Duration::from_secs(4);
    while !running("worker") && Instant::now() < until { std::thread::sleep(Duration::from_millis(20)); }
    assert!(running("worker"));
    host.console("down");
    assert!(said("panel: down").ends_with("down true"));
    let until = Instant::now() + Duration::from_secs(4);
    while running("worker") && Instant::now() < until { std::thread::sleep(Duration::from_millis(20)); }
    assert!(!running("worker"));
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn door_open_policy_reaches_late_join_and_clears_on_stop() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    server.set_world(|w| w.empty_world = true);
    let dir = std::env::temp_dir().join(format!("sixm-doors-open-{}-{}", std::process::id(), server.addr.port()));
    std::fs::create_dir(&dir).unwrap();
    let resource = dir.join("gate");
    std::fs::create_dir(&resource).unwrap();
    std::fs::write(resource.join("resource.toml"), r#"server_scripts = ["server.luau"]"#).unwrap();
    std::fs::write(resource.join("server.luau"), "SixM.SetDoorOpen('6812ab5a722ab8ad', 1.0)").unwrap();
    let host = Resources::start(&server, dir.clone(), Admins::default(), |line| println!("{line}"));
    assert!(host.console("resources").contains("gate"));
    let client = Client::connect(&server.addr.to_string(), "alice", Identity::generate().unwrap()).unwrap();
    let received = |expected: Json| {
        let until = Instant::now() + Duration::from_secs(4);
        while Instant::now() < until {
            if wait(&client, 50).iter().any(|e| matches!(e, Event::Script { name, args }
                if name == "sixm:doors_open1" && args.first() == Some(&expected))) { return true; }
        }
        false
    };
    assert!(received(json!({"6812ab5a722ab8ad": 1.0})));
    host.console("stop gate");
    assert!(received(json!({})));
    drop(client);
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}
fn shipped() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources")
}

fn wait(c: &Client, ms: u64) -> Vec<Event> {
    let until = Instant::now() + Duration::from_millis(ms);
    let mut out = Vec::new();
    while Instant::now() < until {
        out.extend(c.events());
        std::thread::sleep(Duration::from_millis(10));
    }
    out
}

/// `c`'s events until one `found` it, 20 s at most.
fn wait_until(c: &Client, found: impl Fn(&Event) -> bool) -> Vec<Event> {
    let until = Instant::now() + Duration::from_secs(20);
    let mut out = Vec::new();
    while Instant::now() < until && !out.iter().any(&found) {
        out.extend(c.events());
        std::thread::sleep(Duration::from_millis(10));
    }
    out
}

/// `c`'s events until bundle `name` came, 20 s at most.
fn bundle_events(c: &Client, name: &str) -> Vec<Event> {
    let until = Instant::now() + Duration::from_secs(20);
    let mut out = Vec::new();
    while Instant::now() < until && !out.iter().any(|e| matches!(e, Event::Bundle(b) if b.name == name)) {
        out.extend(c.events());
        std::thread::sleep(Duration::from_millis(10));
    }
    out
}

/// `c`'s events until `done` holds for all of them so far, 20 s at most.
fn events_until(c: &Client, done: impl Fn(&[Event]) -> bool) -> Vec<Event> {
    let until = Instant::now() + Duration::from_secs(20);
    let mut out = Vec::new();
    while Instant::now() < until && !done(&out) {
        out.extend(c.events());
        std::thread::sleep(Duration::from_millis(10));
    }
    out
}

/// `c`'s player id, once the server has given it, 20 s at most. The events that come meanwhile are dropped,
/// as `wait` drops them.
fn joined(c: &Client) -> u32 {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        c.events();
        if let Some(id) = c.view().id { return id; }
        assert!(Instant::now() < until, "no player id within 20 s: {}", c.view().status);
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The chat lines (`chat:add`) among `events`: (kind, author, text).
fn said(events: &[Event]) -> Vec<(String, String, String)> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Script { name, args } if name == "chat:add" => {
                let m = &args[0];
                Some((m["kind"].as_str()?.to_owned(), m["author"].as_str().unwrap_or("").to_owned(), m["text"].as_str()?.to_owned()))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_chat_resource_routes_lines() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = log.clone();
    let resources = Resources::start(&server, shipped(), Admins::default(), move |line| l.lock().unwrap().push(line));
    assert!(resources.console("resources").contains("chat 1.10: running, sent to players"), "{}", resources.console("resources"));
    let addr = server.addr.to_string();

    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    let e = wait_until(&a, |e| matches!(e, Event::Script { name, .. } if name == "chat:suggestions"));
    assert!(e.iter().any(|e| matches!(e, Event::Resources(r) if r.iter().any(|r| r.name == "chat"))), "told to run chat: {e:?}");
    let sugg = e.iter().find_map(|e| match e {
        Event::Script { name, args } if name == "chat:suggestions" => Some(args[0].clone()),
        _ => None,
    });
    let sugg = sugg.expect("suggestions at join");
    let names: Vec<&str> = sugg.as_array().unwrap().iter().filter_map(|s| s["name"].as_str()).collect();
    assert!(names.contains(&"me") && names.contains(&"w") && !names.contains(&"say"), "the restricted /say is not suggested: {names:?}");
    // /help <command> has something to say for every one of them.
    let bare: Vec<&str> = sugg.as_array().unwrap().iter()
        .filter(|s| s["usage"].as_str().is_none_or(str::is_empty) || s["details"].as_array().is_none_or(Vec::is_empty))
        .filter_map(|s| s["name"].as_str()).collect();
    assert!(bare.is_empty(), "every command says how it is typed and what its values mean: {bare:?}");

    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    let c = Client::connect(&addr, "carol", Identity::generate().unwrap()).unwrap();
    let ib = joined(&b);
    joined(&c);
    // The chat tells everyone that they joined: read here, not among the lines compared below.
    let mut told = 0;
    until("bob and carol joined", || {
        told += said(&a.events()).iter().filter(|l| l.2 == "bob joined" || l.2 == "carol joined").count();
        told == 2
    });
    for (cl, x) in [(&a, 0.0), (&b, 10.0), (&c, 500.0)] {
        cl.send_state(PlayerState { seq: 1, pos: [x, 0.0, 0.0], ..PlayerState::default() });
    }
    std::thread::sleep(Duration::from_millis(300));
    a.events();
    b.events();
    c.events();

    a.emit("chat:message", vec![json!("  hello\u{7} all  ")]);
    a.command("me waves");
    a.command("l close by");
    a.command(&format!("w #{ib} just you"));
    let (la, lb, lc) = (said(&wait(&a, 500)), said(&wait(&b, 10)), said(&wait(&c, 10)));
    let all = ("say".to_owned(), "alice".to_owned(), "hello all".to_owned());
    let me = ("me".to_owned(), "alice".to_owned(), "waves".to_owned());
    let near = ("near".to_owned(), "alice".to_owned(), "close by".to_owned());
    let whisper = ("whisper".to_owned(), "alice".to_owned(), "just you".to_owned());
    assert_eq!(lb, vec![all.clone(), me.clone(), near.clone(), whisper.clone()]);
    assert_eq!(la, lb, "the sender sees its own lines");
    assert_eq!(lc, vec![all, me], "carol is far, and not whispered to");

    // b answers with /r; a sees it.
    b.command("r got it");
    assert!(said(&wait(&a, 400)).contains(&("whisper".to_owned(), "bob".to_owned(), "got it".to_owned())));

    // A burst past the limit: five pass (one was used above), then a line.
    for i in 0..8 {
        c.emit("chat:message", vec![json!(format!("line {i}"))]);
    }
    let lc = said(&wait(&c, 500));
    assert_eq!(lc.iter().filter(|l| l.0 == "say").count(), 5, "{lc:?}");
    assert!(lc.iter().any(|l| l.0 == "system" && l.2.contains("too fast")));

    // Not for players: /say (restricted). For the console: yes.
    c.command("say hi");
    assert!(wait(&c, 300).iter().any(|e| matches!(e, Event::Notice(t) if t.contains("admin"))));
    assert_eq!(resources.console("say from the console"), "");
    assert!(said(&wait(&a, 300)).contains(&("server".to_owned(), "server".to_owned(), "from the console".to_owned())));
    c.command("nothing here");
    assert!(wait(&c, 300).iter().any(|e| matches!(e, Event::Notice(t) if t.contains("unknown command /nothing"))));

    // A leave is said.
    drop(c);
    std::thread::sleep(Duration::from_millis(200));
    assert!(said(&wait(&a, 1500)).iter().any(|l| l.2 == "carol left"));

    // A restart sends the same files again: nothing changes for players.
    assert!(resources.console("restart chat").contains("restarted"));
    assert!(!wait(&a, 300).iter().any(|e| matches!(e, Event::Started(_))));
    assert!(resources.console("stop chat").contains("stopped"));
    assert!(wait(&a, 300).contains(&Event::Stopped("chat".into())));
    drop((a, b, server));
}

#[test]
fn voice_resource_controls_range_and_live_start_stop() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let opts = ServerOptions { bind:"127.0.0.1:0".parse().unwrap(), max_players:8, ..Default::default() };
    let server = rt.block_on(start(opts, |_| {})).unwrap();
    let host = Resources::start(&server, shipped(), Admins::default(), |l| eprintln!("{l}"));
    assert!(host.console("resources").contains("voice 1.13: running, sent to players"));
    let join = |name, x| {
        let c = Client::connect(&server.addr.to_string(), name, Identity::generate().unwrap()).unwrap();
        let events = wait(&c, 350);
        assert!(events.iter().any(|e|matches!(e, Event::Resources(r) if r.iter().any(|r|r.name=="voice"))));
        c.send_state(PlayerState { seq:1, pos:[x,0.0,0.0], ..PlayerState::default() });
        c
    };
    let (a, b) = (join("voice talker", 0.0), join("voice listener", 10.0));
    let _ = wait(&b, 350);
    a.command("voicerange whisper");
    let notices = wait(&a, 350);
    assert!(notices.iter().any(|e|matches!(e, Event::Notice(t) if t.contains("whisper (8 m)"))));
    a.send_voice(1, vec![0x61, 128]);
    let _ = wait(&b, 250);
    assert!(b.take_voice().is_empty());
    a.command("voicerange shout");
    let notices = wait(&a, 350);
    assert!(notices.iter().any(|e|matches!(e, Event::Notice(t) if t.contains("shout (60 m)"))));
    a.send_voice(2, vec![0x61, 128]);
    let _ = wait(&b, 350);
    assert_eq!(b.take_voice().len(), 1);
    assert!(host.console("stop voice").contains("stopped"));
    a.send_voice(3, vec![0x61, 128]);
    let events = wait(&b, 350);
    assert!(events.contains(&Event::Stopped("voice".into())));
    assert!(b.take_voice().is_empty());
    assert!(host.console("start voice").contains("started"));
    let events = wait(&b, 350);
    assert!(events.iter().any(|e|matches!(e, Event::Started(r) if r.name=="voice")));
    a.send_voice(4, vec![0x61, 128]);
    let _ = wait(&b, 350);
    assert_eq!(b.take_voice().len(), 1);
}

#[test]
fn voice_resource_staff_mute_holds_across_a_rejoin_until_lifted() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let opts = ServerOptions { bind:"127.0.0.1:0".parse().unwrap(), max_players:8, ..Default::default() };
    let server = rt.block_on(start(opts, |_| {})).unwrap();
    let host = Resources::start(&server, shipped(), Admins::default(), |l| eprintln!("{l}"));
    let addr = server.addr.to_string();
    let join = |name, key: &Identity, x| {
        let c = Client::connect(&addr, name, Identity::from_pkcs8(key.pkcs8()).unwrap()).unwrap();
        // A loaded runner may take a while to send the resource list.
        let events = wait_until(&c, |e| matches!(e, Event::Resources(r) if r.iter().any(|r|r.name=="voice")));
        assert!(events.iter().any(|e|matches!(e, Event::Resources(r) if r.iter().any(|r|r.name=="voice"))));
        c.send_state(PlayerState { seq:1, pos:[x,0.0,0.0], ..PlayerState::default() });
        c
    };
    let (loud_key, quiet_key) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (a, b) = (join("loud talker", &loud_key, 0.0), join("listener", &quiet_key, 10.0));
    let _ = wait(&b, 350);
    let a_id = joined(&a);
    // A player is no staff: the command is restricted.
    b.command(&format!("voicemute #{a_id}"));
    let _ = wait(&b, 350);
    assert!(!server.handle().voice_silenced(a_id));
    host.console(&format!("voicemute #{a_id} shouting in the lobby"));
    let told = wait_until(&a, |e| matches!(e, Event::Notice(t) if t.contains("nobody hears you")));
    assert!(told.iter().any(|e| matches!(e, Event::Notice(t) if t.contains("nobody hears you (shouting in the lobby)"))), "{told:?}");
    assert!(server.handle().voice_silenced(a_id));
    a.send_voice(1, vec![0x61, 128]);
    let _ = wait(&b, 350);
    assert!(b.take_voice().is_empty(), "muted for everyone");
    // Leaving and coming back doesn't lift it.
    drop(a);
    std::thread::sleep(Duration::from_millis(300));
    let a = join("loud talker", &loud_key, 0.0);
    let a_id = joined(&a);
    let _ = wait(&a, 300);
    let until = Instant::now() + Duration::from_secs(10);
    while !server.handle().voice_silenced(a_id) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(server.handle().voice_silenced(a_id), "kept by the key");
    host.console(&format!("voiceunmute #{a_id}"));
    let told = wait_until(&a, |e| matches!(e, Event::Notice(t) if t.contains("heard again")));
    assert!(told.iter().any(|e| matches!(e, Event::Notice(t) if t.contains("heard again"))), "{told:?}");
    a.send_voice(2, vec![0x61, 128]);
    let until = Instant::now() + Duration::from_secs(10);
    let mut heard = Vec::new();
    while heard.is_empty() && Instant::now() < until {
        b.events();
        heard = b.take_voice();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(heard.len(), 1, "heard again");
}

#[test]
fn voice_resource_reports_mutes_to_target_and_voicemutes() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let opts = ServerOptions { bind:"127.0.0.1:0".parse().unwrap(), max_players:8, ..Default::default() };
    let server = rt.block_on(start(opts, |_| {})).unwrap();
    let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = log.clone();
    let host = Resources::start(&server, shipped(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let join = |name| {
        let c = Client::connect(&server.addr.to_string(), name, Identity::generate().unwrap()).unwrap();
        until("joined", || c.view().id.is_some());
        let _ = wait(&c, 250);
        c
    };
    let (a, b) = (join("alice"), join("bob"));
    let (a_id, b_id) = (a.view().id.unwrap(), b.view().id.unwrap());
    a.emit("voice:mutes", vec![json!([b_id, a_id, 999999, 1_000_000_000_000.0])]);
    let b_events = wait(&b, 350);
    assert!(b_events.iter().any(|e| matches!(e, Event::Notice(t) if t.contains("alice") && t.contains("muted you"))));
    b.command(&format!("voicemutes {b_id}"));
    let b_list = wait(&b, 350);
    assert!(b_list.iter().any(|e| matches!(e, Event::Notice(t) if t.contains("Only admins can use /voicemutes."))));
    let _ = host.console(&format!("voicemutes {b_id}"));
    assert!(log.lock().unwrap().iter().any(|t| t.contains("is muted by: alice")));
    a.emit("voice:mutes", vec![json!([])]);
    let b_events = wait(&b, 350);
    assert!(b_events.iter().any(|e| matches!(e, Event::Notice(t) if t.contains("alice") && t.contains("unmuted you"))));
    let _ = host.console("voicemutes");
    assert!(log.lock().unwrap().iter().any(|t| t.contains("No active voice mutes.")));
    a.emit("voice:mutes", vec![json!([b_id])]);
    a.emit("voice:mutes", vec![json!([])]);
    a.emit("voice:mutes", vec![json!([b_id])]);
    let b_events = wait(&b, 350);
    assert!(b_events.iter().any(|e| matches!(e, Event::Notice(t) if t.contains("alice") && t.contains("muted you"))));
    let _ = host.console(&format!("voicemutes {b_id}"));
    assert!(log.lock().unwrap().iter().any(|t| t.contains("is muted by: alice")));
    let _ = host.console("voicemutes 1000000000000");
    assert!(log.lock().unwrap().iter().any(|t| t.contains("Usage: /voicemutes [id]")));
}

/// The voice client script sends the player's mute list to the server with
/// the game's `net.emit` (there is no `emit_server`), once per change.
#[test]
fn voice_client_sends_its_mute_list_with_net_emit() {
    let vm = sixm_script::Vm::new("voice", sixm_script::Limits::CLIENT, |l| eprintln!("{l}")).unwrap();
    vm.load("fake.luau", r#"
        sent = {}
        ids = { 7, 9 }
        voice = { mutes = function() return ids end }
        net = net or {}
        net.emit = function(name, list) sent[#sent + 1] = name .. ":" .. table.concat(list, ",") end
        set_interval = function(_, f) tick = f return 1 end
    "#).unwrap();
    vm.load("client.luau", &std::fs::read_to_string(shipped().join("voice/client.luau")).unwrap()).unwrap();
    let errors = vm.fire("resource_started", &[]);
    assert!(errors.is_empty(), "{errors:?}");
    vm.load("poll.luau", "tick() tick() ids = { 7 } tick() ids = {} tick()").unwrap();
    vm.load("check.luau", r#"assert(table.concat(sent, "|") == "voice:mutes:7,9|voice:mutes:7|voice:mutes:", table.concat(sent, "|"))"#).unwrap();
}

/// Another resource puts players on a voice channel by event; a player's
/// client cannot, and stopping voice clears the channels.
#[test]
fn another_resource_joins_players_to_voice_channels() {
    let root = std::env::temp_dir().join(format!("sixm-voice-channels-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("voice")).unwrap();
    std::fs::create_dir_all(root.join("radio")).unwrap();
    for file in ["resource.toml", "server.luau", "client.luau"] {
        std::fs::copy(shipped().join("voice").join(file), root.join("voice").join(file)).unwrap();
    }
    std::fs::write(root.join("radio/resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    let script = "register_command(\"tune\", function(src, args) emit(\"voice:join\", src, tonumber(args[1])) end)\n\
        register_command(\"untune\", function(src, args) emit(\"voice:leave\", src, tonumber(args[1])) end)\n";
    std::fs::write(root.join("radio/server.luau"), script).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = log.clone();
    let host = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    assert!(host.console("resources").contains("radio") && host.console("resources").contains("voice"));
    let join = |name: &str, x: f32| {
        let c = Client::connect(&server.addr.to_string(), name, Identity::generate().unwrap()).unwrap();
        until("joined", || c.view().id.is_some());
        c.send_state(PlayerState { seq: 1, pos: [x, 0.0, 0.0], ..PlayerState::default() });
        c
    };
    let (talker, far, near) = (join("talker", 0.0), join("far", 100.0), join("near", 5.0));
    let handle = server.handle();
    let id = |c: &Client| c.view().id.unwrap();
    until("positions", || [&talker, &far, &near].iter().all(|c| handle.player(id(c)).is_some_and(|p| p.1.is_some())));
    // Waits for `near`, who is always in range, to hear the frame sent after `seq`.
    let heard_by_near = |seq: u32| {
        talker.send_voice(seq, vec![0x61, 128]);
        until("near hears", || near.view().voice.iter().any(|v| v.1 == seq));
        near.take_voice();
    };

    // A player's client cannot put itself on a channel: only scripts' `emit` reaches the handler.
    far.emit("voice:join", vec![json!(id(&far)), json!(1)]);
    until("the event is dropped", || log.lock().unwrap().iter().any(|l| l.contains("sent event \"voice:join\"")));
    talker.command("tune 1");
    heard_by_near(1);
    assert!(far.take_voice().is_empty(), "the client's own join did nothing");

    // A resource's join does.
    far.command("tune 1");
    until("far on the channel", || { talker.send_voice(2, vec![0x61, 128]); std::thread::sleep(Duration::from_millis(20)); !far.view().voice.is_empty() });
    far.take_voice();
    // Not a channel they did not join, nor after they leave.
    far.command("untune 1");
    let mut seq = 10;
    until("far off the channel", || {
        far.take_voice();
        seq += 1;
        heard_by_near(seq);
        far.take_voice().is_empty()
    });

    // Stopping voice clears the channels: after a restart they are not on one.
    far.command("tune 1");
    until("far on again", || { talker.send_voice(4, vec![0x61, 128]); std::thread::sleep(Duration::from_millis(20)); !far.view().voice.is_empty() });
    assert!(host.console("restart voice").contains("restarted"));
    far.take_voice();
    near.take_voice();
    heard_by_near(5);
    assert!(far.take_voice().is_empty(), "the restart cleared the channel");
    drop((talker, far, near));
    let _ = std::fs::remove_dir_all(root);
}

/// `voice:join` takes a third word: with none it is what it was ("talk"), a
/// radio member's plain frames stay near and its radio frames reach the
/// channel, a word that is not one joins no one, and the player is told when
/// the Radio key is live. A player's client cannot join itself.
#[test]
fn voice_join_takes_a_word_for_how_they_are_on_the_channel() {
    let root = std::env::temp_dir().join(format!("sixm-voice-words-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("voice")).unwrap();
    std::fs::create_dir_all(root.join("radio")).unwrap();
    for file in ["resource.toml", "server.luau", "client.luau"] {
        std::fs::copy(
            shipped().join("voice").join(file),
            root.join("voice").join(file),
        )
        .unwrap();
    }
    std::fs::write(
        root.join("radio/resource.toml"),
        "server_scripts = [\"server.luau\"]\n",
    )
    .unwrap();
    let script = "register_command(\"tune\", function(src, args) emit(\"voice:join\", src, tonumber(args[1]), args[2]) end)\n";
    std::fs::write(root.join("radio/server.luau"), script).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 8,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let host = Resources::start(&server, root.clone(), Admins::default(), |_| {});
    let join = |name: &str, x: f32| {
        let c = Client::connect(
            &server.addr.to_string(),
            name,
            Identity::generate().unwrap(),
        )
        .unwrap();
        until("joined", || c.view().id.is_some());
        c.send_state(PlayerState {
            seq: 1,
            pos: [x, 0.0, 0.0],
            ..PlayerState::default()
        });
        c
    };
    let (talker, far, near, beside) = (
        join("talker", 0.0),
        join("far", 100.0),
        join("near", 5.0),
        join("beside far", 105.0),
    );
    let handle = server.handle();
    let id = |c: &Client| c.view().id.unwrap();
    until("positions", || {
        [&talker, &far, &near, &beside]
            .iter()
            .all(|c| handle.player(id(c)).is_some_and(|p| p.1.is_some()))
    });
    // Waits for `near`, always in range of the talker, to hear frame `seq`: the server has routed it by then.
    let near_hears = |seq: u32| {
        until("near hears", || {
            near.take_voice().iter().any(|v| v.1 == seq)
        })
    };
    // What the server has told `c` about its radio since the last call.
    let told = |c: &Client| {
        c.events()
            .iter()
            .filter_map(|e| match e {
                Event::Script { name, args } if name == "sixm:voice:radio" => args[0].as_bool(),
                _ => None,
            })
            .collect::<Vec<_>>()
    };

    // A player's client cannot put itself on a channel with a word, and a word that is not one joins no one.
    far.emit(
        "voice:join",
        vec![json!(id(&far)), json!(1), json!("radio")],
    );
    far.command("tune 1 shout");
    talker.command("tune 1 radio");
    let mut said = Vec::new();
    until("talker is told", || {
        said.extend(told(&talker));
        !said.is_empty()
    });
    assert_eq!(said, [true]);
    talker.send_voice_radio(1, vec![0x61, 128]);
    near_hears(1);
    assert!(
        far.take_voice().is_empty(),
        "neither the client's own join nor an unknown word joined it"
    );
    assert!(told(&far).is_empty());

    // On as a radio member: a radio frame reaches it, a plain frame from a radio member does not.
    far.command("tune 1 radio");
    let mut said = Vec::new();
    until("far is told", || {
        said.extend(told(&far));
        !said.is_empty()
    });
    assert_eq!(said, [true]);
    talker.send_voice(2, vec![0x61, 128]);
    near_hears(2);
    assert!(
        far.take_voice().is_empty(),
        "a plain frame from a radio member stays near"
    );
    until("far hears the radio frame", || {
        talker.send_voice_radio(3, vec![0x61, 128]);
        std::thread::sleep(Duration::from_millis(20));
        !far.view().voice.is_empty()
    });
    far.take_voice();

    // No word is what it was before there were words: a talk member's plain frames reach the channel.
    talker.command("tune 1");
    until("far hears a plain frame", || {
        talker.send_voice(4, vec![0x61, 128]);
        std::thread::sleep(Duration::from_millis(20));
        !far.view().voice.is_empty()
    });
    // A listener hears and is not heard; its radio is not live.
    far.command("tune 1 listen");
    let mut said = Vec::new();
    until("far is told it has none", || {
        said.extend(told(&far));
        !said.is_empty()
    });
    assert_eq!(said, [false]);
    far.take_voice();
    // The frame with the key held is dropped, a listener having no radio: beside hears the others.
    far.send_voice(5, vec![0x61, 128]);
    far.send_voice_radio(6, vec![0x61, 128]);
    far.send_voice(7, vec![0x61, 128]);
    let mut beside_heard = Vec::new();
    until("beside hears", || {
        beside_heard.extend(beside.take_voice().iter().map(|v| v.1));
        beside_heard.contains(&7)
    });
    assert_eq!(beside_heard, [5, 7]);
    assert!(
        talker.take_voice().is_empty(),
        "a listener reaches no one far"
    );

    // Stopping voice tells a radio member its key is not live.
    far.command("tune 1 radio");
    let mut said = Vec::new();
    until("far is told again", || {
        said.extend(told(&far));
        !said.is_empty()
    });
    assert_eq!(said, [true]);
    assert!(host.console("restart voice").contains("restarted"));
    let mut said = Vec::new();
    until("far is told it has none", || {
        said.extend(told(&far));
        !said.is_empty()
    });
    assert_eq!(said, [false]);

    // The second Radio key: "radio2" is a word too, and its channel hears only that key's frames.
    // What the server tells is the first key's boolean and then the second's.
    let told_both = |c: &Client| {
        c.events()
            .iter()
            .filter_map(|e| match e {
                Event::Script { name, args } if name == "sixm:voice:radio" => {
                    Some((args[0].as_bool()?, args[1].as_bool()?))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    far.command("tune 3 radio2");
    talker.command("tune 3 radio2");
    let mut said = Vec::new();
    until("far is told of its second key", || {
        said.extend(told_both(&far));
        !said.is_empty()
    });
    assert_eq!(said, [(false, true)], "not a radio channel, a radio2 one");
    until("talker is told of its second key", || {
        !told_both(&talker).is_empty()
    });
    far.take_voice();
    talker.send_voice(8, vec![0x61, 128]);
    // A frame with the first key has no radio channel to go by: dropped, even to those near.
    talker.send_voice_radio(9, vec![0x61, 128]);
    talker.send_voice(10, vec![0x61, 128]);
    near_hears(10);
    assert!(
        far.take_voice().is_empty(),
        "a plain frame stays near, and the first key opens no radio2 channel"
    );
    until("far hears the second key's frame", || {
        talker.send_voice_radio2(11, vec![0x61, 128]);
        std::thread::sleep(Duration::from_millis(20));
        !far.view().voice.is_empty()
    });
    drop((talker, far, near, beside));
    let _ = std::fs::remove_dir_all(root);
}

/// A script reads the weapon a player holds from `player(id).weapon` and
/// `players()`: hex, as their last state said it, absent when none is known.
#[test]
fn scripts_read_the_weapon_a_player_holds() {
    let root = std::env::temp_dir().join(format!("sixm-held-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("held")).unwrap();
    std::fs::write(root.join("held/resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    let script = r#"register_command("held", function(src, args)
    local of = tonumber(args[1])
    local listed = nil
    for _, p in ipairs(players()) do if p.id == of then listed = p.weapon end end
    net.emit(src, "held:is", tostring(player(of).weapon), tostring(listed))
end)
"#;
    std::fs::write(root.join("held/server.luau"), script).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let _host = Resources::start(&server, root.clone(), Admins::default(), |_| {});
    let handle = server.handle();
    let join = |name: &str| {
        let c = Client::connect(&server.addr.to_string(), name, Identity::generate().unwrap()).unwrap();
        until("joined", || c.view().id.is_some());
        c
    };
    let (asker, holder) = (join("asker"), join("holder"));
    let holder_id = holder.view().id.unwrap();
    // What `player(id).weapon` and the `players()` entry gave for `holder`.
    let ask = || {
        asker.command(&format!("held {holder_id}"));
        let mut answer = None;
        until("an answer", || {
            for e in asker.events() {
                if let Event::Script { name, args } = e {
                    if name == "held:is" {
                        answer = Some((args[0].as_str().unwrap().to_owned(), args[1].as_str().unwrap().to_owned()));
                    }
                }
            }
            answer.is_some()
        });
        answer.unwrap()
    };
    let nothing = || ("nil".to_owned(), "nil".to_owned());
    assert_eq!(ask(), nothing(), "no state yet");
    holder.send_state(PlayerState { seq: 1, weapon: 0x362c_337e, ..PlayerState::default() });
    until("the weapon", || handle.weapon(holder_id).is_some());
    assert_eq!(ask(), ("362c337e".to_owned(), "362c337e".to_owned()), "hex, no prefix, in both");
    // Their game can say any 64 bits; a Lua number could not hold them, so it is text.
    holder.send_state(PlayerState { seq: 2, weapon: u64::MAX, ..PlayerState::default() });
    until("any bits", || handle.weapon(holder_id) == Some(u64::MAX));
    assert_eq!(ask().0, "ffffffffffffffff");
    holder.send_state(PlayerState { seq: 3, weapon: 0, ..PlayerState::default() });
    until("none known", || handle.weapon(holder_id).is_none());
    assert_eq!(ask(), nothing(), "0 is none known: absent");
    drop((asker, holder));
    let _ = std::fs::remove_dir_all(root);
}

/// A script reads a player's carried weapons from `player(id).carried` and
/// `players()`: absent before their first report, then a list of 8-hex hashes.
#[test]
fn scripts_read_a_players_carried_weapons() {
    let root = std::env::temp_dir().join(format!("sixm-carried-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("probe")).unwrap();
    std::fs::write(root.join("probe/resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    let script = r#"local events = {}
on("player_joined", function(p) events.joined = p.carried == nil end)
on("player_left", function(p) events.left = p.carried == nil end)
register_command("carried", function(src, args)
    local of = tonumber(args[1])
    local listed
    for _, p in ipairs(players()) do
        if p.id == of then listed = p end
    end
    local fmt = function(p)
        if not p or p.carried == nil then return "nil" end
        return table.concat(p.carried, ",")
    end
    net.emit(src, "carried:is", fmt(player(of)), fmt(listed), tostring(events.joined), tostring(events.left))
end)
"#;
    std::fs::write(root.join("probe/server.luau"), script).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let _host = Resources::start(&server, root.clone(), Admins::default(), |_| {});
    let handle = server.handle();
    let join = |name: &str| {
        let c = Client::connect(&server.addr.to_string(), name, Identity::generate().unwrap()).unwrap();
        until("joined", || c.view().id.is_some());
        c
    };
    let (asker, holder, silent) = (join("asker"), join("holder"), join("silent"));
    let holder_id = holder.view().id.unwrap();
    let silent_id = silent.view().id.unwrap();
    let ask = |target: u32| -> (String, String, String, String) {
        asker.command(&format!("carried {target}"));
        let mut answer = None;
        until("carried answer", || {
            for e in asker.events() {
                if let Event::Script { name, args } = e {
                    if name == "carried:is" {
                        answer = Some((
                            args[0].as_str().unwrap().to_owned(),
                            args[1].as_str().unwrap().to_owned(),
                            args[2].as_str().unwrap().to_owned(),
                            args[3].as_str().unwrap().to_owned(),
                        ));
                    }
                }
            }
            answer.is_some()
        });
        answer.unwrap()
    };
    let (p, l, joined_nil, _) = ask(holder_id);
    assert_eq!((p, l), ("nil".to_owned(), "nil".to_owned()), "no report yet");
    assert_eq!(joined_nil, "true", "player_joined omits carried");
    let (sp, sl, _, _) = ask(silent_id);
    assert_eq!((sp, sl), ("nil".to_owned(), "nil".to_owned()), "unreported peer stays nil");
    assert!(handle.carried(silent_id).is_none());
    assert!(holder.carried(vec![0x362c_337e, 0x13a8_dc79]));
    until("carried arrived", || {
        handle.carried(holder_id) == Some(vec![0x13a8_dc79, 0x362c_337e])
    });
    let (p, l, _, _) = ask(holder_id);
    assert_eq!(
        (p, l),
        (
            "13a8dc79,362c337e".to_owned(),
            "13a8dc79,362c337e".to_owned()
        ),
        "sorted 8-hex hashes in both player() and players()"
    );
    assert!(holder.carried(vec![]));
    until("carried cleared", || handle.carried(holder_id) == Some(vec![]));
    let (p, l, _, _) = ask(holder_id);
    assert_eq!(
        (p, l),
        (String::new(), String::new()),
        "empty list after drop/unequip"
    );
    drop(silent);
    until("silent left", || handle.player(silent_id).is_none());
    let (_, _, _, left_nil) = ask(holder_id);
    assert_eq!(left_nil, "true", "player_left omits carried");
    drop((asker, holder));
    let _ = std::fs::remove_dir_all(root);
}

/// A script reads a player's health from `player(id).health` and
/// `players()`: the figure their last state said, 0 when dead, absent
/// before any state.
#[test]
fn scripts_read_a_players_health() {
    /// A folder this test made, new, and so may remove.
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-hp-{}-{nanos}", std::process::id()));
        // `create_dir` fails on a folder that is there: that one isn't ours.
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    std::fs::create_dir_all(own.0.join("hp")).unwrap();
    std::fs::write(own.0.join("hp/resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(own.0.join("hp/server.luau"), r#"register_command("hp", function(src, args)
    local of = tonumber(args[1])
    local listed = nil
    for _, p in ipairs(players()) do if p.id == of then listed = p.health end end
    local listed_max = nil
    for _, p in ipairs(players()) do if p.id == of then listed_max = p.max_health end end
    net.emit(src, "hp:is", tostring(player(of).health), tostring(listed), tostring(player(of).armour), tostring(player(of).max_health), tostring(listed_max))
end)
"#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let _host = Resources::start(&server, own.0.clone(), Admins::default(), |_| {});
    let handle = server.handle();
    let join = |name: &str| {
        let c = Client::connect(&server.addr.to_string(), name, Identity::generate().unwrap()).unwrap();
        until("joined", || c.view().id.is_some());
        c
    };
    let (asker, hurt) = (join("asker"), join("hurt"));
    let id = hurt.view().id.unwrap();
    let armour = std::cell::RefCell::new(None::<String>);
    let max = std::cell::RefCell::new(None::<(String, String)>);
    let ask = || {
        asker.command(&format!("hp {id}"));
        let mut answer = None;
        until("an answer", || {
            for e in asker.events() {
                if let Event::Script { name, args } = e
                    && name == "hp:is"
                {
                    answer = Some((args[0].as_str().unwrap().to_owned(), args[1].as_str().unwrap().to_owned()));
                    *armour.borrow_mut() = Some(args[2].as_str().unwrap().to_owned());
                    *max.borrow_mut() = Some((args[3].as_str().unwrap().to_owned(), args[4].as_str().unwrap().to_owned()));
                }
            }
            answer.is_some()
        });
        answer.unwrap()
    };
    assert_eq!(ask(), ("nil".to_owned(), "nil".to_owned()), "no state yet");
    hurt.send_state(PlayerState { seq: 1, health: 150, ..PlayerState::default() });
    until("the health", || handle.health(id) == Some(150));
    assert_eq!(ask(), ("150".to_owned(), "150".to_owned()));
    assert_eq!(armour.borrow_mut().take().as_deref(), Some("nil"), "a game that sends none");
    assert_eq!(max.borrow_mut().take(), Some(("nil".to_owned(), "nil".to_owned())), "no max from a game that sends none");
    hurt.send_state(PlayerState { seq: 10, health: 150, armour: Some(40.0), ..PlayerState::default() });
    until("the armour", || handle.armour(id) == Some(40.0));
    ask();
    assert_eq!(armour.borrow_mut().take().as_deref(), Some("40"));
    hurt.send_state(PlayerState { seq: 15, health: 150, armour: Some(40.0), max_health: Some(300), ..PlayerState::default() });
    until("the max", || handle.max_health(id) == Some(300));
    ask();
    assert_eq!(max.borrow_mut().take(), Some(("300".to_owned(), "300".to_owned())));
    // Dead: 0, whatever figure came with it.
    hurt.send_state(PlayerState { seq: 20, health: 40, armour: Some(40.0), max_health: Some(300), flags: larp_net::proto::flags::DEAD, ..PlayerState::default() });
    until("dead", || handle.health(id) == Some(0));
    assert_eq!(ask(), ("0".to_owned(), "0".to_owned()));
    assert_eq!(armour.borrow_mut().take().as_deref(), Some("0"), "none on the dead");
    assert_eq!(max.borrow_mut().take(), Some(("300".to_owned(), "300".to_owned())), "the scale stays while dead");
    hurt.send_state(PlayerState { seq: 30, health: 200, ..PlayerState::default() });
    until("back up", || handle.health(id) == Some(200));
    assert_eq!(ask().0, "200");
}

/// A script reads a player's ping from `player(id).ping` and `players()`: a
/// whole number of milliseconds, there for anyone connected.
#[test]
fn scripts_read_the_ping_of_a_player() {
    let root = std::env::temp_dir().join(format!("sixm-ping-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("ping")).unwrap();
    std::fs::write(root.join("ping/resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    let script = r#"register_command("ping", function(src, args)
    local of = tonumber(args[1])
    local listed = nil
    for _, p in ipairs(players()) do if p.id == of then listed = p.ping end end
    net.emit(src, "ping:is", type(player(of).ping), type(listed), player(of).ping)
end)
"#;
    std::fs::write(root.join("ping/server.luau"), script).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let _host = Resources::start(&server, root.clone(), Admins::default(), |_| {});
    let c = Client::connect(&server.addr.to_string(), "p", Identity::generate().unwrap()).unwrap();
    until("joined", || c.view().id.is_some());
    c.command(&format!("ping {}", c.view().id.unwrap()));
    let mut answer = None;
    until("an answer", || {
        for e in c.events() {
            if let Event::Script { name, args } = e {
                if name == "ping:is" {
                    answer = Some((args[0].as_str().unwrap().to_owned(), args[1].as_str().unwrap().to_owned(), args[2].as_f64().unwrap()));
                }
            }
        }
        answer.is_some()
    });
    let (own, listed, ms) = answer.unwrap();
    assert_eq!((own.as_str(), listed.as_str()), ("number", "number"), "in both");
    assert!(ms.fract() == 0.0 && (0.0..5000.0).contains(&ms), "whole milliseconds: {ms}");
    drop(c);
    let _ = std::fs::remove_dir_all(root);
}

/// Only `player` and `players` carry the ping: a record built without it, as
/// the events' are, has none.
#[test]
fn the_ping_is_added_only_where_it_is_read() {
    let info = larp_net::PlayerInfo { id: 3, name: "n".into(), key: "k".into(), fluxer: None };
    let mut record = player_json(&info, None, Some(0), None, None);
    assert!(record.get("ping").is_none(), "an event's record");
    with_ping(&mut record, None);
    assert!(record.get("ping").is_none(), "no such player");
    with_ping(&mut record, Some(0));
    assert_eq!(record["ping"], json!(0), "0 ms is a ping");
    with_ping(&mut record, Some(48));
    assert_eq!(record["ping"], json!(48));
}

/// Only `player` and `players` carry the weapon: a player record built
/// without it, as the events' are, has none, and nothing is added for 0.
#[test]
fn the_weapon_is_added_only_where_it_is_read() {
    let info = larp_net::PlayerInfo { id: 3, name: "n".into(), key: "k".into(), fluxer: None };
    let mut record = player_json(&info, None, Some(0), None, None);
    assert!(record.get("weapon").is_none(), "an event's record");
    with_weapon(&mut record, None);
    assert!(record.get("weapon").is_none(), "none known");
    with_weapon(&mut record, Some(0x362c_337e));
    assert_eq!(record["weapon"], json!("362c337e"));
    assert!(record.get("carried").is_none(), "an event's record has no carried");
    with_carried(&mut record, None);
    assert!(record.get("carried").is_none(), "none known");
    with_carried(&mut record, Some(vec![0x13a8_dc79, 0x362c_337e]));
    assert_eq!(record["carried"], json!(["13a8dc79", "362c337e"]));
}

/// The client script with the game's functions stood in for: what it drew
/// and sent.
#[derive(Default)]
struct Game {
    pressed: Vec<String>,
    typed: String,
    shown: Vec<String>,
    hidden: bool,
    emitted: Vec<(String, Vec<Json>)>,
    executed: Vec<String>,
    capture: bool,
    text: bool,
    /// What the box sent its page, each as the game's page takes it.
    page: Vec<Json>,
}

fn client_vm() -> (Vm, Rc<RefCell<Game>>) {
    client_vm_with("")
}

/// The same, with `setup` run first: for what the game's page and clock add.
fn client_vm_with(setup: &str) -> (Vm, Rc<RefCell<Game>>) {
    client_vm_in(Some("en"), setup)
}

/// The chat's words as the game gives them (`t`, `locale`), the player
/// reading `lang`; None: a game from before languages, with only `files.read`.
fn client_vm_in(lang: Option<&'static str>, setup: &str) -> (Vm, Rc<RefCell<Game>>) {
    let dir = shipped().join("chat");
    // A game's memory, but time for a loaded test machine: a tick past
    // 100 ms there stopped the chat mid-test.
    let limits = Limits { per_call: Duration::from_secs(5), ..Limits::CLIENT };
    let vm = Vm::new("chat", limits, |l| eprintln!("{l}")).unwrap();
    let words: Vec<(String, String)> = ["en", "fr"]
        .iter()
        .map(|c| (format!("locales/{c}.json"), std::fs::read_to_string(dir.join(format!("locales/{c}.json"))).unwrap()))
        .collect();
    match lang {
        Some(lang) => {
            let (strings, warnings) = sixm_script::locale::Strings::load(words.iter().map(|(p, t)| (p.as_str(), t.as_str())), "en");
            assert!(warnings.is_empty(), "{warnings:?}");
            let here: Rc<dyn Fn() -> String> = Rc::new(move || lang.to_owned());
            sixm_script::locale::bind(&vm, Rc::new(strings), sixm_script::locale::Readers { here, player: None }).unwrap();
        }
        None => {
            let files: std::collections::BTreeMap<String, String> = words.into_iter().collect();
            vm.function("files", "read", move |_, path: String| Ok(files.get(&path).cloned())).unwrap();
        }
    }
    let g = Rc::new(RefCell::new(Game::default()));
    let s = g.clone();
    vm.function("input", "pressed", move |_, k: String| Ok(s.borrow().pressed.contains(&k))).unwrap();
    let s = g.clone();
    vm.function("input", "typed", move |_, ()| Ok(std::mem::take(&mut s.borrow_mut().typed))).unwrap();
    let s = g.clone();
    vm.function("input", "capture", move |_, on: bool| {
        s.borrow_mut().capture = on;
        Ok(())
    })
    .unwrap();
    let s = g.clone();
    vm.function("input", "text", move |_, on: bool| {
        s.borrow_mut().text = on;
        Ok(())
    })
    .unwrap();
    let s = g.clone();
    vm.function("ui", "show", move |_, (surface, columns, rows): (String, u16, mlua::Table)| {
        assert_eq!((surface.as_str(), columns), ("left", 64));
        let mut lines = Vec::new();
        for row in rows.sequence_values::<mlua::Table>() {
            let row = row?;
            let mut line = String::new();
            for span in row.raw_get::<mlua::Table>("spans")?.sequence_values::<mlua::Table>() {
                let span = span?;
                let col = span.raw_get::<f64>(1)? as usize;
                while line.chars().count() < col {
                    line.push(' ');
                }
                line.push_str(&span.raw_get::<String>(2)?);
            }
            lines.push(line);
        }
        s.borrow_mut().shown = lines;
        Ok(true)
    })
    .unwrap();
    let s = g.clone();
    vm.function("ui", "hide", move |_, _: String| {
        s.borrow_mut().hidden = true;
        Ok(())
    })
    .unwrap();
    let s = g.clone();
    vm.function("net", "emit", move |lua, (name, args): (String, Variadic<Value>)| {
        s.borrow_mut().emitted.push((name, to_json(lua, args)?));
        Ok(())
    })
    .unwrap();
    let s = g.clone();
    vm.function("", "execute", move |_, line: String| {
        s.borrow_mut().executed.push(line);
        Ok(())
    })
    .unwrap();
    vm.function("", "me", |lua, ()| sixm_script::to_lua(lua, &json!({"id": 1, "name": "alice"}))).unwrap();
    // The game's own check of a message to a page, so one too big is an error.
    let s = g.clone();
    vm.function("", "SendNUIMessage", move |_, v: Value| {
        s.borrow_mut().page.push(sixm_script::nui::message(v)?);
        Ok(true)
    })
    .unwrap();
    if !setup.is_empty() {
        vm.load("setup", setup).unwrap();
    }
    vm.load("client.luau", &std::fs::read_to_string(dir.join("client.luau")).unwrap()).unwrap();
    (vm, g)
}

fn tick(vm: &Vm, g: &Rc<RefCell<Game>>, pressed: &[&str], typed: &str) {
    {
        let mut g = g.borrow_mut();
        g.pressed = pressed.iter().map(|s| s.to_string()).collect();
        g.typed = typed.to_owned();
    }
    let errors = vm.fire("tick", &[]);
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn the_chat_box_types_sends_and_shows() {
    let (vm, g) = client_vm();
    tick(&vm, &g, &[], "");
    assert!(g.borrow().shown.is_empty(), "nothing to show yet");

    // T opens it: keys held, text typed; Backspace mends; Enter sends.
    tick(&vm, &g, &["t"], "");
    assert!(g.borrow().capture && g.borrow().text);
    tick(&vm, &g, &[], "helo");
    tick(&vm, &g, &[], "\u{8}lo wörld");
    assert!(g.borrow().shown.iter().any(|l| l.starts_with("> hello wörld")), "{:?}", g.borrow().shown);
    tick(&vm, &g, &[], "\r");
    assert_eq!(g.borrow().emitted, vec![("chat:message".to_owned(), vec![json!("hello wörld")])]);
    assert!(!g.borrow().capture && !g.borrow().text, "closed: the keys are the game's again");

    // / opens it with a /; commands are suggested; a command line runs.
    vm.fire_net("chat:suggestions", None, &[json!([{"name": "me", "help": "an action"}, {"name": "w", "help": "whisper"}])]);
    tick(&vm, &g, &["slash"], "");
    tick(&vm, &g, &[], "m");
    assert!(g.borrow().shown.iter().any(|l| l.contains("/me") && l.contains("an action")), "{:?}", g.borrow().shown);
    tick(&vm, &g, &[], "e waves\r");
    assert_eq!(g.borrow().executed, vec!["me waves"]);

    // Up brings back what was sent; Esc closes without sending.
    tick(&vm, &g, &["t"], "");
    tick(&vm, &g, &["up"], "");
    assert!(g.borrow().shown.iter().any(|l| l.starts_with("> /me waves")), "{:?}", g.borrow().shown);
    tick(&vm, &g, &[], "\u{1b}");
    assert_eq!(g.borrow().executed.len(), 1);

    // Lines from the server, wrapped to the box, coloured by kind.
    let long = "word ".repeat(30);
    vm.fire_net("chat:add", None, &[json!({"kind": "say", "author": "bob", "author_id": 2, "color": [1, 2, 3], "text": long.trim()})]);
    vm.fire_net("chat:add", None, &[json!({"kind": "whisper", "author": "alice", "author_id": 1, "to_name": "bob", "text": "psst"})]);
    tick(&vm, &g, &[], "");
    let shown = g.borrow().shown.clone();
    assert!(shown[0].starts_with("bob: word word"), "{shown:?}");
    assert!(shown.iter().all(|l| l.chars().count() <= 64), "{shown:?}");
    assert!(shown.iter().any(|l| l == "(to bob) psst"), "our own whisper: {shown:?}");

    // /clear is the box's own; the server's commands go on.
    assert!(vm.command("clear", 1, &[], "clear").is_some());
    tick(&vm, &g, &[], "");
    assert!(g.borrow().hidden, "nothing left to show");
}

/// A page that is ready and takes the box's focus, and a clock the test
/// moves (`CLOCK`), for the box in its page form.
const PAGE: &str = r#"
    CLOCK = 0
    function now() return CLOCK end
    local callbacks = {}
    function IsNuiReady() return true end
    function SetNuiFocus() return true end
    function SetNuiFocusKeepInput() end
    function RegisterNUICallback(name, f) callbacks[name] = f end
    function page_call(name, data) local out; callbacks[name](data, function(r) out = r end); return out end
"#;

/// Closes the box and opens it again with the page, so it sends all it has;
/// gives what it sent.
fn reopen(vm: &Vm, g: &Rc<RefCell<Game>>) -> Json {
    vm.eval("return page_call('server-chat', {action = 'close'})").unwrap();
    vm.eval("CLOCK = CLOCK + 1").unwrap();
    tick(vm, g, &["t"], "");
    g.borrow().page.last().unwrap().clone()
}

/// The names the page was told of, in order.
fn page_commands(sent: &Json) -> Vec<String> {
    sent["commands"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_owned()).collect()
}

/// What another script's `TriggerEvent("chat:addSuggestion", ...)` does here.
fn suggest(vm: &Vm, args: Json) {
    let errors = vm.fire("chat:addSuggestion", args.as_array().unwrap());
    assert!(errors.is_empty(), "{errors:?}");
}

/// What `/help <name>` writes, read back from the box emptied first: its
/// twelve rows from the top, or the last twelve.
fn help_rows(vm: &Vm, g: &Rc<RefCell<Game>>, name: &str, from_top: bool) -> Vec<String> {
    assert!(vm.fire("chat:clear", &[]).is_empty());
    assert!(vm.command("help", 1, &[name.into()], &format!("help {name}")).unwrap().is_ok());
    tick(vm, g, &["t"], "");
    for _ in 0..if from_top { 10 } else { 0 } {
        tick(vm, g, &["pageup"], "");
    }
    let shown = g.borrow().shown.clone();
    tick(vm, g, &[], "\u{1b}");
    // Without its title row and the line being typed.
    shown[1..shown.len() - 1].to_vec()
}

fn help_for(vm: &Vm, g: &Rc<RefCell<Game>>, name: &str) -> Vec<String> {
    help_rows(vm, g, name, true)
}

#[test]
fn scripts_suggest_commands_in_the_chat_box() {
    // The game's `commands()` is the running resources' own: here, /help.
    let (vm, g) = client_vm_with("function commands() return { { name = 'help', help = 'real', usage = '/help [command]' } } end");
    vm.fire_net("chat:suggestions", None, &[json!([{"name": "me", "help": "an action"}])]);
    // FiveM's call: a slash and capitals are allowed; parameters are words
    // with a help each.
    suggest(&vm, json!(["/Heal", "revive a player", [{"name": "id", "help": "who"}, {"name": "amount"}]]));
    tick(&vm, &g, &["slash"], "");
    tick(&vm, &g, &[], "he");
    let shown = g.borrow().shown.clone();
    assert!(shown.iter().any(|l| l.contains("/heal") && l.contains("revive a player")), "{shown:?}");
    // The server's list is there next to it, and the server's list arriving
    // again does not take the suggestion away.
    tick(&vm, &g, &[], "\u{8}\u{8}m");
    assert!(g.borrow().shown.iter().any(|l| l.contains("/me") && l.contains("an action")), "{:?}", g.borrow().shown);
    vm.fire_net("chat:suggestions", None, &[json!([{"name": "w", "help": "whisper"}])]);
    tick(&vm, &g, &[], "\u{8}h");
    assert!(g.borrow().shown.iter().any(|l| l.contains("/heal")), "{:?}", g.borrow().shown);
    tick(&vm, &g, &[], "\u{1b}");
    // /help says how to type it.
    assert_eq!(help_for(&vm, &g, "heal"), ["/heal <id> <amount>", "  revive a player", "  id: who", "  amount"]);

    // The same name again says it anew; taking it back removes it; taking
    // back what is not there changes nothing.
    suggest(&vm, json!(["heal", "bring someone round"]));
    assert_eq!(help_for(&vm, &g, "heal"), ["/heal", "  bring someone round"]);
    for name in ["/HEAL", "/heal", "never-added"] {
        assert!(vm.fire("chat:removeSuggestion", &[json!(name)]).is_empty());
    }
    assert_eq!(help_for(&vm, &g, "heal").last().unwrap(), "No command /heal. /help lists them.");

    // It replaces the server's entry of its name, but not a command a script
    // here registers (/help is the box's own).
    vm.fire_net("chat:suggestions", None, &[json!([{"name": "kit", "help": "the server's"}])]);
    suggest(&vm, json!(["kit", "the script's"]));
    suggest(&vm, json!(["help", "not the real one"]));
    assert_eq!(help_for(&vm, &g, "kit"), ["/kit", "  the script's"]);
    assert_eq!(help_for(&vm, &g, "help")[0], "/help [command]");

    // The server's script can send the same events to this game.
    vm.fire_net("chat:addSuggestion", None, &[json!("/warp"), json!("go to a place")]);
    assert_eq!(help_for(&vm, &g, "warp"), ["/warp", "  go to a place"]);
    vm.fire_net("chat:removeSuggestion", None, &[json!("warp")]);
    assert_eq!(help_for(&vm, &g, "warp").last().unwrap(), "No command /warp. /help lists them.");
}

#[test]
fn what_is_not_a_usable_suggestion_is_ignored() {
    let (vm, g) = client_vm_with(PAGE);
    tick(&vm, &g, &["t"], "");
    let own = page_commands(g.borrow().page.last().unwrap());
    // Not a name: empty, two words, a control character, too long, not text.
    for name in [json!(""), json!("/"), json!("two words"), json!("a\tb"), json!("x".repeat(49)), json!(5), json!(null), json!(["a"])] {
        suggest(&vm, json!([name, "help"]));
    }
    assert_eq!(page_commands(&reopen(&vm, &g)), own);
    // The longest name fits, and is not case sensitive.
    suggest(&vm, json!(["X".repeat(48), "help"]));
    assert!(page_commands(&reopen(&vm, &g)).contains(&"x".repeat(48)));
}

#[test]
fn tab_follows_the_page_rows_whatever_the_case_of_a_name() {
    // The bundled server script sends registered names, lower case already;
    // a chat script of the server's own may send capitals.
    let listed = json!([{"name": "Zone", "help": "z"}, {"name": "atm", "help": "a"},
        {"name": "Revive", "help": "bring round", "complete": [["all", "near"]]}, {"name": "rules", "help": "r"},
        {"name": "étage", "help": "e"}]);
    let (vm, g) = client_vm_with(PAGE);
    vm.fire_net("chat:suggestions", None, &[listed.clone()]);
    // Added by a FiveM resource: its É is not A to Z, so it stays.
    suggest(&vm, json!(["/École", "school"]));
    tick(&vm, &g, &["t"], "");
    let rows = page_commands(g.borrow().page.last().unwrap());
    let tab = |text: &str, step: usize| {
        let r = vm.eval(&format!("return page_call('server-chat', {{action = 'complete', text = {text:?}, step = {step}}})")).unwrap();
        assert_eq!(r["ok"], true, "{r}");
        (r["text"].as_str().unwrap().to_owned(), r["matches"].clone())
    };
    // The page lists the names that start with what was typed, capitals A to
    // Z ignored, in the order they came: Tab goes through the same rows.
    for typed in ["", "r", "R", "rE", "Z", "é", "É", "éT"] {
        let shown: Vec<&String> = rows.iter().filter(|n| n.to_ascii_lowercase().starts_with(&typed.to_ascii_lowercase())).collect();
        assert!(!shown.is_empty(), "/{typed}");
        for (i, name) in shown.iter().enumerate() {
            assert_eq!(tab(&format!("/{typed}"), i), (format!("/{name} "), json!(shown)), "/{typed}, row {i}");
        }
    }
    assert_eq!(rows, ["atm", "revive", "rules", "tp", "zone", "École", "étage"]);
    // Its words, by its name in any case.
    assert_eq!(tab("/REVIVE n", 0).0, "/REVIVE near ");

    // The drawn box lists it and takes it, and /help finds it.
    let (vm, g) = client_vm();
    vm.fire_net("chat:suggestions", None, &[listed]);
    tick(&vm, &g, &["slash"], "");
    tick(&vm, &g, &[], "R");
    assert!(g.borrow().shown.iter().any(|l| l.contains("/revive")), "{:?}", g.borrow().shown);
    tick(&vm, &g, &["tab"], "");
    assert!(g.borrow().shown.iter().any(|l| l.starts_with("> /revive ")), "{:?}", g.borrow().shown);
    tick(&vm, &g, &[], "\u{1b}");
    assert_eq!(help_for(&vm, &g, "Revive"), ["/revive", "  bring round"]);
}

#[test]
fn a_suggestions_text_is_cut_to_size() {
    let (vm, g) = client_vm();
    // The box wraps a long line into rows: compare them without spaces.
    let joined = |rows: &[String]| rows.concat().replace(' ', "");
    // Help is cut to 128 characters (not bytes).
    suggest(&vm, json!(["wordy", "é".repeat(200)]));
    let rows = help_for(&vm, &g, "wordy");
    assert_eq!((rows[0].as_str(), joined(&rows[1..])), ("/wordy", "é".repeat(128)));
    // Parameters are cut to 16, and the list of them is what /help lists.
    let params: Vec<Json> = (0..20).map(|i| json!({"name": format!("p{i}")})).collect();
    suggest(&vm, json!(["many", "x", params]));
    let top = joined(&help_for(&vm, &g, "many"));
    let usage = (0..16).map(|i| format!("<p{i}>")).collect::<String>();
    assert!(top.starts_with(&format!("/many{usage}x")), "{top}");
    let end = help_rows(&vm, &g, "many", false);
    assert_eq!(end.last().unwrap(), "  p15", "{end:?}");
    assert!(!end.concat().contains("p16"), "{end:?}");
    // A parameter's name is cut to 32 characters and its help to 128; one
    // that is not a table or has no name is left out; control characters
    // become spaces.
    suggest(&vm, json!(["odd", "a\nb", ["text", 7, {"help": "no name"}, {"name": "ü".repeat(40), "help": "h".repeat(300)}]]));
    let rows = help_for(&vm, &g, "odd");
    assert_eq!(joined(&rows), format!("/odd<{u}>ab{u}:{h}", u = "ü".repeat(32), h = "h".repeat(128)), "{rows:?}");
    assert_eq!(rows[1], "  a b");
    // Not a list of parameters: none.
    suggest(&vm, json!(["plain", "no parameters", "not a list"]));
    assert_eq!(help_for(&vm, &g, "plain"), ["/plain", "  no parameters"]);
}

#[test]
fn help_with_multibyte_text_reaches_the_page_cut_on_a_whole_character() {
    let (vm, g) = client_vm_with(PAGE);
    // The page's message must be valid text: a cut inside a character makes
    // the game refuse it on every tick (tick() fails on that error).
    let mixed = format!("a{}", "é".repeat(100)); // 201 bytes: byte 120 is inside a character
    let russian = "п".repeat(64) + " " + &"р".repeat(63); // 128 characters, 255 bytes
    suggest(&vm, json!(["cut", mixed]));
    suggest(&vm, json!(["russian", russian]));
    let wide = "😀".repeat(128);
    suggest(&vm, json!(["wide", wide]));
    let sent = reopen(&vm, &g);
    let help = |name: &str| {
        let c = sent["commands"].as_array().unwrap().iter().find(|c| c["name"] == name).unwrap_or_else(|| panic!("{name} not sent"));
        c["help"].as_str().unwrap().to_owned()
    };
    // Cut to 120 characters, never inside one.
    for (name, whole) in [("cut", mixed.as_str()), ("russian", russian.as_str()), ("wide", wide.as_str())] {
        let h = help(name);
        assert!(!h.is_empty() && whole.starts_with(&h) && h.chars().count() <= 120, "{name}: {} bytes", h.len());
    }
    // A name of the server's own list is cut on a whole character too.
    vm.fire_net("chat:suggestions", None, &[json!([{"name": "é".repeat(60), "help": "ü".repeat(70)}])]);
    let sent = reopen(&vm, &g);
    assert!(sent["commands"].as_array().unwrap().iter().any(|c| c["name"].as_str().unwrap().starts_with("éé")));
}

#[test]
fn a_system_line_shows_in_its_own_colour_when_it_has_one() {
    let (vm, g) = client_vm_with(PAGE);
    vm.fire_net("chat:add", None, &[json!({"kind": "system", "text": "plain"})]);
    vm.fire_net("chat:add", None, &[json!({"kind": "system", "text": "yellow", "color": [255, 214, 0]})]);
    // A colour that isn't one is left out, and the line still shows.
    for bad in [json!([255, 214]), json!([300, 0, 0]), json!("yellow"), json!([1, "2", 3])] {
        vm.fire_net("chat:add", None, &[json!({"kind": "system", "text": "bad", "color": bad})]);
    }
    let sent = reopen(&vm, &g);
    let colours: Vec<(Json, Json)> = sent["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| (l[0]["text"].clone(), l[0]["color"].clone()))
        .collect();
    let line = |text: &str, color: Json| (json!(text), color);
    assert_eq!(
        colours,
        [
            line("plain", json!("dim")),
            line("yellow", json!([255, 214, 0])),
            line("bad", json!("dim")),
            line("bad", json!("dim")),
            line("bad", json!("dim")),
            line("bad", json!("dim")),
        ]
    );
}

#[test]
fn no_more_than_256_suggestions_are_kept_and_the_page_is_told_what_fits() {
    let (vm, g) = client_vm_with(PAGE);
    tick(&vm, &g, &["t"], "");
    let own = page_commands(g.borrow().page.last().unwrap()).len();
    for i in 0..300 {
        suggest(&vm, json!([format!("c{i:03}"), "x"]));
    }
    let names = page_commands(&reopen(&vm, &g));
    assert_eq!(names.len(), own + 256, "{names:?}");
    assert!(names.contains(&"c255".to_owned()) && !names.contains(&"c256".to_owned()));
    // One already there can still change when the list is full; taking one
    // back makes room for a new one.
    suggest(&vm, json!(["c000", "changed"]));
    let sent = reopen(&vm, &g);
    assert_eq!(page_commands(&sent).len(), own + 256);
    assert_eq!(sent["commands"].as_array().unwrap().iter().find(|c| c["name"] == "c000").unwrap()["help"], "changed");
    assert!(vm.fire("chat:removeSuggestion", &[json!("c000")]).is_empty());
    suggest(&vm, json!(["c300", "x"]));
    let names = page_commands(&reopen(&vm, &g));
    assert!(names.contains(&"c300".to_owned()) && !names.contains(&"c000".to_owned()));

    // The page takes 32 KiB a message (the stand-in refuses a bigger one with
    // an error): 256 suggestions with the longest help do not all fit, and
    // what is sent starts at the start of the alphabet.
    let (vm, g) = client_vm_with(PAGE);
    for i in 0..256 {
        suggest(&vm, json!([format!("{}{i:03}", "n".repeat(44)), "h".repeat(128)]));
    }
    tick(&vm, &g, &["t"], "");
    let sent = g.borrow().page.last().unwrap().clone();
    let names = page_commands(&sent);
    assert!(names.len() > 60 && names.len() < own + 256, "{}", names.len());
    assert!(serde_json::to_string(&sent).unwrap().len() < sixm_script::nui::MAX_MESSAGE);
    assert!(names.windows(2).all(|w| w[0] < w[1]), "in order");
}

#[test]
fn a_script_calling_every_frame_adds_neither_work_nor_memory() {
    let (vm, g) = client_vm_with(PAGE);
    suggest(&vm, json!(["heal", "revive"]));
    tick(&vm, &g, &["t"], "");
    let before = g.borrow().page.len();
    // The same suggestion, the removal of one not there and the clearing of
    // an empty box, a thousand times: the page is not sent a thing.
    for _ in 0..1000 {
        suggest(&vm, json!(["/HEAL", "revive"]));
        assert!(vm.fire("chat:removeSuggestion", &[json!("nothere")]).is_empty());
        assert!(vm.fire("chat:clear", &[]).is_empty());
    }
    vm.eval("CLOCK = CLOCK + 1").unwrap();
    tick(&vm, &g, &[], "");
    assert_eq!(g.borrow().page.len(), before);
    // One that says something new is sent once, and replaces the old one.
    suggest(&vm, json!(["heal", "revive them"]));
    vm.eval("CLOCK = CLOCK + 1").unwrap();
    tick(&vm, &g, &[], "");
    assert_eq!(g.borrow().page.len(), before + 1);
    let last = g.borrow().page.last().unwrap().clone();
    let heals: Vec<&Json> = last["commands"].as_array().unwrap().iter().filter(|c| c["name"] == "heal").collect();
    assert_eq!(heals, [&json!({"name": "heal", "help": "revive them"})]);
}

#[test]
fn chat_clear_empties_the_box_and_nothing_else() {
    let (vm, g) = client_vm();
    vm.fire_net("chat:add", None, &[json!({"kind": "system", "text": "one"})]);
    vm.fire_net("chat:add", None, &[json!({"kind": "system", "text": "two"})]);
    tick(&vm, &g, &[], "");
    assert_eq!(g.borrow().shown, ["one", "two"]);
    // From another script here.
    assert!(vm.fire("chat:clear", &[]).is_empty());
    g.borrow_mut().hidden = false;
    tick(&vm, &g, &[], "");
    assert!(g.borrow().hidden, "nothing left to show");
    // From the server's script.
    vm.fire_net("chat:add", None, &[json!({"kind": "system", "text": "three"})]);
    tick(&vm, &g, &[], "");
    assert_eq!(g.borrow().shown, ["three"]);
    vm.fire_net("chat:clear", None, &[]);
    g.borrow_mut().hidden = false;
    tick(&vm, &g, &[], "");
    assert!(g.borrow().hidden);
    // What was sent is still there for Up, and a line after the clear shows.
    tick(&vm, &g, &["t"], "");
    tick(&vm, &g, &[], "hello\r");
    tick(&vm, &g, &["t"], "");
    tick(&vm, &g, &["up"], "");
    assert!(g.borrow().shown.iter().any(|l| l.starts_with("> hello")), "{:?}", g.borrow().shown);
}

#[test]
fn story_players_get_their_own_zone() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let _resources = Resources::start(&server, shipped(), Admins::default(), |_| {});
    let handle = server.handle();
    let addr = server.addr.to_string();
    let free = Client::connect(&addr, "free", Identity::generate().unwrap()).unwrap();
    let story = Client::connect(&addr, "story", Identity::generate().unwrap()).unwrap();
    until("both joined", || free.view().id.is_some() && story.view().id.is_some());
    let (f, s) = (free.view().id.unwrap(), story.view().id.unwrap());
    free.emit("sixm:mode", vec![json!(false)]);
    story.emit("sixm:mode", vec![json!(true)]);
    until("story gets its zone", || (handle.zone(f), handle.zone(s)) == (Some(0), Some(1)));
    // Neither crosses over.
    free.command("zone 1");
    story.command("zone 0");
    wait(&free, 500);
    assert_eq!((handle.zone(f), handle.zone(s)), (Some(0), Some(1)));
    // A cutscene is watched alone; free roam has no such zone.
    free.emit("sixm:scene", vec![json!(true)]);
    story.emit("sixm:scene", vec![json!(true)]);
    until("the cutscene zone", || (handle.zone(f), handle.zone(s)) == (Some(0), Some(1000 + s)));
    story.emit("sixm:scene", vec![json!(false)]);
    until("back to story", || handle.zone(s) == Some(1));
    // Story off: back to free roam.
    story.emit("sixm:mode", vec![json!(false)]);
    until("back to free roam", || handle.zone(s) == Some(0));
}

#[test]
fn nui_manifest_builds_a_ui_only_hashed_bundle() {
    let dir = std::env::temp_dir().join(format!("sixm-nui-manifest-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let unique = dir.join("first.html");
    std::fs::write(&unique, "<p>Hello NextM</p>").unwrap();
    let manifest: Manifest = toml::from_str("ui_page='first.html'\nfiles=['first.html']").unwrap();
    let bundle = client_bundle("welcome", &dir, &manifest, None, &Default::default()).unwrap();
    assert!(bundle.is_whole());
    assert!(bundle.scripts.is_empty());
    let (page, assets) = sixm_script::nui::unpack(&bundle.files, &bundle.scripts)
        .unwrap()
        .unwrap();
    assert_eq!(page, "first.html");
    assert_eq!(assets[&page], b"<p>Hello NextM</p>");
    let wrong: Manifest = toml::from_str("ui_page='../first.html'").unwrap();
    assert!(client_bundle("welcome", &dir, &wrong, None, &Default::default()).is_err());
    std::fs::remove_file(unique).unwrap();
    let _ = std::fs::remove_dir(dir);
}

/// The same manifest, assets, script, slash command and echo route shipped to authors.
#[test]
fn nui_demo_resource_runs_command_and_callback() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/nui_demo");
    let manifest: Manifest = toml::from_str(&std::fs::read_to_string(dir.join("resource.toml")).unwrap()).unwrap();
    let bundle = client_bundle("nui_demo", &dir, &manifest, None, &Default::default()).unwrap();
    let (entry, assets) = sixm_script::nui::unpack(&bundle.files, &bundle.scripts).unwrap().unwrap();
    assert_eq!(entry, "ui/index.html");
    assert!(assets.contains_key("ui/main.js") && assets.contains_key("ui/main.css"));
    assert!(!assets.contains_key("client.luau"));
    let vm = Vm::new("nui_demo", Limits::CLIENT, |_| {}).unwrap();
    vm.enable_nui_callbacks().unwrap();
    let events = Rc::new(RefCell::new(Vec::<Json>::new()));
    let trace = events.clone();
    vm.function("", "SendNUIMessage", move |_, v:Value| {trace.borrow_mut().push(sixm_script::nui::message(v)?); Ok(true)}).unwrap();
    vm.function("", "SetNuiFocus", |_, _: (bool,bool)| Ok(true)).unwrap();
    vm.function("", "SetNuiFocusKeepInput", |_, _: bool| Ok(true)).unwrap();
    for file in &bundle.scripts {vm.load(file, &bundle.files[file]).unwrap();}
    vm.command("nuidemo", 0, &[], "nuidemo").unwrap().unwrap();
    assert_eq!(events.borrow()[0]["action"], "open");
    let echoed=Rc::new(RefCell::new(None)); let reply=echoed.clone();
    vm.dispatch_nui("echo", &json!({"value":"Trai"}),move |answer| *reply.borrow_mut()=Some(answer.unwrap())).unwrap();
    assert_eq!(echoed.borrow().as_ref().unwrap(), &json!({"ok":true,"value":"Trai"}));
    vm.dispatch_nui("close",&Json::Null,|r|assert_eq!(r.unwrap()["ok"],true)).unwrap();
    assert_eq!(events.borrow().last().unwrap()["action"],"close");
}

/// A resource as FiveM's servers have them, in a folder of its own.
fn fivem_folder(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("sixm-fx-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("demo");
    for d in ["ui/img", "stream", "secret"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    for (path, text) in [
        (
            "fxmanifest.lua",
            r#"fx_version 'cerulean'
game 'gta5'
version '2.1'
shared_script 'config.lua'
client_scripts { 'client/*.lua', 'client.lua', '@other/lib.lua' }
server_scripts { 'server.lua' }
files { 'ui/**/*', 'locale.json', 'stream/car.yft', '*.lua' }
ui_page 'ui/index.html'
dependency 'other'"#,
        ),
        ("config.lua", "Config = { name = 'demo' }"),
        ("client.lua", "RegisterNetEvent('demo:hi', function(v) got = v end)"),
        (
            "server.lua",
            r#"RegisterNetEvent('demo:ask', function(a)
                local src = source
                SetResourceKvpInt('asked', GetResourceKvpInt('asked') + 1)
                Wait(10)
                TriggerClientEvent('demo:hi', src, { name = Config.name, a = a, times = GetResourceKvpInt('asked'), version = GetResourceMetadata(GetCurrentResourceName(), 'version') })
            end)
            RegisterCommand('demo', function(source, args) print('from ' .. source .. ' ' .. args[1]); SaveResourceFile(GetCurrentResourceName(), 'out.json', json.encode(args)) end)
            print(LoadResourceFile(GetCurrentResourceName(), '../../x'), LoadResourceFile(GetCurrentResourceName(), 'locale.json'), SaveResourceFile(GetCurrentResourceName(), 'server.lua', 'x'))
            function never() ESXGetThing() end"#,
        ),
        ("locale.json", "{}"),
        ("ui/index.html", "<p>hi</p>"),
    ] {
        std::fs::write(dir.join(path), text).unwrap();
    }
    std::fs::write(dir.join("ui/img/a.png"), [0x89u8, 0xff, 0, 1]).unwrap();
    std::fs::write(dir.join("stream/car.yft"), [0u8, 0xff, 0xfe]).unwrap();
    root
}

/// ox_target and qb-target are answered by sixm itself: depending on them
/// needs no folder of theirs.
#[test]
fn depending_on_the_target_resources_needs_no_folder() {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let root = std::env::temp_dir().join(format!("sixm-fx-target-{}-{nanos}", std::process::id()));
    let dir = root.join("shop");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("fxmanifest.lua"),
        "fx_version 'cerulean'\ngame 'gta5'\nclient_script 'c.lua'\ndependencies { 'ox_lib', 'ox_target', 'qb-target', 'qtarget', 'elsewhere' }\n",
    )
    .unwrap();
    std::fs::write(dir.join("c.lua"), "").unwrap();
    let (_, fx) = fivem::load(&dir, "fxmanifest.lua").unwrap();
    let notes = fx.notes.join("\n");
    assert!(
        notes.contains("depends on elsewhere")
            && !notes.contains("target")
            && !notes.contains("ox_lib"),
        "{notes}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_fivem_folder_becomes_a_bundle_without_its_server_code() {
    let root = fivem_folder("bundle");
    let dir = root.join("demo");
    let (m, fx) = fivem::load(&dir, "fxmanifest.lua").unwrap();
    assert_eq!(m.client_scripts, ["config.lua", "client.lua"]);
    assert_eq!(m.server_scripts, ["config.lua", "server.lua"]);
    let b = client_bundle("demo", &dir, &m, Some(&fx), &Default::default()).unwrap();
    assert!(b.files.contains_key("locale.json") && b.files.contains_key("ui/img/a.png"));
    assert!(!b.files.contains_key("server.lua"), "{:?}", b.files.keys());
    let notes = fx.notes.join("\n");
    for n in ["@other/lib.lua", "client/*.lua", "depends on other"] {
        assert!(notes.contains(n), "{n} in {notes}");
    }
    let (page, assets) = sixm_script::nui::unpack(&b.files, &b.scripts).unwrap().unwrap();
    assert_eq!((page.as_str(), assets["ui/img/a.png"].as_slice()), ("ui/index.html", &[0x89u8, 0xff, 0, 1][..]));
    let _ = std::fs::remove_dir_all(root);
}

/// ox-style modules (`require 'modules.a.client'`): the game gets those its
/// `files {}` lists, never one only the server has; the server reads its own
/// from the folder, listed or not.
#[test]
fn fivem_modules_reach_the_game_only_through_files() {
    for page in [false, true] {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let root = std::env::temp_dir().join(format!("sixm-fx-modules-{page}-{}-{nanos}", std::process::id()));
        let dir = root.join("inv");
        for d in ["modules/a", "data", "web"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        let manifest = format!(
            "fx_version 'cerulean'\ngame 'gta5'\nshared_script 'init.lua'\nserver_script 'secret.lua'\n{}\
             files {{ 'modules/**/client.lua', 'modules/**/shared.lua', 'data/*.lua', 'secret.lua', 'web/index.html' }}",
            if page { "ui_page 'web/index.html'" } else { "" }
        );
        for (path, text) in [
            ("fxmanifest.lua", manifest.as_str()),
            ("init.lua", "side = require(if IsDuplicityVersion() then 'modules.a.server' else 'modules.a.client')"),
            ("modules/a/client.lua", "return require('modules.a.shared') .. ' client'"),
            ("modules/a/shared.lua", "return 'shared'"),
            ("modules/a/server.lua", "return require('modules.a.shared') .. ' server ' .. lib.load('data.items').water"),
            ("data/items.lua", "return { water = 'Water' }"),
            ("secret.lua", "token = 'server only'"),
            ("web/index.html", "<p>inv</p>"),
        ] {
            std::fs::write(dir.join(path), text).unwrap();
        }
        let (m, fx) = fivem::load(&dir, "fxmanifest.lua").unwrap();
        let b = client_bundle("inv", &dir, &m, Some(&fx), &Default::default()).unwrap();
        for f in ["modules/a/client.lua", "modules/a/shared.lua", "data/items.lua"] {
            assert!(b.files.contains_key(f), "{page}: {f} in {:?}", b.files.keys());
        }
        for f in ["modules/a/server.lua", "secret.lua"] {
            assert!(!b.files.contains_key(f), "{page}: {f} in {:?}", b.files.keys());
        }
        // The game's side, from the bundle alone.
        let game = Vm::new("inv", Limits::SERVER, |_| {}).unwrap();
        let files = b.files.clone();
        game.function("files", "read", move |_, path: String| Ok(files.get(&path).cloned())).unwrap();
        game.enable_fivem(&Default::default()).unwrap();
        for s in &b.scripts {
            game.load_fivem(s, &b.files[s]).unwrap();
        }
        assert_eq!(game.eval("return side").unwrap(), json!("shared client"));
        let e = game.load_fivem("x.lua", "require 'modules.a.server'").unwrap_err();
        assert!(e.contains("not found"), "{e}");
        // The server's side, from the folder.
        let server = Vm::new("inv", Limits::SERVER, |_| {}).unwrap();
        server.set("SERVER", true).unwrap();
        fivem::files_api(&server, &dir, "inv", &sixm_script::Calls::default()).unwrap();
        server.enable_fivem(&Default::default()).unwrap();
        for s in &m.server_scripts {
            server.load_fivem(s, &read(&dir, s).unwrap()).unwrap();
        }
        assert_eq!(server.eval("return side").unwrap(), json!("shared server Water"));
        let _ = std::fs::remove_dir_all(root);
    }
}

#[test]
fn a_fivem_resource_runs_on_the_server() {
    let root = fivem_folder("run");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let a = Client::connect(&server.addr.to_string(), "alice", Identity::generate().unwrap()).unwrap();
    let ready = |events: &[Event]| {
        events.iter().any(|e| matches!(e, Event::Connected { .. }))
            && events.iter().any(
                |e| matches!(e, Event::Resources(list) if list.iter().any(|r| r.name == "demo")),
            )
    };
    let startup = events_until(&a, ready);
    assert!(ready(&startup), "{startup:?}");
    a.emit("demo:ask", vec![serde_json::json!(5)]);
    let e = wait_until(
        &a,
        |e| matches!(e, Event::Script { name, .. } if name == "demo:hi"),
    );
    let got = e.iter().find_map(|e| match e {
        Event::Script { name, args } if name == "demo:hi" => Some(args[0].clone()),
        _ => None,
    });
    assert_eq!(got, Some(serde_json::json!({"name": "demo", "a": 5, "times": 1, "version": "2.1"})), "{e:?}");
    r.console("demo one two");
    let said = lines.lock().unwrap().join("\n");
    assert!(said.contains("from 0 one") && said.contains("nil {} false"), "{said}");
    assert!(said.contains("doesn't have: ESXGetThing"), "{said}");
    assert_eq!(std::fs::read_to_string(root.join("demo/out.json")).unwrap(), r#"["one","two"]"#);
    a.close();
    let _ = std::fs::remove_dir_all(root);
}

/// `[convars]` is for the server's scripts alone; the copy a player's game is
/// sent holds `[convars_players]` and nothing else, whatever a name looks like
/// and whatever the player's game asks for.
#[test]
fn a_server_setting_never_reaches_a_players_game_unless_the_host_lists_it_for_players() {
    let root = fivem_folder("convars");
    std::fs::write(
        root.join("demo/server.lua"),
        "print('read ' .. GetConvar('mysql_connection_string', 'none') .. ' ' .. GetConvar('sv_hostname', 'none') .. ' ' .. GetConvar('shop_name', 'none') .. ' ' .. GetConvarInt('shop_cap', 0) .. ' ' .. tostring(GetConvarBool('shop_open', false)) .. ' ' .. convar.get('shop_name'))",
    )
    .unwrap();
    let native = root.join("native");
    std::fs::create_dir_all(&native).unwrap();
    for (file, text) in [
        ("resource.toml", "server_scripts = [\"server.luau\"]\nclient_scripts = [\"client.luau\"]\n"),
        ("server.luau", "print('native ' .. convar.get('mysql_connection_string') .. ' ' .. convar.get('shop_cap') .. ' ' .. tostring(convar.get('missing')) .. ' ' .. convar.get('missing', 'none'))"),
        ("client.luau", "print('client')"),
    ] {
        std::fs::write(native.join(file), text).unwrap();
    }
    let convars = toml::from_str::<crate::config::Config>(
        "[convars]\nmysql_connection_string = \"the-private-value\"\nsv_hostname = \"the-sv-value\"\nSV_Token = \"another-private-value\"\n[convars_players]\nshop_name = \"Corner\"\nshop_cap = 12\nshop_open = true\n",
    )
    .unwrap()
    .convars()
    .unwrap();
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
        crate::database::Engine::new(root.join("data"), Default::default()),
        Default::default(),
        &server,
        root.clone(),
        Admins::default(),
        (Default::default(), convars),
        false,
        move |line| l.lock().unwrap().push(line),
    );
    let a = Client::connect(
        &server.addr.to_string(),
        "alice",
        Identity::generate().unwrap(),
    )
    .unwrap();
    // Until both scripts printed (or 20 s): they load on the resources' thread.
    let end = Instant::now() + Duration::from_secs(20);
    let said = loop {
        let said = lines.lock().unwrap().join("\n");
        if (said.contains("read ") && said.contains("native ")) || Instant::now() > end {
            break said;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(
        said.contains("read the-private-value the-sv-value Corner 12 true Corner"),
        "the server reads every setting: {said}"
    );
    assert!(said.contains("native the-private-value 12 nil none"), "a native script reads them too: {said}");
    a.fetch("native");
    let got = bundle_events(&a, "native");
    let native = got.iter().find_map(|e| match e {
        Event::Bundle(b) if b.name == "native" => Some(b),
        _ => None,
    });
    let native = native.unwrap_or_else(|| panic!("the native bundle came: {got:?}"));
    assert!(!native.files.contains_key(sixm_script::fivem::INDEX), "{:?}", native.files.keys());
    for (path, text) in &native.files {
        assert!(!text.contains("private-value") && !text.contains("the-sv-value") && !text.contains("Corner"), "{path}");
    }
    a.fetch("demo");
    let got = bundle_events(&a, "demo");
    let bundle = got.iter().find_map(|e| match e {
        Event::Bundle(b) if b.name == "demo" => Some(b),
        _ => None,
    });
    let bundle = bundle.unwrap_or_else(|| panic!("the bundle came: {got:?}"));
    let info: sixm_script::fivem::Info =
        serde_json::from_str(&bundle.files[sixm_script::fivem::INDEX]).unwrap();
    let want: BTreeMap<String, String> = [
        ("shop_name", "Corner"),
        ("shop_cap", "12"),
        ("shop_open", "true"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    assert_eq!(info.convars, want);
    for (path, text) in &bundle.files {
        assert!(
            !text.contains("private-value")
                && !text.contains("the-sv-value")
                && !text.to_lowercase().contains("mysql_connection_string")
                && !text.to_lowercase().contains("sv_"),
            "{path}"
        );
    }
    // The server prints no setting's value except what the script itself printed.
    assert!(
        !said.contains("another-private-value"),
        "the server's lines leak a setting: {said}"
    );
    a.close();
    let _ = std::fs::remove_dir_all(root);
}

/// `convar.get`: a setting as text, `default` (or nil) for a name the host
/// didn't set, case-sensitive like `GetConvar`; a name that is not text raises.
#[test]
fn convar_get_reads_the_hosts_settings() {
    let vm = Vm::new("settings", Limits::SERVER, |_| {}).unwrap();
    convar_api(&vm, [("webhook".to_owned(), "https://example.invalid/hook".to_owned()), ("cap".to_owned(), "12".to_owned())].into()).unwrap();
    let get = |call: &str| vm.eval(&format!("return tostring({call})")).unwrap().as_str().unwrap().to_owned();
    assert_eq!(get("convar.get('webhook')"), "https://example.invalid/hook");
    assert_eq!(get("convar.get('webhook', 'other')"), "https://example.invalid/hook");
    assert_eq!(get("type(convar.get('cap'))"), "string");
    assert_eq!(get("convar.get('missing')"), "nil");
    assert_eq!(get("convar.get('missing', 'none')"), "none");
    assert_eq!(get("convar.get('missing', 5)"), "5");
    assert_eq!(get("convar.get('Webhook')"), "nil");
    assert_eq!(get("convar.get('\\255', 'none')"), "none");
    for bad in ["", "nil", "1", "{}"] {
        let e = vm.eval(&format!("return convar.get({bad})")).unwrap_err();
        assert!(e.contains("convar.get: give the setting's name as text"), "{bad}: {e}");
    }
}

/// How many `name` events are among `events`, and the first argument of each.
fn heard(events: &[Event], name: &str) -> Vec<Json> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Script { name: n, args } if n == name => Some(args.first().cloned().unwrap_or(Json::Null)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_script_limits_how_often_each_player_sends_an_event() {
    let root = std::env::temp_dir().join(format!("sixm-limits-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("shop");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(dir.join("server.luau"), r#"
        net.limit("shop:buy", 3, 3000)
        net.limit("shop:ping", 1, 300)
        net.on("shop:buy", function(src) net.emit(src, "shop:done", 1) end)
        net.on("shop:ping", function(src) net.emit(src, "shop:pong", 1) end)
        on("net_limited", function(src, name) net.emit(src, "shop:limited", name) end)
        register_command("unlimit", function() print("cleared", net.limit("shop:buy", nil)) end, {restricted = true})
        for _, bad in {{"shop:buy", 0, 10}, {"shop:buy", 1.5, 10}, {"shop:buy", 1, 3600001}, {"", 1, 10}, {5, 1, 10}} do
            local ok, why = pcall(net.limit, bad[1], bad[2], bad[3])
            print("bad", ok, why)
        end
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    wait(&a, 400);
    wait(&b, 10);
    {
        let said = lines.lock().unwrap().join("\n");
        assert_eq!(said.matches("bad false").count(), 5, "{said}");
        assert_eq!(said.matches("net.limit: ").count(), 5, "every refusal says where it is from: {said}");
    }

    // Eight in a burst: three pass, the rest are dropped, and the resource is told once.
    for _ in 0..8 {
        a.emit("shop:buy", vec![]);
    }
    let e = wait(&a, 600);
    assert_eq!(heard(&e, "shop:done").len(), 3, "{e:?}");
    assert_eq!(heard(&e, "shop:limited"), [json!("shop:buy")]);
    assert!(!e.iter().any(|e| matches!(e, Event::Disconnected(_))), "nobody is kicked");
    // Another player has counts of their own.
    for _ in 0..2 {
        b.emit("shop:buy", vec![]);
    }
    let e = wait(&b, 400);
    assert_eq!((heard(&e, "shop:done").len(), heard(&e, "shop:limited").len()), (2, 0));

    // A short window frees up again.
    a.emit("shop:ping", vec![]);
    a.emit("shop:ping", vec![]);
    assert_eq!(heard(&wait(&a, 400), "shop:pong").len(), 1);
    a.emit("shop:ping", vec![]);
    assert_eq!(heard(&wait(&a, 400), "shop:pong").len(), 1, "the window has moved on");

    // A restart starts its limits, and everyone's counts, over.
    assert!(r.console("restart shop").contains("restarted"));
    for _ in 0..4 {
        a.emit("shop:buy", vec![]);
    }
    let e = wait(&a, 500);
    assert_eq!((heard(&e, "shop:done").len(), heard(&e, "shop:limited").len()), (3, 1));

    // Taken away, the event is not limited.
    r.console("unlimit");
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("cleared true")));
    for _ in 0..6 {
        a.emit("shop:buy", vec![]);
    }
    let e = wait(&a, 500);
    assert_eq!((heard(&e, "shop:done").len(), heard(&e, "shop:limited").len()), (6, 0));

    a.close();
    b.close();
    drop(r);
    let _ = std::fs::remove_dir_all(root);
}

/// A limit set in a resource's last callback (`resource_stopping`) goes
/// with it, on a stop and on a restart: nothing is left throttling the
/// resources that are still running.
#[test]
fn a_limit_set_while_stopping_goes_with_the_resource() {
    let root = std::env::temp_dir().join(format!("sixm-limits-stop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (name, script) in [
        ("listener", r#"net.on("shop:buy", function(src) net.emit(src, "shop:done", 1) end)"#),
        ("parting", r#"on("resource_stopping", function() print("parting", net.limit("shop:buy", 1, 3600000)) end)"#),
    ] {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
        std::fs::write(dir.join("server.luau"), script).unwrap();
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let a = Client::connect(&server.addr.to_string(), "alice", Identity::generate().unwrap()).unwrap();
    wait(&a, 400);
    for console in ["restart parting", "stop parting"] {
        assert!(!r.console(console).contains("not"), "{console}");
        assert!(lines.lock().unwrap().iter().any(|l| l.contains("parting true")), "the callback set its limit");
        lines.lock().unwrap().clear();
        for _ in 0..3 {
            a.emit("shop:buy", vec![]);
        }
        assert_eq!(heard(&wait(&a, 500), "shop:done").len(), 3, "after {console}: no limit left");
    }
    a.close();
    drop(r);
    let _ = std::fs::remove_dir_all(root);
}

/// An error in a resource's own stop handler, sixm's or FiveM's, is in the
/// log: on a restart, on a stop and when the server itself stops.
#[test]
fn an_error_in_a_stop_handler_is_told() {
    let root = OwnedTempDir::new("sixm-stop-errors");
    for (name, manifest, text, file, script) in [
        (
            "bank",
            "resource.toml",
            "server_scripts = [\"server.luau\"]\n",
            "server.luau",
            r#"on("resource_stopping", function() error("not saved") end)"#,
        ),
        (
            "fxbank",
            "fxmanifest.lua",
            "fx_version 'cerulean'\ngame 'gta5'\nserver_script 'server.lua'\n",
            "server.lua",
            "AddEventHandler('onResourceStop', function(name)\n\
             if name == GetCurrentResourceName() then error('not saved') end\nend)",
        ),
    ] {
        let dir = root.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join(manifest), text).unwrap();
        std::fs::write(dir.join(file), script).unwrap();
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let dir = root.path().to_path_buf();
    let r = Resources::start(&server, dir, Admins::default(), move |line| {
        l.lock().unwrap().push(line)
    });
    let told = |name: &str| {
        let by = format!("[{name}] error");
        let lines = lines.lock().unwrap();
        lines
            .iter()
            .filter(|l| l.starts_with(&by) && l.contains("not saved"))
            .count()
    };
    for name in ["bank", "fxbank"] {
        assert!(
            r.console(&format!("restart {name}")).contains("restarted"),
            "{name}"
        );
        assert_eq!(told(name), 1, "{name} restarted");
        assert!(
            r.console(&format!("stop {name}")).contains("stopped"),
            "{name}"
        );
        assert_eq!(told(name), 2, "{name} stopped");
        assert!(
            r.console(&format!("start {name}")).contains("started"),
            "{name}"
        );
    }
    assert!(r.settle(Duration::from_secs(5)));
    assert_eq!((told("bank"), told("fxbank")), (3, 3), "the server stopped");
}

/// What a script stores when a player leaves is on the disk before a server
/// that stops has ended.
#[test]
fn a_stopping_server_keeps_what_player_left_stores() {
    let root = std::env::temp_dir().join(format!("sixm-goodbye-{}", std::process::id()));
    let dir = root.join("keeper");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    let script = "on(\"player_left\", function(p)\n\
        local till = os.clock() + 0.05\n\
        while os.clock() < till do end\n\
        store.set(\"last\", p.name)\nend)\n";
    std::fs::write(dir.join("server.luau"), script).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let mut server = rt.block_on(start(options, |_| {})).unwrap();
    let r = Resources::start(&server, root.clone(), Admins::default(), |l| eprintln!("{l}"));
    let a = Client::connect(&server.addr.to_string(), "alice", Identity::generate().unwrap()).unwrap();
    joined(&a);
    assert!(rt.block_on(server.goodbye()) && r.settle(Duration::from_secs(2)));
    assert!(crate::store::flush(Duration::from_secs(2)));
    let kept = std::fs::read_to_string(dir.join("store.json")).unwrap();
    assert!(kept.contains("alice"), "{kept}");
    a.close();
    let _ = std::fs::remove_dir_all(root);
}

/// `examples/fivem_port`, as the porting guide has it: the script as FiveM
/// has it, ported with the bridge, and written anew.
#[test]
fn the_porting_guides_examples_run() {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().flatten() {
            std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
    let examples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for version in ["original", "quick_port", "full_port"] {
        let root = std::env::temp_dir().join(format!("sixm-port-{version}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        copy(&examples.join("fivem_port").join(version), &root.join("meetup"));
        copy(&examples.join("sixm_bridge"), &root.join("sixm_bridge"));
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let l = lines.clone();
        let owner = Identity::generate().unwrap();
        let admins = Admins::default();
        admins.write().unwrap().insert(owner.public_hex());
        let _r = Resources::start(&server, root.clone(), admins, move |line| l.lock().unwrap().push(line));
        let a = Client::connect(&server.addr.to_string(), "alice", owner).unwrap();
        let b = Client::connect(&server.addr.to_string(), "bob", Identity::generate().unwrap()).unwrap();
        joined(&a);
        joined(&b);
        for (c, x) in [(&a, 10.0), (&b, 300.0)] {
            c.send_state(PlayerState { seq: 1, pos: [x, 20.0, 30.0], ..PlayerState::default() });
        }
        let log = || lines.lock().unwrap().join("\n");
        let until = Instant::now() + Duration::from_secs(20);
        while Instant::now() < until && !log().contains("meetup 1.0 started") {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(log().contains("meetup 1.0 started") && !log().contains("doesn't have"), "{version}: {}", log());

        let heard = |e: &[Event], text: &str| said(e).iter().any(|(_, _, t)| t.contains(text));
        let go = |wanted: &str, e: &[Event]| e.iter().find_map(|e| match e {
            Event::Script { name, args } if name == wanted => Some(args.clone()),
            _ => None,
        });
        b.command("meet");
        assert!(heard(&events_until(&b, |e| heard(e, "No meet is set yet.")), "No meet is set yet."), "{version}");
        // Admins only: the refused `setmeet` is told nothing, and the `meet` after it, from the same
        // player, still finds no meet. The refusal is checked up to that reply, not for a fixed time.
        b.command("setmeet");
        b.command("meet");
        let e = events_until(&b, |e| heard(e, "No meet is set yet."));
        assert!(heard(&e, "No meet is set yet.") && !heard(&e, "The meet has moved."), "{version}: {}", log());
        a.command("setmeet");
        assert!(heard(&events_until(&b, |e| heard(e, "The meet has moved.")), "The meet has moved."), "{version}: {}", log());

        b.command("meet");
        let e = events_until(&b, |e| go("sixm_bridge:teleport", e).is_some() || go("meetup:go", e).is_some());
        match version {
            "quick_port" => assert_eq!(go("sixm_bridge:teleport", &e).map(|a| a.iter().filter_map(Json::as_f64).collect::<Vec<_>>()), Some(vec![10.0, 20.0, 30.0]), "{e:?}"),
            _ => assert_eq!(go("meetup:go", &e).map(|a| (a[0]["x"].as_f64(), a[0]["z"].as_f64())), Some((Some(10.0), Some(30.0))), "{e:?}"),
        }
        // The car is waited for where the script makes one. The script as it was asks the game for the
        // car, which has no such function yet: there the later `meet` reply ends the wait instead.
        b.command("meetcar");
        b.command("meet");
        let e = events_until(&b, |e| {
            let car = e.iter().any(|e| matches!(e, Event::Object(_)));
            let met = go("sixm_bridge:teleport", e).is_some() || go("meetup:go", e).is_some();
            met && (car || version == "original")
        });
        let cars = e.iter().filter(|e| matches!(e, Event::Object(_))).count();
        assert_eq!(cars, usize::from(version != "original"), "{version}: {e:?} {}", log());
        assert!(!log().contains("error"), "{version}: {}", log());
        a.close();
        b.close();
        let _ = std::fs::remove_dir_all(root);
    }
}

#[test]
fn equipment_grants_are_local_to_one_recipient_and_limited() {
    for (policy, granted) in [("admins", false), ("everyone", true), ("nobody", false), ("bad", false)] {
        let vm = Vm::new("weapons", Limits::SERVER, |_| {}).unwrap();
        vm.set("weapon_list", "pistol 362c337e\nspistol 362c337e\n").unwrap();
        vm.load("fixture", r#"
            clock, count, admin = 0, 0, false
            function now() return clock end
            function is_admin(id) return admin end
            function player(id) return if id == 7 then {pos={}} else nil end
            function net.emit(id, event, key)
                assert(id == 7)
                if event == "weapons:apply" then
                    assert(key == "362c337e")
                    count += 1
                end
            end
        "#).unwrap();
        let src = include_str!("../../resources/weapons/server.luau")
            .replace("local access = \"admins\"", &format!("local access = \"{policy}\""));
        vm.load("server.luau", &src).unwrap();
        let run = |query: &str| {
            vm.load("advance", "clock += 3").unwrap();
            vm.command("weapon", 7, &[query.to_owned()], "").unwrap().unwrap();
        };
        run("pis");
        run(".*");
        run("");
        assert!(vm.fire_net("weapons:script", Some(7), &[json!(7), json!("pistol")]).is_empty());
        assert!(vm.fire_net("weapons:pick", Some(7), &[json!("pistol"), json!(8)]).is_empty());
        assert_eq!(vm.eval("return count").unwrap(), json!(0));
        run("PISTOL");
        assert!(vm.fire("weapons:script", &[json!(7), json!("pistol")]).is_empty());
        assert_eq!(vm.eval("return count").unwrap(), json!(u8::from(granted)));
        vm.load("admin", "admin = true; clock += 3").unwrap();
        assert!(vm.fire("weapons:script", &[json!(7), json!("spis")]).is_empty());
        let extra = u8::from(policy == "admins" || granted);
        assert_eq!(vm.eval("return count").unwrap(), json!(u8::from(granted) + extra));
    }
}

/// A host adds a gun beyond the tested ones only with `untested`; each client
/// is told the extra hashes before the page, and nothing else is let through.
#[test]
fn untested_guns_need_the_mark_and_reach_the_client() {
    let load = |list: &str| {
        let vm = Vm::new("weapons", Limits::SERVER, |_| {}).unwrap();
        vm.set("weapon_list", list).unwrap();
        vm.load("fixture", r#"
            sent = {}
            function now() return 0 end
            function is_admin(id) return true end
            function player(id) return if id == 7 then {pos={}} else nil end
            function net.on(event, f) if event == "weapons:list" then list = f end end
            function net.emit(id, event, value, extras) table.insert(sent, {event, value, extras}) end
        "#).unwrap();
        vm.load("server.luau", include_str!("../../resources/weapons/server.luau")).map(|()| vm)
    };
    assert!(load("[melee]\nmetal-bat a856495a\n").is_err(), "no mark, not tested");
    assert!(load("[melee]\nmetal-bat a856495 untested\n").is_err(), "7 digits");
    assert!(load("[melee]\nmetal-bat a856495a maybe\n").is_err(), "other mark");
    let vm = load("[pistols]\npistol 362c337e\n[melee]\nmetal-bat A856495A untested\n").unwrap();
    vm.load("open", "list(7)").unwrap();
    assert_eq!(vm.eval("return sent[1][1]").unwrap(), json!("weapons:allowed"));
    assert_eq!(vm.eval("return sent[1][2]").unwrap(), json!(["a856495a"]));
    assert_eq!(vm.eval("return sent[2][1]").unwrap(), json!("weapons:page"));
    let vm = load("pistol 362c337e\n").unwrap();
    vm.load("open", "list(7)").unwrap();
    assert_eq!(vm.eval("return #sent").unwrap(), json!(1), "tested only: no extra list");
}

/// The four guns tested after the first 15 need no mark, under their own kind
/// only. Their hashes still go out as extras, so a game from before they were
/// tested (one that knows `untested`) takes them, with or without the mark.
#[test]
fn guns_tested_later_need_no_mark_and_still_reach_an_older_game() {
    let load = |list: &str| {
        let vm = Vm::new("weapons", Limits::SERVER, |_| {}).unwrap();
        vm.set("weapon_list", list).unwrap();
        vm.load("fixture", r#"
            sent, clock = {}, 0
            function now() return clock end
            function is_admin(id) return true end
            function player(id) return if id == 7 then {pos={}} else nil end
            function net.on(event, f) if event == "weapons:list" then list = f end end
            function net.emit(id, event, value, extras) table.insert(sent, {event, value, extras}) end
        "#).unwrap();
        vm.load("server.luau", include_str!("../../resources/weapons/server.luau")).map(|()| vm)
    };
    let four = ["a13bcf8e", "241c85a2", "01b42dd9", "7f0243fe"];
    let rows = "[rifles]\nassault-rifle a13bcf8e\nw-10 241c85a2\nhind 01b42dd9\n[pistols]\nspare-pistol 7f0243fe\n";
    let vm = load(rows).unwrap();
    vm.load("open", "list(7)").unwrap();
    assert_eq!(vm.eval("return sent[1]").unwrap(), json!(["weapons:allowed", four]));
    assert_eq!(vm.eval("return sent[2][1]").unwrap(), json!("weapons:page"));
    assert!(vm.fire("weapons:script", &[json!(7), json!("hind")]).is_empty());
    assert_eq!(vm.eval("return sent[3]").unwrap(), json!(["weapons:apply", "01b42dd9", four]));
    // A list written before, with the mark, loads and sends the same.
    let vm = load("[rifles]\nassault-rifle a13bcf8e untested\n").unwrap();
    vm.load("open", "list(7)").unwrap();
    assert_eq!(vm.eval("return sent[1]").unwrap(), json!(["weapons:allowed", ["a13bcf8e"]]));
    // Under another kind it is as unknown as before.
    assert!(load("[pistols]\nassault-rifle a13bcf8e\n").is_err());
    assert!(load("[rifles]\nspare-pistol 7f0243fe\n").is_err());
    assert!(load("[melee]\nw-10 241c85a2\n").is_err());
    // The shipped list loads and sends no extras.
    let vm = load(include_str!("../../resources/weapons/weapons.txt")).unwrap();
    vm.load("open", "list(7)").unwrap();
    assert_eq!(vm.eval("return sent[1][1]").unwrap(), json!("weapons:page"));
}

/// How weapons 1.3's `server.luau` reads `weapons.txt`, copied as it shipped
/// (its first 45 lines; the rest does not look at the rows).
const WEAPONS_1_3_LIST: &str = r##"-- Host choice: admins, everyone or nobody. Unknown values deny all.
local access = "admins"
local names, ids, used, opened = {}, {}, {}, {}
local kinds = {"rifles", "pistols", "melee", "thrown", "tools"}
local verified = {
    rifles = {"13a8dc79"},
    pistols = {"362c337e"},
    melee = {"29e48687", "0208ac5f", "027df103", "ed6e6008", "6b992eee", "d39bacd9"},
    thrown = {"517ab3f0", "25eae03c", "c24e18bf", "82ace2d4"},
    tools = {"eba4bbde", "9b1c613c", "ccca787d"},
}
local groups, available = {}, {}
local untested = {} -- hashes beyond the tested ones; each client is told them
local kind = "pistols" -- legacy single-item list
for line in weapon_list:gmatch("[^\r\n]+") do
    if line:sub(1, 1) == "#" then continue end
    local header = line:match("^%[([a-z]+)%]%s*$")
    if header then
        assert(verified[header], "Unknown equipment kind")
        kind = header
        continue
    end
    -- "name hash" for a tested gun, "name hash untested" for one the host adds
    -- on purpose. Untested guns can crash or desync: try each with a second player.
    local name, key, mark = line:match("^([a-z0-9_-]+)%s+(%x+)%s*(%l*)%s*$")
    key = key and key:lower()
    local extra = mark == "untested" and key and #key == 8 and tonumber(key, 16) ~= 0
        and not table.find(verified[kind], key)
    assert(name and #name <= 40 and (mark == "" or mark == "untested")
        and (table.find(verified[kind], key) or extra)
        and not verified[name] and not ids[name] and #names < 99, "Invalid equipment entry")
    if extra and not table.find(untested, key) then
        assert(#untested < 256, "Too many untested equipment entries")
        table.insert(untested, key)
    end
    table.insert(names, name)
    ids[name] = key
    groups[kind] = groups[kind] or {}
    table.insert(groups[kind], name)
end
assert(#names > 0, "Empty equipment list")
for _, group in kinds do
    if groups[group] then table.insert(available, group) end
end
table.sort(names)
"##;

/// The updater replaces a stock `weapons.txt` but keeps a `server.luau` the
/// host edited (to set `access`), so the shipped list must also load with the
/// `server.luau` from before 1.4.
#[test]
fn the_shipped_weapon_list_loads_with_an_earlier_server_script() {
    let shipped = include_str!("../../resources/weapons/weapons.txt");
    for (script, src) in [
        ("1.3", WEAPONS_1_3_LIST),
        ("this one", include_str!("../../resources/weapons/server.luau")),
    ] {
        let vm = Vm::new("weapons", Limits::SERVER, |_| {}).unwrap();
        vm.set("weapon_list", shipped).unwrap();
        vm.load("fixture", r#"
            function now() return 0 end
            function is_admin(id) return true end
            function player(id) return nil end
        "#).unwrap();
        // The rows it took, read at the end of the script where its locals are in scope.
        let src = format!("{src}\nrows, extras = #names, #untested\n");
        if let Err(e) = vm.load("server.luau", &src) {
            panic!("the shipped weapons.txt does not load with the {script} server.luau: {e}");
        }
        assert_eq!(vm.eval("return rows").unwrap(), json!(15), "{script}");
        assert_eq!(vm.eval("return extras").unwrap(), json!(0), "{script}");
    }
}

/// A command or script grant of a host-added gun works on a fresh client (no
/// menu opened yet): the extras ride in the grant itself. A tested gun's grant
/// stays as it was, so older clients get exactly what they got before.
#[test]
fn a_grant_of_an_untested_gun_carries_the_extras() {
    let vm = Vm::new("weapons", Limits::SERVER, |_| {}).unwrap();
    vm.set("weapon_list", "[pistols]\npistol 362c337e\n[melee]\nmetal-bat a856495a untested\n").unwrap();
    vm.load("fixture", r#"
        sent, clock = {}, 0
        function now() return clock end
        function is_admin(id) return true end
        function player(id) return if id == 7 then {pos={}} else nil end
        function net.emit(id, event, value, extras) table.insert(sent, {event, value, extras}) end
    "#).unwrap();
    vm.load("server.luau", include_str!("../../resources/weapons/server.luau")).unwrap();
    assert!(vm.fire("weapons:script", &[json!(7), json!("metal")]).is_empty());
    assert_eq!(vm.eval("return sent[1]").unwrap(), json!(["weapons:apply", "a856495a", ["a856495a"]]));
    vm.load("later", "clock = 10").unwrap();
    assert!(vm.fire("weapons:script", &[json!(7), json!("pistol")]).is_empty());
    assert_eq!(vm.eval("return sent[2]").unwrap(), json!(["weapons:apply", "362c337e"]));
}

/// The client takes the extras from the grant before stepping, so the game
/// side can check the gun; an older game side without `weapon_allow` just steps.
#[test]
fn a_fresh_client_takes_the_extras_with_the_grant() {
    let vm = Vm::new("weapons", Limits::CLIENT, |_| {}).unwrap();
    vm.load("fixture", r#"
        ui = { notify = function(text) notice = text end }
        order = {}
        function weapon_step(key) if key then table.insert(order, "step " .. key) end return "done" end
    "#).unwrap();
    vm.load("client.luau", include_str!("../../resources/weapons/client.luau")).unwrap();
    // Older game side: no weapon_allow, the grant still steps (and the game refuses it there).
    assert!(vm.fire_net("weapons:apply", None, &[json!("a856495a"), json!(["a856495a"])]).is_empty());
    vm.load("bridge", r#"function weapon_allow(list) table.insert(order, "allow " .. list[1]) end"#).unwrap();
    assert!(vm.fire_net("weapons:apply", None, &[json!("a856495a"), json!(["a856495a"])]).is_empty());
    assert!(vm.fire_net("weapons:apply", None, &[json!("362c337e")]).is_empty());
    assert_eq!(
        vm.eval("return order").unwrap(),
        json!(["step a856495a", "allow a856495a", "step a856495a", "step 362c337e"])
    );
}

#[test]
fn equipment_polls_once_and_older_clients_do_not_need_the_bridge() {
    let vm = Vm::new("weapons", Limits::CLIENT, |_| {}).unwrap();
    vm.load("fixture", "ui = { notify = function(text) notice = text end }; starts, polls = 0, 0").unwrap();
    vm.load("client.luau", include_str!("../../resources/weapons/client.luau")).unwrap();
    let receive = || assert!(vm.fire_net("weapons:apply", None, &[json!("362c337e")]).is_empty());
    receive();
    vm.load("bridge", r#"
        function weapon_step(key)
            if key then starts += 1; return "waiting" end
            polls += 1
            return "done"
        end
    "#).unwrap();
    receive();
    assert!(vm.fire_net("weapons:apply", None, &[json!("ccca787d")]).is_empty());
    assert_eq!(vm.eval("return notice").unwrap(), json!("Still waiting for your last choice. Try again when it finishes."));
    for _ in 0..3 { assert!(vm.fire("tick", &[]).is_empty()); }
    assert_eq!(vm.eval("return {starts, polls}").unwrap(), json!([1, 1]));
}

/// `give_weapon(id, name, {select = false})` only gives, `select_weapon`
/// only selects (a listed weapon or bare hands, never given), and a plain
/// grant goes out exactly as before, so older games see no change.
#[test]
fn a_grant_can_give_only_and_a_script_can_select_bare_hands() {
    let vm = Vm::new("weapons", Limits::SERVER, |_| {}).unwrap();
    vm.set("weapon_list", "[pistols]\npistol 362c337e\n[melee]\nmetal-bat a856495a untested\n").unwrap();
    vm.load("fixture", r##"
        sent, clock, admin = {}, 0, true
        function now() return clock end
        function is_admin(id) return admin end
        function player(id) return if id == 7 then {pos={}} else nil end
        function net.emit(id, event, ...)
            local key, extras, way = ...
            table.insert(sent, {id, event, key, extras or "-", way or "-", select("#", ...)})
        end
        function last() local s = sent[#sent]; sent = {}; return s end
    "##).unwrap();
    vm.load("server.luau", include_str!("../../resources/weapons/server.luau")).unwrap();
    let last = || vm.eval("return last()").unwrap();
    let later = |s: &str| vm.load("later", &format!("clock += {s}")).unwrap();
    // As before: the key alone.
    assert!(vm.fire("weapons:script", &[json!(7), json!("pistol")]).is_empty());
    assert_eq!(last(), json!([7, "weapons:apply", "362c337e", "-", "-", 1]));
    later("3");
    assert!(vm.fire("weapons:script", &[json!(7), json!("pistol"), json!("give")]).is_empty());
    assert_eq!(last(), json!([7, "weapons:apply", "362c337e", "-", "give", 3]));
    later("3");
    assert!(vm.fire("weapons:script", &[json!(7), json!("metal"), json!("give")]).is_empty());
    assert_eq!(last(), json!([7, "weapons:apply", "a856495a", ["a856495a"], "give", 3]));
    // A listed hash is taken as its name, in any case, either way; an
    // unlisted one is no match.
    later("3");
    assert!(vm.fire("weapons:script", &[json!(7), json!("362C337E"), json!("give")]).is_empty());
    assert_eq!(last(), json!([7, "weapons:apply", "362c337e", "-", "give", 3]));
    later("3");
    assert!(vm.fire("weapons:script", &[json!(7), json!("362c337e")]).is_empty());
    assert_eq!(last(), json!([7, "weapons:apply", "362c337e", "-", "-", 1]));
    later("3");
    assert!(vm.fire("weapons:script", &[json!(7), json!("6b992eee")]).is_empty());
    assert_eq!(last(), json!([7, "chat:add", {"kind": "system", "text": "No match. /weapon lists kinds."}, "-", "-", 1]));
    // Not a way: nothing is sent.
    later("3");
    assert!(vm.fire("weapons:script", &[json!(7), json!("pistol"), json!("select")]).is_empty());
    assert!(vm.fire("weapons:script", &[json!(7), json!("pistol"), json!(false)]).is_empty());
    assert_eq!(last(), json!(null));

    // Selecting gives nothing, so it is not kept for admins.
    vm.load("admin", "admin = false").unwrap();
    assert!(vm.fire("weapons:select", &[json!(7), json!("unarmed")]).is_empty());
    assert_eq!(last(), json!([7, "weapons:apply", "5595784f", "-", "select", 3]));
    // One a second per player.
    assert!(vm.fire("weapons:select", &[json!(7), json!("pistol")]).is_empty());
    assert_eq!(last(), json!(null));
    later("1");
    assert!(vm.fire("weapons:select", &[json!(7), json!("PISTOL")]).is_empty());
    assert_eq!(last(), json!([7, "weapons:apply", "362c337e", "-", "select", 3]));
    later("1");
    assert!(vm.fire("weapons:select", &[json!(7), json!("A856495A")]).is_empty());
    assert_eq!(last(), json!([7, "weapons:apply", "a856495a", ["a856495a"], "select", 3]));
    // Only what is on the list, by its whole name or hash, for a player here;
    // a refused one does not use up the second.
    later("1");
    for what in [json!("pis"), json!("13a8dc79"), json!("rifles"), json!(""), json!(5)] {
        assert!(vm.fire("weapons:select", &[json!(7), what]).is_empty());
    }
    assert!(vm.fire("weapons:select", &[json!(9), json!("pistol")]).is_empty());
    // A player's game cannot ask for it.
    assert!(vm.fire_net("weapons:select", Some(7), &[json!(7), json!("pistol")]).is_empty());
    assert_eq!(last(), json!(null));
    assert!(vm.fire("weapons:select", &[json!(7), json!("5595784F")]).is_empty());
    assert_eq!(last(), json!([7, "weapons:apply", "5595784f", "-", "select", 3]));
}

/// The client hands the way to its game, and only to a game that has it: an
/// older one would give and select whatever it was asked.
#[test]
fn the_client_gives_or_selects_only_with_a_game_that_can() {
    let vm = Vm::new("weapons", Limits::CLIENT, |_| {}).unwrap();
    vm.load("fixture", r#"
        ui = { notify = function(text) notice = text end }
        order = {}
        function weapon_step(key, way)
            if key then table.insert(order, key .. " " .. (way or "both")) end
            return "done"
        end
        function weapon_allow(list) table.insert(order, "allow " .. list[1]) end
    "#).unwrap();
    vm.load("client.luau", include_str!("../../resources/weapons/client.luau")).unwrap();
    let apply = |args: &[Json]| assert!(vm.fire_net("weapons:apply", None, args).is_empty());
    apply(&[json!("362c337e"), json!(null), json!("give")]);
    apply(&[json!("5595784f"), json!(null), json!("select")]);
    assert_eq!(vm.eval("return notice").unwrap(), json!("Update NextM to use equipment."));
    assert_eq!(vm.eval("return #order").unwrap(), json!(0));
    vm.load("game", r#"weapon_ways = {"give", "select"}"#).unwrap();
    apply(&[json!("362c337e")]);
    apply(&[json!("362c337e"), json!(null), json!("give")]);
    apply(&[json!("5595784f"), json!(null), json!("select")]);
    apply(&[json!("a856495a"), json!(["a856495a"]), json!("select")]);
    // Not a way: ignored, not given and selected.
    apply(&[json!("362c337e"), json!(null), json!("hold")]);
    apply(&[json!("362c337e"), json!(null), json!(1)]);
    assert_eq!(
        vm.eval("return order").unwrap(),
        json!(["362c337e both", "362c337e give", "5595784f select", "allow a856495a", "a856495a select"])
    );
}

/// A give-only request that waits (the game putting back what was held) holds
/// the one-request lock only until its step finishes; a plain grant after it
/// is taken, and one during it is told to wait, not lost silently.
#[test]
fn a_plain_grant_after_a_give_only_one_is_still_taken() {
    let vm = Vm::new("weapons", Limits::CLIENT, |_| {}).unwrap();
    vm.load("fixture", r#"
        ui = { notify = function(text) table.insert(notices, text) end }
        notices, order, left = {}, {}, 0
        weapon_ways = {"give", "select"}
        function weapon_step(key, way)
            if key then table.insert(order, key .. " " .. (way or "both")) left = 3 end
            if left > 0 then left -= 1 return "waiting" end
            return if way == "give" or key == nil then "Equipment given." else "Equipment selected."
        end
    "#).unwrap();
    vm.load("client.luau", include_str!("../../resources/weapons/client.luau")).unwrap();
    let apply = |args: &[Json]| assert!(vm.fire_net("weapons:apply", None, args).is_empty());
    let tick = || assert!(vm.fire("tick", &[]).is_empty());
    apply(&[json!("362c337e"), json!(null), json!("give")]);
    tick();
    apply(&[json!("6b992eee")]);
    assert_eq!(vm.eval("return notices[#notices]").unwrap(), json!("Still waiting for your last choice. Try again when it finishes."));
    for _ in 0..3 { tick(); }
    assert_eq!(vm.eval("return notices[#notices]").unwrap(), json!("Equipment given."));
    apply(&[json!("6b992eee")]);
    assert_eq!(vm.eval("return order").unwrap(), json!(["362c337e give", "6b992eee both"]));
}

/// Through a real server: `give_weapon` with `{select = false}` and
/// `select_weapon` reach the weapons resource with their way; a plain
/// `give_weapon` reaches it as it always did, and a player cannot raise them.
#[test]
fn give_and_select_weapon_reach_the_weapons_resource() {
    let root = std::env::temp_dir().join(format!("sixm-select-weapon-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("arms")).unwrap();
    std::fs::write(root.join("arms/resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    let script = r#"
        register_command("arm_give", function(src, args) give_weapon(src, args[1], {select = false}) end)
        register_command("arm_both", function(src, args) give_weapon(src, args[1]) end)
        register_command("arm_too", function(src, args) give_weapon(src, args[1], {select = true}) end)
        register_command("arm_hands", function(src, args) select_weapon(src, args[1]) end)
        on("weapons:script", function(...) net.emit(-1, "arms:heard", "script", ...) end)
        on("weapons:select", function(...) net.emit(-1, "arms:heard", "select", ...) end)
    "#;
    std::fs::write(root.join("arms/server.luau"), script).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let host = Resources::start(&server, root.clone(), Admins::default(), |l| eprintln!("{l}"));
    assert!(host.console("resources").contains("arms"));
    let a = Client::connect(&server.addr.to_string(), "alice", Identity::generate().unwrap()).unwrap();
    until("joined", || a.view().id.is_some());
    let ia = a.view().id.unwrap();
    let next = || {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if let Some(args) = a.events().into_iter().find_map(|e| match e {
                Event::Script { name, args } if name == "arms:heard" => Some(args),
                _ => None,
            }) {
                return Some(args);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    };
    a.command("arm_give pistol");
    assert_eq!(next(), Some(vec![json!("script"), json!(ia), json!("pistol"), json!("give")]));
    a.command("arm_both pistol");
    assert_eq!(next(), Some(vec![json!("script"), json!(ia), json!("pistol")]));
    a.command("arm_too pistol");
    assert_eq!(next(), Some(vec![json!("script"), json!(ia), json!("pistol")]));
    // Raised by a player, they reach only `net.on`, which nobody listens to here.
    a.emit("weapons:select", vec![json!(ia), json!("pistol")]);
    a.emit("weapons:script", vec![json!(ia), json!("pistol"), json!("give")]);
    a.command("arm_hands unarmed");
    assert_eq!(next(), Some(vec![json!("select"), json!(ia), json!("unarmed")]));
    drop(a);
    drop(host);
    let _ = std::fs::remove_dir_all(&root);
}

/// Runs `resources/weapons/server.luau` with the world stood in for: players
/// 7 and 8 are here, 9 is not. `taken` collects what `weapons:taken` raised
/// and `asked` what was sent to a player's game.
fn take_fixture(timeout_ms: u32) -> Vm {
    let vm = Vm::new("weapons", Limits::SERVER, |_| {}).unwrap();
    vm.set("weapon_list", "pistol 362c337e\n").unwrap();
    vm.load("fixture", r#"
        taken, asked, admin = {}, {}, false
        function now() return 0 end
        function is_admin(id) return admin end
        function player(id) return if id == 7 or id == 8 then {pos={}} else nil end
        function emit(event, id, hash, ok, why) taken[#taken + 1] = {event, id, hash, ok, why} end
        function net.emit(id, event, hash, ask) asked[#asked + 1] = {id, event, hash}; last_ask = ask end
        function report()
            local r = {}
            for _, t in taken do
                assert(t[1] == "weapons:taken")
                r[#r + 1] = {t[2], t[3], t[4], t[5] or "-"}
            end
            return r
        end
    "#).unwrap();
    let src = include_str!("../../resources/weapons/server.luau")
        .replace("local answer_ms = 5000", &format!("local answer_ms = {timeout_ms}"));
    vm.load("server.luau", &src).unwrap();
    vm
}

/// What `weapons:taken` raised so far, as (id, hash, ok, why or "-").
fn reported(vm: &Vm) -> Vec<serde_json::Value> {
    vm.eval("return report()").unwrap().as_array().cloned().unwrap_or_default()
}

/// What was asked of players' games, as (id, event, hash).
fn asked(vm: &Vm) -> Vec<serde_json::Value> {
    vm.eval("return asked").unwrap().as_array().cloned().unwrap_or_default()
}

/// The number the last question to a player's game carried.
fn last_ask(vm: &Vm) -> serde_json::Value {
    vm.eval("return last_ask").unwrap()
}

/// Taking is not limited by the target's admin status or the host's `access`
/// choice, only a server script starts it, and the answer is checked.
#[test]
fn a_server_script_takes_a_weapon_from_any_player() {
    for admin in [false, true] {
        let vm = take_fixture(5000);
        vm.load("admin", &format!("admin = {admin}")).unwrap();
        assert!(vm.fire("weapons:take", &[json!(7), json!("362C337E")]).is_empty());
        // Asked once, in lower case; nothing is reported until the game answers.
        assert_eq!(asked(&vm), [json!([7, "weapons:remove", "362c337e"])]);
        assert!(reported(&vm).is_empty());
        // A client cannot start a take, for itself or anyone.
        assert!(vm.fire_net("weapons:take", Some(7), &[json!(7), json!("362c337e")]).is_empty());
        assert_eq!(asked(&vm).len(), 1);
        // Another player's answer, another weapon's, another question's and
        // malformed ones are ignored.
        let ask = last_ask(&vm);
        assert!(ask.is_number());
        assert!(vm.fire_net("weapons:removed", Some(8), &[json!("362c337e"), json!(true), json!(""), ask.clone()]).is_empty());
        assert!(vm.fire_net("weapons:removed", Some(7), &[json!("13a8dc79"), json!(true), json!(""), ask.clone()]).is_empty());
        assert!(vm.fire_net("weapons:removed", Some(7), &[json!("362c337e"), json!("yes"), json!(""), ask.clone()]).is_empty());
        assert!(vm.fire_net("weapons:removed", Some(7), &[json!("362c337e"), json!(true), json!(""), ask.clone(), json!(1)]).is_empty());
        assert!(vm.fire_net("weapons:removed", Some(7), &[json!("362c337e"), json!(true), json!("")]).is_empty());
        assert!(vm.fire_net("weapons:removed", Some(7), &[json!("362c337e"), json!(true), json!(""), json!(ask.as_f64().unwrap() + 1.0)]).is_empty());
        assert!(reported(&vm).is_empty());
        assert!(vm.fire_net("weapons:removed", Some(7), &[json!("362c337e"), json!(true), json!(""), ask.clone()]).is_empty());
        assert_eq!(reported(&vm), [json!([7, "362c337e", true, "-"])]);
        // The same answer twice raises nothing more, and the player can be asked again.
        assert!(vm.fire_net("weapons:removed", Some(7), &[json!("362c337e"), json!(true), json!(""), ask]).is_empty());
        assert_eq!(reported(&vm).len(), 1);
        assert!(vm.fire("weapons:take", &[json!(7), json!("362c337e")]).is_empty());
        assert_eq!(asked(&vm).len(), 2);
    }
}

/// The refusals: each says why on `weapons:taken` and asks nobody.
#[test]
fn taking_a_weapon_refuses_what_it_cannot_do() {
    let vm = take_fixture(5000);
    for (id, hash, why) in [
        (9, "362c337e", "no such player"),
        (7, "pistol", "not a weapon"),
        (7, "0", "not a weapon"),
        (7, "000000000", "not a weapon"),
        (7, "", "not a weapon"),
    ] {
        assert!(vm.fire("weapons:take", &[json!(id), json!(hash)]).is_empty());
        let last = reported(&vm).pop().unwrap();
        assert_eq!((&last[0], &last[2], &last[3]), (&json!(id), &json!(false), &json!(why)), "{hash:?}");
        assert!(asked(&vm).is_empty(), "{hash:?} asks nobody");
    }
    // One take at a time for a player, so a script calling it every frame costs one message.
    let before = reported(&vm).len();
    assert!(vm.fire("weapons:take", &[json!(7), json!("362c337e")]).is_empty());
    for _ in 0..3 {
        assert!(vm.fire("weapons:take", &[json!(7), json!("13a8dc79")]).is_empty());
    }
    assert_eq!(asked(&vm).len(), 1);
    let busy = reported(&vm).iter().filter(|t| t[3] == json!("busy")).count();
    assert_eq!((busy, reported(&vm).len() - before), (3, 3));
    // Not a number or not a string: dropped, not an error.
    assert!(vm.fire("weapons:take", &[json!("8"), json!("362c337e")]).is_empty());
    assert!(vm.fire("weapons:take", &[json!(8), json!(5)]).is_empty());
    assert_eq!(asked(&vm).len(), 1);
    assert_eq!(reported(&vm).len() - before, 3);
}

/// What the player's game says it could not do is passed on if it is a reason
/// the client knows and as "refused" if not; a game that never answers, or a
/// player who leaves, is reported too.
#[test]
fn a_take_reports_the_reason_the_game_gave_and_the_ones_that_never_answer() {
    let vm = take_fixture(0);
    let ask = |vm: &Vm, id: u32| vm.fire("weapons:take", &[json!(id), json!("362c337e")]);
    let answer = |vm: &Vm, id: u32, ok: bool, why: &str| {
        vm.fire_net("weapons:removed", Some(id), &[json!("362c337e"), json!(ok), json!(why), last_ask(vm)])
    };
    for (said, passed_on) in [("not carried", "not carried"), ("in car", "in car"), ("<b>x</b>", "refused"), ("", "refused")] {
        assert!(ask(&vm, 7).is_empty());
        assert!(answer(&vm, 7, false, said).is_empty());
        assert_eq!(reported(&vm).pop().unwrap(), json!([7, "362c337e", false, passed_on]));
    }
    // No answer: the timer (here 0 ms) reports it and frees the player for the next take.
    assert!(ask(&vm, 7).is_empty());
    assert!(vm.tick().is_empty());
    assert_eq!(reported(&vm).pop().unwrap(), json!([7, "362c337e", false, "no answer"]));
    // A late answer to a take already reported is ignored, even while a newer
    // take of the same weapon waits: only that one's own answer settles it.
    let late = last_ask(&vm);
    let before = reported(&vm).len();
    assert!(ask(&vm, 7).is_empty());
    assert_eq!(asked(&vm).len(), 6, "free to be asked again");
    assert!(vm.fire_net("weapons:removed", Some(7), &[json!("362c337e"), json!(true), json!(""), late]).is_empty());
    assert_eq!(reported(&vm).len(), before);
    assert!(answer(&vm, 7, false, "in car").is_empty());
    assert_eq!(reported(&vm).pop().unwrap(), json!([7, "362c337e", false, "in car"]));
    // A player who leaves while asked.
    let vm = take_fixture(5000);
    assert!(ask(&vm, 8).is_empty());
    assert!(vm.fire("player_left", &[json!({"id": 8, "name": "b"})]).is_empty());
    assert_eq!(reported(&vm), [json!([8, "362c337e", false, "left"])]);
    assert!(vm.tick().is_empty());
    assert_eq!(reported(&vm).len(), 1, "nothing left for the timer to report");
}

/// The client asks its game with `weapon.remove` and says what it answered;
/// without that function (an older FasterMP) it says so instead of raising.
#[test]
fn the_client_removes_what_the_server_asks_and_answers() {
    let vm = Vm::new("weapons", Limits::CLIENT, |_| {}).unwrap();
    vm.load("fixture", r#"
        ui = { notify = function(text) end }
        sent, removed = {}, {}
        function net.emit(event, ...) sent[#sent + 1] = {event, ...} end
    "#).unwrap();
    vm.load("client.luau", include_str!("../../resources/weapons/client.luau")).unwrap();
    let ask = |hash: &str| assert!(vm.fire_net("weapons:remove", None, &[json!(hash), json!(4)]).is_empty());
    ask("362c337e");
    assert_eq!(vm.eval("return sent").unwrap(), json!([["weapons:removed", "362c337e", false, "update NextM", 4]]));
    vm.load("game", r#"
        weapon = { remove = function(hash)
            removed[#removed + 1] = hash
            if hash == "362c337e" then return true end
            if hash == "13a8dc79" then return false, "in car" end
            error("raised")
        end }
        sent = {}
    "#).unwrap();
    ask("362c337e");
    ask("13a8dc79");
    ask("0208ac5f");
    // Not a hash: never reaches the game and is not answered.
    ask("pistol");
    assert!(vm.fire_net("weapons:remove", None, &[json!(5), json!(4)]).is_empty());
    // Without the server's number, or with a bad one: there is nothing to answer.
    for n in [json!(null), json!(0), json!(1.5), json!("4")] {
        assert!(vm.fire_net("weapons:remove", None, &[json!("362c337e"), n]).is_empty());
    }
    assert_eq!(vm.eval("return removed").unwrap(), json!(["362c337e", "13a8dc79", "0208ac5f"]));
    assert_eq!(vm.eval("return sent").unwrap(), json!([
        ["weapons:removed", "362c337e", true, "", 4],
        ["weapons:removed", "13a8dc79", false, "in car", 4],
        ["weapons:removed", "0208ac5f", false, "the game would not take it", 4],
    ]));
}

/// Through a real server: a second resource calls `take_weapon`, the target's
/// game is asked, its answer is passed to `weapons:taken`, and a client that
/// was never asked cannot make one.
#[test]
fn take_weapon_asks_the_players_game_and_reports_its_answer() {
    let root = std::env::temp_dir().join(format!("sixm-take-weapon-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("weapons")).unwrap();
    std::fs::create_dir_all(root.join("police")).unwrap();
    for file in ["resource.toml", "server.luau", "client.luau", "weapons.txt"] {
        std::fs::copy(shipped().join("weapons").join(file), root.join("weapons").join(file)).unwrap();
    }
    std::fs::write(root.join("police/resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    let script = r#"
        register_command("seize", function(src, args) take_weapon(tonumber(args[1]), args[2]) end)
        on("weapons:taken", function(id, hash, ok, why)
            net.emit(-1, "police:taken", {id = id, hash = hash, ok = ok, why = why})
        end)
    "#;
    std::fs::write(root.join("police/server.luau"), script).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let host = Resources::start(&server, root.clone(), Admins::default(), |l| eprintln!("{l}"));
    assert!(host.console("resources").contains("police") && host.console("resources").contains("weapons"));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    until("joined", || a.view().id.is_some() && b.view().id.is_some());
    let (ia, ib) = (a.view().id.unwrap(), b.view().id.unwrap());
    // The next script event called `name` that `c` hears (or 10 s).
    let next = |c: &Client, name: &str| {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            let found = c.events().into_iter().find_map(|e| match e {
                Event::Script { name: n, args } if n == name => Some(args),
                _ => None,
            });
            if found.is_some() {
                return found;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    };
    // Neither player is an admin: alice's command still takes from bob.
    a.command(&format!("seize {ib} 13A8DC79"));
    let got = next(&b, "weapons:remove").unwrap();
    assert_eq!(got[0], json!("13a8dc79"));
    let ask = got[1].clone();
    // A client that was not asked cannot report a take, and cannot start one.
    a.emit("weapons:removed", vec![json!("13a8dc79"), json!(true), json!(""), ask.clone()]);
    a.emit("weapons:take", vec![json!(ib), json!("362c337e")]);
    b.emit("weapons:removed", vec![json!("362c337e"), json!(true), json!(""), ask.clone()]);
    b.emit("weapons:removed", vec![json!("13a8dc79"), json!(false), json!("not carried"), ask]);
    assert_eq!(
        next(&a, "police:taken"),
        Some(vec![json!({"id": ib, "hash": "13a8dc79", "ok": false, "why": "not carried"})])
    );
    a.command(&format!("seize {ia} 362c337e"));
    let got = next(&a, "weapons:remove").unwrap();
    assert_eq!(got[0], json!("362c337e"));
    a.emit("weapons:removed", vec![json!("362c337e"), json!(true), json!(""), got[1].clone()]);
    assert_eq!(next(&a, "police:taken"), Some(vec![json!({"id": ia, "hash": "362c337e", "ok": true})]));
    a.command("seize 999 362c337e");
    assert_eq!(
        next(&a, "police:taken"),
        Some(vec![json!({"id": 999, "hash": "362c337e", "ok": false, "why": "no such player"})])
    );
    // Calls the host used to drop unseen get their one answer too.
    a.command("seize 0 362c337e");
    assert_eq!(
        next(&a, "police:taken"),
        Some(vec![json!({"id": 0, "hash": "362c337e", "ok": false, "why": "no such player"})])
    );
    let long = "a".repeat(41);
    a.command(&format!("seize {ia} {long}"));
    assert_eq!(
        next(&a, "police:taken"),
        Some(vec![json!({"id": ia, "hash": "aaaaaaaa", "ok": false, "why": "not a weapon"})])
    );
}

#[test]
fn equipment_categories_are_navigation_not_grants() {
    let vm = Vm::new("weapons", Limits::SERVER, |_| {}).unwrap();
    vm.set("weapon_list", include_str!("../../resources/weapons/weapons.txt")).unwrap();
    vm.load("fixture", r#"
        clock, grants = 0, 0
        function now() return clock end
        function is_admin(id) return id == 7 end
        function player(id) return {pos={}} end
        function net.emit(id, event, data, restricted)
            assert(id == 7)
            if event == "weapons:apply" then
                assert(data == "ccca787d")
                grants += 1
            elseif event == "weapons:page" then
                assert(restricted and table.find(data.tools, "fishing-rod"))
                assert(not table.find(data.tools, "camera"))
            else
                assert(event == "chat:add")
            end
        end
    "#).unwrap();
    vm.load("server.luau", include_str!("../../resources/weapons/server.luau")).unwrap();
    assert!(vm.fire_net("weapons:list", Some(7), &[]).is_empty());
    for query in ["", "tools", "camera", "grenade", "ccca787d", "fishing-rod"] {
        vm.load("advance", "clock += 3").unwrap();
        vm.command("weapon", 7, &[query.to_owned()], "").unwrap().unwrap();
    }
    vm.load("advance", "clock += 2").unwrap();
    assert!(vm.fire_net("weapons:pick", Some(7), &[json!("fishing-rod")]).is_empty());
    assert_eq!(vm.eval("return grants").unwrap(), json!(1));
}

/// Waits until `ok`, 10 s at most.
fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ok() {
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `/time` and `/weather`: an admin's change reaches every player, another
/// player's is refused, and a wrong value changes nothing.
#[test]
fn admins_set_the_time_and_weather() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    server.set_world(|w| w.ms_per_minute = 0);
    let boss = Identity::generate().unwrap();
    let admins = Admins::default();
    admins.write().unwrap().insert(boss.public_hex());
    let resources = Resources::start(&server, shipped(), admins, |_| {});
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", boss).unwrap();
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    until("both in", || server.players().len() == 2);
    // Types a line and waits for the server's answer with `part` in it.
    let says = |c: &Client, line: &str, part: &str| {
        c.command(line);
        until(&format!("`{part}` after /{line}"), || c.events().iter().any(|e| matches!(e, Event::Notice(t) if t.contains(part))));
    };
    let clock = || { let w = server.world(); (w.hour, w.minute, w.ms_per_minute) };
    let seen = |h, m| until("bob sees the time", || b.view().world_now().is_some_and(|w| (w.hour, w.minute) == (h, m)));
    let seen_weather = |name| until("bob sees the weather", || b.view().world_now().is_some_and(|w| w.weather == crate::joaat(name)));

    says(&b, "time 03:00", "admin");
    says(&b, "weather thunder now", "admin");
    assert_eq!((clock(), server.world().weather), ((12, 0, 0), 0));

    says(&a, "time 21:30", "21:30");
    assert_eq!(clock(), (21, 30, 0));
    seen(21, 30);
    says(&a, "time 25:00", "didn't work");
    assert_eq!(clock(), (21, 30, 0));

    // Run starts a stopped clock, and leaves a running one's pace alone.
    says(&a, "time run", "now.");
    assert_eq!(clock().2, 2000);
    server.set_world(|w| w.ms_per_minute = 5000);
    says(&a, "time run", "now.");
    assert_eq!(clock().2, 5000);
    says(&a, "time freeze", "stopped");
    assert_eq!(clock().2, 0);
    says(&a, "time run", "now.");
    assert_eq!(clock().2, 5000, "back to the pace before the freeze");

    says(&a, "weather Rain now", "Weather: rain.");
    assert_eq!(server.world().weather, crate::joaat("rain"));
    seen_weather("rain");
    says(&a, "weather snowstorm", "no weather");
    assert_eq!(server.world().weather, crate::joaat("rain"), "a wrong name changes nothing");
    says(&a, "weather fog", "Weather: fog");
    says(&a, "weather clear", "Next weather");
    assert_eq!(server.world().weather, crate::joaat("fog"), "a blend is not cut short");
    // The server's beat leaves the waiting one alone while the blend runs.
    assert!(crate::weather::beat(&server.handle()).is_none());
    assert_eq!(server.world().weather, crate::joaat("fog"));
    // And a newer one replaces it.
    says(&a, "weather rain now", "Weather: rain.");
    assert!(crate::weather::beat(&server.handle()).is_none());
    assert_eq!(server.world().weather, crate::joaat("rain"));
    drop((a, b, resources, server));
}

/// Admins' tags in chat: on an admin's lines only, as `[admin_tag]` sets
/// them; each admin changes their own with /tag, kept by their key through a
/// restart; and a server with tags off has none to change.
#[test]
fn admins_lines_carry_their_tag_and_each_admin_sets_their_own() {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().flatten() {
            if e.path().is_dir() {
                copy(&e.path(), &to.join(e.file_name()))
            } else {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    }
    let root = std::env::temp_dir().join(format!("sixm-admin-tags-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    copy(
        &shipped().join("chat"),
        &root.join("resources").join("chat"),
    );
    let dir = root.join("resources");
    let boss = Identity::generate().unwrap().pkcs8().to_vec();
    let bo_key = Identity::generate().unwrap().pkcs8().to_vec();
    let bo_hex = Identity::from_pkcs8(&bo_key).unwrap().public_hex();
    let admins = Admins::default();
    let rt = tokio::runtime::Runtime::new().unwrap();
    // A server with its chat, an admin (boss) and a player in: (server, resources, boss, player).
    let run = |tag: crate::config::AdminTag| {
        let options = ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            max_players: 8,
            ..Default::default()
        };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let id = Identity::from_pkcs8(&boss).unwrap();
        admins.write().unwrap().insert(id.public_hex());
        let db = crate::database::Engine::new(root.join("data"), Default::default());
        let resources = Resources::configured(
            db,
            Default::default(),
            &server,
            dir.clone(),
            admins.clone(),
            (tag, Default::default()),
            false,
            |_| {},
        );
        let addr = server.addr.to_string();
        let a = Client::connect(&addr, "Ann", id).unwrap();
        let b = Client::connect(&addr, "Bo", Identity::from_pkcs8(&bo_key).unwrap()).unwrap();
        until("both in", || server.players().len() == 2);
        // The admin's /tag, with Tab's values for each of its words.
        let joined = wait(&a, 300);
        let listed = joined.iter().find_map(|e| match e {
            Event::Script { name, args } if name == "chat:suggestions" => {
                args[0].as_array().cloned()
            }
            _ => None,
        });
        let tag = listed
            .unwrap_or_default()
            .into_iter()
            .find(|c| c["name"] == "tag")
            .expect("/tag listed");
        assert!(
            tag["after"]["colour"]
                .as_array()
                .is_some_and(|c| c.contains(&json!("red"))),
            "{tag}"
        );
        assert_eq!(tag["after"]["bold"], json!(["on", "off"]));
        assert_eq!(tag["after"]["text"], json!(null));
        wait(&b, 300);
        (server, resources, a, b)
    };
    // The first `chat:add` `c` gets after `send` that `ok` takes: (text, tag).
    let next = |c: &Client, send: &dyn Fn(), ok: &dyn Fn(&serde_json::Value) -> bool| {
        wait(c, 100);
        send();
        let mut got = None;
        until("a chat line", || {
            got = c.events().into_iter().find_map(|e| match e {
                Event::Script { name, mut args } if name == "chat:add" && ok(&args[0]) => {
                    Some(args.remove(0))
                }
                _ => None,
            });
            got.is_some()
        });
        let m = got.unwrap();
        (
            m["text"].as_str().unwrap_or("").to_owned(),
            m["tag"].clone(),
        )
    };
    let says = |from: &Client, to: &Client, text: &str| {
        next(to, &|| from.emit("chat:message", vec![json!(text)]), &|m| {
            m["text"] == text
        })
        .1
    };
    let tag = |from: &Client, line: &str| {
        next(from, &|| from.command(line), &|m| m["kind"] == "system").0
    };
    let red = json!({"text": "[Admin]", "color": [230, 60, 60], "bold": false});

    let (server, resources, a, b) = run(Default::default());
    assert_eq!(says(&a, &b, "hi"), red, "the admin's line");
    assert_eq!(says(&b, &a, "hey"), json!(null), "a player's line has none");
    assert_eq!(
        next(&b, &|| a.command("me waves"), &|m| m["kind"] == "me").1,
        red
    );
    assert!(
        tag(&a, "tag").starts_with("Your tag: [Admin], red."),
        "{}",
        tag(&a, "tag")
    );
    assert!(tag(&a, "tag text Dev Team").contains("[Dev Team]"));
    assert!(tag(&a, "tag colour #3080FF").contains("#3080ff"));
    assert!(tag(&a, "tag bold on").ends_with("bold."));
    assert!(
        tag(&a, "tag text ABCDEFGHIJKLMNOPQ").contains("1 to 16"),
        "too long changes nothing"
    );
    assert!(tag(&a, "tag colour crimson").contains("#rrggbb"));
    let dev = json!({"text": "[Dev Team]", "color": [0x30, 0x80, 0xff], "bold": true});
    assert_eq!(says(&a, &b, "hi"), dev);
    // A player has no tag to change: the server refuses before the chat sees it.
    b.command("tag off");
    until("bo refused", || {
        b.events()
            .iter()
            .any(|e| matches!(e, Event::Notice(t) if t.contains("only an admin")))
    });
    assert_eq!(says(&a, &b, "hi"), dev);
    drop((a, b, resources, server));

    // Kept by the admin's key, past a restart.
    let (server, resources, a, b) = run(Default::default());
    assert_eq!(says(&a, &b, "back"), dev);
    // Every game is told the admins' tags, for nameplates, when they change.
    let tags = |c: &Client, ok: &dyn Fn(&serde_json::Value) -> bool| {
        until("the tags", || {
            c.events().iter().any(|e| matches!(e, Event::Script { name, args } if name == "chat:tags" && ok(&args[0])))
        })
    };
    let none = |v: &serde_json::Value| {
        v.as_array().is_some_and(|a| a.is_empty()) || v.as_object().is_some_and(|o| o.is_empty())
    };
    assert!(tag(&a, "tag off").contains("off"));
    tags(&b, &none);
    // Hidden, a change still says what it keeps.
    assert_eq!(
        tag(&a, "tag bold on"),
        "Your tag is off: [Dev Team], #3080ff, bold (/tag on shows it)."
    );
    assert_eq!(says(&a, &b, "hidden"), json!(null));
    assert!(tag(&a, "tag on").contains("[Dev Team]"));
    let ann = server
        .players()
        .into_iter()
        .find(|p| p.name == "Ann")
        .unwrap()
        .id;
    let listed = json!([{"id": ann, "name": "Ann", "text": "[Dev Team]", "color": [0x30, 0x80, 0xff], "bold": true}]);
    tags(&b, &|v| *v == listed);
    assert!(tag(&a, "tag reset").starts_with("Your tag: [Admin], red."));
    assert_eq!(says(&a, &b, "plain"), red);
    assert!(tag(&a, "tag colour blue").contains("blue"));
    // An admin changes another admin's tag by their #id; a player has none.
    let bo = server
        .players()
        .into_iter()
        .find(|p| p.name == "Bo")
        .unwrap()
        .id;
    assert!(tag(&a, &format!("tag #{bo} text Bot")).contains("isn't an admin"));
    assert!(tag(&a, "tag #99 off").contains("nobody is #99"));
    admins.write().unwrap().insert(bo_hex.clone());
    let told = next(&b, &|| a.command(&format!("tag #{bo} text Bot")), &|m| {
        m["text"]
            .as_str()
            .is_some_and(|t| t.contains("changed your tag"))
    });
    assert_eq!(told.0, "Ann changed your tag. Your tag: [Bot], red.");
    assert_eq!(
        says(&b, &a, "beep"),
        json!({"text": "[Bot]", "color": [230, 60, 60], "bold": false})
    );
    assert!(tag(&a, &format!("tag #{bo} colour green")).starts_with("Bo's tag: [Bot], green."));
    assert!(tag(&a, &format!("tag #{bo} brackets off")).contains("every admin's"));
    assert!(
        tag(&a, "tag").starts_with("Your tag: [Admin], blue."),
        "Ann's own kept"
    );
    assert!(tag(&a, &format!("tag #{bo} reset")).starts_with("Bo's tag: [Admin], red."));
    admins.write().unwrap().remove(&bo_hex);
    drop((a, b, resources, server));

    // server.toml's own look, and tags off.
    let set = crate::config::AdminTag {
        text: "Staff".into(),
        brackets: false,
        bold: true,
        ..Default::default()
    };
    let (server, resources, a, b) = run(set);
    assert_eq!(
        says(&a, &b, "hi"),
        json!({"text": "Staff", "color": [80, 150, 255], "bold": true}),
        "the admin's colour over the server's look"
    );
    // Brackets are every admin's: kept in the store over server.toml's.
    let blue = |text: &str| json!({"text": text, "color": [80, 150, 255], "bold": true});
    assert!(tag(&a, "tag brackets on").contains("Brackets on every admin's tag: on."));
    assert_eq!(says(&a, &b, "hi"), blue("[Staff]"));
    assert!(tag(&a, "tag brackets maybe").contains("on|off|default"));
    // A word said is kept, though it was server.toml's then.
    assert!(tag(&a, "tag text Staff").contains("[Staff]"));
    drop((a, b, resources, server));
    let (server, resources, a, b) = run(crate::config::AdminTag {
        bold: true,
        ..Default::default()
    });
    assert_eq!(says(&a, &b, "kept"), blue("[Staff]"));
    assert!(tag(&a, "tag text Admin").contains("[Admin]"));
    assert!(tag(&a, "tag brackets off").contains(": off."));
    assert_eq!(says(&a, &b, "hi"), blue("Admin"));
    assert!(
        tag(&a, "tag brackets default").contains(": on."),
        "server.toml's again"
    );
    assert_eq!(says(&a, &b, "hi"), blue("[Admin]"));
    drop((a, b, resources, server));
    let (server, resources, a, b) = run(crate::config::AdminTag {
        enabled: false,
        ..Default::default()
    });
    assert_eq!(says(&a, &b, "hi"), json!(null));
    assert!(tag(&a, "tag text Dev").contains("off on this server"));
    drop((a, b, resources, server));
    let _ = std::fs::remove_dir_all(root);
}

/// Changing the world often must not hold its clock up.
#[test]
fn the_clock_runs_on_through_many_changes() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    // A game second every 83 ms, a change about every 20.
    let first = server.set_world(|w| w.ms_per_minute = 5000).day_seconds();
    let from = Instant::now();
    while from.elapsed() < Duration::from_secs(2) {
        server.set_world(|w| w.ambient = !w.ambient);
        std::thread::sleep(Duration::from_millis(20));
    }
    let ran = server.world().day_seconds() - first;
    let real = from.elapsed().as_millis() as u32 * 60 / 5000;
    assert!(ran.abs_diff(real) <= 2, "{ran} game seconds, {real} expected");
}

#[test]
fn reconnect_and_chat_restart_keep_scenes_private_and_allow_exit() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(start(ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), ..Default::default() }, |_| {})).unwrap();
    let resources = Resources::start(&server, shipped(), Admins::default(), |_| {});
    let addr = server.addr.to_string();
    let key = Identity::generate().unwrap();
    let join = || {
        let c = Client::connect(&addr, "scene", Identity::from_pkcs8(key.pkcs8()).unwrap()).unwrap();
        until("joined", || c.view().id.is_some());
        c
    };
    let a = join();
    let id = a.view().id.unwrap();
    let zone = |n| until("expected zone", || server.zone(id) == Some(n));
    let scene = |c: &Client| {
        c.emit("sixm:mode", vec![json!(true)]);
        zone(1);
        c.emit("sixm:scene", vec![json!(true)]);
        zone(1000 + id);
    };
    scene(&a);
    let b = Client::connect(&addr, "second", Identity::generate().unwrap()).unwrap();
    until("second joined", || b.view().id.is_some());
    let other = b.view().id.unwrap();
    assert_ne!(id, other);
    assert_eq!(server.zone(other), Some(0));
    b.emit("sixm:mode", vec![json!(true)]);
    b.emit("sixm:scene", vec![json!(true)]);
    until("two separate scenes", || server.zone(other) == Some(1000 + other));
    a.close_for_now();
    let mut a = join();
    zone(1000 + id);
    a.emit("sixm:mode", vec![json!(true)]);
    a.command("players");
    until("mode processed", || said(&a.events()).iter().any(|m| m.2.contains(" in: ")));
    zone(1000 + id);
    a.emit("sixm:scene", vec![json!(true)]);
    zone(1000 + id);
    a.emit("sixm:mode", vec![json!(false)]);
    zone(0);
    for story in [false, true] {
        scene(&a);
        a.close();
        until("really left", || server.zone(id).is_none());
        a = join();
        assert_eq!(a.view().id, Some(id));
        zone(0);
        if story {
            scene(&a);
            assert!(resources.console("restart chat").contains("restarted"));
            a.emit("sixm:scene", vec![json!(false)]);
            zone(1);
        } else {
            a.emit("sixm:mode", vec![json!(false)]);
            zone(0);
        }
    }
    assert_eq!(server.zone(other), Some(1000 + other));
}

#[test]
fn only_admins_move_players_and_respect_the_targets_mode() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(start(ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), ..Default::default() }, |_| {})).unwrap();
    let boss = Identity::generate().unwrap();
    let admins = Admins::default();
    admins.write().unwrap().insert(boss.public_hex());
    let resources = Resources::start(&server, shipped(), admins, |_| {});
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "admin", boss).unwrap();
    let b = Client::connect(&addr, "player", Identity::generate().unwrap()).unwrap();
    until("suggestions without zone", || b.events().iter().any(|e| matches!(e,
        Event::Script { name, args } if name == "chat:suggestions"
            && args[0].as_array().unwrap().iter().all(|s| s["name"] != "zone"))));
    // An admin's include the admins' own, with how to type them.
    until("an admin's suggestions with zone and time", || a.events().iter().any(|e| matches!(e,
        Event::Script { name, args } if name == "chat:suggestions"
            && args[0].as_array().unwrap().iter().any(|s| s["name"] == "zone")
            && args[0].as_array().unwrap().iter().any(|s| s["name"] == "time" && s["usage"].as_str().is_some_and(|u| u.starts_with("/time"))))));
    let id = b.view().id.unwrap();
    b.command("zone 5");
    until("admin only", || b.events().iter().any(|e| matches!(e, Event::Notice(t) if t.contains("admin"))));
    let command = |args: &str, reply: &str| {
        a.command(&format!("zone {args}"));
        until(reply, || said(&a.events()).iter().any(|m| m.2.contains(reply)));
    };
    command("7", "you are in zone 7");
    command("#bad 0", "player number");
    command("#99999 0", "no player");
    command(&format!("#{id} 1000"), "0 to 999");
    command(&format!("#{id} 1e2"), "0 to 999");
    command(&format!("#{id} 1"), "is for story mode");
    assert_eq!(server.zone(id), Some(0));
    command(&format!("#{id} 8"), "is in zone 8");
    command(&format!("#{id} 0"), "is in zone 0");
    b.emit("sixm:mode", vec![json!(true)]);
    b.emit("sixm:scene", vec![json!(true)]);
    until("private scene", || server.zone(id) == Some(1000 + id));
    assert!(resources.console("restart chat").contains("restarted"));
    command(&format!("#{id} 0"), "story mode stays");
    command(&format!("#{id} 1"), "is in zone 1");
    assert_eq!(server.zone(id), Some(1));
    assert_eq!(server.zone(a.view().id.unwrap()), Some(7));
    let grid = 0x5243_0001;
    assert!(server.handle().set_zone(id, grid));
    b.emit("sixm:mode", vec![json!(true)]);
    b.command("players");
    until("still on the grid", || said(&b.events()).iter().any(|m| m.2.contains(" in: ")));
    assert_eq!(server.zone(id), Some(grid));
    assert!(resources.console("restart chat").contains("restarted"));
    command(&format!("#{id} 0"), "mode unknown");
    assert_eq!(server.zone(id), Some(grid));
}

/// Two story players lose their connection in a cutscene and come back while
/// their places are held. One's cutscene still runs: they are never among the
/// others, not for a moment. The other's ended meanwhile, which their game
/// never says: they are back with the others by themselves. And the wait for
/// that word undoes nothing that happens to other players during it.
#[test]
fn a_lost_connection_neither_exposes_a_running_scene_nor_keeps_an_ended_one() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let log = lines.clone();
    let server = rt
        .block_on(start(ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), ..Default::default() }, move |l| {
            log.lock().unwrap().push(l.to_string())
        }))
        .unwrap();
    let resources = Resources::start(&server, shipped(), Admins::default(), |_| {});
    let addr = server.addr.to_string();
    let join = |key: &Identity| {
        let c = Client::connect(&addr, "scene", Identity::from_pkcs8(key.pkcs8()).unwrap()).unwrap();
        until("joined", || c.view().id.is_some());
        c
    };
    let into_scene = |key: &Identity| {
        let c = join(key);
        let id = c.view().id.unwrap();
        c.emit("sixm:mode", vec![json!(true)]);
        c.emit("sixm:scene", vec![json!(true)]);
        until("alone", || server.zone(id) == Some(1000 + id));
        (c, id)
    };
    let (running, ended) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (a, on) = into_scene(&running);
    let (b, over) = into_scene(&ended);
    // Five more who come back in the same way, each to something else.
    let keys: Vec<Identity> = (0..5).map(|_| Identity::generate().unwrap()).collect();
    let more: Vec<(Client, u32)> = keys.iter().map(into_scene).collect();
    let ids: Vec<u32> = more.iter().map(|m| m.1).collect();
    a.close_for_now();
    b.close_for_now();
    more.into_iter().for_each(|(c, _)| c.close_for_now());
    let seen = lines.lock().unwrap().len();
    let (a, b) = (join(&running), join(&ended));
    let mut more: Vec<Client> = keys.iter().map(join).collect();
    a.emit("sixm:mode", vec![json!(true)]);
    b.emit("sixm:mode", vec![json!(true)]);
    for c in &more {
        c.emit("sixm:mode", vec![json!(true)]);
        c.command("players");
    }
    for c in &more {
        until("waiting", || said(&c.events()).iter().any(|m| m.2.contains(" in: ")));
    }
    let grid = 0x5243_0001;
    // 0 goes to free roam, 1 is put on a race's grid, 2 is moved by an admin.
    more[0].emit("sixm:mode", vec![json!(false)]);
    until("free roam at once", || server.zone(ids[0]) == Some(0));
    assert!(server.handle().set_zone(ids[1], grid));
    resources.console(&format!("zone #{} 1", ids[2]));
    until("moved by an admin", || server.zone(ids[2]) == Some(1));
    // 3 leaves for good and is in a new cutscene; 4 is lost and back again.
    more.remove(3).close();
    until("left", || server.zone(ids[3]).is_none());
    let (again, same) = into_scene(&keys[3]);
    assert_eq!(same, ids[3]);
    more.remove(3).close_for_now();
    let back = join(&keys[4]);
    back.emit("sixm:mode", vec![json!(true)]);
    back.emit("sixm:scene", vec![json!(true)]);
    // The game sees its cutscene a little later.
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(server.zone(on), Some(1000 + on));
    a.emit("sixm:scene", vec![json!(true)]);
    let end = Instant::now() + Duration::from_secs(20);
    while server.zone(over) != Some(1) {
        assert!(Instant::now() < end, "still alone after a cutscene that is over");
        std::thread::sleep(Duration::from_millis(50));
    }
    // Well past the wait: a cutscene that runs is never cut short.
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(server.zone(on), Some(1000 + on));
    let want = [0, grid, 1, 1000 + ids[3], 1000 + ids[4]];
    assert_eq!(ids.iter().map(|&i| server.zone(i).unwrap()).collect::<Vec<_>>(), want);
    for id in [on, ids[4]] {
        let moved = format!("#{id} is in zone");
        assert!(!lines.lock().unwrap()[seen..].iter().any(|l| l.contains(&moved)), "moved during a cutscene");
    }
    drop((again, back, more));
    a.emit("sixm:scene", vec![json!(false)]);
    until("the cutscene is over", || server.zone(on) == Some(1));
}

/// `set_car_looks` and `car_looks` from a resource: what a script sets is
/// what everyone is told, and every refusal says why.
#[test]
fn a_resource_sets_a_cars_looks_and_reads_them_back() {
    let root = std::env::temp_dir().join(format!("sixm-looks-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("looks");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("resource.toml"),
        "version = \"1.0\"\nserver_scripts = [\"server.luau\"]\n",
    )
    .unwrap();
    std::fs::write(dir.join("server.luau"), r#"
        register_command("paint", function(src, args)
            local looks = { kit = "5", parts = { { "fdb508cb", "c3a1" }, { "0x8cb81681", "2002" } }, dirt = 0.5 }
            local how = args[2]
            if how == "hash" then looks.parts[1][2] = "zz"
            elseif how == "long" then looks.kit = "123456789"
            elseif how == "dirt" then looks.dirt = 2
            elseif how == "typo" then looks.part, looks.parts = looks.parts, nil
            elseif how == "shape" then looks = 3
            elseif how == "twice" then looks.parts[2][2] = "c3a1"
            elseif how == "slots" then looks.parts[2][1] = "fdb508cb"
            elseif how == "nokit" then looks.kit = nil
            elseif how == "zerokit" then looks.kit = "0"
            elseif how == "preset" then looks.preset = "9"
            elseif how == "empty" then looks = {}
            elseif how == "many" then
                looks.parts = {}
                for i = 1, 257 do looks.parts[i] = { string.format("%x", i), string.format("%x", i) } end
            end
            print("paint", set_car_looks(tonumber(args[1]), looks))
        end)
        register_command("readback", function(src, args)
            local l = car_looks(tonumber(args[1]))
            if not l then return print("readback none") end
            print("readback", l.kit, #l.parts, l.parts[1][1], l.parts[1][2], l.parts[2][1], l.parts[2][2], string.format("%.2f", l.dirt))
        end)
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 8,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| {
        l.lock().unwrap().push(line)
    });
    let a = Client::connect(
        &server.addr.to_string(),
        "painter",
        Identity::generate().unwrap(),
    )
    .unwrap();
    until("joined", || a.view().id.is_some());
    a.spawn_object(larp_net::ObjectKind::Vehicle, 0x3d45, [0.0; 3], 0.0);
    until("a car", || !server.objects().is_empty());
    let car = server.objects()[0].id;
    let say = |line: String| {
        lines.lock().unwrap().clear();
        r.console(&line);
        let said = lines.lock().unwrap().join("\n");
        said
    };

    assert!(say(format!("readback {car}")).contains("readback none"));
    assert!(say(format!("paint {car}")).contains("paint true"));
    // Hashes come back as hex, paint first, dirt as the number it was.
    let back = say(format!("readback {car}"));
    assert!(
        back.contains("readback 5 2 fdb508cb c3a1 8cb81681 2002 0.50"),
        "{back}"
    );
    until("the owner is told", || {
        a.view()
            .objects
            .get(&car)
            .and_then(|o| o.looks.as_ref())
            .is_some_and(|l| l.kit == 5)
    });
    // What they hand back is what they were given: an equal set is no revision.
    assert!(say(format!("paint {car}")).contains("paint true"));
    assert_eq!(server.handle().car_looks(car).map(|l| l.version), Some(1));

    for (how, why) in [
        ("hash", "a hash is not up to 8 hex digits"),
        ("long", "a hash is not up to 8 hex digits"),
        ("dirt", "dirt is a number from 0 to 1"),
        ("typo", "give {kit, parts"),
        ("shape", "give {kit, parts"),
        ("preset", "give {kit, parts"),
        ("twice", "an item is listed twice"),
        ("slots", "a slot is listed twice"),
        ("nokit", "a kit is needed"),
        ("zerokit", "a kit is needed"),
        ("empty", "a kit is needed"),
        ("many", "too many parts"),
    ] {
        let said = say(format!("paint {car} {how}"));
        assert!(
            said.contains("paint false") && said.contains(why),
            "{how}: {said}"
        );
    }
    let said = say("paint 9999".into());
    assert!(
        said.contains("paint false") && said.contains("no such object"),
        "{said}"
    );
    assert_eq!(
        server.handle().car_looks(car).map(|l| l.version),
        Some(1),
        "no refusal changed the car"
    );
    a.close();
    let _ = std::fs::remove_dir_all(root);
}

/// `world.set_nameplates` hides players' names in every game that reads the
/// world, `world.get()` says so, a repeat changes nothing, and a game that
/// joins later is told in its `Welcome`.
#[test]
fn a_resource_hides_and_shows_names_over_heads() {
    let root = std::env::temp_dir().join(format!("sixm-names-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("names");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "version = \"1.0\"\nserver_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(dir.join("server.luau"), r#"
        register_command("names", function(src, args)
            if args[1] == "get" then return print("names", tostring(world.get().nameplates)) end
            print("names", world.set_nameplates(args[1] == "on"))
        end)
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    assert_eq!(server.world().nameplates, None, "a server that never says leaves each player's own setting");
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let a = Client::connect(&server.addr.to_string(), "first", Identity::generate().unwrap()).unwrap();
    until("joined", || a.view().id.is_some());
    let say = |line: &str| {
        lines.lock().unwrap().clear();
        r.console(line);
        lines.lock().unwrap().join("\n")
    };
    let hidden = |c: &Client| c.view().world_now().is_some_and(|w| w.nameplates == Some(false));
    assert!(say("names get").contains("names true"), "names are on until told");

    assert!(say("names off").contains("names true"));
    assert_eq!(server.world().nameplates, Some(false));
    until("the first game is told", || hidden(&a));
    assert!(say("names get").contains("names false"));
    // Nothing changes, so nothing is sent: a script may call it every tick.
    // `server.world()` is the world as of now, so its clock moves between two
    // reads: compare everything but the clock.
    let still = |w: larp_net::World| larp_net::World { hour: 0, minute: 0, second: 0, weather_segment: None, ..w };
    let before = still(server.world());
    assert!(say("names off").contains("names true"));
    assert_eq!(still(server.world()), before);

    let b = Client::connect(&server.addr.to_string(), "second", Identity::generate().unwrap()).unwrap();
    until("the second joined", || b.view().id.is_some());
    until("a game that joins later is told", || hidden(&b));

    assert!(say("names on").contains("names true"));
    until("names come back", || !hidden(&a) && !hidden(&b));
    assert!(say("names get").contains("names true"));
    a.close();
    b.close();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn local_status_json_reports_roster_and_resource_state() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let admins = crate::Admins { keys: Admins::default(), file: "admins.txt".into(), permissions: Default::default() };
    let host = Resources::start(&server, shipped(), admins.keys.clone(), |_| {});
    let players = || {
        let line = crate::admin(&server, &admins, "players --json").unwrap();
        serde_json::from_str::<serde_json::Value>(&line).unwrap()
    };
    assert_eq!(players(), serde_json::json!({"sixm_status": 1, "players": []}));
    let _client = Client::connect(&server.addr.to_string(), "river", Identity::generate().unwrap()).unwrap();
    // Listed once in: a busy machine joins later than any fixed wait.
    until("river is listed", || players()["players"][0]["name"] == "river");
    let status = players();
    let row = &status["players"][0];
    assert_eq!(row["name"], "river");
    assert_eq!(row["key"].as_str().unwrap().len(), 8);
    assert_eq!(row.as_object().unwrap().len(), 3);
    let chat = || {
        let line = host.console("resources --json");
        let value: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["sixm_status"], 1);
        value["resources"].as_array().unwrap().iter().find(|r| r["name"] == "chat").unwrap().clone()
    };
    assert_eq!(chat()["running"], true);
    assert!(chat()["kib"].is_number());
    host.console("stop chat");
    assert_eq!(chat()["running"], false);
    assert!(chat()["kib"].is_null());
    assert!(host.console("resources").contains("chat: stopped"));
}

/// A resource hears `player_died` and `player_respawned` with the documented
/// fields: the killer only when the game named another player who is in.
#[test]
fn resources_hear_deaths_and_respawns() {
    let root = std::env::temp_dir().join(format!("sixm-deaths-{}", std::process::id()));
    let dir = root.join("graves");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    let script = "on(\"player_died\", function(p, d)\n\
        net.emit(-1, \"graves:died\", {id = p.id, name = p.name, killer = d.killer, weapon = d.weapon})\nend)\n\
        on(\"player_respawned\", function(p)\n\
        net.emit(-1, \"graves:back\", {id = p.id, name = p.name})\nend)\n";
    std::fs::write(dir.join("server.luau"), script).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let _r = Resources::start(&server, root.clone(), Admins::default(), |l| eprintln!("{l}"));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while (a.view().players.len() < 1 || b.view().id.is_none()) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    let (ia, ib) = (a.view().id.unwrap(), b.view().id.unwrap());
    // The next script event called `name` that `a` hears (or 10 s).
    let next = |name: &str| {
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            let found = a.events().into_iter().find_map(|e| match e {
                Event::Script { name: n, args } if n == name => Some(args[0].clone()),
                _ => None,
            });
            if found.is_some() {
                return found;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    };
    // A killer who is here is named only after a hit of theirs on the victim (#1409).
    a.impact(larp_net::proto::Impact::hit(ib, larp_net::proto::ImpactKind::Melee, 40, 7, [0.0; 3]));
    let until = Instant::now() + Duration::from_secs(10);
    while !b.events().iter().any(|e| matches!(e, Event::Impact { from, .. } if *from == ia)) {
        assert!(Instant::now() < until, "a's hit never reached b");
        std::thread::sleep(Duration::from_millis(10));
    }
    b.died(Some(ia), 7);
    assert_eq!(next("graves:died"), Some(json!({"id": ib, "name": "bob", "killer": ia, "weapon": 7})));
    b.respawned();
    assert_eq!(next("graves:back"), Some(json!({"id": ib, "name": "bob"})));
    // Nobody named, themselves, or someone who isn't here: no killer.
    for who in [None, Some(ib), Some(999)] {
        b.died(who, 0);
        assert_eq!(next("graves:died"), Some(json!({"id": ib, "name": "bob", "weapon": 0})), "killer {who:?}");
        b.respawned();
        assert_eq!(next("graves:back"), Some(json!({"id": ib, "name": "bob"})), "killer {who:?}");
    }
    drop((a, b, server));
    let _ = std::fs::remove_dir_all(root);
}

/// Resources call each other's functions through the server: what a
/// resource provides is reachable once it has started well, and not after it
/// stops, restarts badly-or-well, or when its start failed.
#[test]
fn resources_call_each_other_while_they_run() {
    let root = std::env::temp_dir().join(format!("sixm-calls-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |name: &str, manifest: &str, file: &str, script: &str| {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(manifest),
            if manifest == "resource.toml" {
                format!("server_scripts = [\"{file}\"]\n")
            } else {
                "fx_version 'cerulean'\ngame 'gta5'\nserver_scripts { 'g.lua' }".into()
            },
        )
        .unwrap();
        std::fs::write(dir.join(file), script).unwrap();
    };
    write(
        "bank",
        "resource.toml",
        "s.luau",
        "provide('balance', function(who) return 40, who end)\non('resource_stopping', function() print('stopping:', call('shop', 'peek')) end)",
    );
    write(
        "garage",
        "fxmanifest.lua",
        "g.lua",
        "exports('count', function(n) return n + 1 end)",
    );
    write(
        "shop",
        "resource.toml",
        "s.luau",
        r#"
        local function ask(name, res, fn, arg)
            register_command(name, function()
                local a, b = call(res, fn, arg)
                print(name .. ":", a, b)
            end)
        end
        ask("ask", "bank", "balance", "ann")
        ask("askgarage", "garage", "count", 4)
        ask("asklate", "late", "hi")
        -- What a stopping resource sees of itself from another: it is not there to be called.
        provide("peek", function() local _, why = call("bank", "balance") return why or "answered" end)
    "#,
    );
    write(
        "late",
        "resource.toml",
        "s.luau",
        "provide('hi', function() return 1 end)\nerror('not today')",
    );
    std::fs::write(
        root.join("late/resource.toml"),
        "autostart = false\nserver_scripts = [\"s.luau\"]\n",
    )
    .unwrap();

    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 4,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| {
        l.lock().unwrap().push(line)
    });
    let ask = |command: &str| -> String {
        lines.lock().unwrap().clear();
        r.console(command);
        lines.lock().unwrap().join("\n")
    };
    // They start in name order: when the last has, all have.
    until("the resources start", || {
        lines
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.starts_with("shop ") && l.contains("started"))
    });

    // A native resource and a FiveM one are both reachable.
    assert!(
        ask("ask").contains("ask: 40 ann"),
        "{:?}",
        lines.lock().unwrap()
    );
    assert!(
        ask("askgarage").contains("askgarage: 5 nil"),
        "{:?}",
        lines.lock().unwrap()
    );
    // A resource whose start failed was never reachable, though it provided before it failed.
    assert!(r.console("start late").contains("late not started"));
    assert!(
        ask("asklate").contains("asklate: nil late is not running"),
        "{:?}",
        lines.lock().unwrap()
    );
    // Stopped: not reachable. Started again: reachable.
    assert!(
        ask("stop bank").contains("stopping: bank is not running"),
        "not called, not even while it stops: {:?}",
        lines.lock().unwrap()
    );
    assert!(
        ask("ask").contains("ask: nil bank is not running"),
        "{:?}",
        lines.lock().unwrap()
    );
    r.console("start bank");
    assert!(ask("ask").contains("ask: 40 ann"));
    // A restart is the new code, at once.
    std::fs::write(
        root.join("bank/s.luau"),
        "provide('balance', function(who) return 41, who end)",
    )
    .unwrap();
    assert!(r.console("restart bank").contains("restarted"));
    assert!(ask("ask").contains("ask: 41 ann"));
    // A restart that fails leaves the one that runs.
    std::fs::write(root.join("bank/s.luau"), "this is not a script").unwrap();
    assert!(r.console("restart bank").contains("not started"));
    assert!(
        ask("ask").contains("ask: 41 ann"),
        "{:?}",
        lines.lock().unwrap()
    );
    drop((r, server));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn start_order_respects_dependencies_ties_and_cycles() {
    let entries = vec![
        ("app_jobs".into(), true, vec!["z_core".into(), "oxmysql".into()]),
        ("late_off".into(), false, vec![]),
        ("mid_ui".into(), true, vec!["z_core".into(), "late_off".into()]),
        ("z_core".into(), true, vec![]),
    ];
    let (order, warnings) = start_order(&entries);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(order, ["z_core", "app_jobs", "mid_ui"]);

    let cyclic = vec![
        ("a".into(), true, vec!["b".into()]),
        ("b".into(), true, vec!["a".into()]),
        ("c".into(), true, vec![]),
    ];
    let (order, warnings) = start_order(&cyclic);
    assert_eq!(order, ["c", "a", "b"]);
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("a, b"), "{warnings:?}");
}

#[test]
fn autostart_runs_dependencies_before_dependents() {
    struct OwnedTempDir(PathBuf);
    impl Drop for OwnedTempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    static NEXT_TEMP_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let unique = NEXT_TEMP_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root_path = std::env::temp_dir().join(format!(
        "sixm-deps-order-{}-{nanos}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir(&root_path).unwrap();
    let root = OwnedTempDir(root_path);
    let write = |name: &str, manifest: &str, file: &str, body: &str| {
        let dir = root.0.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("fxmanifest.lua"), manifest).unwrap();
        std::fs::write(dir.join(file), body).unwrap();
    };
    write(
        "app_jobs",
        "fx_version 'cerulean'\ngame 'gta5'\ndependencies { 'z_core', 'oxmysql' }\nserver_script 's.lua'\n",
        "s.lua",
        "local v = exports.z_core:version()\nRegisterCommand('dep_ver', function() print('DEP:' .. v) end)",
    );
    write(
        "z_core",
        "fx_version 'cerulean'\ngame 'gta5'\nserver_script 's.lua'\n",
        "s.lua",
        "exports('version', function() return 'core-9' end)",
    );

    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 4, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.0.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    until("both start", || {
        lines.lock().unwrap().iter().any(|l| l.starts_with("app_jobs ") && l.contains("started"))
    });
    lines.lock().unwrap().clear();
    r.console("dep_ver");
    let out = lines.lock().unwrap().join("\n");
    assert!(out.contains("DEP:core-9"), "{out}");

    drop((r, server));
}

#[test]
fn fivem_resources_hear_other_resources_start_stop_and_restart() {
    struct OwnedTempDir(PathBuf);
    impl Drop for OwnedTempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    static NEXT_TEMP_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let unique = NEXT_TEMP_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root_path = std::env::temp_dir().join(format!(
        "sixm-cross-lifecycle-{}-{nanos}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir(&root_path).unwrap();
    let root = OwnedTempDir(root_path);
    let write = |name: &str, manifest: &str, file: &str, body: &str| {
        let dir = root.0.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let m = if manifest == "fxmanifest.lua" {
            format!("fx_version 'cerulean'\ngame 'gta5'\nserver_script '{file}'\n")
        } else {
            format!("server_scripts = [\"{file}\"]\n")
        };
        std::fs::write(dir.join(manifest), m).unwrap();
        std::fs::write(dir.join(file), body).unwrap();
    };
    write(
        "alpha",
        "fxmanifest.lua",
        "s.lua",
        r#"
        local seen = {}
        AddEventHandler("onResourceStart", function(name)
            local note = name == "beta" and ("=" .. tostring(exports.beta:ping())) or ""
            table.insert(seen, "start:" .. name .. note)
        end)
        AddEventHandler("onServerResourceStart", function(name) table.insert(seen, "srv_start:" .. name) end)
        AddEventHandler("onResourceStop", function(name) table.insert(seen, "stop:" .. name) end)
        AddEventHandler("onServerResourceStop", function(name) table.insert(seen, "srv_stop:" .. name) end)
        RegisterCommand("log", function() print("LOG:" .. table.concat(seen, ",")) end)
        "#,
    );
    write(
        "beta",
        "fxmanifest.lua",
        "s.lua",
        "exports('ping', function() return 42 end)",
    );
    write(
        "native",
        "resource.toml",
        "s.luau",
        r#"
        local own = 0
        on("resource_started", function() own += 1 end)
        on("resource_stopping", function() own += 100 end)
        register_command("native_log", function() print("NATIVE:" .. own) end)
        "#,
    );

    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 4,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.0.clone(), Admins::default(), move |line| {
        l.lock().unwrap().push(line)
    });
    let ask = |command: &str| -> String {
        lines.lock().unwrap().clear();
        r.console(command);
        lines.lock().unwrap().join("\n")
    };
    until("all three start", || {
        lines
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.starts_with("native ") && l.contains("started"))
    });

    assert!(r.console("restart beta").contains("restarted"));
    assert!(r.console("stop beta").contains("stopped"));
    assert!(r.console("start beta").contains("started"));

    let out = ask("log");
    assert!(
        out.contains(
            "LOG:start:alpha,srv_start:alpha,start:beta=42,srv_start:beta,start:native,srv_start:native,stop:beta,srv_stop:beta,start:beta=42,srv_start:beta,stop:beta,srv_stop:beta,start:beta=42,srv_start:beta"
        ),
        "unexpected lifecycle log: {out}"
    );
    assert!(ask("native_log").contains("NATIVE:1"));

    drop((r, server));
}

#[test]
fn fivem_loads_cross_resource_scripts_and_reads_running_resource_files() {
    struct OwnedTempDir(PathBuf);
    impl Drop for OwnedTempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    static NEXT_TEMP_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let unique = NEXT_TEMP_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root_path = std::env::temp_dir().join(format!(
        "sixm-cross-files-{}-{nanos}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir(&root_path).unwrap();
    let root = OwnedTempDir(root_path);

    let lib = root.0.join("lib");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::write(
        lib.join("fxmanifest.lua"),
        "fx_version 'cerulean'\ngame 'gta5'\nshared_script 'shared.lua'\nclient_scripts { '@app/c.lua', 'client_helper.lua' }\nserver_script 's.lua'\nfile 'data.json'\n",
    )
    .unwrap();
    std::fs::write(lib.join("s.lua"), "-- lib server-only").unwrap();
    std::fs::write(lib.join("shared.lua"), "LIB_VAL = 'from-lib'").unwrap();
    std::fs::write(lib.join("client_helper.lua"), "CLIENT_HELPER = true").unwrap();
    std::fs::write(lib.join("undeclared.lua"), "SECRET_UNDECLARED = true").unwrap();
    std::fs::write(lib.join("data.json"), "{\"ok\":true}").unwrap();
    std::fs::write(lib.join(".secret"), "hidden").unwrap();

    let app = root.0.join("app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(
        app.join("fxmanifest.lua"),
        r#"fx_version 'cerulean'
game 'gta5'
shared_script '@lib/shared.lua'
client_scripts { '@lib/client_helper.lua', '@lib/s.lua', '@lib/undeclared.lua', 'c.lua' }
server_scripts { '@lib/data.json', '@lib/undeclared.lua', '@missing/x.lua', 's.lua' }
"#,
    )
    .unwrap();
    std::fs::write(app.join("c.lua"), "print(CLIENT_HELPER)").unwrap();
    std::fs::write(
        app.join("s.lua"),
        r#"
        RegisterCommand("probe_files", function()
            local data = LoadResourceFile("lib", "data.json")
            local srv = LoadResourceFile("lib", "s.lua")
            local und = LoadResourceFile("lib", "undeclared.lua")
            local hidden = LoadResourceFile("lib", ".secret")
            local trav = LoadResourceFile("lib", "../app/s.lua")
            local saved = SaveResourceFile("lib", "out.json", "{}")
            print("PROBE:" .. tostring(LIB_VAL) .. "|" .. tostring(data) .. "|" .. tostring(srv == nil) .. "|" .. tostring(und == nil) .. "|" .. tostring(hidden == nil) .. "|" .. tostring(trav == nil) .. "|" .. tostring(saved))
        end)
        RegisterCommand("probe_stopped", function()
            print("AFTER_STOP:" .. tostring(LoadResourceFile("lib", "data.json") == nil))
        end)
        "#,
    )
    .unwrap();

    // Verify client bundle includes only publicly client-readable @lib scripts, never server-only or undeclared files.
    let (m, fx) = fivem::load(&app, "fxmanifest.lua").unwrap();
    assert_eq!(m.client_scripts, ["@lib/shared.lua", "@lib/client_helper.lua", "c.lua"]);
    assert_eq!(m.server_scripts, ["@lib/shared.lua", "s.lua"]);
    assert!(fx.notes.iter().any(|n| n.contains("@lib/s.lua")));
    assert!(fx.notes.iter().any(|n| n.contains("@lib/undeclared.lua")));
    assert!(fx.notes.iter().any(|n| n.contains("@lib/data.json")));
    assert!(fx.notes.iter().any(|n| n.contains("@missing/x.lua")));
    let b = client_bundle("app", &app, &m, Some(&fx), &Default::default()).unwrap();
    assert_eq!(b.files.get("@lib/shared.lua").map(String::as_str), Some("LIB_VAL = 'from-lib'"));
    assert_eq!(b.files.get("@lib/client_helper.lua").map(String::as_str), Some("CLIENT_HELPER = true"));
    assert!(!b.files.contains_key("@lib/s.lua"));
    assert!(!b.files.contains_key("@lib/undeclared.lua"));

    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 4, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.0.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    until("lib starts before app", || {
        lines.lock().unwrap().iter().any(|l| l.starts_with("lib ") && l.contains("started"))
    });

    lines.lock().unwrap().clear();
    r.console("probe_files");
    let out = lines.lock().unwrap().join("\n");
    assert!(out.contains("PROBE:from-lib|{\"ok\":true}|true|true|true|true|false"), "{out}");

    assert!(r.console("stop lib").contains("stopped"));
    lines.lock().unwrap().clear();
    r.console("probe_stopped");
    let stopped_out = lines.lock().unwrap().join("\n");
    assert!(stopped_out.contains("AFTER_STOP:true"), "{stopped_out}");

    drop((r, server));
}

/// What `c` is sent until `done` says it has all it needs (or 10 s), in order: script events as
/// (name, first argument), notices as ("notice", text). A batch is kept whole.
fn collect(c: &Client, done: impl Fn(&[(String, serde_json::Value)]) -> bool) -> Vec<(String, serde_json::Value)> {
    let end = Instant::now() + Duration::from_secs(10);
    let mut out = Vec::new();
    while Instant::now() < end {
        for e in c.events() {
            match e {
                Event::Script { name, args } => out.push((name, args.first().cloned().unwrap_or_default())),
                Event::Notice(text) => out.push(("notice".into(), json!(text))),
                _ => {}
            }
        }
        if done(&out) {
            return out;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("not all of it came: {out:?}");
}

#[test]
fn a_resource_can_refuse_a_players_command_and_say_why() {
    let root = std::env::temp_dir().join(format!("sixm-veto-{}", std::process::id()));
    for (name, script) in [
        ("gate", r#"
            for _, name in {"hello", "bare", "long", "boom", "spin", "late", "both", "plain"} do
                register_command(name, function(src, args) net.emit(-1, "gate:ran", {name = name, src = src, args = args}) end)
            end
            net.on("gate:say", function(src) net.emit(-1, "gate:ran", {name = "said", src = src}) end)
            register_command("staff", function(src) net.emit(-1, "gate:ran", {name = "staff", src = src}) end, {restricted = true})
            on("command", function(src, name, args)
                net.emit(-1, "gate:asked", {src = src, name = name, args = args})
                if name == "hello" and args[1] == "no" then return false, "not\nnow" end
                if name == "late" then return false, "first reason" end
                if name == "bare" then return false end
                if name == "long" then return false, string.rep("x", 500) end
                if name == "boom" then error("handler broke") end
                if name == "spin" then while true do end end
                if name == "staff" then return false, "never read" end
            end)
            on("command", function(_, name)
                if name == "late" then return false, "second reason" end
            end)
        "#),
        ("also", r#"
            on("command", function(src, name) if name == "both" then return false, "also no" end end)
            on("command", function(src, name) if name == "late" then return false, "second handler" end end)
        "#),
    ] {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
        std::fs::write(dir.join("server.luau"), script).unwrap();
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = log.clone();
    let resources = Resources::start(&server, root.clone(), Admins::default(), move |line| { eprintln!("{line}"); l.lock().unwrap().push(line) });
    let a = Client::connect(&server.addr.to_string(), "alice", Identity::generate().unwrap()).unwrap();
    until("alice is in", || a.view().id.is_some());
    let ia = a.view().id.unwrap();
    // Events reach a player once the server has their first state: ask until one does, then take the rest.
    a.send_state(PlayerState { seq: 1, pos: [0.0, 0.0, 0.0], ..PlayerState::default() });
    let mut heard = false;
    until("a first answer", || {
        a.command("plain warm");
        std::thread::sleep(Duration::from_millis(20));
        heard |= a.events().iter().any(|e| matches!(e, Event::Script { name, .. } if name == "gate:ran"));
        heard
    });
    // What the asking left behind comes before this one's answer: drop it all.
    a.command("plain drained");
    until("the last of it", || {
        a.events().iter().any(|e| matches!(e, Event::Script { name, args } if name == "gate:ran" && args[0]["args"] == json!(["drained"])))
    });
    // Sends `line`, then a command nothing refuses, and gives what came up to that one's answer.
    let run = |line: &str| {
        a.command(line);
        a.command("plain end");
        collect(&a, |seen| seen.iter().any(|(n, v)| n == "gate:ran" && v["args"] == json!(["end"])))
    };
    let names = |seen: &[(String, serde_json::Value)], what: &str| -> Vec<serde_json::Value> {
        seen.iter().filter(|(n, _)| n == what).map(|(_, v)| v.clone()).collect()
    };

    // Allowed: asked with who, the lower-case name and the words, then run.
    let seen = run("/HELLO Yes there");
    assert_eq!(names(&seen, "gate:asked")[0], json!({"src": ia, "name": "hello", "args": ["Yes", "there"]}));
    assert_eq!(names(&seen, "gate:ran")[0], json!({"name": "hello", "src": ia, "args": ["Yes", "there"]}));
    assert!(names(&seen, "notice").is_empty());

    // Refused with a reason: they see the reason, and the command did not run.
    let seen = run("hello no");
    assert_eq!(names(&seen, "notice"), vec![json!("not now")]);
    assert_eq!(names(&seen, "gate:ran").len(), 1, "only the command after it ran: {seen:?}");

    // Refused without one: the plain text. A reason too long is cut.
    let seen = run("bare");
    assert_eq!(names(&seen, "notice"), vec![json!("/bare is not allowed right now")]);
    assert_eq!(names(&seen, "gate:ran").len(), 1);
    let seen = run("long");
    assert_eq!(names(&seen, "notice"), vec![json!("x".repeat(200))]);
    assert_eq!(names(&seen, "gate:ran").len(), 1);

    // A handler that errors lets the command run, and the error is logged.
    let seen = run("boom");
    assert!(names(&seen, "notice").is_empty());
    assert_eq!(names(&seen, "gate:ran").len(), 2, "boom ran: {seen:?}");
    assert!(log.lock().unwrap().iter().any(|l| l.contains("[gate]") && l.contains("handler broke")), "{:?}", log.lock().unwrap());

    // A handler that never ends is stopped at the scripts' time limit, and the command runs.
    let seen = run("spin");
    assert!(names(&seen, "notice").is_empty());
    assert_eq!(names(&seen, "gate:ran").len(), 2, "spin ran: {seen:?}");
    assert!(log.lock().unwrap().iter().any(|l| l.contains("[gate]") && l.contains("took longer")), "{:?}", log.lock().unwrap());

    // A different resource cannot veto the owner's command.
    let seen = run("both");
    assert!(names(&seen, "notice").is_empty());
    assert_eq!(names(&seen, "gate:ran").len(), 2);
    // The first handler in the command's own resource wins.
    let seen = run("late");
    assert_eq!(names(&seen, "notice"), [json!("first reason")]);
    assert_eq!(names(&seen, "gate:ran").len(), 1);
    assert!(log.lock().unwrap().iter().any(|l| l.contains("[gate] refused command /hello")));

    // Not asked at all: a command nobody has, and a restricted one a player may not run.
    let seen = run("nothing");
    assert_eq!(names(&seen, "notice").len(), 1);
    assert!(names(&seen, "notice")[0].as_str().unwrap().contains("unknown command /nothing"));
    assert_eq!(names(&seen, "gate:asked").len(), 1, "only the command after it: {seen:?}");
    let seen = run("staff");
    assert!(names(&seen, "notice")[0].as_str().unwrap().contains("only an admin may"), "{seen:?}");
    assert_eq!(names(&seen, "gate:asked").len(), 1, "{seen:?}");

    // A net event from the player (chat text is one) is not a command: nothing is asked.
    a.emit("gate:say", vec![]);
    let seen = run("plain after");
    assert_eq!(names(&seen, "gate:ran").iter().filter(|v| v["name"] == "said").count(), 1, "{seen:?}");
    let asked: Vec<_> = names(&seen, "gate:asked").iter().map(|v| v["name"].clone()).collect();
    assert_eq!(asked, vec![json!("plain"), json!("plain")], "only the two commands were asked: {seen:?}");

    // The console is never asked, so a handler cannot lock the server's owner out, whatever it says.
    assert_eq!(resources.console("both"), "");
    assert_eq!(resources.console("staff"), "");
    let seen = run("plain again");
    assert_eq!(names(&seen, "gate:ran").iter().filter(|v| v["src"] == 0).count(), 2, "both ran as the console: {seen:?}");
    let asked = names(&seen, "gate:asked");
    assert!(asked.len() == 2 && asked.iter().all(|v| v["src"] == ia), "only the two player commands were asked: {seen:?}");

    drop((a, server));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn refusal_audit_is_bounded_and_strips_control_characters() {
    let now = Instant::now();
    let mut log = super::RefusalLog::default();
    for _ in 0..8 {
        assert_eq!(log.note(now), (true, 0));
    }
    for _ in 0..5 {
        assert_eq!(log.note(now), (false, 0));
    }
    assert_eq!(log.note(now + Duration::from_secs(1)), (true, 5));
    assert_eq!(super::refusal_text(" hi\nthere\x07 ", 20), "hi there");
    assert_eq!(super::refusal_text("\r\nhi", 20), "hi");
    assert_eq!(super::refusal_text(&"ab\n".repeat(100_000), 5), "ab ab");
}

/// A lobby resource starts every new player in a zone of their own, so
/// nobody in zone 0 sees them, and moves them to zone 0 when it chooses. The
/// setting is the resource's: a restart keeps it, a stop gives it up.
#[test]
fn a_resource_chooses_where_new_players_start() {
    let root = std::env::temp_dir().join(format!("sixm-lobby-{}", std::process::id()));
    let dir = root.join("lobby");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("resource.toml"),
        "server_scripts = [\"server.luau\"]\n",
    )
    .unwrap();
    let script = "assert(set_join_zone(500, true) == true)\n\
        assert(set_join_zone(4294967295, true) == false)\n\
        on(\"player_joined\", function(p)\n\
        net.emit(p.id, \"lobby:in\", {zone = p.zone})\n\
        if p.name == \"chosen\" then set_zone(p.id, 0) end\nend)\n";
    std::fs::write(dir.join("server.luau"), script).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 8,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let resources = Resources::start(&server, root.clone(), Admins::default(), |l| {
        eprintln!("{l}")
    });
    let addr = server.addr.to_string();
    let join = |name: &str| {
        let c = Client::connect(&addr, name, Identity::generate().unwrap()).unwrap();
        until("joined", || c.view().id.is_some());
        (c.view().id.unwrap(), c)
    };
    // In zone 0 before the lobby asked (the resource starts with the server,
    // so stop it, as a server without one would be).
    assert!(resources.console("stop lobby").contains("stopped"));
    let (i0, a) = join("early");
    assert_eq!(server.zone(i0), Some(0));
    assert!(resources.console("start lobby").contains("started"));

    let (ib, b) = join("visitor");
    assert_eq!(server.zone(ib), Some(500 + ib));
    assert!(
        b.view().players.is_empty(),
        "the visitor's Welcome holds nobody from zone 0"
    );
    until("told its zone", || {
        b.events().iter().any(|e| {
            matches!(e,
        Event::Script { name, args } if name == "lobby:in" && args[0]["zone"] == json!(500 + ib))
        })
    });
    // Their join was not announced in zone 0.
    assert!(!a.view().players.contains_key(&ib));
    // A script moves a player on from player_joined, as it can today.
    let (ic, c) = join("chosen");
    until("moved to zone 0", || server.zone(ic) == Some(0));
    until("seen in zone 0", || a.view().players.contains_key(&ic));
    until("sees zone 0", || c.view().players.contains_key(&i0));
    // A restart holds it; a stop gives it up.
    assert!(resources.console("restart lobby").contains("restarted"));
    let (id, _d) = join("again");
    assert_eq!(server.zone(id), Some(500 + id));
    assert!(resources.console("stop lobby").contains("stopped"));
    let (ie, _e) = join("last");
    assert_eq!(server.zone(ie), Some(0));
    drop((a, b, c, server));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn preflight_reads_server_scripts_as_text_even_if_bundled_as_ui_assets() {
    let root = std::env::temp_dir().join(format!("sixm-preflight-{}", Identity::generate().unwrap().public_hex()));
    let resource = root.join("fixture");
    std::fs::create_dir_all(&resource).unwrap();
    let assets: [(&str, &[u8]); 3] = [
        ("resource.toml", br#"
            server_scripts = ["part.png"]
            ui_page = "index.html"
            files = ["part.png"]
        "#),
        ("index.html", b"<!doctype html><title>fixture</title>"),
        ("part.png", b"\xff"),
    ];
    for (path, bytes) in assets {
        std::fs::write(resource.join(path), bytes).unwrap();
    }
    let errors = check_declarations(&root, false);
    for (path, _) in assets {
        std::fs::remove_file(resource.join(path)).unwrap();
    }
    std::fs::remove_dir(resource).unwrap();
    std::fs::remove_dir(root).unwrap();
    assert_eq!(errors, ["fixture: part.png: server source is not UTF-8"]);
}

mod links;
mod online;
mod prop_interact;
mod roster;
mod scope;

/// The shipped `save` resource keeps a player's record in the database: the
/// restored clothes survive a death until the game confirms re-dressing.
#[test]
fn the_save_resource_keeps_a_players_record() {
    let base = std::env::temp_dir().join(format!("sixm-record-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("resources");
    std::fs::create_dir_all(root.join("save")).unwrap();
    for e in std::fs::read_dir(shipped().join("save")).unwrap().flatten() {
        std::fs::copy(e.path(), root.join("save").join(e.file_name())).unwrap();
    }
    let key = base.join("player.key");
    let owner = Identity::load_or_create(&key).unwrap().public_hex();
    let old = json!({"x": 17, "y": 22, "z": 6, "ped": "abc"});
    let store = root.join("save/store.json");
    std::fs::write(&store, json!({(owner.clone()): old}).to_string()).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let join = || {
        let c = Client::connect(&server.addr.to_string(), "racer", Identity::load_or_create(&key).unwrap()).unwrap();
        until("joined", || c.view().id.is_some());
        c
    };
    // The next script event called `name` that `c` hears; what else it hears
    // waits in `heard`.
    let next = |c: &Client, heard: &mut Vec<Event>, name: &str| {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            heard.extend(c.events());
            let at = heard.iter().position(|e| matches!(e, Event::Script { name: n, .. } if n == name));
            if let Some(Event::Script { args, .. }) = at.map(|i| heard.remove(i)) {
                return args[0].clone();
            }
            assert!(Instant::now() < end, "never: {name}\n{}", lines.lock().unwrap().join("\n"));
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let outfit = json!({"items": ["1a2b3c4d", "5e6f7a8b"], "variants": [["1a2b3c4d", "2"]]});

    let (mut ha, mut hb) = (Vec::new(), Vec::new());
    let a = join();
    a.emit("save:hello", vec![]);
    let first = next(&a, &mut ha, "save:restore");
    assert_eq!(first["x"].as_f64(), Some(17.0));
    assert_eq!(first["ped"], "abc");
    a.emit("save:look", vec![json!({"ped": false, "preset": false, "outfit": outfit})]);
    // A death holds the clothes until the game says they are on again.
    a.died(None, 0);
    a.emit("save:look", vec![json!({"ped": false, "preset": false, "outfit": {"items": ["99"], "variants": []}})]);
    a.respawned();
    assert_eq!(next(&a, &mut ha, "save:dress"), outfit);
    // sixm loads again in the same game, as for an update in play: the server
    // holds the player's place, so the resource hears no `player_left`. The
    // new script has nothing yet; the player stands where they stood.
    a.close_for_now();
    let a = join();
    a.emit("save:hello", vec![]);
    let again = next(&a, &mut Vec::new(), "save:restore");
    assert_eq!(again["outfit"], outfit, "{again}");
    assert!(again.get("x").is_none(), "{again}");
    a.close();
    until("left", || server.players().is_empty());

    let b = join();
    b.emit("save:hello", vec![]);
    let back = next(&b, &mut hb, "save:restore");
    assert_eq!(back["outfit"], outfit, "{back}");
    assert_eq!(back["x"].as_f64(), Some(17.0));
    assert!(base.join("data/db/save.db").is_file());
    b.emit("save:look", vec![json!({"ped": "bb", "preset": "ff"})]);
    b.close();
    until("left again", || server.players().is_empty());
    let c = join();
    c.emit("save:hello", vec![]);
    let ped = next(&c, &mut Vec::new(), "save:restore");
    assert_eq!(ped["ped"], "bb");
    assert_eq!(ped["preset"], "ff");
    assert!(ped.get("outfit").is_none());
    c.close();
    drop((r, server));
    // store.set writes on the store's own thread: wait for it before reading.
    assert!(crate::store::flush(Duration::from_secs(10)));
    let remaining: serde_json::Value = serde_json::from_slice(&std::fs::read(store).unwrap()).unwrap();
    assert!(remaining.get(owner.as_str()).is_none());
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn retired_resources_remain_host_owned_and_keep_their_startup_policy() {
    use crate::bundled::{HISTORY, When, update};
    let base = std::env::temp_dir().join(format!("sixm-retired-{}", std::process::id()));
    let root = base.join("resources");
    let manifest = "version = '1'
server_scripts = ['server.luau']
";
    let previous = [
        ("jobs/resource.toml", manifest),
        ("garage/resource.toml", manifest),
        ("progress/resource.toml", "autostart = false
"),
        ("jobs/server.luau", "print('legacy')"),
        ("garage/server.luau", "print('original')"),
    ];
    update(&root, 193, &previous, "", true, When::Init).unwrap();
    std::fs::write(root.join("garage/server.luau"), "print('host')").unwrap();
    std::fs::write(root.join("jobs/store.json"), "{}").unwrap();
    for name in ["jobs/", "garage/", "progress/"] {
        assert!(!crate::config::bundled_files().iter().any(|(p, _)| p.starts_with(name)));
        assert!(!HISTORY.lines().any(|l| l.starts_with(name)));
    }
    update(&root, 194, &[("generic/resource.toml", "version = '1'")], HISTORY, true, When::Start).unwrap();
    for (file, original) in previous {
        let expected = if file == "garage/server.luau" { "print('host')" } else { original };
        assert_eq!(std::fs::read_to_string(root.join(file)).unwrap(), expected);
    }
    assert_eq!(std::fs::read_to_string(root.join("jobs/store.json")).unwrap(), "{}");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let host = Resources::start(&server, root, Admins::default(), |_| {});
    let list = host.console("resources");
    for expected in ["jobs 1: running", "garage 1: running", "progress: stopped (autostart off)"] {
        assert!(list.contains(expected), "{list}");
    }
    drop((host, server));
    let _ = std::fs::remove_dir_all(base);
}

/// The stock traffic-cleanup resource with the server stood in for: a jam
/// far from everyone is cleared by the games running it, a jam beside a
/// player is not, and an abandoned car goes only once it has stood for long.
#[test]
fn traffic_cleanup_clears_far_jams_and_old_abandoned_cars_only() {
    let (_, source) = crate::config::bundled_files()
        .iter()
        .find(|(p, _)| *p == "traffic-cleanup/server.luau")
        .expect("the traffic-cleanup resource");
    let vm = sixm_script::Vm::new("traffic-cleanup", sixm_script::Limits::SERVER, |_| {}).unwrap();
    // The server, faked: the clock, the players and objects, and what was done.
    vm.load("fake.luau", r#"
        clock = 0
        now = function() return clock end
        set_interval = function(_, f) pass = f return 1 end
        saved = {}
        store = { get = function(k) return saved[k] end, set = function(k, v) saved[k] = v end }
        is_admin = function() return true end
        notice = function() end
        print = function() end
        people = { { id = 1, zone = 0, pos = { x = 0, y = 0, z = 0 } } }
        players = function() return people end
        things = {}
        objects = function() return things end
        asked, removed = {}, {}
        net = { emit = function(to, name, ids) table.insert(asked, { to = to, name = name, ids = ids }) end }
        remove_object = function(id) table.insert(removed, id) return true end
        traffic = 0.6
        world = { get = function() return { traffic = traffic } end,
                  set_traffic = function(v) traffic = v return true end }
        local function driver(id, owner, x)
            return { id = id, owner = owner, zone = 0, kind = "ped", model = "1", pos = { x = x, y = 0, z = 0 },
                     ambient = true, parked = false, driving = true, riders = 0, quiet = 0.1 }
        end
        -- A jam of five 500 m off, and one of five 50 m from the player.
        for i = 1, 5 do table.insert(things, driver(100 + i, 2, 500 + i * 6)) end
        for i = 1, 5 do table.insert(things, driver(200 + i, 3, 50 + i * 6)) end
        -- A player's car left 600 m off.
        table.insert(things, { id = 300, owner = 4, zone = 0, kind = "vehicle", model = "2", pos = { x = 600, y = 0, z = 0 },
                               ambient = false, parked = false, driving = false, riders = 0, quiet = 0.1 })
        -- A car someone sat in until 500 s: its empty clock starts then.
        table.insert(things, { id = 301, owner = 4, zone = 0, kind = "vehicle", model = "2", pos = { x = 700, y = 0, z = 0 },
                               ambient = false, parked = false, driving = false, riders = 1, quiet = 0.1 })
    "#).unwrap();
    vm.load("server.luau", source).unwrap();
    let run = |at: u32| -> serde_json::Value {
        vm.eval(&format!("clock = {at}; pass(); return {{ asked = asked, removed = removed, traffic = traffic }}")).unwrap()
    };
    let did = run(0);
    assert!(did["asked"].as_array().is_none_or(|a| a.is_empty()), "off by default: {did}");
    assert!(vm.command("trafficclean", 0, &["on".into()], "trafficclean on").unwrap().is_ok());
    run(0);
    // Standing 40 s: not yet a jam's 45.
    let did = run(40);
    assert!(did["asked"].as_array().is_none_or(|a| a.is_empty()), "too soon: {did}");
    let did = run(50);
    let asked = did["asked"].as_array().unwrap();
    assert_eq!(asked.len(), 1, "only the far jam's game is asked: {did}");
    assert_eq!(asked[0]["to"], 2);
    assert_eq!(asked[0]["name"], "sixm:traffic_clear");
    assert_eq!(asked[0]["ids"].as_array().unwrap().len(), 5);
    // Not asked again straight away; the abandoned car only after ten minutes.
    let did = run(55);
    assert_eq!(did["asked"].as_array().unwrap().len(), 1);
    assert!(did["removed"].as_array().is_none_or(|a| a.is_empty()));
    vm.eval("things[#things].riders = 0").unwrap();
    run(500);
    let did = run(601);
    assert_eq!(did["removed"], serde_json::json!([300]), "301 has been empty only 101 s: {did}");
    // A busy line of 1-3 is refused: traffic could never go back.
    assert!(vm.command("trafficclean", 0, &["set".into(), "busy_players".into(), "2".into()], "trafficclean set busy_players 2").unwrap().is_ok());
    assert_eq!(vm.eval("return saved.settings.busy_players").unwrap(), serde_json::json!(24));
    // Busy: traffic lowered while 24 are in, back when they go.
    vm.eval("for i = 2, 24 do table.insert(people, { id = i, zone = 1, pos = { x = 0, y = 0, z = 0 } }) end").unwrap();
    let did = run(610);
    assert!((did["traffic"].as_f64().unwrap() - 0.36).abs() < 1e-6, "{did}");
    vm.eval("for i = 1, 10 do table.remove(people) end").unwrap();
    let did = run(615);
    assert!((did["traffic"].as_f64().unwrap() - 0.6).abs() < 1e-6, "{did}");
    // Kept between restarts.
    assert_eq!(vm.eval("return saved.settings.enabled").unwrap(), serde_json::json!(true));
}

/// The shipped radio resource is off until started; started, its station is
/// on the air and players' games are told its name; stopped, it goes off the
/// air. A script's bad station is refused with why. Nobody is near a tuned
/// car here, so nothing is fetched.
#[test]
fn the_radio_resource_puts_its_station_on_and_off_the_air() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let base = std::env::temp_dir().join(format!("sixm-radio-{}-{}", std::process::id(), server.addr.port()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    for (path, text) in crate::config::bundled_files().iter().filter(|(p, _)| p.starts_with("radio/")) {
        let to = base.join(path);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, text).unwrap();
    }
    let bad = base.join("badradio");
    std::fs::create_dir(&bad).unwrap();
    std::fs::write(bad.join("resource.toml"), "autostart = false\nserver_scripts = [\"server.luau\"]").unwrap();
    std::fs::write(bad.join("server.luau"), r#"
        local ok, why = station.set("Home", "http://2130706433/", 0.5)
        print("bad: " .. tostring(ok) .. " " .. tostring(why))
        ok, why = station.set("Home", "ftp://example.org/", 0.5)
        print("bad: " .. tostring(ok) .. " " .. tostring(why))
        ok, why = station.set("Home", "http://example.org/", 3)
        print("bad: " .. tostring(ok) .. " " .. tostring(why))
        ok, why = station.set("Home", "http://127.0.0.1:8000/live.mp3", 0.5)
        print("bad: " .. tostring(ok) .. " " .. tostring(why))
    "#).unwrap();
    let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = log.clone();
    let host = Resources::start(&server, base.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    assert!(host.console("resources").contains("radio: stopped (autostart off)"), "{}", host.console("resources"));
    let c = Client::connect(&server.addr.to_string(), "alice", Identity::generate().unwrap()).unwrap();
    let told = |want: serde_json::Value| {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if wait(&c, 50).iter().any(|e| matches!(e, Event::Script { name, args } if name == "sixm:station" && args.first() == Some(&want))) {
                return true;
            }
        }
        false
    };
    // A script's bad stations: refused, and why.
    host.console("start badradio");
    let lines = log.lock().unwrap().join("\n");
    assert_eq!(lines.matches("bad: false").count(), 4, "{lines}");
    assert!(lines.contains("bad: false the address is not on the public internet"), "{lines}");
    assert!(lines.contains("four numbers") && lines.contains("http://") && lines.contains("0 to 1"), "{lines}");
    // The shipped one, started: on the air with its placeholder.
    host.console("start radio");
    assert!(told(json!("NextM Radio")));
    let status = host.console("station");
    assert!(log.lock().unwrap().iter().any(|l| l.contains("NextM Radio: idle, 0 listening")), "{status} {:?}", log.lock().unwrap());
    // Stopped: off the air, and the games are told.
    host.console("stop radio");
    assert!(told(serde_json::Value::Null));
    drop((c, host, server));
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn anticheat_resource_api_exempts_and_notes_heal() {
    let base = std::env::temp_dir().join(format!("sixm-ac-api-{}", std::process::id()));
    let root = base.join("resources");
    let res = root.join("guard");
    std::fs::create_dir_all(&res).unwrap();
    std::fs::write(res.join("resource.toml"), "version = '1'\nserver_scripts = ['server.luau']\n").unwrap();
    std::fs::write(
        res.join("server.luau"),
        "assert(anticheat.exempt(9999, true) == false)\n\
         assert(anticheat.note_heal(9999) == false)\n\
         on('player_joined', function(p)\n\
             assert(anticheat.exempt(p.id, true) == true)\n\
             assert(anticheat.note_heal(p.id) == true)\n\
             net.emit(p.id, 'guard:ok', true)\n\
         end)\n",
    )
    .unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), anticheat: larp_net::server::AnticheatMode::Kick, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let host = Resources::start(&server, root, Admins::default(), |_| {});
    let addr = server.addr.to_string();
    let c = Client::connect(&addr, "protected", Identity::generate().unwrap()).unwrap();
    until("guard:ok", || {
        c.events().into_iter().any(|e| matches!(e, Event::Script { name, .. } if name == "guard:ok"))
    });
    // Stopping the resource releases its exemptions cleanly.
    assert!(host.console("stop guard").contains("stopped"));
    c.close();
    drop((host, server));
    let _ = std::fs::remove_dir_all(base);
}

/// The player data in `events`: (owner, key, value) of each `set`, and the
/// owners of each `gone`.
fn player_data_in(events: &[Event]) -> (Vec<(u64, String, Json)>, Vec<u64>) {
    let (mut sets, mut gone) = (Vec::new(), Vec::new());
    for e in events {
        if let Event::Script { name, args } = e
            && name == player_data::EVENT
        {
            match args.first().and_then(Json::as_str) {
                Some("set") => sets.push((args[1].as_u64().unwrap(), args[2].as_str().unwrap().to_owned(), args[3].clone())),
                Some("gone") => gone.push(args[1].as_u64().unwrap()),
                other => panic!("unknown player data message {other:?}"),
            }
        }
    }
    (sets, gone)
}

/// The entity data in `events`: (object, key, value) of each `set`, and
/// the objects of each `gone`.
fn entity_data_in(events: &[Event]) -> (Vec<(u64, String, Json)>, Vec<u64>) {
    let (mut sets, mut gone) = (Vec::new(), Vec::new());
    for e in events {
        if let Event::Script { name, args } = e
            && name == entity_data::EVENT
        {
            match args.first().and_then(Json::as_str) {
                Some("set") => sets.push((args[1].as_u64().unwrap(), args[2].as_str().unwrap().to_owned(), args[3].clone())),
                Some("gone") => gone.push(args[1].as_u64().unwrap()),
                other => panic!("unknown entity data message {other:?}"),
            }
        }
    }
    (sets, gone)
}

/// What server scripts keep on a shared car reaches every game, one that
/// joins later too, and goes when the car does. Only a car that is there
/// takes data, and no script can forge the server's event.
#[test]
fn entity_data_reaches_every_game_and_goes_with_its_car() {
    /// A folder this test made, new, and so may remove.
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-edata-{}-{nanos}", std::process::id()));
        // `create_dir` fails on a folder that is there: that one isn't ours.
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    let dir = own.0.join("garage");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(dir.join("server.luau"), r#"
        register_command("ed", function(_, a)
            local obj = tonumber(a[2])
            if a[1] == "set" then print("set", entity_data.set(obj, a[3], tonumber(a[4]) or a[4]))
            elseif a[1] == "get" then print("get", entity_data.get(obj, a[3]), json.encode(entity_data.get(obj)))
            end
        end, {restricted = true})
        print("forged", pcall(net.emit, -1, "sixm:edata", "set", 1, "owner", 1))
        print("bad key", pcall(entity_data.set, 1, "", 1))
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, own.0.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    wait(&a, 400);
    wait(&b, 10);
    a.send_state(PlayerState { seq: 1, pos: [1., 0., 0.], ..Default::default() });
    a.spawn_object(larp_net::ObjectKind::Vehicle, 0x3d45, [1., 0., 0.], 0.);
    let until = Instant::now() + Duration::from_secs(5);
    let car = loop {
        if let Some(id) = a.view().objects.keys().next().copied() {
            break id as u64;
        }
        assert!(Instant::now() < until, "no car");
        std::thread::sleep(Duration::from_millis(20));
    };
    let said = |what: &str| {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let all = lines.lock().unwrap().join("\n");
            if all.contains(what) || Instant::now() > until {
                return all;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let all = said("entity_data.set: a key");
    assert!(all.contains("forged false") && all.contains("entity_data.set: a key"), "{all}");

    r.console(&format!("ed set {car} owner 7"));
    r.console(&format!("ed set {car} plate CHIEV42"));
    r.console("ed set 999999 owner 7");
    for cl in [&a, &b] {
        let mut got = entity_data_in(&wait(cl, 400)).0;
        got.sort_by(|x, y| x.1.cmp(&y.1));
        assert_eq!(got, [(car, "owner".into(), json!(7)), (car, "plate".into(), json!("CHIEV42"))]);
    }
    let all = said("no such object");
    assert!(all.contains("set false no such object"), "{all}");
    r.console(&format!("ed get {car} owner"));
    let all = said("get 7");
    assert!(all.contains(r#"get 7 {"owner":7,"plate":"CHIEV42"}"#), "{all}");

    // A late joiner gets what is there.
    let c = Client::connect(&addr, "carol", Identity::generate().unwrap()).unwrap();
    let mut on_c = entity_data_in(&wait(&c, 500)).0;
    on_c.sort_by(|x, y| x.1.cmp(&y.1));
    assert_eq!(on_c, [(car, "owner".into(), json!(7)), (car, "plate".into(), json!("CHIEV42"))]);

    // The car goes: its data goes with it, and every game is told.
    assert!(server.handle().remove_object(car as u32));
    for cl in [&a, &b, &c] {
        assert_eq!(entity_data_in(&wait(cl, 400)).1, [car]);
    }
    r.console(&format!("ed get {car} owner"));
    let all = said("get nil {}");
    assert!(all.contains("get nil {}"), "{all}");
}

/// A game asks to change shared data: only what a script opened, only its own
/// player's and the cars it runs, and never from a value that has changed since.
#[test]
fn a_game_may_ask_to_change_only_what_is_opened_and_its_own() {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let base = std::env::temp_dir().join(format!("sixm-asks-{}-{nanos}", std::process::id()));
    let dir = base.join("moods");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(dir.join("server.luau"), r#"
        player_data.allow("mood", {type = "string", most = 16})
        entity_data.allow("lights", {type = "boolean"})
        print("reserved", pcall(entity_data.allow, "locked"))
        on("player_data_asked", function(from, id, key, value, old) print("heard", from == id, key, value, old) end)
        on("entity_data_asked", function(from, obj, key, value, old) print("car", key, value, old) end)
        print("open")
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, base.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    until("both in", || a.view().id.is_some() && b.view().id.is_some());
    until("open", || lines.lock().unwrap().iter().any(|l| l.contains("open")));
    let (alice, bob) = (a.view().id.unwrap(), b.view().id.unwrap());
    a.send_state(PlayerState { seq: 1, pos: [1., 0., 0.], ..Default::default() });
    a.spawn_object(larp_net::ObjectKind::Vehicle, 0x3d45, [1., 0., 0.], 0.);
    until("a car", || !b.view().objects.is_empty());
    let car = b.view().objects.keys().next().copied().unwrap();
    wait(&a, 200);
    wait(&b, 10);
    let ask = |c: &Client, args: Vec<Json>| c.emit(state_asks::ASK, args);
    let answers = |c: &Client| -> (Vec<Json>, Vec<Json>) {
        let events = wait(c, 400);
        let no = events.iter().filter_map(|e| match e {
            Event::Script { name, args } if name == state_asks::ANSWER => Some(args[3].clone()), _ => None }).collect();
        let mut sets: Vec<Json> = player_data_in(&events).0.into_iter().chain(entity_data_in(&events).0).map(|(id, k, v)| json!([id, k, v])).collect();
        sets.dedup();
        (no, sets)
    };
    // Granted: everyone gets it, the asker too, and the scripts hear of it.
    ask(&a, vec![json!("player"), json!(alice), json!("mood"), json!("calm")]);
    ask(&a, vec![json!("entity"), json!(car), json!("lights"), json!(true)]);
    let sets = vec![json!([alice, "mood", "calm"]), json!([car, "lights", true])];
    assert_eq!(answers(&a), (vec![], sets.clone()));
    assert_eq!(answers(&b), (vec![], sets));
    // Refused: another's, a car another runs, a key nobody opened, a bad value, the server's own bag.
    ask(&b, vec![json!("player"), json!(alice), json!("mood"), json!("sad")]);
    ask(&b, vec![json!("entity"), json!(car), json!("lights"), json!(false)]);
    ask(&b, vec![json!("player"), json!(bob), json!("cash"), json!(1_000_000)]);
    ask(&b, vec![json!("player"), json!(bob), json!("mood"), json!(7)]);
    ask(&b, vec![json!("player"), json!(0), json!("mood"), json!("sad")]);
    ask(&b, vec![json!("entity"), json!(car), json!("locked"), json!(false)]);
    ask(&b, vec![json!("what"), json!(bob), json!("mood"), json!("sad")]);
    let (no, sets) = answers(&b);
    assert_eq!(no, ["not yours", "not yours", "not allowed", "bad value", "not yours", "not allowed"].map(|w| json!(w)));
    assert!(sets.is_empty() && answers(&a).1.is_empty(), "nothing changed anywhere");
    // Made from a value that is not there any more, then from the one that is.
    ask(&a, vec![json!("player"), json!(alice), json!("mood"), json!("sad"), json!("angry")]);
    ask(&a, vec![json!("player"), json!(alice), json!("mood"), json!("glad"), json!("calm")]);
    assert_eq!(answers(&a), (vec![json!("changed meanwhile")], vec![json!([alice, "mood", "glad"])]));
    // A flood: sixty at once, the rest not even answered.
    for i in 0..300 { ask(&b, vec![json!("player"), json!(bob), json!("mood"), json!(format!("m{i}"))]); }
    wait(&b, 500);
    let heard = lines.lock().unwrap().iter().filter(|l| l.contains("heard true mood m")).count();
    assert!((1..=90).contains(&heard), "{heard}");
    let all = lines.lock().unwrap().join("\n");
    assert!(all.contains("heard true mood calm nil") && all.contains("heard true mood glad calm") && all.contains("car lights true nil") && all.contains("reserved false"), "{all}");
    // The resource stops: its keys are closed with it.
    assert!(r.console("stop moods").contains("stopped"));
    std::thread::sleep(Duration::from_millis(1200));
    wait(&a, 10);
    ask(&a, vec![json!("player"), json!(alice), json!("mood"), json!("calm")]);
    assert_eq!(answers(&a).0, [json!("not allowed")]);
    drop((a, b, r, server));
    let _ = std::fs::remove_dir_all(base);
}

/// `resources` says how much script time each resource takes a second,
/// once it has run a window: a busy one more than an idle one.
#[test]
fn resources_say_their_script_time() {
    /// A folder this test made, new, and so may remove.
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-load-{}-{nanos}", std::process::id()));
        // `create_dir` fails on a folder that is there: that one isn't ours.
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    for (name, script) in [
        ("busy", "set_interval(50, function() local t = os.clock() + 0.01 while os.clock() < t do end end)"),
        ("idle", "set_interval(1000, function() end)"),
    ] {
        let dir = own.0.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
        std::fs::write(dir.join("server.luau"), script).unwrap();
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let r = Resources::start(&server, own.0.clone(), Admins::default(), |_| {});
    assert!(!r.console("resources").contains("ms/s"), "nothing before a window");
    let until = Instant::now() + Duration::from_secs(10);
    let json = loop {
        let json: Json = serde_json::from_str(&r.console("resources --json")).unwrap();
        if json["resources"].as_array().unwrap().iter().all(|x| !x["script_us_per_s"].is_null()) {
            break json;
        }
        assert!(Instant::now() < until, "no figure: {json}");
        std::thread::sleep(Duration::from_millis(100));
    };
    let us = |name: &str| json["resources"].as_array().unwrap().iter().find(|x| x["name"] == name).unwrap()["script_us_per_s"].as_u64().unwrap();
    // 10 ms every 50 ms is about 200 ms a second; give a slow machine room.
    assert!(us("busy") > 50_000, "{json}");
    assert!(us("idle") < us("busy") / 10, "{json}");
    let text = r.console("resources");
    assert!(text.lines().any(|l| l.contains("busy") && l.contains("ms/s")), "{text}");
}

/// Player 0's data is the server's own: every game gets it, a game that
/// joins later too, and it can't be made private.
#[test]
fn the_servers_own_data_reaches_every_game() {
    /// A folder this test made, new, and so may remove.
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-gdata-{}-{nanos}", std::process::id()));
        // `create_dir` fails on a folder that is there: that one isn't ours.
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    let root = own.0.clone();
    let dir = root.join("world");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(dir.join("server.luau"), r#"
        print("set", player_data.set(0, "weather", "rain"))
        print("private", pcall(player_data.private, 0, "weather"))
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let _r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    assert_eq!(player_data_in(&wait(&a, 400)).0, [(0, "weather".into(), json!("rain"))]);
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    assert_eq!(player_data_in(&wait(&b, 400)).0, [(0, "weather".into(), json!("rain"))], "a later game gets it too");
    let said = lines.lock().unwrap().join("\n");
    assert!(said.contains("set true") && said.contains("private false"), "{said}");
    drop((a, b, own));
}

/// A line said in the chat reaches FiveM's server scripts as `chatMessage`
/// (source, author, text), cleaned as the chat shows it; /me does not.
#[test]
fn fivem_server_scripts_hear_the_chat() {
    /// A folder this test made, new, and so may remove.
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-fxchat-{}-{nanos}", std::process::id()));
        // `create_dir` fails on a folder that is there: that one isn't ours.
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    let chat = own.0.join("chat");
    std::fs::create_dir(&chat).unwrap();
    for f in ["resource.toml", "server.luau", "client.luau"] {
        std::fs::copy(shipped().join("chat").join(f), chat.join(f)).unwrap();
    }
    let toml = std::fs::read_to_string(chat.join("resource.toml")).unwrap();
    let toml: String = toml.lines().filter(|l| !l.starts_with("ui_page") && !l.starts_with("files")).collect::<Vec<_>>().join("\n");
    std::fs::write(chat.join("resource.toml"), toml).unwrap();
    let fx = own.0.join("fxchat");
    std::fs::create_dir(&fx).unwrap();
    std::fs::write(fx.join("fxmanifest.lua"), "fx_version 'cerulean'\ngame 'gta5'\nserver_script 'server.lua'").unwrap();
    std::fs::write(fx.join("server.lua"), r#"
        AddEventHandler('chatMessage', function(src, author, text)
            print(('heard %s %s [%s] %s'):format(tostring(src == source), author, text, type(src)))
        end)
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let _r = Resources::start(&server, own.0.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let a = Client::connect(&server.addr.to_string(), "alice", Identity::generate().unwrap()).unwrap();
    wait(&a, 400);
    a.emit("chat:message", vec![json!("  hello\u{7} all  ")]);
    a.command("me waves");
    let until = Instant::now() + Duration::from_secs(5);
    let said = loop {
        let all = lines.lock().unwrap().join("\n");
        if all.contains("heard") || Instant::now() > until {
            break all;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    std::thread::sleep(Duration::from_millis(300));
    let said = said + &lines.lock().unwrap().join("\n");
    assert!(said.contains("heard true alice [hello all] number"), "{said}");
    assert!(!said.contains("waves]"), "/me is not chatMessage: {said}");
    drop((a, own));
}

/// A shared car that comes and goes is `object_created` and
/// `object_removed` for sixm's scripts, and entityCreated / entityRemoved
/// for FiveM's, once a handler listens.
#[test]
fn a_car_coming_and_going_is_heard() {
    /// A folder this test made, new, and so may remove.
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-spawns-{}-{nanos}", std::process::id()));
        // `create_dir` fails on a folder that is there: that one isn't ours.
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    let root = own.0.clone();
    for d in ["objs", "fxobjs"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    std::fs::write(root.join("objs/resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(root.join("objs/server.luau"), r#"
        print("objs listening")
        on("object_created", function(o) print(`created {o.id} {o.kind} {o.model} {o.owner}`) end)
        on("object_removed", function(id, kind) print(`removed {id} {kind}`) end)
    "#).unwrap();
    std::fs::write(root.join("fxobjs/fxmanifest.lua"), "fx_version 'cerulean'\ngame 'gta5'\nserver_script 'server.lua'").unwrap();
    std::fs::write(root.join("fxobjs/server.lua"), r#"
        print('fx listening')
        AddEventHandler('entityCreated', function(e)
            print('fx created ' .. NetworkGetNetworkIdFromEntity(e) .. ' ' .. GetEntityType(e))
        end)
        AddEventHandler('entityRemoved', function(e) print('fx removed ' .. (e - 0x40000000)) end)
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let _r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    a.send_state(PlayerState { seq: 1, pos: [1., 0., 0.], ..Default::default() });
    let said = |what: &str, secs| {
        let until = Instant::now() + Duration::from_secs(secs);
        loop {
            let all = lines.lock().unwrap().join("\n");
            if all.contains(what) || Instant::now() > until {
                return all;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    // Both scripts are in before the first car: each hears what the looks find.
    for script in ["objs listening", "fx listening"] {
        assert!(said(script, 20).contains(script), "{script}");
    }
    // The first look only learns what is there, and it comes some time after
    // the scripts load: a car made before it is never "created". Until one
    // is heard, each car is made after the last went unheard for 3 s.
    let mut cars = std::collections::BTreeSet::new();
    let end = Instant::now() + Duration::from_secs(30);
    let car = loop {
        assert!(Instant::now() < end, "no car heard: {}", lines.lock().unwrap().join("\n"));
        a.spawn_object(larp_net::ObjectKind::Vehicle, 0x3d45, [1., 0., 0.], 0.);
        let until = Instant::now() + Duration::from_secs(20);
        let car = loop {
            if let Some(id) = a.view().objects.keys().copied().find(|id| !cars.contains(id)) {
                break id;
            }
            assert!(Instant::now() < until, "no car");
            std::thread::sleep(Duration::from_millis(20));
        };
        cars.insert(car);
        if said(&format!("fx created {car} 2"), 3).contains(&format!("fx created {car} 2")) {
            break car;
        }
    };
    let all = said(&format!("created {car} vehicle"), 20);
    assert!(all.contains(&format!("created {car} vehicle 0000000000003d45")), "{all}");
    assert!(all.contains(&format!("fx created {car} 2")), "{all}");
    assert!(server.handle().remove_object(car));
    let all = said(&format!("fx removed {car}"), 20);
    assert!(all.contains(&format!("removed {car} vehicle")), "{all}");
    assert!(all.contains(&format!("fx removed {car}")), "{all}");
    assert_eq!(all.matches(&format!("fx created {car} ")).count(), 1, "{all}");
}

/// A player getting into a shared car, taking the wheel and getting out is
/// `player_car` for sixm's scripts and baseevents' car events for FiveM's.
#[test]
fn getting_in_and_out_of_a_car_is_heard() {
    /// A folder this test made, new, and so may remove.
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-seats-{}-{nanos}", std::process::id()));
        // `create_dir` fails on a folder that is there: that one isn't ours.
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    let root = own.0.clone();
    for d in ["cars", "fxcars"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    std::fs::write(root.join("cars/resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(root.join("cars/server.luau"), r#"
        on("player_car", function(p, now, before)
            local function s(x) return if x then `{x.object}/{tostring(x.driver)}` else "none" end
            if now then assert(now.seat ~= nil and p.car.seat == now.seat) end
            print(`car {p.name} {s(now)} was {s(before)} {tostring(p.car and p.car.object)}`)
        end)
    "#).unwrap();
    std::fs::write(root.join("fxcars/fxmanifest.lua"), "fx_version 'cerulean'\ngame 'gta5'\nserver_script 'server.lua'").unwrap();
    std::fs::write(root.join("fxcars/server.lua"), r#"
        AddEventHandler('baseevents:enteredVehicle', function(veh, seat, name, net)
            if GetPedInVehicleSeat(veh, 0) == GetPlayerPed(source) and not IsVehicleSeatFree(veh, 0) then
                print('passenger in seat zero')
            end
            print('entered ' .. GetPlayerName(source) .. ' ' .. net .. ' ' .. seat .. ' ' .. tostring(veh == 0x40000000 + net))
        end)
        AddEventHandler('baseevents:leftVehicle', function(veh, seat, _, net)
            print('left ' .. GetPlayerName(source) .. ' ' .. (veh - 0x40000000) .. ' ' .. seat)
        end)
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let _r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    wait(&a, 400);
    a.send_state(PlayerState { seq: 1, pos: [1., 0., 0.], ..Default::default() });
    a.spawn_object(larp_net::ObjectKind::Vehicle, 0x3d45, [1., 0., 0.], 0.);
    let until = Instant::now() + Duration::from_secs(5);
    let car = loop {
        if let Some(id) = a.view().objects.keys().next().copied() {
            break id;
        }
        assert!(Instant::now() < until, "no car");
        std::thread::sleep(Duration::from_millis(20));
    };
    let said = |what: &str| {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let all = lines.lock().unwrap().join("\n");
            if all.contains(what) || Instant::now() > until {
                return all;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let seated = |seq, seat: i8, flags| PlayerState { seq, seat, seat_parent: car, vehicle: 0x3d45, pos: [1., 0., 0.], flags, ..Default::default() };
    a.send_state(seated(2, 0, larp_net::flags::IN_VEHICLE));
    let all = said(&format!("entered alice {car} 0 true"));
    assert!(all.contains(&format!("car alice {car}/false was none {car}")), "{all}");
    assert!(all.contains(&format!("entered alice {car} 0 true")), "{all}");
    assert!(all.contains("passenger in seat zero"), "{all}");
    a.send_state(seated(3, -1, larp_net::flags::IN_VEHICLE | larp_net::flags::DRIVER));
    let all = said(&format!("car alice {car}/true was {car}/false"));
    assert!(all.contains(&format!("car alice {car}/true was {car}/false")), "{all}");
    a.send_state(PlayerState { seq: 4, pos: [3., 0., 0.], ..Default::default() });
    let all = said(&format!("left alice {car} -1"));
    assert!(all.contains(&format!("car alice none was {car}/true false")), "{all}");
    assert!(all.contains(&format!("left alice {car} -1")), "{all}");
    assert_eq!(all.matches("entered alice").count(), 1, "taking the wheel is no second entry: {all}");
    a.send_state(seated(5, 2, larp_net::flags::IN_VEHICLE));
    let entered = format!("entered alice {car} 2 true");
    assert!(said(&entered).contains(&entered));
    a.send_state(PlayerState {
        seq: 6,
        pos: [3., 0., 0.],
        ..Default::default()
    });
    let left = format!("left alice {car} 2");
    assert!(said(&left).contains(&left));
    drop((a, own));
}

#[test]
fn a_private_player_data_key_reaches_only_its_owner() {
    let root = std::env::temp_dir().join(format!("sixm-pdata-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("jobs");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(dir.join("server.luau"), r#"
        register_command("pd", function(_, a)
            local id = tonumber(a[2])
            if a[1] == "set" then print("set", player_data.set(id, a[3], tonumber(a[4]) or a[4]))
            elseif a[1] == "secret" then
                -- Written first, marked after, in one call: still nobody else's.
                player_data.set(id, a[3], tonumber(a[4]))
                print("private", player_data.private(id, a[3]))
            elseif a[1] == "public" then print("public", player_data.private(id, a[3], false))
            elseif a[1] == "private" then print("private", player_data.private(id, a[3], true))
            elseif a[1] == "get" then print("get", player_data.get(id, a[3]), player_data.is_private(id, a[3]))
            end
        end, {restricted = true})
        print("forged", pcall(net.emit, -1, "sixm:pdata", "set", 1, "salary", 1))
        print("bad key", pcall(player_data.set, 1, "", 1))
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    let ia = joined(&a) as u64;
    joined(&b);
    {
        let said = lines.lock().unwrap().join("\n");
        assert!(said.contains("forged false") && said.contains("player_data.set: a key"), "{said}");
    }

    r.console(&format!("pd secret {ia} salary 4200"));
    r.console(&format!("pd set {ia} job taxi"));
    let (on_a, on_b) = (player_data_in(&wait(&a, 400)).0, player_data_in(&wait(&b, 10)).0);
    assert!(on_a.contains(&(ia, "salary".into(), json!(4200))) && on_a.contains(&(ia, "job".into(), json!("taxi"))), "{on_a:?}");
    assert_eq!(on_b, [(ia, "job".into(), json!("taxi"))], "bob gets the public key only");

    // A late joiner's first snapshot has the public key only.
    let c = Client::connect(&addr, "carol", Identity::generate().unwrap()).unwrap();
    let on_c = player_data_in(&wait(&c, 500)).0;
    assert_eq!(on_c, [(ia, "job".into(), json!("taxi"))]);

    // Public again: the value as it is goes to the others; private again: they are told to drop it.
    r.console(&format!("pd public {ia} salary"));
    for cl in [&b, &c] {
        assert_eq!(player_data_in(&wait(cl, 300)).0, [(ia, "salary".into(), json!(4200))]);
    }
    r.console(&format!("pd private {ia} salary"));
    for cl in [&b, &c] {
        assert_eq!(player_data_in(&wait(cl, 300)).0, [(ia, "salary".into(), Json::Null)]);
    }
    // Later writes stay private; the server reads them as before.
    a.events();
    r.console(&format!("pd set {ia} salary 5000"));
    r.console(&format!("pd get {ia} salary"));
    assert_eq!(player_data_in(&wait(&a, 300)).0, [(ia, "salary".into(), json!(5000))]);
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("get 5000 true")));
    let d = Client::connect(&addr, "dave", Identity::generate().unwrap()).unwrap();
    let mut others = wait(&d, 500);
    others.extend(wait(&b, 10));
    others.extend(wait(&c, 10));
    let (sets, _) = player_data_in(&others);
    assert!(!sets.iter().any(|s| s.2 == json!(5000)), "{sets:?}");
    assert!(sets.contains(&(ia, "job".into(), json!("taxi"))), "dave's snapshot: {sets:?}");

    // Alice leaves: everyone forgets her data, and the server keeps none.
    a.close();
    let (_, gone) = player_data_in(&wait(&b, 800));
    assert_eq!(gone, [ia]);
    r.console(&format!("pd get {ia} salary"));
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("get nil false")));
    r.console(&format!("pd set {ia} salary 1"));
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("set false no such player")));

    b.close();
    c.close();
    d.close();
    drop(r);
    let _ = std::fs::remove_dir_all(root);
}

struct OwnedTempDir(std::path::PathBuf);
impl OwnedTempDir {
    fn new(prefix: &str) -> Self {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let (base, pid) = (std::env::temp_dir(), std::process::id());
        let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        for _ in 0..64 {
            let path = base.join(format!("{prefix}-{pid}-{ns}-{}", SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
            match std::fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create_dir {}: {e}", path.display()),
            }
        }
        panic!("unique temp dir {prefix}");
    }
    fn path(&self) -> &std::path::Path { &self.0 }
}
impl Drop for OwnedTempDir {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
}

#[test]
fn server_props_replicate_to_all_late_join_zone_switch_restart_stop_and_skip_legacy_clients() {
    let root = OwnedTempDir::new("sixm-srv-props");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let res_a = root.path().join("roadblocks");
    let res_b = root.path().join("other");
    std::fs::create_dir(&res_a).unwrap();
    std::fs::create_dir(&res_b).unwrap();
    std::fs::write(res_a.join("resource.toml"), r#"server_scripts = ["server.luau"]"#).unwrap();
    std::fs::write(
        res_a.join("server.luau"),
        r#"
            local g = prop.place({model = "0x29d36e3922988b3d", x = 10, y = 20, z = 30, heading = 90})
            local z7 = prop.place({model = "0x29d36e3922988b3d", x = 1, y = 2, z = 3, zone = 7})
            print("boot_ids", g, z7)
            -- Invalid model and spoofed wire event must both be refused.
            local ok_bad = pcall(prop.place, {model = "unknown_model", x = 0, y = 0, z = 0})
            local ok_both = pcall(prop.place, {model = "0x29d36e3922988b3d", x = 0, y = 0, z = 0, rz = 10, heading = 20})
            local ok_spoof = pcall(net.emit, -1, "sixm:props1", {op = "del", ids = {g}})
            local ok_nil_remove = pcall(prop.remove, nil)
            print("checks", ok_bad, ok_both, ok_spoof, ok_nil_remove)
            local live_id = nil
            register_command("place_live", function()
                live_id = prop.place({model = "0x1111111111111111", x = 5, y = 6, z = 7, solid = false})
                print("live_placed", live_id)
            end, {restricted = true})
            register_command("remove_live", function()
                print("live_removed", prop.remove(live_id))
            end, {restricted = true})
            register_command("clear_props", function()
                print("cleared", prop.clear(), prop.clear())
            end, {restricted = true})
        "#,
    )
    .unwrap();
    std::fs::write(res_b.join("resource.toml"), r#"server_scripts = ["server.luau"]"#).unwrap();
    std::fs::write(
        res_b.join("server.luau"),
        r#"
            register_command("steal_prop", function(_, args)
                local ok, err = pcall(prop.remove, tonumber(args[1]))
                print("steal", ok, tostring(err))
            end, {restricted = true})
        "#,
    )
    .unwrap();

    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = lines.clone();
    let host = Resources::start(&server, root.path().to_path_buf(), Admins::default(), move |line| {
        sink.lock().unwrap().push(line);
    });
    assert!(host.console("resources").contains("roadblocks"));
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("checks false false false false")));

    let addr = server.addr.to_string();
    let prop_msgs = |evs: &[Event]| -> Vec<Json> {
        evs.iter()
            .filter_map(|e| match e {
                Event::Script { name, args } if name == "sixm:props1" => args.first().cloned(),
                _ => None,
            })
            .collect()
    };

    let wait_prop = |cli: &Client, pred: fn(&Json) -> bool| -> Vec<Json> {
        let mut out = Vec::new();
        let until = Instant::now() + Duration::from_secs(4);
        while Instant::now() < until {
            out.extend(prop_msgs(&wait(cli, 50)));
            if out.iter().any(pred) {
                break;
            }
        }
        out
    };

    // Modern PC game joins in zone 0: receives late-join snapshot with ONLY the global prop (not zone 7).
    let alice = Client::connect_game(&addr, "alice", Identity::generate().unwrap(), None, Some(larp_net::BUILD), false, root.path().join("cache-alice")).unwrap();
    // Non-game client (e.g. PS5 bridge via connect_build) and bot without SCRIPT_PROPS receive zero sixm:props1 messages.
    let bridge = Client::connect(&addr, "bridge", Identity::generate().unwrap()).unwrap();
    let legacy = Client::connect_bot(&addr, "legacy", Identity::generate().unwrap()).unwrap();

    let snap = wait_prop(&alice, |m| m["op"] == "snap" && m["done"] == true);
    let first = snap.iter().find(|m| m["op"] == "snap").expect("initial snapshot");
    assert_eq!(first["reset"], true);
    let items = first["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "zone 7 prop must stay out of zone 0: {items:?}");
    let global_id = items[0]["id"].as_u64().unwrap();
    assert_eq!(items[0]["m"], "0x29d36e3922988b3d");
    assert_eq!(items[0]["rot"], json!([0.0, 0.0, 90.0]));
    assert_eq!(items[0]["s"], true);
    assert!(prop_msgs(&wait(&bridge, 200)).is_empty(), "non-game peer without SCRIPT_PROPS gets nothing");
    assert!(prop_msgs(&wait(&legacy, 200)).is_empty(), "peer without SCRIPT_PROPS gets nothing");

    // Another resource cannot remove roadblocks' prop.
    host.console(&format!("steal_prop {global_id}"));
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("another resource owns this prop")), "{:?}", lines.lock().unwrap());

    // Move alice to zone 7: receives fresh snapshot with BOTH the global and zone 7 props.
    let alice_id = alice.view().id.unwrap();
    assert!(server.handle().set_zone(alice_id, 7));
    let z7_msgs = wait_prop(&alice, |m| m["op"] == "snap" && m["items"].as_array().is_some_and(|a| a.len() == 2));
    assert!(z7_msgs.iter().any(|m| m["op"] == "snap" && m["items"].as_array().unwrap().len() == 2), "{z7_msgs:?}");

    // Move back to zone 0: zone 7 prop disappears cleanly.
    assert!(server.handle().set_zone(alice_id, 0));
    let z0_msgs = wait_prop(&alice, |m| m["op"] == "snap" && m["items"].as_array().is_some_and(|a| a.len() == 1));
    assert!(z0_msgs.iter().any(|m| m["op"] == "snap" && m["items"].as_array().unwrap().len() == 1), "{z0_msgs:?}");

    // Live place & remove send incremental set and del deltas.
    host.console("place_live");
    let set_msgs = wait_prop(&alice, |m| m["op"] == "set");
    let live_item = &set_msgs.iter().find(|m| m["op"] == "set").unwrap()["items"][0];
    let live_id = live_item["id"].as_u64().unwrap();
    assert_eq!(live_item["m"], "0x1111111111111111");
    assert_eq!(live_item["s"], false);

    host.console("remove_live");
    let mut del_msgs = Vec::new();
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until {
        del_msgs.extend(prop_msgs(&wait(&alice, 50)));
        if del_msgs.iter().any(|m| m["op"] == "del" && m["ids"] == json!([live_id])) {
            break;
        }
    }
    assert!(del_msgs.iter().any(|m| m["op"] == "del" && m["ids"] == json!([live_id])), "{del_msgs:?}");

    // Restart removes old global_id and sends a brand-new id without collision.
    assert!(host.console("restart roadblocks").contains("restarted"));
    let mut restart_msgs = Vec::new();
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until {
        restart_msgs.extend(prop_msgs(&wait(&alice, 50)));
        if restart_msgs.iter().any(|m| m["op"] == "del" && m["ids"].as_array().is_some_and(|a| a.contains(&json!(global_id))))
            && restart_msgs.iter().any(|m| m["op"] == "set" && m["items"].as_array().is_some_and(|a| a.len() == 1))
        {
            break;
        }
    }
    let new_global_id = restart_msgs.iter().find(|m| m["op"] == "set").unwrap()["items"][0]["id"].as_u64().unwrap();
    assert_ne!(new_global_id, global_id);

    // prop.clear() removes all remaining props of this resource (returning true then false) and sends del.
    host.console("clear_props");
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("cleared true false")), "{:?}", lines.lock().unwrap());
    let mut clear_msgs = Vec::new();
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until {
        clear_msgs.extend(prop_msgs(&wait(&alice, 50)));
        if clear_msgs.iter().any(|m| m["op"] == "del" && m["ids"].as_array().is_some_and(|a| a.contains(&json!(new_global_id)))) {
            break;
        }
    }
    assert!(clear_msgs.iter().any(|m| m["op"] == "del" && m["ids"].as_array().unwrap().contains(&json!(new_global_id))));

    // Restart puts the boot props back, then stopping the resource deletes them automatically.
    assert!(host.console("restart roadblocks").contains("restarted"));
    let restart2_msgs = wait_prop(&alice, |m| m["op"] == "set" && m["items"].as_array().is_some_and(|a| a.len() == 1));
    let stop_target_id = restart2_msgs.iter().find(|m| m["op"] == "set").unwrap()["items"][0]["id"].as_u64().unwrap();

    // Stopping the resource deletes the remaining prop.
    assert!(host.console("stop roadblocks").contains("stopped"));
    let mut stop_msgs = Vec::new();
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until {
        stop_msgs.extend(prop_msgs(&wait(&alice, 50)));
        if stop_msgs.iter().any(|m| m["op"] == "del" && m["ids"].as_array().is_some_and(|a| a.contains(&json!(stop_target_id)))) {
            break;
        }
    }
    assert!(stop_msgs.iter().any(|m| m["op"] == "del" && m["ids"].as_array().unwrap().contains(&json!(stop_target_id))));
    assert!(prop_msgs(&wait(&bridge, 150)).is_empty(), "non-game peer never receives any sixm:props1");
    assert!(prop_msgs(&wait(&legacy, 150)).is_empty(), "legacy peer never receives any sixm:props1");

    alice.close();
    bridge.close();
    legacy.close();
    drop(host);
}

#[test]
fn server_props_resolve_named_own_models_from_resource() {
    let root = OwnedTempDir::new("sixm-srv-named-props");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let res = root.path().join("cones_named_test");
    std::fs::create_dir(&res).unwrap();
    std::fs::create_dir(res.join("models")).unwrap();
    std::fs::write(
        res.join("models/cone.model.json"),
        r#"{"version":1,"name":"road_cone","parts":[{"corners":[[0,0,0,0,0,1],[0.5,0,0,0,0,1],[0,0.5,0.8,0,0,1]],"faces":[[0,1,2]]}]}"#,
    )
    .unwrap();
    std::fs::write(
        res.join("resource.toml"),
        "server_scripts = [\"server.luau\"]\nmodels = [\"models/cone.model.json\"]\n",
    )
    .unwrap();
    std::fs::write(
        res.join("server.luau"),
        r#"
            local id = prop.place({model = "road_cone", x = 10, y = 20, z = 30})
            local ok_bad = pcall(prop.place, {model = "no_such_cone", x = 0, y = 0, z = 0})
            print("named_placed", id, ok_bad)
        "#,
    )
    .unwrap();

    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = lines.clone();
    let host = Resources::start(&server, root.path().to_path_buf(), Admins::default(), move |line| {
        sink.lock().unwrap().push(line);
    });
    assert!(host.console("resources").contains("cones_named_test"));
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("named_placed") && l.contains("false")));

    let given = super::names::given("cones_named_test");
    assert_eq!(given.len(), 1);
    let expected_hash = format!("0x{:016x}", given[0].1);

    let alice = Client::connect_game_with_model_keys(
        &server.addr.to_string(),
        "alice",
        Identity::generate().unwrap(),
        None,
        Some(larp_net::BUILD),
        false,
        root.path().join("cache-alice"),
        true,
    )
    .unwrap();
    let bob_unkeyed = Client::connect_game(
        &server.addr.to_string(),
        "bob",
        Identity::generate().unwrap(),
        None,
        Some(larp_net::BUILD),
        false,
        root.path().join("cache-bob"),
    )
    .unwrap();
    let mut found = None;
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until {
        for e in wait(&alice, 50) {
            if let Event::Script { name, args } = e
                && name == "sixm:props1"
                && let Some(msg) = args.first()
                && msg["op"] == "snap"
            {
                found = Some(msg.clone());
                break;
            }
        }
        if found.is_some() {
            break;
        }
    }
    let snap = found.expect("named model snapshot");
    assert_eq!(snap["items"][0]["m"], expected_hash, "named model resolved to dedicated key");
    assert_eq!(snap["items"][0]["s"], true, "solid defaults true so #668 collision applies");
    // A game without KEYED_MODELS finishes joining and receives no named-model props.
    let mut bob_events = Vec::new();
    let bob_until = Instant::now() + Duration::from_secs(4);
    while bob_unkeyed.view().id.is_none() && Instant::now() < bob_until {
        bob_events.extend(wait(&bob_unkeyed, 50));
    }
    assert!(bob_unkeyed.view().id.is_some(), "bob_unkeyed must finish joining");
    bob_events.extend(wait(&bob_unkeyed, 200));
    assert!(
        !bob_events.iter().any(|e| matches!(e, Event::Script { name, .. } if name == "sixm:props1")),
        "game without KEYED_MODELS must not receive named-model props: {bob_events:?}"
    );

    host.console("stop cones_named_test");
    alice.close();
    bob_unkeyed.close();
    drop(host);
}

#[test]
fn a_round_starts_after_the_resource_served_last() {
    let running: BTreeMap<String, ()> = ["a", "b", "c"].map(|n| (n.to_owned(), ())).into();
    let names = |after: Option<&str>| {
        round(&running, after)
            .map(|(n, _)| n.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(None), ["a", "b", "c"]);
    // `a` used up the time: `b` and `c` go first next tick.
    assert_eq!(names(Some("a")), ["b", "c", "a"]);
    assert_eq!(names(Some("c")), ["a", "b", "c"]);
    // The last one served has stopped since: the round goes on after its name.
    assert_eq!(names(Some("bb")), ["c", "a", "b"]);
    assert_eq!(round(&BTreeMap::<String, ()>::new(), Some("a")).count(), 0);
}

/// Which way a player faces and how fast they move, by their last state,
/// reach server scripts: `player(id).heading` and `.velocity`, and FiveM's
/// GetEntityHeading, GetEntityVelocity and GetEntitySpeed on their ped.
#[test]
fn server_scripts_read_heading_and_velocity() {
    /// A folder this test made, new, and so may remove.
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-motion-{}-{nanos}", std::process::id()));
        // `create_dir` fails on a folder that is there: that one isn't ours.
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    let fx = own.0.join("fxmotion");
    std::fs::create_dir(&fx).unwrap();
    std::fs::write(fx.join("fxmanifest.lua"), "fx_version 'cerulean'\ngame 'gta5'\nserver_script 'server.lua'").unwrap();
    std::fs::write(fx.join("server.lua"), r#"
        RegisterCommand('motion', function(_, args)
            local id = tonumber(args[1])
            local ped = GetPlayerPed(id)
            local v = GetEntityVelocity(ped)
            print(('motion %s %s %s %s'):format(tostring(GetEntityHeading(ped)), tostring(v.x), tostring(GetEntitySpeed(ped)),
                tostring(GetEntityHeading(GetPlayerPed(999)))))
            print(('online %s %s'):format(tostring(GetPlayerTimeOnline(id) >= 1), tostring(GetPlayerTimeOnline(999))))
        end, true)
    "#).unwrap();
    let own_dir = own.0.join("motion");
    std::fs::create_dir(&own_dir).unwrap();
    std::fs::write(own_dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(own_dir.join("server.luau"), r#"
        register_command("sixmmotion", function(_, args)
            local p = player(tonumber(args[1]))
            print(`sixm {p.heading} {p.velocity.y} {p.online >= 1}`)
        end, { restricted = true })
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, own.0.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let a = Client::connect(&server.addr.to_string(), "alice", Identity::generate().unwrap()).unwrap();
    until("alice joined", || a.view().id.is_some());
    let id = a.view().id.unwrap();
    a.send_state(PlayerState { seq: 1, pos: [1., 0., 0.], heading: 450.0, velocity: [3., 4., 0.], ..Default::default() });
    until("alice's motion", || server.handle().motion(id).is_some());
    // Past a whole second since alice came in, for `online`.
    std::thread::sleep(Duration::from_millis(1100));
    r.console(&format!("motion {id}"));
    r.console(&format!("sixmmotion {id}"));
    until("both commands answered", || {
        let said = lines.lock().unwrap().join("\n");
        said.contains("online ") && said.contains("sixm ")
    });
    let said = lines.lock().unwrap().join("\n");
    assert!(said.contains("motion 90 3 5 0"), "{said}");
    assert!(said.contains("sixm 90 4 true"), "{said}");
    assert!(said.contains("online true 0"), "{said}");
    drop((a, r, own));
}

/// FiveM's server scripts see shared cars as entities: found from their
/// network ID, the one a player sits in, its owner and place, all of them,
/// and deleted.
#[test]
fn fivem_server_scripts_see_shared_cars() {
    /// A folder this test made, new, and so may remove.
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-fxcars-{}-{nanos}", std::process::id()));
        // `create_dir` fails on a folder that is there: that one isn't ours.
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    let dir = own.0.join("fxcars");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("fxmanifest.lua"), "fx_version 'cerulean'\ngame 'gta5'\nserver_script 'server.lua'").unwrap();
    std::fs::write(dir.join("server.lua"), r#"
        RegisterCommand('cars', function(_, args)
            local id = tonumber(args[1])
            local ped = GetPlayerPed(id)
            local veh = GetVehiclePedIsIn(ped, false)
            local net = NetworkGetNetworkIdFromEntity(veh)
            local at = GetEntityCoords(veh)
            print(('cars %d %s %s %s %s %s %s %s %s'):format(#GetAllVehicles(), tostring(veh ~= 0), tostring(NetworkGetEntityFromNetworkId(net) == veh),
                tostring(DoesEntityExist(veh)), tostring(GetEntityType(veh)), tostring(NetworkGetEntityOwner(veh) == id),
                tostring(GetPedInVehicleSeat(veh, -1) == ped), tostring(at.x), tostring(#GetAllPeds())))
            if args[2] == 'delete' then DeleteEntity(veh) end
        end, true)
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, own.0.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    let ia = joined(&a);
    a.send_state(PlayerState { seq: 1, pos: [1., 0., 0.], ..Default::default() });
    a.spawn_object(larp_net::ObjectKind::Vehicle, 0x3d45, [7., 0., 0.], 0.);
    let until = Instant::now() + Duration::from_secs(5);
    let car = loop {
        if let Some(id) = a.view().objects.keys().next().copied() {
            break id;
        }
        assert!(Instant::now() < until, "no car");
        std::thread::sleep(Duration::from_millis(20));
    };
    let flags = larp_net::flags::IN_VEHICLE | larp_net::flags::DRIVER;
    a.send_state(PlayerState { seq: 2, seat: -1, seat_parent: car, vehicle: 0x3d45, pos: [7., 0., 0.], flags, ..Default::default() });
    let until = Instant::now() + Duration::from_secs(5);
    while server.handle().seat(ia).flatten().is_none() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    r.console(&format!("cars {ia} delete"));
    std::thread::sleep(Duration::from_millis(200));
    let said = lines.lock().unwrap().join("\n");
    assert!(said.contains("cars 1 true true true 2 true true 7 1"), "{said}");
    assert!(server.handle().object(car).is_none(), "deleted");
    // Their last report still has them in it: a car that is gone is none.
    r.console(&format!("cars {ia}"));
    std::thread::sleep(Duration::from_millis(200));
    let said = lines.lock().unwrap().join("\n");
    assert!(said.contains("cars 0 false"), "{said}");
    drop((a, r, own));
}

/// A car handed to another player's game keeps its first owner: FiveM's
/// `NetworkGetFirstEntityOwner` still names the player who made it, while
/// `NetworkGetEntityOwner` follows the handoff.
#[test]
fn a_cars_first_owner_stays_after_a_handoff() {
    let own = std::env::temp_dir().join(format!("sixm-fxowner-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&own);
    let dir = own.join("fxowner");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("fxmanifest.lua"), "fx_version 'cerulean'\ngame 'gta5'\nserver_script 'server.lua'").unwrap();
    std::fs::write(dir.join("server.lua"), r#"
        RegisterCommand('owners', function(_, args)
            local veh = NetworkGetEntityFromNetworkId(tonumber(args[1]))
            print(('owners %d %d'):format(NetworkGetEntityOwner(veh), NetworkGetFirstEntityOwner(veh)))
        end, true)
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, own.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    let (ia, ib) = (joined(&a), joined(&b));
    a.send_state(PlayerState { seq: 1, pos: [1., 0., 0.], ..Default::default() });
    b.send_state(PlayerState { seq: 1, pos: [5., 0., 0.], ..Default::default() });
    a.spawn_object(larp_net::ObjectKind::Vehicle, 0x3d45, [7., 0., 0.], 0.);
    let until = Instant::now() + Duration::from_secs(5);
    let car = loop {
        if let Some(id) = a.view().objects.keys().next().copied() {
            break id;
        }
        assert!(Instant::now() < until, "no car");
        std::thread::sleep(Duration::from_millis(20));
    };
    let said = |what: &str| {
        let n = lines.lock().unwrap().len();
        r.console(what);
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(line) = lines.lock().unwrap()[n..].iter().find(|l| l.contains("owners ")) {
                return line.clone();
            }
            assert!(Instant::now() < until, "no answer to {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    assert!(said(&format!("owners {car}")).contains(&format!("owners {ia} {ia}")));
    // Alice stays on foot; Bob sits at the wheel and takes the car.
    let flags = larp_net::flags::IN_VEHICLE | larp_net::flags::DRIVER;
    let until = Instant::now() + Duration::from_secs(8);
    let mut seq = 2;
    while server.handle().object(car).map(|o| o.owner) != Some(ib) {
        assert!(Instant::now() < until, "the car was never handed over");
        seq += 1;
        a.send_state(PlayerState { seq, pos: [1., 0., 0.], ..Default::default() });
        b.send_state(PlayerState { seq, seat: -1, seat_parent: car, vehicle: 0x3d45, pos: [7., 0., 0.], flags, ..Default::default() });
        if seq % 6 == 0 {
            b.take(car);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(server.handle().object(car).map(|o| o.first_owner), Some(ia));
    assert!(said(&format!("owners {car}")).contains(&format!("owners {ib} {ia}")), "the first owner is still alice");
    drop((a, b, r));
    let _ = std::fs::remove_dir_all(&own);
}

/// Resources decide who comes in: a native one with `player_connecting`
/// (refusing, or holding until `connecting.done`), and a FiveM one with
/// `playerConnecting` (CancelEvent and deferrals), together on one server.
#[test]
fn resources_decide_who_comes_in() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    /// A folder this test made, new, and so may remove.
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-connecting-{}-{nanos}", std::process::id()));
        // `create_dir` fails on a folder that is there: that one isn't ours.
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    let dir = own.0.clone();
    for d in ["gate", "fxgate"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(dir.join("gate/resource.toml"), r#"server_scripts = ["server.luau"]"#).unwrap();
    std::fs::write(
        dir.join("gate/server.luau"),
        r#"on("player_connecting", function(p)
            if p.name == "mallory" then return false, "not on the list" end
            if p.name == "bob" then
                connecting.hold(p)
                set_timeout(300, function() connecting.done(p) end)
            end
        end)"#,
    )
    .unwrap();
    std::fs::write(dir.join("fxgate/fxmanifest.lua"), "fx_version 'cerulean'\ngame 'gta5'\nserver_script 'server.lua'").unwrap();
    std::fs::write(
        dir.join("fxgate/server.lua"),
        r#"local seen = {}
        AddEventHandler('playerConnecting', function(name, setKickReason, deferrals)
            local src = source
            seen[name] = src
            print('connecting ' .. name .. ' ' .. #GetPlayerIdentifiers(src) .. ' ' .. tostring(GetPlayerName(src)) .. ' ' .. tostring(src > 65535))
            if name == 'eve' then setKickReason('eve is banned'); CancelEvent(); return end
            if name == 'carol' then
                deferrals.defer()
                Wait(200)
                deferrals.done('carol must wait for tomorrow')
            elseif name == 'dave' or name == 'frank' or name == 'gina' then
                deferrals.defer()
                Wait(if name == 'dave' then 200 else 50)
                deferrals.done()
            end
        end)
        -- A second handler: its deferral is its own, and the join waits for it.
        AddEventHandler('playerConnecting', function(name, _, deferrals)
            if name ~= 'frank' and name ~= 'gina' then return end
            deferrals.defer()
            Wait(400)
            if name == 'frank' then deferrals.done('frank failed the second check') else deferrals.done() end
        end)
        AddEventHandler('playerJoining', function(old)
            local name = GetPlayerName(source)
            print('joining ' .. name .. ' was ' .. tostring(tonumber(old) > 65535) .. ' same ' .. tostring(tonumber(old) == seen[name]))
        end)"#,
    )
    .unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let host = Resources::start(&server, dir.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let join = |name: &str| Client::connect(&addr, name, Identity::generate().unwrap()).unwrap();
    let outcome = |c: &Client| {
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            for e in c.events() {
                if let Event::Refused(why) = e {
                    return Err(why);
                }
            }
            if c.view().id.is_some() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err("no answer".into())
    };
    let alice = join("alice");
    assert_eq!(outcome(&alice), Ok(()));
    let mallory = join("mallory");
    assert_eq!(outcome(&mallory), Err("not on the list".into()));
    let bob = join("bob");
    std::thread::sleep(Duration::from_millis(100));
    assert!(bob.view().id.is_none(), "bob is held");
    assert_eq!(outcome(&bob), Ok(()));
    let eve = join("eve");
    assert_eq!(outcome(&eve), Err("eve is banned".into()));
    let carol = join("carol");
    assert_eq!(outcome(&carol), Err("carol must wait for tomorrow".into()));
    let dave = join("dave");
    assert_eq!(outcome(&dave), Ok(()));
    // One handler done doesn't end another's check.
    let frank = join("frank");
    assert_eq!(outcome(&frank), Err("frank failed the second check".into()));
    let gina = join("gina");
    std::thread::sleep(Duration::from_millis(250));
    assert!(gina.view().id.is_none(), "gina waits for the second handler");
    assert_eq!(outcome(&gina), Ok(()));
    assert_eq!(server.players().len(), 4);
    std::thread::sleep(Duration::from_millis(200));
    let said = lines.lock().unwrap().join("\n");
    assert!(said.contains("connecting alice 1 alice true"), "{said}");
    // Their `oldID` is the very `source` they had while joining, held or not.
    for name in ["alice", "dave", "gina"] {
        assert!(said.contains(&format!("joining {name} was true same true")), "{said}");
    }
    assert!(said.contains("[gate] refused \"mallory\" joining"), "{said}");
    drop((alice, mallory, bob, eve, carol, dave, frank, gina));
    drop((host, own));
}

/// Two resources keep everyone but staff out, a native one and a FiveM one.
/// Both can ask the admin list and `permissions.txt` about someone who is
/// still joining and has no player number yet.
#[test]
fn staff_come_in_through_a_door_that_asks_for_a_permission() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let addr = server.addr.to_string();
    let name = format!("sixm-doors-{}-{}", std::process::id(), server.addr.port());
    let root = std::env::temp_dir().join(name);
    let dir = root.join("resources");
    for d in ["door", "fxdoor"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    let write = |file: &str, text: &str| std::fs::write(dir.join(file), text).unwrap();
    write("door/resource.toml", r#"server_scripts = ["server.luau"]"#);
    write(
        "door/server.luau",
        r#"on("player_connecting", function(p)
            if connecting.is_admin(p) or connecting.allowed(p, "door.one") then return end
            return false, "not through the first door"
        end)"#,
    );
    write(
        "fxdoor/fxmanifest.lua",
        "fx_version 'cerulean'\ngame 'gta5'\nserver_script 'server.lua'",
    );
    write(
        "fxdoor/server.lua",
        r#"AddEventHandler('playerConnecting', function(name, setKickReason, deferrals)
            local src = source
            deferrals.defer()
            Wait(0)
            if IsPlayerAceAllowed(src, 'door.two') then return deferrals.done() end
            deferrals.done('not through the second door')
        end)"#,
    );
    let new = || Identity::generate().unwrap();
    let (staff, boss, friend) = (new(), new(), new());
    let admins = Admins::default();
    admins.write().unwrap().insert(boss.public_hex());
    let rules = format!(
        "add_ace group.staff door allow\nadd_principal identifier.{} group.staff\nadd_ace identifier.{} door.one allow",
        staff.public_hex(),
        friend.public_hex(),
    );
    let (host, _) = with_permissions(&server, dir, admins, &rules);
    let outcome = |name: &str, identity: Identity| {
        let c = Client::connect(&addr, name, identity).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            for e in c.events() {
                if let Event::Refused(why) = e {
                    return Err(why);
                }
            }
            if c.view().id.is_some() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err("no answer".into())
    };
    assert_eq!(outcome("staff", staff), Ok(()));
    assert_eq!(outcome("boss", boss), Ok(()), "an admin needs no rule");
    let refused = outcome("friend", friend);
    assert_eq!(refused, Err("not through the second door".into()));
    let refused = outcome("stranger", new());
    assert_eq!(refused, Err("not through the first door".into()));
    drop(host);
    let _ = std::fs::remove_dir_all(root);
}

/// The props in `events`: (prop, holder, model, tag) of each `set`, and the
/// prop of each `gone`.
fn props_in(events: &[Event]) -> (Vec<(u64, u64, String, u64)>, Vec<u64>) {
    let (mut sets, mut gone) = (Vec::new(), Vec::new());
    for e in events {
        if let Event::Script { name, args } = e
            && name == attached::EVENT
        {
            match args.first().and_then(Json::as_str) {
                Some("set") => sets.push((args[1].as_u64().unwrap(), args[2].as_u64().unwrap(), args[3].as_str().unwrap().to_owned(), args[4].as_u64().unwrap())),
                Some("gone") => gone.push(args[1].as_u64().unwrap()),
                other => panic!("unknown props message {other:?}"),
            }
        }
    }
    (sets, gone)
}

/// `props.attach` reaches every game that takes props, a late joiner's too,
/// never one that doesn't; `props.detach`, the holder leaving and the
/// resource stopping take them off.
#[test]
fn a_prop_on_a_player_reaches_every_game_that_shows_props() {
    /// A folder this test made, new, and so may remove.
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-props-{}-{nanos}", std::process::id()));
        // `create_dir` fails on a folder that is there: that one isn't ours.
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    let root = own.0.clone();
    let dir = root.join("mine");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(dir.join("server.luau"), r#"
        register_command("p", function(_, a)
            local id = tonumber(a[2])
            if a[1] == "on" then print("on", props.attach(id, "e50a171b5f9e0e4b", tonumber(a[3]) or a[3], {x = 0.1}, {z = 90}))
            elseif a[1] == "off" then print("off", props.detach(id))
            end
        end, {restricted = true})
        print("forged", pcall(net.emit, -1, "sixm:attach", "set", 1))
        print("bad bone", pcall(props.attach, 1, "1", "no bone"))
        print("bad model", pcall(props.attach, 1, "0", "head"))
        print("too far", pcall(props.attach, 1, "1", "head", {x = 0.6}))
        print("nobody", props.attach(999, "1", "head"))
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    // A game that shows no props (as one from before them): it never gets any.
    let old = Client::connect_bot(&addr, "old", Identity::generate().unwrap()).unwrap();
    let ia = joined(&a) as u64;
    joined(&b);
    joined(&old);
    // The older game is a large-pack one: it has the bits around ours, never ours.
    let bits = old.view().mod_bits;
    assert_ne!(bits & larp_net::world::LARGE_MODEL_PACKS, 0);
    assert_eq!(bits & larp_net::world::ATTACHED_PROPS, 0);
    assert_ne!(a.view().mod_bits & larp_net::world::ATTACHED_PROPS, 0);
    {
        let said = lines.lock().unwrap().join("\n");
        for line in ["forged false", "bad bone false", "bad model false", "too far false", "nobody nil no such player"] {
            assert!(said.contains(line), "{line}: {said}");
        }
    }
    let hand = "e50a171b5f9e0e4b".to_owned();
    r.console(&format!("p on {ia} right_hand"));
    r.console(&format!("p on {ia} 57005"));
    for c in [&a, &b] {
        assert_eq!(props_in(&wait(c, 400)).0, [(1, ia, hand.clone(), 22798), (2, ia, hand.clone(), 57005)]);
    }
    // A late joiner is told what is on.
    let c = Client::connect(&addr, "carol", Identity::generate().unwrap()).unwrap();
    assert_eq!(props_in(&wait(&c, 500)).0.len(), 2);
    r.console("p off 1");
    r.console("p off 1");
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("off true")));
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("off false")), "only once");
    for cl in [&a, &b, &c] {
        assert_eq!(props_in(&wait(cl, 300)).1, [1]);
    }
    // A restart takes off what the resource put on.
    assert!(r.console("restart mine").contains("restarted"));
    for cl in [&a, &b, &c] {
        assert_eq!(props_in(&wait(cl, 300)).1, [2]);
    }
    r.console(&format!("p on {ia} head"));
    for cl in [&b, &c] {
        assert_eq!(props_in(&wait(cl, 300)).0.len(), 1);
    }
    // The holder leaves: the others take it off.
    a.close();
    for cl in [&b, &c] {
        assert_eq!(props_in(&wait(cl, 800)).1, [3]);
    }
    assert_eq!(props_in(&wait(&old, 10)), (vec![], vec![]), "nothing to a game without props");
    b.close();
    c.close();
    old.close();
    drop(r);
    drop(own);
}

/// The kinds of the targets' event among `events`: `"target 1"`,
/// `"target_gone 1"`, `"reset"`.
fn targets_in(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Script { name, args } if name == super::targets::EVENT => match args.first().and_then(Json::as_str) {
                Some("target_reset") => Some("reset".to_owned()),
                Some(kind @ ("target" | "target_gone")) => Some(format!("{kind} {}", args[1])),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// `target.add` reaches the games it is for; a pick from a game near the
/// thing reaches the resource that added it as `target_selected`, with its
/// data, and no other resource; one from too far or on another thing
/// doesn't; a game that never said it takes them is told nothing; the
/// resource's restart takes its actions away.
#[test]
fn target_actions_reach_their_games_and_picks_their_resource() {
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-targets-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    let root = own.0.clone();
    let dir = root.join("shop");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(dir.join("server.luau"), r#"
        on("target_selected", function(p, id, what, data)
            print("picked", p, id, what.kind, what.npc or what.player or what.model or "-", what.x, data and data.item or "-")
        end)
        register_command("t", function(_, a)
            if a[1] == "npc" then
                local n = npc.create({ model = "0c612b03bf8bde40", x = 1, y = 2, z = 3 })
                local id, why = target.add({ kind = "npc", npc = n, label = "Buy", icon = "basket", data = { item = "water" } })
                print("added", id, why)
            elseif a[1] == "player" then
                print("added", target.add({ kind = "player", label = "Wave", distance = 1.5, can_see = { tonumber(a[2]) } }))
            elseif a[1] == "zone" then
                print("added", target.add({ kind = "zone", zone = { x = 50, y = 0, z = 0, radius = 2 }, label = "Sit", bucket = 7 }))
            elseif a[1] == "bad" then
                print("bad", pcall(target.add, { kind = "npc", label = "Buy" }))
                print("bad", pcall(target.add, { kind = "dog", label = "Pat" }))
                print("bad", target.add({ kind = "car", label = "" }))
            elseif a[1] == "remove" then
                print("removed", target.remove(tonumber(a[2])), target.remove(99))
            elseif a[1] == "see" then
                print("see", target.can_see(tonumber(a[2]), nil))
            elseif a[1] == "get" then
                local t = target.get(tonumber(a[2]))
                print("got", t.kind, t.label, t.icon, t.distance, t.resource)
            end
        end, {restricted = true})
    "#).unwrap();
    // Another resource: it never hears the shop's picks.
    let other = root.join("other");
    std::fs::create_dir(&other).unwrap();
    std::fs::write(other.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(other.join("server.luau"), r#"on("target_selected", function() print("other heard") end)"#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    // Carol's game is from before targets: it never says so.
    let c = Client::connect(&addr, "carol", Identity::generate().unwrap()).unwrap();
    let (ia, ib) = (joined(&a), joined(&b));
    joined(&c);
    a.emit(super::targets::READY, Vec::new());
    b.emit(super::targets::READY, Vec::new());
    wait(&a, 200);
    let said = |line: &str| lines.lock().unwrap().iter().any(|l| l.contains(line));
    let log = || lines.lock().unwrap().clone();
    r.console("t npc");
    assert!(said("added 1 nil"), "{:?}", log());
    let seen = wait(&a, 300);
    assert_eq!(targets_in(&seen), ["target 1"]);
    let told = seen.iter().find_map(|e| match e {
        Event::Script { name, args } if name == super::targets::EVENT && args[0] == "target" => Some(args.clone()),
        _ => None,
    });
    assert_eq!(told, Some(vec![json!("target"), json!(1), json!({"kind": "npc", "npc": 1, "label": "Buy", "icon": "basket", "distance": 2.0})]));
    assert_eq!(targets_in(&wait(&b, 10)), ["target 1"]);
    assert!(targets_in(&wait(&c, 10)).is_empty(), "a game that never said it takes them");
    // For Bob alone: Alice's game is not told.
    r.console(&format!("t player {ib}"));
    assert!(said("added 2 nil"), "{:?}", log());
    assert!(targets_in(&wait(&a, 300)).is_empty());
    assert_eq!(targets_in(&wait(&b, 10)), ["target 2"]);
    // Zone 7's only: nobody is there.
    r.console("t zone");
    assert!(said("added 3 nil"), "{:?}", log());
    assert!(targets_in(&wait(&a, 300)).is_empty() && targets_in(&wait(&b, 10)).is_empty());
    r.console("t bad");
    assert_eq!(lines.lock().unwrap().iter().filter(|l| l.contains("bad false")).count(), 2, "{:?}", log());
    assert!(said("bad nil a label is 1 to 60 bytes of words"), "{:?}", log());
    r.console("t get 1");
    assert!(said("got npc Buy basket 2 shop"), "{:?}", log());
    // Alice picks Buy on the clerk from where she stands: the shop hears it.
    a.send_state(PlayerState { seq: 1, pos: [1.5, 2.0, 3.0], ..PlayerState::default() });
    b.send_state(PlayerState { seq: 1, pos: [2.0, 2.0, 3.0], ..PlayerState::default() });
    wait(&a, 200);
    wait(&b, 10);
    a.emit(super::targets::SELECT, vec![json!(1), json!({"kind": "npc", "npc": 1, "x": 1, "y": 2, "z": 3})]);
    wait(&a, 200);
    assert!(said(&format!("picked {ia} 1 npc 1 1 water")), "{:?}", log());
    assert!(!said("other heard"), "only the resource that added it");
    // Bob waves at Alice; Alice can't pick Bob's action.
    b.emit(super::targets::SELECT, vec![json!(2), json!({"kind": "player", "player": ia})]);
    a.emit(super::targets::SELECT, vec![json!(2), json!({"kind": "player", "player": ib})]);
    wait(&a, 300);
    assert!(said(&format!("picked {ib} 2 player {ia}")), "{:?}", log());
    assert_eq!(lines.lock().unwrap().iter().filter(|l| l.contains("picked")).count(), 2, "{:?}", log());
    // From too far, on another person, or the other zone's: nothing.
    a.send_state(PlayerState { seq: 2, pos: [40.0, 2.0, 3.0], ..PlayerState::default() });
    wait(&a, 300);
    a.emit(super::targets::SELECT, vec![json!(1), json!({"kind": "npc", "npc": 1})]);
    a.emit(super::targets::SELECT, vec![json!(3), json!({"kind": "zone"})]);
    wait(&a, 300);
    assert_eq!(lines.lock().unwrap().iter().filter(|l| l.contains("picked")).count(), 2, "{:?}", log());
    // Taken away: the games told go without it.
    r.console("t remove 2");
    assert!(said("removed true false"), "{:?}", log());
    assert_eq!(targets_in(&wait(&b, 300)), ["target_gone 2"]);
    // The resource starts again: its actions go from every game.
    assert!(r.console("restart shop").contains("restarted"));
    assert_eq!(targets_in(&wait(&a, 300)), ["target_gone 1"]);
    assert_eq!(targets_in(&wait(&b, 10)), ["target_gone 1"]);
}

/// A game that connects again under the same identity before the server saw
/// the old connection go keeps its player id, and no `player_left` comes
/// between. Its new game starts with nothing, so it is told the server's
/// people and target actions again, not taken as already told.
#[test]
fn a_game_back_under_the_same_id_is_told_people_and_targets_again() {
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-rejoin-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    let root = own.0.clone();
    let dir = root.join("shop");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(dir.join("server.luau"), r#"
        on("player_left", function(p) print("player gone", p.id) end)
        register_command("t", function()
            local n = npc.create({ model = "0c612b03bf8bde40", x = 1, y = 2, z = 3 })
            print("added", target.add({ kind = "npc", npc = n, label = "Buy" }))
        end, {restricted = true})
        register_command("rule", function(_, a)
            local id = tonumber(a[1])
            if a[2] == "set" then world_system.set("ATMs", false, {player = id}) end
            print("rule", a[2], world_system.get("ATMs", {player = id}))
        end, {restricted = true})
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let key = Identity::generate().unwrap();
    let a = Client::connect(&addr, "alice", Identity::from_pkcs8(key.pkcs8()).unwrap()).unwrap();
    let first = joined(&a);
    a.emit(super::npcs::READY, Vec::new());
    a.emit(super::targets::READY, Vec::new());
    wait(&a, 200);
    r.console("t");
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("added 1 nil")), "{:?}", lines.lock().unwrap());
    let seen = wait(&a, 400);
    assert_eq!(npcs_in(&seen), ["npc 1"]);
    assert_eq!(targets_in(&seen), ["target 1"]);
    r.console(&format!("rule {first} set"));
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("rule set false")), "{:?}", lines.lock().unwrap());
    // Back at once: the server closes the old connection for the new one.
    let again = Client::connect(&addr, "alice", Identity::from_pkcs8(key.pkcs8()).unwrap()).unwrap();
    assert_eq!(joined(&again), first, "the same player id");
    again.emit(super::npcs::READY, Vec::new());
    again.emit(super::targets::READY, Vec::new());
    let seen = wait(&again, 500);
    assert_eq!(npcs_in(&seen), ["npc 1"], "the new game is told the people again");
    assert_eq!(targets_in(&seen), ["target 1"], "and the actions");
    r.console(&format!("rule {first} get"));
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("rule get nil")), "a rule for the old game is gone: {:?}", lines.lock().unwrap());
    assert!(!lines.lock().unwrap().iter().any(|l| l.contains("player gone")), "no player_left between: {:?}", lines.lock().unwrap());
    drop(a);
}

/// The down kinds of the props' event among `events`: `("down", on, ragdoll)`.
fn downs_in(events: &[Event]) -> Vec<(bool, bool)> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Script { name, args } if name == attached::EVENT && args.first().and_then(Json::as_str) == Some("down") => {
                Some((args[1].as_bool()?, args[2].as_bool()?))
            }
            _ => None,
        })
        .collect()
}

/// `down(id, on, opts?)` tells only that player's game, the scripts hear
/// `player_down`, another resource can't let them up, the resource stopping
/// lets them up, and `is_down` also reads what the player's own game says.
#[test]
fn a_player_kept_down_is_told_alone_and_the_resource_lets_them_up() {
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-down-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    let root = own.0.clone();
    for (name, letter) in [("keeper", "k"), ("other", "o")] {
        let dir = root.join(name);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
        std::fs::write(dir.join("server.luau"), format!(r#"
            on("player_down", function(id, on) print("{name} heard", id, on) end)
            register_command("{letter}", function(_, a)
                local id = tonumber(a[2])
                if a[1] == "is" then print("{name} is", is_down(id))
                elseif a[1] == "still" then print("{name} down", down(id, true, {{ragdoll = false}}))
                elseif a[1] == "bad" then print("{name} bad", pcall(down, id, true, {{ragdoll = 1}}))
                else print("{name} down", down(id, a[1] == "on")) end
            end, {{restricted = true}})
        "#)).unwrap();
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let handle = server.handle();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    let (ia, ib) = (joined(&a), joined(&b));
    let said = |line: &str| lines.lock().unwrap().iter().any(|l| l.contains(line));
    r.console("k on 999");
    assert!(said("keeper down false no such player"), "{:?}", lines.lock().unwrap());
    r.console(&format!("k bad {ia}"));
    assert!(said("keeper bad false"), "a bad ragdoll raises: {:?}", lines.lock().unwrap());
    r.console(&format!("k on {ia}"));
    assert!(said("keeper down true"));
    assert_eq!(downs_in(&wait(&a, 400)), [(true, true)]);
    assert!(downs_in(&wait(&b, 50)).is_empty(), "only that player's game is told");
    assert!(said(&format!("keeper heard {ia} true")) && said(&format!("other heard {ia} true")), "{:?}", lines.lock().unwrap());
    // Their own pose instead: told again, no new event.
    lines.lock().unwrap().clear();
    r.console(&format!("k still {ia}"));
    assert!(said("keeper down false"));
    assert_eq!(downs_in(&wait(&a, 400)), [(true, false)]);
    assert!(!said("heard"), "{:?}", lines.lock().unwrap());
    r.console(&format!("o is {ia}"));
    assert!(said("other is true"));
    r.console(&format!("o off {ia}"));
    assert!(said("other down false kept down by another resource"));
    // Its stop lets them up.
    assert!(r.console("stop keeper").contains("keeper"));
    assert_eq!(downs_in(&wait(&a, 400)), [(false, false)]);
    assert!(said(&format!("other heard {ia} false")), "{:?}", lines.lock().unwrap());
    r.console(&format!("o is {ia}"));
    assert!(said("other is false"));
    // A client resource's `health.down`: what their game sends.
    lines.lock().unwrap().clear();
    b.send_state(PlayerState { seq: 1, health: 150, down: true, ..PlayerState::default() });
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !handle.down(ib) {
        assert!(std::time::Instant::now() < until, "their state's down");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    r.console(&format!("o is {ib}"));
    assert!(said("other is true"), "{:?}", lines.lock().unwrap());
    a.close();
    b.close();
    drop(r);
    drop(own);
}

/// `random.token`: lower-case hex of the bytes asked for, new every call, and
/// an error for a count it can't give.
#[test]
fn random_tokens_are_hex_of_the_size_asked_and_differ() {
    let vm = Vm::new("tokens", Limits::SERVER, |_| {}).unwrap();
    random_api(&vm).unwrap();
    let token = |call: &str| vm.eval(&format!("return {call}")).unwrap().as_str().unwrap().to_owned();
    for (call, len) in [("random.token()", 32), ("random.token(nil)", 32), ("random.token(1)", 2), ("random.token(8.0)", 16), ("random.token(64)", 128)] {
        let t = token(call);
        assert_eq!(t.len(), len, "{call}: {t}");
        assert!(t.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')), "{call}: {t}");
    }
    let seen: HashSet<String> = (0..1000).map(|_| token("random.token()")).collect();
    assert_eq!(seen.len(), 1000);
    for bad in ["0", "65", "-1", "1.5", "'16'", "0/0", "math.huge", "{}", "true"] {
        let e = vm.eval(&format!("return random.token({bad})")).unwrap_err();
        assert!(e.contains("random.token: give a whole number of bytes from 1 to 64"), "{bad}: {e}");
    }
}

/// A server resource has `random.token` from the start, a FiveM one too.
#[test]
fn a_server_resource_makes_a_random_token() {
    let root = std::env::temp_dir().join(format!("sixm-token-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (name, manifest, script, text) in [
        ("codes", "resource.toml", "server.luau", "server_scripts = [\"server.luau\"]\n"),
        ("fxcodes", "fxmanifest.lua", "server.lua", "fx_version 'cerulean'\ngame 'gta5'\nserver_scripts { 'server.lua' }\n"),
    ] {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(manifest), text).unwrap();
        let command = if name == "codes" { "register_command(\"code\", function()" } else { "RegisterCommand(\"fxcode\", function()" };
        std::fs::write(dir.join(script), format!("{command} print(\"{name} \" .. random.token(4)) end)\n")).unwrap();
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    // Loaded first, so a busy machine can't make a command miss its 2 s answer.
    let till = Instant::now() + Duration::from_secs(30);
    while r.console("resources") == "(no answer)" {
        assert!(Instant::now() < till, "the resources never answered");
    }
    for command in ["code", "fxcode"] {
        assert_ne!(r.console(command), "(no answer)", "{command}");
    }
    let said = lines.lock().unwrap().join("\n");
    for name in ["codes", "fxcodes"] {
        let code = said.split(&format!("[{name}] {name} ")).nth(1).map(|s| &s[..s.find('\n').unwrap_or(s.len())]);
        assert!(code.is_some_and(|c| c.len() == 8 && c.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())), "{name}: {said}");
    }
    drop(r);
    let _ = std::fs::remove_dir_all(root);
}

/// The kinds of the server's people's event among `events`: `"npc 1"`,
/// `"npc_gone 1"`, `"reset"`.
fn npcs_in(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Script { name, args } if name == "sixm:npcs" => match args.first().and_then(Json::as_str) {
                Some("npc_reset") => Some("reset".to_owned()),
                Some(kind @ ("npc" | "npc_gone")) => Some(format!("{kind} {}", args[1])),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// `npc.create` stands a person for every game in its zone that said
/// `sixm:npcs:ok`, and for those who come to that zone later; a game that never
/// said it is told nothing; a press from a game near it reaches the scripts as
/// `npc_interact`, one from too far doesn't; scripts can't send the people's
/// event; the resource's restart takes its people away.
#[test]
fn server_people_reach_the_games_of_their_zone_and_their_presses_the_scripts() {
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-npcs-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    let root = own.0.clone();
    let dir = root.join("shop");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(dir.join("server.luau"), r#"
        on("npc_interact", function(p, id) print("pressed", p, id) end)
        register_command("n", function(_, a)
            if a[1] == "make" then
                local id, why = npc.create({ model = "0c612b03bf8bde40", x = 1, y = 2, z = 3, heading = 90,
                    interact = "Talk", zone = tonumber(a[2]), scenario = "03f4c5c7", name = "Clerk" })
                print("made", id, why)
            elseif a[1] == "zone" then
                set_zone(tonumber(a[2]), tonumber(a[3]))
            elseif a[1] == "get" then
                local n = npc.get(tonumber(a[2]))
                print("got", n.model, n.zone, n.scenario, n.resource, n.name, #npc.list(), #npc.list(7))
            elseif a[1] == "bad" then
                print("bad", pcall(npc.create, { model = "nobody", x = 0, y = 0, z = 0 }))
            elseif a[1] == "forge" then
                print("forged", pcall(net.emit, -1, "sixm:npcs", "npc_reset"))
            end
        end, {restricted = true})
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    // Carol's game is from before the server's people: it never says so.
    let c = Client::connect(&addr, "carol", Identity::generate().unwrap()).unwrap();
    let (ia, ib) = (joined(&a), joined(&b));
    joined(&c);
    a.emit("sixm:npcs:ok", Vec::new());
    b.emit("sixm:npcs:ok", Vec::new());
    wait(&a, 200);
    let said = |line: &str| lines.lock().unwrap().iter().any(|l| l.contains(line));
    r.console("n make 0");
    assert!(said("made 1 nil"), "{:?}", lines.lock().unwrap());
    let seen = wait(&a, 300);
    assert_eq!(npcs_in(&seen), ["npc 1"], "the zone's games are told");
    let told = seen.iter().find_map(|e| match e {
        Event::Script { name, args } if name == "sixm:npcs" && args[0] == "npc" => Some(args.clone()),
        _ => None,
    });
    assert_eq!(
        told,
        Some(vec![
            json!("npc"),
            json!(1),
            json!("0c612b03bf8bde40"),
            json!([1.0, 2.0, 3.0]),
            json!(90.0),
            json!({"scenario": "03f4c5c7", "invincible": true, "frozen": true, "interact": "Talk"}),
        ])
    );
    assert_eq!(npcs_in(&wait(&b, 10)), ["npc 1"]);
    assert!(npcs_in(&wait(&c, 10)).is_empty(), "a game that never said it takes them");
    r.console("n make 7");
    assert!(said("made 2 nil"));
    assert!(npcs_in(&wait(&a, 200)).is_empty() && npcs_in(&wait(&b, 10)).is_empty(), "nobody in zone 7");
    r.console("n get 1");
    assert!(said("got 0c612b03bf8bde40 0 03f4c5c7 shop Clerk 2 1"), "{:?}", lines.lock().unwrap());
    r.console("n bad");
    assert!(said("bad false"), "{:?}", lines.lock().unwrap());
    r.console("n forge");
    assert!(said("forged false"), "{:?}", lines.lock().unwrap());
    assert!(npcs_in(&wait(&a, 100)).is_empty(), "nothing forged reaches a game");
    // Bob goes to zone 7: he forgets zone 0's people and meets zone 7's.
    r.console(&format!("n zone {ib} 7"));
    assert_eq!(npcs_in(&wait(&b, 300)), ["reset", "npc 2"]);
    // Alice presses the clerk from where she stands: the scripts hear it.
    a.send_state(PlayerState { seq: 1, pos: [1.5, 2.0, 3.0], ..PlayerState::default() });
    wait(&a, 200);
    a.emit("sixm:npc", vec![json!(1)]);
    wait(&a, 200);
    assert!(said(&format!("pressed {ia} 1")), "{:?}", lines.lock().unwrap());
    // From too far, or on another zone's person, nothing.
    a.emit("sixm:npc", vec![json!(2)]);
    a.send_state(PlayerState { seq: 2, pos: [40.0, 2.0, 3.0], ..PlayerState::default() });
    wait(&a, 300);
    a.emit("sixm:npc", vec![json!(1)]);
    wait(&a, 200);
    assert_eq!(lines.lock().unwrap().iter().filter(|l| l.contains("pressed")).count(), 1, "{:?}", lines.lock().unwrap());
    // The resource starts again: its people go from every game.
    assert!(r.console("restart shop").contains("restarted"));
    assert_eq!(npcs_in(&wait(&a, 300)), ["npc_gone 1"]);
    assert_eq!(npcs_in(&wait(&b, 10)), ["npc_gone 2"]);
    assert!(npcs_in(&wait(&c, 10)).is_empty());
}

/// The world system rules among `events`, as sent.
fn systems_in(events: &[Event]) -> Vec<Json> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Script { name, args } if name == larp_net::world::WORLD_SYSTEMS_EVENT => args.first().cloned(),
            _ => None,
        })
        .collect()
}

/// `world_system.set` reaches the games that take it, each its own set (a
/// player's rule over a zone's over everyone's), a game that never said it
/// takes them hears nothing, scripts can't send the event, and the
/// resource's restart takes its rules away. `world.set_part` changes the
/// empty world's parts for everyone and gives them back on restart.
#[test]
fn world_system_rules_reach_their_games_and_parts_change_at_runtime() {
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-wsys-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    let root = own.0.clone();
    let dir = root.join("rules");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(dir.join("server.luau"), r#"
        register_command("s", function(_, a)
            local id = tonumber(a[2])
            if a[1] == "all" then print("all", world_system.set("ATMs", false))
            elseif a[1] == "player" then print("player", world_system.set("playervehicles", true, {player = id}))
            elseif a[1] == "zone" then print("zone", world_system.set("0xA69609A4", false, {zone = 7}))
            elseif a[1] == "nobody" then print("nobody", world_system.set("ATMs", false, {player = 999}))
            elseif a[1] == "get" then print("get", world_system.get("ATMs"), world_system.get("PlayerVehicles", {player = id}), world_system.get("PlayerVehicles"))
            elseif a[1] == "bad" then print("bad", (pcall(world_system.set, "NoSuchSystem", false)))
            elseif a[1] == "forge" then print("forged", (pcall(net.emit, -1, "sixm:wsys", {})))
            elseif a[1] == "part" then print("part", world.set_part("block_personal_vehicles", false), world.get_parts().block_personal_vehicles, world.get_parts().block_atms)
            elseif a[1] == "nopart" then print("nopart", world.set_part("block_everything", false))
            end
        end, {restricted = true})
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let world = larp_net::World { empty_world: true, ..larp_net::World::default() };
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, world, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    // Carol's game is from before the rules: it never says it takes them.
    let c = Client::connect(&addr, "carol", Identity::generate().unwrap()).unwrap();
    let (ia, ib) = (joined(&a), joined(&b));
    joined(&c);
    a.emit(larp_net::world::WORLD_SYSTEMS_READY, Vec::new());
    b.emit(larp_net::world::WORLD_SYSTEMS_READY, Vec::new());
    wait(&a, 200);
    let said = |line: &str| lines.lock().unwrap().iter().any(|l| l.contains(line));
    r.console("s all");
    assert!(said("all true"), "{:?}", lines.lock().unwrap());
    assert_eq!(systems_in(&wait(&a, 300)), [json!({"1c7a8485": false})]);
    assert_eq!(systems_in(&wait(&b, 10)), [json!({"1c7a8485": false})]);
    assert!(systems_in(&wait(&c, 10)).is_empty(), "a game that never said it takes them");
    r.console(&format!("s player {ia}"));
    assert_eq!(systems_in(&wait(&a, 300)), [json!({"1c7a8485": false, "c7c927af": true})]);
    assert!(systems_in(&wait(&b, 10)).is_empty(), "bob's set is unchanged");
    r.console(&format!("s get {ia}"));
    assert!(said("get false true nil"), "{:?}", lines.lock().unwrap());
    r.console("s nobody");
    assert!(said("nobody false no such player"), "{:?}", lines.lock().unwrap());
    r.console("s bad");
    assert!(said("bad false"));
    r.console("s forge");
    assert!(said("forged false"));
    // Bob goes to zone 7 and meets its rule.
    r.console("s zone");
    assert!(server.handle().set_zone(ib, 7));
    assert_eq!(systems_in(&wait(&b, 300)), [json!({"1c7a8485": false, "a69609a4": false})]);
    // The empty world's parts at runtime, for everyone.
    r.console("s nopart");
    assert!(said("nopart false no such part"), "{:?}", lines.lock().unwrap());
    r.console("s part");
    assert!(said("part true false true"), "{:?}", lines.lock().unwrap());
    let parts = |c: &Client| c.view().world_now().map(|w| w.empty_part(larp_net::proto::EmptyParts::BLOCK_PERSONAL_VEHICLES));
    wait(&a, 300);
    assert_eq!(parts(&a), Some(false));
    // The resource starts again: its rules and parts go.
    assert!(r.console("restart rules").contains("restarted"));
    assert_eq!(systems_in(&wait(&a, 300)), [json!({})]);
    assert_eq!(systems_in(&wait(&b, 10)), [json!({})]);
    assert_eq!(parts(&a), Some(true));
    assert!(systems_in(&wait(&c, 10)).is_empty());
}

/// A person's `anim` as a script gives it: `{dict, clip, loop?}` (looping
/// unless `loop = false`), or `false` for none; names as `anim.play` takes
/// them; not with a scenario in the same call. `npc.get` gives it back.
#[test]
fn a_persons_anim_from_a_script() {
    let lua = mlua::Lua::new();
    let change = |code: &str| {
        let t: mlua::Table = lua.load(code).eval().unwrap();
        super::npc_change(&t).map_err(|e| e.to_string())
    };
    let c = change(r#"return {anim = {dict = "amb@world_human_leaning@male@wall@back@idle_a", clip = "idle_a"}}"#).unwrap();
    let leaning = npcs::Anim { dict: "amb@world_human_leaning@male@wall@back@idle_a".into(), clip: "idle_a".into(), looped: true };
    assert_eq!(c.anim, Some(Some(leaning.clone())));
    let c = change(r#"return {anim = {dict = "d", clip = "c", loop = false}}"#).unwrap();
    assert_eq!(c.anim, Some(Some(npcs::Anim { dict: "d".into(), clip: "c".into(), looped: false })));
    assert_eq!(change("return {anim = false}").unwrap().anim, Some(None));
    assert_eq!(change("return {}").unwrap().anim, None);
    for (bad, why) in [
        ("return {anim = true}", "{dict, clip, loop?}"),
        (r#"return {anim = {dict = "d"}}"#, "clip is a name"),
        (r#"return {anim = {dict = "d", clip = "c", loop = 1}}"#, "loop is true or false"),
        (r#"return {anim = {dict = "d", clip = "c"}, scenario = "03f4c5c7"}"#, "not both"),
    ] {
        let e = change(bad).unwrap_err();
        assert!(e.contains(why), "{bad}: {e}");
    }
    // A name anim.play refuses is refused when the person is checked.
    let mut n = npcs::Npc::new(1, [0., 0., 0.]);
    change(r#"return {anim = {dict = "a dict", clip = "c"}}"#).unwrap().apply_to(&mut n);
    assert!(n.check().unwrap_err().contains("printable"));
    let n = npcs::Npc { anim: Some(leaning), ..npcs::Npc::new(1, [0., 0., 0.]) };
    assert_eq!(
        super::npc_json(3, "shop", &n)["anim"],
        json!({"dict": "amb@world_human_leaning@male@wall@back@idle_a", "clip": "idle_a", "loop": true})
    );
}

/// The spectate events among `events`: `("spectate", target)` as the
/// target, `("spectate_end", back)` as -1.
fn watches_in(events: &[Event]) -> Vec<i64> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Script { name, args } if name == larp_net::world::SPECTATE_EVENT => match args.first().and_then(Json::as_str) {
                Some("spectate") => args[1].as_i64(),
                Some("spectate_end") => Some(-1),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// `spectate` tells the spectator's game alone, takes them out of the
/// others' sight and back, and the scripts hear both ends and why; a refusal
/// says why; the one watched leaving and the resource stopping end it.
#[test]
fn a_spectator_is_hidden_told_and_ended_by_the_rules() {
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-watch-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    let root = own.0.clone();
    let dir = root.join("staff");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(dir.join("server.luau"), r#"
        on("player_spectate_started", function(a, t) print("started", a, t) end)
        on("player_spectate_stopped", function(a, t, why) print("stopped", a, t, why) end)
        register_command("w", function(_, a)
            local id, to = tonumber(a[2]), tonumber(a[3])
            if a[1] == "on" then print("on", spectate(id, to))
            elseif a[1] == "off" then print("off", spectate(id, nil))
            elseif a[1] == "who" then print("who", spectating(id))
            elseif a[1] == "forge" then print("forged", (pcall(net.emit, id, "sixm:spectate", "spectate", 2)))
            end
        end, {restricted = true})
        print("nobody", spectate(998, 999))
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "admin", Identity::generate().unwrap()).unwrap();
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    let c = Client::connect(&addr, "carol", Identity::generate().unwrap()).unwrap();
    let (ia, ib, ic) = (joined(&a), joined(&b), joined(&c));
    let said = |line: &str| lines.lock().unwrap().iter().any(|l| l.contains(line));
    assert!(said("nobody false no such player"), "{:?}", lines.lock().unwrap());
    r.console(&format!("w on {ia} {ia}"));
    assert!(said("on false a player can't spectate themselves"));
    // A game that never said it takes spectating (one from before it).
    r.console(&format!("w on {ia} {ib}"));
    assert!(said("on false their game can't spectate"), "{:?}", lines.lock().unwrap());
    a.emit(larp_net::world::SPECTATE_READY, Vec::new());
    wait(&a, 200);
    r.console(&format!("w on {ia} {ib}"));
    assert!(said("on false not in the world yet"), "{:?}", lines.lock().unwrap());
    // Scripts can't send the game's own event.
    r.console(&format!("w forge {ia}"));
    assert!(said("forged false"), "{:?}", lines.lock().unwrap());
    r.console(&format!("w off {ia}"));
    assert!(said("off false not spectating"));
    a.send_state(PlayerState { seq: 1, pos: [5.0, 6.0, 7.0], ..PlayerState::default() });
    wait(&b, 300);
    r.console(&format!("w on {ia} {ib}"));
    assert!(said("on true"), "{:?}", lines.lock().unwrap());
    assert_eq!(watches_in(&wait(&a, 400)), [ib as i64], "the spectator's game is told");
    assert!(watches_in(&wait(&b, 10)).is_empty() && watches_in(&wait(&c, 10)).is_empty(), "only theirs");
    assert!(said(&format!("started {ia} {ib}")), "{:?}", lines.lock().unwrap());
    assert!(!b.view().players.contains_key(&ia) && !c.view().players.contains_key(&ia), "out of sight");
    r.console(&format!("w who {ia}"));
    assert!(said(&format!("who {ib}")));
    r.console(&format!("w on {ic} {ia}"));
    assert!(said("on false they are spectating someone"));
    r.console(&format!("w off {ia}"));
    assert!(said("off true"));
    let back = wait(&a, 400);
    assert_eq!(watches_in(&back), [-1]);
    let end = back.iter().find_map(|e| match e {
        Event::Script { name, args } if name == larp_net::world::SPECTATE_EVENT && args[0] == "spectate_end" => Some(args[1].clone()),
        _ => None,
    });
    assert_eq!(end, Some(serde_json::json!([5.0, 6.0, 7.0])), "back where they stood");
    assert!(said(&format!("stopped {ia} {ib} stopped")));
    wait(&b, 200);
    assert!(b.view().players.contains_key(&ia) && c.view().players.contains_key(&ia), "in sight again");
    // A restart of the resource ends what it started.
    r.console(&format!("w on {ia} {ib}"));
    wait(&a, 200);
    assert!(r.console("restart staff").contains("restarted"));
    assert_eq!(watches_in(&wait(&a, 400)), [-1]);
    assert!(said(&format!("stopped {ia} {ib} resource")), "{:?}", lines.lock().unwrap());
    // The one watched leaves: it ends, and the spectator is seen again.
    r.console(&format!("w on {ia} {ib}"));
    wait(&a, 200);
    assert!(!c.view().players.contains_key(&ia));
    b.close();
    assert_eq!(watches_in(&wait(&a, 800)), [-1]);
    assert!(said(&format!("stopped {ia} {ib} left")), "{:?}", lines.lock().unwrap());
    wait(&c, 200);
    assert!(c.view().players.contains_key(&ia));
    a.close();
    c.close();
    drop(r);
    drop(own);
}

/// What `weapons:ammo` raised so far, as (id, hash, ok, count or "-", why or "-").
fn ammo_reported(vm: &Vm) -> Vec<serde_json::Value> {
    vm.eval(r#"
        local r = {}
        for _, t in ammo_told do r[#r + 1] = {t[1], t[2], t[3], t[4] or "-", t[5] or "-"} end
        return r
    "#).unwrap().as_array().cloned().unwrap_or_default()
}

/// A server script sets or adds to a player's ammo: their game is asked, its
/// answer comes back on `weapons:ammo`, and bad asks are refused at once.
#[test]
fn a_server_script_sets_a_players_ammo_through_their_game() {
    let vm = take_fixture(5000);
    vm.load("ammo", r#"
        ammo_told, ammo_asked = {}, {}
        function emit(event, id, hash, ok, count, why)
            assert(event == "weapons:ammo")
            ammo_told[#ammo_told + 1] = {id, hash, ok, count, why}
        end
        function net.emit(id, event, hash, how, n, ask)
            ammo_asked[#ammo_asked + 1] = {id, event, hash, how, n}
            last_ask = ask
        end
    "#).unwrap();
    assert!(vm.fire("weapons:ammo_ask", &[json!(7), json!("13A8DC79"), json!("set"), json!(12)]).is_empty());
    assert_eq!(vm.eval("return ammo_asked").unwrap(), json!([[7, "weapons:ammo_set", "13a8dc79", "set", 12]]));
    let ask = last_ask(&vm);
    assert!(ask.is_number());
    // One at a time per player.
    assert!(vm.fire("weapons:ammo_ask", &[json!(7), json!("13a8dc79"), json!("add"), json!(5)]).is_empty());
    assert_eq!(ammo_reported(&vm), [json!([7, "13a8dc79", false, "-", "busy"])]);
    // Another player's answer, another question's and malformed ones are
    // ignored; then the game's own.
    assert!(vm.fire_net("weapons:ammo_done", Some(8), &[json!("13a8dc79"), json!(true), json!(12), json!(""), ask.clone()]).is_empty());
    assert!(vm.fire_net("weapons:ammo_done", Some(7), &[json!("13a8dc79"), json!("yes"), json!(12), json!(""), ask.clone()]).is_empty());
    assert!(vm.fire_net("weapons:ammo_done", Some(7), &[json!("13a8dc79"), json!(true), json!(12), json!("")]).is_empty());
    assert!(vm.fire_net("weapons:ammo_done", Some(7), &[json!("13a8dc79"), json!(true), json!(12), json!(""), json!(ask.as_f64().unwrap() + 1.0)]).is_empty());
    assert_eq!(ammo_reported(&vm).len(), 1);
    assert!(vm.fire_net("weapons:ammo_done", Some(7), &[json!("13a8dc79"), json!(true), json!(12), json!(""), ask]).is_empty());
    assert_eq!(ammo_reported(&vm)[1], json!([7, "13a8dc79", true, 12, "-"]));
    // The game kept another count: said, with the count.
    assert!(vm.fire("weapons:ammo_ask", &[json!(7), json!("13a8dc79"), json!("add"), json!(-4)]).is_empty());
    assert!(vm.fire_net("weapons:ammo_done", Some(7), &[json!("13a8dc79"), json!(false), json!(12), json!("kept"), last_ask(&vm)]).is_empty());
    assert_eq!(ammo_reported(&vm)[2], json!([7, "13a8dc79", false, 12, "kept"]));
    // Refused at once, asking nobody.
    for (args, why) in [
        (vec![json!(9), json!("13a8dc79"), json!("set"), json!(1)], "no such player"),
        (vec![json!(7), json!("0"), json!("set"), json!(1)], "not a weapon"),
        (vec![json!(7), json!("13a8dc79"), json!("set"), json!(-1)], "not a count"),
        (vec![json!(7), json!("13a8dc79"), json!("set"), json!(1.5)], "not a count"),
        (vec![json!(7), json!("13a8dc79"), json!("add"), json!(10000)], "not a count"),
        (vec![json!(7), json!("13a8dc79"), json!("drop"), json!(1)], "not a count"),
    ] {
        let before = vm.eval("return #ammo_asked").unwrap();
        assert!(vm.fire("weapons:ammo_ask", &args).is_empty());
        assert_eq!(ammo_reported(&vm).last().unwrap()[4], json!(why), "{args:?}");
        assert_eq!(vm.eval("return #ammo_asked").unwrap(), before);
    }
    // Leaving while asked.
    assert!(vm.fire("weapons:ammo_ask", &[json!(8), json!("13a8dc79"), json!("set"), json!(1)]).is_empty());
    assert!(vm.fire("player_left", &[json!({"id": 8})]).is_empty());
    assert_eq!(ammo_reported(&vm).last().unwrap(), &json!([8, "13a8dc79", false, "-", "left"]));
}

/// A question that timed out is answered late, while another ammo change of
/// the same weapon waits: the late answer settles nothing, and the waiting
/// one still gets its own.
#[test]
fn a_late_ammo_answer_cannot_settle_a_newer_ask() {
    let vm = take_fixture(0);
    vm.load("ammo", r#"
        ammo_told = {}
        function emit(event, id, hash, ok, count, why)
            assert(event == "weapons:ammo")
            ammo_told[#ammo_told + 1] = {id, hash, ok, count, why}
        end
        function net.emit(id, event, hash, how, n, ask) last_ask = ask end
    "#).unwrap();
    assert!(vm.fire("weapons:ammo_ask", &[json!(7), json!("13a8dc79"), json!("set"), json!(30)]).is_empty());
    let first = last_ask(&vm);
    assert!(vm.tick().is_empty());
    assert_eq!(ammo_reported(&vm), [json!([7, "13a8dc79", false, "-", "no answer"])]);
    // The script tries again with another count (no tick yet, so its own
    // timer has not run).
    assert!(vm.fire("weapons:ammo_ask", &[json!(7), json!("13a8dc79"), json!("add"), json!(-5)]).is_empty());
    let second = last_ask(&vm);
    assert_ne!(first, second);
    // The first question's answer arrives now: ignored.
    assert!(vm.fire_net("weapons:ammo_done", Some(7), &[json!("13a8dc79"), json!(true), json!(30), json!(""), first]).is_empty());
    assert_eq!(ammo_reported(&vm).len(), 1, "the late answer settles nothing");
    // The second's own answer is the one reported.
    assert!(vm.fire_net("weapons:ammo_done", Some(7), &[json!("13a8dc79"), json!(true), json!(25), json!(""), second]).is_empty());
    assert_eq!(ammo_reported(&vm)[1], json!([7, "13a8dc79", true, 25, "-"]));
}

/// Calls the host used to drop before the weapons resource saw them (id 0,
/// an empty hash, a hash over 40 bytes) now get their one refusal, through a
/// real server.
#[test]
fn set_ammo_refuses_what_the_host_used_to_drop() {
    let root = std::env::temp_dir().join(format!("sixm-ammo-refusals-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("weapons")).unwrap();
    std::fs::create_dir_all(root.join("caller")).unwrap();
    for file in ["resource.toml", "server.luau", "client.luau", "weapons.txt"] {
        std::fs::copy(shipped().join("weapons").join(file), root.join("weapons").join(file)).unwrap();
    }
    std::fs::write(root.join("caller/resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    let script = r#"
        register_command("fill", function(src, args)
            local hash = if args[2] == "empty" then "" elseif args[2] == "long" then string.rep("b", 41) else args[2]
            local f = if args[3] == "add" then add_ammo else set_ammo
            f(tonumber(args[1]), hash, 5)
        end)
        on("weapons:ammo", function(id, hash, ok, count, why)
            net.emit(-1, "caller:ammo", {id = id, hash = hash, ok = ok, why = why})
        end)
    "#;
    std::fs::write(root.join("caller/server.luau"), script).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let host = Resources::start(&server, root.clone(), Admins::default(), |l| eprintln!("{l}"));
    assert!(host.console("resources").contains("caller") && host.console("resources").contains("weapons"));
    let a = Client::connect(&server.addr.to_string(), "alice", Identity::generate().unwrap()).unwrap();
    until("joined", || a.view().id.is_some());
    let ia = a.view().id.unwrap();
    let next = |name: &str| {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            let found = a.events().into_iter().find_map(|e| match e {
                Event::Script { name: n, args } if n == name => Some(args),
                _ => None,
            });
            if found.is_some() {
                return found;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    };
    for (cmd, id, hash, why) in [
        ("fill 0 13a8dc79".to_string(), 0, "13a8dc79", "no such player"),
        (format!("fill {ia} empty"), ia, "", "not a weapon"),
        (format!("fill {ia} long add"), ia, "bbbbbbbb", "not a weapon"),
    ] {
        a.command(&cmd);
        assert_eq!(
            next("caller:ammo"),
            Some(vec![json!({"id": id, "hash": hash, "ok": false, "why": why})]),
            "{cmd}"
        );
    }
}

/// The player's game runs `ammo.set` or `ammo.add` and answers; an older
/// FasterMP without them says so.
#[test]
fn a_players_game_answers_the_servers_ammo() {
    let vm = Vm::new("weapons", Limits::CLIENT, |_| {}).unwrap();
    vm.load("fixture", r#"
        sent = {}
        function net.emit(event, ...) sent[#sent + 1] = {event, ...} end
    "#).unwrap();
    vm.load("client.luau", include_str!("../../resources/weapons/client.luau")).unwrap();
    let last = || vm.eval("return sent[#sent]").unwrap();
    assert!(vm.fire_net("weapons:ammo_set", None, &[json!("13a8dc79"), json!("set"), json!(5), json!(9)]).is_empty());
    assert_eq!(last(), json!(["weapons:ammo_done", "13a8dc79", false, null, "update NextM", 9]));
    vm.load("ammo", r#"
        ammo = {
            set = function(n, hash) assert(hash == "13a8dc79"); return true, n end,
            add = function(n, hash) if n < 0 then return false, 20 end return false, "no ammo" end,
        }
    "#).unwrap();
    assert!(vm.fire_net("weapons:ammo_set", None, &[json!("13a8dc79"), json!("set"), json!(5), json!(10)]).is_empty());
    assert_eq!(last(), json!(["weapons:ammo_done", "13a8dc79", true, 5, "", 10]));
    assert!(vm.fire_net("weapons:ammo_set", None, &[json!("13a8dc79"), json!("add"), json!(-3), json!(11)]).is_empty());
    assert_eq!(last(), json!(["weapons:ammo_done", "13a8dc79", false, 20, "kept", 11]));
    assert!(vm.fire_net("weapons:ammo_set", None, &[json!("13a8dc79"), json!("add"), json!(3), json!(12)]).is_empty());
    assert_eq!(last(), json!(["weapons:ammo_done", "13a8dc79", false, null, "no ammo", 12]));
    // Not ours to run: a wrong ask, or one without the server's number, is
    // dropped without an answer.
    let n = vm.eval("return #sent").unwrap();
    assert!(vm.fire_net("weapons:ammo_set", None, &[json!("13a8dc79"), json!("drop"), json!(3), json!(13)]).is_empty());
    assert!(vm.fire_net("weapons:ammo_set", None, &[json!("13a8dc79"), json!("set"), json!(3)]).is_empty());
    assert_eq!(vm.eval("return #sent").unwrap(), n);
}

/// A resource's `locales/*.json`: its server scripts answer each player in
/// their language (`t_for`, as their game said it with `sixm:locale`), a
/// file that isn't JSON is named in the log and its keys fall back, and
/// the files go to the players' games with the resource's default.
#[test]
fn a_resource_speaks_each_players_language() {
    let root = std::env::temp_dir().join(format!("sixm-locales-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("greeter");
    std::fs::create_dir_all(dir.join("locales")).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\nclient_scripts = [\"client.luau\"]\n").unwrap();
    std::fs::write(dir.join("client.luau"), "").unwrap();
    std::fs::write(dir.join("locales/en.json"), r#"{"hello": "Hello {name}", "bye": "Bye"}"#).unwrap();
    std::fs::write(dir.join("locales/fr.json"), r#"{"hello": "Bonjour {name}"}"#).unwrap();
    std::fs::write(dir.join("locales/de.json"), r#"{"hello": "Hallo {name}",}"#).unwrap();
    std::fs::write(dir.join("server.luau"), r#"
        on("player_locale_changed", function(id, code)
            net.emit(id, "greeter:said", code .. "|" .. t_for(id, "hello", {name = "Ann"}) .. "|" .. t_for(id, "bye"))
        end)
        net.on("greeter:ask", function(src) net.emit(src, "greeter:said", tostring(player_locale(src)) .. "|" .. t("hello", {name = "Bo"})) end)
    "#).unwrap();

    // The game gets the files and the default with the scripts.
    let manifest: Manifest = toml::from_str(&std::fs::read_to_string(dir.join("resource.toml")).unwrap()).unwrap();
    let bundle = client_bundle("greeter", &dir, &manifest, None, &BTreeMap::new()).unwrap();
    assert!(bundle.files.contains_key("locales/fr.json") && bundle.files.contains_key("locales/en.json"));
    assert_eq!(sixm_script::locale::index_default(bundle.files.get(sixm_script::locale::INDEX).map(String::as_str)), "en");
    let bad: Manifest = toml::from_str("default_locale = \"french!\"").unwrap();
    assert!(client_bundle("greeter", &dir, &bad, None, &BTreeMap::new()).unwrap_err().contains("default_locale"));

    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    wait(&a, 400);
    {
        let said = lines.lock().unwrap().join("\n");
        assert!(said.contains("[greeter] warning: locales/de.json: not valid JSON"), "{said}");
    }

    // Before the game says: the resource's default.
    a.emit("greeter:ask", vec![]);
    assert_eq!(heard(&wait(&a, 400), "greeter:said"), [json!("nil|Hello Bo")]);
    a.emit("sixm:locale", vec![json!("fr_FR")]);
    assert_eq!(heard(&wait(&a, 400), "greeter:said"), [json!("fr-FR|Bonjour Ann|Bye")], "fr-FR, then fr, then en");
    // The same again, nonsense and a change too soon are not heard.
    a.emit("sixm:locale", vec![json!("fr-FR")]);
    a.emit("sixm:locale", vec![json!("not a language")]);
    a.emit("sixm:locale", vec![json!(5)]);
    assert!(heard(&wait(&a, 300), "greeter:said").is_empty());
    std::thread::sleep(std::time::Duration::from_millis(600));
    a.emit("sixm:locale", vec![json!("de")]);
    assert_eq!(heard(&wait(&a, 400), "greeter:said"), [json!("de|Hello Ann|Bye")], "de's file is broken: English");
    a.emit("greeter:ask", vec![]);
    assert_eq!(heard(&wait(&a, 400), "greeter:said"), [json!("de|Hello Bo")], "t is the server's: the default");
    assert!(!lines.lock().unwrap().iter().any(|l| l.contains("sixm:locale")), "never an unknown event");

    a.close();
    drop(r);
    let _ = std::fs::remove_dir_all(root);
}

/// The chat in the player's language: its help and its page's words, and in
/// a game from before languages, English from its file.
#[test]
fn the_chat_speaks_the_players_language() {
    let help = |lang| {
        let (vm, g) = client_vm_in(lang, "");
        help_for(&vm, &g, "nope").join("\n")
    };
    assert!(help(Some("fr")).contains("Pas de commande /nope. /help les liste."), "{}", help(Some("fr")));
    assert!(help(Some("en")).contains("No command /nope. /help lists them."));
    assert!(help(None).contains("No command /nope. /help lists them."), "an older game: {}", help(None));
}

/// The language files found in `locales/` count against what every game
/// takes, as the rest of the resource's client files: one with no room left
/// is left out and said, and the resource still starts with the others.
#[test]
fn found_language_files_count_against_the_bundle() {
    let root = std::env::temp_dir().join(format!("sixm-locale-room-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("wordy");
    std::fs::create_dir_all(dir.join("locales")).unwrap();
    std::fs::write(dir.join("resource.toml"), "client_scripts = [\"client.luau\"]\nfiles = [\"big.txt\"]\n").unwrap();
    std::fs::write(dir.join("client.luau"), "").unwrap();
    // The other files leave about 150 KiB.
    std::fs::write(dir.join("big.txt"), "x".repeat(larp_net::proto::LEGACY_BUNDLE - 150 * 1024)).unwrap();
    let words = |n: usize| format!("{{\"w\": \"{}\"}}", "y".repeat(n));
    std::fs::write(dir.join("locales/en.json"), words(100 * 1024)).unwrap();
    std::fs::write(dir.join("locales/fr.json"), words(100 * 1024)).unwrap();
    std::fs::write(dir.join("locales/it.json"), words(10 * 1024)).unwrap();
    let manifest: Manifest = toml::from_str(&std::fs::read_to_string(dir.join("resource.toml")).unwrap()).unwrap();
    let mut warnings = Vec::new();
    let (bundle, ..) = client_bundle_picked("wordy", &dir, &manifest, None, &BTreeMap::new(), &mut warnings).unwrap();
    assert!(bundle.files.contains_key("locales/en.json"), "{warnings:?}");
    assert!(!bundle.files.contains_key("locales/fr.json"), "no room left for it");
    assert!(bundle.files.contains_key("locales/it.json"), "a smaller one still fits");
    assert!(bundle.size() <= larp_net::proto::LEGACY_BUNDLE);
    assert_eq!(warnings.iter().filter(|w| w.starts_with("locales/fr.json") && w.contains("room left")).count(), 1, "{warnings:?}");

    // With one declared map, its path and the index of maps and models count as
    // well: a language file one byte past the room left is left out, and one
    // that fills it exactly still fits.
    let dir = root.join("mapped");
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(
        dir.join("resource.toml"),
        "client_scripts = [\"client.luau\"]\nfiles = [\"big.txt\"]\nmaps = [\"maps/demo.map.json\"]\n",
    )
    .unwrap();
    std::fs::write(dir.join("client.luau"), "").unwrap();
    std::fs::write(dir.join("big.txt"), "x".repeat(larp_net::proto::LEGACY_BUNDLE - 150 * 1024)).unwrap();
    let map = r#"{"version":1,"objects":[{"model":"0x00000000000000ab","pos":[1,2,3],"rotation":[0,0,0],"distance":150,"solid":true,"frozen":false}]}"#;
    std::fs::write(dir.join("maps/demo.map.json"), map).unwrap();
    let manifest: Manifest = toml::from_str(&std::fs::read_to_string(dir.join("resource.toml")).unwrap()).unwrap();
    let build = |warnings: &mut Vec<String>| client_bundle_picked("mapped", &dir, &manifest, None, &BTreeMap::new(), warnings);
    let (bare, ..) = build(&mut Vec::new()).unwrap();
    assert!(bare.files.contains_key(sixm_script::content::INDEX));
    let others = bare.size() - map.len();
    let index = sixm_script::locale::index(&manifest.default_locale().unwrap());
    let room = larp_net::proto::LEGACY_BUNDLE - others - sixm_script::locale::INDEX.len() - index.len();
    std::fs::create_dir_all(dir.join("locales")).unwrap();
    let path = "locales/en.json";
    std::fs::write(dir.join(path), words(room - path.len() - 9 + 1)).unwrap();
    assert_eq!(std::fs::metadata(dir.join(path)).unwrap().len() as usize, room - path.len() + 1);
    let mut warnings = Vec::new();
    let (bundle, ..) = build(&mut warnings).expect("one byte over is left out, not a failure");
    assert!(!bundle.files.contains_key(path), "{warnings:?}");
    std::fs::write(dir.join(path), words(room - path.len() - 9)).unwrap();
    let (bundle, ..) = build(&mut Vec::new()).unwrap();
    assert!(bundle.files.contains_key(path), "it fits exactly");
    assert_eq!(bundle.size() - map.len(), larp_net::proto::LEGACY_BUNDLE);
    let _ = std::fs::remove_dir_all(root);
}

/// The players held (`"hold"`: held, carrier, mode) and let go (`"release"`)
/// among `events`, in the props' event.
fn holds_in(events: &[Event]) -> (Vec<(u64, u64, String)>, Vec<u64>) {
    let (mut held, mut free) = (Vec::new(), Vec::new());
    for e in events {
        if let Event::Script { name, args } = e
            && name == attached::EVENT
        {
            match args.first().and_then(Json::as_str) {
                Some("hold") => held.push((args[1].as_u64().unwrap(), args[2].as_u64().unwrap(), args[6].as_str().unwrap().to_owned())),
                Some("release") => free.push(args[1].as_u64().unwrap()),
                _ => {}
            }
        }
    }
    (held, free)
}

/// `attach_player` reaches every game that takes props, a late joiner's too;
/// the scripts hear `player_attached` and `player_detached`; a refusal says
/// why; `detach_player`, the resource stopping and a player leaving let go.
#[test]
fn a_player_attached_to_another_reaches_every_game_and_the_scripts() {
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-holds-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    let root = own.0.clone();
    let dir = root.join("holds");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(dir.join("server.luau"), r#"
        on("player_attached", function(id, to, mode) print("attached", id, to, mode) end)
        on("player_detached", function(id, to, why) print("detached", id, to, why) end)
        on("player_joined", function(p) print("joined", p.id) end)
        register_command("h", function(_, a)
            local id, to = tonumber(a[2]), tonumber(a[3])
            if a[1] == "on" then print("on", attach_player(id, to, {mode = a[4]}))
            elseif a[1] == "off" then print("off", detach_player(id))
            elseif a[1] == "who" then print("who", attached_to(id))
            end
        end, {restricted = true})
        print("bad mode", pcall(attach_player, 1, 2, {mode = "drag"}))
        print("too far", pcall(attach_player, 1, 2, {offset = {x = 3}}))
        print("nobody", attach_player(998, 999))
    "#).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    let (ia, ib) = (joined(&a) as u64, joined(&b) as u64);
    let said = |line: &str| lines.lock().unwrap().iter().any(|l| l.contains(line));
    // No hold before the scripts have taken both in: a game they take in later is told of it twice.
    for id in [ia, ib] {
        until("the scripts took both in", || said(&format!("joined {id}")));
    }
    for line in ["bad mode false", "too far false", "nobody false no such player"] {
        assert!(said(line), "{line}: {:?}", lines.lock().unwrap());
    }
    r.console(&format!("h on {ia} {ia}"));
    assert!(said("on false a player can't be attached to themselves"));
    r.console(&format!("h on {ia} {ib} carry"));
    assert!(said("on true"));
    for c in [&a, &b] {
        assert_eq!(holds_in(&wait(c, 400)).0, [(ia, ib, "carry".to_owned())]);
    }
    assert!(said(&format!("attached {ia} {ib} carry")), "{:?}", lines.lock().unwrap());
    r.console(&format!("h who {ia}"));
    assert!(said(&format!("who {ib} carry")));
    r.console(&format!("h on {ib} {ia}"));
    assert!(said("on false holding someone"), "no circle");
    // A late joiner is told who is held, once.
    let c = Client::connect(&addr, "carol", Identity::generate().unwrap()).unwrap();
    let mut told = wait_until(&c, |e| !holds_in(std::slice::from_ref(e)).0.is_empty());
    told.extend(wait(&c, 100));
    assert_eq!(holds_in(&told).0.len(), 1);
    r.console(&format!("h off {ia}"));
    r.console(&format!("h off {ia}"));
    assert!(said("off true") && said("off false"), "only once");
    for cl in [&a, &b, &c] {
        assert_eq!(holds_in(&wait(cl, 300)).1, [ia]);
    }
    assert!(said(&format!("detached {ia} {ib} detached")));
    // A restart lets go of whom the resource attached.
    r.console(&format!("h on {ia} {ib}"));
    assert!(r.console("restart holds").contains("restarted"));
    for cl in [&a, &b, &c] {
        assert_eq!(holds_in(&wait(cl, 300)), (vec![(ia, ib, "escort".to_owned())], vec![ia]));
    }
    // The carrier leaves: the held one is let go, and the scripts hear why.
    let ic = c.view().id.unwrap() as u64;
    r.console(&format!("h on {ic} {ib}"));
    wait(&a, 200);
    b.close();
    assert_eq!(holds_in(&wait(&a, 800)).1, [ic]);
    assert!(said(&format!("detached {ic} {ib} left")), "{:?}", lines.lock().unwrap());
    a.close();
    c.close();
    drop(r);
    drop(own);
}

/// The native holds (`"hold"` with the clips) and the props' event's other
/// carry kinds among `events`: (held, carrier, clips) and the releases.
fn native_in(events: &[Event]) -> (Vec<(u64, u64, Json)>, Vec<u64>, Vec<bool>) {
    let (mut held, mut free, mut rule) = (Vec::new(), Vec::new(), Vec::new());
    for e in events {
        if let Event::Script { name, args } = e
            && name == attached::EVENT
        {
            match args.first().and_then(Json::as_str) {
                Some("hold") if args.len() == 9 && args[6] == "native" => {
                    held.push((args[1].as_u64().unwrap(), args[2].as_u64().unwrap(), args[8].clone()));
                }
                Some("release") => free.push(args[1].as_u64().unwrap()),
                Some("carry_rule") => rule.push(args[1].as_bool().unwrap()),
                _ => {}
            }
        }
    }
    (held, free, rule)
}

/// The game's own carry, seen by a third player. Before this, the
/// carrier's game kept it to itself: the others heard nothing but each
/// player's own place (the carried one lying where they fell). Now the
/// carrier's state says whom it carries; every game, a third one and a late
/// joiner included, hears a native hold with the clips; the scripts hear
/// `player_carry`; the claim ending lets go; `native_carry(false)` stops it.
#[test]
fn the_games_own_carry_reaches_a_third_player_and_a_late_joiner() {
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let own = {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sixm-carry-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Own(path)
    };
    let root = own.0.clone();
    let dir = root.join("watcher");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(dir.join("server.luau"), r#"
        on("player_carry", function(carrier, carried, on, kind) print("carry", carrier, carried, on, kind) end)
        on("player_detached", function(id, to, why) print("detached", id, to, why) end)
        on("player_joined", function(p) print("joined", p.id) end)
        register_command("n", function(_, a)
            if a[1] == "who" then print("who", attached_to(tonumber(a[2])))
            else print("rule", native_carry(a[1] == "on")) end
        end, {restricted = true})
        print("allowed", native_carry())
    "#).unwrap();
    // Another resource that goes on running after the watcher stops.
    let other = root.join("other");
    std::fs::create_dir(&other).unwrap();
    std::fs::write(other.join("resource.toml"), "server_scripts = [\"server.luau\"]\n").unwrap();
    std::fs::write(other.join("server.luau"), "print(\"other up\")\n").unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(&server, root.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    let c = Client::connect(&addr, "carol", Identity::generate().unwrap()).unwrap();
    let (ia, ib, ic) = (joined(&a), joined(&b), joined(&c));
    let said = |line: &str| lines.lock().unwrap().iter().any(|l| l.contains(line));
    assert!(said("allowed true"), "{:?}", lines.lock().unwrap());
    // Until the scripts' thread has taken all three in: a game it takes in
    // after the hold is made gets the hold twice, with everyone and again as
    // a joiner.
    for id in [ia, ib, ic] {
        until("the scripts took everyone in", || said(&format!("joined {id}")));
    }
    // Bob lies dead; Alice picks him up with the game's own carry, once the
    // server has his death: a claim checked before that is refused, and a
    // refused claim is not checked again until it changes.
    b.send_state(PlayerState { seq: 1, health: 0, pos: [1.0, 0.0, 0.0], ..PlayerState::default() });
    until("bob's death reached the server", || server.handle().alive(ib) == Some(false));
    let carry = larp_net::proto::Carry {
        carried: larp_net::proto::Carried::Player(ib),
        offset: [0.2, 0.1, 0.6],
        rotation: [0.0, 0.0, 180.0],
        clip: 0x1122_3344_5566_7788,
        carrier_clip: 0,
    };
    let carrying = PlayerState { seq: 2, health: 150, carry: Some(carry), ..PlayerState::default() };
    a.send_state(carrying);
    let clips = json!(["1122334455667788", "0"]);
    for cl in [&a, &b, &c] {
        assert_eq!(native_in(&wait(cl, 600)).0, [(u64::from(ib), u64::from(ia), clips.clone())]);
    }
    assert!(said(&format!("carry {ia} {ib} true player")), "{:?}", lines.lock().unwrap());
    // The claim itself is the server's: no other game gets it in the state.
    let relayed = c.view().states.get(&ia).map(|(s, _)| *s).expect("alice's state reached carol");
    assert_eq!((relayed.seq, relayed.carry), (2, None));
    r.console(&format!("n who {ib}"));
    assert!(said(&format!("who {ia} native")));
    // A late joiner is told, once in: a join alone can take longer than a
    // fixed wait on a busy machine.
    let d = Client::connect(&addr, "dave", Identity::generate().unwrap()).unwrap();
    let told = wait_until(&d, |e| !native_in(std::slice::from_ref(e)).0.is_empty());
    assert_eq!(native_in(&told).0.len(), 1);
    // States go on with the same claim: nothing new.
    a.send_state(PlayerState { seq: 3, ..carrying });
    assert!(native_in(&wait(&c, 300)).0.is_empty());
    // Put down: everyone lets go, the scripts hear why.
    a.send_state(PlayerState { seq: 4, health: 150, ..PlayerState::default() });
    for cl in [&a, &b, &c, &d] {
        assert_eq!(native_in(&wait(cl, 600)).1, [u64::from(ib)]);
    }
    assert!(said(&format!("detached {ib} {ia} put_down")) && said(&format!("carry {ia} {ib} false player")), "{:?}", lines.lock().unwrap());
    // Forbidden: every game is told, and a claim is no longer mirrored.
    r.console("n off");
    assert!(said("rule false"));
    for cl in [&a, &b, &c, &d] {
        assert_eq!(native_in(&wait(cl, 400)).2, [false]);
    }
    a.send_state(PlayerState { seq: 5, ..carrying });
    assert!(native_in(&wait(&c, 500)).0.is_empty());
    // Its stop allows it again; the carry still claimed is held again.
    assert!(r.console("stop watcher").contains("watcher"));
    let (held, _, rule) = native_in(&wait(&c, 600));
    assert_eq!((held.len(), rule), (1, vec![true]));
    // The carrier leaves: let go.
    a.close();
    assert_eq!(native_in(&wait(&c, 800)).1, [u64::from(ib)]);
    b.close();
    c.close();
    d.close();
    drop(r);
    drop(own);
}

/// `wanted = false` in a manifest: no wanted levels while that resource runs,
/// though the host left them on. A manifest without the line changes nothing.
#[test]
fn a_resource_manifest_turns_wanted_levels_off_while_it_runs() {
    let root = std::env::temp_dir().join(format!("sixm-no-wanted-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (name, manifest) in [("calm", "wanted = false\nserver_scripts = [\"s.luau\"]\n"), ("usual", "server_scripts = [\"s.luau\"]\n")] {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("resource.toml"), manifest).unwrap();
        std::fs::write(dir.join("s.luau"), "").unwrap();
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let r = Resources::start(&server, root.clone(), Admins::default(), |_| {});
    let addr = server.addr.to_string();
    let wanted = |name: &str| {
        let c = Client::connect(&addr, name, Identity::generate().unwrap()).unwrap();
        until("the welcome", || c.view().id.is_some() && c.view().world.is_some());
        c.view().world.unwrap().0.effective_wanted()
    };
    until("the resources start", || r.console("resources").contains("usual : running"));
    assert!(!wanted("one"), "calm runs: {}", r.console("resources"));
    assert!(r.console("stop usual").contains("stopped"));
    assert!(!wanted("two"), "another resource stopping changes nothing");
    assert!(r.console("stop calm").contains("stopped"));
    assert!(wanted("three"), "calm stopped: the host's setting again");
    assert!(r.console("start calm").contains("started"));
    assert!(!wanted("four"));
    assert!(toml::from_str::<Manifest>("wanted = 0").is_err());
    let _ = std::fs::remove_dir_all(&root);
}

/// An area resource in `dir`: a named slab placed at `x`.
pub(super) fn area_resource(dir: &std::path::Path, x: i32) {
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::create_dir_all(dir.join("models")).unwrap();
    std::fs::write(dir.join("resource.toml"),
        "maps = [\"maps/a.map.json\"]\nmodels = [\"models/slab.model.json\"]\narea = true\n").unwrap();
    std::fs::write(dir.join("models/slab.model.json"), r#"{"version":1,"name":"slab","parts":[
        {"corners":[[0,0,0,0,0,1],[4,0,0,0,0,1],[4,4,0,0,0,1]],"faces":[[0,1,2]]}]}"#).unwrap();
    std::fs::write(dir.join("maps/a.map.json"), format!(r#"{{"version":1,"objects":[
        {{"model":"slab","pos":[{x},0,0],"rotation":[0,0,0],"distance":50,"solid":true,"frozen":true}}]}}"#)).unwrap();
}

/// A resource's client files are built once: the next start (a server restart) takes them from
/// the cache while its files are unchanged, and builds them again once one changes.
#[test]
fn built_client_files_are_kept_until_a_file_changes() {
    let root = std::env::temp_dir().join(format!("sixm-bundle-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("city_1");
    area_resource(&dir, 10);
    let cache = root.join(".cache");
    let none = BTreeMap::new();
    let first = prepare("city_1", &dir, &none, &[], Some(&cache)).unwrap();
    assert!(!first.cached);
    assert!(first.built.area.is_some(), "an area resource's area is kept too");
    let again = prepare("city_1", &dir, &none, &[], Some(&cache)).unwrap();
    assert!(again.cached, "unchanged: taken as built");
    assert_eq!(again.built.bundle, first.built.bundle);
    assert_eq!(again.built.area, first.built.area);
    assert_eq!(again.built.picks, first.built.picks);
    // Another public setting or a changed file: built again.
    let set = BTreeMap::from([("a".to_owned(), "b".to_owned())]);
    assert!(!prepare("city_1", &dir, &set, &[], Some(&cache)).unwrap().cached);
    area_resource(&dir, 1000);
    let changed = prepare("city_1", &dir, &none, &[], Some(&cache)).unwrap();
    assert!(!changed.cached);
    assert_ne!(changed.built.bundle.hash, first.built.bundle.hash);
    // A cache that can't be read is never taken.
    std::fs::write(cache.join("city_1.json"), "{not json").unwrap();
    assert!(!prepare("city_1", &dir, &none, &[], Some(&cache)).unwrap().cached);
    // What the scripts write while running doesn't count.
    let key = cache_key(&dir, &none, &[]).unwrap();
    std::fs::write(dir.join("store.json"), "{}").unwrap();
    assert_eq!(cache_key(&dir, &none, &[]).unwrap(), key);
    let _ = std::fs::remove_dir_all(&root);
}

/// A server starting many slow area resources lets a player in while it does (they get each one
/// as it starts), where before every start came first and the join timed out. A resource with
/// scripts runs before anyone is let in: it may decide who comes in.
#[test]
fn a_player_joins_while_the_resources_still_start() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let dir = std::env::temp_dir().join(format!("sixm-slow-start-{}-{}", std::process::id(), server.addr.port()));
    let _ = std::fs::remove_dir_all(&dir);
    // 40 area parts of 300 ms each to start: 12 s, past the 8 s a join waits for its answer. They
    // sort before the gate, which still starts first.
    for i in 0..40 {
        area_resource(&dir.join(format!("slowstart_{i:02}")), i * 100);
    }
    let gate = dir.join("zz_gate");
    std::fs::create_dir_all(&gate).unwrap();
    std::fs::write(gate.join("resource.toml"), "server_scripts = [\"s.luau\"]\n").unwrap();
    std::fs::write(gate.join("s.luau"),
        "on('player_connecting', function(p) if p.name == 'mallory' then return false, 'not on the list' end end)").unwrap();
    let lines = Arc::new(Mutex::new(Vec::new()));
    let l = lines.clone();
    let host = Resources::start(&server, dir.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let addr = server.addr.to_string();
    let outcome = |c: &Client, got: &mut Vec<Event>| {
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            for e in c.events() {
                if let Event::Refused(why) = &e {
                    return Err(why.clone());
                }
                got.push(e);
            }
            if c.view().id.is_some() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err("no answer".to_owned())
    };
    let mut got = Vec::new();
    let mallory = Client::connect(&addr, "mallory", Identity::generate().unwrap()).unwrap();
    assert_eq!(outcome(&mallory, &mut got), Err("not on the list".to_owned()), "the gate ran first");
    let began = Instant::now();
    let early = Client::connect(&addr, "early", Identity::generate().unwrap()).unwrap();
    assert_eq!(outcome(&early, &mut got), Ok(()));
    assert!(began.elapsed() < Duration::from_secs(5), "let in at once, not after every start: {:?}", began.elapsed());
    let until = Instant::now() + Duration::from_secs(30);
    while Instant::now() < until && !got.iter().any(|e| matches!(e, Event::Started(r) if r.name == "slowstart_39")) {
        got.extend(wait(&early, 50));
    }
    assert!(got.iter().any(|e| matches!(e, Event::Started(r) if r.name == "slowstart_39")), "given the last one as it started");
    let said = lines.lock().unwrap().join("\n");
    assert!(said.contains("resources: 41 started in"), "{said}");
    drop((mallory, early));
    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server stopped while its resources still start: those that run hear what came before the
/// stop, such as the notice they save on, and only then does it end.
#[test]
fn a_stop_while_resources_start_comes_after_what_was_sent_before_it() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let dir = std::env::temp_dir().join(format!("sixm-stop-start-{}-{}", std::process::id(), server.addr.port()));
    let _ = std::fs::remove_dir_all(&dir);
    for i in 0..20 {
        area_resource(&dir.join(format!("slowstart_{i:02}")), i * 100);
    }
    let saver = dir.join("saver");
    std::fs::create_dir_all(&saver).unwrap();
    std::fs::write(saver.join("resource.toml"), "server_scripts = [\"s.luau\"]\n").unwrap();
    std::fs::write(saver.join("s.luau"), "on('test:stopping', function() print('saved') end)").unwrap();
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let host = Resources::start(&server, dir.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let said = |what: &str| lines.lock().unwrap().iter().any(|l| l.contains(what));
    let until = Instant::now() + Duration::from_secs(10);
    while !said("saver") && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    // Kept for after the starts, so nobody has heard it yet.
    assert!(!host.announce("test:stopping", vec![], Duration::ZERO));
    assert!(host.settle(Duration::from_secs(10)));
    let all = lines.lock().unwrap().join("\n");
    assert!(!all.contains("slowstart_19"), "stopped while they still started: {all}");
    assert!(all.contains("[saver] saved"), "{all}");
    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}

/// An area resource in `dir` past what goes in a message of its own ([`larp_net::proto::MAX_INLINE_BUNDLE`]):
/// `rows` slabs placed from `x`.
fn big_area_resource(dir: &std::path::Path, x: i32, rows: usize) {
    area_resource(dir, x);
    let objects: Vec<String> = (0..rows).map(|i| format!(
        r#"{{"model":"slab","pos":[{},{},0],"rotation":[0,0,0],"distance":50,"solid":true,"frozen":true}}"#,
        x + (i % 100) as i32, (i / 100) as i32)).collect();
    std::fs::write(dir.join("maps/a.map.json"), format!(r#"{{"version":1,"objects":[{}]}}"#, objects.join(","))).unwrap();
}

/// Every set of `name`'s client files a game may get, as built from `dir`.
pub(super) fn every_variant(name: &str, dir: &std::path::Path) -> Vec<Bundle> {
    let p = prepare(name, dir, &BTreeMap::new(), &[], None).unwrap();
    let Variants { inline, levelless, legacy, keyless } = p.variants.unwrap();
    std::iter::once(p.built.bundle).chain([inline, levelless, legacy, keyless].into_iter().flatten()).collect()
}

/// Kept files read back as the very bytes a bundle message has, and a file changed on disk since
/// is never sent; without a folder they stay in memory, said once.
#[test]
fn kept_files_are_the_bundle_as_sent_and_a_changed_one_is_refused() {
    let root = std::env::temp_dir().join(format!("sixm-held-unit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("city_2");
    area_resource(&dir, 10);
    let held = HeldFiles::at((root.join("held"), true));
    let said = RefCell::new(Vec::new());
    let say = |l: String| said.borrow_mut().push(l);
    let mut files = Vec::new();
    for (i, b) in every_variant("city_2", &dir).into_iter().enumerate() {
        let wire = serde_json::to_vec(&b).unwrap();
        let (h, at) = held.keep(b.clone(), &format!("v{i}"), &say);
        let Held::Kept(k) = h else { panic!("kept on disk") };
        assert_eq!((k.name.as_str(), k.hash.as_str(), k.size), (b.name.as_str(), b.hash.as_str(), b.size()));
        let body = (k.body)().unwrap();
        assert_eq!(body, wire, "byte for byte what is sent");
        let back: Bundle = serde_json::from_slice(&body).unwrap();
        assert!(back.is_whole() && back == b);
        files.push((at.unwrap(), k));
    }
    assert!(said.borrow().is_empty());
    // A file changed on disk is noticed, not sent.
    let (at, k) = &files[0];
    let mut bytes = std::fs::read(at).unwrap();
    let last = bytes.len() - 2;
    bytes[last] ^= 1;
    std::fs::write(at, &bytes).unwrap();
    assert!((k.body)().unwrap_err().contains("changed on disk"));
    std::fs::remove_file(at).unwrap();
    assert!((k.body)().is_err());
    // A restart keeps its own files only; a stop keeps none.
    let keep = vec![files[1].0.clone()];
    held.clear("city_2", &keep);
    assert!(files[1].0.exists() && files.iter().skip(2).all(|(at, _)| !at.exists()));
    held.clear("city_2", &[]);
    assert!(!files[1].0.exists());
    // No folder: in memory, said once.
    let none = HeldFiles { dir: Err("no folder".into()), own: false, told: Default::default(), lock: None };
    let b = every_variant("city_2", &dir).remove(0);
    assert!(matches!(none.keep(b.clone(), "main", &say), (Held::Here(h), None) if h == b));
    assert!(matches!(none.keep(b, "inline", &say), (Held::Here(_), None)));
    assert_eq!(said.borrow().len(), 1, "{:?}", said.borrow());
    drop(held);
    assert!(!root.join("held").exists(), "a test's own folder goes with it");
    let _ = std::fs::remove_dir_all(&root);
}

/// Two server processes on one resource folder share its cache: each keeps its files in its own
/// folder, so one starting, clearing or stopping never removes the other's. What a process that
/// ended without tidying left is removed by the next one to start.
#[test]
fn servers_sharing_a_cache_never_remove_each_others_kept_files() {
    let root = std::env::temp_dir().join(format!("sixm-held-shared-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("city_3");
    area_resource(&dir, 4);
    let cache = root.join("cache");
    let say = |_: String| {};
    let a = HeldFiles::shared(&cache, "100-1");
    let b0 = every_variant("city_3", &dir).remove(0);
    let (Held::Kept(ka), Some(at_a)) = a.keep(b0.clone(), "main", &say) else { panic!("kept on disk") };
    // A second server starts on the same folder: the first's file stays, and reads.
    let b = HeldFiles::shared(&cache, "200-2");
    assert!(at_a.exists(), "a second server's start emptied the first's files");
    let (Held::Kept(kb), Some(at_b)) = b.keep(b0.clone(), "main", &say) else { panic!("kept on disk") };
    assert_ne!(at_a, at_b);
    // The second stops the resource (or restarts it): only its own file goes.
    b.clear("city_3", &[]);
    assert!(!at_b.exists() && at_a.exists());
    assert!((kb.body)().is_err());
    assert_eq!((ka.body)().unwrap(), serde_json::to_vec(&b0).unwrap());
    // The second ends: the first's files are still there.
    drop(b);
    assert!(!cache.join("200-2").exists() && !cache.join("200-2.lock").exists());
    assert!(at_a.exists());
    // A process that ended without tidying (its lock not held): the next server to start removes
    // its folder, never a running one's, and leaves anything else in the cache alone.
    std::fs::create_dir_all(cache.join("300-3")).unwrap();
    std::fs::write(cache.join("300-3").join("city_3.main.x.json"), b"{}").unwrap();
    std::fs::write(cache.join("300-3.lock"), b"").unwrap();
    std::fs::write(cache.join("stray.json"), b"{}").unwrap();
    let c = HeldFiles::shared(&cache, "400-4");
    assert!(!cache.join("300-3").exists() && !cache.join("300-3.lock").exists());
    assert!(cache.join("stray.json").exists(), "only lock-proven folders are swept");
    assert!(at_a.exists(), "a running server's folder is never swept");
    drop(c);
    drop(a);
    assert!(!cache.join("100-1").exists());
    let _ = std::fs::remove_dir_all(&root);
}

/// Old and new servers on one resource folder (a rolling upgrade): the old one keeps loose files
/// in `.cache/held` and empties all of it when it starts; a new one keeps its own in `held-v2`.
/// Neither start removes the other's files, in either order.
#[test]
fn old_and_new_servers_on_one_cache_keep_their_own_files() {
    let root = std::env::temp_dir().join(format!("sixm-held-mixed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("city_4");
    area_resource(&dir, 4);
    let cache = root.join(".cache");
    let old_root = cache.join("held");
    let say = |_: String| {};
    let b0 = every_variant("city_4", &dir).remove(0);
    // An old server runs: its loose files in `held`.
    std::fs::create_dir_all(&old_root).unwrap();
    let old_file = old_root.join("city_4.main.0123456789abcdef.json");
    std::fs::write(&old_file, b"{}").unwrap();
    // A new server starts beside it: the old server's files survive.
    let new = HeldFiles::shared(&cache.join(HELD_CACHE), "500-5");
    assert!(old_file.exists(), "a new server's start removed an old server's file");
    let (Held::Kept(k), Some(at)) = new.keep(b0.clone(), "main", &say) else { panic!("kept on disk") };
    assert!(!at.starts_with(&old_root), "kept outside the old servers' folder");
    // An old server starts now and empties all of `held`, as it does: the new one still serves.
    let _ = std::fs::remove_dir_all(&old_root);
    assert!(at.exists());
    assert_eq!((k.body)().unwrap(), serde_json::to_vec(&b0).unwrap());
    drop(new);
    let _ = std::fs::remove_dir_all(&root);
}

/// Area resources' client files aren't held in memory once they run (other resources' are), and
/// a game asking for one gets the same files and hash as when they were: a big one on a stream
/// of its own, a small one in a message. A changed file, restarted, brings its new files.
#[test]
fn area_resources_files_are_kept_on_disk_and_sent_as_before() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let dir = std::env::temp_dir().join(format!("sixm-held-areas-{}-{}", std::process::id(), server.addr.port()));
    let _ = std::fs::remove_dir_all(&dir);
    big_area_resource(&dir.join("city_big"), 0, 9000);
    area_resource(&dir.join("city_small"), 5000);
    let ui = dir.join("plain");
    std::fs::create_dir_all(&ui).unwrap();
    std::fs::write(ui.join("resource.toml"), "client_scripts = [\"client.luau\"]\n").unwrap();
    std::fs::write(ui.join("client.luau"), "print('hello')").unwrap();
    let lines = Arc::new(Mutex::new(Vec::new()));
    let l = lines.clone();
    let host = Resources::start(&server, dir.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let handle = server.handle();
    let running = |names: &[&str]| {
        let until = Instant::now() + Duration::from_secs(30);
        while Instant::now() < until {
            let refs = handle.resources();
            if names.iter().all(|n| refs.iter().any(|r| r.name == *n)) { return refs; }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("not all running: {}", lines.lock().unwrap().join("\n"));
    };
    running(&["city_big", "city_small", "plain"]);
    let big = every_variant("city_big", &dir.join("city_big"));
    assert!(big[0].size() > larp_net::proto::MAX_INLINE_BUNDLE, "{}", big[0].size());
    assert_eq!(handle.resource_bytes_in_memory("city_big"), 0, "an area resource's files are on disk");
    assert_eq!(handle.resource_bytes_in_memory("city_small"), 0);
    assert!(handle.resource_bytes_in_memory("plain") > 0, "other resources stay in memory");
    let fetched = |c: &Client, name: &str| -> Bundle {
        c.fetch(name);
        let got = bundle_events(c, name);
        got.into_iter().find_map(|e| match e { Event::Bundle(b) if b.name == name => Some(b), _ => None })
            .unwrap_or_else(|| panic!("{name} came: {}", lines.lock().unwrap().join("\n")))
    };
    // An older game (its keyless files, small enough for a message) and one of today (all of
    // them, on a stream of their own).
    let cache = dir.with_extension("game-cache");
    let a = Client::connect(&server.addr.to_string(), "alice", Identity::generate().unwrap()).unwrap();
    let b = Client::connect_game_with_model_keys(&server.addr.to_string(), "bob", Identity::generate().unwrap(),
        None, None, false, cache, true).unwrap();
    joined(&a);
    joined(&b);
    let mut kinds = Vec::new();
    for c in [&a, &b] {
        for (name, built) in [("city_big", big.clone()), ("city_small", every_variant("city_small", &dir.join("city_small")))] {
            let told = handle.resources().into_iter().find(|r| r.name == name).unwrap();
            let got = fetched(c, name);
            assert!(got.is_whole());
            let at = built.iter().position(|v| *v == got);
            assert!(at.is_some(), "{name}: one of its own sets of files, unchanged");
            assert!(built.iter().any(|v| v.hash == told.hash), "{name}: told the hash it had");
            if name == "city_big" { kinds.push(at.unwrap()); }
        }
    }
    assert!(big[kinds[1]].size() > larp_net::proto::MAX_INLINE_BUNDLE, "today's game took the big files");
    // A changed file: started again, its new files are sent, and its earlier ones are gone.
    big_area_resource(&dir.join("city_big"), 100, 9000);
    let said = host.console("restart city_big");
    assert!(said.contains("restarted"), "{said}");
    let again = every_variant("city_big", &dir.join("city_big"));
    assert_ne!(again[0].hash, big[0].hash);
    assert_eq!(handle.resource_bytes_in_memory("city_big"), 0);
    for (c, kind) in [&a, &b].into_iter().zip(kinds) {
        assert_eq!(Some(&fetched(c, "city_big")), again.get(kind), "the new files of the set it had");
    }
    assert!(host.console("stop city_big").contains("stopped"));
    drop((a, b));
    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(dir.with_extension("game-cache"));
}

/// Resources in `dir` with `permissions.txt`'s rules `text` (none saved).
fn with_permissions(server: &larp_net::server::Server, dir: PathBuf, admins: Admins, text: &str) -> (Resources, crate::permissions::Shared) {
    let (rules, warnings) = crate::permissions::Permissions::parse(text, "permissions.txt");
    assert!(warnings.is_empty(), "{warnings:?}");
    let shared: crate::permissions::Shared = Arc::new(RwLock::new(rules));
    let resources = Resources::with_permissions(
        crate::database::Engine::new(data_beside(&dir), Default::default()),
        Default::default(),
        server,
        dir,
        (admins, shared.clone()),
        Default::default(),
        false,
        |l| eprintln!("{l}"),
    );
    (resources, shared)
}

fn noticed(c: &Client, text: &str) {
    until(text, || c.events().iter().any(|e| matches!(e, Event::Notice(t) if t.contains(text))));
}

/// A restricted command is open to whoever permissions.txt allows
/// `command.<name>`, and only them; scripts read the same rules.
#[test]
fn permissions_open_a_restricted_command_to_a_moderator() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(start(ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), ..Default::default() }, |_| {})).unwrap();
    server.set_world(|w| w.empty_world = true);
    let root = std::env::temp_dir().join(format!("sixm-permissions-gate-{}-{}", std::process::id(), server.addr.port()));
    let dir = root.join("resources");
    std::fs::create_dir_all(dir.join("staff")).unwrap();
    std::fs::write(dir.join("staff/resource.toml"), r#"server_scripts = ["server.luau"]"#).unwrap();
    std::fs::write(dir.join("staff/server.luau"), r#"
        register_command("kick", function(src) notice(src, "kick ran") end, {restricted = true})
        register_command("ban", function(src) notice(src, "ban ran") end, {restricted = true})
        register_command("ask", function(src, args)
            notice(src, "asked " .. tostring(permission.allowed(src, args[1])) .. " " .. tostring(permission.principal_allowed("group.mod", args[1]))
                .. " " .. tostring(permission.allowed(0, args[1])) .. " " .. tostring(permission.allowed(src, "bad object!")))
        end)
    "#).unwrap();
    let moderator = Identity::generate().unwrap();
    let key = moderator.public_hex();
    let admins = Admins::default();
    let (resources, shared) = with_permissions(&server, dir, admins.clone(), "");
    let a = Client::connect(&server.addr.to_string(), "mod", moderator).unwrap();
    // No rules: as without permissions.txt, only an admin may.
    a.command("kick");
    noticed(&a, "/kick: only an admin may");
    a.command("ask command.kick");
    noticed(&a, "asked false false true false");
    // Given /kick at the console: in force at once.
    assert!(resources.console("add_ace group.mod command.kick allow").contains("add_ace group.mod command.kick allow"));
    // By their number, saved as their key.
    until("a number", || a.view().id.is_some());
    let said = resources.console(&format!("add_principal #{} group.mod", a.view().id.unwrap()));
    assert!(said.contains(&format!("add_principal identifier.{key} group.mod")), "{said}");
    assert!(resources.console(&format!("test_ace identifier.{key} command.kick")).contains("allowed"));
    // By number: as the game decides it, with what everyone may and what an admin has.
    let id = a.view().id.unwrap();
    assert!(resources.console(&format!("test_ace #{id} command.kick")).contains("allowed, by"));
    assert!(resources.console("add_ace builtin.everyone command.say allow").contains("command.say"));
    assert!(resources.console(&format!("test_ace #{id} command.say")).contains("builtin.everyone"));
    assert!(resources.console(&format!("test_ace #{id} command.ban")).contains("denied (no rule matches)"));
    admins.write().unwrap().insert(key.clone());
    let said = resources.console(&format!("test_ace #{id} command.ban"));
    assert!(said.contains(&format!("allowed, by {}", crate::permissions::BUILT_IN)), "{said}");
    admins.write().unwrap().remove(&key);
    a.command("kick");
    noticed(&a, "kick ran");
    a.command("ban");
    noticed(&a, "/ban: only an admin may");
    a.command("ask command.kick");
    noticed(&a, "asked true true true false");
    a.command("ask command.ban");
    noticed(&a, "asked false false true false");
    // A deny at the same level closes the command again.
    shared.write().unwrap().insert(crate::permissions::parse_line("add_ace group.mod command.kick deny").unwrap().unwrap(), "test".into());
    a.command("kick");
    noticed(&a, "/kick: only an admin may");
    drop((a, resources));
    let _ = std::fs::remove_dir_all(root);
}

/// The moderator's /kick goes through the shipped moderation resource: it
/// removes a player, but not an admin, and /ban stays closed.
#[test]
fn a_moderator_kicks_with_the_shipped_moderation() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(start(ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), ..Default::default() }, |_| {})).unwrap();
    let (moderator, boss) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let admins = Admins::default();
    admins.write().unwrap().insert(boss.public_hex());
    let rules = format!("add_ace group.moderator command.kick allow\nadd_principal identifier.{} group.moderator", moderator.public_hex());
    let (_resources, _) = with_permissions(&server, shipped(), admins, &rules);
    let addr = server.addr.to_string();
    let m = Client::connect(&addr, "mod", moderator).unwrap();
    let admin = Client::connect(&addr, "boss", boss).unwrap();
    let p = Client::connect(&addr, "player", Identity::generate().unwrap()).unwrap();
    until("all in", || server.players().len() == 3);
    // The server counts them before their games have read their ids.
    let (admin_id, id) = (joined(&admin), joined(&p));
    // Shown /kick among their suggestions, not /ban.
    until("a moderator's suggestions", || m.events().iter().any(|e| matches!(e,
        Event::Script { name, args } if name == "chat:suggestions"
            && args[0].as_array().unwrap().iter().any(|s| s["name"] == "kick")
            && !args[0].as_array().unwrap().iter().any(|s| s["name"] == "ban"))));
    m.command(&format!("ban #{id} no"));
    noticed(&m, "/ban: only an admin may");
    m.command(&format!("kick #{admin_id} no"));
    noticed(&m, "An admin can only be removed");
    m.command(&format!("kick #{id} rude"));
    until("the player is kicked", || !server.players().iter().any(|p| p.id == id));
    assert!(server.players().iter().any(|p| p.id == admin_id), "the admin stays");
}

/// `@ox_lib/init.lua` is never loaded, even with an ox_lib folder that
/// declares it: sixm answers `lib` itself, and ox_lib's own loader stops the
/// resource at its first line (it asks for Lua 5.4).
#[test]
fn fivem_skips_ox_libs_loader_even_when_ox_lib_is_installed() {
    let root = OwnedTempDir::new("sixm-oxlib-init");
    let ox = root.path().join("[libraries]").join("ox_lib");
    std::fs::create_dir_all(&ox).unwrap();
    std::fs::write(ox.join("fxmanifest.lua"), "fx_version 'cerulean'\ngame 'gta5'\nshared_script 'init.lua'\nfiles { 'init.lua' }\n").unwrap();
    std::fs::write(ox.join("init.lua"), "error('Lua 5.4 must be enabled in the resource manifest!', 2)").unwrap();
    let app = root.path().join("app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(
        app.join("fxmanifest.lua"),
        "fx_version 'cerulean'\ngame 'gta5'\nlua54 'yes'\nshared_scripts { '@ox_lib/init.lua', 'shared.lua' }\nclient_script 'c.lua'\nserver_script 's.lua'\n",
    )
    .unwrap();
    for f in ["shared.lua", "c.lua", "s.lua"] {
        std::fs::write(app.join(f), "").unwrap();
    }
    let (m, _) = fivem::load(&app, "fxmanifest.lua").unwrap();
    assert_eq!(m.client_scripts, ["shared.lua", "c.lua"]);
    assert_eq!(m.server_scripts, ["shared.lua", "s.lua"]);
    // Spelled in other cases, it is the same file.
    std::fs::write(app.join("fxmanifest.lua"), "fx_version 'cerulean'\ngame 'gta5'\nshared_script '@OX_LIB/Init.lua'\nserver_script 's.lua'\n").unwrap();
    let (m, _) = fivem::load(&app, "fxmanifest.lua").unwrap();
    assert_eq!(m.server_scripts, ["s.lua"]);
    // The folder itself isn't run, and says why.
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 4,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let r = Resources::start(
        &server,
        root.path().to_path_buf(),
        Admins::default(),
        |_| {},
    );
    let said = r.console("restart ox_lib");
    assert!(
        said.contains("ox_lib not started: sixm answers ox_lib itself"),
        "{said}"
    );
}

/// A join held by `connecting.hold` in a resource that goes away, by `stop`
/// or by `restart`: the player is let in at once, not left to wait until
/// CONNECTING_WAIT refuses them.
fn held_join_after(action: &str) -> Result<(), String> {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 8,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir =
        std::env::temp_dir().join(format!("sixm-hold-{action}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(dir.join("gate")).unwrap();
    std::fs::write(
        dir.join("gate/resource.toml"),
        r#"server_scripts = ["server.luau"]"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("gate/server.luau"),
        r#"on("player_connecting", function(p)
            connecting.hold(p)
            print("held " .. p.name)
        end)"#,
    )
    .unwrap();
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let host = Resources::start(&server, dir.clone(), Admins::default(), move |line| {
        l.lock().unwrap().push(line)
    });
    let bob = Client::connect(
        &server.addr.to_string(),
        "bob",
        Identity::generate().unwrap(),
    )
    .unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while !lines.lock().unwrap().iter().any(|l| l.contains("held bob")) {
        assert!(
            Instant::now() < until,
            "bob never reached the gate: {:?}",
            lines.lock().unwrap()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let said = host.console(&format!("{action} gate"));
    assert!(said.contains("gate"), "{said}");
    // Well under CONNECTING_WAIT (8 s): the holder is gone either way.
    let until = Instant::now() + Duration::from_secs(3);
    let outcome = loop {
        if let Some(why) = bob.events().into_iter().find_map(|e| {
            if let Event::Refused(why) = e {
                Some(why)
            } else {
                None
            }
        }) {
            break Err(format!("refused: {why}"));
        }
        if bob.view().id.is_some() {
            break Ok(());
        }
        if Instant::now() >= until {
            break Err("still held 3 s after the holding copy went away".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    drop((bob, host));
    let _ = std::fs::remove_dir_all(&dir);
    outcome
}

#[test]
fn a_stopped_holder_lets_the_join_in() {
    assert_eq!(held_join_after("stop"), Ok(()));
}

#[test]
fn a_restarted_holder_lets_the_join_in() {
    assert_eq!(held_join_after("restart"), Ok(()));
}

/// A resource that holds a join while it loads and then fails to start
/// holds no one: it never ran.
#[test]
fn a_failed_start_holds_no_join() {
    failed_holder(false);
}

#[test]
fn a_failed_replacement_holds_no_join() {
    failed_holder(true);
}

fn failed_holder(replace: bool) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 8,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("sixm-hold-failed-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(dir.join("gate")).unwrap();
    std::fs::write(
        dir.join("gate/resource.toml"),
        r#"server_scripts = ["server.luau"]"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("gate/server.luau"),
        r#"on("player_connecting", function(p) connecting.hold(p) print("held " .. p.join) end)"#,
    )
    .unwrap();
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let host = Resources::start(&server, dir.clone(), Admins::default(), move |line| {
        l.lock().unwrap().push(line)
    });
    let bob = Client::connect(
        &server.addr.to_string(),
        "bob",
        Identity::generate().unwrap(),
    )
    .unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    let join = loop {
        if let Some(n) = lines
            .lock()
            .unwrap()
            .iter()
            .find_map(|l| l.split("held ").nth(1).map(str::to_owned))
        {
            break n;
        }
        assert!(
            Instant::now() < until,
            "bob never reached the gate: {:?}",
            lines.lock().unwrap()
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    std::fs::create_dir_all(dir.join("broken")).unwrap();
    std::fs::write(
        dir.join("broken/resource.toml"),
        r#"server_scripts = ["server.luau"]"#,
    )
    .unwrap();
    if replace {
        // The old copy never held this join. Only the failing copy does.
        std::fs::write(dir.join("broken/server.luau"), "-- running").unwrap();
        let said = host.console("start broken");
        assert!(
            said.contains("started") && !said.contains("not started"),
            "{said}"
        );
    }
    std::fs::write(
        dir.join("broken/server.luau"),
        format!("connecting.hold({join})\nerror(\"broken on purpose\")"),
    )
    .unwrap();
    let said = host.console(if replace {
        "restart broken"
    } else {
        "start broken"
    });
    assert!(said.contains("broken not started"), "{said}");
    // The gate lets go: nobody else may still hold bob.
    let said = host.console("stop gate");
    assert!(said.contains("gate stopped"), "{said}");
    let until = Instant::now() + Duration::from_secs(3);
    let outcome = loop {
        if bob.view().id.is_some() {
            break Ok(());
        }
        if Instant::now() >= until {
            break Err("still held by a resource that never started");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    drop((bob, host));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(outcome, Ok(()));
}

/// The names `net.emit` refuses as the server's own are one open set: every row here
/// is refused with its hint, and a name nobody owns still goes out.
#[test]
fn own_event_tests() {
    let refused: [(&str, &str); 20] = [
        (player_data::EVENT, "use player_data.set"),
        (npcs::EVENT, "use npc.create"),
        (world_peds::EVENT, "use world_ped.create"),
        (fire::EVENT, "use fire.start"),
        (larp_net::world_sync::EVENT, "use world sync"),
        (larp_net::world_sync::READY, "use world sync"),
        (larp_net::boarding::READY, "vehicle boarding handshake"),
        (larp_net::drive_by::EVENT, "drive-by handshake"),
        (larp_net::drive_by::READY, "drive-by handshake"),
        (world_systems::EVENT, "use world_system.set"),
        (targets::EVENT, "use target.add"),
        (entity_data::EVENT, "use entity_data.set"),
        (state_asks::ANSWER, "the server answers player_data.ask and entity_data.ask"),
        (larp_net::world::SPECTATE_EVENT, "use spectate"),
        (larp_net::blast::EVENT, "explosions in server.toml"),
        (props::EVENT, "use prop.place / prop.remove / prop.clear"),
        (attached::EVENT, "use props.attach"),
        (
            "sixm:stash_bag",
            "the game and the server keep the stolen-goods bag between them",
        ),
        ("sixm:robbery", "scripts hear shop_robbery instead"),
        (
            "sixm:forced_doors",
            "the game and the server tell each other which doors are forced",
        ),
    ];
    for (name, hint) in refused {
        assert_eq!(own_event_hint(name), Some(hint), "{name}");
    }
    for name in ["my_script:hello", "sixm:not_an_event", ""] {
        assert_eq!(own_event_hint(name), None, "{name:?} is free to send");
    }
}

/// NextM: every script of a server folder starts, and what it sends a player is kept for the game's half.
#[test]
fn nextm_trial_scripts_start() {
    let (Some(dir), Some(out)) = (std::env::var_os("NEXTM_TRIAL_RESOURCES"), std::env::var_os("NEXTM_TRIAL_OUT")) else { return };
    let (dir, out) = (PathBuf::from(dir), PathBuf::from(out));
    std::env::set_current_dir(dir.parent().unwrap()).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = log.clone();
    let owner = Identity::generate().unwrap();
    let admins = Admins::default();
    admins.write().unwrap().insert(owner.public_hex());
    let resources = Resources::start(&server, dir, admins, move |line| l.lock().unwrap().push(line));
    let a = Client::connect(&server.addr.to_string(), "tester", owner).unwrap();
    let (mut bundles, until) = (0, Instant::now() + Duration::from_secs(25));
    let mut order = Vec::new();
    while Instant::now() < until {
        for e in a.events() {
            match e {
                Event::Bundle(b) => {
                    std::fs::write(out.join(format!("{}.json", b.name)), serde_json::to_vec(&json!({ "name": b.name, "scripts": b.scripts, "files": b.files })).unwrap()).unwrap();
                    bundles += 1;
                }
                Event::Resources(r) => { order = r.iter().map(|r| r.name.clone()).collect(); for n in &order { a.fetch(n); } }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    std::fs::write(out.join("order.txt"), order.join("\n")).unwrap();
    println!("bundles {bundles}\n{}\n--- log\n{}", resources.console("resources"), log.lock().unwrap().join("\n"));
}
