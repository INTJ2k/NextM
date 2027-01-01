//! VODKA and larp sample F7 through the runner's GetAsyncKeyState import.
//! The runner saves first_person before applying it. Read that choice
//! instead of inferring it from a scripted camera.
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct View {
    lock: Option<(String, bool)>,
    restore: Option<bool>,
    press: Option<Instant>,
    check: Option<Instant>,
    attempts: u8,
    /// A script changed what it wants, and the saved view was not looked at since.
    asked: bool,
}

static VIEW: LazyLock<Mutex<View>> = LazyLock::new(Default::default);

fn setting(text: &str) -> Option<bool> {
    text.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        if key.trim() != "first_person" {
            return None;
        }
        match value.trim() {
            "on" => Some(true),
            "off" | "default" => Some(false),
            _ => None,
        }
    })
}

fn current() -> Option<bool> {
    let data = std::env::var_os("LARP_DATA_DIR")
        .filter(|p| !p.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| Some(crate::crash::logs()?.parent()?.join("data")))?;
    setting(&std::fs::read_to_string(data.join("7952987A/settings.ini")).ok()?)
}

impl View {
    fn key(&self, now: Instant) -> Option<bool> {
        if let Some(start) = self.press {
            let elapsed = now.duration_since(start);
            // A release on both sides of one rising edge.
            if elapsed < Duration::from_millis(300) {
                return Some((50..200).contains(&elapsed.as_millis()));
            }
        }
        self.lock.as_ref().map(|_| false)
    }

    fn release(&mut self, owner: &str) {
        if self.lock.as_ref().is_some_and(|(name, _)| name == owner) {
            self.lock = None;
            self.attempts = 0;
            if self.press.is_none() {
                self.check = None;
            }
        }
    }

    /// Whether the saved view is to be looked at now. What a script asked
    /// for is not held up, nor is giving the view back; the look each second
    /// at a held one waits while sixm holds the input (`captured`), so no
    /// view changes behind the console or a page, and no try is used up there.
    fn due(&self, now: Instant, captured: bool) -> bool {
        (self.lock.is_some() || self.restore.is_some())
            && !self.check.is_some_and(|deadline| now < deadline)
            && (self.asked || self.lock.is_none() || !captured)
    }

    fn update(&mut self, now: Instant, read: impl FnOnce() -> Option<bool>) {
        if self.check.is_some_and(|deadline| now < deadline) {
            return;
        }
        self.asked = false;
        self.press = None;
        let Some(want) = self.lock.as_ref().map(|(_, first)| *first).or(self.restore) else {
            return;
        };
        self.check = Some(now + Duration::from_secs(1));
        let actual = read();
        if actual == Some(want) {
            self.attempts = 0;
            if self.lock.is_none() {
                self.restore = None;
                self.check = None;
            }
        } else if self.attempts >= 2 {
            // A missing or unwritable profile must never cause endless toggles.
            *self = Self::default();
        } else {
            self.attempts += 1;
            self.press = actual.map(|_| now);
        }
    }
}

pub fn runner_key() -> Option<bool> {
    VIEW.lock()
        .unwrap_or_else(|e| e.into_inner())
        .key(Instant::now())
}

pub fn tick() {
    let now = Instant::now();
    let due = VIEW
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .due(now, crate::game_input::blocked());
    if !due {
        return;
    }
    // The profile is read outside the lock: the runner's key hook takes it.
    let actual = current();
    VIEW.lock().unwrap_or_else(|e| e.into_inner()).update(now, || actual);
}

pub fn release(owner: &str) {
    VIEW.lock()
        .unwrap_or_else(|e| e.into_inner())
        .release(owner);
}

pub fn request(owner: &str, mode: Option<&str>) -> bool {
    let Some(mode) = mode else {
        release(owner);
        return true;
    };
    if !crate::game_input::reads_runner_keys() || std::env::var_os("LARP_FIRST_PERSON").is_some() {
        return false;
    }
    let mut view = VIEW.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if mode == "toggle" {
        if view.lock.is_some() || view.restore.is_some() || view.check.is_some_and(|t| t > now) {
            return false;
        }
        view.press = Some(now);
        view.check = Some(now + Duration::from_millis(350));
        return true;
    }
    if !matches!(mode, "first" | "third")
        || view.lock.as_ref().is_some_and(|(name, _)| name != owner)
    {
        return false;
    }
    view.hold(owner, mode == "first", current)
}

