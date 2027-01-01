//! `map.open()`: opens the game's own map, as holding its map key does.
//!
//! The map is the title's `INPUT_MAP` control (`0xE31C6A41`, the key held to
//! open the map, V on a keyboard). `SET_CONTROL_VALUE_NEXT_FRAME(0, INPUT_MAP,
//! 1.0)` gives that control as pressed for one frame, and the game opens its
//! map page straight away, as it does for the key: no keystroke is sent to
//! the window. Checked in the game on 2026-12-21: one frame opened it (on
//! foot); a frame while the map is up leaves it open; another control the same way opened
//! nothing. While the console had the keys, the map opened only once it
//! closed, so a call is refused while a box, a menu or a page holds the input.

/// joaat("INPUT_MAP"): the game's map control.
pub const INPUT_MAP: u32 = 0xE31C_6A41;

/// What `map.open` does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Open {
    /// The map is up already: nothing to ask.
    AlreadyOpen,
    /// Another pause page is up, or a box, a menu or a page has the keys.
    Refused,
    /// Give the map control as pressed for a frame.
    Press,
}

/// `map_up`: the map's own page shows; `pause_up`: the map or another pause
/// page shows; `input_held`: a box, a menu or a page holds the input.
pub fn decide(map_up: bool, pause_up: bool, input_held: bool) -> Open {
    if map_up {
        Open::AlreadyOpen
    } else if pause_up || input_held {
        Open::Refused
    } else {
        Open::Press
    }
}

/// Opens the map unless [`decide`] says not to. True when the map is up
/// already or the game took the press.
pub fn open(m: &larp_mod_api::Mod, input_held: bool) -> bool {
    match decide(crate::map_visibility::map_open(), crate::map_visibility::open(), input_held) {
        Open::AlreadyOpen => true,
        Open::Refused => false,
        // The map of the resource whose minimap shows, where there is one.
        Open::Press if crate::minimap::open_big() => true,
        Open::Press => larp_mod_api::script::pad::set_control_value_next_frame(m, 0, INPUT_MAP as i32, 1.0).is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_map_control_is_input_map() {
        assert_eq!(crate::script_markers::joaat("INPUT_MAP"), INPUT_MAP);
    }

    #[test]
    fn presses_only_with_nothing_up_and_the_input_free() {
        assert_eq!(decide(false, false, false), Open::Press);
        assert_eq!(decide(true, true, false), Open::AlreadyOpen, "the map is up: true, no press");
        assert_eq!(decide(true, true, true), Open::AlreadyOpen);
        assert_eq!(decide(false, true, false), Open::Refused, "another pause page");
        assert_eq!(decide(false, false, true), Open::Refused, "the console, a menu or a page has the keys");
    }
}
