use super::*;
use crate::server::{Server, ServerOptions, start};
use crate::{Client, Identity};

fn serve(rt: &tokio::runtime::Runtime, introduce: bool, router: bool) -> Server {
    let options = ServerOptions {
        bind: "127.0.0.1:0".parse().unwrap(),
        max_players: 8,
        introduce: introduce.then(Introducer::for_tests),
        behind_router: router,
        ..Default::default()
    };
    rt.block_on(start(options, |l| eprintln!("server: {l}"))).unwrap()
}

fn until(what: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(15);
    while Instant::now() < end {
        if what() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

fn join(ways: &Ways, addr: &str, pin: Option<&str>) -> Client {
    Client::connect_ways(addr, "me", Identity::generate().unwrap(), pin, ways.clone()).unwrap()
}

fn listed(at: SocketAddr, fp: &str) -> crate::list::Listed {
    crate::list::Listed {
        listing: crate::list::Listing {
            fingerprint: fp.to_owned(),
            version: crate::proto::VERSION,
            port: at.port(),
            ..Default::default()
        },
        join: at.to_string(),
        key: "ab".repeat(32),
        seen: 1,
    }
}

#[test]
fn pinned_hostname_lookup_failure_can_use_the_same_listed_server() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let host = serve(&rt, false, false);
    let ways = Ways { test: true, rows: Some(vec![listed(host.addr, &host.fingerprint)]), ..Default::default() };
    let c = join(&ways, "stale.invalid:30120", Some(&host.fingerprint));
    assert!(until(|| c.joined()), "{}", c.view().status);
    assert_eq!(c.view().verified_route, Some(host.addr));
    assert_eq!(c.view().server.as_deref(), Some(host.fingerprint.as_str()));
    assert_eq!(host.players().len(), 1);
}

#[test]
fn listed_invite_and_moved_server_work_without_an_introducer() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let host = serve(&rt, false, false);
    let row = listed(host.addr, &host.fingerprint);
    let ways = Ways { test: true, rows: Some(vec![row.clone(), row]), ..Default::default() };
    let unused = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let stale = unused.local_addr().unwrap().to_string();
    for (target, pin) in [(code(&host.fingerprint), None), (stale, Some(host.fingerprint.as_str()))] {
        let client = join(&ways, &target, pin);
        assert!(until(|| client.joined()), "{}", client.view().status);
        assert_eq!(client.view().server.as_ref(), Some(&host.fingerprint));
        assert!(!client.events().iter().any(|e| matches!(e, crate::Event::Led)));
    }
}

#[test]
fn a_silent_introducer_does_not_hold_up_a_verified_listing() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let host = serve(&rt, false, false);
    let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let stale = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut service = listed(silent.local_addr().unwrap(), &"cf".repeat(32));
    service.key = INTRODUCER.to_owned();
    let rows = vec![service, listed(host.addr, &host.fingerprint)];
    let ways = Ways { test:true, rows:Some(rows), stun:vec![crate::socket::stun_server(0)], ..Default::default() };
    for (target, pin) in [
        (code(&host.fingerprint), None),
        (stale.local_addr().unwrap().to_string(), Some(host.fingerprint.as_str())),
    ] {
        let started = Instant::now();
        let client = join(&ways, &target, pin);
        assert!(until(|| client.joined()), "{}", client.view().status);
        assert!(started.elapsed() < Duration::from_secs(4), "waited for silent service: {:?}", started.elapsed());
        assert_eq!(client.view().server.as_ref(), Some(&host.fingerprint));
        assert!(!client.events().iter().any(|e| matches!(e, crate::Event::Led)));
        drop(client);
    }
}

