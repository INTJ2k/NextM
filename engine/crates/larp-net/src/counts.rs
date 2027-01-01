//! Count locally per Windows profile. No identifier goes into the request.
//! The launcher and client lock the same file to claim first/return once.
//! The old launcher's receipt remains a fallback for older clients.
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const DAY: u64 = 86_400;
const STATE: &str = "counts.json";

#[derive(Default, Deserialize, Serialize)]
struct Counts {
    disabled: bool,
    installed: bool,
    joined_day: Option<u64>,
    since: Option<u64>,
}

impl Counts {
    fn observe(&mut self, now: u64, fresh: bool, stamp: Option<u64>) -> Vec<&'static str> {
        let mut events = Vec::new();
        if self.disabled {
            return events;
        }
        if fresh && !self.installed {
            events.push("mp-install");
        }
        self.installed = true;
        let start = *self.since.get_or_insert(now);
        // An old receipt is evidence of an existing player. Never send an
        // event just because they opened the launcher or enabled counts.
        if let Some(at) = stamp.filter(|&s| s <= now) {
            let day = at / DAY;
            if at > start {
                match self.joined_day {
                    None => events.push("mp-first"),
                    Some(previous) if day > previous => events.push("mp-return"),
                    _ => (),
                }
            }
            self.joined_day = Some(self.joined_day.map_or(day, |old| old.max(day)));
        }
        events
    }
}

fn atomic(dest: &Path, data: &[u8]) -> io::Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(
        dest.parent().ok_or_else(|| io::Error::other("no parent"))?,
    )?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    tmp.persist(dest).map_err(|e| e.error)?;
    Ok(())
}

fn lock(dir: &Path) -> io::Result<File> {
    fs::create_dir_all(dir)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("counts.lock"))?;
    lock.try_lock()?;
    Ok(lock)
}

fn read(dir: &Path) -> io::Result<Counts> {
    let file = dir.join(STATE);
    if file.try_exists()? {
        let mut bytes = Vec::new();
        File::open(file)?.take(4097).read_to_end(&mut bytes)?;
        if bytes.len() > 4096 {
            return Err(io::Error::other("oversize count file"));
        }
        Ok(serde_json::from_slice(&bytes)?)
    } else {
        Ok(Counts::default())
    }
}

pub fn enabled(dir: &Path) -> bool {
    std::env::var_os("FASTERMP_NO_ANALYTICS").is_none() && read(dir).is_ok_and(|s| !s.disabled)
}

pub fn set_enabled(dir: &Path, on: bool) -> io::Result<()> {
    let _lock = lock(dir)?;
    if on && std::env::var_os("FASTERMP_NO_ANALYTICS").is_some() {
        return Err(io::Error::other("FASTERMP_NO_ANALYTICS is set"));
    }
    // Reset the local history on opt-out. No catch-up when opting back in.
    let state = Counts {
        disabled: !on,
        ..Counts::default()
    };
    atomic(&dir.join(STATE), &serde_json::to_vec(&state)?)
}

fn seconds(time: SystemTime) -> Option<u64> {
    Some(time.duration_since(UNIX_EPOCH).ok()?.as_secs())
}

fn record(dir: &Path, fresh: bool, stamp: Option<u64>) -> io::Result<Vec<&'static str>> {
    let _lock = lock(dir)?;
    let mut counts = read(dir)?;
    if counts.disabled || std::env::var_os("FASTERMP_NO_ANALYTICS").is_some() {
        return Ok(vec![]);
    }
    let now = seconds(SystemTime::now()).ok_or_else(|| io::Error::other("clock"))?;
    let events = counts.observe(now, fresh, stamp);
    // Claim before sending. A connection failure can undercount, but a lost
    // acknowledgement cannot inflate the count on every subsequent start.
    atomic(&dir.join(STATE), &serde_json::to_vec(&counts)?)?;
    Ok(events)
}

#[path = "switch_receipt.rs"]
pub mod switch_receipt;

#[derive(Debug, PartialEq, Clone, Copy, Serialize, Deserialize)]
pub enum JoinKind {
    Join,
    Auto,
    Retry,
    Quick,
}

/// One terminal outcome per started Quick Play search, independent of
/// the attempt counters. Never carry a destination, nonce or player ID.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum QuickResult {
    First,
    Recovered,
    Exhausted,
    Cancelled,
}

