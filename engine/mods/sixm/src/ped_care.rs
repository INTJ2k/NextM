//! Our own character's looks and falls, and the shake of the game camera:
//! one place for the own `ped.*` and `camera.*` calls and FiveM's names
//! (`ClearPedBloodDamage`, `SetPedCanRagdoll`, `ShakeGameplayCam` and the
//! rest), so both do the same.
//!
//! All of it was seen in the game on 2026-12-23 (`ours.json`): wet and dry
//! at once; `CLEAR_PED_BLOOD_DAMAGE` takes the blood and the earth of a fall
//! away at once, where `CLEAR_PED_ENV_DIRT` showed nothing; ragdoll off makes
//! a fall stiff and lasts through a death; the bike states 0 to 2 as in
//! FiveM; seven shakes by their joaat. Sweat, the combat walk, the time in
//! and under water and the turn of the head followed on the same day. Only
//! on this screen, as in FiveM: nothing of it goes to the other players.

use larp_mod_api::{Args, Guid, Mod, game, natives as n};

/// The camera shakes this game was seen to take, by FiveM's names.
/// `ROAD_VIBRATION_SHAKE` was tried and did not shake.
pub const SHAKES: [&str; 7] = [
    "HAND_SHAKE",
    "DRUNK_SHAKE",
    "SMALL_EXPLOSION_SHAKE",
    "MEDIUM_EXPLOSION_SHAKE",
    "LARGE_EXPLOSION_SHAKE",
    "JOLT_SHAKE",
    "VIBRATE_SHAKE",
];

/// The strongest shake taken: the game takes more, but past 10 the view is
/// lost, and no script needs it.
pub const SHAKE_MOST: f32 = 10.0;

/// The joaat of a shake in [`SHAKES`], any case; None for another name.
pub fn shake_hash(name: &str) -> Option<u32> {
    let name = name.to_ascii_uppercase();
    SHAKES
        .contains(&name.as_str())
        .then(|| crate::script_markers::joaat(&name))
}

/// A shake's strength: finite, cut to 0 to [`SHAKE_MOST`].
pub fn amplitude(a: f64) -> Option<f32> {
    a.is_finite().then(|| (a as f32).clamp(0.0, SHAKE_MOST))
}

/// How easily the character falls off a bike, as FiveM numbers it: the
/// index is the state. 0 to 2 seen in the game, 3 not tried.
pub const BIKE_FALLS: [&str; 4] = ["normal", "never", "easy", "hard"];

/// The bike fall state named `how`, as in [`BIKE_FALLS`].
pub fn bike_fall_state(how: &str) -> Option<i32> {
    BIKE_FALLS.iter().position(|&h| h == how).map(|i| i as i32)
}

/// Why a change to our own character did not go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotNow {
    /// There is no character of ours to change (loading, between worlds).
    NoCharacter,
    /// It lies limp: ragdoll off now could crash the game. Ask again later.
    Limp,
    /// The game did not take the call.
    Refused,
}

impl NotNow {
    pub fn why(self) -> &'static str {
        match self {
            NotNow::NoCharacter => "no character",
            NotNow::Limp => "lying limp now: ask again in a moment",
            NotNow::Refused => "the game refused",
        }
    }
}

fn call(m: &Mod, native: u64, args: &Args) -> Result<(), NotNow> {
    m.call(native, args).map(|_| ()).ok_or(NotNow::Refused)
}

/// Our own character, if there is one.
pub fn me(m: &Mod) -> Result<Guid, NotNow> {
    game::player_ped(m).ok_or(NotNow::NoCharacter)
}

/// Takes the blood off `ped`, and the earth a fall left on it.
pub fn clear_blood(m: &Mod, ped: Guid) -> Result<(), NotNow> {
    call(m, n::CLEAR_PED_BLOOD_DAMAGE, &Args::new().guid(ped))
}

/// Dries `ped` at once.
pub fn dry(m: &Mod, ped: Guid) -> Result<(), NotNow> {
    call(m, n::CLEAR_PED_WETNESS, &Args::new().guid(ped))
}

/// Whether `ped` goes limp from the game's knocks and falls. Off is never
/// asked of a body lying limp: the game frees that body's ragdoll on its own
/// workers, and both at a time crash it (see `limp_guard`). On is always
/// safe. FasterMP's own falls (`world::trigger_nm_ragdoll`) switch it on
/// again before they knock the character over.
pub fn can_ragdoll(m: &Mod, ped: Guid, on: bool) -> Result<(), NotNow> {
    if !on
        && m.call(n::IS_PED_RAGDOLL, &Args::new().guid(ped))
            .is_none_or(|r| r.bool())
    {
        return Err(NotNow::Limp);
    }
    call(
        m,
        n::SET_PED_CAN_RAGDOLL,
        &Args::new().guid(ped).int(on.into()),
    )
}