#[test]
fn retry_uses_fresh_routes_for_the_same_certificate_and_a_single_admission() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let host = serve(&rt, false, false);
    let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let old = silent.local_addr().unwrap();
    let mut ways = Ways { test: true, rows: Some(vec![listed(old,&host.fingerprint)]), ..Default::default() };
    let first = join(&ways, &old.to_string(), Some(&host.fingerprint));
    assert!(until(||first.view().status.starts_with("not connected")));
    assert!(!first.joined());
    assert_eq!(first.view().route_issue, Some(crate::client::RouteIssue::NoMapping));
    ways.retry = true;
    ways.rows = Some(vec![listed(host.addr,&host.fingerprint)]);
    let again = join(&ways, &old.to_string(), Some(&host.fingerprint));
    assert!(until(||again.joined()), "{}", again.view().status);
    assert_eq!(again.view().server.as_deref(),Some(host.fingerprint.as_str()));
    assert_eq!(again.view().route_issue,None);
    assert!(again.view().directory_route);
    assert!(again.view().proof_sent);
    assert!(!first.view().proof_sent);
    assert_eq!(host.players().len(),1);
}

#[test]
fn listed_fallback_still_checks_the_full_server_certificate() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let host = serve(&rt, false, false);
    let wrong = "f1".repeat(32);
    let ways = Ways { test: true, retry: true, rows: Some(vec![listed(host.addr, &wrong)]), ..Default::default() };
    let c = join(&ways, &code(&wrong), None);
    assert!(until(|| c.view().status.starts_with("not connected")));
    assert!(c.view().status.contains("not the listed"), "{}", c.view().status);
    assert!(host.players().is_empty());
}

#[test]
fn listed_route_skips_private_unchanged_ambiguous_or_incompatible_targets() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let fp = "a1".repeat(32);
    let row = listed("8.8.8.8:30120".parse().unwrap(), &fp);
    let addr = row.join.parse().unwrap();
    let pick = |rows: Vec<_>, what: &str, old| rt.block_on(listed_route(&rows, what, old, false));
    assert_eq!(pick(vec![row.clone()], &code(&fp), None), Some((addr, fp.clone())));
    assert!(pick(vec![row.clone()], &fp, Some(addr)).is_none());
    assert!(pick(vec![listed("127.0.0.1:1234".parse().unwrap(), &fp)], &fp, None).is_none());
    let mut other = row.clone();
    other.listing.fingerprint.replace_range(60.., "bbbb");
    assert!(pick(vec![row.clone(), other.clone()], &code(&fp), None).is_none());
    assert!(pick(vec![other], &fp, None).is_none());
    let mut old = row.clone();
    old.listing.version -= 1;
    assert!(pick(vec![old], &fp, None).is_none());
    assert!(pick(vec![row, listed("8.8.4.4:30120".parse().unwrap(), &fp)], &fp, None).is_none());
}

#[test]
fn codes_are_read_as_people_type_them() {
    let fp = "0123456789abcdef".repeat(4);
    let c = code(&fp);
    assert_eq!(c, "sixm-04hm-asw9-nf6y");
    assert_eq!(read_code(" SIXM 04HM asw9-NF6Y ").as_deref(), Some(c.as_str()));
    assert_eq!(read_code("sixm-o4hm-asw9-nf6y").as_deref(), Some(c.as_str()));
    assert!(means(&c, &fp) && means(&fp.to_uppercase(), &fp) && !means(&c, &"ab".repeat(32)));
    for not in ["sixm.example.com", "sixm-04hm", "127.0.0.1", "sixm-04hm-asw9-nf6y1", "sixm-04hm-asw9-nf6u", ""] {
        assert!(read_code(not).is_none(), "{not}");
    }
}

#[test]
fn a_late_port_change_recovers_after_the_old_knock_window() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let host = serve(&rt, false, false);
    let stale = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    rt.block_on(async {
        let socket = crate::socket::bind("127.0.0.1:0".parse().unwrap(), false).await.unwrap();
        let endpoint = socket.endpoint(None).unwrap();
        let (tx, heard) = tokio::sync::broadcast::channel(8);
        let route = Introduction {
            at: stale.local_addr().unwrap(), fingerprint: host.fingerprint.clone(), heard,
        };
        let at = route.at;
        let late = async {
            tx.send(Heard::Knock(at)).unwrap();
            tx.send(Heard::Knock("127.0.0.2:1234".parse().unwrap())).unwrap();
            tokio::time::sleep(Duration::from_millis(1750)).await;
            tx.send(Heard::Knock(host.addr)).unwrap();
        };
        let ((), result) = tokio::join!(late, crate::client::introduced_route(&endpoint, route));
        let (conn, led) = result.unwrap();
        assert!(led);
        assert_eq!(conn.remote_address(), host.addr);
        assert_eq!(tls::peer_fingerprint(&conn).as_ref(), Some(&host.fingerprint));
        assert!(host.players().is_empty(), "handshake must not send Hello");
    });
}

