//! The game's control actions a resource may keep from the game
//! (`input.block`), by the names scripts use, and the lock-on interaction
//! controls the `block_lockon` empty-world part keeps ([`LOCKON`]).
//!
//! This is the one place the names meet the game's action ids. In this title
//! an action is a 32-bit hash of its `INPUT_` name, the same name hash
//! `script_markers::joaat` computes (`INPUT_AIM` is `0xF84FA74F`, which the mod
//! already uses as `game_prompt::FOCUS`). So the table holds the names and the
//! ids are worked out from them. These are examples, not a supported list;
//! even a name that resolves to an id still needs proof in the game.

/// `(script name, the game's `INPUT_` name, proven in the game)`.
const ACTIONS: &[(&str, &str, bool)] = &[
    ("attack", "INPUT_ATTACK", false),
    ("aim", "INPUT_AIM", true),
    ("punch", "INPUT_MELEE_ATTACK", false),
    ("grapple", "INPUT_MELEE_GRAPPLE", false),
    ("wheel", "INPUT_OPEN_WHEEL_MENU", false),
    ("jump", "INPUT_JUMP", true),
    ("enter", "INPUT_ENTER", false),
    // A car boot's loadout and longarm actions (the game's data names it as
    // their input).
    ("trunk_menu", "INPUT_OPEN_VEHICLE_TRUNK_MENU", false),
];

/// Script names for controls whose `INPUT_` name is unknown: `(script
/// name, the game's action id)`. The ids come from the game's own data
/// (the inputs of its player actions); none is proven in the game.
const UNNAMED: &[(&str, u32)] = &[
    // A car boot's storage actions: Storage, Stow, Remove, Clear Trunk.
    ("trunk_storage", 0x28CA_46BF),
];

/// The controls of a car boot's own actions, kept at a locked boot. The
/// use button (`INPUT_CONTEXT_A`) is the input of none of the game's player
/// actions, the boot's included.
pub(crate) const TRUNK: &[&str] = &["trunk_menu", "trunk_storage"];

/// The generic interact/use control of many of the game's player actions
/// (pick up, open, loot, request a tow) and of FasterMP's own game
/// interaction (`game_interaction`): never kept by a part or a lock, or
/// SixM's own prompts on people would stop answering.
pub(crate) const GENERIC_INTERACT: u32 = 0xF2BB_78BB;

/// The controls of the game's lock-on interactions with people, which the
/// `block_lockon` empty-world part keeps from the game. Each name is in the
/// game's own help texts; aim and attack are other actions and stay.
pub(crate) const LOCKON: &[&str] = &[
    // Starts an interaction with whoever the player looks at, on foot.
    "INPUT_INTERACT_LOCKON",
    // The same from a vehicle.
    "INPUT_INTERACT_LOCKON_VEH",
    // Talk, greet.
    "INPUT_INTERACT_LOCKON_POS",
    // Threaten someone, such as a shop's staff for the till.
    "INPUT_INTERACT_LOCKON_NEG",
    // Yell at people nearby.
    "INPUT_INTERACT_LOCKON_NEG_ALTERNATE",
    // Rob someone held at gunpoint; may be a plain Y press elsewhere.
    "INPUT_INTERACT_LOCKON_Y",
    // Sell a car to a fence.
    "INPUT_INTERACT_LOCKON_A",
];

/// The control group the game's player input reads: the first argument of
/// `DISABLE_CONTROL_ACTION`. Seen working in the game with aim and jump.
pub(crate) const PLAYER: i32 = 0;

/// What noclip keeps from the game while it holds the player on foot: the
/// walking trio (seen in the game to stop walking only together), sprint,
/// jump, getting into a car and the attacks. Pressing the walk key on the
/// held body crashed the game (#562) and blocking walking ended that.
pub(crate) const STILL_ON_FOOT: &[&str] = &[
    "input_move_ud", "input_move_lr", "input_move_up_only", "input_sprint",
    "jump", "enter", "attack", "aim", "punch", "grapple",
];
/// The same in the car it holds: driving it and getting out. Not yet seen
/// working in the game; a name the game has no action for changes nothing.
pub(crate) const STILL_IN_CAR: &[&str] = &[
    "input_veh_accelerate", "input_veh_brake", "input_veh_move_lr", "input_veh_handbrake",
    "input_veh_exit", "enter", "attack", "aim",
];