/// Only these fixed categories can leave the client. The timestamp is local.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum ClientEvent {
    Launch,
    QuickSearch,
    QuickNoMatch,
    QuickFinished(QuickResult),
    Attempt(JoinKind),
    Joined(SystemTime),
    Five,
    Cancel,
    Timeout,
    DirectTimeout,
    MappingTimeout,
    RegistrationTimeout,
    ServiceTimeout,
    PeerTimeout,
    AdmissionTimeout,
    Invite,
    Socket,
    Certificate,
    AdmissionNetwork,
    BuildSwitch,
    SwitchDownload,
    SwitchInstall,
    SwitchHandoff,
    SwitchJoined,
    SwitchOther,
    SwitchUnconfirmed,
    SwitchNoReload,
    HandshakeReset,
    HandshakeEndpoint,
    HandshakeClosed,
    HandshakeTransport,
    HandshakeVersion,
    HandshakeDial,
    SwitchStory,
    SwitchSuperseded,
    SwitchObserver,
    Version,
    Full,
    Access,
    Name,
    Refused,
    Network,
    SetupProfile,
    SetupAddress,
    SetupRuntime,
    Unavailable,
}

impl ClientEvent {
    fn path(self) -> &'static str {
        use ClientEvent::*;
        match self {
            Launch => "mp-launch",
            QuickSearch => "mp-search",
            QuickNoMatch => "mp-no-match",
            QuickFinished(QuickResult::First) => "mp-result-first",
            QuickFinished(QuickResult::Recovered) => "mp-result-recovered",
            QuickFinished(QuickResult::Exhausted) => "mp-result-exhausted",
            QuickFinished(QuickResult::Cancelled) => "mp-result-cancelled",
            Attempt(_) => "mp-attempt",
            Joined(_) => "mp-joined",
            Five => "mp-five",
            Cancel => "mp-cancel",
            Timeout => "mp-fail-timeout",
            DirectTimeout => "mp-fail-timeout-direct",
            MappingTimeout => "mp-fail-timeout-mapping",
            RegistrationTimeout => "mp-fail-timeout-unregistered",
            ServiceTimeout => "mp-fail-timeout-service",
            PeerTimeout => "mp-fail-timeout-peer",
            AdmissionTimeout => "mp-fail-timeout-admission",
            Invite => "mp-fail-network-invite",
            Socket => "mp-fail-network-socket",
            Certificate => "mp-fail-network-certificate",
            AdmissionNetwork => "mp-fail-network-admission",
            BuildSwitch => "mp-switch",
            SwitchDownload => "mp-switch-download-failed",
            SwitchInstall => "mp-switch-install-failed",
            SwitchHandoff => "mp-switch-handoff-failed",
            SwitchJoined => "mp-switch-joined",
            SwitchOther => "mp-switch-other",
            SwitchUnconfirmed => "mp-switch-unconfirmed",
            SwitchNoReload => "mp-switch-no-reload",
            HandshakeReset => "mp-fail-network-reset",
            HandshakeEndpoint => "mp-fail-network-endpoint",
            HandshakeClosed => "mp-fail-network-closed",
            HandshakeTransport => "mp-fail-network-transport",
            HandshakeVersion => "mp-fail-network-version",
            HandshakeDial => "mp-fail-network-dial",
            SwitchStory => "mp-switch-story",
            SwitchSuperseded => "mp-switch-superseded",
            SwitchObserver => "mp-switch-observer-failed",
            Version => "mp-fail-version",
            Full => "mp-fail-full",
            Access => "mp-fail-access",
            Name => "mp-fail-name",
            Refused => "mp-fail-refused",
            Network => "mp-fail-network",
            SetupProfile => "mp-fail-setup-profile",
            SetupAddress => "mp-fail-setup-address",
            SetupRuntime => "mp-fail-setup-runtime",
            Unavailable => "mp-fail-unavailable",
        }
    }
}

pub fn participating(dir: &Path) -> bool {
    std::env::var_os("FASTERMP_NO_ANALYTICS").is_none()
        && read(dir).is_ok_and(|s| s.installed && !s.disabled && s.since.is_some())
}

