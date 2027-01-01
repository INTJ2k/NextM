//! The language this player reads: the one they chose (`lang fr`, kept in
//! `language.txt`), else the game's own (its `GET_CURRENT_LANGUAGE`), else
//! Windows' display language, else English. Resources read it with
//! `locale.get()`; the server is told on joining and on every change
//! (`sixm:locale`), and the resources here hear `locale_changed(code)`.
//!
//! `GET_CURRENT_LANGUAGE` (0x397CA033246E825A) is in the native table but
//! not yet called in this game: its numbers are taken to be the older
//! game's (0 English, 1 French, ... 12 Simplified Chinese,
//! [`sixm_script::locale::GAME_LANGUAGES`]). A number outside them is not
//! used, and Windows' language is.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Mod};
use sixm_script::locale;

const FILE: &str = "language.txt";
/// `GET_CURRENT_LANGUAGE()`: the game's language number.
const GET_CURRENT_LANGUAGE: u64 = 0x397c_a033_246e_825a;
/// How often the game's language is read again (a change in its settings).
const READ_EVERY: Duration = Duration::from_secs(5);

#[derive(Default)]
struct State {
    /// What the player chose; None: automatic.
    chosen: Option<String>,
    /// The game's, as last read.
    game: Option<String>,
    /// Windows' display language, read once.
    system: Option<Option<String>>,
    /// The language in use.
    current: Option<String>,
    read_at: Option<Instant>,
}

static STATE: Mutex<State> = Mutex::new(State {
    chosen: None,
    game: None,
    system: None,
    current: None,
    read_at: None,
});
/// The language changed: to tell the server, and the resources here.
static FOR_SERVER: AtomicBool = AtomicBool::new(false);
/// The server hears a player's language at most every 500 ms and drops the
/// rest: sends are kept this far apart (with room for the network's
/// jitter), and a change in between is sent once the gap has passed.
const SEND_GAP: Duration = Duration::from_millis(750);
static SENDS: Mutex<Pacer> = Mutex::new(Pacer { sent_at: None, pending: false });

/// When the language goes to the server: at once, or once [`SEND_GAP`]
/// has passed since the last send, so the latest one always arrives.
#[derive(Debug)]
struct Pacer {
    sent_at: Option<Instant>,
    pending: bool,
}

impl Pacer {
    /// One tick: `asked`, there is a new language to send. Whether to send now.
    fn due(&mut self, asked: bool, now: Instant) -> bool {
        self.pending |= asked;
        if !self.pending || self.sent_at.is_some_and(|at| now.saturating_duration_since(at) < SEND_GAP) {
            return false;
        }
        self.pending = false;
        self.sent_at = Some(now);
        true
    }
}
static FOR_SCRIPTS: AtomicBool = AtomicBool::new(false);

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The language in use, from the player's choice, the game's and Windows'.
pub(crate) fn choose(chosen: Option<&str>, game: Option<&str>, system: Option<&str>) -> String {
    chosen
        .or(game)
        .or(system)
        .and_then(locale::normalize)
        .unwrap_or_else(|| locale::FALLBACK.to_owned())
}

/// The game's language number as a code; None if the game has no answer
/// or gives a number it isn't known to.
fn game_language(m: &Mod) -> Option<String> {
    let id = m.call(GET_CURRENT_LANGUAGE, &Args::new())?.int();
    locale::from_game_id(i64::from(id)).map(str::to_owned)
}

/// Windows' display language (`fr-FR`), for a game that doesn't say. Not
/// in tests: they read English on every machine.
#[cfg(all(windows, not(test)))]
fn system_language() -> Option<String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
        fn LCIDToLocaleName(locale: u32, name: *mut u16, size: i32, flags: u32) -> i32;
    }
    let mut buf = [0u16; 85];
    // SAFETY: plain Windows calls; the buffer is as long as said.
    let n = unsafe {
        LCIDToLocaleName(
            u32::from(GetUserDefaultUILanguage()),
            buf.as_mut_ptr(),
            buf.len() as i32,
            0,
        )
    };
    let n = usize::try_from(n).ok()?.checked_sub(1)?;
    locale::normalize(&String::from_utf16_lossy(&buf[..n]))
}

#[cfg(any(not(windows), test))]
fn system_language() -> Option<String> {
    None
}

/// Reads the player's choice; once, at load.
pub fn load(m: &Mod) {
    let chosen = std::fs::read_to_string(m.data_dir().join(FILE))
        .ok()
        .and_then(|t| locale::normalize(&t));
    let mut s = state();
    s.chosen = chosen;
    settle(&mut s);
}

/// Works out the language in use again; flags a change.
fn settle(s: &mut State) {
    if s.system.is_none() {
        s.system = Some(system_language());
    }
    let now = choose(
        s.chosen.as_deref(),
        s.game.as_deref(),
        s.system.clone().flatten().as_deref(),
    );
    if s.current.as_deref() != Some(now.as_str()) {
        let first = s.current.is_none();
        s.current = Some(now);
        FOR_SERVER.store(true, Ordering::Relaxed);
        if !first {
            FOR_SCRIPTS.store(true, Ordering::Relaxed);
        }
    }
}

