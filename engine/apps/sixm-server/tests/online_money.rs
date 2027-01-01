//! The `wallet` resource: the game's cash and bank kept at the server's
//! balances, and what the game does with them by itself told to the server,
//! with the game stood in for by a wallet that answers as #1064's does and a
//! bank that books our writes on its own time.
use serde_json::{Value as Json, json};
use sixm_script::{Limits, Vm};

const MONEY: &str = include_str!("../resources/wallet/client.luau");

/// `game` is the game's money; `sent` what went to the server; `clock` the
/// time `now()` gives. A bank write waits in `owed` until `land()`, as the
/// game books a transaction later; `game.refuse` makes it never land, and
/// `game.room` caps what a deposit can add.
fn money() -> Vm {
    money_in("owner = 1; wallet.owner = function() return owner end")
}

/// The wallet's script in a game that has `calls` besides the fixture's.
fn money_in(calls: &str) -> Vm {
    let vm = Vm::new("online", Limits::CLIENT, |_| {}).unwrap();
    vm.load(
        "fixture",
        r#"
        game = {cash = 0, bank = 1826122, stash = 0, roam = true, refuse = false, room = nil, cap = nil, owed = nil, deposits = 0}
        sent, nets, events, clock = {}, {}, {}, 0
        function now() return clock end
        net = {
            on = function(name, fn) nets[name] = fn end,
            emit = function(name, a, b, c) table.insert(sent, {name, a, b, c}) end,
        }
        function on(name, fn) events[name] = fn end
        every, hides = {}, {}
        hud = {hide = function(part, on) table.insert(hides, {part, on}) end}
        function set_interval(ms, fn) if ms == 500 then poll = fn else every[ms] = fn end end
        wallet = {
            get = function(b) if game.roam then return game[b] end return nil end,
            add = function(b, d)
                if not game.roam then return nil end
                if b == "cash" then game.cash = math.clamp(game.cash + d, 0, 999999999); return game.cash end
                local after = math.clamp(game.bank + d, 0, 999999999)
                if game.cap and d > 0 then
                    -- The account holds at most `cap`: a part, or nothing.
                    game.deposits += 1
                    after = math.min(after, game.cap)
                    if after <= game.bank then return nil, "the account is full" end
                end
                local take = after - game.bank
                if game.room and take > game.room then take = game.room end
                game.owed = if game.refuse then nil else take
                return after
            end,
        }
        function land() if game.owed then game.bank += game.owed; game.owed = nil end end
        function told() local t = sent; sent = {}; return t end
        function accounts(c, b) nets['wallet:accounts']({cash = c, bank = b}) end
        "#,
    )
    .unwrap();
    vm.load("calls", calls).unwrap();
    vm.load("money.luau", MONEY).unwrap();
    // Its hello on start (see a_late_wallet_asks_for_the_balances).
    vm.eval("told()").unwrap();
    vm
}

#[test]
fn a_late_wallet_asks_for_the_balances() {
    let vm = Vm::new("online", Limits::CLIENT, |_| {}).unwrap();
    vm.load(
        "fixture",
        r#"
        sent = {}
        net = {on = function() end, emit = function(name) table.insert(sent, name) end}
        function on() end
        function set_interval() end
        "#,
    )
    .unwrap();
    vm.load("money.luau", MONEY).unwrap();
    assert_eq!(eval(&vm, "return sent"), json!(["wallet:hello"]));
}

#[test]
fn only_a_move_beside_an_atm_is_told_as_one() {
    let vm = money();
    eval(&vm, "atm = {near = function() return true end}");
    eval(
        &vm,
        "accounts(500, 40000); poll(); land(); clock = 1; poll()",
    );
    eval(&vm, "game.cash -= 5; poll()");
    assert_eq!(
        eval(&vm, "return told()"),
        json!([["wallet:game", -5, 0, "Game"]])
    );
    eval(&vm, "clock = 2; game.cash += 100; game.bank -= 100; poll()");
    assert_eq!(
        eval(&vm, "return told()"),
        json!([["wallet:game", 100, -100, "ATM"]])
    );
}

