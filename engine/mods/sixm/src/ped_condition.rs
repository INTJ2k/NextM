//! Our own character's condition: drunk, out of breath, and how fast it
//! heals. One place for the own `ped.*` and `stamina.*` calls and FiveM's
//! names (`SetPedIsDrunk`, `ResetPlayerStamina`, `RestorePlayerStamina`,
//! `SetPlayerHealthRechargeMultiplier`), so both do the same.
//!
//! All of it was seen in the game on 2026-12-23 (`ours.json`):
//! `_SET_PED_DRUNKNESS(ped, 1, 1.0)` sways the character and the camera,
//! blurs the picture and lowers the focus bar; 0.3 sways less and leaves the
//! focus; a first argument of 0 is sober whatever the second. Stamina 40 of
//! 68 read 68 after `_RESET_PED_STAMINA`; `_RESTORE_PED_STAMINA(ped, 0.1)`
//! gave about a tenth of the most back, 10 filled it. Below 100 health the
//! game heals by itself (about 0.45 a second); `_SET_HEALTH_RECHARGE_MULTIPLIER`
//! 0 held it at 80, 2 healed faster, 1 is the game's own. Only on this
//! screen, as in FiveM: nothing of it goes to the other players.

use larp_mod_api::{Args, Guid, Mod, game, natives as n};

/// The strongest drunkenness taken. Past 1 was not tried in the game.
pub const DRUNK_MOST: f32 = 1.0;

/// The fastest healing taken: 0 to 2 were seen in the game; more is taken
/// up to here, how much faster it heals is not checked.
pub const RECHARGE_MOST: f32 = 10.0;

/// Why a change to our own character did not go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotNow {
    /// There is no character of ours to change (loading, between worlds).
    NoCharacter,
    /// The game did not take the call.
    Refused,
}

impl NotNow {
    pub fn why(self) -> &'static str {
        match self {
            NotNow::NoCharacter => "no character",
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

/// A drunkenness: finite, cut to 0 (sober) to [`DRUNK_MOST`].
pub fn drunk_level(a: f64) -> Option<f32> {
    a.is_finite().then(|| (a as f32).clamp(0.0, DRUNK_MOST))
}

/// A share of the most stamina: finite, cut to 0 to 1.
pub fn share(a: f64) -> Option<f32> {
    a.is_finite().then(|| (a as f32).clamp(0.0, 1.0))
}

/// How fast the character heals: finite, cut to 0 to [`RECHARGE_MOST`].
pub fn recharge(a: f64) -> Option<f32> {
    a.is_finite().then(|| (a as f32).clamp(0.0, RECHARGE_MOST))
}

/// Makes `ped` drunk by `level` (0 to 1), or sober at 0.
pub fn drunk(m: &Mod, ped: Guid, level: f32) -> Result<(), NotNow> {
    let on = level > 0.0;
    call(
        m,
        n::_SET_PED_DRUNKNESS,
        &Args::new()
            .guid(ped)
            .int(on.into())
            .float(if on { level } else { 0.0 }),
    )
}

/// Gives `ped` all its stamina back.
pub fn reset_stamina(m: &Mod, ped: Guid) -> Result<(), NotNow> {
    call(m, n::_RESET_PED_STAMINA, &Args::new().guid(ped))
}

/// Gives `ped` a `share` (0 to 1) of its most stamina back, up to the most.
pub fn restore_stamina(m: &Mod, ped: Guid, share: f32) -> Result<(), NotNow> {
    call(
        m,
        n::_RESTORE_PED_STAMINA,
        &Args::new().guid(ped).float(share),
    )
}

/// How fast `ped` heals by itself below 100 health: 0 not at all, 1 as the
/// game does.
pub fn health_recharge(m: &Mod, ped: Guid, rate: f32) -> Result<(), NotNow> {
    call(
        m,
        n::_SET_HEALTH_RECHARGE_MULTIPLIER,
        &Args::new().guid(ped).float(rate),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vehicle_lights::tests::fake_host;

    const ME: Guid = Guid { low: 41, high: 0 };

    #[test]
    fn levels_shares_and_rates_are_cut() {
        assert_eq!(drunk_level(0.3), Some(0.3));
        assert_eq!(drunk_level(5.0), Some(DRUNK_MOST));
        assert_eq!(drunk_level(-1.0), Some(0.0));
        assert_eq!(share(0.1), Some(0.1));
        assert_eq!(share(10.0), Some(1.0));
        assert_eq!(recharge(2.0), Some(2.0));
        assert_eq!(recharge(99.0), Some(RECHARGE_MOST));
        assert_eq!(recharge(-2.0), Some(0.0));
        for no in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(drunk_level(no), None);
            assert_eq!(share(no), None);
            assert_eq!(recharge(no), None);
        }
    }

    #[test]
    fn the_calls_are_the_ones_seen_in_the_game() {
        let m = fake_host::test_mod();
        fake_host::take_calls();
        drunk(&m, ME, 0.3).unwrap();
        drunk(&m, ME, 0.0).unwrap();
        reset_stamina(&m, ME).unwrap();
        restore_stamina(&m, ME, 0.1).unwrap();
        health_recharge(&m, ME, 0.0).unwrap();
        let f = |x: f32| u64::from(x.to_bits());
        assert_eq!(
            fake_host::take_calls(),
            [
                (n::_SET_PED_DRUNKNESS, vec![41, 0, 1, f(0.3)]),
                (n::_SET_PED_DRUNKNESS, vec![41, 0, 0, f(0.0)]),
                (n::_RESET_PED_STAMINA, vec![41, 0]),
                (n::_RESTORE_PED_STAMINA, vec![41, 0, f(0.1)]),
                (n::_SET_HEALTH_RECHARGE_MULTIPLIER, vec![41, 0, f(0.0)]),
            ]
        );
    }

    #[test]
    fn without_a_character_nothing_is_asked() {
        let m = fake_host::test_mod();
        assert_eq!(me(&m), Err(NotNow::NoCharacter));
        fake_host::answer(n::PLAYER_PED_ID, 41);
        assert_eq!(me(&m), Ok(ME));
    }
}