fn claim(dir: &Path, at: SystemTime) -> io::Result<Option<&'static str>> {
    let _lock = lock(dir)?;
    let mut state = read(dir)?;
    let Some(at) = seconds(at) else {
        return Ok(None);
    };
    if state.disabled || !state.installed || state.since.is_none_or(|start| start > at) {
        return Ok(None);
    }
    let day = at / DAY;
    let path = match state.joined_day {
        None => "mp-first",
        Some(previous) if day > previous => "mp-return",
        _ => return Ok(None),
    };
    state.joined_day = Some(day);
    atomic(&dir.join(STATE), &serde_json::to_vec(&state)?)?;
    Ok(Some(path))
}

fn agent() -> ureq::Agent {
    // A global timeout makes ureq spawn a detached DNS thread. Resolve on
    // the worker we join before DLL unload and bound the socket phases.
    let limit = Some(Duration::from_secs(2));
    ureq::Agent::config_builder()
        .timeout_connect(limit)
        .timeout_send_request(limit)
        .timeout_recv_response(limit)
        .timeout_per_read(limit)
        .timeout_per_write(limit)
        .max_redirects(0)
        .build()
        .into()
}

fn send(
    dir: &Path,
    agent: &ureq::Agent,
    path: &str,
    stopping: &std::sync::atomic::AtomicBool,
) {
    let Some(base) = crate::update::FROM.strip_suffix("/downloads") else {
        return;
    };
    for attempt in 0..2 {
        if stopping.load(std::sync::atomic::Ordering::Relaxed) || !participating(dir) {
            return;
        }
        let result = agent
            .post(format!("{base}/api/{path}"))
            .header("X-MP-Count", "1")
            .send_empty();
        // Only retry when no POST could have reached the service.
        if attempt == 0
            && matches!(
                result,
                Err(ureq::Error::HostNotFound
                    | ureq::Error::ConnectionFailed
                    | ureq::Error::Timeout(ureq::Timeout::Connect))
            )
        {
            std::thread::sleep(Duration::from_millis(250));
        } else {
            break;
        }
    }
}

/// Run on a dedicated worker. A missing setting, a manual installation or a
/// corrupt state file must never opt a client into sending usage counts.
pub fn report(
    dir: &Path,
    events: std::sync::mpsc::Receiver<ClientEvent>,
    stopping: &std::sync::atomic::AtomicBool,
) {
    if !participating(dir) {
        return;
    }
    let agent = agent();
    // Events arrive in order from the game thread. A retry has its own
    // outcome. Search results must not change the active attempt origin.
    let mut origin = JoinKind::Join;
    for event in events {
        if stopping.load(std::sync::atomic::Ordering::Relaxed) || !participating(dir) {
            break;
        }
        if crate::BUILD < 211 && matches!(event, ClientEvent::QuickFinished(_)) {
            continue;
        }
        if let ClientEvent::Joined(at) = event
            && let Ok(Some(path)) = claim(dir, at)
        {
            send(dir, &agent, path, stopping);
        }
        if let ClientEvent::Attempt(kind) = event {
            origin = kind;
        }
        if matches!(event, ClientEvent::Launch | ClientEvent::Five) {
            send(dir, &agent, event.path(), stopping);
        } else {
            let source = match if matches!(event, ClientEvent::QuickSearch | ClientEvent::QuickNoMatch | ClientEvent::QuickFinished(_)) {
                JoinKind::Quick
            } else {
                origin
            } {
                JoinKind::Join => "join",
                JoinKind::Auto => "auto",
                JoinKind::Retry => "retry",
                JoinKind::Quick => "quick",
            };
            let path = format!("mp-b{}-{source}-{}", crate::BUILD, &event.path()[3..]);
            send(dir, &agent, &path, stopping);
        }
    }
}

// Build 199 net.rs writes this marker only on Event::Connected.
fn receipt(local: &Path) -> Option<u64> {
    seconds(
        fs::metadata(local.join("larp/mods-data/sixm/last-server-mode.txt"))
            .ok()?
            .modified()
            .ok()?,
    )
}

pub struct Watch {
    dir: PathBuf,
    local: PathBuf,
    before: Option<u64>,
}

impl Watch {
    pub fn begin(dir: &Path, local: &Path, fresh: bool) -> Option<Self> {
        if !enabled(dir) {
            return None;
        }
        let before = receipt(local);
        Self::report(dir, fresh, before);
        Some(Self {
            dir: dir.to_owned(),
            local: local.to_owned(),
            before,
        })
    }

