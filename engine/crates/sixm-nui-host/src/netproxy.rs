//! The Windows pages' opt-in way out. Every WebView uses this loopback
//! proxy, which opens only `CONNECT host:443` tunnels for a locally approved
//! mount. Plain HTTP, addresses, other ports and private resolutions are
//! refused. A mount without the current local-policy marker stays offline,
//! including mounts sent by legacy clients that treated server data as a
//! grant.

use std::{
    io::{self, Read, Write},
    net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub const LOCAL_POLICY: &str = "local-v1";

/// Hosts some mounted, locally approved page may reach, each with how many
/// mounted pages currently hold that approval.
static ALLOWED: Mutex<Vec<(String, usize)>> = Mutex::new(Vec::new());
static PORT: OnceLock<u16> = OnceLock::new();
/// Tunnels open at once: a bound, not a budget.
const MOST: usize = 96;
static OPEN: AtomicUsize = AtomicUsize::new(0);
/// A tunnel with nothing through it either way for this long is closed.
const IDLE: Duration = Duration::from_secs(120);
/// How often a waiting tunnel looks at whether it went idle.
const LOOK: Duration = Duration::from_secs(10);

struct Active {
    id: u64,
    host: String,
    client: TcpStream,
    server: TcpStream,
}

static ACTIVE: Mutex<Vec<Active>> = Mutex::new(Vec::new());
static NEXT_ACTIVE: AtomicU64 = AtomicU64::new(1);

/// A host name or `*.` and one, lower case, as
/// `sixm_script::nui::net_entry` keeps it.
pub fn entry(text: &str) -> Option<String> {
    let t = text.trim().to_ascii_lowercase();
    let name = t.strip_prefix("*.").unwrap_or(&t);
    let ok = !name.is_empty()
        && name.len() <= 200
        && name.contains('.')
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
        && !name.ends_with(".localhost")
        && !name
            .split('.')
            .all(|p| p.bytes().all(|b| b.is_ascii_digit()));
    ok.then_some(t)
}

/// Whether `host` is one of `net`'s.
pub fn allows(net: &[String], host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    net.iter().any(|e| match e.strip_prefix("*.") {
        Some(base) => {
            host.len() > base.len() + 1
                && host.ends_with(base)
                && host.as_bytes()[host.len() - base.len() - 1] == b'.'
        }
        None => *e == host,
    })
}

/// A mount's checked entries, but only when the sender identifies them as a
/// local player policy decision. Legacy `net` fields are deliberately inert.
pub fn approved(v: &serde_json::Value) -> Vec<String> {
    if v["net_policy"].as_str() != Some(LOCAL_POLICY) {
        return Vec::new();
    }
    v["net"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|e| e.as_str().and_then(entry))
                .take(32)
                .collect()
        })
        .unwrap_or_default()
}

/// A mounted page's hosts: reachable through the proxy while it lives.
pub struct Grant(Vec<String>);

impl Grant {
    pub fn new(net: &[String]) -> Grant {
        let mut all = ALLOWED.lock().unwrap_or_else(|e| e.into_inner());
        for e in net {
            match all.iter_mut().find(|(h, _)| h == e) {
                Some((_, n)) => *n += 1,
                None => all.push((e.clone(), 1)),
            }
        }
        Grant(net.to_vec())
    }
}

impl Drop for Grant {
    fn drop(&mut self) {
        // Keep the permission and active-tunnel locks in this order, as
        // activate does. A tunnel cannot be added between revocation and the
        // shutdown pass.
        let mut all = ALLOWED.lock().unwrap_or_else(|e| e.into_inner());
        for e in &self.0 {
            if let Some((_, n)) = all.iter_mut().find(|(h, _)| h == e) {
                *n = n.saturating_sub(1);
            }
        }
        all.retain(|(_, n)| *n > 0);
        let active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        for tunnel in active.iter().filter(|tunnel| allows(&self.0, &tunnel.host)) {
            let _ = tunnel.client.shutdown(Shutdown::Both);
            let _ = tunnel.server.shutdown(Shutdown::Both);
        }
    }
}

