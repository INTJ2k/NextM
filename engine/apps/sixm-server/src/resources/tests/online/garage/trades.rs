use super::*;

// This resource has only the public calls. Never send the tickets to a client.
const SHOP: &str = r#"
local tickets = {}
register_command("shoptest", function(_, args)
    local id, op, slot = tonumber(args[1]), args[2], args[3]
    local function ask(name, ...)
        return call("online", name, id, ...)
    end
    if op == "money" then
        print("money=" .. tostring(ask("balance")))
    elseif op == "fund" then
        assert(ask("pay", 5000, "fixture"))
        print("funding")
    elseif op == "position" then
        local p = player(id)
        if p and p.pos then print("x=" .. tostring(p.pos.x)) end
    elseif op == "together" then
        local second = tonumber(slot)
        local ticket = assert(ask("garage_request", "buy", "akane"))
        local another = assert(call("online", "garage_request", second, "buy", "animus"))
        assert(ask("garage_confirm", ticket) == "pending")
        assert(not ask("garage_request", "sell", "emerus"))
        assert(call("online", "garage_confirm", second, another) == "pending")
        tickets.first, tickets.second = ticket, another
        print("both pending")
    elseif op == "status" then
        local state, why = ask("garage_result", tickets[slot])
        print("state=" .. tostring(state or why))
    elseif op == "confirm" then
        local state, why = ask("garage_confirm", tickets[slot])
        print("state=" .. tostring(state or why))
    elseif op == "remember" then
        store.set(slot, tickets[slot])
        print("saved")
    elseif op == "restore" then
        tickets[slot] = store.get(slot)
        assert(tickets[slot])
        print("loaded")
    else
        local ticket, why = ask("garage_request", op, args[4])
        if not ticket then print("no ticket " .. tostring(why)); return end
        tickets[slot] = ticket
        assert(ask("garage_request", op, args[4]) == ticket)
        if args[5] == "hold" then print("held"); return end
        local state, reason = ask("garage_confirm", ticket)
        if state == "pending" then
            assert(ask("garage_confirm", ticket) == "pending")
            assert(ask("garage_result", ticket) == "pending")
            assert(not ask("garage_request", op, args[4]))
        end
        print("state=" .. tostring(state or reason))
    end
end)
"#;

fn check(ask: &dyn Fn(&str) -> String, id: u32, cmd: &str, expected: &str) {
    let result = ask(&format!("shoptest {id} {cmd}"));
    assert!(
        result.contains(expected),
        "{cmd}: expected {expected}, got {result}"
    );
}

fn settled(ask: &dyn Fn(&str) -> String, id: u32, slot: &str) {
    until("committed receipt", || {
        ask(&format!("shoptest {id} status {slot}")).contains("state=committed")
    });
}

#[test]
fn online_garage_trades_charge_once_and_survive_restart() {
    let dir = fixture(SHOP);
    run_shop(&dir, |_, first, other, ask| {
        let id = first.view().id.unwrap();
        let second = other.view().id.unwrap();
        check(ask, id, "buy bad missing", "Usage: /buy");
        check(ask, id, "buy far furia", "Go to a car dealer");
        ask("dealer remove Temporary");
        check(ask, id, "buy owned emerus", "already own");
        check(ask, second, "sell missing emerus", "don't own");
        check(ask, second, "buy poor furia", "balance");
        check(ask, id, "buy buy1 FURIA hold", "held");
        check(ask, second, "confirm buy1", "unknown");
        check(ask, id, "confirm buy1", "pending");
        settled(ask, id, "buy1");
        check(ask, id, "confirm buy1", "committed");
        check(ask, second, "status buy1", "unknown");
        check(ask, id, "money", "money=6000");
        check(ask, id, "sell sale emerus", "pending");
        settled(ask, id, "sale");
        check(ask, id, "money", "money=23500");
        check(ask, id, "confirm sale", "committed");
        check(ask, id, "remember sale", "saved");
        check(ask, id, "confirm buy1", "unknown");
        check(ask, id, "sell stale furia hold", "held");
        check(ask, id, "remember stale", "saved");
        assert!(sixm_script::store::flush(Duration::from_secs(10)));
    });
    run_shop(&dir, |_, first, other, ask| {
        let id = first.view().id.unwrap();
        check(ask, id, "restore sale", "loaded");
        check(ask, id, "restore stale", "loaded");
        check(ask, id, "confirm stale", "unknown");
        check(ask, id, "confirm sale", "committed");
        check(ask, id, "money", "money=23500");
        check(ask, other.view().id.unwrap(), "money", "money=0");
        first.command("sell furia");
        until("command sale", || {
            ask(&format!("shoptest {id} money")).contains("money=41000")
        });
        first.command("buy furia");
        until("command buy", || {
            ask(&format!("shoptest {id} money")).contains("money=6000")
        });
        check(ask, id, "confirm sale", "committed");
        check(ask, id, "money", "money=6000");
    });
}

