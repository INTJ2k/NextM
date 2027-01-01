//! The nearest place a person can stand near a point, for `world.safe_spot`
//! and FiveM's `GetSafeCoordForPed`: spawns, and getting a stuck player out.
//!
//! The game's `GET_SAFE_COORD_FOR_PED` answers it. Tested in the game on
//! 2026-12-19: true and a walkable point a few metres away, flags 0, 1 and 16
//! giving the same or a close point. Its out cell takes a vector, so it gets
//! a 16-byte aligned buffer with room to spare, as Kerosene's
//! `src/teleport.cpp` gives it, and only the first three floats are read.

use larp_mod_api::{natives::GET_SAFE_COORD_FOR_PED, Args, Mod, Vector3};

/// The out cell: four floats are the vector, the rest is room to spare.
#[repr(C, align(16))]
struct Out([f32; 16]);

/// A script's place for `world.safe_spot`: none (our own), or all three
/// numbers, finite and on the map.
pub(crate) fn place(x: Option<f64>, y: Option<f64>, z: Option<f64>) -> Result<Option<Vector3>, &'static str> {
    crate::location::place(x, y, z).map_err(|_| "world.safe_spot: x, y and z, finite numbers within 100000, or none")
}

/// The spot the game gave, if it found one and it is a real place on the map.
fn found(ok: bool, out: [f32; 3]) -> Option<Vector3> {
    let [x, y, z] = out;
    (ok && out.iter().all(|v| v.is_finite() && v.abs() <= 100_000.0)).then(|| Vector3::new(x, y, z))
}

/// The nearest spot a person can stand near `at`, only on pavement when
/// `pavement`; None when the game found none or would not answer.
pub(crate) fn near(m: &Mod, at: Vector3, pavement: bool, flags: i32) -> Option<Vector3> {
    let mut out = Out([0.0; 16]);
    let ok = m.call(GET_SAFE_COORD_FOR_PED, &Args::new().vector(at).bool(pavement).ptr(&raw mut out).int(flags))?.bool();
    found(ok, [out.0[0], out.0[1], out.0[2]])
}

#[test]
fn places_and_spots() {
    assert_eq!(place(None, None, None), Ok(None));
    assert!(place(Some(1.0), Some(2.0), Some(3.0)).unwrap().is_some());
    for bad in [(Some(1.0), None, None), (Some(f64::NAN), Some(0.0), Some(0.0)), (Some(200_000.0), Some(0.0), Some(0.0))] {
        assert!(place(bad.0, bad.1, bad.2).unwrap_err().starts_with("world.safe_spot:"), "{bad:?}");
    }
    let spot = found(true, [-343.0, 1174.0, 4.0]).unwrap();
    assert_eq!((spot.x, spot.y, spot.z), (-343.0, 1174.0, 4.0));
    assert!(found(false, [-343.0, 1174.0, 4.0]).is_none(), "the game found none");
    assert!(found(true, [f32::NAN, 0.0, 0.0]).is_none(), "not a number");
    assert!(found(true, [0.0, 0.0, 1e9]).is_none(), "off the map");
}

#[cfg(test)]
mod game_tests {
    //! A fake game for `GET_SAFE_COORD_FOR_PED`: it keeps the words of the
    //! last call and answers through the out cell, as one 16-byte store.
    //! Round numbers have float bits that end in zeros, so the places asked
    //! about avoid them (0 aside): none of their words passes for the cell.
    use super::*;
    use larp_mod_api::{Api, CommandFn, RawPad, RawRow, ScriptStartFn, TickFn, VERSION};
    use std::cell::{Cell, RefCell};
    use std::ffi::{c_char, c_void};

    thread_local! {
        /// The last call: the native and its argument words.
        static ASKED: RefCell<Option<(u64, Vec<u64>)>> = const { RefCell::new(None) };
        /// Whether the game finds a spot, and the four floats it stores in
        /// the out cell; None when it does not take the call.
        static ANSWER: Cell<Option<(bool, [f32; 4])>> = const { Cell::new(None) };
    }

    extern "C" fn invoke(hash: u64, args: *const u64, count: u32, out: *mut u64) -> bool {
        let words = match count {
            0 => Vec::new(),
            // SAFETY: the ABI gives `count` argument words.
            n => unsafe { std::slice::from_raw_parts(args, n as usize) }.to_vec(),
        };
        ASKED.set(Some((hash, words.clone())));
        let Some((found, spot)) = ANSWER.get() else { return false };
        // Stored only where a cell can be: 16-byte aligned and past the
        // first 64 KiB, which is never mapped. No other word the tests send
        // is both, so one out of place fails a test instead of being written
        // through. The tests check the layout themselves: a panic here would
        // end every test, not fail one.
        if let [_, _, _, cell, _] = words[..]
            && cell >= 0x1_0000
            && cell % 16 == 0
        {
            // SAFETY: the cell is the caller's `Out`, 64 bytes.
            unsafe { (cell as *mut [f32; 4]).write(spot) };
        }
        // SAFETY: the ABI supplies four return words.
        unsafe {
            std::ptr::write_bytes(out, 0, 4);
            out.write(u64::from(found));
        }
        true
    }