/// The camera's look, mouse and right stick alike, kept from the game every
/// frame FasterMP holds the input (a resource page's `SetNuiFocus`, a menu,
/// the console): the runner's own capture does not stop mouse look on every
/// runner, and the general gate (`DISABLE_ALL_CONTROL_ACTIONS`) is a byte
/// mask, not these actions. FiveM's control numbers 1 and 2 stand for the
/// first two. The scaled pair is the same look as the game's camera reads it;
/// a name the game has no action for changes nothing.
pub(crate) const LOOK: &[&str] = &[
    "INPUT_LOOK_LR", "INPUT_LOOK_UD", "INPUT_SCALED_LOOK_LR", "INPUT_SCALED_LOOK_UD",
];

/// The game's actions on each D-pad direction, by pad bit (`input.hide_pad`'s
/// `up` 0x40, `down` 0x80, `left` 0x100, `right` 0x200). These are the
/// title's own per-button control tables, as the PS5 port's menu reads them
/// (`apps/ps5-bridge/game/LeonidaMenu/src/tables/decoded.c`,
/// the D-pad entries); the ids are the same in every build of the title
/// (`INPUT_PHONE` is on Up, `INPUT_VEH_HEADLIGHT` on Right). Disabling them
/// keeps a D-pad press from the game where no hook can keep the button
/// itself from the title's pad reading (Linux).
const DPAD: [(u32, &[u32]); 4] = [
    (0x0040, &[
        0x8F87_BFD6, 0x6319_DB71, 0x0DC1_5ADD, 0x911C_B09E, 0x8CFF_E0A1, 0x7339_01F3,
        0x6BE9_C207, 0x360F_061B, 0x5641_487B, 0x3076_E97C, 0x914F_6EDD, 0xCB73_EFB9,
        0x125A_70E5, 0x4689_11EE, 0x4CF8_71D0, 0x9352_939D, 0xBD38_566B, 0xF3B8_79F1,
        0x6310_BB79, 0x760A_9C6F, 0x59E9_DC49,
    ]),
    (0x0080, &[
        0x8A7B_8833, 0x7DBC_D016, 0x05CA_7C52, 0xB1DA_5574, 0x4403_F97F, 0x7811_4AB3,
        0xCF8A_4ECA, 0xF848_0EED, 0x5726_0F88, 0x2950_2FE5, 0x293B_F09C, 0x0F39_B3D4,
        0x1F6D_95E5, 0x0A1E_5701, 0x8454_3902, 0x548B_5C3F,
    ]),
    (0x0100, &[
        0xA65E_BAB4, 0x1AF8_1D9E, 0xAD7F_CC5B, 0xF2B5_002A, 0x532D_C05E, 0x73AE_2036,
        0x1C69_8089, 0xB671_62ED, 0xF19B_E385, 0xD091_0414, 0x1036_A436, 0x9046_260A,
        0xE4FB_A92E, 0x3C99_CA5C, 0xFCCC_CBD8, 0x540B_2C5C, 0x9EDC_8D65, 0x80F2_8E95,
        0xCD5E_4FF4, 0x877F_1027, 0xCBBC_B0CB, 0x1C69_712E, 0xB727_B129, 0xC977_92B7,
        0x3A87_B2D8, 0x7D7C_F35A, 0x1560_354B, 0xC708_3798, 0x22E0_F7E7, 0xE0D7_5B00,
        0x7851_FB31, 0x6310_BB79, 0xA5FB_9DC0, 0x827E_9EE8,
    ]),
    (0x0200, &[
        0xDEB3_4313, 0x82A9_B758, 0x65F9_EC5B, 0xE323_8029, 0x35FE_20E3, 0x889A_626F,
        0x24E9_4299, 0x8E03_62ED, 0x41E8_0497, 0x7384_6677, 0x6196_69D1, 0xB73B_CA77,
        0xB985_AA5E, 0x2019_0AB4, 0xCD8E_8A8E, 0x83A3_CD53, 0xF72F_6DE8, 0x9E9C_0EE4,
        0x52BE_9169, 0x4CE9_B3CB, 0x08BD_758C, 0xF130_1666, 0x5909_B64B, 0xC870_B7ED,
        0x3909_37FC, 0x51B5_B887, 0x6D13_19BE, 0x3E7C_F9A4, 0x50BA_1A77, 0x5D1B_FA76,
        0x6310_BB79, 0x7DCA_9C75, 0x953B_1C10, 0x6972_3D06, 0x23B3_BDBA, 0x2872_5E5D,
        0xEED1_5F18, 0xC198_9F95,
    ]),
];

