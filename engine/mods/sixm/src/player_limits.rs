//! Local empty-world rules (stamina, focus). Remember only changes made to the current ped.
use larp_mod_api::{
    Guid, Mod,
    script::{ped, player},
};
use std::sync::Mutex;

struct Limits {
    entity: Guid,
    previous_drain: Option<f32>,
    reported: Option<f32>,
    disabled: [bool; 2],
    /// Failed tries at giving the changes back.
    tries: u16,
}

static CURRENT: Mutex<Option<Limits>> = Mutex::new(None);

/// The few game calls giving a change back needs, so a test can fail them.
trait Restore {
    /// Whether the ped is still there (`None`: the read failed).
    fn existence(&mut self, entity: Guid) -> Option<bool>;
    /// `None`: the call did not reach the game.
    fn set_drain(&mut self, entity: Guid, rate: f32) -> Option<()>;
    fn enable_ability(&mut self, entity: Guid, slot: i32) -> Option<()>;
}

impl Restore for &Mod {
    fn existence(&mut self, entity: Guid) -> Option<bool> {
        crate::world::existence(self, entity)
    }
    fn set_drain(&mut self, entity: Guid, rate: f32) -> Option<()> {
        ped::set_stamina_depletion_multiplier(self, entity, rate)
    }
    fn enable_ability(&mut self, entity: Guid, slot: i32) -> Option<()> {
        player::special_ability_set_disabled(self, entity, slot, 0)
    }
}

/// Tries to give back a change this long before letting it go: a ped whose
/// calls keep failing must not hold the next ped's rules back for good.
const RESTORE_TRIES: u16 = 600;

impl Limits {
    /// Gives back what this changed on its own ped. Each part is forgotten
    /// only once the game took it back, or the ped is gone; true when
    /// nothing is left to give back (a failed call is tried again later).
    fn restore(&mut self, g: &mut impl Restore) -> bool {
        if self.previous_drain.is_none() && !self.disabled.contains(&true) {
            return true;
        }
        match g.existence(self.entity) {
            // The ped is gone, and its stamina with it.
            Some(false) => return true,
            // Unreadable this tick: keep everything for the next.
            None => return self.gave_up(),
            Some(true) => {}
        }
        if let Some(rate) = self.previous_drain
            && g.set_drain(self.entity, rate).is_some()
        {
            self.previous_drain = None;
        }
        for (slot, changed) in self.disabled.iter_mut().enumerate() {
            if *changed && g.enable_ability(self.entity, slot as i32).is_some() {
                *changed = false;
            }
        }
        (self.previous_drain.is_none() && !self.disabled.contains(&true)) || self.gave_up()
    }

    /// Counts a failed try; true once there have been too many.
    fn gave_up(&mut self) -> bool {
        self.tries = self.tries.saturating_add(1);
        self.tries >= RESTORE_TRIES
    }
}

/// Gives back a change, keeping it for the next try when that failed.
fn clear_with(current: &mut Option<Limits>, g: &mut impl Restore) {
    if let Some(limits) = current.as_mut()
        && limits.restore(g)
    {
        *current = None;
    }
}

pub fn clear(m: &Mod) {
    let mut current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    clear_with(&mut current, &mut { m });
}

/// Every tick while not connected: a try at giving back what leaving could
/// not (a failed call, a ped not readable yet), so the script's rate does not
/// stay on the ped until the next session. Nothing to do once it is given
/// back or let go ([`RESTORE_TRIES`]).
pub fn disconnected_tick(m: &Mod) {
    retry_with(&CURRENT, &mut { m });
}

fn retry_with(current: &Mutex<Option<Limits>>, g: &mut impl Restore) {
    let mut current = current.lock().unwrap_or_else(|e| e.into_inner());
    clear_with(&mut current, g);
}

