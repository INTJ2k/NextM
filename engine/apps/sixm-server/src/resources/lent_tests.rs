//! A map's pages kept once in its main resource and worn by its parts: who may name what, what
//! each kind of game gets, and what becomes of it when that resource goes.
use super::*;
use crate::resources::parts::tests::{compact_of, folder, part, quiet, walled};
use crate::resources::tests::every_variant;
use larp_net::server::{ServerOptions, start};
use sixm_script::compact as form;

const WALL: &str = "models/atlas/wall.png";

/// `town`, which lends one picture, and parts beside it that wear it. Returns its SHA-256.
fn town(root: &Path, parts: &[&str]) -> String {
    std::fs::create_dir_all(root.join("town/models/atlas")).unwrap();
    std::fs::write(root.join("town/resource.toml"), format!("pictures = [\"{WALL}\"]\n")).unwrap();
    let mut digest = String::new();
    for (i, p) in parts.iter().enumerate() {
        let dir = root.join(p);
        digest = walled(&dir, 10 + 400 * i as i32);
        std::fs::rename(dir.join("models/wall.png"), root.join("town").join(WALL)).unwrap();
        wear(&dir, &format!("@town/{WALL}"));
    }
    digest
}

fn wear(dir: &Path, name: &str) {
    let at = dir.join("models/slab.model.json");
    let mut m: serde_json::Value = serde_json::from_slice(&std::fs::read(&at).unwrap()).unwrap();
    m["picture"] = name.into();
    std::fs::write(at, m.to_string()).unwrap();
}

fn refused(dir: &Path) -> String {
    match super::super::parts::make("city_1", dir, &BTreeMap::new(), &[], None) {
        Err(e) => e,
        Ok(_) => panic!("taken"),
    }
}

/// A part names only what the manifest of a resource beside it lends: nothing else in that
/// folder, nothing out of it, and only a map part may.
#[test]
fn only_what_a_resource_lends_can_be_named() {
    let root = folder("lent-rules");
    let digest = town(&root, &["city_1"]);
    let (dir, town) = (root.join("city_1"), root.join("town"));
    let (b, _) = borrow(&dir, &format!("@town/{WALL}")).unwrap();
    assert_eq!((b.owner.as_str(), b.path.as_str(), &b.digest), ("town", WALL, &digest));

    // There, a good picture, and not lent; a script; a file that isn't a picture.
    std::fs::copy(town.join(WALL), town.join("models/other.png")).unwrap();
    std::fs::write(town.join("secret.luau"), "print('mine')").unwrap();
    for (name, why) in [
        ("@town/models/other.png", "doesn't lend models/other.png"),
        ("@town/secret.luau", "picture must name a PNG"),
        ("@town/secret.png", "picture must name a PNG"),
        ("@town/models/../secret.png", "picture must name a PNG"),
        ("@../town/models/atlas/wall.png", "picture must name a PNG"),
        ("@town", "picture must name a PNG"),
        ("@TOWN 2/models/atlas/wall.png", "picture must name a PNG"),
        ("@village/models/atlas/wall.png", "there is no resource `village`"),
        ("@town/models/ATLAS/wall.png", "doesn't lend"),
    ] {
        wear(&dir, name);
        let e = refused(&dir);
        assert!(e.contains(why), "{name}: {e}");
    }
    wear(&dir, &format!("@town/{WALL}"));
    assert!(super::super::parts::make("city_1", &dir, &BTreeMap::new(), &[], None).is_ok());

    // What lends is a resource every game runs, and what it lends are pictures in its models.
    for (toml, why) in [
        ("pictures = [\"secret.luau\"]", "expected models/<name>.png"),
        ("pictures = [\"models/../secret.png\"]", "expected models/<name>.png"),
        ("pictures = [\"models/none.png\"]", "models/none.png"),
        ("pictures = [\"models/bad.png\"]", "models/bad.png"),
    ] {
        std::fs::write(town.join("models/bad.png"), "no picture").unwrap();
        let m: Manifest = toml::from_str(toml).unwrap();
        let e = lends(&town, &m).unwrap_err();
        assert!(e.contains(why), "{toml}: {e}");
    }
    let part = std::fs::read_to_string(dir.join("resource.toml")).unwrap();
    std::fs::write(dir.join("resource.toml"), format!("pictures = [\"{WALL}\"]\n{part}")).unwrap();
    assert!(refused(&dir).contains("not an area resource"));
    // A resource with scripts, or one every game takes, holds its pictures itself.
    std::fs::write(dir.join("s.luau"), "").unwrap();
    for toml in [part.replace("area = true", ""), format!("server_scripts = [\"s.luau\"]\n{part}")] {
        std::fs::write(dir.join("resource.toml"), toml).unwrap();
        assert!(refused(&dir).contains("only an area resource without server scripts"));
    }
    std::fs::write(town.join("resource.toml"), format!("area = true\npictures = [\"{WALL}\"]\n")).unwrap();
    std::fs::write(dir.join("resource.toml"), part).unwrap();
    assert!(refused(&dir).contains("is an area resource, which lends nothing"));
    let _ = std::fs::remove_dir_all(&root);
}