/// The game's actions on the A button (0x4: accept, use, sprint, jump...) and on
/// B (0x8: back, reload, crouch...), from the same tables and by the same pad bits.
const FACE: [(u32, &[u32]); 2] = [
    (
        0x0004,
        &[
            0x750C_8010,
            0xD292_8083,
            0x8DDD_C16E,
            0xEF3A_81B7,
            0x5482_C195,
            0xD9D0_E1C0,
            0x739D_6261,
            0x27D1_C284,
            0x1A0D_4342,
            0x0A59_034E,
            0x52C5_C34A,
            0xEB2A_C491,
            0xCDC4_E4E9,
            0x4136_86D7,
            0x6149_0738,
            0x33B2_A8CC,
            0x5734_A944,
            0x1257_E930,
            0x1007_C9C5,
            0x72E5_6985,
            0x65D2_4C98,
            0xCA85_6CEC,
            0x4E6D_CD13,
            0xB5EE_EFB7,
            0xEBF5_3058,
            0x3E35_10F9,
            0x5737_D14A,
            0x5181_713D,
            0xC616_11E6,
            0x832D_9210,
            0x6B4B_1347,
            0xF6BB_7378,
            0x3793_3367,
            0xBE85_93AF,
            0x60D3_9471,
            0xC7B5_340A,
            0x37CD_D50F,
            0x4DAD_D5C3,
            0x43F2_959C,
            0x43DB_F61F,
            0x9D7E_7661,
            0x7976_7699,
            0xF63A_17F9,
            0x6618_57B3,
            0xAABD_B7DE,
            0xB014_1808,
            0x1126_3883,
            0x841E_F93B,
            0xAA56_B926,
            0x9B99_5AE2,
            0x085E_9AC1,
            0x2574_FAB0,
            0x4989_FC43,
            0xD2C9_5F49,
        ],
    ),
    (
        0x0008,
        &[
            0xBD4D_8186,
            0x3B24_C470,
            0x470D_C190,
            0x9F64_627B,
            0xDE54_E22B,
            0xEA42_2238,
            0x9049_22CB,
            0x7490_6321,
            0x3D02_8483,
            0xB282_45D7,
            0xB872_A5B8,
            0x8E90_C7BB,
            0x3085_88E6,
            0x1708_C8B9,
            0x4E42_696E,
            0x2C66_CA1F,
            0x1BC4_2A84,
            0xE909_4BA0,
            0x702C_0B91,
            0xDB09_6B85,
            0xF114_2FE4,
            0x74DB_AFDD,
            0x5B36_90F2,
            0xA5EC_10D8,
            0xED3B_B0FF,
            0x156F_7119,
            0x20A1_5217,
            0x0522_B243,
            0xB006_F331,
            0xF14F_D435,
            0x12AF_F52C,
            0x31CB_D5FD,
            0x0AE6_9619,
            0xD3EC_F82F,
            0x22A3_B800,
            0xB283_18C0,
            0x5B48_F938,
            0xD10A_3A36,
            0x6340_FADA,
            0xB40A_9BDB,
            0xE247_3BF0,
            0x0907_DC75,
            0xCFD5_FC77,
            0xB286_9D28,
            0xE7D4_9E21,
            0x514C_DF47,
            0xBD14_3FC6,
        ],
    ),
];