/// `drain`: the stamina drain to hold (`None`: the game's own);
/// `no_focus`: the player's abilities (focus) off.
pub fn apply(m: &Mod, entity: Guid, drain: Option<f32>, no_focus: bool) {
    let mut current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    if current.as_ref().is_some_and(|old| old.entity != entity) {
        // A new ped: the old one's changes go back first (tried again next
        // tick when that failed, the new ped waiting meanwhile).
        clear_with(&mut current, &mut { m });
        if current.is_some() {
            return;
        }
    }
    let limits = current.get_or_insert_with(|| Limits {
        entity,
        previous_drain: None,
        reported: None,
        disabled: [false; 2],
        tries: 0,
    });
    let Some(drain) = drain else {
        // Stamina left as the game has it: give back a drain changed before.
        // Forgotten only once the game took it, so a failed call is tried again.
        if let Some(rate) = limits.previous_drain
            && ped::set_stamina_depletion_multiplier(m, entity, rate).is_some()
        {
            limits.previous_drain = None;
        }
        focus(m, entity, limits, no_focus);
        return;
    };
    if let Some(rate) = ped::get_stamina_depletion_multiplier(m, entity)
        .filter(|rate| rate.is_finite() && *rate != drain)
    {
        if ped::set_stamina_depletion_multiplier(m, entity, drain).is_some() {
            limits.previous_drain.get_or_insert(rate);
        }
    }
    // Restore spent stamina on entry and cover scripted drains that bypass the multiplier.
    if drain == 0.0
        && let Some((maximum, value)) =
            ped::get_ped_max_stamina(m, entity).zip(ped::get_ped_stamina(m, entity))
        && maximum.is_finite()
        && maximum > 0.0
        && value >= 0.0
        && value < maximum
    {
        ped::restore_ped_stamina(m, entity, maximum - value);
    }
    focus(m, entity, limits, no_focus);
    if limits.reported != Some(drain) {
        let actual = ped::get_stamina_depletion_multiplier(m, entity);
        let enabled = [0, 1].map(|slot| player::is_special_ability_enabled(m, entity, slot));
        let active = [0, 1].map(|slot| player::is_special_ability_active(m, entity, slot));
        m.log(&format!("stamina drain requested={drain} actual={actual:?}, abilities enabled={enabled:?} active={active:?}"));
        limits.reported = Some(drain);
    }
}

