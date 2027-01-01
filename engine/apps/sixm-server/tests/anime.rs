//! The `anime` resource (the animation viewer): its lists and words, the
//! server's `/anime` command and favourites, and the client's side of the
//! window, with the game and the page stood in for.
use serde_json::{Value as Json, json};
use sixm_script::{Limits, Vm};

const CONFIG: &str = include_str!("../resources/anime/config.luau");
const LANG: &str = include_str!("../resources/anime/lang.luau");
const SERVER: &str = include_str!("../resources/anime/server.luau");
const CLIENT: &str = include_str!("../resources/anime/client.luau");
const CLIPS: &str = include_str!("../resources/anime/clips.txt");
const SCENARIOS: &str = include_str!("../resources/anime/scenarios.txt");
const D: &str = "ambient@iteminteraction@cellphone@lh@portrait@hud";
const C: &str = "texting_portrait";
const ARMS: &str = "03F4C5C7";

/// A file's lines that are not notes, split at `|`.
fn rows(text: &str) -> Vec<Vec<String>> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.split('|').map(|p| p.trim().to_owned()).collect())
        .collect()
}

/// A Lua list as JSON: an empty table comes out as `{}`.
fn list(v: Json) -> Json {
    if v == json!({}) { json!([]) } else { v }
}

#[test]
fn every_scenario_has_a_group_a_hash_and_a_name() {
    let all = rows(SCENARIOS);
    assert!(all.len() > 1000, "{}", all.len());
    let mut hashes = std::collections::HashSet::new();
    for row in &all {
        assert_eq!(row.len(), 3, "group|hash|name: {row:?}");
        let (group, hash, name) = (&row[0], &row[1], &row[2]);
        assert!(!group.is_empty() && group != "Animals", "{row:?}");
        assert!(
            hash.len() == 8 && u32::from_str_radix(hash, 16).is_ok_and(|h| h != 0),
            "{row:?}"
        );
        assert!(!name.is_empty() && name.len() <= 120, "{row:?}");
        assert!(hashes.insert(hash.clone()), "listed once: {hash}");
    }
    assert!(
        SCENARIOS.contains("MIT") && SCENARIOS.contains("Kerosene"),
        "source and licence at the top"
    );
    assert!(
        all.iter()
            .any(|r| r[1] == ARMS && r[2] == "Arms Crossed (Female, Male) #1")
    );
}

#[test]
fn every_clip_has_a_category_a_dictionary_and_a_clip() {
    let all = rows(CLIPS);
    assert!(!all.is_empty());
    for row in &all {
        assert_eq!(row.len(), 3, "category|dictionary|clip: {row:?}");
        assert!(!row[0].is_empty());
        // What anim.play takes: 1 to 200 printable characters, no spaces.
        for name in &row[1..] {
            assert!(
                (1..=200).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_graphic()),
                "{name}"
            );
        }
    }
}

/// config.luau and lang.luau with `language` set to `lang` (none: as shipped).
fn words(lang: Option<&str>) -> Vm {
    let vm = Vm::new("anime", Limits::SERVER, |_| {}).unwrap();
    vm.load("config.luau", CONFIG).unwrap();
    if let Some(lang) = lang {
        vm.load("language", &format!("ANIME.language = {lang:?}"))
            .unwrap();
    }
    vm.load("lang.luau", LANG).unwrap();
    vm
}