/// The game's actions on the buttons in `buttons` that this knows: A, B and the
/// D-pad, each once, but for those that are left alone.
pub(crate) fn button_actions(buttons: u32) -> Vec<u32> {
    let face = FACE.iter().filter(|(bit, _)| buttons & bit != 0);
    let mut out: Vec<u32> = face.flat_map(|(_, ids)| ids.iter().copied()).collect();
    out.retain(|id| !DPAD_LEFT_ALONE.contains(id));
    for id in pad_actions(buttons) {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// Actions in those tables the PS5 menu leaves alone when it keeps the D-pad
/// (`suppress_controls` in its `hooks.c`): kept off here the same way.
const DPAD_LEFT_ALONE: &[u32] = &[0x877F_1027, 0x8CFF_E0A1, 0x08BD_758C, 0x37CD_D50F, 0x4989_FC43, 0x7811_4AB3];

/// Every D-pad direction ([`DPAD`]'s bits).
pub(crate) const DPAD_BUTTONS: u32 = 0x0040 | 0x0080 | 0x0100 | 0x0200;

/// The game's actions to disable this frame so that it does not act on the
/// D-pad directions in `buttons` (other buttons are ignored), each once.
pub(crate) fn pad_actions(buttons: u32) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    for (bit, ids) in DPAD {
        if buttons & bit == 0 {
            continue;
        }
        for &id in ids {
            if !DPAD_LEFT_ALONE.contains(&id) && !out.contains(&id) {
                out.push(id);
            }
        }
    }
    out
}

/// Keeps `names` from the game for this frame (`DISABLE_CONTROL_ACTION`,
/// group [`PLAYER`]); the game forgets it at the end of the frame.
pub(crate) fn keep(m: &larp_mod_api::Mod, names: &[&str]) {
    for name in names {
        if let Some(id) = action(name) {
            let args = larp_mod_api::Args::new().int(PLAYER).int(id as i32).bool(false);
            m.call(larp_mod_api::natives::DISABLE_CONTROL_ACTION, &args);
        }
    }
}

/// The action a script name stands for; the name is not case sensitive.
pub(crate) fn action(name: &str) -> Option<u32> {
    if name.len() > 96 { return None; }
    let name = name.to_ascii_lowercase();
    if let Some((_, input, _)) = ACTIONS.iter().find(|(n, ..)| *n == name) {
        return Some(crate::script_markers::joaat(input));
    }
    if let Some((_, id)) = UNNAMED.iter().find(|(n, _)| *n == name) {
        return Some(*id);
    }
    let suffix = name.strip_prefix("input_")?;
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return None;
    }
    let hash = crate::script_markers::joaat(&name);
    (hash != 0).then_some(hash)
}

pub(crate) fn hash(number: f64) -> Option<u32> {
    if number.fract() != 0.0 || !(i32::MIN as f64..=u32::MAX as f64).contains(&number) {
        return None;
    }
    let hash = number as i64 as u32;
    (hash != 0).then_some(hash)
}

/// Bound game-thread native work after opening the name space: one
/// `DISABLE_CONTROL_ACTION` a frame for each blocked action. Room for a
/// ported FiveM menu, whose per-frame blocks map to some 30 of the game's
/// controls (`DisableAllControlActions`).
pub(crate) const PER_RESOURCE: usize = 64;
pub(crate) const ALL: usize = 128;
/// `input.block` claims (action and claim name) one resource may hold at
/// once: two for each action it may block, so the host memory they take is
/// bounded however a script names them.
pub(crate) const CLAIMS_PER_RESOURCE: usize = 2 * PER_RESOURCE;

