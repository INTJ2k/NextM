//! Observe admission events before the UI consumes them. No file or network I/O
//! on the game thread. No player, server, free text or session ID in the queue.
use larp_net::{Event, counts::ClientEvent as Count};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

#[derive(Default)]
enum Session {
    #[default]
    Idle,
    Pending,
    Joined(Instant),
    Counted,
}

// Keep the dashboard consistent with the explanation the player sees.
fn failure(refused: Option<&str>, why: &str) -> Count {
    use crate::join_failure::{Reason, Seen, classify};
    match classify(Seen {
        refused,
        why,
        admitted: false,
    }) {
        Reason::WrongBuild => Count::Version,
        Reason::Full => Count::Full,
        Reason::Banned | Reason::NotAllowed => Count::Access,
        Reason::Name => Count::Name,
        Reason::Refused | Reason::Kicked => Count::Refused,
        Reason::NoAnswer if why.starts_with("that server isn't running") => Count::Unavailable,
        Reason::NoAnswer => Count::Timeout,
        Reason::MidJoin if why.contains("timed out") => Count::Timeout,
        Reason::MidJoin if why.contains("the server stopped") => Count::Unavailable,
        Reason::Invite => Count::Invite,
        Reason::LocalNetwork => Count::Socket,
        Reason::NotVerified => Count::Certificate,
        _ => Count::Network,
    }
}

impl Session {
    fn end(&mut self, reason: Count) -> Option<Count> {
        matches!(std::mem::take(self), Self::Pending).then_some(reason)
    }

    fn observe(&mut self, event: &Event, now: Instant) -> Option<Count> {
        match event {
            Event::Connected { .. } if matches!(self, Self::Pending) => {
                *self = Self::Joined(now);
                Some(Count::Joined(SystemTime::now()))
            }
            Event::Refused(reason) => self.end(failure(Some(reason), "")),
            Event::Disconnected(reason) => self.end(failure(None, reason)),
            _ => None,
        }
    }

    fn five(&mut self, now: Instant) -> Option<Count> {
        if let Self::Joined(at) = self
            && now.duration_since(*at) >= Duration::from_secs(300)
        {
            *self = Self::Counted;
            return Some(Count::Five);
        }
        None
    }
}

struct Worker {
    origin: Option<larp_net::counts::JoinKind>,
    session: Session,
    tx: mpsc::SyncSender<Count>,
    stopping: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

static WORKER: Mutex<Option<Worker>> = Mutex::new(None);

const NEXTM_COUNTS_OFF: bool = true;

pub fn start() {
    // NextM: nothing about a player is counted or sent, ever.
    if NEXTM_COUNTS_OFF || std::env::var_os("FASTERMP_NO_ANALYTICS").is_some() {
        return;
    }
    let mut slot = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_some() {
        return;
    }
    let (tx, rx) = mpsc::sync_channel(32);
    let stopping = Arc::new(AtomicBool::new(false));
    let stop = stopping.clone();
    if let Ok(thread) = thread::Builder::new()
        .name("usage-counts".into())
        .spawn(move || {
            // A runner can redirect LOCALAPPDATA. Use the Windows profile folder,
            // where the launcher's preference lives, even for those runners.
            use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf, ptr::null_mut};
            use windows_sys::Win32::UI::Shell::{CSIDL_LOCAL_APPDATA, SHGetFolderPathW};
            let mut buf = [0u16; 260];
            // SAFETY: SHGetFolderPathW requires a writable MAX_PATH buffer.
            if unsafe {
                SHGetFolderPathW(
                    null_mut(),
                    CSIDL_LOCAL_APPDATA as i32,
                    null_mut(),
                    0,
                    buf.as_mut_ptr(),
                )
            } != 0
            {
                return;
            }
            let Some(n) = buf.iter().position(|&c| c == 0) else {
                return;
            };
            let dir = PathBuf::from(OsString::from_wide(&buf[..n])).join("SixMLauncher");
            let _ = PROFILE.set(dir.clone());
            larp_net::counts::report(&dir, rx, &stop);
        })
    {
        let _ = tx.try_send(Count::Launch);
        *slot = Some(Worker {
            origin: None,
            session: Session::Idle,
            tx,
            stopping,
            thread,
        });
    }
}

pub fn stop() {
    let worker = WORKER.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(w) = worker {
        drop(w.tx);
        // Let the last event drain briefly, never wait on a whole queue of retries.
        for _ in 0..10 {
            if w.thread.is_finished() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        w.stopping.store(true, Ordering::Relaxed);
        let _ = w.thread.join();
    }
}

fn with_session(f: impl FnOnce(&mut Session, &mpsc::SyncSender<Count>)) {
    if let Some(w) = WORKER.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        f(&mut w.session, &w.tx);
    }
}

