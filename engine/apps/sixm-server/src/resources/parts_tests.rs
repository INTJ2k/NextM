//! A map part through its life: built, kept, taken from the cache, handed out, damaged.
use super::*;
use crate::resources::tests::{area_resource, every_variant};
use larp_net::server::{ServerOptions, start};

pub(in crate::resources) fn folder(what: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("sixm-parts-{what}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    root
}

pub(in crate::resources) fn part(dir: &Path, cache: Option<&Path>) -> Ready {
    match make("city_1", dir, &BTreeMap::new(), &[], cache) {
        Ok(Made::Part(p)) => *p,
        Ok(Made::Whole(_)) => panic!("made as a resource with scripts"),
        Err(e) => panic!("{e}"),
    }
}

fn files_of(cache: &Path, end: &str) -> Vec<PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(cache).unwrap().flatten().map(|e| e.path())
        .filter(|p| p.is_file() && p.to_string_lossy().ends_with(end)).collect();
    v.sort();
    v
}

pub(in crate::resources) fn quiet(_: String) {}

/// Every kind of game gets the very files it got when parts were started as any other resource,
/// from the cache as from the first build; the main ones come packed too.
#[test]
fn a_part_hands_out_the_files_it_always_did() {
    let root = folder("same");
    let dir = root.join("city_1");
    area_resource(&dir, 10);
    let all = every_variant("city_1", &dir);
    let cache = root.join("cache");
    for (cache, was_cached) in [(None, false), (Some(cache.as_path()), false), (Some(cache.as_path()), true)] {
        let r = part(&dir, cache);
        assert_eq!(r.cached, was_cached);
        assert_eq!(r.sheet.cost[0], 1);
        let held = HeldFiles::at((root.join("held"), true));
        let (main, older, _) = held.keep_part("city_1", r, None, &Default::default(), &quiet);
        let Held::Kept(main) = main else { panic!("kept on disk") };
        let json = (main.body)().unwrap();
        assert_eq!(json, serde_json::to_vec(&all[0]).unwrap());
        assert_eq!(unpack(&(main.packed.unwrap())().unwrap(), json.len()).unwrap(), json);
        assert_eq!((main.hash.as_str(), main.size), (all[0].hash.as_str(), all[0].size()));
        assert_eq!(older.len(), all.len() - 1);
        for (kind, held) in older {
            let Held::Kept(k) = held else { panic!("kept on disk") };
            // Made at the first ask, read back at the next.
            for ask in ["first", "second"] {
                let b: Bundle = serde_json::from_slice(&(k.body)().unwrap()).unwrap();
                assert!(b.is_whole() && b.hash == k.hash && b.size() == k.size, "{kind}, {ask}");
                assert!(all.contains(&b), "{kind}, {ask}");
            }
            let on_disk = root.join("held").join(format!("city_1.{kind}.{}.z", &k.hash[..16]));
            assert!(on_disk.exists());
            // Damaged since: made again, not sent.
            std::fs::write(&on_disk, b"x").unwrap();
            assert!(serde_json::from_slice::<Bundle>(&(k.body)().unwrap()).unwrap().is_whole());
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// The cache holds one set of packed files a part. A changed part, or a damaged file, is built
/// again; a running server keeps the files it started with either way.
#[test]
fn a_changed_or_damaged_part_is_built_again() {
    let root = folder("again");
    let (dir, cache) = (root.join("city_1"), root.join("cache"));
    area_resource(&dir, 10);
    let held = HeldFiles::at((root.join("held"), true));
    let (Held::Kept(first), ..) = held.keep_part("city_1", part(&dir, Some(&cache)), None, &Default::default(), &quiet) else { panic!("kept on disk") };
    let was = (first.body)().unwrap();
    let one = files_of(&cache, ".z");
    assert_eq!(one.len(), 1);

    // Changed: another set takes the first one's place, and the running server is not disturbed.
    area_resource(&dir, 4000);
    let r = part(&dir, Some(&cache));
    assert!(!r.cached && r.sheet.main.hash != first.hash);
    let two = files_of(&cache, ".z");
    assert!(two.len() == 1 && two != one);
    assert_eq!((first.body)().unwrap(), was);

    // Cut short (a full disk, say): noticed at the start.
    std::fs::write(&two[0], b"short").unwrap();
    assert!(!part(&dir, Some(&cache)).cached);
    assert!(part(&dir, Some(&cache)).cached);

    // Damaged at the same length: noticed when a game asks, never sent, and the next start
    // builds it again. (Written through: this server's file is a link to it.)
    let other = HeldFiles::at((root.join("held2"), true));
    let (Held::Kept(k), _, paths) = other.keep_part("city_1", part(&dir, Some(&cache)), None, &Default::default(), &quiet) else { panic!("kept on disk") };
    let mut bytes = std::fs::read(&paths[0]).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    std::fs::write(&paths[0], &bytes).unwrap();
    std::fs::write(&two[0], &bytes).unwrap();
    assert!((k.packed.as_ref().unwrap())().unwrap_err().contains("changed on disk"));
    assert!((k.body)().is_err());
    let r = part(&dir, Some(&cache));
    assert!(!r.cached, "a damaged part was taken from the cache");
    let _ = std::fs::remove_dir_all(&root);
}

/// Without a folder to keep them in, a part's files stay in memory, packed; said once.
#[test]
fn a_part_without_a_folder_is_kept_in_memory() {
    let root = folder("memory");
    let dir = root.join("city_1");
    area_resource(&dir, 10);
    let none = HeldFiles { dir: Err("no folder".into()), own: false, told: Default::default(), lock: None };
    let said = std::cell::RefCell::new(Vec::new());
    for _ in 0..2 {
        let (main, older, paths) = none.keep_part("city_1", part(&dir, None), None, &Default::default(), &|l| said.borrow_mut().push(l));
        assert!(paths.is_empty());
        for held in std::iter::once(main).chain(older.into_values()) {
            let Held::Kept(k) = held else { panic!("packed") };
            assert_eq!(serde_json::from_slice::<Bundle>(&(k.body)().unwrap()).unwrap().hash, k.hash);
        }
    }
    assert_eq!(said.borrow().len(), 1);
    let _ = std::fs::remove_dir_all(&root);
}

/// A part of one wall of 30 x 30 corners that wears a picture.
pub(in crate::resources) fn walled(dir: &Path, x: i32) -> String {
    let n = 30;
    area_resource(dir, x);
    let corners: Vec<String> = (0..n * n).map(|i| {
        let (a, b) = (f64::from(i % n), f64::from(i / n));
        format!("[{:.4},{:.4},{:.4},0,0,1,{:.4},{:.4}]", a * 0.31, b * 0.17, f64::from(i % 7) * 0.05, a / 29., b / 29.)
    }).collect();
    let faces: Vec<String> = (0..n * n).filter(|i| i % n < n - 1 && i / n < n - 1).map(|i| format!("[{i},{},{}]", i + 1, i + n)).collect();
    std::fs::write(dir.join("models/slab.model.json"), format!(r#"{{"version":1,"name":"slab","picture":"wall.png","parts":[
        {{"corners":[{}],"faces":[{}]}}]}}"#, corners.join(","), faces.join(","))).unwrap();
    let png = crate::resources::models::tests::stored_png(64, 64);
    std::fs::write(dir.join("models/wall.png"), &png).unwrap();
    larp_net::update::sha256_hex(&png)
}

pub(in crate::resources) fn compact_of(held: &Held) -> (Bundle, Bundle) {
    let Held::Kept(main) = held else { panic!("kept on disk") };
    let Some(Held::Kept(small)) = main.compact.as_deref() else { panic!("no compact files") };
    let read = |k: &Kept| {
        let json = (k.body)().unwrap();
        assert_eq!(unpack(&(k.packed.as_ref().unwrap())().unwrap(), json.len()).unwrap(), json);
        let b: Bundle = serde_json::from_slice(&json).unwrap();
        assert!(b.is_whole() && b.hash == k.hash && b.size() == k.size);
        b
    };
    (read(main), read(small))
}

/// Games that read them are given a part's files compact, the picture apart and kept once for
/// every part that wears it; the files other games get stay the same ones.
#[test]
fn a_part_is_kept_compact_too_and_its_pictures_once() {
    use sixm_script::{compact as form, content, model_picture as pic};
    let root = folder("compact");
    let (cache, held) = (root.join("cache"), HeldFiles::at((root.join("held"), true)));
    let digest = walled(&root.join("city_1"), 10);
    walled(&root.join("city_2"), 500);
    let plain = every_variant("city_1", &root.join("city_1"));
    for cached in [false, true] {
        for name in ["city_1", "city_2"] {
            let Ok(Made::Part(r)) = make(name, &root.join(name), &BTreeMap::new(), &[], Some(&cache)) else { panic!("{name}") };
            assert_eq!(r.cached, cached);
            assert_eq!(r.sheet.compact.as_ref().unwrap().pictures, [digest.clone()]);
            let (held, _, paths) = held.keep_part(name, *r, None, &Default::default(), &quiet);
            let (main, small) = compact_of(&held);
            if name == "city_1" { assert_eq!(main, plain[0]); }
            assert!(small.size() * 4 < main.size(), "{} of {}", small.size(), main.size());
            assert!(paths.iter().any(|p| p.to_string_lossy().contains(".compact.")));
            // The same paths but the picture's, and every model reads back.
            let shared = pic::shared_for(&digest);
            assert!(main.files.contains_key(&shared) && !small.files.contains_key(&shared));
            assert_eq!(small.files.len() + 1, main.files.len());
            let (maps, models) = content::declared(&small.files).unwrap();
            assert_eq!((maps.len(), models.len()), (1, 1));
            let (_, shapes) = form::read_model(models[0].1, &mut form::MAX_RESOURCE.clone()).unwrap();
            assert_eq!(shapes[0].corners.len(), 900);
        }
    }
    assert_eq!(std::fs::read_dir(cache.join(PICTURES)).unwrap().count(), 1);
    assert_eq!((files_of(&cache, ".z").len(), files_of(&cache, ".zc").len()), (2, 2));

    // The picture as a game that asks gets it.
    let Held::Kept(p) = picture(&cache, &digest) else { panic!("kept on disk") };
    let b: Bundle = serde_json::from_slice(&(p.body)().unwrap()).unwrap();
    assert_eq!((b.name.clone(), b.is_whole()), (format!("picture:{digest}"), true));
    assert_eq!(form::from_base64(&b.files[&pic::shared_for(&digest)]).unwrap(), std::fs::read(root.join("city_1/models/wall.png")).unwrap());
    assert_eq!(p.hash, digest);

    // One that nothing names goes a day after it was written, the others stay.
    let stray = picture_file(&cache, &"ab".repeat(32));
    std::fs::write(&stray, b"x").unwrap();
    sweep_pictures(&cache);
    assert!(stray.exists());
    let old = std::time::SystemTime::now() - Duration::from_secs(2 * 24 * 3600);
    for at in [&stray, &picture_file(&cache, &digest)] {
        std::fs::File::options().write(true).open(at).unwrap().set_modified(old).unwrap();
    }
    sweep_pictures(&cache);
    assert!(!stray.exists() && picture_file(&cache, &digest).exists());

    // Damaged: said, taken away, and the parts that wear it are built again.
    std::fs::write(picture_file(&cache, &digest), b"x").unwrap();
    assert!((p.body)().unwrap_err().contains("changed on disk"));
    let r = part(&root.join("city_1"), Some(&cache));
    assert!(!r.cached && picture_file(&cache, &digest).exists());
    let _ = std::fs::remove_dir_all(&root);
}

/// Without a cache the pictures stay inside; the switch leaves them there too, or everything as is.
#[test]
fn compact_files_hold_their_pictures_where_nothing_keeps_them() {
    let root = folder("inside");
    let dir = root.join("city_1");
    let digest = walled(&dir, 10);
    let bundle = every_variant("city_1", &dir).remove(0);
    let cache = root.join("cache");
    for (how, cache) in [(Compacting::All, None), (Compacting::Models, Some(cache.as_path()))] {
        let (c, body) = compact(&bundle, how, cache, &[], &Default::default()).unwrap();
        assert!(c.pictures.is_empty());
        let b: Bundle = serde_json::from_slice(&unpack(&body, 1 << 20).unwrap()).unwrap();
        assert!(b.files.contains_key(&sixm_script::model_picture::shared_for(&digest)));
    }
    assert!(compact(&bundle, Compacting::Off, Some(&cache), &[], &Default::default()).is_none() && !cache.exists());
    // Kept in memory: handed out all the same.
    let none = HeldFiles { dir: Err("no folder".into()), own: false, told: Default::default(), lock: None };
    let (held, _, paths) = none.keep_part("city_1", part(&dir, None), None, &Default::default(), &quiet);
    assert!(paths.is_empty() && compact_of(&held).1.size() < bundle.size());
    let _ = std::fs::remove_dir_all(&root);
}

/// What the other resources and the console see of a part is what they saw of an area resource
/// with a script runtime of its own: it starts, runs, restarts and stops, and one given a script
/// is a resource like any other from then on.
#[test]
fn scripts_and_the_console_see_a_part_run() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(start(ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), ..Default::default() }, |_| {})).unwrap();
    let root = folder("host");
    let dir = root.join("resources");
    area_resource(&dir.join("city_1"), 10);
    std::fs::write(dir.join("city_1/resource.toml"), "version = \"1.2\"\nwanted = false\narea = true\n\
        maps = [\"maps/a.map.json\"]\nmodels = [\"models/slab.model.json\"]\n").unwrap();
    std::fs::create_dir_all(dir.join("eye")).unwrap();
    std::fs::write(dir.join("eye/fxmanifest.lua"), "fx_version 'cerulean'\ngame 'gta5'\nserver_script 's.lua'\n").unwrap();
    std::fs::write(dir.join("eye/s.lua"), "RegisterCommand('eye', function(_, args)\n\
        print('eye: ' .. GetResourceState(args[1]) .. ' of ' .. GetNumResources())\nend)\n").unwrap();
    std::fs::create_dir_all(dir.join("ear")).unwrap();
    std::fs::write(dir.join("ear/resource.toml"), "server_scripts = [\"s.luau\"]\n").unwrap();
    std::fs::write(dir.join("ear/s.luau"), "for _, e in {'other_resource_started', 'other_resource_stopping'} do\n\
        on(e, function(name) print('ear: ' .. e .. ' ' .. name) end)\nend").unwrap();
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let host = Resources::start(&server, dir.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let heard = |what: &str| {
        let end = Instant::now() + Duration::from_secs(20);
        while !lines.lock().unwrap().iter().any(|l| l.contains(what)) {
            assert!(Instant::now() < end, "never {what:?}: {}", lines.lock().unwrap().join("\n"));
            std::thread::sleep(Duration::from_millis(10));
        }
        lines.lock().unwrap().clear();
    };
    heard("resources: 3 started in");
    let handle = server.handle();
    let given = |hash: &str| handle.resources().iter().any(|r| r.name == "city_1" && r.area.is_some() && r.hash != hash);
    assert!(given(""));
    assert!(host.console("resources").contains("city_1 1.2: running, sent to players near it"), "{}", host.console("resources"));
    let status: Json = serde_json::from_str(&host.console("resources --json")).unwrap();
    let row = status["resources"].as_array().unwrap().iter().find(|r| r["name"] == "city_1").unwrap().clone();
    assert_eq!((&row["running"], &row["version"], &row["kib"]), (&json(true), &json("1.2"), &json(0)));
    host.console("eye city_1");
    heard("eye: started of 3");
    assert!(host.console("start city_1").contains("is running"));

    let said = host.console("restart city_1");
    assert!(said.contains("city_1 1.2 restarted: map part, 1 models"), "{said}");
    heard("ear: other_resource_started city_1");
    assert_eq!(host.console("stop city_1"), "city_1 stopped");
    heard("ear: other_resource_stopping city_1");
    assert!(!given(""));
    host.console("eye city_1");
    heard("eye: stopped of 2");
    assert_eq!(host.console("stop city_1"), "city_1 is not running");

    // A part, then with a script, then a part again.
    assert!(host.console("start city_1").contains("city_1 1.2 started: map part"));
    let toml = std::fs::read_to_string(dir.join("city_1/resource.toml")).unwrap();
    std::fs::write(dir.join("city_1/resource.toml"), format!("{toml}server_scripts = [\"s.luau\"]\n")).unwrap();
    std::fs::write(dir.join("city_1/s.luau"), "print('city speaks')").unwrap();
    let said = host.console("restart city_1");
    assert!(said.contains("restarted: 1 server"), "{said}");
    heard("city speaks");
    assert!(given("") && host.console("resources").contains("city_1 1.2: running, sent to players,"));
    std::fs::write(dir.join("city_1/resource.toml"), &toml).unwrap();
    assert!(host.console("restart city_1").contains("map part"));
    assert!(given("") && host.console("resources").contains("sent to players near it"));
    // One that can't be built says why, and what runs stays.
    std::fs::write(dir.join("city_1/maps/a.map.json"), "{").unwrap();
    assert!(host.console("restart city_1").contains("city_1 not started: "));
    assert!(given(""));
    drop(host);
    let _ = std::fs::remove_dir_all(&root);
}

fn json(v: impl Into<Json>) -> Json {
    v.into()
}