    fn report(dir: &Path, fresh: bool, stamp: Option<u64>) {
        if let Ok(events) = record(dir, fresh, stamp) {
            for event in events {
                let dir = dir.to_owned();
                let _ = std::thread::Builder::new().spawn(move || {
                    send(
                        &dir,
                        &agent(),
                        event,
                        &std::sync::atomic::AtomicBool::new(false),
                    )
                });
            }
        }
    }

    pub fn finished(&self) -> bool {
        let stamp = receipt(&self.local);
        if stamp.is_none() || stamp == self.before {
            return false;
        }
        Self::report(&self.dir, false, stamp);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_and_client_share_one_join_history_in_either_order() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        assert!(!participating(dir));
        let now = seconds(SystemTime::now()).unwrap();
        let at = |s| UNIX_EPOCH + Duration::from_secs(s);
        let state = Counts {
            installed: true,
            since: Some(now - 3 * DAY),
            ..Counts::default()
        };
        atomic(&dir.join(STATE), &serde_json::to_vec(&state).unwrap()).unwrap();
        assert!(participating(dir));
        assert_eq!(claim(dir, at(now - DAY)).unwrap(), Some("mp-first"));
        assert!(record(dir, false, Some(now - DAY)).unwrap().is_empty());
        assert_eq!(record(dir, false, Some(now)).unwrap(), ["mp-return"]);
        assert_eq!(claim(dir, at(now)).unwrap(), None);
        assert_eq!(claim(dir, at(now - DAY)).unwrap(), None);
        set_enabled(dir, false).unwrap();
        assert!(!participating(dir));
        assert!(claim(dir, at(now)).unwrap().is_none());
        fs::write(dir.join(STATE), b"broken").unwrap();
        assert!(!participating(dir));
    }

    #[test]
    fn only_new_installs_and_new_join_days_count() {
        let mut s = Counts::default();
        assert_eq!(s.observe(DAY, true, None), ["mp-install"]);
        assert!(s.observe(DAY + 1, true, None).is_empty());
        assert_eq!(s.observe(DAY + 5, false, Some(DAY + 2)), ["mp-first"]);
        assert!(s.observe(DAY + 6, false, Some(DAY + 6)).is_empty());
        assert!(s.observe(2 * DAY, false, Some(DAY + 6)).is_empty());
        assert_eq!(s.observe(2 * DAY, false, Some(2 * DAY)), ["mp-return"]);
        assert!(s.observe(2 * DAY, false, Some(2 * DAY)).is_empty());
        assert!(s.observe(2 * DAY, false, Some(3 * DAY)).is_empty());
    }

    #[test]
    fn old_install_and_old_receipt_are_not_new() {
        let mut s = Counts::default();
        assert!(s.observe(2 * DAY, false, Some(DAY)).is_empty());
        assert_eq!(
            s.observe(2 * DAY + 2, false, Some(2 * DAY + 1)),
            ["mp-return"]
        );
        assert!(s.observe(3 * DAY, false, Some(DAY)).is_empty());
    }

    #[test]
    fn receipts_are_consumed_once_across_process_restarts() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let now = seconds(SystemTime::now()).unwrap();
        let state = Counts {
            since: Some(now - 3 * DAY),
            ..Counts::default()
        };
        atomic(&dir.join(STATE), &serde_json::to_vec(&state).unwrap()).unwrap();
        let file = dir.join("larp/mods-data/sixm/last-server-mode.txt");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "free").unwrap();
        let handle = OpenOptions::new().write(true).open(&file).unwrap();
        handle
            .set_modified(UNIX_EPOCH + Duration::from_secs(now - 2 * DAY))
            .unwrap();
        assert_eq!(record(dir, false, receipt(dir)).unwrap(), ["mp-first"]);
        assert!(record(dir, false, receipt(dir)).unwrap().is_empty());
        handle
            .set_modified(UNIX_EPOCH + Duration::from_secs(now - DAY))
            .unwrap();
        assert_eq!(record(dir, false, receipt(dir)).unwrap(), ["mp-return"]);
        assert!(record(dir, false, receipt(dir)).unwrap().is_empty());
        assert!(
            !fs::read_to_string(dir.join(STATE))
                .unwrap()
                .contains("free")
        );
    }

    #[test]
    fn opting_out_clears_state_and_blocks_collection() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        set_enabled(d, false).unwrap();
        assert!(!enabled(d));
        assert!(record(d, true, None).unwrap().is_empty());
        assert!(read(d).unwrap().since.is_none());
        assert!(Watch::begin(d, d, true).is_none());
    }
}
