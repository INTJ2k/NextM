//! A link (symlink or junction) in a resource that leads out of its folder: start refuses
//! the resource, so the file it leads to reaches no player's download and no script runs it.
use super::*;

/// Makes `at` a link to the folder `to`: a junction on Windows (it needs no rights a test
/// may lack), a symlink elsewhere.
fn link_folder(to: &Path, at: &Path) {
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(at)
            .arg(to)
            .output()
            .is_ok_and(|o| o.status.success());
        assert!(made, "mklink /J {} {}", at.display(), to.display());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, at).unwrap();
}

/// Makes `at` a symlink to the file `to`; false when the system won't (Windows without
/// developer mode or the right to make one).
fn link_file(to: &Path, at: &Path) -> bool {
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(to, at);
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(to, at);
    match made {
        Ok(()) => true,
        Err(e) => {
            eprintln!("skipped the file symlink case: the system refused to make one ({e})");
            false
        }
    }
}

#[test]
fn start_refuses_a_link_out_of_the_resource() {
    let root = OwnedTempDir::new("sixm-links");
    let outside = OwnedTempDir::new("sixm-links-outside");
    std::fs::write(
        outside.path().join("server.toml"),
        "token = \"not for players\"\n",
    )
    .unwrap();
    std::fs::write(
        outside.path().join("server.luau"),
        "print('ran from outside')\n",
    )
    .unwrap();
    let resource = |name: &str, manifest: &str| {
        let dir = root.path().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("resource.toml"),
            format!("autostart = false\n{manifest}"),
        )
        .unwrap();
        std::fs::write(dir.join("client.luau"), "print('client')\n").unwrap();
        std::fs::write(dir.join("notes.txt"), "plain notes\n").unwrap();
        dir
    };
    let client = "client_scripts = [\"client.luau\"]\n";
    resource("plain", &format!("{client}files = [\"notes.txt\"]\n"));
    // A path without `..` whose real path leaves the resource, through a linked folder.
    let dir = resource(
        "folder",
        &format!("{client}files = [\"linked/server.toml\"]\n"),
    );
    link_folder(outside.path(), &dir.join("linked"));
    let dir = resource("script", "server_scripts = [\"linked/server.luau\"]\n");
    link_folder(outside.path(), &dir.join("linked"));
    // A file that is itself a link.
    let dir = resource("file", &format!("{client}files = [\"notes.txt\"]\n"));
    std::fs::remove_file(dir.join("notes.txt")).unwrap();
    let file_link = link_file(&outside.path().join("server.toml"), &dir.join("notes.txt"));

    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 4,
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let l = lines.clone();
    let r = Resources::start(
        &server,
        root.path().to_owned(),
        Admins::default(),
        move |line| l.lock().unwrap().push(line),
    );

    let said = r.console("start plain");
    assert!(
        said.contains("started") && !said.contains("not started"),
        "{said}"
    );
    for (name, path) in [
        ("folder", "linked/server.toml"),
        ("script", "linked/server.luau"),
    ]
    .into_iter()
    .chain(file_link.then_some(("file", "notes.txt")))
    {
        let said = r.console(&format!("start {name}"));
        assert!(
            said.contains(&format!(
                "{name} not started: {path}: not a file within the resource directory"
            )),
            "{said}"
        );
    }
    let log = lines.lock().unwrap().join("\n");
    assert!(!log.contains("ran from outside"), "{log}");
    drop(r);
    drop(server);
    // The links go first, so nothing is removed through them.
    for name in ["folder", "script"] {
        let _ = std::fs::remove_dir(root.path().join(name).join("linked"));
    }
    assert!(outside.path().join("server.toml").is_file());
}