#[cfg(test)]
mod tests {
    use super::*;

    /// The look controls are the game's own `INPUT_LOOK_` actions (the ids
    /// this title family uses for them), never an action a script's
    /// `input.block` name or SixM's own prompts stand for.
    #[test]
    fn look_is_the_games_look_controls() {
        let ids: Vec<u32> = LOOK.iter().map(|n| action(n).expect(n)).collect();
        assert_eq!(&ids[..2], &[0xA987_235F, 0xD204_7988]);
        let ours = [crate::game_prompt::USE, crate::game_prompt::FOCUS, GENERIC_INTERACT];
        for id in ids {
            assert!(!ours.contains(&id));
            assert!(ACTIONS.iter().all(|(_, input, _)| crate::script_markers::joaat(input) != id));
        }
    }

    /// The menus' accept and back (what the game's own list menu answers to,
    /// `list_menu`) are on A and B, by the bits the pad has everywhere here, and
    /// no action is on both.
    #[test]
    fn a_accepts_and_b_goes_back() {
        use larp_mod_api::pad;
        let (a, b) = (button_actions(pad::A), button_actions(pad::B));
        for name in [
            "input_frontend_accept",
            "input_game_menu_accept",
            "input_context_a",
            "jump",
        ] {
            assert!(a.contains(&action(name).unwrap()), "{name}");
        }
        for name in [
            "input_frontend_cancel",
            "input_game_menu_cancel",
            "input_quit",
        ] {
            assert!(b.contains(&action(name).unwrap()), "{name}");
        }
        assert!(a.iter().all(|id| !b.contains(id)));
        assert!(a.iter().chain(&b).all(|id| !DPAD_LEFT_ALONE.contains(id)));
        assert!(button_actions(pad::LEFT_SHOULDER).is_empty());
        let both = button_actions(pad::A | pad::UP);
        assert!(
            a.iter()
                .chain(&pad_actions(pad::UP))
                .all(|id| both.contains(id))
        );
        assert!(
            both.iter()
                .enumerate()
                .all(|(i, id)| !both[i + 1..].contains(id)),
            "each once"
        );
    }

    #[test]
    fn names_and_ids_are_each_used_once() {
        for (i, (name, input, _)) in ACTIONS.iter().enumerate() {
            assert!(
                ACTIONS[i + 1..]
                    .iter()
                    .all(|(n, x, _)| n != name && x != input),
                "{name} twice"
            );
            assert_eq!(*name, name.to_ascii_lowercase());
        }
    }

    #[test]
    fn each_name_is_pinned_to_its_action_id() {
        let pinned: [(&str, u32); 8] = [
            ("attack", 0x07CE_1E61),
            ("aim", 0xF84F_A74F),
            ("punch", 0xB2F3_77E8),
            ("grapple", 0x2277_FAE9),
            ("wheel", 0xAC4B_D4F1),
            ("jump", 0xD9D0_E1C0),
            ("enter", 0xCEFD_9220),
            ("trunk_menu", 0x16B3_B441),
        ];
        assert_eq!(pinned.len(), ACTIONS.len());
        for (name, id) in pinned {
            assert_eq!(action(name), Some(id), "{name}");
        }
    }

    /// The walking trio is what keeps a player from walking (seen in the
    /// game, docs/modding/reference.md `input.block`): noclip must hold all
    /// three, and every name it keeps must be one the game has an id for.
    #[test]
    fn noclip_keeps_the_walking_controls_and_only_names_with_ids() {
        for walk in ["input_move_ud", "input_move_lr", "input_move_up_only"] {
            assert!(STILL_ON_FOOT.contains(&walk), "{walk}");
        }
        for name in STILL_ON_FOOT.iter().chain(STILL_IN_CAR) {
            assert!(action(name).is_some(), "{name}");
        }
        assert!(STILL_IN_CAR.contains(&"enter") && STILL_ON_FOOT.contains(&"jump"));
    }

