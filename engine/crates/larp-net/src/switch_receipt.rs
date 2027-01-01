//! One bounded observation spanning the old and new game modules. The target
//! only travels over the local stdin pipe. No address, pin or identifier on HTTP.
use super::{ClientEvent as Event, JoinKind, agent, participating, send};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

const LAST: &str = "last-server.txt";
const MODE: &str = "last-server-mode.txt";
const REJOIN: &str = "rejoin.txt";
const CHANGE: &str = "server-build-change.txt";

#[derive(Serialize, Deserialize)]
pub struct Receipt {
    profile: PathBuf,
    source: JoinKind,
    target: String,
    start: SystemTime,
    change: SystemTime,
    last: Option<SystemTime>,
    mode: Option<SystemTime>,
}

fn modified(dir: &Path, name: &str) -> Option<SystemTime> {
    fs::metadata(dir.join(name)).ok()?.modified().ok()
}

fn small(dir: &Path, name: &str) -> Option<String> {
    let path = dir.join(name);
    let info = fs::symlink_metadata(&path).ok()?;
    if !info.is_file() || info.len() > 2048 {
        return None;
    }
    fs::read_to_string(path).ok()
}

impl Receipt {
    /// Snapshot before publishing the new client, after writing both handoff notes.
    pub fn prepare(dir: &Path, profile: PathBuf, source: JoinKind, target: &str) -> Option<Self> {
        if source == JoinKind::Quick
            || !participating(&profile)
            || target.is_empty()
            || small(dir, REJOIN)?.trim() != target
            || !dir.join(CHANGE).is_file()
        {
            return None;
        }
        Some(Self {
            profile,
            source,
            target: target.to_owned(),
            start: modified(dir, REJOIN)?,
            change: modified(dir, CHANGE)?,
            last: modified(dir, LAST),
            mode: modified(dir, MODE),
        })
    }

    fn outcome(&self, dir: &Path, expired: bool) -> Option<Event> {
        // Older clients consume both notes on load. Another pending handoff
        // must not be attributed to this switch.
        if let Some(at) = modified(dir, REJOIN) {
            // A delayed restart may refresh the same target. A different
            // build handoff must always get its own observation.
            if at != self.start && (modified(dir, CHANGE) != Some(self.change)
                || !small(dir, REJOIN).is_some_and(|s| s.trim() == self.target)) {
                return Some(Event::SwitchSuperseded);
            }
            return expired.then_some(Event::SwitchNoReload);
        }
        if dir.join(CHANGE).try_exists().unwrap_or(true) {
            return expired.then_some(Event::SwitchNoReload);
        }
        let fresh = |name, before| {
            modified(dir, name).is_some_and(|at| at >= self.start && Some(at) != before)
        };
        // Event::Connected writes destination first, then mode. Story joins
        // deliberately omit destination, so those cannot be confirmed.
        if fresh(MODE, self.mode) {
            match small(dir, MODE).as_deref().map(str::trim) {
                Some("story") => return Some(Event::SwitchStory),
                Some("free") if fresh(LAST, self.last) => {
                    if let Some(note) = small(dir, LAST).filter(|s| !s.trim().is_empty()) {
                        return Some(if note.trim() == self.target {
                            Event::SwitchJoined
                        } else {
                            Event::SwitchOther
                        });
                    }
                }
                _ => {}
            }
        }
        expired.then_some(Event::SwitchUnconfirmed)
    }

    pub fn watch(self, dir: &Path) {
        if !participating(&self.profile)
            || self.source == JoinKind::Quick
            || self
                .start
                .elapsed()
                .map_or(true, |age| age > Duration::from_secs(120))
        {
            return;
        }
        let start = Instant::now();
        let result = loop {
            if let Some(e) = self.outcome(dir, start.elapsed() >= Duration::from_secs(180)) {
                break e;
            }
            std::thread::sleep(Duration::from_millis(500));
            if !participating(&self.profile) {
                return;
            }
        };
        let source = match self.source {
            JoinKind::Join => "join",
            JoinKind::Retry => "retry",
            JoinKind::Auto => "auto",
            JoinKind::Quick => return,
        };
        let path = format!("mp-b{}-{source}-{}", crate::BUILD, &result.path()[3..]);
        send(
            &self.profile,
            &agent(),
            &path,
            &std::sync::atomic::AtomicBool::new(false),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn require_reload_new_admission_and_exact_server_including_pin() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let target = "local:1234 pin";
        let write = |name: &str, s: &str| fs::write(dir.join(name), s).unwrap();
        write(REJOIN, target);
        write(CHANGE, "206 199 1");
        write(LAST, target);
        write(MODE, "free");
        let prepare = || Receipt::prepare(dir, dir.to_owned(), JoinKind::Join, target);
        assert!(prepare().is_none());
        write(
            "counts.json",
            r#"{"installed":true,"since":1,"joined_day":null,"disabled":false}"#,
        );
        if std::env::var_os("FASTERMP_NO_ANALYTICS").is_some() {
            return;
        }
        let r = prepare().unwrap();
        assert_eq!(r.outcome(dir, true), Some(Event::SwitchNoReload));
        std::thread::sleep(Duration::from_millis(25));
        write(REJOIN, target);
        assert_eq!(r.outcome(dir, false), None);
        write(REJOIN, "local:5678 another");
        assert_eq!(r.outcome(dir, false), Some(Event::SwitchSuperseded));
        for name in [CHANGE, REJOIN] {
            fs::remove_file(dir.join(name)).unwrap();
        }
        assert_eq!(r.outcome(dir, false), None);
        assert_eq!(r.outcome(dir, true), Some(Event::SwitchUnconfirmed));
        std::thread::sleep(Duration::from_millis(25));
        write(LAST, target);
        assert_eq!(r.outcome(dir, false), None);
        write(MODE, "free");
        assert_eq!(r.outcome(dir, false), Some(Event::SwitchJoined));
        write(LAST, "local:1234 another");
        assert_eq!(r.outcome(dir, false), Some(Event::SwitchOther));
        write(MODE, "story");
        assert_eq!(r.outcome(dir, false), Some(Event::SwitchStory));
        write(REJOIN, target);
        assert_ne!(r.outcome(dir, false), Some(Event::SwitchJoined));
    }
}