/// Focus off (`off`), or given back where this turned it off.
fn focus(m: &Mod, entity: Guid, limits: &mut Limits, off: bool) {
    // The title disables both player ability slots with (PLAYER_PED_ID, slot, 1).
    for (slot, changed) in limits.disabled.iter_mut().enumerate() {
        let slot = slot as i32;
        if off {
            if player::is_special_ability_enabled(m, entity, slot) == Some(true)
                && player::special_ability_set_disabled(m, entity, slot, 1).is_some()
            {
                *changed = true;
            }
        } else if *changed && player::special_ability_set_disabled(m, entity, slot, 0).is_some() {
            *changed = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A game whose calls fail while `failing` is set.
    #[derive(Default)]
    struct Fake {
        failing: bool,
        exists: Option<bool>,
        drain: Vec<(Guid, f32)>,
        enabled: Vec<i32>,
    }

    impl Restore for Fake {
        fn existence(&mut self, _: Guid) -> Option<bool> {
            self.exists
        }
        fn set_drain(&mut self, entity: Guid, rate: f32) -> Option<()> {
            (!self.failing).then(|| self.drain.push((entity, rate)))
        }
        fn enable_ability(&mut self, _: Guid, slot: i32) -> Option<()> {
            (!self.failing).then(|| self.enabled.push(slot))
        }
    }

    fn changed(entity: Guid) -> Option<Limits> {
        Some(Limits { entity, previous_drain: Some(1.0), reported: None, disabled: [true, false], tries: 0 })
    }

    #[test]
    fn a_failed_restore_keeps_the_old_rate_for_the_next_try() {
        let ped = Guid { low: 7, high: 1 };
        let mut current = changed(ped);
        let mut game = Fake { failing: true, exists: Some(true), ..Fake::default() };
        clear_with(&mut current, &mut game);
        assert!(current.is_some(), "the call failed: the old rate is kept");
        // Unreadable this tick: still kept.
        game.exists = None;
        clear_with(&mut current, &mut game);
        assert!(current.is_some());
        game.failing = false;
        game.exists = Some(true);
        clear_with(&mut current, &mut game);
        assert!(current.is_none(), "given back");
        assert_eq!(game.drain, vec![(ped, 1.0)], "on its own ped");
        assert_eq!(game.enabled, vec![0]);
    }

    #[test]
    fn a_restore_that_failed_on_leaving_is_tried_again_on_a_disconnected_tick() {
        let ped = Guid { low: 7, high: 1 };
        let held = Mutex::new(changed(ped));
        let mut game = Fake {
            failing: true,
            exists: Some(true),
            ..Fake::default()
        };
        // Leaving: the call failed.
        retry_with(&held, &mut game);
        assert!(held.lock().unwrap().is_some());
        // Not connected, later ticks: still failing, then the game takes it.
        retry_with(&held, &mut game);
        game.failing = false;
        retry_with(&held, &mut game);
        assert!(held.lock().unwrap().is_none(), "given back on a later tick");
        assert_eq!(game.drain, vec![(ped, 1.0)]);
        assert_eq!(game.enabled, vec![0]);
        // Nothing held: a tick costs the game nothing.
        game.drain.clear();
        retry_with(&held, &mut game);
        assert!(game.drain.is_empty());
    }

    /// A `Mod` over a host whose calls fail while `FAILING` is set; the ped
    /// exists, and every call is noted.
    mod host {
        use larp_mod_api::{Api, CommandFn, Mod, RawPad, RawRow, ScriptStartFn, TickFn, VERSION};
        use std::cell::{Cell, RefCell};
        use std::ffi::{c_char, c_void};

        thread_local! {
            pub static FAILING: Cell<bool> = const { Cell::new(false) };
            pub static CALLS: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
        }

        extern "C" fn invoke(hash: u64, _args: *const u64, _count: u32, out: *mut u64) -> bool {
            CALLS.with_borrow_mut(|c| c.push(hash));
            unsafe { std::ptr::write_bytes(out, 0, 4) };
            if FAILING.get() {
                return false;
            }
            if hash == larp_mod_api::natives::DOES_ENTITY_EXIST {
                unsafe { out.write(1) };
            }
            true
        }

        extern "C" fn log_cb(_module: *const c_char, _text: *const c_char) {}

        macro_rules! unused {
            ($name:ident($($arg:ident: $ty:ty),*) -> $result:ty) => {
                extern "C" fn $name($($arg: $ty),*) -> $result { unreachable!("unexpected host callback") }
            };
        }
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
            size: std::mem::size_of::<Api>() as u32,
            version: VERSION,
            log: log_cb,
            on_tick: register,
            invoke,
            key_pressed: key,
            key_down: key,
            native_exists: native,
            tick_count: ticks,
            on_command: command,
            reply,
            show_panel: panel,
            hide_panel: hide,
            notify,
            capture_input: toggle,
            pad,
            pad_pressed: key,
            data_dir: data,
            on_unload: register,
            seconds,
            on_script_start: script,
            bare_content: toggle,
            want_text: toggle,
            typed,
        };

        pub fn mod_host() -> Mod {
            CALLS.with_borrow_mut(Vec::clear);
            Mod::new(&API, "player-limits-test").unwrap()
        }
    }

    /// The call `net::tick` makes while there is no client: through
    /// `disconnected_tick` and the real game calls, not only `retry_with`.
    #[test]
    fn a_disconnected_tick_gives_back_the_rate_the_game_refused_on_leaving() {
        use larp_mod_api::natives::{ped, player};
        let m = host::mod_host();
        let ped_id = Guid { low: 7, high: 1 };
        *CURRENT.lock().unwrap() = changed(ped_id);
        // Leaving, and the next tick: the game refuses every call.
        host::FAILING.set(true);
        clear(&m);
        disconnected_tick(&m);
        assert!(
            CURRENT.lock().unwrap().is_some(),
            "still held while the game refuses"
        );
        // A later tick, the game takes it.
        host::FAILING.set(false);
        host::CALLS.with_borrow_mut(Vec::clear);
        disconnected_tick(&m);
        assert!(CURRENT.lock().unwrap().is_none(), "given back on the tick");
        let calls = host::CALLS.with_borrow(|c| c.clone());
        assert_eq!(
            calls
                .iter()
                .filter(|&&h| h == ped::_SET_STAMINA_DEPLETION_MULTIPLIER)
                .count(),
            1
        );
        assert_eq!(
            calls
                .iter()
                .filter(|&&h| h == player::_SPECIAL_ABILITY_SET_DISABLED)
                .count(),
            1
        );
        // Nothing held: the next tick makes no call.
        host::CALLS.with_borrow_mut(Vec::clear);
        disconnected_tick(&m);
        assert!(host::CALLS.with_borrow(|c| c.is_empty()));
    }

    #[test]
    fn a_ped_that_is_gone_has_nothing_to_give_back() {
        let mut current = changed(Guid { low: 7, high: 1 });
        let mut game = Fake { exists: Some(false), ..Fake::default() };
        clear_with(&mut current, &mut game);
        assert!(current.is_none());
        assert!(game.drain.is_empty());
    }

    #[test]
    fn a_restore_that_keeps_failing_is_let_go_at_last() {
        let mut current = changed(Guid { low: 7, high: 1 });
        let mut game = Fake { failing: true, exists: Some(true), ..Fake::default() };
        for _ in 1..RESTORE_TRIES {
            clear_with(&mut current, &mut game);
        }
        assert!(current.is_some());
        clear_with(&mut current, &mut game);
        assert!(current.is_none());
    }
}