fn granted_in(all: &[(String, usize)], host: &str) -> bool {
    let names: Vec<String> = all.iter().map(|(name, _)| name.clone()).collect();
    allows(&names, host)
}

/// Whether some mounted page was locally approved for `host`.
fn granted(host: &str) -> bool {
    let all = ALLOWED.lock().unwrap_or_else(|e| e.into_inner());
    granted_in(&all, host)
}

struct Live(u64);

impl Drop for Live {
    fn drop(&mut self) {
        ACTIVE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|tunnel| tunnel.id != self.0);
    }
}

/// Registers both sides while the permission lock is held. A concurrent
/// Grant drop either wins before the recheck or sees and closes this tunnel.
fn activate(host: &str, client: &TcpStream, server: &TcpStream) -> io::Result<Option<Live>> {
    let all = ALLOWED.lock().unwrap_or_else(|e| e.into_inner());
    if !granted_in(&all, host) {
        return Ok(None);
    }
    let id = NEXT_ACTIVE.fetch_add(1, Ordering::Relaxed);
    ACTIVE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(Active {
            id,
            host: host.to_owned(),
            client: client.try_clone()?,
            server: server.try_clone()?,
        });
    Ok(Some(Live(id)))
}

/// The proxy's port, started on first use. 1 (nothing listens there) if it
/// cannot start.
pub fn port() -> u16 {
    *PORT.get_or_init(|| match TcpListener::bind(("127.0.0.1", 0)) {
        Ok(listener) => {
            let port = listener.local_addr().map(|a| a.port()).unwrap_or(1);
            let _ = thread::Builder::new()
                .name("sixm-nui-net".into())
                .spawn(move || {
                    for stream in listener.incoming().flatten() {
                        if !take_slot() {
                            continue;
                        }
                        let started = thread::Builder::new()
                            .name("sixm-nui-tunnel".into())
                            .spawn(move || {
                                let _ = tunnel(stream);
                                OPEN.fetch_sub(1, Ordering::AcqRel);
                            });
                        if started.is_err() {
                            OPEN.fetch_sub(1, Ordering::AcqRel);
                        }
                    }
                });
            port
        }
        Err(_) => 1,
    })
}

fn take_slot() -> bool {
    OPEN.fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
        (n < MOST).then_some(n + 1)
    })
    .is_ok()
}

/// The request line's host, when it is `CONNECT host:443 HTTP/1.x`.
fn target(head: &str) -> Option<String> {
    let line = head.lines().next()?;
    let mut parts = line.split(' ');
    if parts.next()? != "CONNECT" {
        return None;
    }
    let (host, port) = parts.next()?.rsplit_once(':')?;
    if port != "443" || !parts.next()?.starts_with("HTTP/1.") {
        return None;
    }
    entry(host).filter(|h| !h.starts_with("*."))
}

/// The host a view asks, only for HTTPS on its default port and without user
/// information or an address literal.
pub fn uri_host(uri: &str) -> Option<&str> {
    let authority = uri
        .strip_prefix("https://")?
        .split(['/', '?', '#'])
        .next()?;
    let host = authority.strip_suffix(":443").unwrap_or(authority);
    (!host.contains(['@', ':'])).then_some(host)
}