/// The part and the resource that lends may be in different categories.
#[test]
fn a_picture_is_lent_over_categories() {
    let root = folder("lent-categories");
    let digest = town(&root, &["city_1"]);
    std::fs::create_dir_all(root.join("[maps]/[core]")).unwrap();
    std::fs::create_dir_all(root.join("[parts]")).unwrap();
    std::fs::rename(root.join("town"), root.join("[maps]/[core]/town")).unwrap();
    std::fs::rename(root.join("city_1"), root.join("[parts]/city_1")).unwrap();
    let dir = root.join("[parts]/city_1");
    let (b, _) = borrow(&dir, &format!("@town/{WALL}")).unwrap();
    assert_eq!(b.digest, digest);
    assert!(same(&dir, &b));
    assert!(super::super::parts::make("city_1", &dir, &BTreeMap::new(), &[], None).is_ok());
    let _ = std::fs::remove_dir_all(&root);
}

/// The page is on disk once and in no part's packed files; a game that reads compact files is
/// told whose it is, and every other one gets the files it would have had with it in the part.
#[test]
fn a_lent_picture_is_kept_once_and_older_games_get_it_inside() {
    let root = folder("lent-once");
    let cache = root.join("cache");
    let names = ["city_1", "city_2", "city_3"];
    let digest = town(&root, &names);
    let held = HeldFiles::at((root.join("held"), true));
    let lending = Arc::new(Lending::default());
    lending.set("town", [digest.clone()].into());
    let png = std::fs::read(root.join("town").join(WALL)).unwrap();
    let shared = pic::shared_for(&digest);
    for cached in [false, true] {
        for name in names {
            let Ok(parts::Made::Part(r)) = parts::make(name, &root.join(name), &BTreeMap::new(), &[], Some(&cache)) else { panic!("{name}") };
            let (kept, older, _) = held.keep_part(name, *r, Some(cache.clone()), &lending, &quiet);
            let (main, small) = compact_of(&kept);
            assert_eq!(form::from_base64(&main.files[&shared]).unwrap(), png);
            assert!(!small.files.contains_key(&shared), "{name}, cached {cached}");
            let side = &small.files[&pic::sidecar_for("models/slab.model.json")];
            let head: pic::Sidecar = serde_json::from_str(&form::head(side).unwrap()).unwrap();
            assert_eq!((head.picture.as_ref(), head.from.as_deref()), (Some(&digest), Some("town")));
            assert!(!main.files[&pic::sidecar_for("models/slab.model.json")].contains("town"), "older games refuse the name");
            // The games before shared pictures too, made from the same.
            let Held::Kept(inline) = &older["inline"] else { panic!("kept on disk") };
            let b: Bundle = serde_json::from_slice(&(inline.body)().unwrap()).unwrap();
            assert!(b.hash == inline.hash && b.files[&pic::sidecar_for("models/slab.model.json")].contains("\"png\""));
            // What it costs a game: the page isn't counted against the part.
            let Held::Kept(k) = &kept else { panic!("kept on disk") };
            let Some(Held::Kept(c)) = k.compact.as_deref() else { panic!("no compact files") };
            assert!(c.cost.is_some_and(|c| c[2] == 0 && (c[1] as usize) < main.size()), "{:?}", c.cost);
        }
    }
    // Neither of a part's two kept files has it.
    let mut kept = 0;
    for e in std::fs::read_dir(&cache).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "z" || x == "zc")) {
        let b: Bundle = serde_json::from_slice(&larp_net::proto::unpack(&std::fs::read(e.path()).unwrap(), 1 << 24).unwrap()).unwrap();
        assert!(!b.files.contains_key(&shared), "{:?}", e.file_name());
        kept += 1;
    }
    assert_eq!(kept, 6);
    assert_eq!(std::fs::read_dir(cache.join("pictures")).unwrap().count(), 1);
    // Asked for once more, they are read back; damaged since, they are made again; and with
    // `town` gone they are given to nobody.
    let (kept_1, ..) = held.keep_part("city_1", part(&root.join("city_1"), Some(&cache)), Some(cache.clone()), &lending, &quiet);
    let main = compact_of(&kept_1).0;
    let on_disk = root.join("held").join(format!("city_1.whole.{}.z", &main.hash[..16]));
    assert!(on_disk.exists());
    assert_eq!(compact_of(&kept_1).0, main);
    std::fs::write(&on_disk, b"x").unwrap();
    assert_eq!(compact_of(&kept_1).0, main);
    lending.set("town", Default::default());
    let Held::Kept(k) = &kept_1 else { panic!("kept on disk") };
    assert!((k.body)().unwrap_err().contains("isn't running") && (k.packed.as_ref().unwrap())().is_err());
    lending.set("town", [digest.clone()].into());
    // The files with the page inside are those of a part that holds it.
    let own = root.join("own/city_1");
    walled(&own, 10);
    let with = every_variant("city_1", &own).remove(0);
    let (kept, ..) = held.keep_part("city_1", part(&root.join("city_1"), Some(&cache)), Some(cache.clone()), &lending, &quiet);
    assert_eq!(compact_of(&kept).0.files.keys().collect::<Vec<_>>(), with.files.keys().collect::<Vec<_>>());

    // Written since: the parts that wear it are built again, and it is another model.
    let was = part(&root.join("city_1"), Some(&cache));
    let at = root.join("town").join(WALL);
    std::fs::write(&at, crate::resources::models::tests::stored_png(128, 64)).unwrap();
    std::fs::File::options().write(true).open(&at).unwrap().set_modified(std::time::SystemTime::now() + Duration::from_secs(5)).unwrap();
    let now = part(&root.join("city_1"), Some(&cache));
    assert!(was.cached() && !now.cached() && was.picks() != now.picks());
    assert!(part(&root.join("city_1"), Some(&cache)).cached());
    let _ = std::fs::remove_dir_all(&root);
}