/// Reads the game's language now and then.
pub fn tick(m: &Mod) {
    let due = state().read_at.is_none_or(|at| at.elapsed() >= READ_EVERY);
    if !due {
        return;
    }
    let game = game_language(m);
    let mut s = state();
    s.read_at = Some(Instant::now());
    if game.is_some() && s.game != game {
        s.game = game;
        settle(&mut s);
    }
}

/// The language in use: `fr`, `en`, `pt-BR`...
pub fn current() -> String {
    let mut s = state();
    if s.current.is_none() {
        settle(&mut s);
    }
    s.current
        .clone()
        .unwrap_or_else(|| locale::FALLBACK.to_owned())
}

/// Whether to tell the server the language now (taken once): a change made
/// within [`SEND_GAP`] of the last send waits for it, then the latest goes.
pub fn take_for_server() -> bool {
    let asked = FOR_SERVER.swap(false, Ordering::Relaxed);
    SENDS.lock().unwrap_or_else(|e| e.into_inner()).due(asked, Instant::now())
}

/// The new language, once, for the resources' `locale_changed`.
pub fn take_for_scripts() -> Option<String> {
    FOR_SCRIPTS.swap(false, Ordering::Relaxed).then(current)
}

/// The server is told on every join.
pub fn joined() {
    FOR_SERVER.store(true, Ordering::Relaxed);
}

/// `lang`: says the language and where it is from; `lang <code>` keeps a
/// choice, `lang auto` goes back to the game's.
pub fn command(m: &Mod, arg: Option<&str>) -> Result<String, String> {
    let Some(arg) = arg else {
        // Not while holding the state: the words read the language too.
        let (chosen, game) = {
            let s = state();
            (s.chosen.is_some(), s.game.is_some())
        };
        let from = crate::strings::t(match (chosen, game) {
            (true, _) => "lang.from_choice",
            (false, true) => "lang.from_game",
            (false, false) => "lang.from_system",
        });
        return Ok(crate::strings::t_with(
            "lang.now",
            &[("code", &current()), ("from", &from)],
        ));
    };
    set(m, (!arg.eq_ignore_ascii_case("auto")).then_some(arg))
}

/// Keeps the player's choice (None: automatic) and uses it.
pub fn set(m: &Mod, code: Option<&str>) -> Result<String, String> {
    let chosen = match code {
        Some(c) => Some(
            locale::normalize(c)
                .ok_or_else(|| crate::strings::t_with("lang.bad", &[("code", c)]))?,
        ),
        None => None,
    };
    keep(&m.data_dir(), chosen.as_deref()).map_err(|e| format!("couldn't save that: {e}"))?;
    let mut s = state();
    s.chosen = chosen;
    settle(&mut s);
    drop(s);
    Ok(crate::strings::t_with("lang.set", &[("code", &current())]))
}

/// The choice as the F8 Settings shows it: `auto` or a code.
pub fn chosen() -> String {
    state().chosen.clone().unwrap_or_else(|| "auto".into())
}

fn keep(dir: &std::path::Path, code: Option<&str>) -> std::io::Result<()> {
    let file = dir.join(FILE);
    match code {
        Some(code) => {
            std::fs::create_dir_all(dir)?;
            std::fs::write(file, format!("{code}\n"))
        }
        None => match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_players_choice_then_the_games_then_windows() {
        assert_eq!(choose(Some("fr"), Some("de"), Some("es-ES")), "fr");
        assert_eq!(choose(None, Some("de"), Some("es-ES")), "de");
        assert_eq!(choose(None, None, Some("es_ES")), "es-ES");
        assert_eq!(choose(None, None, None), "en");
        assert_eq!(
            choose(Some("nonsense!"), None, None),
            "en",
            "a choice that is no code is no choice"
        );
    }

    #[test]
    fn a_change_within_the_servers_gap_is_sent_once_it_has_passed() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut p = Pacer { sent_at: None, pending: false };
        assert!(!p.due(false, at(0)), "nothing to say");
        assert!(p.due(true, at(0)), "the first at once");
        // Changed again (twice) within the gap: held, not lost.
        assert!(!p.due(true, at(100)));
        assert!(!p.due(true, at(300)));
        assert!(!p.due(false, at(749)));
        assert!(p.due(false, at(750)), "the latest, once the gap has passed");
        assert!(!p.due(false, at(2000)), "once");
        // A change long after: at once.
        assert!(p.due(true, at(3000)));
    }

    #[test]
    fn the_choice_is_kept_in_a_file() {
        let own = tempfile::tempdir().unwrap();
        let dir = own.path().to_path_buf();
        keep(&dir, None).unwrap();
        keep(&dir, Some("pt-BR")).unwrap();
        assert_eq!(
            locale::normalize(&std::fs::read_to_string(dir.join(FILE)).unwrap()).as_deref(),
            Some("pt-BR")
        );
        keep(&dir, None).unwrap();
        assert!(!dir.join(FILE).exists());
    }
}
