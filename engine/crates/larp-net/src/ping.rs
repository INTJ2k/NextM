//! How far a listed server is, for the F8 browser: the round trip a QUIC
//! handshake with it measures. A normal ping is closed with [`CLOSE`] at once,
//! before any hello, so nothing joins. A server that knows the code doesn't log
//! it ([`closed_as_ping`]); an older one logs it as a connection that left.
//! Quick Play may also test build acceptance on that socket before closing.
//!
//! A listing can name any address, so a server from a public list is asked
//! only at a public one ([`is_public`]): never this machine or a network of
//! the player's own.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

/// The application close code of a ping.
pub const CLOSE: u32 = 0x7069;

/// Whether a connection ended this way was closed by the other side as a
/// ping. The server asks only before the hello: a peer that closes so later
/// does not hide what went wrong.
pub fn closed_as_ping(e: &quinn::ConnectionError) -> bool {
    matches!(e, quinn::ConnectionError::ApplicationClosed(c) if c.error_code == quinn::VarInt::from_u32(CLOSE))
}

/// One server to measure.
#[derive(Clone, Debug)]
pub struct Target {
    /// `host:port`.
    pub address: String,
    pub fingerprint: String,
    /// It may be on this machine or a private network: one found there, or
    /// on a list read from there. Otherwise only a public address is asked.
    pub private_ok: bool,
}

/// Whether `ip` is on the internet: not this machine, a private or
/// link-local network, carrier-grade NAT, a documentation range, or an
/// address no one answers from (unspecified, multicast, broadcast).
pub fn is_public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || matches!((a, b, c), (192, 0, 2) | (198, 51, 100) | (203, 0, 113))
                || (a == 198 && (b == 18 || b == 19))
                || a == 0
                || (a == 100 && (64..128).contains(&b))
                || a >= 240)
        }
        // Only global unicast (2000::/3), which leaves out this machine, link- and site-local, unique
        // local, NAT64, IPv4-compatible and multicast in one go; less the documentation ranges in it.
        IpAddr::V6(v6) => {
            let [first, second, ..] = v6.segments();
            (first & 0xe000) == 0x2000
                && !(first == 0x2001 && second == 0x0db8)
                && (first & 0xfff0) != 0x3ff0
        }
    }
}

/// The result of a directory check. A plain RTT has no bearing on the
/// server's build policy. Only a valid pre-proof challenge verifies a build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Ping(Duration),
    Compatible(Duration),
    WrongBuild,
    Refused,
}

pub(crate) const BUILD_CHECK: &str = "FasterMP-build-check";

/// Send only the public protocol and offered build. No player identity, profile,
/// files, credentials or proof can be supplied by this path. The marker lets
/// newer hosts end the exchange cleanly. Old ones read an ordinary Hello.
fn build_hello(build: u32) -> serde_json::Value {
    serde_json::json!({
        "t":"hello", "version":crate::proto::VERSION, "build":build,
        "name":"Quick Play", "key":"", "client":BUILD_CHECK
    })
}

#[derive(serde::Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
enum Gate {
    Challenge {
        nonce: String,
        fluxer_required: Option<bool>,
    },
    Refused {
        reason: String,
    },
}

fn verdict(gate: Gate, rtt: Duration) -> Answer {
    match gate {
        Gate::Challenge {
            nonce,
            fluxer_required,
        } if fluxer_required != Some(true)
            && nonce.len() == 64
            && nonce.bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            Answer::Compatible(rtt)
        }
        Gate::Refused { reason }
            if crate::same_build::wanted(&reason).is_some()
                || ((reason.starts_with("Your NextM") || reason.starts_with("Your SixM")) && reason.contains("older than build")) =>
        {
            Answer::WrongBuild
        }
        _ => Answer::Refused,
    }
}

async fn check_build(conn: &quinn::Connection, build: u32, rtt: Duration) -> Option<Answer> {
    let (mut send, mut recv) = conn.open_bi().await.ok()?;
    crate::proto::write_msg(&mut send, &build_hello(build))
        .await
        .ok()?;
    let answer = crate::proto::read_msg_within::<Gate>(&mut recv, crate::proto::MAX_HELLO)
        .await
        .ok()??;
    Some(verdict(answer, rtt))
}