fn eval(vm: &Vm, code: &str) -> Json {
    vm.eval(code).unwrap()
}

fn state(vm: &Vm) -> Json {
    eval(vm, "return {game.cash, game.bank, #told()}")
}

#[test]
fn the_game_money_follows_the_server_and_its_own_changes_are_told() {
    let vm = money();
    // Nothing is touched before the server's balances.
    eval(&vm, "game.cash = 300; poll()");
    assert_eq!(state(&vm), json!([300, 1826122, 0]));

    // The balances: cash at once, the bank once the game books it; neither told.
    eval(
        &vm,
        "accounts(500, 40000); poll(); land(); clock = 1; poll(); events.money_changed()",
    );
    assert_eq!(state(&vm), json!([500, 40000, 0]));

    // A purchase charged to BuckMe: told, and not put back meanwhile.
    eval(&vm, "game.bank -= 2500; poll(); poll()");
    assert_eq!(
        eval(&vm, "return told()"),
        json!([["wallet:game", 0, -2500, "Game"]])
    );
    assert_eq!(state(&vm), json!([500, 37500, 0]));
    // A small one in cash.
    eval(&vm, "clock = 2; game.cash -= 120; poll()");
    assert_eq!(
        eval(&vm, "return told()"),
        json!([["wallet:game", -120, 0, "Game"]])
    );
    eval(&vm, "accounts(380, 37500); poll()");
    assert_eq!(state(&vm), json!([380, 37500, 0]));

    // An ATM withdrawal: both told, one report; the server books the move.
    eval(&vm, "clock = 3; game.bank -= 1000; game.cash += 1000; poll(); poll()");
    assert_eq!(
        eval(&vm, "return told()"),
        json!([["wallet:game", 1000, -1000, "Game"]])
    );
    assert_eq!(state(&vm), json!([1380, 36500, 0]));

    // Cash put in the stash is still the player's: nothing told.
    eval(&vm, "game.cash -= 200; game.stash += 200; poll(); poll()");
    assert_eq!(
        eval(&vm, "return {game.cash, game.stash, #told()}"),
        json!([1180, 200, 0])
    );

    // The game pays the player; a refusal (lower balances back) takes it out,
    // and that is not told.
    eval(&vm, "clock = 4; game.cash += 900; poll()");
    assert_eq!(
        eval(&vm, "return told()"),
        json!([["wallet:game", 900, 0, "Game"]])
    );
    eval(&vm, "accounts(1380, 36500); poll(); poll()");
    assert_eq!(
        eval(&vm, "return {game.cash + game.stash, game.bank, #told()}"),
        json!([1380, 36500, 0])
    );
}

/// Many small buys in a row: one report each REPORT_S with them added up,
/// well under the server's 30 in 10 s, which drops the rest without a word
/// (the spends would then come back with the next balances, #1400).
#[test]
fn a_new_body_with_no_money_is_not_a_spend() {
    let vm = money();
    eval(
        &vm,
        "accounts(500, 40000); poll(); land(); clock = 1; poll()",
    );
    assert_eq!(state(&vm), json!([500, 40000, 0]));
    // A script's character: an inventory of its own, whose bank takes nothing.
    eval(
        &vm,
        "own = {game.cash, game.bank}; owner = 2; game.cash, game.bank, game.cap = 0, 0, 0
        poll(); events.money_changed(); clock = 9; poll(); poll()",
    );
    assert_eq!(
        state(&vm),
        json!([500, 0, 0]),
        "their cash put in, nothing told"
    );
    // Made again with another look: one more body, one more empty inventory.
    eval(
        &vm,
        "owner = 3; game.cash = 0; poll(); clock = 12; poll(); poll()",
    );
    assert_eq!(state(&vm), json!([500, 0, 0]));
    // What it then spends is told as ever.
    eval(&vm, "clock = 13; game.cash -= 120; poll()");
    assert_eq!(
        eval(&vm, "return told()"),
        json!([["wallet:game", -120, 0, "Game"]])
    );
    // Their own again, with what it held: the server's balances, nothing told.
    eval(
        &vm,
        "clock = 20; owner = 4; game.cash, game.bank, game.cap = own[1], own[2], nil; poll()
        clock = 30; poll(); land(); clock = 40; poll()",
    );
    assert_eq!(state(&vm), json!([380, 40000, 0]));
}