#[test]
fn english_and_french_have_the_same_words_and_the_option_picks_one() {
    let vm = words(None);
    let keys = |lang: &str| {
        let mut k: Vec<String> = vm
            .eval(&format!(
                "local out = {{}} for k in ANIME_TEXT.{lang} do table.insert(out, k) end return out"
            ))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        k.sort();
        k
    };
    assert_eq!(keys("en"), keys("fr"));
    assert!(keys("en").len() > 60);
    assert_eq!(
        vm.eval("return anime_language()").unwrap(),
        json!("en"),
        "English as shipped"
    );
    assert_eq!(
        words(Some("fr")).eval("return anime_text().play").unwrap(),
        json!("Lire")
    );
    assert_eq!(
        words(Some("fr")).eval("return anime_text().copy").unwrap(),
        json!("Copier le code")
    );
    assert_eq!(
        words(Some("de")).eval("return anime_text().play").unwrap(),
        json!("Play"),
        "unknown: English"
    );
    // Every group of the lists has a French name, but the two protagonists' sets.
    let fr = words(Some("fr"));
    for row in rows(SCENARIOS).iter().chain(rows(CLIPS).iter()) {
        if row[0] == "Jason" || row[0] == "Lucia" {
            continue;
        }
        let name = fr
            .eval(&format!("return anime_group({:?})", row[0]))
            .unwrap();
        assert_ne!(name, json!(row[0]), "French name for {}", row[0]);
    }
    assert_eq!(
        fr.eval("return anime_group('Sit')").unwrap(),
        json!("Assis")
    );
    assert_eq!(
        words(None).eval("return anime_group('Sit')").unwrap(),
        json!("Sit")
    );
}

/// The server script, players 1 (an admin) and 2; `sent` has `{to, event, ...}`.
fn server(admin_only: bool, lang: &str) -> Vm {
    let vm = Vm::new("anime", Limits::SERVER, |_| {}).unwrap();
    vm.load(
        "fixture",
        r#"
        sent, printed, clock, kept = {}, {}, 0, {}
        function player(id) if id == 1 or id == 2 then return {id=id, name="P" .. id, key="key" .. id} end return nil end
        function is_admin(id) return id == 1 end
        function now() return clock end
        function print(s) table.insert(printed, s) end
        function net.emit(...) table.insert(sent, {...}) end
        store = {get=function(k) return kept[k] end, set=function(k, v) kept[k] = v end}
    "#,
    )
    .unwrap();
    vm.load("config.luau", CONFIG).unwrap();
    vm.load(
        "options",
        &format!("ANIME.admin_only = {admin_only}; ANIME.language = {lang:?}"),
    )
    .unwrap();
    vm.load("lang.luau", LANG).unwrap();
    vm.load("server.luau", SERVER).unwrap();
    vm
}

fn sent(vm: &Vm) -> Json {
    list(vm.eval("return sent").unwrap())
}

/// What `/anime <args>` from `src` sent.
fn anime(vm: &Vm, src: u32, args: &[&str]) -> Json {
    vm.load("clear", "sent = {}").unwrap();
    let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    vm.command("anime", src, &args, "anime").unwrap().unwrap();
    sent(vm)
}

/// What the game of `src` sending `event` brought back.
fn from_game(vm: &Vm, src: u32, event: &str, args: &[Json]) -> Json {
    vm.load("clear", "sent = {}").unwrap();
    assert!(vm.fire_net(event, Some(src), args).is_empty());
    sent(vm)
}

fn chat(to: u32, text: &str) -> Json {
    json!([[to, "chat:add", {"kind": "system", "text": text}]])
}

#[test]
fn the_command_opens_stops_and_plays_by_name() {
    let vm = server(false, "en");
    assert!(!vm.command_info("anime").unwrap().restricted);
    assert_eq!(anime(&vm, 2, &[]), json!([[2, "anime:open", {}]]));
    assert_eq!(anime(&vm, 2, &["stop"]), json!([[2, "anime:stop"]]));
    assert_eq!(anime(&vm, 2, &["STOP"]), json!([[2, "anime:stop"]]));
    assert_eq!(anime(&vm, 2, &[D, C]), json!([[2, "anime:play", D, C]]));
    // Anything else is how to type it.
    let usage = chat(
        2,
        "Usage: /anime, /anime stop or /anime <dictionary> <clip>",
    );
    assert_eq!(anime(&vm, 2, &["one"]), usage);
    assert_eq!(anime(&vm, 2, &["a", "b", "c"]), usage);
    assert_eq!(anime(&vm, 2, &["caf\u{e9}", "clip"]), usage);
    assert_eq!(anime(&vm, 2, &[&"d".repeat(201), "clip"]), usage);
    // The console has no character.
    assert_eq!(anime(&vm, 0, &[]), json!([]));
    assert_eq!(
        vm.eval("return printed[1]").unwrap(),
        json!("Use /anime in the game: it plays animations on your own character.")
    );
}

