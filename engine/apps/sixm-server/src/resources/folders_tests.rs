//! Resources in `[category]` folders on a running server: how they start, what they reach of each
//! other, and one whose folder is moved while it runs.
use std::sync::{Arc, Mutex};

use larp_net::server::{Server, ServerOptions, start};

use super::*;

/// A resources folder of its own, removed at the end.
struct Folder(PathBuf);

impl Folder {
    fn new(tag: &str, files: &[(&str, &str)]) -> Folder {
        let root =
            std::env::temp_dir().join(format!("sixm-categories-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let folder = Folder(root);
        for (path, text) in files {
            folder.put(path, text);
        }
        folder
    }

    fn put(&self, path: &str, text: &str) {
        let at = self.0.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }

    fn move_to(&self, from: &str, to: &str) {
        let to = self.0.join(to);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        // Something else (a virus scan) may have a file of it open for a moment.
        until("the folder is moved", || {
            std::fs::rename(self.0.join(from), &to).is_ok()
        });
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ok() {
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A server with the resources of `folder`, and what its console says.
struct Running {
    host: Resources,
    lines: Arc<Mutex<Vec<String>>>,
    _server: Server,
    _rt: tokio::runtime::Runtime,
}

impl Running {
    fn new(folder: &Folder) -> Running {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            ..Default::default()
        };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        let lines = Arc::new(Mutex::new(Vec::new()));
        let log = lines.clone();
        let host = Resources::start(&server, folder.0.clone(), Admins::default(), move |l| {
            log.lock().unwrap().push(l)
        });
        Running {
            host,
            lines,
            _server: server,
            _rt: rt,
        }
    }

    fn logged(&self, what: &str) -> bool {
        self.lines.lock().unwrap().iter().any(|l| l.contains(what))
    }

    fn at(&self, what: &str) -> usize {
        until(what, || self.logged(what));
        self.lines
            .lock()
            .unwrap()
            .iter()
            .position(|l| l.contains(what))
            .unwrap()
    }
}

/// Resources in `[category]` folders start under their own names, in the order they depend
/// on each other, and read each other's files as if side by side.
#[test]
fn resources_in_category_folders_run_and_reach_each_other() {
    let folder = Folder::new(
        "reach",
        &[
            (
                "[core]/zlib/fxmanifest.lua",
                "fx_version 'cerulean'\ngame 'gta5'\nshared_script 'lib.lua'\nfiles { 'data.json' }",
            ),
            (
                "[core]/zlib/lib.lua",
                "function FromLib() return 'lib ok' end",
            ),
            ("[core]/zlib/data.json", "{\"a\":1}"),
            (
                "[jobs]/[law]/police/fxmanifest.lua",
                "fx_version 'cerulean'\ngame 'gta5'\nserver_scripts { '@zlib/lib.lua', 'server.lua' }\ndependency 'zlib'",
            ),
            (
                "[jobs]/[law]/police/server.lua",
                "print('police: ' .. FromLib() .. ' ' .. LoadResourceFile('zlib', 'data.json') .. ' ' .. GetResourceState('zlib') .. ' ' .. GetCurrentResourceName())\nSaveResourceFile(GetCurrentResourceName(), 'out.json', '{}')",
            ),
            (
                "[jobs]/taxi/resource.toml",
                "server_scripts = [\"server.luau\"]\n",
            ),
            ("[jobs]/taxi/server.luau", "print('taxi up')"),
            (
                "[old]/taxi/resource.toml",
                "server_scripts = [\"server.luau\"]\n",
            ),
            ("[old]/taxi/server.luau", "print('wrong taxi')"),
        ],
    );
    let root = &folder.0;
    let checked = check_declarations(root, false);
    assert!(
        checked.len() == 1 && checked[0].contains("[jobs]/taxi is used, [old]/taxi is not"),
        "{checked:?}"
    );
    let r = Running::new(&folder);
    until("police", || {
        r.logged("police: lib ok {\"a\":1} started police")
    });
    until("taxi", || r.logged("taxi up"));
    assert!(!r.logged("wrong taxi"));
    assert!(
        r.logged("two resources have this name"),
        "{:?}",
        r.lines.lock().unwrap()
    );
    // Written in its own folder, the line after it said so.
    until("its file", || {
        root.join("[jobs]/[law]/police/out.json").is_file()
    });
    let all = r.host.console("resources");
    assert!(
        all.contains("3 resources") && all.contains("police") && !all.contains("stopped"),
        "{all}"
    );
    // One added while the server runs.
    std::fs::create_dir_all(root.join("[new]/bus")).unwrap();
    std::fs::write(
        root.join("[new]/bus/resource.toml"),
        "server_scripts = [\"server.luau\"]\n",
    )
    .unwrap();
    std::fs::write(root.join("[new]/bus/server.luau"), "print('bus up')").unwrap();
    let said = r.host.console("refresh");
    assert!(
        said.starts_with("4 resources: bus, police, taxi, zlib")
            && said.contains("[old]/taxi is not"),
        "{said}"
    );
    r.host.console("start bus");
    until("bus", || r.logged("bus up"));
    assert!(r.host.console("restart police").contains("restarted"));
    r.host.console("stop taxi");
    assert!(r.host.console("resources").contains("taxi: stopped"));
}

const FX: &str = "fx_version 'cerulean'\ngame 'gta5'\n";

/// A script imported from another category's resource makes that one start first, though no
/// dependency is named, and its manifest can be read before it runs.
#[test]
fn imports_and_manifests_reach_over_categories() {
    let folder = Folder::new(
        "imports",
        &[
            (
                "[a]/app/fxmanifest.lua",
                &format!("{FX}server_scripts {{ '@zcore/imports.lua', 's.lua' }}"),
            ),
            ("[a]/app/s.lua", "print('app: ' .. FromCore())"),
            (
                "[a]/early/fxmanifest.lua",
                &format!("{FX}server_script 's.lua'"),
            ),
            (
                "[a]/early/s.lua",
                "print('early: ' .. tostring(GetResourceMetadata('zcore', 'version', 0)) .. ' ' .. GetResourceState('zcore'))",
            ),
            (
                "[z]/[deep]/zcore/fxmanifest.lua",
                &format!("{FX}version '1.2.3'\nserver_script 's.lua'\nfile 'imports.lua'"),
            ),
            ("[z]/[deep]/zcore/s.lua", "print('zcore up')"),
            (
                "[z]/[deep]/zcore/imports.lua",
                "function FromCore() return 'core ok' end",
            ),
        ],
    );
    assert_eq!(check_declarations(&folder.0, false), Vec::<String>::new());
    let r = Running::new(&folder);
    assert!(
        r.at("zcore up") < r.at("app: core ok"),
        "{:?}",
        r.lines.lock().unwrap()
    );
    r.at("early: 1.2.3 stopped");
    assert!(
        r.at("early: ") < r.at("zcore up"),
        "{:?}",
        r.lines.lock().unwrap()
    );
}

/// Another category's file is read when its manifest shares it, and only then: as side by side.
#[test]
fn only_shared_files_are_read_over_categories() {
    let folder = Folder::new(
        "shared",
        &[
            (
                "[a]/bank/fxmanifest.lua",
                &format!("{FX}file 'open.json'\nserver_script 's.lua'"),
            ),
            ("[a]/bank/s.lua", "print('bank up')"),
            ("[a]/bank/open.json", "open"),
            ("[a]/bank/secret.json", "secret"),
            (
                "[b]/shop/fxmanifest.lua",
                &format!("{FX}server_script 's.lua'\ndependency 'bank'"),
            ),
            (
                "[b]/shop/s.lua",
                "print('shop: ' .. tostring(LoadResourceFile('bank', 'open.json')) .. ' ' .. tostring(LoadResourceFile('bank', 'secret.json')) .. ' ' .. tostring(LoadResourceFile('bank', '../../[b]/shop/s.lua')))",
            ),
        ],
    );
    let r = Running::new(&folder);
    r.at("shop: open nil nil");
}

/// `counts` saves how often it was asked to and says what it had saved when it started.
const COUNTS: &str = "local n = store.get('n') or 0\nprint('starts with ' .. n)\n\
    register_command('count', function() n = n + 1 pcall(store.set, 'n', n) print('counted ' .. n) end)\n\
    on('resource_stopping', function() pcall(store.set, 'last', n) end)";

/// The folder of a running resource is moved to a category: what it saves from then on isn't
/// lost with the old folder, whether it is restarted, stopped, or the server closes.
#[test]
fn what_a_resource_saves_after_its_folder_moved_is_kept() {
    for how in ["restart", "stop", "close"] {
        let folder = Folder::new(
            how,
            &[
                (
                    "counts/resource.toml",
                    "server_scripts = [\"server.luau\"]\n",
                ),
                ("counts/server.luau", COUNTS),
            ],
        );
        let r = Running::new(&folder);
        r.at("starts with 0");
        r.host.console("count");
        assert!(crate::store::flush(Duration::from_secs(10)));
        folder.move_to("counts", "[jobs]/counts");
        r.host.console("count");
        r.at("counted 2");
        // Tried at the old place at least once by now.
        std::thread::sleep(Duration::from_millis(200));
        match how {
            "restart" => {
                let said = r.host.console("restart counts");
                assert!(said.contains("restarted"), "{said}");
                r.at("starts with 2");
            }
            "stop" => assert_eq!(r.host.console("stop counts"), "counts stopped"),
            _ => assert!(r.host.settle(Duration::from_secs(10))),
        }
        assert!(
            crate::store::flush(Duration::from_secs(10)),
            "{how}: a save still waits"
        );
        let kept = std::fs::read_to_string(folder.0.join("[jobs]/counts/store.json")).unwrap();
        let kept: Json = serde_json::from_str(&kept).unwrap();
        assert_eq!(
            (&kept["n"], &kept["last"]),
            (&Json::from(2), &Json::from(2)),
            "{how}"
        );
        assert!(
            !folder.0.join("counts").exists(),
            "{how}: nothing is made at the old place"
        );
    }
}

/// Files a script writes itself, native and FiveM's, go to the folder where it is now too.
#[test]
fn files_written_after_a_move_are_in_the_new_folder() {
    let folder = Folder::new(
        "files",
        &[
            ("notes/resource.toml", "server_scripts = [\"s.luau\"]\n"),
            (
                "notes/s.luau",
                "register_command('note', function() data.write('n.txt', 'kept') print('noted ' .. data.read('n.txt')) end)",
            ),
            (
                "fxnotes/fxmanifest.lua",
                &format!("{FX}server_script 's.lua'"),
            ),
            (
                "fxnotes/s.lua",
                "RegisterCommand('fxnote', function() SetResourceKvp('k', 'v') print('fx ' .. tostring(SaveResourceFile(GetCurrentResourceName(), 'f.json', '{}')) .. ' ' .. tostring(LoadResourceFile(GetCurrentResourceName(), 'f.json'))) end, true)",
            ),
        ],
    );
    let r = Running::new(&folder);
    r.at("resources: 2 started");
    folder.move_to("notes", "[x]/notes");
    folder.move_to("fxnotes", "[x]/[y]/fxnotes");
    r.host.console("note");
    r.at("noted kept");
    r.host.console("fxnote");
    r.at("fx true {}");
    for file in [
        "[x]/notes/data/n.txt",
        "[x]/[y]/fxnotes/f.json",
        "[x]/[y]/fxnotes/kvp.json",
    ] {
        assert!(folder.0.join(file).is_file(), "{file}");
    }
    assert!(!folder.0.join("notes").exists() && !folder.0.join("fxnotes").exists());
}

/// The folder of a running resource is deleted: it is listed and can be stopped, makes no folder
/// again, and what it saved last isn't waited for.
#[test]
fn a_running_resource_whose_folder_was_deleted_holds_nothing_up() {
    let folder = Folder::new(
        "deleted",
        &[
            (
                "[x]/counts/resource.toml",
                "server_scripts = [\"server.luau\"]\n",
            ),
            (
                "[x]/counts/server.luau",
                &format!(
                    "{COUNTS}\nregister_command('note', function() print('note: ' .. tostring(select(2, pcall(data.write, 'n', 'x')))) end)"
                ),
            ),
        ],
    );
    let r = Running::new(&folder);
    r.at("counts  started");
    assert!(crate::store::flush(Duration::from_secs(10)));
    until("deleted", || {
        std::fs::remove_dir_all(folder.0.join("[x]")).is_ok()
    });
    r.host.console("count");
    r.host.console("note");
    r.at("the resource's folder is gone");
    assert!(r.host.console("resources").contains("counts : running"));
    assert_eq!(r.host.console("stop counts"), "counts stopped");
    r.at("what it saved last is not kept");
    assert!(crate::store::flush(Duration::from_secs(10)));
    assert!(!folder.0.join("[x]").exists());
}

/// What a FiveM resource keeps doesn't bring its deleted folder back either: its script is told.
#[test]
fn a_deleted_fivem_resource_makes_no_folder_again() {
    let folder = Folder::new(
        "fxdeleted",
        &[
            (
                "[x]/fx/fxmanifest.lua",
                &format!("{FX}server_script 's.lua'"),
            ),
            (
                "[x]/fx/s.lua",
                "RegisterCommand('keep', function() local ok, why = pcall(SetResourceKvp, 'k', 'v') print('kept: ' .. tostring(ok) .. ' ' .. tostring(why) .. ' ' .. tostring(SaveResourceFile(GetCurrentResourceName(), 'f.json', '{}'))) end, true)",
            ),
        ],
    );
    let r = Running::new(&folder);
    r.at("fx  started");
    until("deleted", || {
        std::fs::remove_dir_all(folder.0.join("[x]")).is_ok()
    });
    r.host.console("keep");
    r.at("kept: ");
    assert!(
        !folder.0.join("[x]").exists(),
        "{:?}",
        r.lines.lock().unwrap()
    );
    assert!(
        r.logged("kept: false") && r.logged("not kept"),
        "{:?}",
        r.lines.lock().unwrap()
    );
}

/// Windows opens a folder by any spelling: `start Police` must not run a second copy of `police`.
#[test]
fn another_spelling_of_a_name_is_the_same_resource() {
    let folder = Folder::new(
        "spelling",
        &[
            (
                "[jobs]/police/resource.toml",
                "server_scripts = [\"s.luau\"]\n",
            ),
            ("[jobs]/police/s.luau", "print('police up')"),
            ("Bank/resource.toml", "server_scripts = [\"s.luau\"]\n"),
            ("Bank/s.luau", "print('bank up')"),
        ],
    );
    if !folder.0.join("bank").exists() {
        return; // A disk that keeps them apart.
    }
    let r = Running::new(&folder);
    r.at("resources: 2 started");
    for (typed, name) in [("Police", "police"), ("bank", "Bank")] {
        let said = r.host.console(&format!("start {typed}"));
        assert!(said.starts_with(&format!("{name} is running")), "{said}");
        let said = r.host.console(&format!("restart {typed}"));
        assert!(said.starts_with(&format!("{name}  restarted")), "{said}");
        assert_eq!(
            r.host.console(&format!("stop {typed}")),
            format!("{name} stopped")
        );
        let said = r.host.console(&format!("ensure {typed}"));
        assert!(said.starts_with(&format!("{name}  started")), "{said}");
    }
    assert!(r.host.console("resources").starts_with("2 resources"));
}