#[test]
fn online_garage_failed_trade_rolls_back_wallet_and_cars() {
    let dir = fixture(SHOP);
    run_shop(&dir, |_, first, _, ask| {
        let id = first.view().id.unwrap();
        let db = rusqlite::Connection::open(dir.path().join("data/db/online.db")).unwrap();
        db.execute_batch(
            "CREATE TRIGGER refuse BEFORE DELETE ON cars BEGIN SELECT RAISE(ABORT,'test'); END;",
        )
        .unwrap();
        check(ask, id, "sell failed emerus", "pending");
        until("account unavailable", || {
            ask(&format!("shoptest {id} status failed")).contains("unavailable")
        });
        check(ask, id, "confirm failed", "unavailable");
        let row: (i64, String, i64) = db
            .query_row(
                "SELECT cash,name,paid FROM wallets JOIN cars USING(owner)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(row, (41000, "emerus".into(), 35001));
        let receipts: i64 = db
            .query_row("SELECT count(*) FROM garage_receipts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(receipts, 0);
    });
}

#[test]
fn online_garage_rechecks_dealers_and_expires_offers_on_disconnect() {
    let dir = fixture(SHOP);
    run_shop(&dir, |connect, first, other, ask| {
        let id = first.view().id.unwrap();
        ask("dealer remove Temporary");
        check(ask, id, "buy remote furia hold", "held");
        ask("dealer reset");
        check(ask, id, "confirm remote", "Go to a car dealer");
        check(ask, id, "confirm remote", "unknown");
        check(ask, id, "sell stale emerus hold", "held");
        first.close();
        until("session ended", || {
            ask(&format!("shoptest {id} status stale")).contains("unavailable")
        });
        check(ask, id, "confirm stale", "unavailable");
        let again = connect("first");
        let new_id = again.view().id.unwrap();
        check(ask, new_id, "confirm stale", "unknown");
        check(ask, new_id, "money", "money=41000");
        check(ask, other.view().id.unwrap(), "money", "money=0");
        again.close();
    });
}

#[test]
fn online_garage_capacity_and_price_are_authoritative() {
    let dir = fixture(SHOP);
    run_shop(&dir, |_, first, _, ask| {
        let id = first.view().id.unwrap();
        ask("dealer remove Temporary");
        for name in [
            "akane",
            "animus",
            "arcturus",
            "asterope2",
            "blista2",
            "bogan",
            "buffalo",
            "buffalo6",
            "chavosxs",
        ] {
            check(ask, id, &format!("buy {name} {name}"), "state=pending");
            settled(ask, id, name);
        }
        check(ask, id, "buy full cypher", "garage is full");
        check(ask, id, "money", "money=18500");
    });
}

#[test]
fn online_garage_radius_and_concurrent_owners() {
    let dir = fixture(SHOP);
    run_shop(&dir, |_, first, other, ask| {
        let id = first.view().id.unwrap();
        let second = other.view().id.unwrap();
        let position = |client: &Client, x: f32| {
            let who = client.view().id.unwrap();
            let mut seq = 0;
            until("server position", || {
                seq += 1;
                client.send_state(PlayerState {
                    seq,
                    pos: [x, 2.0, 100.0],
                    ..Default::default()
                });
                ask(&format!("shoptest {who} position")).contains(&format!("x={x}"))
            });
        };
        check(ask, second, "fund", "funding");
        until("funded", || {
            ask(&format!("shoptest {second} money")).contains("money=5000")
        });
        // The override is at (1, 2). Height does not affect the 60 m limit.
        position(&first, 62.0);
        check(ask, id, "buy outside akane", "Go to a car dealer");
        position(&first, 61.0);
        position(&other, 61.0);
        check(ask, id, &format!("together {second}"), "both pending");
        settled(ask, id, "first");
        settled(ask, second, "second");
        check(ask, id, "money", "money=38500");
        check(ask, second, "money", "money=2500");
        check(ask, id, "confirm second", "unknown");
    });
}