/// Build 198's game has no wallet.owner: its model says the body changed, and
/// the new inventory may come a moment later.
#[test]
fn a_new_body_is_no_spend_in_a_198_game_either() {
    let vm = money_in("skin = {current = function() return body end}");
    eval(
        &vm,
        "accounts(500, 40000); poll(); land(); clock = 1; poll()
        body = '3d45'; poll()
        clock = 2; game.cash, game.bank, game.cap = 0, 0, 0; poll(); events.money_changed()
        clock = 9; poll(); poll()",
    );
    assert_eq!(state(&vm), json!([500, 0, 0]));
    eval(&vm, "clock = 10; game.cash -= 120; poll()");
    assert_eq!(
        eval(&vm, "return told()"),
        json!([["wallet:game", -120, 0, "Game"]])
    );
}

/// The same look made again: only `skin.made` says there is a new body.
#[test]
fn the_same_look_made_again_is_no_spend_in_a_198_game() {
    let vm = money_in(
        "skin = {current = function() return '3d45' end, preset = function() end, made = function() return making end}",
    );
    eval(
        &vm,
        "accounts(500, 40000); poll(); land(); clock = 1; poll()
        making = 'making'; poll(); clock = 9; poll(); poll()
        making = 'made'; game.cash, game.bank, game.cap = 0, 0, 0; poll(); events.money_changed()
        clock = 20; poll(); poll()",
    );
    assert_eq!(state(&vm), json!([500, 0, 0]));
}

#[test]
fn money_that_nobody_can_be_said_to_own_is_not_touched() {
    let vm = money();
    eval(
        &vm,
        "accounts(500, 40000); poll(); land(); clock = 1; poll()
        owner = nil; game.cash = 0; poll(); clock = 5; poll()",
    );
    assert_eq!(state(&vm), json!([0, 40000, 0]));
}

#[test]
fn quick_spends_are_told_together_and_never_put_back() {
    let vm = money();
    eval(&vm, "accounts(5000, 40000); poll(); land(); clock = 1; poll(); told()");
    // 40 buys of $5 in two seconds, each a money_changed of its own.
    eval(
        &vm,
        "for i = 1, 40 do clock += 0.05; game.cash -= 5; events.money_changed() end",
    );
    let sent = eval(&vm, "return told()");
    let reports = sent.as_array().unwrap();
    assert!(reports.len() <= 5, "{} reports in 2 s: {sent}", reports.len());
    // The cash never went back up meanwhile: what wasn't told yet is held.
    assert_eq!(eval(&vm, "return game.cash"), json!(4800));
    // The rest goes on the next look.
    eval(&vm, "clock += 1; poll()");
    let mut all = reports.clone();
    all.extend(eval(&vm, "return told()").as_array().unwrap().iter().cloned());
    let spent: i64 = all.iter().map(|r| r[1].as_i64().unwrap()).sum();
    assert_eq!(spent, -200, "every $5 told once: {all:?}");
    assert!(all.iter().all(|r| r[0] == "wallet:game" && r[2] == 0));
    // The server's balances with all of it booked: nothing changes.
    eval(&vm, "accounts(4800, 40000); clock += 1; poll()");
    assert_eq!(state(&vm), json!([4800, 40000, 0]));
}