    macro_rules! unused {
        ($name:ident($($arg:ident: $ty:ty),*) -> $result:ty) => {
            extern "C" fn $name($($arg: $ty),*) -> $result { unreachable!("unexpected host callback") }
        };
    }
    unused!(log(_module: *const c_char, _text: *const c_char) -> ());
    unused!(register(_tick: TickFn, _user: *mut c_void) -> ());
    unused!(key(_key: u32) -> bool);
    unused!(native(_hash: u64) -> bool);
    unused!(ticks() -> u64);
    unused!(command(_name: *const c_char, _command: CommandFn, _user: *mut c_void) -> ());
    unused!(reply(_text: *const c_char) -> ());
    unused!(panel(_surface: u32, _columns: u16, _rows: *const RawRow, _count: u32) -> bool);
    unused!(hide(_surface: u32) -> ());
    unused!(notify(_text: *const c_char, _ms: u32) -> ());
    unused!(toggle(_on: bool) -> ());
    unused!(pad(_out: *mut RawPad) -> bool);
    unused!(data() -> *const c_char);
    unused!(seconds() -> f64);
    unused!(script(_filter: ScriptStartFn, _user: *mut c_void) -> ());
    unused!(typed(_out: *mut u32, _max: u32) -> u32);
    static API: Api = Api {
        size: std::mem::size_of::<Api>() as u32, version: VERSION, log, on_tick: register,
        invoke, key_pressed: key, key_down: key, native_exists: native, tick_count: ticks,
        on_command: command, reply, show_panel: panel, hide_panel: hide, notify,
        capture_input: toggle, pad, pad_pressed: key, data_dir: data, on_unload: register,
        seconds, on_script_start: script, bare_content: toggle, want_text: toggle, typed,
    };

    /// The place goes as two words (x and y, then z), then pavement, the out
    /// cell and the flags as given; the spot is the first three floats the
    /// game stored in the cell.
    #[test]
    fn the_call_lays_out_its_arguments_and_reads_the_spot_from_an_aligned_cell() {
        assert_eq!(std::mem::align_of::<Out>(), 16);
        assert!(std::mem::size_of::<Out>() >= 16, "room for one vector at least");
        let m = Mod::new(&API, "safe-spot-test").unwrap();
        ANSWER.set(Some((true, [-340.5, 1170.25, 4.0, 1.0])));
        let spot = near(&m, Vector3::new(-343.3, 1174.7, 10.1), true, 16).unwrap();
        assert_eq!((spot.x, spot.y, spot.z), (-340.5, 1170.25, 4.0));
        let (hash, words) = ASKED.take().unwrap();
        assert_eq!(hash, GET_SAFE_COORD_FOR_PED);
        let bits = |v: f32| u64::from(v.to_bits());
        assert_eq!(words.len(), 5, "{words:x?}");
        assert_eq!(words[0], bits(-343.3) | (bits(1174.7) << 32));
        assert_eq!(words[1], bits(10.1));
        assert_eq!(words[2], 1, "pavement");
        assert_ne!(words[3], 0);
        assert_eq!(words[3] % 16, 0, "the out cell is 16-byte aligned");
        assert_eq!(words[4], 16, "flags");
        // Off pavement, other flags: the same layout.
        ANSWER.set(Some((true, [1.0, 2.0, 3.0, 0.0])));
        assert!(near(&m, Vector3::new(1.1, 2.2, 3.3), false, 1).is_some());
        let (_, words) = ASKED.take().unwrap();
        assert_eq!((words.len(), words[2], words[4]), (5, 0, 1));
    }

    #[test]
    fn no_spot_when_the_game_finds_none_or_does_not_take_the_call() {
        let m = Mod::new(&API, "safe-spot-test").unwrap();
        ANSWER.set(Some((false, [5.0, 6.0, 7.0, 0.0])));
        assert!(near(&m, Vector3::new(5000.3, 0.0, 0.0), true, 0).is_none(), "found none");
        ANSWER.set(None);
        assert!(near(&m, Vector3::new(5000.3, 0.0, 0.0), true, 0).is_none(), "not taken");
        assert!(ASKED.take().is_some());
    }
}