/// Searching does not start or end a connection attempt.
pub fn quick_search(no_match: bool) {
    with_session(|_, tx| {
        let _ = tx.try_send(if no_match { Count::QuickNoMatch } else { Count::QuickSearch });
    });
}

pub fn quick_finished(result: larp_net::counts::QuickResult) {
    with_session(|_, tx| { let _ = tx.try_send(Count::QuickFinished(result)); });
}

pub fn attempt(kind: larp_net::counts::JoinKind) {
    if let Some(w) = WORKER.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        w.origin = Some(kind);
    }
    with_session(|s, tx| {
        if let Some(c) = s.end(Count::Cancel) {
            let _ = tx.try_send(c);
        }
        *s = Session::Pending;
        let _ = tx.try_send(Count::Attempt(kind));
    });
}

static PROFILE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

pub fn switch_receipt(dir: &std::path::Path, target: &str) -> Option<larp_net::counts::switch_receipt::Receipt> {
    let source = WORKER.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.origin?;
    larp_net::counts::switch_receipt::Receipt::prepare(dir, PROFILE.get()?.clone(), source, target)
}

pub fn switch_failure(reason: Count) {
    with_session(|_, tx| { let _ = tx.try_send(reason); });
}

pub fn end(reason: Count) {
    with_session(|s, tx| {
        if let Some(c) = s.end(reason) {
            let _ = tx.try_send(c);
        }
    });
}

// The transport records the peer before opening the admission stream.
// Only the boolean is used. The peer certificate never leaves the client.
fn phase(event: Count, transport_ready: bool) -> Count {
    match (event, transport_ready) {
        (Count::Timeout, true) => Count::AdmissionTimeout,
        (Count::Network, true) => Count::AdmissionNetwork,
        _ => event,
    }
}

pub fn route_result(event: Count, route: Option<larp_net::client::RouteIssue>) -> Count {
    use larp_net::client::RouteIssue::*;
    if event != Count::Timeout { return event; }
    match route {
        None => event,
        Some(DirectOnly) => Count::DirectTimeout,
        Some(NoMapping) => Count::MappingTimeout,
        Some(NoRegistration) => Count::RegistrationTimeout,
        Some(Service) => Count::ServiceTimeout,
        Some(Peer) => Count::PeerTimeout,
    }
}

fn handshake_result(event: Count, issue: Option<larp_net::client::HandshakeIssue>) -> Count {
    use larp_net::client::HandshakeIssue::*;
    if event != Count::Network { return event; }
    match issue {
        Some(Reset) => Count::HandshakeReset,
        Some(Endpoint) => Count::HandshakeEndpoint,
        Some(Closed) => Count::HandshakeClosed,
        Some(Transport) => Count::HandshakeTransport,
        Some(Incompatible) => Count::HandshakeVersion,
        Some(Dial) => Count::HandshakeDial,
        None => event,
    }
}

