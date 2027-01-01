use sixm_script::{Limits, Vm};

/// A game's inventory for the client script: a tree of entries with the calls
/// the script makes on it. Entries in `refused` can't be put anywhere.
const GAME: &str = r#"
    local G = {handlers = {}, timeouts = {}, intervals = {}, out = {}, next_id = 0, refused = {}, max = 0, now = 0}
    G.tree, G.car = {}, {}
    function G.new(item, slot, n, inside)
        G.next_id += 1
        return {id = tostring(G.next_id), item = item, slot = slot, n = n, worn = false, carried = false,
            in_trunk = if slot == "7a78c04d" then true else nil,
            inside = inside or {}}
    end
    function G.find(id, at, list)
        for i, e in list or G.tree do
            if e.id == id then return e, list or G.tree, i end
            local f, l, k = G.find(id, nil, e.inside)
            if f then return f, l, k end
        end
        if not list then return G.find(id, nil, G.car) end
        return nil
    end
    net = {on = function(e, cb) G.handlers[e] = cb end,
        emit = function(e, a, b) table.insert(G.out, {e, a, b}) end}
    items = {
        list = function(root)
            local rows = {}
            local function walk(list, depth, parent)
                for _, e in list do
                    table.insert(rows, {root = root, depth = depth, id = e.id, parent = parent, item = e.item,
                        slot = e.slot, n = e.n, worn = e.worn, carried = e.carried, in_trunk = e.in_trunk})
                    walk(e.inside, depth + 1, e.id)
                end
            end
            walk(if root == 10 then G.car else G.tree, 0, nil)
            return rows
        end,
        add_to = function(item, parent, slot, n)
            if G.refused[item] then return nil, "no place" end
            local up = G.find(parent)
            if up.item == "add53a2d" then
                local used = {}
                for _, e in up.inside do used[e.slot] = true end
                if used[slot] or (slot == "42ed18b0" and not used["2a0de6f6"]) then return nil, "no room" end
            end
            for _, e in up.inside do if e.item == item and e.slot == slot then e.n += n return n end end
            table.insert(up.inside, G.new(item, slot, n))
            return n
        end,
        remove = function(id, n)
            local e, list, i = G.find(id)
            e.n -= n
            if e.n <= 0 then table.remove(list, i) end
            return true
        end,
        wear = function(id, on)
            local e = G.find(id)
            e.worn = on
            if e.slot == "9fd13851" then G.max = if on then 150 else 0 G.now = G.max end
            return true
        end,
        carry = function(id, on)
            local n = 0
            for _, e in G.tree[1].inside do if e.carried then n += 1 end end
            if on and n >= 2 then return true end
            G.find(id).carried = on
            return true
        end,
        trunk = function(id, on) G.find(id).in_trunk = on return true end,
        set = function(item, n, at)
            for _, e in G.tree do if e.item == item then e.n = n return true end end
            table.insert(G.tree, G.new(item, at.slot, n))
            return true
        end,
        take = function(item)
            for i, e in G.tree do if e.item == item then table.remove(G.tree, i) return e.n end end
            return nil
        end,
    }
    armour = {get = function() return G.now, G.max end, set = function(n) G.now = n return true end}
    function set_timeout(_, f) table.insert(G.timeouts, f) end
    function set_interval(_, f) table.insert(G.intervals, f) end
    function G.base()
        local pistol = G.new("aaaa0001", "7a78c04d", 1, {G.new("ba5e0001", "50000001", 1)})
        pistol.carried, pistol.inside[1].worn = true, true
        G.tree = {G.new("7a2bba25", "5ff915fb", 1, {pistol, G.new("aaaa0002", "7a78c04d", 1)}),
            G.new("2e49ab82", "1dd52122", 1, {G.new("aa9decef", "1d9bc810", 1)}),
            G.new("add53a2d", "5e21b84f", 1),
            G.new("350bcc77", "3dabbfa7", 1, {G.new("aa9decef", "9fd13851", 1)}),
            G.new("743d4f54", "b0117842", 70), G.new("7c407083", "cccccccc", 500)}
        -- The save's own bag in the player's car.
        G.car = {G.new("383e3797", "2255fa35", 1, {G.new("16faccde", "a43147de", 1),
            G.new("d9f82267", "23c538be", 1, {G.new("0f8b3aa4", "334bdc73", 1,
                {G.new("2344ad8c", "e2f17c38", 5), G.new("849efa14", "e2f17c38", 1)})})})}
    end
    function G.part(name)
        local found
        for _, m in G.out do if m[1] == "belongings:report" and m[2] == name then found = m[3] end end
        return found
    end
    function G.entry(list, item)
        for _, e in list do if e[1] == item then return e end end
        return nil
    end
    function G.passes(n) for _ = 1, n do G.intervals[1]() end end
    G.base()