/// More pages than an older game reads in one part: it gets those that fit, and the models of the
/// others plain.
#[test]
fn pages_past_what_an_older_game_reads_leave_its_models_plain() {
    let mib = 1usize << 20;
    let model = |i: usize| format!("models/m{i}.model.json");
    let digests: Vec<String> = (0..5).map(|i| format!("{i:064}")).collect();
    let mut files: BTreeMap<String, String> = BTreeMap::new();
    for (i, d) in digests.iter().enumerate() {
        files.insert(model(i), "{}".into());
        files.insert(pic::sidecar_for(&model(i)), format!(r#"{{"key":1,"picture":"{d}","uv":[]}}"#));
        files.insert(sixm_script::model_material::sidecar_for(&model(i)), "{}".into());
    }
    let lean = Bundle::new("city_1", vec![], files);
    let models: Vec<String> = (0..5).map(model).collect();
    let mut worn: Vec<Borrowed> = digests.iter().map(|d| Borrowed { owner: "town".into(), path: WALL.into(), digest: d.clone(), len: 0, written: 0, inside: true }).collect();
    let png = |_: &str| Ok("A".repeat(7 * mib));
    let b = whole(&lean, &models, &mut worn, true, png).unwrap();
    assert_eq!(worn.iter().map(|w| w.inside).collect::<Vec<_>>(), [true, true, true, false, false]);
    assert!(b.size() <= larp_net::proto::MAX_BUNDLE);
    for i in 0..5 {
        assert!(b.files.contains_key(&model(i)));
        assert_eq!(b.files.contains_key(&pic::sidecar_for(&model(i))), i < 3);
        assert_eq!(b.files.contains_key(&sixm_script::model_material::sidecar_for(&model(i))), i < 3);
    }
    // The same again from what the sheet says.
    assert_eq!(whole(&lean, &models, &mut worn, false, png).unwrap(), b);
}

/// Parts start only beside the resource that lends them their pages, and lose them with it: the
/// pictures are handed out no more, an older game's ask is refused, and nothing else stops.
#[test]
fn parts_wear_a_resources_pictures_while_it_runs() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(start(ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), ..Default::default() }, |_| {})).unwrap();
    let root = folder("lent-host");
    let dir = root.join("resources");
    std::fs::create_dir_all(dir.join(".cache")).unwrap();
    // Before `town` in every order but the one that counts.
    let digest = town(&dir, &["a_city", "z_city"]);
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let host = Resources::start(&server, dir.clone(), Admins::default(), move |line| l.lock().unwrap().push(line));
    let end = Instant::now() + Duration::from_secs(20);
    while !lines.lock().unwrap().iter().any(|l| l.contains("resources: 3 started in")) {
        assert!(Instant::now() < end, "{}", lines.lock().unwrap().join("\n"));
        std::thread::sleep(Duration::from_millis(10));
    }
    let handle = server.handle();
    let told = |name: &str| handle.resources().iter().any(|r| r.name == name);
    assert!(told("town") && told("a_city") && told("z_city"), "each game knows whether `town` runs");
    assert_eq!(handle.pictures(), [digest.clone()]);

    host.console("stop town");
    assert!(handle.pictures().is_empty() && told("a_city") && told("z_city"));
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("2 of the 2 map parts that wear its pictures")));
    let said = host.console("restart a_city");
    assert!(said.contains("a_city not started: it wears models/atlas/wall.png of `town`, which isn't running"), "{said}");
    host.console("start town");
    assert_eq!(handle.pictures(), [digest.clone()]);
    assert!(host.console("restart a_city").contains("a_city  restarted"));
    host.console("restart town");
    assert_eq!(handle.pictures(), [digest.clone()]);

    // Another picture under the same name: worn once the parts are started again.
    std::fs::write(dir.join("town").join(WALL), crate::resources::models::tests::stored_png(128, 64)).unwrap();
    let said = host.console("restart z_city");
    assert!(said.contains("which changed since that started: restart `town`"), "{said}");
    host.console("restart town");
    assert!(handle.pictures().is_empty(), "nobody wears the new one yet");
    assert!(host.console("restart z_city").contains("restarted"));
    let now = handle.pictures();
    assert!(now.len() == 1 && now[0] != digest);
    drop(host);
    let _ = std::fs::remove_dir_all(&root);
}