impl View {
    /// `owner` holds the view first or third person. The same hold again (a
    /// resource may ask every frame) changes nothing: its check and retries
    /// go on as they were, and the profile is not read again.
    fn hold(&mut self, owner: &str, first: bool, read: impl FnOnce() -> Option<bool>) -> bool {
        if self.lock.as_ref().is_some_and(|(_, held)| *held == first) {
            return true;
        }
        if self.restore.is_none() {
            let Some(was) = read() else { return false };
            self.restore = Some(was);
        }
        self.lock = Some((owner.to_owned(), first));
        self.attempts = 0;
        self.asked = true;
        if self.press.is_none() {
            self.check = None;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_edge_and_the_original_choice_returns() {
        let mut v = View {
            lock: Some(("ph".into(), false)),
            restore: Some(true),
            ..View::default()
        };
        let t = Instant::now();
        v.update(t, || Some(true));
        assert_eq!(v.key(t), Some(false));
        assert_eq!(v.key(t + Duration::from_millis(100)), Some(true));
        assert_eq!(v.key(t + Duration::from_millis(400)), Some(false));
        v.release("other");
        assert!(v.lock.is_some());
        v.release("ph");
        v.update(t + Duration::from_secs(1), || Some(false));
        assert_eq!(v.key(t + Duration::from_millis(1100)), Some(true));
        v.update(t + Duration::from_secs(2), || Some(true));
        assert_eq!(v.key(t + Duration::from_secs(2)), None);
        assert_eq!(v.restore, None);
    }

    #[test]
    fn matching_view_blocks_manual_switches_without_toggling() {
        let mut v = View {
            lock: Some(("mode".into(), true)),
            restore: Some(true),
            ..View::default()
        };
        let t = Instant::now();
        v.update(t, || Some(true));
        assert_eq!(v.key(t + Duration::from_millis(100)), Some(false));
        v.release("mode");
        v.update(t, || Some(true));
        assert_eq!(v.key(t + Duration::from_millis(100)), None);
        assert!(v.restore.is_none());
    }

    #[test]
    fn the_same_hold_every_frame_keeps_its_check() {
        let mut v = View::default();
        let t = Instant::now();
        assert!(v.hold("ph", false, || Some(true)));
        v.update(t, || Some(true));
        let (check, press) = (v.check, v.press);
        assert!(check.is_some());
        for _ in 0..100 {
            assert!(v.hold("ph", false, || panic!("the profile is read again")));
        }
        assert_eq!((v.check, v.press, v.attempts), (check, press, 1));
        // A different hold starts over.
        assert!(v.hold("ph", true, || panic!("restore is kept")));
        assert_eq!(v.lock, Some(("ph".into(), true)));
    }

    #[test]
    fn a_wrong_view_is_put_right_only_once_the_input_is_free() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let pressed = Duration::from_millis(100);
        let mut v = View::default();
        assert!(v.hold("ph", false, || Some(true)));
        assert!(v.due(t, false));
        v.update(t, || Some(true));
        // That press changed nothing, and the console opens before the next look.
        for s in 1..60 {
            assert!(!v.due(at(s), true));
            assert_eq!(v.key(at(s) + pressed), Some(false), "no press behind it");
        }
        // Closed again: the hold still stands, with its second try left.
        assert!(v.due(at(60), false));
        v.update(at(60), || Some(true));
        assert_eq!(v.key(at(60) + pressed), Some(true));
        assert!(v.due(at(61), false));
        v.update(at(61), || Some(false));
        assert_eq!(v.key(at(61) + pressed), Some(false));
        assert_eq!(v.lock, Some(("ph".into(), false)));
    }

    #[test]
    fn what_a_page_asks_for_does_not_wait_for_it_to_close() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let mut v = View::default();
        assert!(v.hold("ph", false, || Some(true)));
        assert!(v.due(t, true));
        v.update(t, || Some(true));
        assert_eq!(v.key(at(100)), Some(true));
        // Another choice, and then none: each once the press before it is done.
        assert!(v.hold("ph", true, || panic!("restore is kept")));
        assert!(!v.due(at(500), true));
        assert!(v.due(at(1000), true));
        v.update(at(1000), || Some(false));
        assert_eq!(v.key(at(1100)), Some(true));
        v.release("ph");
        // Back to the first one takes a press too, and a look after it: until
        // that one, `"toggle"` has to wait.
        assert!(v.due(at(2000), true));
        v.update(at(2000), || Some(false));
        assert_eq!(v.key(at(2100)), Some(true));
        assert!(!v.due(at(2500), true));
        assert!(v.due(at(3000), true));
        v.update(at(3000), || Some(true));
        assert_eq!((v.restore, v.key(at(3100))), (None, None));
    }

    #[test]
    fn reads_the_saved_choice_only() {
        assert_eq!(
            setting("; first_person = off\nfirst_person_fov = 90\nfirst_person = on"),
            Some(true)
        );
        assert_eq!(setting("first_person = default"), Some(false));
        assert_eq!(setting("first_person = off"), Some(false));
        assert_eq!(setting("first_person_fov = 90"), None);
    }
}