#[test]
fn reordered_knocks_try_the_late_matching_port_without_an_extra_hello() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let host = serve(&rt, false, false);
    let stale = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let first = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    rt.block_on(async {
        let socket = crate::socket::bind("127.0.0.1:0".parse().unwrap(), false).await.unwrap();
        let endpoint = socket.endpoint(None).unwrap();
        let (tx, heard) = tokio::sync::broadcast::channel(8);
        let route = Introduction { at: stale.local_addr().unwrap(), fingerprint: host.fingerprint.clone(), heard };
        let knocks = async {
            for _ in 0..2 { tx.send(Heard::Knock(first.local_addr().unwrap())).unwrap(); }
            tokio::time::sleep(Duration::from_millis(250)).await;
            tx.send(Heard::Knock(host.addr)).unwrap();
        };
        let (_, reached) = tokio::join!(knocks, tokio::time::timeout(Duration::from_secs(2),
            crate::client::introduced_route(&endpoint, route)));
        let (conn, led) = reached.unwrap().unwrap();
        assert!(led);
        assert_eq!(conn.remote_address(), host.addr);
        assert_eq!(tls::peer_fingerprint(&conn).as_ref(), Some(&host.fingerprint));
        assert!(host.players().is_empty());
    });
}

#[test]
fn short_registration_recovers_promptly_but_failed_attempts_back_off() {
    assert_eq!(registration_delay(true, Duration::from_secs(8), 60), 2);
    assert_eq!(registration_delay(false, Duration::from_secs(1), 5), 10);
    assert_eq!(registration_delay(false, Duration::from_secs(1), 60), 60);
}

#[test]
fn wrong_ports_cannot_replace_the_registered_server_or_its_pin() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let host = serve(&rt, false, false);
    let wrong = serve(&rt, false, false);
    rt.block_on(async {
        let socket = crate::socket::bind("127.0.0.1:0".parse().unwrap(), false).await.unwrap();
        let endpoint = socket.endpoint(None).unwrap();
        for (advertised, knock) in [(host.addr, wrong.addr), (wrong.addr, host.addr)] {
            let (tx, heard) = tokio::sync::broadcast::channel(8);
            tx.send(Heard::Knock(knock)).unwrap();
            let route = Introduction { at: advertised, fingerprint: host.fingerprint.clone(), heard };
            let (conn, _) = crate::client::introduced_route(&endpoint, route).await.unwrap();
            assert_eq!(conn.remote_address(), host.addr);
            assert_eq!(tls::peer_fingerprint(&conn).as_ref(), Some(&host.fingerprint));
        }
        assert!(wrong.players().is_empty());
    });
}

/// The host and the player each behind a router that lets in only whom its own
/// side wrote to: no way in, until they are introduced.
#[test]
fn two_behind_routers_meet() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let introducer = serve(&rt, true, false);
    let host = serve(&rt, false, true);
    let stun = || vec![crate::socket::stun_server(0), crate::socket::stun_server(0)];
    let ways = Ways::test(stun(), &introducer.addr.to_string(), &introducer.fingerprint);
    let addr = host.addr.to_string();

    // Not signed in: no one gets in, and it is said why.
    let lost = join(&ways, &addr, Some(&host.fingerprint));
    assert!(until(|| lost.view().status.starts_with("not connected")));
    assert!(lost.view().status.contains("didn't answer"), "{}", lost.view().status);
    assert_eq!(lost.view().route_issue,Some(crate::client::RouteIssue::NoRegistration));

    let _rt = rt.enter();
    let signed = host.host().sign_in(ways.clone(), None);
    assert!(until(|| signed.standing() == Standing::Open));
    for (to, pin) in [(addr.as_str(), Some(host.fingerprint.as_str())), (&code(&host.fingerprint), None)] {
        let began = Instant::now();
        let c = join(&ways, to, pin);
        assert!(until(|| c.joined()), "{to}: {}", c.view().status);
        assert!(began.elapsed() < Duration::from_secs(4), "{:?}", began.elapsed());
        assert!(c.events().iter().any(|e| matches!(e, crate::Event::Led)));
        assert!(!c.view().directory_route);
    }
    // The introducer had none of them as players.
    assert!(introducer.players().is_empty());

    // Gone: its code leads nowhere.
    drop(signed);
    assert!(until(|| introducer.introducing() == Some(0)));
    let c = join(&ways, &code(&host.fingerprint), None);
    assert!(until(|| c.view().status.contains("isn't running")), "{}", c.view().status);
}