"#;

const KEPT: &str = r#"
    local kept = {
        locker = {
            {"aaaa0001", "7a78c04d", 1, 2, {{"ba5e0001", "50000001", 1, 1, {{"dddd0001", "5107", 1, 1}}}}},
            {"aaaa0003", "7a78c04d", 1, 1, {{"ba5e0003", "50000003", 1, 1}}},
        },
        trunk = {{"916416e4", "24e16d9b", 1, 0}},
        bags = {{"970d49ae", "2a0de6f6", 1, 0, {{"e60d02f5", "e2f17c38", 40, 0}}}},
        carried = {stacks = {{"743d4f54", 33, "b0117842"}, {"3c9c3511", 7, "dfb35a06"}}, vest = "aa9decef", armour = 50},
    }
"#;

fn client(check: &str) {
    let vm = Vm::new("belongings-client", Limits::CLIENT, |_| {}).unwrap();
    let script = include_str!("../../../apps/sixm-server/optional/belongings/client.luau");
    vm.load("belongings-client", &format!("{GAME}\ndo\n{script}\nend\n{KEPT}\n{check}")).unwrap();
}

/// Weapons with their parts, what is on the body, the trunk, a bag's loot,
/// counts, the vest and its armour come back; what wasn't kept goes.
#[test]
fn the_client_gives_back_everything_kept_then_reports_it() {
    client(
        r#"
        G.timeouts[1]()
        assert(G.out[1][1] == "belongings:hello")
        G.intervals[2]()
        assert(#G.out == 1, "no report before the answer")
        G.handlers["belongings:restore"](kept)
        G.passes(12)
        G.intervals[2]()
        for _, name in {"locker", "trunk", "bags", "carried"} do
            assert(G.part(name), "no report of " .. name)
        end
        local bought = G.entry(G.part("locker"), "aaaa0003")
        assert(bought[4] == 1 and bought[5][1][4] == 1, "the bought gun is on the body with its base part fitted")
        local pistol = G.entry(G.part("locker"), "aaaa0001")
        assert(pistol[4] == 2 and not G.tree[1].inside[1].in_trunk, "a gun taken out of the trunk stays out")
        assert(pistol[5][1][5][1][1] == "dddd0001" and pistol[5][1][5][1][4] == 1, "the part is on it")
        assert(not G.entry(G.part("locker"), "aaaa0002"), "a gun that wasn't kept is gone")
        assert(#G.part("trunk") == 1 and G.part("trunk")[1][1] == "916416e4", "the trunk is what was kept")
        assert(G.part("bags")[1][5][1][3] == 40, "the loot is back")
        local c = G.part("carried")
        assert(c.vest == "aa9decef" and c.armour == 50 and G.now == 50, "the vest is on with its armour")
        assert(#c.stacks == 2, "the counts, without cash")
        local count = #G.out
        G.intervals[2]()
        assert(#G.out == count, "an unchanged report isn't sent again")
    "#,
    );
}

/// What the game refuses stays in the reports, so the record never loses it.
#[test]
fn what_cannot_be_given_back_stays_in_the_reports() {
    client(
        r#"
        G.refused = {aaaa0003 = true, dddd0001 = true, e60d02f5 = true}
        G.handlers["belongings:restore"](kept)
        G.passes(20)
        G.intervals[2]()
        assert(G.entry(G.part("locker"), "aaaa0003")[5][1][1] == "ba5e0003", "the gun with its parts")
        assert(G.entry(G.part("locker"), "aaaa0001")[5][1][5][1][1] == "dddd0001", "the part of a gun that is there")
        assert(G.part("bags")[1][5][1][3] == 40, "the loot of a bag that is there")
        -- More of the same is added to what is owed; other things go on as they are.
        G.refused = {}
        items.add_to("e60d02f5", G.tree[3].inside[1].id, "e2f17c38", 2)
        G.intervals[2]()
        assert(G.part("bags")[1][5][1][3] == 42)
    "#,
    );
}

/// With nothing kept the game's own things are reported as they are.
#[test]
fn a_first_join_changes_nothing() {
    client(
        r#"
        G.handlers["belongings:restore"](false)
        G.passes(3)
        G.intervals[2]()
        assert(#G.part("locker") == 2 and #G.part("trunk") == 1)
        assert(G.part("carried").vest == nil and G.part("carried").armour == nil)
        -- The server's side started again: everything is told once more.
        G.out = {}
        G.handlers["belongings:again"]()
        G.timeouts[#G.timeouts]()
        assert(G.out[1][1] == "belongings:hello")
        G.handlers["belongings:restore"](kept)
        G.passes(3)
        G.intervals[2]()
        assert(#G.part("locker") == 2, "and nothing is given again")
    "#,
    );
}

/// The game has a second place for a bag only while the first is taken.
#[test]
fn a_bag_kept_in_the_second_place_comes_back() {
    client(
        r#"
        kept.bags = {{"970d49ae", "42ed18b0", 1, 0, {{"e60d02f5", "e2f17c38", 2, 0}}}}
        G.handlers["belongings:restore"](kept)
        G.passes(12)
        G.intervals[2]()
        assert(#G.tree[3].inside == 1 and G.tree[3].inside[1].inside[1].n == 2, "one bag, with its loot")
        assert(#G.part("bags") == 1, "and it isn't owed any more")
    "#,
    );
    client(
        r#"
        kept.bags = {{"970d49ae", "42ed18b0", 1, 0, {{"e60d02f5", "e2f17c38", 2, 0}}}, {"0f8b3aa4", "2a0de6f6", 1, 0}}
        G.handlers["belongings:restore"](kept)
        G.passes(12)
        assert(#G.tree[3].inside == 2 and G.tree[3].inside[1].item == "0f8b3aa4", "both, the shoulder's first")
        assert(G.tree[3].inside[2].inside[1].n == 2)
    "#,
    );
}

/// Bags in the player's own car: loot sold out of the save's bag stays gone,
/// an added bag comes back with its loot, and an emptied trunk stays empty.
#[test]
fn bags_stowed_in_the_own_car_are_kept() {
    client(
        r#"
        kept.car = {{"0f8b3aa4", "334bdc73", 1, 0, {{"2344ad8c", "e2f17c38", 2, 0}}},
            {"0f8b3aa5", "334bdc73", 1, 0, {{"e60d02f5", "e2f17c38", 3, 0}}}}
        G.handlers["belongings:restore"](kept)
        G.passes(12)
        G.intervals[2]()
        local car = G.part("car")
        assert(#car == 2, "both bags")
        assert(#car[1][5] == 1 and car[1][5][1][3] == 2, "what was sold stays gone")
        assert(car[2][5][1][1] == "e60d02f5" and car[2][5][1][3] == 3, "the added bag with its loot")
        assert(#G.car[1].inside == 2, "the car's other entries are left alone")
    "#,
    );
    client(
        r#"
        kept.car = {{"0f8b3aa4", "334bdc73", 1, 0}}
        G.handlers["belongings:restore"](kept)
        G.passes(12)
        assert(#G.car[1].inside[2].inside[1].inside == 0, "a bag kept empty comes back empty")
    "#,
    );
    client(
        r#"
        kept.car = {}
        G.handlers["belongings:restore"](kept)
        G.passes(12)
        assert(#G.car[1].inside[2].inside == 0, "a bag taken out stays out")
    "#,
    );
}

/// With no car at the join its record isn't overwritten by a later one.
#[test]
fn a_car_missing_at_the_join_keeps_its_record() {
    client(
        r#"
        local car = G.car
        G.car = {}
        kept.car = {{"0f8b3aa5", "334bdc73", 1, 0}}
        G.handlers["belongings:restore"](kept)
        G.passes(12)
        G.car = car
        G.intervals[2]()
        assert(G.part("bags") and G.part("car") == nil)
    "#,
    );
}

/// A body a script gives the player has an inventory of its own: the record
/// stays as it was until they are in their own again.
#[test]
fn a_new_body_without_the_characters_things_is_not_kept_over_the_record() {
    client(
        r#"
        G.timeouts[1]()
        G.handlers["belongings:restore"](false)
        G.intervals[2]()
        assert(G.entry(G.part("carried").stacks, "743d4f54")[2] == 70)
        -- A character of a script's: an inventory of its own, with next to nothing.
        local own = G.tree
        G.tree, G.out = {G.new("7c407083", "cccccccc", 0)}, {}
        G.intervals[2]()
        assert(#G.out == 0, "nothing told of the new body")
        -- A gun given to it brings a locker, and the money a stack: still not theirs.
        skin = {current = function() return "3d45" end}
        G.tree = {G.new("7a2bba25", "5ff915fb", 1, {G.new("aaaa0009", "7a78c04d", 1)}), G.new("7c407083", "cccccccc", 0)}
        G.intervals[2]()
        assert(#G.out == 0, "nor with a locker of its own")
        -- Left in that body for good (their own is gone): no skin is told, but
        -- the places are not theirs.
        skin.current = function() return nil end
        G.intervals[2]()
        assert(#G.out == 0, "nor when the game says nothing of the skin")
        -- Their own character again, and ammo used since.
        G.tree = own
        for _, e in own do if e.item == "743d4f54" then e.n = 60 end end
        G.intervals[2]()
        assert(G.entry(G.part("carried").stacks, "743d4f54")[2] == 60, "told again in their own")
    "#,
    );
}

/// Joined in a new body already: the record waits for their own character.
#[test]
fn what_is_kept_is_given_only_to_the_characters_own_inventory() {
    client(
        r#"
        local own = G.tree
        G.tree = {G.new("7c407083", "cccccccc", 0)}
        G.timeouts[1]()
        G.handlers["belongings:restore"](kept)
        G.passes(12)
        G.intervals[2]()
        assert(#G.tree == 1 and not G.part("carried"), "nothing given or told")
        G.tree = own
        G.passes(12)
        G.intervals[2]()
        assert(G.entry(G.part("carried").stacks, "743d4f54")[2] == 33, "given once it is theirs")
        assert(G.entry(G.part("locker"), "aaaa0003"), "the guns too")
    "#,
    );
}

/// While the world isn't up the script waits: nothing is asked or told.
#[test]
fn nothing_happens_before_the_world_is_up() {
    client(
        r#"
        local list = items.list
        items.list = function() return nil, "the world isn't up yet" end
        G.timeouts[1]()
        assert(#G.out == 1, "it could be read when it loaded")
        G.timeouts = {}
        G.handlers["belongings:restore"](kept)
        G.passes(3)
        G.intervals[2]()
        assert(#G.out == 1 and #G.tree[1].inside == 2, "nothing is changed or told")
        items.list = list
        G.passes(12)
        G.intervals[2]()
        assert(G.entry(G.part("locker"), "aaaa0003"))
    "#,
    );
}

/// The server keeps a part only after the player's game was answered, checks
/// it, and gives all of them back at the next join.
#[test]
fn the_server_keeps_each_part_and_gives_them_back() {
    let vm = Vm::new("belongings-server", Limits::SERVER, |_| {}).unwrap();
    let setup = r#"
        local handlers, local_events, sent, saved = {}, {}, {}, {}
        local clock = 100
        db = {transaction = function(_, cb) cb(false, "off") end}
        store = {get = function(k) return saved[k] end, set = function(k, v) saved[k] = v end}
        net = {on = function(e, cb) handlers[e] = cb end,
            emit = function(id, e, v) table.insert(sent, {id, e, v}) end}
        function on(e, cb) local_events[e] = cb end
        function player(id) return if id == 1 then {id = 1, key = "k1", zone = 0} else nil end
        function set_timeout() end
        function print() end
        os = {time = function() return clock end}
    "#;
    let check = r#"
        local report = handlers["belongings:report"]
        assert(sent[1][1] == -1 and sent[1][2] == "belongings:again", "whoever is on already is asked")
        sent = {}
        local gun = {"aaaa0003", "7a78c04d", 1, 1, {{"ba5e0003", "50000003", 1, 1}}}
        report(1, "locker", {gun})
        assert(saved.k1 == nil, "nothing is kept before the hello")
        handlers["belongings:hello"](1)
        assert(sent[1][2] == "belongings:restore" and sent[1][3] == false, "nothing kept yet")
        report(1, "locker", {gun})
        report(1, "carried", {stacks = {{"743d4f54", 33, "b0117842"}}, vest = "aa9decef", armour = 40})
        report(1, "car", {{"0f8b3aa4", "334bdc73", 1, 0, {{"2344ad8c", "e2f17c38", 5, 0}}}})
        assert(saved.k1.car[1][5][1][3] == 5, "the car's bags are kept")
        assert(saved.k1.locker[1][5][1][1] == "ba5e0003" and saved.k1.carried.armour == 40)
        clock += 1
        report(1, "locker", {{"zz", "7a78c04d", 1, 1}})
        report(1, "locker", {{"aaaa0003", "7a78c04d", -1, 1}})
        report(1, "locker", {{"a", "a", 1, 1, {{"a", "a", 1, 1, {{"a", "a", 1, 1, {{"a", "a", 1, 1, {}}}}}}}}})
        report(1, "wallet", {})
        report(1, "carried", {stacks = {{"743d4f54", 1.5, "b0117842"}}})
        assert(saved.k1.locker[1][1] == "aaaa0003" and saved.k1.carried.stacks[1][2] == 33 and saved.k1.wallet == nil,
            "a bad report changes nothing")
        report(1, "locker", {})
        assert(#saved.k1.locker == 0, "a refused report doesn't use up the second")
        local_events.player_left({id = 1})
        sent = {}
        handlers["belongings:hello"](1)
        assert(sent[1][3].carried.stacks[1][2] == 33 and sent[1][3].carried.vest == "aa9decef")
    "#;
    let script = include_str!("../../../apps/sixm-server/optional/belongings/server.luau");
    vm.load("belongings-server", &format!("{setup}\n{script}\n{check}")).unwrap();
}