/// The round trip to each target, in order; None for one that didn't answer
/// within `wait`, answered with another certificate, or is at an address it
/// may not be asked at. All are asked at once, each from a socket of its own.
pub fn round_trips(targets: &[Target], wait: Duration) -> Vec<Option<Duration>> {
    let checks: Vec<_> = targets.iter().cloned().map(|t| (t, None)).collect();
    check_targets(&checks, wait)
        .into_iter()
        .map(|a| match a {
            Some(Answer::Ping(rtt)) => Some(rtt),
            _ => None,
        })
        .collect()
}

/// One pinned handshake per target. Some(build) requires the server to
/// accept that build before Proof. None requests an ordinary directory ping.
/// Timeouts and malformed replies cannot qualify a server for Quick Play.
pub fn check_targets(targets: &[(Target, Option<u32>)], wait: Duration) -> Vec<Option<Answer>> {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return vec![None; targets.len()];
    };
    let out = rt.block_on(async {
        let mut set = tokio::task::JoinSet::new();
        for (i, (t, build)) in targets.iter().cloned().enumerate() {
            set.spawn(async move {
                (
                    i,
                    tokio::time::timeout(wait, one(&t.address, t.fingerprint, t.private_ok, build))
                        .await
                        .ok()
                        .flatten(),
                )
            });
        }
        let mut out = vec![None; targets.len()];
        while let Some(Ok((i, rtt))) = set.join_next().await {
            out[i] = rtt;
        }
        out
    });
    // A name lookup that timed out still runs on a blocking thread, for as
    // long as Windows takes: dropping the runtime would wait for it.
    rt.shutdown_background();
    out
}