#[test]
fn a_registration_still_forwards_visits_while_mapping_refresh_is_silent() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let introducer = serve(&rt, true, false);
    let host = serve(&rt, false, true);
    let _guard = rt.enter();
    let (tx, rx) = std::sync::mpsc::channel();
    let first = Instant::now();
    let server_stun = crate::socket::test_mapping(0, move || {
        if first.elapsed() < KEEP_OPEN / 2 { return true; }
        let _ = tx.send(());
        false
    });
    let ways = |stun| Ways::test(vec![stun], &introducer.addr.to_string(), &introducer.fingerprint);
    let signed = host.host().sign_in(ways(server_stun), None);
    assert!(until(|| signed.standing() == Standing::Open));
    rx.recv_timeout(KEEP_OPEN + Duration::from_secs(5)).expect("mapping refresh");
    let start = Instant::now();
    let c = join(&ways(crate::socket::stun_server(0)), &code(&host.fingerprint), None);
    assert!(until(|| c.joined()), "{}", c.view().status);
    // A serialized idle mapping lookup alone takes 1.4 seconds.
    assert!(start.elapsed() < Duration::from_millis(1200), "{:?}", start.elapsed());
    assert!(c.events().iter().any(|e| matches!(e, crate::Event::Led)));
    assert_eq!(host.players().len(), 1);
}

#[test]
fn a_strict_router_is_known_as_such() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let introducer = serve(&rt, true, false);
    let host = serve(&rt, false, true);
    let ways = Ways::test(vec![crate::socket::stun_server(0), crate::socket::stun_server(1)], &introducer.addr.to_string(), &introducer.fingerprint);
    let _rt = rt.enter();
    let signed = host.host().sign_in(ways.clone(), None);
    assert!(until(|| signed.standing() == Standing::Strict));
    drop(signed);
    // Its router opened a port: the rest doesn't matter.
    let signed = host.host().sign_in(ways, Some(4000));
    assert!(until(|| signed.standing() == Standing::Open));
    drop(signed);
    let none = Ways::test(vec!["127.0.0.1:9".into()], "127.0.0.1:9", &"00".repeat(32));
    let signed = host.host().sign_in(none, None);
    assert!(until(|| signed.standing() == Standing::Down));
}

/// Only the certificate's holder signs in as that server.
#[test]
fn no_one_signs_in_as_another_server() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let introducer = serve(&rt, true, false);
    let (host, thief) = (serve(&rt, false, false), serve(&rt, false, false));
    let ways = Ways::test(vec![crate::socket::stun_server(0)], &introducer.addr.to_string(), &introducer.fingerprint);
    let _rt = rt.enter();
    let mut fake = thief.host();
    fake.cert = host.host().cert;
    let signed = fake.sign_in(ways, None);
    assert!(until(|| signed.standing() == Standing::Down));
    assert_eq!(introducer.introducing(), Some(0));
}

/// Servers that don't introduce refuse to, and introducing costs a host no
/// more than its share.
#[test]
fn only_introducers_introduce_and_not_without_end() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let plain = serve(&rt, false, false);
    let ways = Ways::test(vec![crate::socket::stun_server(0)], &plain.addr.to_string(), &plain.fingerprint);
    assert!(rt.block_on(ways.introducer()).is_err());

    let i = Introducer::for_tests();
    let (tell, mut told) = mpsc::channel(64);
    let fp = "ab".repeat(32);
    i.known().0.insert(fp.clone(), Known { at: "1.2.3.4:5".parse().unwrap(), tell, sign_in: 1, visits: (MOST_VISITS, Instant::now()), address: "1.2.3.4".parse().unwrap() });
    let taken = (0..100).filter(|_| matches!(i.visit(&fp, "5.6.7.8:9".parse().unwrap()), Say::Found { .. })).count();
    assert!((40..45).contains(&taken), "{taken}");
    assert!(matches!(told.try_recv(), Ok(Say::Visit { .. })));

    let public = |a: &str| is_public(a.parse().unwrap());
    assert!(public("8.8.8.8:1") && !public("192.168.1.1:53") && !public("127.0.0.1:1") && !public("100.80.0.1:1") && !public("239.1.1.1:1") && !public("8.8.8.8:0") && !public("[::1]:1"));
}

