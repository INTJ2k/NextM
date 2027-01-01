use serde_json::json;
use sixm_script::{Limits, Vm};

#[test]
fn reconnect_only_restores_position_when_the_player_has_moved() {
    let vm = Vm::new("save-test", Limits::CLIENT, |_| {}).unwrap();
    let setup = r#"
        local handler
        local pos = {x=4,y=5,z=6}
        local local_player = true
        local calls = 0
        -- save also listens for save:dress (clothes again after a death).
        net = {on = function(event, cb) if event == "save:restore" then handler = cb end end, emit = function() end}
        teleport = {to = function() calls += 1 end}
        function me() return if local_player then {id=1} else nil end
        function player(id) assert(id == 1); return {pos=pos} end
        function set_interval() end
        function set_timeout() end
    "#;
    let check = r#"
        handler({x=4,y=5,z=6})
        handler({x=4.1,y=5,z=6})
        assert(calls == 0, "already there: no engine teleport")
        handler({x=4,y=5,z=6.5})
        assert(calls == 1, "a different level still restores the position")
        pos = nil
        handler({x=4,y=5,z=6})
        assert(calls == 2, "missing coordinates must not skip a restore")
        local_player = false
        handler({x=4,y=5,z=6})
        assert(calls == 3, "missing local player must not skip a restore")
    "#;
    let script = include_str!("../../../apps/sixm-server/resources/save/client.luau");
    vm.load("save-restore", &format!("{setup}\n{script}\n{check}"))
        .unwrap();
}

/// A run of the server's script, with its store in `dir` and a database of one row, for player 1.
fn server(dir: &std::path::Path) -> Vm {
    server_with(dir, "")
}

/// The same, with `more` run before the script.
fn server_with(dir: &std::path::Path, more: &str) -> Vm {
    let vm = Vm::new("save", Limits::SERVER, |_| {}).unwrap();
    vm.store(dir.join("store.json"), 1 << 20).unwrap();
    vm.load(
        "setup",
        r#"
        heard, wrote, sent = {}, {}, {}
        db = {NULL = {}}
        db.transaction = function(_, done) done(true) end
        db.one = function(_, _, done) done({x = 100, y = 0, z = 5}) end
        db.run = function(sql, values, done) table.insert(wrote, values) done() end
        net = {on = function(name, fn) heard[name] = fn end, emit = function(id, name, data) table.insert(sent, {name, data}) end}
        world = {}
        people = {[1] = {id = 1, key = "abc", zone = 0, pos = {x = 100, y = 0, z = 5}}}
        function player(id) return people[id] end
        function players() return people end
        function set_interval(_, fn) pass = fn end
        function set_timeout(_, fn) later = fn end
        "#,
    )
    .unwrap();
    vm.load("more", more).unwrap();
    vm.load(
        "server.luau",
        include_str!("../../../apps/sixm-server/resources/save/server.luau"),
    )
    .unwrap();
    vm
}