#[test]
fn a_bank_write_the_game_books_late_is_not_a_spend() {
    let vm = money();
    eval(&vm, "accounts(0, 5000); poll()");
    // Still the save's bank for a moment: nothing told, nothing written twice.
    eval(&vm, "clock = 1; poll(); poll()");
    assert_eq!(state(&vm), json!([0, 1826122, 0]));
    eval(&vm, "land(); clock = 1.5; poll()");
    assert_eq!(state(&vm), json!([0, 5000, 0]));
    eval(&vm, "game.bank -= 40; poll()");
    assert_eq!(
        eval(&vm, "return told()"),
        json!([["wallet:game", 0, -40, "Game"]])
    );
}

#[test]
fn a_bank_the_game_wont_write_is_left_and_the_server_told() {
    let vm = money();
    eval(
        &vm,
        "game.refuse = true; accounts(0, 5000); poll(); clock = 4; poll()",
    );
    assert_eq!(
        eval(&vm, "return told()"),
        json!([["wallet:stuck", "bank"]])
    );
    // No more writes this session, and no false spend; the game's own
    // changes are still told.
    eval(&vm, "game.refuse = false; clock = 5; poll(); poll()");
    assert_eq!(state(&vm), json!([0, 1826122, 0]));
    eval(&vm, "game.bank -= 300; poll()");
    assert_eq!(
        eval(&vm, "return told()"),
        json!([["wallet:game", 0, -300, "Game"]])
    );
}

#[test]
fn a_deposit_the_account_takes_only_part_of_is_not_a_spend() {
    let vm = money();
    eval(
        &vm,
        "game.bank = 0; game.room = 15000; accounts(0, 100000); poll(); land(); clock = 4; poll()",
    );
    assert_eq!(state(&vm), json!([0, 15000, 0]));
}

#[test]
fn out_of_free_roam_nothing_is_read_written_or_told() {
    let vm = money();
    eval(&vm, "accounts(5000, 0); poll(); told()");
    eval(
        &vm,
        "game.roam = false; game.cash = 77; poll(); accounts(6000, 0); poll()",
    );
    assert_eq!(eval(&vm, "return {game.cash, #told()}"), json!([77, 0]));
    // Back in free roam: what changed while away is not told; the money is
    // set to the balances.
    eval(
        &vm,
        "game.roam = true; poll(); land(); clock = 4; poll(); poll()",
    );
    assert_eq!(state(&vm), json!([6000, 0, 0]));
}

const PUMPS: &str = include_str!("../optional/online/pumps.luau");

/// `pumps.luau` with the game stood in for: `here` is the pump in reach (or
/// nil), `drive` the car's model, `keys` the keys pressed this frame.
fn pumps() -> Vm {
    let vm = Vm::new("online", Limits::CLIENT, |_| {}).unwrap();
    vm.load(
        "fixture",
        r#"
        sent, nets, events, labels, keys, fixed = {}, {}, {}, {}, {}, 0
        here, drive, fuel, health = nil, "3d45", 0.5, {body = 1, parts = 0}
        net = {on = function(n, fn) nets[n] = fn end, emit = function(n, a) table.insert(sent, {n, a}) end}
        function on(n, fn) events[n] = fn end
        function set_interval(_, fn) poll = fn end
        pump = {near = function(r) return here end}
        car = {model = function() return drive end, fuel = function() return fuel end,
            health = function() return health end, repair = function()
                if stuck then return false, stuck end
                fixed += 1; return true
            end}
        label = {set = function(id, s) labels[id] = s.text end, clear = function(id) labels[id] = nil end}
        input = {pressed = function(k) return keys[k] == true end}
        ui = {notify = function() end}
        function frame(k) keys = k or {}; events.tick() end
        "#,
    )
    .unwrap();
    vm.load("pumps.luau", PUMPS).unwrap();
    vm
}