fn tunnel(mut client: TcpStream) -> io::Result<()> {
    if !client.peer_addr()?.ip().is_loopback() {
        return Ok(());
    }
    client.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut head = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 8192 || client.read(&mut byte)? == 0 {
            return Ok(());
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head);
    let host = target(&head);
    let Some(host) = host.filter(|host| granted(host)) else {
        client.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    };
    // A public name only: nothing on the player's own machine or network.
    let addr = (host.as_str(), 443)
        .to_socket_addrs()?
        .find(|address| public(address.ip()));
    let Some(addr) = addr else {
        client.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    };
    let server = match TcpStream::connect_timeout(&addr, Duration::from_secs(10)) {
        Ok(stream) => stream,
        Err(_) => {
            client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")?;
            return Ok(());
        }
    };
    // Recheck after DNS and connect. Revocation cannot race between this
    // registration and its shutdown pass.
    let Some(_live) = activate(&host, &client, &server)? else {
        client.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    };
    client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
    for stream in [&client, &server] {
        stream.set_read_timeout(Some(LOOK))?;
        stream.set_write_timeout(Some(IDLE))?;
    }
    let start = Instant::now();
    let last = Arc::new(AtomicU64::new(0));
    let (mut client_up, mut server_up) = (client.try_clone()?, server.try_clone()?);
    let up_last = last.clone();
    let up = thread::spawn(move || {
        pump(&mut client_up, &mut server_up, start, &up_last);
        let _ = server_up.shutdown(Shutdown::Write);
    });
    let (mut client_down, mut server_down) = (client, server);
    pump(&mut server_down, &mut client_down, start, &last);
    let _ = client_down.shutdown(Shutdown::Write);
    let _ = up.join();
    Ok(())
}

