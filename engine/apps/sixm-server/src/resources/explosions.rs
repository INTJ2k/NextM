//! `explosion.add` for server scripts: a blast at a place, shown, heard and felt without
//! damage by the players near it ([`Handle::explosion`]). Only with `script_explosions` in
//! server.toml, at most a burst of 8 and then 4 a second for all resources together.

use larp_net::blast::{Blast, Refusal};
use larp_net::server::Handle;
use mlua::{Table, Value};
use sixm_script::Vm;

pub(super) fn bind(vm: &Vm, handle: &Handle) -> Result<(), String> {
    let h = handle.clone();
    vm.function(
        "explosion",
        "add",
        move |_, (at, kind, opts): (Value, Value, Option<Table>)| {
            let a =
                sixm_script::explosion::asked("explosion.add", true, &at, &kind, opts.as_ref())?;
            let blast = Blast {
                audible: a.audible,
                invisible: a.invisible,
                shake: a.shake,
                ..Blast::of(a.kind, a.at, 0)
            };
            Ok(match h.explosion(a.zone, blast) {
                Ok(n) => (Some(n), None),
                Err(why) => (None, Some(said(why))),
            })
        },
    )
}

/// Why none was made, in a script's words.
fn said(why: Refusal) -> String {
    match why {
        Refusal::Off => "script_explosions is off in server.toml".into(),
        Refusal::Kind(k) => format!("kind {k} is not taken (explosion_kinds in server.toml)"),
        why => why.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use larp_net::server::{ServerOptions, start};

    fn server(scripts: bool) -> (tokio::runtime::Runtime, larp_net::server::Server) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            blasts: larp_net::blast::Rules {
                scripts,
                ..Default::default()
            },
            ..Default::default()
        };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        (rt, server)
    }

    #[test]
    fn a_blast_is_made_only_when_the_host_takes_them() {
        let (_rt, on) = server(true);
        let vm = Vm::new("heist", sixm_script::Limits::SERVER, |_| {}).unwrap();
        bind(&vm, &on.handle()).unwrap();
        // Nobody is near: made for no one.
        let said = vm
            .eval("return { explosion.add({ x = 1, y = 2, z = 3 }, 1, { zone = 2, shake = 2 }) }")
            .unwrap();
        assert_eq!(said, serde_json::json!([0]));
        let said = vm
            .eval("return { explosion.add({ x = 1, y = 2, z = 3 }, 7) }")
            .unwrap();
        assert_eq!(
            said,
            serde_json::json!([null, "kind 7 is not taken (explosion_kinds in server.toml)"])
        );
        // At most a burst of 8 for all resources.
        let other = Vm::new("atm", sixm_script::Limits::SERVER, |_| {}).unwrap();
        bind(&other, &on.handle()).unwrap();
        let said = other
            .eval("local n = 0 for i = 1, 20 do if explosion.add({ x = 1, y = 2, z = 3 }, 0) then n += 1 end end return { n, select(2, explosion.add({ x = 1, y = 2, z = 3 }, 0)) }")
            .unwrap();
        let made = said[0].as_u64().unwrap();
        assert!((7..=8).contains(&made), "{said}");
        assert_eq!(said[1], "too many at once");
        let e = vm.load("bad", "explosion.add({ x = 1 }, 0)").unwrap_err();
        assert!(e.contains("explosion.add: the place is"), "{e}");

        let (_rt, off) = server(false);
        let vm = Vm::new("heist", sixm_script::Limits::SERVER, |_| {}).unwrap();
        bind(&vm, &off.handle()).unwrap();
        let said = vm
            .eval("return { explosion.add({ x = 1, y = 2, z = 3 }, 1) }")
            .unwrap();
        assert_eq!(
            said,
            serde_json::json!([null, "script_explosions is off in server.toml"])
        );
    }
}