/// How easily `ped` falls off a bike: a state of [`BIKE_FALLS`].
pub fn bike_fall(m: &Mod, ped: Guid, state: i32) -> Result<(), NotNow> {
    call(
        m,
        n::SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE,
        &Args::new().guid(ped).int(state),
    )
}

/// Shakes the game camera until it is stopped.
pub fn shake(m: &Mod, hash: u32, amplitude: f32) -> Result<(), NotNow> {
    call(
        m,
        n::SHAKE_GAMEPLAY_CAM,
        &Args::new().hash(hash).float(amplitude),
    )
}

/// The running shake's strength.
pub fn shake_amplitude(m: &Mod, amplitude: f32) -> Result<(), NotNow> {
    call(
        m,
        n::SET_GAMEPLAY_CAM_SHAKE_AMPLITUDE,
        &Args::new().float(amplitude),
    )
}

/// Stops the shake: at once, or dying away over about 2 s.
pub fn stop_shake(m: &Mod, now: bool) -> Result<(), NotNow> {
    call(m, n::STOP_GAMEPLAY_CAM_SHAKING, &Args::new().bool(now))
}

/// Whether the game camera shakes, also while a stop dies away.
pub fn shaking(m: &Mod) -> bool {
    m.call(n::IS_GAMEPLAY_CAM_SHAKING, &Args::new())
        .is_some_and(|r| r.bool())
}

/// The most sweat taken, as FiveM counts it (0 dry).
pub const SWEAT_MOST: f32 = 100.0;

/// The longest time in or under water taken, in seconds.
pub const WATER_MOST: f32 = 3600.0;

/// A number in 0 to `most`, or None when it is not finite or outside.
pub fn within(v: f64, most: f32) -> Option<f32> {
    (v.is_finite() && (0.0..=most as f64).contains(&v)).then_some(v as f32)
}

/// How sweaty `ped` looks, 0 to [`SWEAT_MOST`]. Seen in the game: 100
/// sweaty, 0 not.
pub fn sweat(m: &Mod, ped: Guid, level: f32) -> Result<(), NotNow> {
    call(m, n::SET_PED_SWEAT, &Args::new().guid(ped).float(level))
}

/// Holds `ped` in the game's crouched combat walk, or lets it go. The game
/// was not seen to switch it on by itself, also while aiming and shooting.
pub fn action_mode(m: &Mod, ped: Guid, on: bool) -> Result<(), NotNow> {
    call(
        m,
        n::SET_PED_USING_ACTION_MODE,
        &Args::new().guid(ped).bool(on).int(-1),
    )
}

/// Whether `ped` walks in the combat walk now.
pub fn in_action_mode(m: &Mod, ped: Guid) -> bool {
    m.call(n::IS_PED_USING_ACTION_MODE, &Args::new().guid(ped))
        .is_some_and(|r| r.bool())
}

/// How long `ped` stays in water before it is hurt (`surface`, also at the
/// surface), and how long under water (`under`), in seconds. Seen in the
/// game at 5 and 60 s each.
pub fn water_time(
    m: &Mod,
    ped: Guid,
    surface: Option<f32>,
    under: Option<f32>,
) -> Result<(), NotNow> {
    if let Some(s) = surface {
        call(
            m,
            n::SET_PED_MAX_TIME_IN_WATER,
            &Args::new().guid(ped).float(s),
        )?;
    }
    if let Some(s) = under {
        call(
            m,
            n::SET_PED_MAX_TIME_UNDERWATER,
            &Args::new().guid(ped).float(s),
        )?;
    }
    Ok(())
}

