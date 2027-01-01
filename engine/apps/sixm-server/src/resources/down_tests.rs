//! A game back under the same id starts without the server's down instruction.
use super::{Admins, Resources, attached};
use larp_net::server::{ServerOptions, start};
use larp_net::{Client, Event, Identity};
use std::time::{Duration, Instant};

#[test]
fn a_reload_restores_the_down_setting_without_another_player_down() {
    struct Own(std::path::PathBuf);
    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("sixm-down-reload-{}-{nanos}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let own = Own(root);
    let dir = own.0.join("keeper");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join("resource.toml"),
        "server_scripts = [\"server.luau\"]\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("server.luau"),
        r#"
        local player, changes = nil, 0
        on("player_down", function() changes += 1 end)
        on("player_joined", function(p)
            if not player then
                player = p.id
                down(player, true, {ragdoll = false})
            end
            net.emit(p.id, "test:joined")
        end)
        register_command("checkdown", function()
            net.emit(player, "test:checked", is_down(player), changes)
        end, {restricted = true})
    "#,
    )
    .unwrap();

    let rt = tokio::runtime::Runtime::new().unwrap();
    let options = ServerOptions {
        bind: (std::net::Ipv4Addr::LOCALHOST, 0).into(),
        ..Default::default()
    };
    let server = rt.block_on(start(options, |_| {})).unwrap();
    let r = Resources::start(&server, own.0.clone(), Admins::default(), |_| {});
    let key = Identity::generate().unwrap();
    let connect = || {
        let identity = Identity::from_pkcs8(key.pkcs8()).unwrap();
        let c = Client::connect(&server.addr.to_string(), "subject", identity).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        let mut received = Vec::new();
        loop {
            for event in c.events() {
                let Event::Script { name, args } = event else {
                    continue;
                };
                match name.as_str() {
                    // The command runs on a later turn, after the join's messages.
                    "test:joined" => {
                        r.console("checkdown");
                    }
                    "test:checked" => {
                        assert_eq!(args, [super::Json::from(true), super::Json::from(1)]);
                        return (c, received);
                    }
                    attached::EVENT if args[0] == "down" => received.push(args),
                    _ => {}
                }
            }
            assert!(Instant::now() < until, "no reply after joining");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let (a, first) = connect();
    let id = a.view().id.unwrap();
    assert_eq!(first, [super::down::args(true, false)]);
    a.close_for_now();
    let (b, replay) = connect();
    assert_eq!(b.view().id, Some(id));
    assert_eq!(replay, first);
    b.close();
}