fn pump(from: &mut TcpStream, to: &mut TcpStream, start: Instant, last: &AtomicU64) {
    let mut buf = [0u8; 16 * 1024];
    let now = || start.elapsed().as_millis() as u64;
    loop {
        match from.read(&mut buf) {
            Ok(0) => return,
            Ok(n) => {
                if to.write_all(&buf[..n]).is_err() {
                    return;
                }
                last.store(now(), Ordering::Release);
            }
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                if now().saturating_sub(last.load(Ordering::Acquire)) >= IDLE.as_millis() as u64 {
                    return;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

/// Whether `ip` is on the internet, by the same rules as larp-net's `ping::is_public`: not
/// this machine, a private network, or a range nobody answers from.
fn public(ip: std::net::IpAddr) -> bool {
    match ip.to_canonical() {
        std::net::IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_multicast()
                || matches!((a, b, c), (192, 0, 2) | (198, 51, 100) | (203, 0, 113))
                || (a == 198 && (b == 18 || b == 19))
                || (a == 100 && (64..128).contains(&b))
                || a == 0
                || a >= 240)
        }
        // Global unicast only, less the documentation ranges in it.
        std::net::IpAddr::V6(v) => {
            let [first, second, ..] = v.segments();
            (first & 0xe000) == 0x2000
                && !(first == 0x2001 && second == 0x0db8)
                && (first & 0xfff0) != 0x3ff0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_local_policy_mounts_are_approved() {
        let legacy = json!({"net":["www.youtube.com"]});
        assert!(approved(&legacy).is_empty());
        let local = json!({
            "net_policy": LOCAL_POLICY,
            "net": ["www.youtube.com", "*.googlevideo.com"]
        });
        assert_eq!(
            approved(&local),
            ["www.youtube.com", "*.googlevideo.com"]
        );
    }

    #[test]
    fn only_connect_443_to_a_name() {
        assert_eq!(
            target("CONNECT www.youtube.com:443 HTTP/1.1\r\n\r\n").as_deref(),
            Some("www.youtube.com")
        );
        assert!(target("GET http://www.youtube.com/ HTTP/1.1\r\n").is_none());
        assert!(target("CONNECT www.youtube.com:80 HTTP/1.1\r\n").is_none());
        assert!(target("CONNECT 10.0.0.1:443 HTTP/1.1\r\n").is_none());
        assert!(target("CONNECT localhost:443 HTTP/1.1\r\n").is_none());
        let net = vec!["*.googlevideo.com".to_owned()];
        assert!(allows(&net, "rr2---sn-x.googlevideo.com"));
        assert!(!allows(&net, "googlevideo.com.evil.com"));
        assert!(!public("192.168.1.2".parse().unwrap()));
        assert!(!public("::ffff:127.0.0.1".parse().unwrap()));
        assert!(public("142.250.1.1".parse().unwrap()));
        assert!(public("2607:f8b0::1".parse().unwrap()));
        for ip in ["0.1.2.3", "192.0.2.1", "198.51.100.1", "203.0.113.1", "198.18.0.1", "198.19.0.1", "100.64.0.1",
            "240.0.0.1", "255.255.255.255", "64:ff9b::7f00:1", "::1", "::7f00:1", "fec0::1", "2001:db8::1", "3fff::1"] {
            assert!(!public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn a_view_takes_443_written_out_as_the_same_address() {
        let net = vec!["www.youtube.com".to_owned(), "*.googlevideo.com".to_owned()];
        let reach = |uri: &str| uri_host(uri).is_some_and(|host| allows(&net, host));
        for uri in [
            "https://www.youtube.com/embed/x?autoplay=1",
            "https://www.youtube.com:443/embed/x?autoplay=1",
            "https://www.youtube.com",
            "https://www.youtube.com:443",
            "https://www.youtube.com?x=1",
            "https://www.youtube.com:443?x=1",
            "https://www.youtube.com#t",
            "https://www.youtube.com:443#t",
            "https://rr1---sn-x.googlevideo.com:443/videoplayback",
        ] {
            assert!(reach(uri), "{uri}");
        }
        for uri in [
            "http://www.youtube.com/",
            "http://www.youtube.com:443/",
            "https://www.youtube.com:80/",
            "https://www.youtube.com:8443/",
            "https://www.youtube.com:4430/",
            "https://www.youtube.com:/",
            "https://www.youtube.com:443:443/",
            "https://www.youtube.com:443@evil.example/",
            "https://evil.example@www.youtube.com:443/",
            "https://user:443@www.youtube.com/",
            "https://[::1]:443/",
            "https://evil.example:443/https://www.youtube.com:443/",
            "https://googlevideo.com:443/",
        ] {
            assert!(!reach(uri), "{uri}");
        }
        assert_eq!(
            uri_host("https://evil.example:443/?u=https://www.youtube.com"),
            Some("evil.example")
        );
        assert!(!uri_host("https://www.youtube.com:443/").is_some_and(|host| allows(&[], host)));
    }

    #[test]
    fn a_host_is_reachable_only_while_approved_mounts_exist() {
        let first = Grant::new(&["pics.example.org".to_owned()]);
        let second = Grant::new(&[
            "pics.example.org".to_owned(),
            "*.video.example.org".to_owned(),
        ]);
        assert!(granted("pics.example.org") && granted("x.video.example.org"));
        drop(second);
        assert!(granted("pics.example.org"));
        assert!(!granted("x.video.example.org"));
        drop(first);
        assert!(!granted("pics.example.org"));
    }

    #[test]
    fn revocation_closes_existing_tunnels() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut client_peer, _) = listener.accept().unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let server = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut server_peer, _) = listener.accept().unwrap();
        let grant = Grant::new(&["media.example.org".to_owned()]);
        let live = activate("media.example.org", &client, &server)
            .unwrap()
            .unwrap();
        drop(grant);
        for peer in [&mut client_peer, &mut server_peer] {
            peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
            let closed = match peer.read(&mut [0u8; 1]) {
                Ok(0) => true,
                Err(error) => matches!(
                    error.kind(),
                    io::ErrorKind::ConnectionAborted
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::NotConnected
                ),
                _ => false,
            };
            assert!(closed, "revocation must close both ends of an active tunnel");
        }
        drop(live);
    }

    #[test]
    fn tunnel_slots_are_taken_before_a_tunnel_starts() {
        let before = OPEN.load(Ordering::Acquire);
        let mut taken = 0;
        while take_slot() {
            taken += 1;
        }
        assert_eq!(before + taken, MOST);
        assert!(!take_slot());
        OPEN.fetch_sub(taken, Ordering::AcqRel);
    }
}
