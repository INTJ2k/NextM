//! `net.time()`, the clock the server and every game on it read alike, in
//! ms. FiveM's `GetNetworkTime` and `GetNetworkTimeAccurate` are made of it
//! (`fivem/prelude.luau`), so both APIs read the one clock.
//!
//! The host gives the clock ([`set_source`]): the server its own, a game the
//! server's as it reckons it. Without one, or while a game has none (an
//! older server, or before its first answer), it is the resource's own clock
//! (`GetGameTimer`), and the second value says so.

use std::time::Instant;

use crate::Vm;

/// The host's clock, kept with the VM and looked up at each call: a host
/// gives it at any time, before or after the FiveM layer starts.
struct Source(Box<dyn Fn() -> Option<u64>>);

/// Gives `vm` the shared clock: `source` gives it in ms, or nothing while
/// there is none.
pub fn set_source(vm: &Vm, source: impl Fn() -> Option<u64> + 'static) -> Result<(), String> {
    vm.lua().set_app_data(Source(Box::new(source)));
    Ok(())
}

/// `net.time()` for a resource that started at `start`: `ms, shared`.
pub(crate) fn read(lua: &mlua::Lua, start: Instant) -> (u64, bool) {
    match lua.app_data_ref::<Source>().and_then(|s| (s.0)()) {
        Some(ms) => (ms, true),
        None => (
            (start.elapsed().as_secs_f64() * 1000.0).floor() as u64,
            false,
        ),
    }
}

#[cfg(test)]
mod tests {
    use crate::{Limits, Vm};
    use std::cell::Cell;
    use std::rc::Rc;

    fn vm() -> Vm {
        Vm::new("t", Limits::SERVER, |_| {}).unwrap()
    }

    #[test]
    fn without_a_source_it_is_the_resources_own_clock() {
        let vm = vm();
        vm.load(
            "t",
            "function read() local ms, shared = net.time(); return ms, shared, now() * 1000 end",
        )
        .unwrap();
        let (ms, shared, own) = vm
            .get("read")
            .unwrap()
            .call::<(f64, bool, f64)>(())
            .unwrap();
        assert!(!shared);
        assert!((own - ms).abs() < 50.0, "{ms} vs {own}");
    }

    #[test]
    fn a_source_is_read_at_each_call_and_falls_back_while_it_has_none() {
        let vm = vm();
        let clock = Rc::new(Cell::new(None));
        let c = clock.clone();
        super::set_source(&vm, move || c.get()).unwrap();
        vm.load("t", "function read() return net.time() end")
            .unwrap();
        let read = || vm.get("read").unwrap().call::<(u64, bool)>(()).unwrap();
        assert!(!read().1);
        clock.set(Some(987_654));
        assert_eq!(read(), (987_654, true));
        clock.set(Some(987_700));
        assert_eq!(read(), (987_700, true));
    }
}