/// Runs `test` with a folder for the store and the script's first run.
fn runs(name: &str, test: impl Fn(&std::path::Path, Vm)) {
    let dir = std::env::temp_dir().join(format!("sixm-save-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let vm = server(&dir);
    vm.fire("resource_started", &[json!("save")]);
    test(&dir, vm);
    sixm_script::store::flush(std::time::Duration::from_secs(10));
    let _ = std::fs::remove_dir_all(&dir);
}

/// As the server restarts a resource: the new run is loaded, then the old one stops.
fn restart(dir: &std::path::Path, old: Vm) -> Vm {
    let new = server(dir);
    assert!(old.stopping().is_empty());
    new.eval("people[1].pos = {x = 4000, y = 0, z = 5} return 1")
        .unwrap();
    assert!(new.fire("resource_started", &[json!("save")]).is_empty());
    new
}

/// `restart save`: the players' games run on and say nothing, so the new run takes on whoever
/// was being saved, wherever they are by now.
#[test]
fn a_restart_goes_on_saving_the_players_already_in() {
    runs("on", |dir, old| {
        old.eval("heard['save:hello'](1) heard['save:look'](1, {ped = false}) return 1")
            .unwrap();
        let mut vm = restart(dir, old);
        for run in 0..2 {
            vm.eval("pass() return 1").unwrap();
            assert_eq!(
                vm.eval("return {#wrote, wrote[1] and wrote[1][2]}")
                    .unwrap(),
                json!([1, 4000]),
                "run {run}"
            );
            // Their game loads the mod again: they stay where they are.
            vm.eval("heard['save:hello'](1) return 1").unwrap();
            assert_eq!(
                vm.eval("local s = sent[#sent] return {s[1], s[2].x == nil}")
                    .unwrap(),
                json!(["save:restore", true])
            );
            // And after another restart.
            vm = restart(dir, vm);
        }
    });
}

#[test]
fn a_hello_during_a_restart_restores_only_the_look_in_either_order() {
    for first in [1, 2] {
        runs(&format!("hello-{first}"), |dir, old| {
            old.eval("heard['save:hello'](1) heard['save:look'](1, {ped = false}) return 1")
                .unwrap();
            let vm = server_with(
                dir,
                "reads = {} db.one = function(_, _, done) table.insert(reads, done) end",
            );
            assert!(old.stopping().is_empty());
            drop(old);
            assert!(vm.fire("resource_started", &[json!("save")]).is_empty());
            vm.eval("people[1].pos.x = 4000 heard['save:hello'](1) return 1")
                .unwrap();
            for i in [first, 3 - first] {
                vm.eval(&format!("reads[{i}]({{x=100, y=0, z=5}}) return 1"))
                    .unwrap();
            }
            assert_eq!(
                vm.eval("pass() return {#sent, sent[1][1], sent[1][2].x == nil, wrote[1][2]}")
                    .unwrap(),
                json!([1, "save:restore", true, 4000])
            );
        });
    }
}

#[test]
fn appearance_changes_during_a_restart_survive_the_pending_read() {
    for (kind, change, expected) in [
        (
            "look",
            "heard['save:look'](1, {ped='CD', preset='02'})",
            json!(["cd", "02"]),
        ),
        ("ped", "heard['save:ped'](1, 'EF')", json!(["ef", false])),
    ] {
        runs(kind, |dir, old| {
            old.eval("heard['save:hello'](1) heard['save:look'](1, {ped='ab'}) return 1")
                .unwrap();
            let vm = server_with(dir, "db.one = function(_, _, done) resume_read = done end");
            assert!(old.stopping().is_empty());
            drop(old);
            assert!(vm.fire("resource_started", &[json!("save")]).is_empty());
            // The client reports a change just once, even when the server is restarting.
            vm.eval("heard['save:look'](1, {ped='aa'}) return 1")
                .unwrap();
            vm.eval(&format!("{change} pass() return 1")).unwrap();
            assert_eq!(vm.eval("return #wrote").unwrap(), json!(0));
            vm.eval("resume_read({x=100, y=0, z=5, ped='ab', preset='01'}) pass() return 1")
                .unwrap();
            assert_eq!(vm.eval("return #wrote").unwrap(), json!(1), "{kind}");
            assert_eq!(
                vm.eval("local row = wrote[1] return {row[5], if row[6] == db.NULL then false else row[6]}")
                    .unwrap(),
                expected
            );
        });
    }
}

#[test]
fn leaving_while_a_restart_loads_cancels_the_pending_save() {
    runs("left", |dir, old| {
        old.eval("heard['save:hello'](1) heard['save:look'](1, {ped = false}) return 1")
            .unwrap();
        let pending = server_with(dir, "db.one = function(_, _, done) resume_read = done end");
        assert!(old.stopping().is_empty());
        drop(old);
        assert!(
            pending
                .fire("resource_started", &[json!("save")])
                .is_empty()
        );
        pending.eval("heard['save:ped'](1, 'ee') return 1").unwrap();
        assert!(pending.fire("player_left", &[json!({"id": 1})]).is_empty());
        // Same id and key on a fresh join, before the game has restored its position.
        pending
            .eval("people[1].pos.x = 4000 resume_read({x=100, y=0, z=5}) pass() return 1")
            .unwrap();
        assert_eq!(pending.eval("return #wrote").unwrap(), json!(0));
        // A new hello on the reused slot gets the stored look.
        pending
            .eval("heard['save:hello'](1) resume_read({x=100, y=0, z=5, ped='bb'}) return 1")
            .unwrap();
        assert_eq!(pending.eval("return sent[1][2].ped").unwrap(), json!("bb"));
        let vm = restart(dir, pending);
        vm.eval("pass() return 1").unwrap();
        assert_eq!(vm.eval("return #wrote").unwrap(), json!(0));
    });
}

#[test]
fn restarting_again_before_the_database_replies_keeps_active_players() {
    runs("twice", |dir, old| {
        old.eval("heard['save:hello'](1) heard['save:look'](1, {ped = false}) return 1")
            .unwrap();
        let pending = server_with(dir, "db.one = function(_, _, done) resume_read = done end");
        assert!(old.stopping().is_empty());
        drop(old);
        assert!(
            pending
                .fire("resource_started", &[json!("save")])
                .is_empty()
        );
        pending
            .eval("heard['save:look'](1, {ped='Cd', preset='02'}) return 1")
            .unwrap();
        assert_eq!(pending.eval("pass() return #wrote").unwrap(), json!(0));
        let vm = restart(dir, pending);
        vm.eval("pass() return 1").unwrap();
        assert_eq!(vm.eval("return #wrote").unwrap(), json!(1));
        assert_eq!(vm.eval("return wrote[1][2]").unwrap(), json!(4000));
        assert_eq!(
            vm.eval("return {wrote[1][5], wrote[1][6]}").unwrap(),
            json!(["cd", "02"])
        );
    });
}

#[test]
fn a_pending_look_follows_the_identity_across_restarts_and_is_consumed_once() {
    runs("identity", |dir, old| {
        old.eval("heard['save:hello'](1) heard['save:look'](1, {ped = false}) return 1")
            .unwrap();
        let pending = server_with(dir, "db.one = function() end");
        assert!(old.stopping().is_empty());
        drop(old);
        assert!(
            pending
                .fire("resource_started", &[json!("save")])
                .is_empty()
        );
        pending.eval("heard['save:ped'](1, 'ef') return 1").unwrap();
        let next = server_with(
            dir,
            r#"
            people[2] = people[1]
            people[2].id = 2
            people[1] = {id=1, key="def", zone=0, pos={x=42, y=0, z=5}}
        "#,
        );
        assert!(pending.stopping().is_empty());
        drop(pending);
        assert!(next.fire("resource_started", &[json!("save")]).is_empty());
        assert_eq!(
            next.eval("pass() return {#wrote, wrote[1][1], wrote[1][5], store.get('pending_looks') == nil}").unwrap(),
            json!([1, "abc", "ef", true])
        );
    });
}

#[test]
fn a_full_stop_discards_the_pending_look_before_the_next_join() {
    runs("stop-look", |dir, old| {
        old.eval("heard['save:hello'](1) heard['save:look'](1, {ped = false}) return 1")
            .unwrap();
        let pending = server_with(dir, "db.one = function() end");
        assert!(old.stopping().is_empty());
        drop(old);
        assert!(
            pending
                .fire("resource_started", &[json!("save")])
                .is_empty()
        );
        pending.eval("heard['save:ped'](1, 'ee') return 1").unwrap();
        assert!(pending.stopping().is_empty());
        drop(pending);
        let fresh = server(dir);
        assert!(fresh.fire("resource_started", &[json!("save")]).is_empty());
        assert_eq!(
            fresh.eval("pass() heard['save:hello'](1) return {#wrote, sent[1][2].ped == nil, store.get('pending_looks') == nil}").unwrap(),
            json!([0, true, true])
        );
    });
}

/// With the database off the records are in the same file as the list: what the old run saved as
/// it stopped stays, though the new one was loaded before that and writes the list after.
#[test]
fn a_restart_without_a_database_keeps_the_last_save() {
    runs("file", |dir, _| {
        let off = |dir| {
            let vm = server_with(
                dir,
                "db.transaction = function(_, done) done(false, 'off') end",
            );
            assert!(vm.fire("resource_started", &[json!("save")]).is_empty());
            vm
        };
        let old = off(dir);
        old.eval("heard['save:hello'](1) heard['save:look'](1, {ped = false}) pass() return 1")
            .unwrap();
        let new = server_with(
            dir,
            "db.transaction = function(_, done) done(false, 'off') end",
        );
        old.eval("people[1].pos = {x = 2000, y = 0, z = 5} heard['save:ped'](1, 'ab12') return 1")
            .unwrap();
        assert!(old.stopping().is_empty());
        assert!(new.fire("resource_started", &[json!("save")]).is_empty());
        assert_eq!(
            new.eval("local r = store.get('abc') return {r.x, r.ped}")
                .unwrap(),
            json!([2000, "ab12"])
        );
        assert_eq!(
            new.eval("return store.get('saving')").unwrap(),
            json!(["abc"])
        );
    });
}

/// A server that ended without a stop leaves the list: a restart later takes nobody on by it.
#[test]
fn a_list_left_by_a_crash_is_not_used_by_a_later_restart() {
    runs("crash", |dir, old| {
        old.eval("heard['save:hello'](1) heard['save:look'](1, {ped = false}) return 1")
            .unwrap();
        drop(old);
        let vm = server_with(dir, "people = {}");
        assert!(vm.fire("resource_started", &[json!("save")]).is_empty());
        // They join again and are still loading in when `restart save` comes.
        vm.eval(
            "people[1] = {id = 1, key = 'abc', zone = 0, pos = {x = 0, y = 0, z = 5}} return 1",
        )
        .unwrap();
        let vm = restart(dir, vm);
        vm.eval("pass() return 1").unwrap();
        assert_eq!(vm.eval("return #wrote").unwrap(), json!(0));
    });
}

/// One whose game has not put them back yet stands where the game starts, near their place or
/// not: that is not saved, and they are still sent to their place.
#[test]
fn a_restart_saves_nobody_who_is_not_back_in_their_place() {
    runs("loading", |dir, old| {
        old.eval("heard['save:hello'](1) return 1").unwrap();
        let vm = restart(dir, old);
        vm.eval("pass() return 1").unwrap();
        assert_eq!(vm.eval("return #wrote").unwrap(), json!(0));
        vm.eval("heard['save:hello'](1) return 1").unwrap();
        assert_eq!(vm.eval("return sent[#sent][2].x").unwrap(), json!(100));
    });
}

/// After a stop the games start their script again and say hello, so nobody is taken on.
#[test]
fn a_start_after_a_stop_waits_for_the_games() {
    runs("stop", |dir, old| {
        old.eval("heard['save:hello'](1) heard['save:look'](1, {ped = false}) return 1")
            .unwrap();
        assert!(old.stopping().is_empty());
        let vm = server(dir);
        vm.fire("resource_started", &[json!("save")]);
        vm.eval("people[1].pos = {x = 4000, y = 0, z = 5} pass() return 1")
            .unwrap();
        assert_eq!(vm.eval("return #wrote").unwrap(), json!(0));
    });
}
