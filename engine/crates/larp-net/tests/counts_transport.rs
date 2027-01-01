// Run the real transport with a loopback-only destination. No production requests.
#[path = "../src/counts.rs"]
mod counts;
const BUILD: u32 = 211;
use counts::JoinKind;
mod update {
    use std::sync::OnceLock;
    pub struct Local;
    pub static ENDPOINT: OnceLock<String> = OnceLock::new();
    pub const FROM: Local = Local;
    impl Local {
        pub fn strip_suffix(&self, suffix: &str) -> Option<&'static str> {
            ENDPOINT.get().unwrap().strip_suffix(suffix)
        }
    }
}

#[test]
fn reports_only_empty_fixed_events_and_respects_opt_out() {
    use counts::ClientEvent::*;
    use std::{
        fs,
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        sync::{atomic::AtomicBool, mpsc},
        thread,
        time::{Duration, Instant, SystemTime},
    };
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    update::ENDPOINT
        .set(format!(
            "http://{}/downloads",
            listener.local_addr().unwrap()
        ))
        .unwrap();
    let state = dir.path().join("counts.json");
    fs::write(
        &state,
        br#"{"installed":true,"since":1,"joined_day":null,"disabled":false}"#,
    )
    .unwrap();
    let (tx, rx) = mpsc::channel();
    let when = SystemTime::now();
    for event in [
        Launch,
        Attempt(JoinKind::Join),
        QuickSearch,
        QuickNoMatch,
        QuickFinished(counts::QuickResult::First),
        QuickFinished(counts::QuickResult::Recovered),
        QuickFinished(counts::QuickResult::Exhausted),
        QuickFinished(counts::QuickResult::Cancelled),
        Full,
        Attempt(JoinKind::Retry),
        Joined(when),
        Five,
        Attempt(JoinKind::Auto),
        Joined(when),
        Attempt(JoinKind::Join),
        Cancel,
        Attempt(JoinKind::Quick),
        Joined(when),
        Attempt(JoinKind::Join),
        BuildSwitch,
        SwitchJoined,
        SwitchUnconfirmed,
        SwitchDownload,
        SwitchHandoff,
        SwitchInstall,
        SwitchNoReload,
        SwitchOther,
        DirectTimeout,
        MappingTimeout,
        RegistrationTimeout,
        ServiceTimeout,
        PeerTimeout,
        SetupAddress,
        SetupProfile,
        SetupRuntime,
        HandshakeReset,
        HandshakeEndpoint,
        HandshakeClosed,
        HandshakeTransport,
        HandshakeVersion,
        HandshakeDial,
        SwitchStory,
        SwitchSuperseded,
        SwitchObserver,
    ] {
        tx.send(event).unwrap();
    }
    drop(tx);
    let expected = [
        "launch",
        "b211-join-attempt",
        "b211-quick-search",
        "b211-quick-no-match",
        "b211-quick-result-first",
        "b211-quick-result-recovered",
        "b211-quick-result-exhausted",
        "b211-quick-result-cancelled",
        "b211-join-fail-full",
        "b211-retry-attempt",
        "first",
        "b211-retry-joined",
        "five",
        "b211-auto-attempt",
        "b211-auto-joined",
        "b211-join-attempt",
        "b211-join-cancel",
        "b211-quick-attempt",
        "b211-quick-joined",
        "b211-join-attempt",
        "b211-join-switch",
        "b211-join-switch-joined",
        "b211-join-switch-unconfirmed",
        "b211-join-switch-download-failed",
        "b211-join-switch-handoff-failed",
        "b211-join-switch-install-failed",
        "b211-join-switch-no-reload",
        "b211-join-switch-other",
        "b211-join-fail-timeout-direct",
        "b211-join-fail-timeout-mapping",
        "b211-join-fail-timeout-unregistered",
        "b211-join-fail-timeout-service",
        "b211-join-fail-timeout-peer",
        "b211-join-fail-setup-address",
        "b211-join-fail-setup-profile",
        "b211-join-fail-setup-runtime",
        "b211-join-fail-network-reset",
        "b211-join-fail-network-endpoint",
        "b211-join-fail-network-closed",
        "b211-join-fail-network-transport",
        "b211-join-fail-network-version",
        "b211-join-fail-network-dial",
        "b211-join-switch-story",
        "b211-join-switch-superseded",
        "b211-join-switch-observer-failed",
        "b211-auto-switch-joined",
        "b211-retry-switch-other",
    ];
    thread::scope(|scope| {
        let handle = scope.spawn(|| {
            counts::report(dir.path(), rx, &AtomicBool::new(false));
            // Model a reload of a module that knows nothing about these counts.
            for (kind, accepted) in [(JoinKind::Auto, "local:1 pin"), (JoinKind::Retry, "local:2 pin")] {
                let data = tempfile::tempdir().unwrap();
                let path = data.path();
                fs::write(path.join("server-build-change.txt"), "206 199 1").unwrap();
                fs::write(path.join("rejoin.txt"), "local:1 pin").unwrap();
                let r = counts::switch_receipt::Receipt::prepare(path, dir.path().to_owned(), kind, "local:1 pin").unwrap();
                let bytes = serde_json::to_vec(&r).unwrap();
                let receipt: counts::switch_receipt::Receipt = serde_json::from_slice(&bytes).unwrap();
                fs::remove_file(path.join("server-build-change.txt")).unwrap();
                fs::remove_file(path.join("rejoin.txt")).unwrap();
                fs::write(path.join("last-server.txt"), accepted).unwrap();
                fs::write(path.join("last-server-mode.txt"), "free").unwrap();
                receipt.watch(path);
            }
        });
        let deadline = Instant::now() + Duration::from_secs(12);
        let mut received = Vec::new();
        while !handle.is_finished() {
            assert!(Instant::now() < deadline, "collector timed out");
            let Ok((mut s, _)) = listener.accept() else {
                thread::sleep(Duration::from_millis(3));
                continue;
            };
            // Windows can inherit the listener's nonblocking mode. Read this
            // accepted stream with a deadline even if the writer is still busy.
            s.set_nonblocking(false).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let headers: Vec<_> = BufReader::new(&s)
                .lines()
                .map(Result::unwrap)
                .take_while(|l| !l.is_empty())
                .collect();
            assert!(
                headers
                    .iter()
                    .any(|h| h.eq_ignore_ascii_case("x-mp-count: 1"))
            );
            assert!(!headers.iter().any(
                |h| h.to_ascii_lowercase().starts_with("content-length:") && !h.ends_with(" 0")
            ));
            received.push(headers[0].clone());
            s.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                .unwrap();
        }
        handle.join().unwrap();
        assert_eq!(
            received,
            expected.map(|p| format!("POST /api/mp-{p} HTTP/1.1"))
        );
    });
    counts::set_enabled(dir.path(), false).unwrap();
    let (tx, rx) = mpsc::channel();
    tx.send(Attempt(JoinKind::Join)).unwrap();
    drop(tx);
    counts::report(dir.path(), rx, &AtomicBool::new(false));
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