    #[test]
    fn each_lockon_control_is_the_joaat_of_its_name_and_no_input_block_alias() {
        let ours = [crate::game_prompt::USE, crate::game_prompt::FOCUS];
        let pinned = [0xF898_2F00, 0x4689_11EE, 0xF63A_17F9, 0x26A1_8F47, 0xCC84_9F51, 0x09A9_2B8B, 0xD10A_3A36];
        assert_eq!(pinned.len(), LOCKON.len());
        for (name, id) in LOCKON.iter().zip(pinned) {
            assert_eq!(action(name), Some(id), "{name}");
            let alias = ACTIONS.iter().any(|(_, input, _)| crate::script_markers::joaat(input) == id);
            assert!(!alias && !ours.contains(&id), "{name}");
        }
    }

    /// The boot's actions are on the trunk menu control and the trunk
    /// storage one (the game's data), not on the use button nor the
    /// generic interact control SixM's own prompts use.
    #[test]
    fn the_boot_controls_are_its_actions_inputs() {
        let ids: Vec<u32> = TRUNK.iter().map(|n| action(n).expect(n)).collect();
        assert_eq!(ids, [0x16B3_B441, 0x28CA_46BF]);
        assert_eq!(action("INPUT_OPEN_VEHICLE_TRUNK_MENU"), Some(0x16B3_B441));
        assert_eq!(action("Trunk_Storage"), Some(0x28CA_46BF));
        for id in ids {
            assert!(id != crate::game_prompt::USE && id != GENERIC_INTERACT);
        }
        for (name, _) in UNNAMED {
            assert!(ACTIONS.iter().all(|(n, ..)| n != name) && *name == name.to_ascii_lowercase());
        }
    }

    /// The D-pad tables are the game's: Up holds the phone, Right the car's
    /// headlights; no D-pad press takes away SixM's own prompts or look.
    #[test]
    fn dpad_actions_are_the_games_and_never_our_own() {
        let up = pad_actions(0x0040);
        assert!(up.contains(&action("INPUT_PHONE").unwrap()));
        assert!(pad_actions(0x0200).contains(&action("INPUT_VEH_HEADLIGHT").unwrap()));
        assert!(pad_actions(0).is_empty() && pad_actions(0x0004 | 0x0400).is_empty(), "A and LB are no D-pad");
        let all = pad_actions(DPAD_BUTTONS);
        let ours = [crate::game_prompt::USE, crate::game_prompt::FOCUS, GENERIC_INTERACT];
        let look: Vec<u32> = LOOK.iter().filter_map(|n| action(n)).collect();
        for id in &all {
            assert!(!ours.contains(id) && !look.contains(id) && !DPAD_LEFT_ALONE.contains(id), "{id:#x}");
            assert_eq!(all.iter().filter(|x| *x == id).count(), 1, "{id:#x} twice");
        }
        assert_eq!(DPAD.iter().fold(0, |m, (bit, _)| m | bit), DPAD_BUTTONS);
    }

    #[test]
    fn a_name_finds_its_action_in_any_case_and_a_wrong_one_none() {
        assert_eq!(action("Aim"), Some(crate::game_prompt::FOCUS));
        assert_eq!(action("ATTACK"), action("attack"));
        assert_eq!(action("menu"), None);
        assert_eq!(action("input_aim"), action("aim"));
        assert_eq!(action("INPUT_DUCK"), Some(crate::script_markers::joaat("INPUT_DUCK")));
        assert_eq!(action("INPUT_"), None);
        assert_eq!(action("INPUT_AIM "), None);
        assert_eq!(hash(f64::from(crate::game_prompt::FOCUS)), action("aim"));
        assert_eq!(hash(f64::from(crate::game_prompt::FOCUS as i32)), action("aim"));
        for invalid in [0.0, 1.5, f64::NAN, f64::INFINITY, u32::MAX as f64 + 1.0] {
            assert_eq!(hash(invalid), None);
        }
    }
}