#[test]
fn replies_are_in_the_servers_language() {
    let vm = server(true, "fr");
    assert_eq!(
        anime(&vm, 1, &["one"]),
        chat(
            1,
            "Utilisation : /anime, /anime stop ou /anime <dictionnaire> <clip>"
        )
    );
    assert_eq!(anime(&vm, 2, &[]), chat(2, "Réservé aux admins."));
}

#[test]
fn a_server_can_keep_it_to_admins() {
    let vm = server(true, "en");
    assert!(vm.command_info("anime").unwrap().restricted);
    assert_eq!(anime(&vm, 1, &[]), json!([[1, "anime:open", {}]]));
    let refused = chat(2, "Admin access required.");
    assert_eq!(anime(&vm, 2, &[]), refused);
    assert_eq!(anime(&vm, 2, &["d", "c"]), refused);
    // Nor does a player's game get code or favourites from it.
    assert_eq!(
        from_game(&vm, 2, "anime:code", &[json!(["s", ARMS]), json!(true)]),
        json!([])
    );
    assert_eq!(
        from_game(
            &vm,
            2,
            "anime:favourite",
            &[json!(["s", ARMS]), json!(true)]
        ),
        json!([])
    );
    assert_eq!(vm.eval("return kept").unwrap(), json!({}));
}