/// One address brings so many hosts, not all of them. One IPv6 network is one address.
#[test]
fn one_address_signs_in_so_many_hosts() {
    let i = Introducer::for_tests();
    let there: IpAddr = "192.0.2.1".parse().unwrap();
    let mut last = String::new();
    for n in 0..HOSTS_PER_ADDRESS {
        last = format!("{n:064x}");
        let (tell, _held) = mpsc::channel(1);
        i.known().0.insert(last.clone(), Known { at: "192.0.2.1:5".parse().unwrap(), tell, sign_in: 1, visits: (MOST_VISITS, Instant::now()), address: there });
    }
    let fresh = "ff".repeat(32);
    assert!(room(&i.known().0, &last, there).is_ok(), "one already in is not one more");
    assert!(matches!(room(&i.known().0, &fresh, there), Err(Error::Refused(_))), "one more from there");
    assert!(room(&i.known().0, &fresh, "192.0.2.2".parse().unwrap()).is_ok(), "from another address");
    // One IPv6 network is one address; an IPv4 address written as IPv6 is that address.
    assert_eq!(one_address("2001:db8:1:2::1".parse().unwrap()), one_address("2001:db8:1:2:ffff:ffff:ffff:ffff".parse().unwrap()));
    assert_ne!(one_address("2001:db8:1:2::1".parse().unwrap()), one_address("2001:db8:1:3::1".parse().unwrap()));
    assert_eq!(one_address("::ffff:192.0.2.1".parse().unwrap()), there);
}

/// An introducer that has its share from one address turns the next host away
/// and says why, instead of going quiet.
#[test]
fn a_refused_host_is_told_why() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let introducer = serve(&rt, true, false);
    let ways = Ways::test(vec![crate::socket::stun_server(0)], &introducer.addr.to_string(), &introducer.fingerprint);
    let _rt = rt.enter();
    let mut kept = Vec::new();
    for _ in 0..HOSTS_PER_ADDRESS {
        let host = serve(&rt, false, false);
        let signed = host.host().sign_in(ways.clone(), None);
        assert!(until(|| signed.standing() == Standing::Open));
        kept.push((host, signed));
    }
    assert_eq!(introducer.introducing(), Some(HOSTS_PER_ADDRESS));
    let host = serve(&rt, false, false);
    let signed = host.host().sign_in(ways.clone(), None);
    assert!(until(|| signed.refused().is_some()), "the reason is taken in");
    assert_eq!(signed.refused().as_deref(), Some("too many hosts from one address"));
    assert_eq!(signed.standing(), Standing::Down);
    // A place freed is taken, and the old refusal is not kept.
    drop(kept);
    assert!(until(|| introducer.introducing() == Some(0)));
    let again = host.host().sign_in(ways, None);
    assert!(until(|| again.standing() == Standing::Open), "a place freed is taken");
    assert!(again.refused().is_none(), "the old refusal is not kept");
}

/// What this home's router does, and whether the real introducer can be had:
/// `cargo test -p larp-net this_homes_way_out -- --ignored --nocapture`. Shows
/// no address.
#[test]
#[ignore = "asks real servers"]
fn this_homes_way_out() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let s = Shared::new(std::net::UdpSocket::bind("0.0.0.0:0").unwrap(), false).unwrap();
        let _endpoint = s.endpoint(None).unwrap();
        let ways = Ways::usual();
        let seen = s.outside(&ways.stun).await;
        println!("way out: {} answered, all real {}, one port for everyone {}", seen.len(), seen.iter().all(|a| is_public(*a)), seen.windows(2).all(|w| w[0] == w[1]));
        println!("way out: the introducer: {}", match ways.introducer().await { Ok(_) => "there".to_owned(), Err(e) => e.to_string() });
    });
}