/// Whether `ped` turns its head to the people and things near it, and
/// with the camera. Off, seen in the game: the head stays still.
pub fn look_around(m: &Mod, ped: Guid, on: bool) -> Result<(), NotNow> {
    call(
        m,
        n::SET_PED_CAN_HEAD_IK,
        &Args::new().guid(ped).int(on.into()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vehicle_lights::tests::fake_host;

    const ME: Guid = Guid { low: 41, high: 0 };

    #[test]
    fn names_states_and_strengths_are_checked() {
        assert_eq!(shake_hash("DRUNK_SHAKE"), Some(0x3820_8C89));
        assert_eq!(shake_hash("hand_shake"), Some(0xEC6A_A82D));
        for no in ["ROAD_VIBRATION_SHAKE", "", "DRUNK"] {
            assert_eq!(shake_hash(no), None, "{no}");
        }
        assert_eq!(amplitude(3.0), Some(3.0));
        assert_eq!(amplitude(50.0), Some(SHAKE_MOST));
        assert_eq!(amplitude(-1.0), Some(0.0));
        assert_eq!(amplitude(f64::NAN), None);
        assert_eq!(amplitude(f64::INFINITY), None);
        let states: Vec<_> = BIKE_FALLS.iter().map(|h| bike_fall_state(h)).collect();
        assert_eq!(states, [Some(0), Some(1), Some(2), Some(3)]);
        assert_eq!(bike_fall_state("Never"), None);
    }

    #[test]
    fn ragdoll_off_waits_while_the_body_lies_limp() {
        let m = fake_host::test_mod();
        fake_host::take_calls();
        assert_eq!(can_ragdoll(&m, ME, false), Ok(()));
        fake_host::answer(n::IS_PED_RAGDOLL, 1);
        assert_eq!(can_ragdoll(&m, ME, false), Err(NotNow::Limp));
        assert_eq!(can_ragdoll(&m, ME, true), Ok(()));
        let set: Vec<_> = fake_host::take_calls()
            .into_iter()
            .filter(|(h, _)| *h == n::SET_PED_CAN_RAGDOLL)
            .map(|(_, a)| a)
            .collect();
        assert_eq!(set, [vec![41, 0, 0], vec![41, 0, 1]]);
    }

    #[test]
    fn the_calls_are_the_ones_seen_in_the_game() {
        let m = fake_host::test_mod();
        fake_host::take_calls();
        clear_blood(&m, ME).unwrap();
        dry(&m, ME).unwrap();
        bike_fall(&m, ME, 2).unwrap();
        shake(&m, 0x3820_8C89, 1.0).unwrap();
        shake_amplitude(&m, 3.0).unwrap();
        stop_shake(&m, true).unwrap();
        assert_eq!(
            fake_host::take_calls(),
            [
                (n::CLEAR_PED_BLOOD_DAMAGE, vec![41, 0]),
                (n::CLEAR_PED_WETNESS, vec![41, 0]),
                (n::SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE, vec![41, 0, 2]),
                (
                    n::SHAKE_GAMEPLAY_CAM,
                    vec![0x3820_8C89, 1.0f32.to_bits() as u64]
                ),
                (
                    n::SET_GAMEPLAY_CAM_SHAKE_AMPLITUDE,
                    vec![3.0f32.to_bits() as u64]
                ),
                (n::STOP_GAMEPLAY_CAM_SHAKING, vec![1]),
            ]
        );
        assert!(!shaking(&m));
        fake_host::answer(n::IS_GAMEPLAY_CAM_SHAKING, 1);
        assert!(shaking(&m));
    }
    #[test]
    fn body_calls_are_the_ones_seen_in_the_game() {
        let m = fake_host::test_mod();
        fake_host::take_calls();
        sweat(&m, ME, 100.0).unwrap();
        action_mode(&m, ME, true).unwrap();
        water_time(&m, ME, Some(5.0), None).unwrap();
        water_time(&m, ME, None, Some(60.0)).unwrap();
        water_time(&m, ME, Some(600.0), Some(5.0)).unwrap();
        look_around(&m, ME, false).unwrap();
        let f = |x: f32| x.to_bits() as u64;
        assert_eq!(
            fake_host::take_calls(),
            [
                (n::SET_PED_SWEAT, vec![41, 0, f(100.0)]),
                (n::SET_PED_USING_ACTION_MODE, vec![41, 0, 1, 0xFFFF_FFFF]),
                (n::SET_PED_MAX_TIME_IN_WATER, vec![41, 0, f(5.0)]),
                (n::SET_PED_MAX_TIME_UNDERWATER, vec![41, 0, f(60.0)]),
                (n::SET_PED_MAX_TIME_IN_WATER, vec![41, 0, f(600.0)]),
                (n::SET_PED_MAX_TIME_UNDERWATER, vec![41, 0, f(5.0)]),
                (n::SET_PED_CAN_HEAD_IK, vec![41, 0, 0]),
            ]
        );
        assert!(!in_action_mode(&m, ME));
        fake_host::answer(n::IS_PED_USING_ACTION_MODE, 1);
        assert!(in_action_mode(&m, ME));
        assert_eq!(within(100.0, SWEAT_MOST), Some(100.0));
        assert_eq!(within(100.5, SWEAT_MOST), None);
        assert_eq!(within(-1.0, WATER_MOST), None);
        assert_eq!(within(f64::NAN, WATER_MOST), None);
    }
}