#[test]
fn a_pump_offers_what_the_car_needs_at_the_servers_price() {
    let vm = pumps();
    // No prices yet, or no pump: nothing shows and keys do nothing.
    eval(
        &vm,
        "here = {x = 1, y = 2, z = 3}; poll(); frame({e = true})",
    );
    assert_eq!(
        eval(&vm, "return {labels.pump or false, #sent}"),
        json!([false, 0])
    );
    eval(
        &vm,
        "nets['online:pumps']({fuel = 120, repair = 400}); poll()",
    );
    assert_eq!(eval(&vm, "return labels.pump"), json!("E  Fill up $60"));
    eval(&vm, "health = {body = 0.6, parts = 0}; poll()");
    assert_eq!(
        eval(&vm, "return labels.pump"),
        json!("E  Fill up $60   G  Repair $400")
    );
    eval(&vm, "frame({e = true}); frame({g = true}); frame()");
    assert_eq!(
        eval(&vm, "return sent"),
        json!([["online:pump", "fuel"], ["online:pump", "repair"]])
    );
    // The server's word repairs it; a full, whole car is offered nothing.
    eval(&vm, "nets['online:repair']()");
    assert_eq!(eval(&vm, "return fixed"), json!(1));
    assert_eq!(
        eval(&vm, "return sent[#sent]"),
        json!(["online:repaired", true])
    );
    // A repair the game refuses is told to the server, which pays it back.
    eval(&vm, "stuck = 'Stop first.'; nets['online:repair']()");
    assert_eq!(
        eval(&vm, "return {fixed, sent[#sent]}"),
        json!([1, ["online:repaired", false]])
    );
    // Only what the car needs can be bought, whatever else is offered there,
    // also when it changed since the label was made.
    eval(&vm, "health = {body = 1, parts = 0}; sent = {}; poll()");
    eval(&vm, "frame({g = true})");
    assert_eq!(eval(&vm, "return #sent"), json!(0));
    eval(&vm, "fuel = 1; frame({e = true})");
    assert_eq!(eval(&vm, "return #sent"), json!(0));
    eval(&vm, "fuel = 1; health = {body = 1, parts = 0}; poll()");
    assert_eq!(eval(&vm, "return labels.pump or false"), json!(false));
    // On foot, nothing.
    eval(
        &vm,
        "fuel = 0.2; drive = nil; poll(); sent = {}; frame({e = true})",
    );
    assert_eq!(
        eval(&vm, "return {labels.pump or false, #sent}"),
        json!([false, 0])
    );
}

/// G buys a repair only while the prompt offers one, and the game tells the
/// server whether the repair it paid for happened (#1400).
#[test]
fn a_repair_is_asked_only_when_offered_and_its_outcome_told() {
    let vm = pumps();
    eval(
        &vm,
        "here = {x = 1, y = 2, z = 3}; nets['online:pumps']({fuel = 120, repair = 400}); poll()",
    );
    // A whole car with half a tank: only fuel is offered, G buys nothing.
    assert_eq!(eval(&vm, "return labels.pump"), json!("E  Fill up $60"));
    eval(&vm, "frame({g = true}); frame()");
    assert_eq!(eval(&vm, "return #sent"), json!(0));
    // A full tank on a damaged car: E buys nothing either.
    eval(&vm, "fuel = 1; health = {body = 0.5, parts = 0}; poll(); frame({e = true}); frame({g = true})");
    assert_eq!(eval(&vm, "return sent"), json!([["online:pump", "repair"]]));
    // The repair done: told.
    eval(&vm, "sent = {}; nets['online:repair']()");
    assert_eq!(eval(&vm, "return sent"), json!([["online:repaired", true]]));
    // One the game couldn't do: told as not done, so it's paid back.
    eval(
        &vm,
        "sent = {}; car.repair = function() return false, 'no car' end; nets['online:repair']()",
    );
    assert_eq!(eval(&vm, "return sent"), json!([["online:repaired", false]]));
}