/// `sixm-server check`'s outside test: the introducer knocks at the port asked
/// for, at the address that asks, from a port of its own never written to; and
/// not again at once.
#[test]
fn a_check_is_knocked_at_from_outside_once_in_a_while() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let introducer = serve(&rt, true, false);
    let ways = Ways::test(Vec::new(), &introducer.addr.to_string(), &introducer.fingerprint);
    let mine = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    mine.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let port = mine.local_addr().unwrap().port();

    let from = rt.block_on(probe(&ways, port)).unwrap();
    assert_eq!(from, introducer.addr.ip());
    let mut buf = [0u8; 64];
    let (n, by) = mine.recv_from(&mut buf).unwrap();
    assert_eq!(&buf[..n], crate::socket::KNOCK);
    assert_eq!(by.ip(), from);
    assert_ne!(by.port(), introducer.addr.port(), "from a port of its own");

    let again = rt.block_on(probe(&ways, port)).unwrap_err();
    assert!(again.to_string().contains("a moment ago"), "{again}");
}

#[test]
fn manual_invite_recovers_when_registration_returns_mid_dial() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let introducer = serve(&rt, true, false);
    let host = serve(&rt, false, true);
    let ways = Ways::test(vec![crate::socket::stun_server(0)], &introducer.addr.to_string(), &introducer.fingerprint);
    let c = join(&ways, &code(&host.fingerprint), None);
    assert!(until(|| c.view().route_issue == Some(crate::client::RouteIssue::NoRegistration)));
    let _guard = rt.enter();
    let _signed = host.host().sign_in(ways, None);
    assert!(until(|| c.joined() || c.view().status.starts_with("not connected")));
    assert!(c.joined(), "{}", c.view().status);
    assert_eq!(host.players().len(), 1);
    assert_eq!(c.view().server.as_ref(), Some(&host.fingerprint));
}

#[test]
fn manual_invite_recovers_when_a_silent_peer_changes_port() {
    moved_port(false, true);
}

#[test]
fn manual_pinned_join_recovers_when_a_silent_peer_changes_port() {
    moved_port(true, true);
}

#[test]
fn manual_pinned_join_rejects_a_replacement_with_a_different_certificate() {
    moved_port(true, false);
}

fn moved_port(pinned: bool, matching: bool) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let book = Introducer::for_tests();
    let opts = ServerOptions { bind:"127.0.0.1:0".parse().unwrap(), introduce: Some(book.clone()), ..Default::default() };
    let service = rt.block_on(start(opts, |_| {})).unwrap();
    let host = serve(&rt, false, false);
    let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let at = silent.local_addr().unwrap();
    let (tell, mut notices) = mpsc::channel(4);
    book.known().0.insert(host.fingerprint.clone(), Known { at, address: at.ip(), tell, sign_in: 1, visits: (MOST_VISITS, Instant::now()) });
    let ways = Ways::test(vec![crate::socket::stun_server(0)], &service.addr.to_string(), &service.fingerprint);
    let target = if pinned { at.to_string() } else { code(&host.fingerprint) };
    let c = join(&ways, &target, pinned.then_some(host.fingerprint.as_str()));
    assert!(until(|| !notices.is_empty()));
    notices.try_recv().unwrap();
    let wrong = serve(&rt, false, false);
    book.known().0.get_mut(&host.fingerprint).unwrap().at = if matching { host.addr } else { wrong.addr };
    assert!(until(|| c.joined() || c.view().status.starts_with("not connected")));
    assert!(wrong.players().is_empty());
    if !matching {
        assert!(!c.joined());
        assert!(host.players().is_empty());
        assert!(notices.try_recv().is_ok());
        return;
    }
    assert!(c.joined(), "{}", c.view().status);
    assert_eq!(host.players().len(), 1);
    assert_eq!(c.view().server.as_ref(), Some(&host.fingerprint));
    assert!(notices.try_recv().is_ok());
    assert!(notices.try_recv().is_err());
}