async fn one(
    address: &str,
    fingerprint: String,
    private_ok: bool,
    build: Option<u32>,
) -> Option<Answer> {
    let to: SocketAddr = crate::reach::lookup_host(address).await.ok()?.next()?;
    if !private_ok && !is_public(to.ip()) {
        return None;
    }
    let bind: SocketAddr = if to.is_ipv6() {
        "[::]:0".parse().ok()?
    } else {
        "0.0.0.0:0".parse().ok()?
    };
    let socket = crate::socket::bind(bind, false).await.ok()?;
    let endpoint = socket.endpoint(None).ok()?;
    let config = crate::tls::client_config_pinned(Some(fingerprint)).ok()?;
    let conn = endpoint.connect_with(config, to, "sixm").ok()?.await.ok()?;
    let rtt = conn.rtt();
    let answer = match build {
        Some(n) => check_build(&conn, n, rtt).await,
        None => Some(Answer::Ping(rtt)),
    };
    conn.close(quinn::VarInt::from_u32(CLOSE), b"ping");
    // Long enough for the close to leave, not for the drain.
    let _ = tokio::time::timeout(Duration::from_millis(250), endpoint.wait_idle()).await;
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_hello_has_no_player_material_and_never_negotiates_files() {
        let msg = build_hello(211);
        assert_eq!(msg.as_object().unwrap().len(), 6);
        assert!(
            matches!(serde_json::from_value::<crate::proto::ClientMsg>(msg).unwrap(),
            crate::proto::ClientMsg::Hello {name,key,build:Some(211),version:crate::proto::VERSION,
                client:Some(marker), fluxer:None,mod_v1:None,..} if name=="Quick Play" && key.is_empty() && marker==BUILD_CHECK)
        );
    }

    #[test]
    fn only_an_open_well_formed_challenge_qualifies() {
        let rtt = Duration::from_millis(25);
        let challenge = |n: &str, gate| {
            verdict(
                Gate::Challenge {
                    nonce: n.into(),
                    fluxer_required: gate,
                },
                rtt,
            )
        };
        assert_eq!(challenge(&"ab".repeat(32), None), Answer::Compatible(rtt));
        assert_eq!(challenge(&"ab".repeat(32), Some(true)), Answer::Refused);
        assert_eq!(challenge("bad", None), Answer::Refused);
        assert_eq!(challenge(&"x".repeat(64), None), Answer::Refused);
        assert!(serde_json::from_str::<Gate>(r#"{"t":"welcome"}"#).is_err());
        assert_eq!(
            verdict(
                Gate::Refused {
                    reason: "the server is full".into()
                },
                rtt
            ),
            Answer::Refused
        );
    }

    #[test]
    fn build_checks_distinguish_locks_from_ordinary_ping_without_admitting_anyone() {
        use crate::server::{BuildPolicy, ServerOptions, start};
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, logs) = std::sync::mpsc::channel();
        let serve = |same, refuse| {
            let tx = tx.clone();
            rt.block_on(start(
                ServerOptions {
                    bind: (std::net::Ipv4Addr::LOCALHOST, 0).into(),
                    builds: BuildPolicy {
                        same,
                        refuse,
                        min_build: crate::BUILD,
                    },
                    ..Default::default()
                },
                move |line| {
                    let _ = tx.send(line);
                },
            ))
            .unwrap()
        };
        let strict = serve(true, false);
        let min = serve(false, true);
        let warn = serve(false, false);
        let target = |s: &crate::server::Server| Target {
            address: s.addr.to_string(),
            fingerprint: s.fingerprint.clone(),
            private_ok: true,
        };
        let locked = target(&strict);
        let new = Some(crate::BUILD + 1);
        let old = Some(crate::BUILD - 1);
        let got = check_targets(
            &[
                (locked.clone(), None),
                (locked.clone(), new),
                (locked.clone(), Some(crate::BUILD)),
                (target(&min), old),
                (target(&min), new),
                (target(&warn), old),
                (
                    Target {
                        private_ok: false,
                        ..locked.clone()
                    },
                    new,
                ),
                (
                    Target {
                        fingerprint: "ab".repeat(32),
                        ..locked
                    },
                    new,
                ),
            ],
            Duration::from_secs(4),
        );
        assert!(
            matches!(
                got.as_slice(),
                [
                    Some(Answer::Ping(_)),
                    Some(Answer::WrongBuild),
                    Some(Answer::Compatible(_)),
                    Some(Answer::WrongBuild),
                    Some(Answer::Compatible(_)),
                    Some(Answer::Compatible(_)),
                    None,
                    None
                ]
            ),
            "{got:?}"
        );
        for s in [&strict, &min, &warn] {
            assert!(s.players().is_empty());
        }
        for line in logs.try_iter() {
            assert!(
                !line.contains("no proof")
                    && !line.contains("Quick Play")
                    && !line.contains("yours is build"),
                "{line}"
            );
        }
    }

    #[test]
    fn a_ping_measures_the_server_and_leaves_no_trace_in_its_log() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (logs, lines) = std::sync::mpsc::channel();
        let opts = crate::server::ServerOptions {
            bind: (std::net::Ipv4Addr::LOCALHOST, 0).into(),
            ..Default::default()
        };
        let server = rt
            .block_on(crate::server::start(opts, move |line| {
                let _ = logs.send(line);
            }))
            .unwrap();
        let here = server.addr.to_string();
        let silent = std::net::UdpSocket::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let t = |address: &str, fingerprint: &str, private_ok| Target {
            address: address.into(),
            fingerprint: fingerprint.into(),
            private_ok,
        };
        let found = round_trips(
            &[
                t(&here, &server.fingerprint, true),
                t(&here, &"ab".repeat(32), true),
                // From a public list: this machine is not asked.
                t(&here, &server.fingerprint, false),
                t(
                    &silent.local_addr().unwrap().to_string(),
                    &server.fingerprint,
                    true,
                ),
            ],
            Duration::from_secs(5),
        );
        assert!(
            found[0].is_some_and(|rtt| rtt < Duration::from_secs(1)),
            "{found:?}"
        );
        // Another certificate: not the server listed, so no answer.
        assert_eq!(found[1], None);
        assert_eq!(found[2], None);
        assert_eq!(found[3], None);
        std::thread::sleep(Duration::from_millis(300));
        let said: Vec<String> = lines.try_iter().collect();
        assert!(
            !said
                .iter()
                .any(|l| l.contains("127.0.0.1") && !l.contains("handshake failed")),
            "{said:?}"
        );
    }

    #[test]
    fn nothing_there_is_no_round_trip() {
        let t = |address: &str| Target {
            address: address.into(),
            fingerprint: "ab".repeat(32),
            private_ok: true,
        };
        let found = round_trips(
            &[t("127.0.0.1:1"), t("no-such-host.invalid:7777")],
            Duration::from_millis(600),
        );
        assert_eq!(found, [None, None]);
    }

    #[test]
    fn only_internet_addresses_are_public() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.20",
            "169.254.1.1",
            "0.0.0.0",
            "100.64.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "192.0.2.1",
            "::1",
            "::",
            "fc00::1",
            "fd12::1",
            "fe80::1",
            "ff02::1",
            "2001:db8::1",
            "3fff::1",
            "::ffff:192.168.1.1",
            "64:ff9b::c0a8:101",
            "fec0::1",
            "::c0a8:101",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "1.1.1.1",
            "8.8.8.8",
            "100.128.0.1",
            "2606:4700::1111",
            "::ffff:1.1.1.1",
        ] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }
}