pub fn frame(events: &[Event], connected: bool, transport_ready: bool, route: Option<larp_net::client::RouteIssue>, issue: Option<larp_net::client::HandshakeIssue>) {
    with_session(|s, tx| {
        let now = Instant::now();
        for e in events {
            if matches!(
                e,
                Event::Connected { .. } | Event::Disconnected(_) | Event::Refused(_)
            ) && let Some(c) = s.observe(e, now)
            {
                let _ = tx.try_send(handshake_result(route_result(phase(c, transport_ready),route), issue));
            }
        }
        if connected && let Some(c) = s.five(now) {
            let _ = tx.try_send(c);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failures_split_before_and_after_transport() {
        use larp_net::client::HandshakeIssue;
        assert_eq!(handshake_result(Count::Network, Some(HandshakeIssue::Reset)), Count::HandshakeReset);
        assert_eq!(handshake_result(Count::Network, Some(HandshakeIssue::Closed)), Count::HandshakeClosed);
        for event in [Count::AdmissionNetwork, Count::Certificate, Count::Access, Count::Timeout] {
            assert_eq!(handshake_result(event, Some(HandshakeIssue::Transport)), event);
        }
        use larp_net::client::RouteIssue::*;
        assert_eq!(route_result(Count::Timeout,Some(NoRegistration)),Count::RegistrationTimeout);
        assert_eq!(route_result(Count::Timeout,Some(Peer)),Count::PeerTimeout);
        assert_eq!(route_result(Count::Timeout,Some(Service)),Count::ServiceTimeout);
        assert_eq!(route_result(Count::Timeout,Some(NoMapping)),Count::MappingTimeout);
        assert_eq!(route_result(Count::Timeout,Some(DirectOnly)),Count::DirectTimeout);
        assert_eq!(route_result(Count::Timeout,None),Count::Timeout);
        assert_eq!(route_result(phase(Count::Timeout,true),Some(Peer)),Count::AdmissionTimeout);
        assert_eq!(route_result(Count::Certificate,Some(Peer)),Count::Certificate);
        assert_eq!(phase(Count::Timeout, false), Count::Timeout);
        assert_eq!(phase(Count::Timeout, true), Count::AdmissionTimeout);
        assert_eq!(phase(Count::Network, true), Count::AdmissionNetwork);
        assert_eq!(failure(None, "the introducer didn't answer"), Count::Invite);
        assert_eq!(failure(None, "not the listed server"), Count::Certificate);
        assert_eq!(failure(None, "This system's network refused NextM's socket"), Count::Socket);
        assert_eq!(phase(Count::Version, true), Count::Version);
    }

    #[test]
    fn pending_failures_report_one_category_without_server_text() {
        let now = Instant::now();
        for (reason, expected) in [
            ("Your SixM is older than build 200.", Count::Version),
            ("This server is for invited players only.", Count::Access),
            ("Banned by the host", Count::Access),
            ("Character name is taken", Count::Name),
            ("Any other refusal with private details", Count::Refused),
            ("Server is full", Count::Full),
        ] {
            let mut session = Session::Pending;
            assert_eq!(
                session.observe(&Event::Refused(reason.into()), now),
                Some(expected)
            );
            assert_eq!(session.end(Count::Cancel), None);
        }
        for (reason, expected) in [
            (
                "that server isn't running, or isn't open to others",
                Count::Unavailable,
            ),
            ("the server didn't answer", Count::Timeout),
            ("timed out while connecting", Count::Timeout),
            ("the server stopped", Count::Unavailable),
            ("network failure", Count::Network),
        ] {
            let mut session = Session::Pending;
            assert_eq!(
                session.observe(&Event::Disconnected(reason.into()), now),
                Some(expected)
            );
            assert_eq!(session.end(Count::Cancel), None);
        }
        for reason in [Count::SetupProfile, Count::SetupAddress, Count::SetupRuntime, Count::Cancel] {
            let mut session = Session::Pending;
            assert_eq!(session.end(reason), Some(reason));
            assert_eq!(session.end(reason), None);
        }
    }

    #[test]
    fn refusal_followed_by_disconnect_counts_once_and_retry_can_succeed() {
        let now = Instant::now();
        let mut s = Session::Pending;
        assert_eq!(
            s.observe(&Event::Refused("the server is full".into()), now),
            Some(Count::Full)
        );
        assert_eq!(
            s.observe(
                &Event::Disconnected("refused: the server is full".into()),
                now
            ),
            None
        );
        s = Session::Pending;
        let ok = Event::Connected { id: 1, players: 0 };
        assert!(matches!(s.observe(&ok, now), Some(Count::Joined(_))));
        assert_eq!(s.observe(&ok, now), None);
        assert_eq!(s.five(now + Duration::from_secs(299)), None);
        assert_eq!(s.five(now + Duration::from_secs(300)), Some(Count::Five));
        assert_eq!(s.five(now + Duration::from_secs(600)), None);
        assert_eq!(
            s.observe(&Event::Disconnected("timed out".into()), now),
            None
        );
    }

    #[test]
    fn short_connections_never_add_up_to_five_minutes() {
        let now = Instant::now();
        let mut s = Session::Joined(now);
        assert_eq!(s.end(Count::Cancel), None);
        assert_eq!(s.five(now + Duration::from_secs(301)), None);
        s = Session::Pending;
        assert_eq!(s.end(Count::Cancel), Some(Count::Cancel));
        assert_eq!(s.end(Count::SetupAddress), None);
        s = Session::Pending;
        assert_eq!(
            s.observe(&Event::Disconnected("timed out".into()), now),
            Some(Count::Timeout)
        );
        assert_eq!(
            failure(None, "refused: Character name taken: example"),
            Count::Name
        );
        assert_eq!(
            failure(Some("Your SixM is older than build 2"), ""),
            Count::Version
        );
        assert_eq!(failure(Some("Banned: details"), ""), Count::Access);
        assert_eq!(failure(Some("arbitrary script text"), ""), Count::Refused);
    }
}