#[test]
fn the_servers_prices_go_on_the_games_shops_and_come_off_again() {
    let vm = money();
    eval(
        &vm,
        r#"
        set = {}
        shop = {price = function(item, price) set[item] = price or "game"; return true end}
        nets['wallet:prices']({["0000aaaa"] = 150, ["0000bbbb"] = 20, ["0000cccc"] = 1.5})
        "#,
    );
    assert_eq!(
        eval(
            &vm,
            "return {set['0000aaaa'], set['0000bbbb'], set['0000cccc'] == nil}"
        ),
        json!([150, 20, true]),
        "a price that isn't whole dollars is left out"
    );
    eval(&vm, r#"nets['wallet:prices']({["0000aaaa"] = 175})"#);
    assert_eq!(
        eval(&vm, "return {set['0000aaaa'], set['0000bbbb']}"),
        json!([175, "game"]),
        "an item no longer listed gets the game's own price back"
    );
}

#[test]
fn prices_changed_in_the_game_are_told_to_the_server() {
    let vm = money();
    eval(
        &vm,
        "found = {}; shop = {changed = function() local f = found; found = {}; return f end}",
    );
    eval(&vm, "every[5000]()");
    assert_eq!(
        eval(&vm, "return told()"),
        json!({}),
        "nothing changed, nothing said"
    );
    eval(&vm, r#"found = {"0000aaaa"}; every[5000]()"#);
    assert_eq!(
        eval(&vm, "return told()"),
        json!([["wallet:prices_changed", ["0000aaaa"]]])
    );
}

#[test]
fn the_money_is_hidden_while_the_saves_bank_comes_down_after_joining() {
    let vm = money();
    // The save's bank (1,826,122) comes down to the account's 14,050.
    eval(&vm, "accounts(0, 14050); poll()");
    assert_eq!(eval(&vm, "return hides"), json!([["cash", true]]));
    eval(&vm, "land(); clock = 1; poll()");
    assert_eq!(
        eval(&vm, "return hides"),
        json!([["cash", true], ["cash", false]]),
        "shown again once the bank is the account's"
    );
    // A take later in play is not hidden.
    eval(&vm, "accounts(0, 10000); poll(); land(); clock = 2; poll()");
    assert_eq!(eval(&vm, "return #hides"), json!(2));
}

#[test]
fn the_money_is_shown_again_when_the_bank_never_comes_down() {
    let vm = money();
    eval(&vm, "game.refuse = true; accounts(0, 14050); poll()");
    eval(&vm, "clock = 4; poll()");
    assert_eq!(
        eval(&vm, "return hides"),
        json!([["cash", true], ["cash", false]]),
        "a bank that takes no write is not hidden for good"
    );
}

#[test]
fn a_full_account_is_not_asked_again_until_something_changes() {
    let vm = money();
    // The account (50,000) is more than the game's bank can hold (15,000).
    eval(
        &vm,
        "game.bank = 0; game.cap = 15000; accounts(0, 50000); poll(); land()",
    );
    eval(&vm, "for i = 1, 10 do clock += 1; poll() end");
    assert_eq!(eval(&vm, "return game.bank"), json!(15000));
    assert_eq!(
        eval(&vm, "return game.deposits"),
        json!(1),
        "one deposit, then no more while nothing changed"
    );
    // A spend makes room: asked again.
    eval(
        &vm,
        "game.bank = 14000; clock += 1; poll(); clock += 1; poll()",
    );
    assert_eq!(eval(&vm, "return game.deposits"), json!(2));
}

#[test]
fn changing_body_mid_drain_resets_the_hud_hide() {
    let vm = money();
    // Initial save drain hides the money HUD.
    eval(&vm, "accounts(0, 14050); poll()");
    assert_eq!(eval(&vm, "return hides"), json!([["cash", true]]));
    // Switching to another body (skin.set / skin.make) mid-drain un-hides the HUD
    // and starts the new body unsettled instead of leaving cash hidden.
    eval(&vm, "owner = 2; game.cash = 0; game.bank = 14050; poll()");
    assert_eq!(
        eval(&vm, "return hides"),
        json!([["cash", true], ["cash", false]]),
        "body switch un-hides the money HUD right away"
    );
    // After the settle window, a new body already at the server balance stays visible.
    eval(&vm, "clock = 5; poll()");
    assert_eq!(eval(&vm, "return #hides"), json!(2));
}