#[test]
fn copy_code_comes_back_to_the_chat_once_a_second() {
    let vm = server(false, "en");
    let code = |args: &[Json]| {
        vm.load("later", "clock += 1").unwrap();
        from_game(&vm, 2, "anime:code", args)
    };
    assert_eq!(
        code(&[json!(["s", "03f4c5c7"]), json!(true)]),
        chat(2, r#"anim.scenario("03F4C5C7")"#)
    );
    assert_eq!(
        from_game(&vm, 2, "anime:code", &[json!(["s", ARMS]), json!(true)]),
        json!([]),
        "too soon"
    );
    assert_eq!(
        code(&[json!(["s", ARMS]), json!(false)]),
        chat(2, r#"anim.scenario("03F4C5C7", {enter = false})"#)
    );
    assert_eq!(
        code(&[json!(["c", "mp_d", "clip_a"]), json!({"mode": "loop"})]),
        chat(2, r#"anim.play("mp_d", "clip_a", {mode = "loop"})"#)
    );
    let all = json!({"mode": "once", "duration": 3000, "cancel_on_move": true, "prop": {"model": "0x1a2b", "bone": 28}});
    assert_eq!(
        code(&[json!(["c", "d", "c"]), all]),
        chat(
            2,
            r#"anim.play("d", "c", {mode = "once", duration = 3000, cancel_on_move = true, prop = {model = "0x1a2b", bone = 28}})"#
        )
    );
    for bad in [
        [json!(["s", "0000000"]), json!(true)],
        [json!(["s", "00000000"]), json!(true)],
        [json!(["s", ARMS]), json!("yes")],
        [json!(["c", "a b", "c"]), json!({"mode": "loop"})],
        [json!(["c", "d", "c"]), json!({"mode": "twice"})],
        [
            json!(["c", "d", "c"]),
            json!({"mode": "loop", "duration": 0}),
        ],
        [
            json!(["c", "d", "c"]),
            json!({"mode": "loop", "duration": 1.5}),
        ],
        [
            json!(["c", "d", "c"]),
            json!({"mode": "loop", "prop": {"model": "xyz", "bone": 1}}),
        ],
        [
            json!(["c", "d", "c"]),
            json!({"mode": "loop", "prop": {"model": "1a", "bone": 4096}}),
        ],
        [json!(["x", "d"]), json!(true)],
    ] {
        assert_eq!(code(&bad), json!([]), "{bad:?}");
    }
}

#[test]
fn favourites_are_kept_by_the_players_key() {
    let vm = server(false, "en");
    let fav = |e: Json, on: bool| from_game(&vm, 2, "anime:favourite", &[e, json!(on)]);
    assert_eq!(
        fav(json!(["s", "03f4c5c7"]), true),
        json!([[2, "anime:favourites", [["s", ARMS]]]])
    );
    assert_eq!(
        fav(json!(["c", D, C]), true),
        json!([[2, "anime:favourites", [["s", ARMS], ["c", D, C]]]])
    );
    assert_eq!(
        fav(json!(["s", ARMS]), true),
        json!([[2, "anime:favourites", [["c", D, C], ["s", ARMS]]]]),
        "once each"
    );
    assert_eq!(
        vm.eval("return kept['favourites:key2']").unwrap(),
        json!([["c", D, C], ["s", ARMS]])
    );
    // /anime opens with them.
    assert_eq!(
        anime(&vm, 2, &[]),
        json!([[2, "anime:open", [["c", D, C], ["s", ARMS]]]])
    );
    assert_eq!(
        fav(json!(["c", D, C]), false),
        json!([[2, "anime:favourites", [["s", ARMS]]]])
    );
    assert_eq!(
        fav(json!(["s", ARMS]), false),
        json!([[2, "anime:favourites", {}]])
    );
    assert_eq!(
        vm.eval("return kept['favourites:key2']").unwrap(),
        Json::Null
    );
    assert_eq!(fav(json!(["c", "a b", "c"]), true), json!([]));
    assert_eq!(fav(json!("03F4C5C7"), true), json!([]));
    // A hundred at most.
    for i in 1..=100 {
        fav(json!(["s", format!("{i:08X}")]), true);
    }
    assert_eq!(
        fav(json!(["s", "FFFFFFFF"]), true)[1],
        chat(2, "You have 100 favourites: take one out first.")[0]
    );
}

/// The client script with the game and its page stood in for. `played` has
/// each `anim.play` as `{dict, clip, opts}`, `scenarios` each `anim.scenario`
/// as `{hash, opts}`, `stops` counts `anim.stop`, `emitted` what went to the
/// server, `pages` each message to the page, `focus` the page's focus, `cams`
/// each `camera.set` and `cleared` whether the camera was given back.
/// `cb[name](data)` is the page calling `name`, and returns its answer.
fn client(lang: &str) -> Vm {
    let vm = Vm::new("anime", Limits::CLIENT, |_| {}).unwrap();
    vm.set("CLIPS", CLIPS).unwrap();
    vm.set("SCENARIOS", SCENARIOS).unwrap();
    // The game's own check of a message to the page (its size, its shape).
    vm.function("", "nui_check", |_, v: mlua::Value| {
        sixm_script::nui::message(v)?;
        Ok(true)
    })
    .unwrap();
    vm.load(
        "fixture",
        r#"
        played, scenarios, stops, emitted, notes, printed, pages, cams, cb = {}, {}, 0, {}, {}, {}, {}, {}, {}
        focus, cleared, held, playing, clock, rect = false, false, false, nil, 0, nil
        files = {read = function(path)
            if path == "clips.txt" then return CLIPS elseif path == "scenarios.txt" then return SCENARIOS end
            error("no file " .. path)
        end}
        ui = {notify = function(text) table.insert(notes, text) end}
        anim = {
            play = function(dict, clip, opts)
                table.insert(played, {dict, clip, opts})
                playing = {"c", dict, clip}
                return true
            end,
            scenario = function(hash, opts)
                table.insert(scenarios, {hash, opts})
                playing = {"s", hash}
                return true
            end,
            stop = function() stops += 1; playing = nil; return true end,
            is = function(dict, clip)
                if playing and playing[1] == "c" and playing[2] == dict and playing[3] == clip then return "playing" end
                return nil
            end,
            scenario_is = function(hash)
                if playing and playing[1] == "s" and playing[2] == hash then return "playing" end
                return nil
            end,
        }
        camera = {
            set = function(at, look, fov, ms) table.insert(cams, {at = at, look = look}); held = true; return true end,
            clear = function() cleared = true; held = false; return true end,
            held = function() return held end,
        }
        function me() return {id = 7, name = "Me"} end
        function player(id) if id == 7 then return {id = 7, pos = {x = 10, y = 20, z = 30}, heading = 0} end return nil end
        function now() return clock end
        function print(s) table.insert(printed, s) end
        function net.emit(...) table.insert(emitted, {...}) end
        function RegisterNUICallback(name, fn) cb[name] = function(data) answer = nil; fn(data, function(v) answer = v end); return answer end end
        function SendNUIMessage(m) nui_check(m); table.insert(pages, m); return true end
        function SetNuiFocus(k, c) focus = k and c; return true end
        function SetNuiFocusKeepInput() return true end
        function SetNuiRect(...) rect = {...}; return true end
        function IsNuiReady() return true end
        function IsNuiFocused() return focus end
        function last(action) for i = #pages, 1, -1 do if pages[i].action == action then return pages[i] end end return nil end
    "#,
    )
    .unwrap();
    vm.load("config.luau", CONFIG).unwrap();
    vm.load("language", &format!("ANIME.language = {lang:?}"))
        .unwrap();
    vm.load("lang.luau", LANG).unwrap();
    vm.load("client.luau", CLIENT).unwrap();
    vm
}

/// The page's messages since the window last opened: `open` and its parts.
fn opening(vm: &Vm) -> Vec<Json> {
    let pages = list(eval(vm, "return pages"));
    let pages = pages.as_array().unwrap();
    let at = pages
        .iter()
        .rposition(|m| m["action"] == "open")
        .expect("opened");
    pages[at..].to_vec()
}

/// The groups the page was sent since it last opened, a group sent in two
/// parts as one.
fn listed(vm: &Vm) -> Vec<Json> {
    let mut groups: Vec<Json> = Vec::new();
    for m in opening(vm).iter().filter(|m| m["action"] == "groups") {
        for g in m["groups"].as_array().unwrap() {
            let items = g["items"].as_array().unwrap().clone();
            match groups
                .iter_mut()
                .find(|o| o["name"] == g["name"] && o["kind"] == g["kind"])
            {
                Some(o) => o["items"].as_array_mut().unwrap().extend(items),
                None => groups.push(g.clone()),
            }
        }
    }
    groups
}

fn eval(vm: &Vm, source: &str) -> Json {
    vm.eval(source).unwrap()
}

fn tick(vm: &Vm) {
    assert!(vm.fire("tick", &[]).is_empty());
}

#[test]
fn typed_names_play_on_your_own_character_and_stop_ends_it() {
    let vm = client("en");
    assert!(
        vm.fire_net("anime:play", None, &[json!(D), json!(C)])
            .is_empty()
    );
    assert_eq!(
        eval(&vm, "return played"),
        json!([[D, C, {"mode": "loop"}]])
    );
    assert_eq!(
        eval(&vm, "return notes[1]"),
        json!(format!("Playing {C} ({D}). /anime stop ends it."))
    );
    assert!(vm.fire_net("anime:stop", None, &[]).is_empty());
    assert_eq!(eval(&vm, "return stops"), json!(1));
    // Bad names never reach the game.
    assert!(
        vm.fire_net("anime:play", None, &[json!("a b"), json!("c")])
            .is_empty()
    );
    assert_eq!(eval(&vm, "return #played"), json!(1));
    // A game too old for anim says so, in the server's language.
    let fr = client("fr");
    fr.load("old", "anim = nil").unwrap();
    assert!(
        fr.fire_net("anime:play", None, &[json!("d"), json!("c")])
            .is_empty()
    );
    assert_eq!(
        eval(&fr, "return notes[#notes]"),
        json!("Votre jeu ne peut pas lire d'animations : mettez NextM à jour.")
    );
}

#[test]
fn the_window_opens_beside_the_character_with_the_lists_its_words_and_a_camera() {
    let vm = client("fr");
    assert!(
        vm.fire_net("anime:open", None, &[json!([["s", ARMS]])])
            .is_empty()
    );
    assert_eq!(eval(&vm, "return focus"), json!(true));
    let rect = eval(&vm, "return rect");
    assert!(rect[0].as_f64().unwrap() >= 0.6, "the right side: {rect}");
    let open = eval(&vm, "return last('open')");
    assert_eq!(open["text"]["play"], json!("Lire"));
    assert_eq!(open["text"]["stop"], json!("Arrêter"));
    let groups = &listed(&vm);
    let first = &rows(SCENARIOS)[0];
    assert_eq!(groups[0]["name"], json!(first[0]));
    assert_eq!(groups[0]["items"][0], json!(["s", first[1], first[2]]));
    let stand = groups.iter().find(|g| g["name"] == "Stand").unwrap();
    assert_eq!(stand["label"], json!("Debout"));
    let total: usize = groups
        .iter()
        .map(|g| g["items"].as_array().unwrap().len())
        .sum();
    assert_eq!(total, rows(SCENARIOS).len() + rows(CLIPS).len());
    let phone = groups.iter().find(|g| g["kind"] == "c").unwrap();
    assert_eq!(phone["items"][0], json!(["c", D, C]));
    assert_eq!(open["favourites"], json!([["s", ARMS]]));
    // The camera stands in front of the character (heading 0: north, +y),
    // 2.6 m off, and looks back at it.
    let cam = eval(&vm, "return cams[1]");
    assert!(
        (cam["at"]["x"].as_f64().unwrap() - 10.0).abs() < 1e-6
            && (cam["at"]["y"].as_f64().unwrap() - 22.6).abs() < 1e-6,
        "{cam}"
    );
    assert!(cam["look"]["y"].as_f64().unwrap() < 22.6);
    // Turning goes round the character.
    assert_eq!(
        eval(&vm, "return cb.camera({move = 'back'})"),
        json!({"ok": true, "orbit": 180, "distance": 2.6})
    );
    let cam = eval(&vm, "return cams[#cams]");
    assert!(
        (cam["at"]["y"].as_f64().unwrap() - 17.4).abs() < 1e-6,
        "{cam}"
    );
    assert_eq!(
        eval(&vm, "return cb.camera({move = 'in'}).distance"),
        json!(2)
    );
    assert_eq!(
        eval(&vm, "return cb.camera({move = 'spin'})"),
        json!({"ok": false, "error": "Mouvement de caméra inconnu."})
    );
    // /anime again closes it: focus, camera and animation go back.
    tick(&vm);
    eval(
        &vm,
        &format!("return cb.play({{entry = {{'s', '{ARMS}'}}}})"),
    );
    assert!(vm.fire_net("anime:open", None, &[json!({})]).is_empty());
    assert_eq!(
        eval(&vm, "return {focus, cleared, stops, last('close') ~= nil}"),
        json!([false, true, 1, true])
    );
}

#[test]
fn the_real_lists_open_in_parts_that_each_fit_a_message() {
    let vm = client("fr");
    let errors = vm.fire_net("anime:open", None, &[json!([["s", ARMS]])]);
    assert!(errors.is_empty(), "{errors:?}");
    let sent = opening(&vm);
    let sizes: Vec<usize> = sent
        .iter()
        .map(|m| serde_json::to_vec(m).unwrap().len())
        .collect();
    eprintln!("the page's messages on opening, in bytes: {sizes:?}");
    // Each passed the game's check (nui_check); with room to spare.
    assert!(sizes.iter().all(|&n| n <= 24 * 1024), "{sizes:?}");
    assert_eq!(sent[0]["action"], json!("open"));
    assert_eq!(sent[0]["more"], json!(true));
    assert_eq!(sent[0]["favourites"], json!([["s", ARMS]]));
    // The parts follow it straight away (then what plays, as before).
    let parts = |sent: &[Json]| -> Vec<Json> {
        sent[1..]
            .iter()
            .take_while(|m| m["action"] == "groups")
            .cloned()
            .collect()
    };
    let first = parts(&sent);
    assert!(first.len() >= 3, "the list is long: {}", first.len());
    assert!(
        sent[1 + first.len()..]
            .iter()
            .all(|m| m["action"] != "groups")
    );
    let lasts: Vec<bool> = first.iter().map(|m| m["last"] == json!(true)).collect();
    assert_eq!(lasts.iter().filter(|&&l| l).count(), 1);
    assert!(lasts[lasts.len() - 1], "the last part says so");
    // Together, every line of both files, in their order.
    let mut all = Vec::new();
    for g in listed(&vm) {
        for item in g["items"].as_array().unwrap() {
            all.push((g["name"].as_str().unwrap().to_owned(), item.clone()));
        }
    }
    let mut scenarios: Vec<(String, Json)> = rows(SCENARIOS)
        .into_iter()
        .map(|r| (r[0].clone(), json!(["s", r[1].to_uppercase(), r[2]])))
        .collect();
    // Groups come in first-seen order, items in the file's: by group, stably.
    let order = |v: &mut Vec<(String, Json)>| v.sort_by(|a, b| a.0.cmp(&b.0));
    order(&mut scenarios);
    let mut got_s: Vec<_> = all.iter().filter(|(_, i)| i[0] == "s").cloned().collect();
    order(&mut got_s);
    assert_eq!(got_s, scenarios);
    let got_c = all.iter().filter(|(_, i)| i[0] == "c").count();
    assert_eq!(got_c, rows(CLIPS).len());
    // Opening again sends the same parts.
    assert!(
        vm.fire_net("anime:open", None, &[json!({})]).is_empty(),
        "closes"
    );
    assert!(vm.fire_net("anime:open", None, &[json!({})]).is_empty());
    assert_eq!(parts(&opening(&vm)), first);
    // The page reloaded while open: it gets them all again.
    assert!(vm.fire("nui_ready", &[json!(true)]).is_empty());
    assert_eq!(parts(&opening(&vm)), first);
}

#[test]
fn the_page_plays_scenarios_and_clips_and_hears_what_the_game_does() {
    let vm = client("en");
    assert!(vm.fire_net("anime:open", None, &[json!({})]).is_empty());
    tick(&vm);
    assert_eq!(eval(&vm, "return last('status').state"), json!("none"));
    // A scenario, without its intro.
    assert_eq!(
        eval(
            &vm,
            "return cb.play({entry = {'s', '03f4c5c7'}, opts = {enter = false}})"
        ),
        json!({"ok": true})
    );
    assert_eq!(
        eval(&vm, "return scenarios"),
        json!([[ARMS, {"enter": false}]])
    );
    assert_eq!(
        eval(&vm, "return last('status')"),
        json!({"action": "status", "state": "playing", "entry": ["s", ARMS]})
    );
    assert_eq!(
        eval(&vm, "return cb.play({entry = {'s', '0000000g'}}).error"),
        json!("Not a scenario hash.")
    );
    // A clip, with every option.
    let opts = "{mode = 'once', duration = 3000, cancel_on_move = true, prop = {model = '0x1a2b', bone = 28}}";
    assert_eq!(
        eval(
            &vm,
            &format!("return cb.play({{entry = {{'c', '{D}', '{C}'}}, opts = {opts}}})")
        ),
        json!({"ok": true})
    );
    assert_eq!(
        eval(&vm, "return played[1]"),
        json!([D, C, {"mode": "once", "duration": 3000, "cancel_on_move": true, "prop": {"model": "0x1a2b", "bone": 28}}])
    );
    assert_eq!(eval(&vm, "return last('status').entry"), json!(["c", D, C]));
    // Bad options are refused with why, and nothing plays.
    let bad = eval(
        &vm,
        "return cb.play({entry = {'c', 'd', 'c'}, opts = {mode = 'loop', duration = 0}})",
    );
    assert_eq!(
        bad,
        json!({"ok": false, "error": "Duration: whole milliseconds, 1 to 600000."})
    );
    assert_eq!(
        eval(
            &vm,
            "return cb.play({entry = {'c', 'a b', 'c'}, opts = {mode = 'loop'}}).ok"
        ),
        json!(false)
    );
    assert_eq!(eval(&vm, "return #played"), json!(1));
    // A scenario the game never starts: the page is told it did not.
    vm.load("never", "anim.scenario = function(h, o) table.insert(scenarios, {h, o}); playing = nil; return true end").unwrap();
    eval(&vm, "return cb.play({entry = {'s', 'AAAAAAAA'}})");
    assert_eq!(
        eval(&vm, "return scenarios[#scenarios]"),
        json!(["AAAAAAAA", {"enter": true}])
    );
    tick(&vm);
    assert_eq!(eval(&vm, "return last('status').state"), json!("failed"));
    // A clip typed in the window joins Typed.
    eval(
        &vm,
        "return cb.play({entry = {'c', 'some_dict', 'some_clip'}, opts = {mode = 'loop'}, typed = true})",
    );
    assert_eq!(
        eval(&vm, "return last('typed').list"),
        json!([["c", "some_dict", "some_clip"]])
    );
    // Stop, favourite and copy go where they should.
    assert_eq!(eval(&vm, "return cb.stop({})"), json!({"ok": true}));
    assert_eq!(eval(&vm, "return stops"), json!(1));
    eval(
        &vm,
        &format!("return cb.favourite({{entry = {{'s', '{ARMS}'}}, on = true}})"),
    );
    assert_eq!(
        eval(&vm, "return emitted[#emitted]"),
        json!(["anime:favourite", ["s", ARMS], true])
    );
    assert!(
        vm.fire_net("anime:favourites", None, &[json!([["s", ARMS]])])
            .is_empty()
    );
    assert_eq!(
        eval(&vm, "return last('favourites').list"),
        json!([["s", ARMS]])
    );
    eval(
        &vm,
        &format!("return cb.copy({{entry = {{'s', '{ARMS}'}}, opts = {{enter = false}}}})"),
    );
    assert_eq!(
        eval(&vm, "return printed[#printed]"),
        json!(r#"anim.scenario("03F4C5C7", {enter = false})"#)
    );
    assert_eq!(
        eval(&vm, "return emitted[#emitted]"),
        json!(["anime:code", ["s", ARMS], false])
    );
    eval(
        &vm,
        "return cb.copy({entry = {'c', 'd', 'c'}, opts = {mode = 'once', duration = 3000}})",
    );
    assert_eq!(
        eval(&vm, "return printed[#printed]"),
        json!(r#"anim.play("d", "c", {mode = "once", duration = 3000})"#)
    );
    assert_eq!(
        eval(&vm, "return emitted[#emitted]"),
        json!(["anime:code", ["c", "d", "c"], {"mode": "once", "duration": 3000}])
    );
    // Esc in the page closes it; losing the focus does too.
    assert_eq!(eval(&vm, "return cb.close({})"), json!({"ok": true}));
    assert_eq!(eval(&vm, "return {focus, cleared}"), json!([false, true]));
    assert!(vm.fire_net("anime:open", None, &[json!({})]).is_empty());
    tick(&vm);
    vm.load("lose", "focus = false; cleared = false").unwrap();
    tick(&vm);
    assert_eq!(
        eval(&vm, "return {cleared, last('close') ~= nil}"),
        json!([true, true])
    );
    assert_eq!(
        eval(
            &vm,
            "return cb.play({entry = {'c', 'd', 'c'}, opts = {mode = 'loop'}}).ok"
        ),
        json!(false),
        "closed"
    );
}

#[test]
fn without_the_browser_window_it_says_how_to_play_by_name() {
    let vm = client("en");
    vm.load("no page", "function IsNuiReady() return false end")
        .unwrap();
    assert!(vm.fire_net("anime:open", None, &[json!({})]).is_empty());
    assert_eq!(eval(&vm, "return {focus, #pages}"), json!([false, 0]));
    assert!(
        eval(&vm, "return notes[1]")
            .as_str()
            .unwrap()
            .contains("/anime <dictionary> <clip>")
    );
}

#[test]
fn a_stopping_resource_gives_the_camera_and_focus_back() {
    let vm = client("en");
    assert!(vm.fire_net("anime:open", None, &[json!({})]).is_empty());
    assert!(vm.fire("resource_stopping", &[]).is_empty());
    assert_eq!(eval(&vm, "return {focus, cleared}"), json!([false, true]));
}

/// The page's own logic (tests/page.test.cjs), where Node.js is installed.
#[test]
fn the_page_reads_what_the_game_sends() {
    let test = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("resources/anime/tests/page.test.cjs");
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
