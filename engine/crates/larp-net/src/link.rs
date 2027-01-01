//! The network of a game that has none of its own (PengVIn runs the title in
//! a network namespace with only loopback): a program outside, started with
//! the network (`fastermp-link`), does what needs one, and everything said
//! stays here. QUIC, TLS and the identity never leave this process; the
//! program only moves bytes and looks names up.
//!
//! The game holds one end of a `SOCK_SEQPACKET` pair, the program the other
//! (its input). Each request is one message, a verb, with one socket of a
//! new pair attached, the request's own channel:
//!
//! - `udp` (one end of a `SOCK_SEQPACKET` pair): the program binds a UDP
//!   socket and relays for it ([`crate::tunnel::relay`]) until the game's
//!   end closes; [`Link::udp`] is the game's end.
//! - `resolve <host:port>` (a stream): the answer, `ok <addr> <addr>…` or
//!   `err <why>`, one line, then the end.
//! - `connect <host:port>` (a stream): `ok` or `err <why>`, one line, then
//!   the connection's bytes both ways. HTTP goes through it by a `CONNECT`
//!   proxy on the game's loopback ([`proxy`]), which lets in only callers
//!   with its random password.
//! - `listen <port>` (a `SOCK_SEQPACKET` pair): the program listens on
//!   `127.0.0.1:<port>` outside, where the player's browser is, and answers
//!   `ok`, `err in-use <why>` (the port is taken) or `err <why>`; then each
//!   connection comes as a message with its
//!   socket attached, until the game's end closes ([`Link::listen`]).
//!
//! The program ends when the game's end closes. If it ends first, the next
//! use of the link starts another ([`set_restart`]), after a wait.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use base64::Engine as _;

use crate::tunnel::Tunnel;

// macOS has neither flag, so there these descriptors would outlive an exec.
// Only the server is built there, and it never opens this link.
#[cfg(target_os = "macos")]
const SOCK_CLOEXEC: libc::c_int = 0;
#[cfg(target_os = "macos")]
const MSG_CMSG_CLOEXEC: libc::c_int = 0;
#[cfg(not(target_os = "macos"))]
use libc::{MSG_CMSG_CLOEXEC, SOCK_CLOEXEC};

/// The longest request.
const MOST: usize = 512;
/// How long a lookup or a connection may take.
const WITHIN: Duration = Duration::from_secs(10);
/// The wait before starting the program again after it ended.
const FIRST_WAIT: Duration = Duration::from_secs(2);
/// The longest such wait.
const LONGEST_WAIT: Duration = Duration::from_secs(30);
/// The longest line of a request to the proxy, its end included.
const LINE: usize = 8 * 1024;
/// The most header lines in a request to the proxy.
const HEADERS: usize = 64;
/// The most connections the proxy carries at once.
const CONNECTIONS: usize = 64;
/// The proxy's user name; the password is random.
const USER: &str = "link";

/// The game's end of the link.
#[derive(Debug)]
pub struct Link {
    control: OwnedFd,
    /// The program has answered something through this link.
    answered: AtomicBool,
}

/// What starts a new link program: the game's end of its pair.
type Restart = dyn Fn() -> Option<OwnedFd> + Send + Sync;

/// The link of a process, and how to get another when its program ends.
struct Links {
    current: Mutex<Current>,
    /// Held while a program starts: one at a time.
    starting: Mutex<()>,
}

struct Current {
    link: Option<Arc<Link>>,
    restart: Option<Arc<Restart>>,
    waits: Waits,
}

/// When a program may be started again: 2 s after one ended, twice as long
/// after each start that did not give a link that answered, up to 30 s.
#[derive(Debug)]
struct Waits {
    wait: Duration,
    not_before: Option<Instant>,
}

static LINKS: Links = Links::new();

/// A `SOCK_SEQPACKET` pair, both ends closed on exec: the game's, the program's.
pub fn pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: two out descriptors.
    if unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET | SOCK_CLOEXEC, 0, fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both just made, ours alone.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

/// From now on this process's network goes through `control`, the game's
/// end of a link program's pair. It replaces the link there was (closing it
/// ends its program, once no request still holds it). False if the program
/// has already let go of its end.
pub fn install(control: OwnedFd) -> bool {
    LINKS.install(control)
}

/// How to start a new link program when the current one has ended: `f`
/// gives the game's end of the new one's pair, or `None`. Called by the
/// next use of the link after a wait, never twice at once.
pub fn set_restart(f: impl Fn() -> Option<OwnedFd> + Send + Sync + 'static) {
    LINKS.set_restart(Arc::new(f));
}

/// No link any more, and no new one: the program ends once no request still
/// holds the link.
pub fn shutdown() {
    LINKS.shutdown();
}

/// The link, when this process's network goes through one whose program
/// still runs. If it has ended, a new one, when it is time to start one.
pub fn get() -> Option<Arc<Link>> {
    LINKS.get()
}

pub fn active() -> bool {
    get().is_some()
}

/// `host:port`'s addresses: by the link when there is one.
pub fn lookup(host_port: &str) -> io::Result<Vec<SocketAddr>> {
    match get() {
        Some(l) => l.resolve(host_port),
        None => Ok(host_port.to_socket_addrs()?.collect()),
    }
}

/// The same, for async code (within a Tokio runtime).
pub async fn lookup_async(host_port: &str) -> io::Result<Vec<SocketAddr>> {
    match get() {
        Some(l) => {
            let host_port = host_port.to_owned();
            tokio::task::spawn_blocking(move || l.resolve(&host_port)).await.map_err(io::Error::other)?
        }
        None => Ok(tokio::net::lookup_host(host_port).await?.collect()),
    }
}

/// The proxy HTTP clients use when there is a link (a `CONNECT` proxy on
/// this process's loopback, with its password), `None` without one or if
/// it cannot listen. The same proxy for every link this process has.
pub fn proxy() -> Option<ureq::Proxy> {
    static AT: OnceLock<Option<(SocketAddr, String)>> = OnceLock::new();
    get()?;
    let (at, password) = AT
        .get_or_init(|| {
            let password = password().ok()?;
            let at = serve_proxy(Arc::new(get), Gate { credentials: format!("{USER}:{password}"), most: CONNECTIONS }).ok()?;
            Some((at, password))
        })
        .as_ref()?;
    ureq::Proxy::new(&format!("http://{USER}:{password}@{at}")).ok()
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Links {
    const fn new() -> Links {
        Links { current: Mutex::new(Current { link: None, restart: None, waits: Waits::new() }), starting: Mutex::new(()) }
    }

    fn install(&self, control: OwnedFd) -> bool {
        let link = Arc::new(Link::new(control));
        let alive = link.alive();
        let old = lock(&self.current).link.replace(link);
        drop(old);
        alive
    }

    fn set_restart(&self, f: Arc<Restart>) {
        let old = lock(&self.current).restart.replace(f);
        drop(old);
    }

    fn shutdown(&self) {
        let mut c = lock(&self.current);
        let old = (c.link.take(), c.restart.take());
        c.waits = Waits::new();
        drop(c);
        drop(old);
    }

    fn get(&self) -> Option<Arc<Link>> {
        if let Some(found) = self.settled() {
            return found;
        }
        // One start at a time; while one runs there is no link.
        let _starting = match self.starting.try_lock() {
            Ok(held) => held,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => return None,
        };
        // A start may have ended just before.
        if let Some(found) = self.settled() {
            return found;
        }
        let restart = lock(&self.current).restart.clone()?;
        let started = restart();
        let mut c = lock(&self.current);
        c.waits.started(Instant::now(), started.is_some());
        // Shut down or told another way to start meanwhile: not wanted.
        if !c.restart.as_ref().is_some_and(|r| Arc::ptr_eq(r, &restart)) {
            return None;
        }
        // Installed meanwhile: that one.
        if let Some(l) = &c.link {
            return Some(l.clone());
        }
        let link = Arc::new(Link::new(started?));
        c.link = Some(link.clone());
        Some(link)
    }

    /// What `get` answers without starting a program, or `None` when it is
    /// time to start one.
    fn settled(&self) -> Option<Option<Arc<Link>>> {
        let now = Instant::now();
        let mut c = lock(&self.current);
        if let Some(l) = c.link.clone() {
            if l.alive() {
                return Some(Some(l));
            }
            c.link = None;
            c.waits.died(now, l.answered.load(Ordering::Relaxed));
        }
        if c.restart.is_none() || !c.waits.due(now) {
            return Some(None);
        }
        None
    }
}

impl Waits {
    const fn new() -> Waits {
        Waits { wait: FIRST_WAIT, not_before: None }
    }

    /// The link ended at `now`; `answered`: its program had worked, so the
    /// waits start over.
    fn died(&mut self, now: Instant, answered: bool) {
        if answered {
            self.wait = FIRST_WAIT;
        }
        self.not_before = Some(now + self.wait);
    }

    fn due(&self, now: Instant) -> bool {
        self.not_before.is_none_or(|t| now >= t)
    }

    /// A start at `now`; `linked`: it gave a link.
    fn started(&mut self, now: Instant, linked: bool) {
        self.wait = (self.wait * 2).min(LONGEST_WAIT);
        if !linked {
            self.not_before = Some(now + self.wait);
        }
    }
}

impl Link {
    fn new(control: OwnedFd) -> Link {
        Link { control, answered: AtomicBool::new(false) }
    }

    /// Whether the program still holds its end. It never sends on the
    /// control socket, so anything to read there is its end closing.
    fn alive(&self) -> bool {
        let mut p = libc::pollfd { fd: self.control.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        loop {
            // SAFETY: one pollfd, ours for the call.
            match unsafe { libc::poll(&mut p, 1, 0) } {
                0 => return true,
                n if n > 0 => return false,
                _ if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {}
                // Cannot tell: the next use will.
                _ => return true,
            }
        }
    }

    /// Sends `verb` with `channel`, the request's own socket.
    fn ask(&self, verb: &str, channel: OwnedFd) -> io::Result<()> {
        if verb.len() > MOST {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "too long a request"));
        }
        send(self.control.as_raw_fd(), verb.as_bytes(), channel.as_raw_fd())
    }

    /// A UDP socket outside, as a QUIC socket here (within a Tokio runtime).
    /// The relay outside ends when the tunnel goes.
    pub fn udp(&self) -> io::Result<Arc<Tunnel>> {
        let (ours, theirs) = pair()?;
        self.ask("udp", theirs)?;
        let tunnel = Tunnel::new(UnixDatagram::from(ours))?;
        self.answered.store(true, Ordering::Relaxed);
        Ok(tunnel)
    }

    /// `host:port`'s addresses, looked up outside.
    pub fn resolve(&self, host_port: &str) -> io::Result<Vec<SocketAddr>> {
        let (ours, theirs) = UnixStream::pair()?;
        self.ask(&format!("resolve {host_port}"), theirs.into())?;
        ours.set_read_timeout(Some(WITHIN + Duration::from_secs(2)))?;
        let mut line = String::new();
        if BufReader::new(ours).read_line(&mut line)? > 0 {
            self.answered.store(true, Ordering::Relaxed);
        }
        let addrs = answer(&line)?;
        addrs.split_ascii_whitespace().map(|a| a.parse().map_err(|_| bad("an address that is none"))).collect()
    }

    /// A connection to `host:port` outside, its bytes through the stream.
    pub fn connect(&self, host_port: &str) -> io::Result<UnixStream> {
        let (ours, theirs) = UnixStream::pair()?;
        self.ask(&format!("connect {host_port}"), theirs.into())?;
        ours.set_read_timeout(Some(WITHIN + Duration::from_secs(2)))?;
        // Byte by byte: what follows the line is the connection's.
        let mut line = Vec::new();
        let mut b = [0u8; 1];
        while line.len() < MOST {
            if (&ours).read(&mut b)? == 0 {
                break;
            }
            if b[0] == b'\n' {
                self.answered.store(true, Ordering::Relaxed);
                break;
            }
            line.push(b[0]);
        }
        answer(&String::from_utf8_lossy(&line))?;
        ours.set_read_timeout(None)?;
        Ok(ours)
    }

    /// Connections to `127.0.0.1:<port>` outside: there the player's browser
    /// can reach them, as it can't the game's own loopback. An error if the
    /// port is taken there. Waits for the program's answer (never on the
    /// game's tick), and stops waiting as soon as `stop` is set.
    pub fn listen(&self, port: u16, stop: &AtomicBool) -> io::Result<Listener> {
        let (ours, theirs) = pair()?;
        self.ask(&format!("listen {port}"), theirs)?;
        let until = Instant::now() + WITHIN + Duration::from_secs(2);
        while !readable(ours.as_raw_fd(), Duration::from_millis(100))? {
            if stop.load(Ordering::Relaxed) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "stopped"));
            }
            if Instant::now() >= until {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "the link program did not answer"));
            }
        }
        let mut line = [0u8; MOST];
        let (n, _) = receive(ours.as_raw_fd(), &mut line, 0)?;
        if n > 0 {
            self.answered.store(true, Ordering::Relaxed);
        }
        let line = String::from_utf8_lossy(&line[..n]);
        if let Some(why) = line.strip_prefix("err ").and_then(|w| w.strip_prefix(IN_USE)) {
            return Err(io::Error::new(io::ErrorKind::AddrInUse, why.trim().to_owned()));
        }
        answer(&line)?;
        Ok(Listener { channel: ours })
    }
}

/// How the program says a port to listen on is taken (`err in-use <why>`).
const IN_USE: &str = "in-use";

/// A port listened on outside ([`Link::listen`]); it closes there as this goes.
#[derive(Debug)]
pub struct Listener {
    channel: OwnedFd,
}

impl Listener {
    /// The next connection, if one came; it doesn't wait. An error once the
    /// program has stopped listening.
    pub fn accept(&self) -> io::Result<Option<TcpStream>> {
        let mut what = [0u8; 16];
        match receive(self.channel.as_raw_fd(), &mut what, libc::MSG_DONTWAIT) {
            Ok((0, _)) => Err(io::Error::new(io::ErrorKind::BrokenPipe, "the link program stopped listening")),
            Ok((_, Some(fd))) => Ok(Some(TcpStream::from(fd))),
            Ok((_, None)) => Ok(None),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// Whether `fd` has something to read (or its other end closed) within `within`.
fn readable(fd: RawFd, within: Duration) -> io::Result<bool> {
    let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    let ms = within.as_millis().min(i32::MAX as u128) as i32;
    loop {
        // SAFETY: one pollfd, ours for the call.
        match unsafe { libc::poll(&mut p, 1, ms) } {
            n if n >= 0 => return Ok(n > 0),
            _ => {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::Interrupted {
                    return Err(e);
                }
            }
        }
    }
}

fn bad(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_owned())
}

/// What follows `ok`, or the program's `err` as an error.
fn answer(line: &str) -> io::Result<&str> {
    let line = line.trim_end();
    if let Some(rest) = line.strip_prefix("ok") {
        return Ok(rest.trim_start());
    }
    let why = line.strip_prefix("err ").unwrap_or("the link program said nothing");
    Err(io::Error::other(why.to_owned()))
}

/// Sends one message with `fd` attached.
fn send(socket: RawFd, bytes: &[u8], fd: RawFd) -> io::Result<()> {
    let mut space = [0u64; 4];
    let mut iov = libc::iovec { iov_base: bytes.as_ptr() as *mut _, iov_len: bytes.len() };
    // SAFETY: a zeroed msghdr is valid; every pointer set below outlives the call.
    unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = space.as_mut_ptr().cast();
        msg.msg_controllen = libc::CMSG_SPACE(size_of::<RawFd>() as u32) as _;
        let header = libc::CMSG_FIRSTHDR(&msg);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(size_of::<RawFd>() as u32) as _;
        libc::CMSG_DATA(header).cast::<RawFd>().write_unaligned(fd);
        if libc::sendmsg(socket, &msg, libc::MSG_NOSIGNAL) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Sends one message with nothing attached.
fn say(socket: RawFd, bytes: &[u8]) -> io::Result<()> {
    // SAFETY: `bytes` is valid for its length during the call.
    if unsafe { libc::send(socket, bytes.as_ptr().cast(), bytes.len(), libc::MSG_NOSIGNAL) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Receives one message, with at most one descriptor (closed on exec). 0
/// bytes: the other end closed. `flags` as for `recvmsg` (`MSG_DONTWAIT`).
fn receive(socket: RawFd, bytes: &mut [u8], flags: i32) -> io::Result<(usize, Option<OwnedFd>)> {
    let mut space = [0u64; 8];
    let mut iov = libc::iovec { iov_base: bytes.as_mut_ptr().cast(), iov_len: bytes.len() };
    // SAFETY: as in `send`; the kernel fills what it says it filled.
    unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = space.as_mut_ptr().cast();
        msg.msg_controllen = size_of_val(&space) as _;
        let n = libc::recvmsg(socket, &mut msg, MSG_CMSG_CLOEXEC | flags);
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut fds = Vec::new();
        let mut header = libc::CMSG_FIRSTHDR(&msg);
        while !header.is_null() {
            if (*header).cmsg_level == libc::SOL_SOCKET && (*header).cmsg_type == libc::SCM_RIGHTS {
                let count = ((*header).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / size_of::<RawFd>();
                let data = libc::CMSG_DATA(header).cast::<RawFd>();
                fds.extend((0..count).map(|i| OwnedFd::from_raw_fd(data.add(i).read_unaligned())));
            }
            header = libc::CMSG_NXTHDR(&msg, header);
        }
        // More than one is not ours to keep: they close as `fds` drops.
        let one = if fds.len() == 1 { fds.pop() } else { None };
        Ok((n as usize, one))
    }
}

/// A random password for the proxy, from the system's randomness.
fn password() -> io::Result<String> {
    use ring::rand::SecureRandom as _;
    let mut bytes = [0u8; 16];
    ring::rand::SystemRandom::new().fill(&mut bytes).map_err(|_| io::Error::other("no randomness"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Where the proxy's connections go: the link at the time.
type Via = dyn Fn() -> Option<Arc<Link>> + Send + Sync;

/// Whom the proxy lets in, and how many at once.
struct Gate {
    /// `user:password`, as `Proxy-Authorization: Basic` carries it.
    credentials: String,
    most: usize,
}

impl Gate {
    /// Whether a `Proxy-Authorization` value is ours.
    fn lets_in(&self, value: &str) -> bool {
        let Some((scheme, encoded)) = value.trim().split_once(' ') else { return false };
        scheme.eq_ignore_ascii_case("basic")
            && base64::engine::general_purpose::STANDARD.decode(encoded.trim()).is_ok_and(|c| c == self.credentials.as_bytes())
    }
}

/// One of the proxy's connections at once, given back as it ends.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The `CONNECT` proxy: a listener on this process's loopback, each
/// connection to it let in by `gate` and carried by the link `via` gives.
/// Where it listens.
fn serve_proxy(via: Arc<Via>, gate: Gate) -> io::Result<SocketAddr> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let at = listener.local_addr()?;
    let gate = Arc::new(gate);
    let open = Arc::new(AtomicUsize::new(0));
    std::thread::Builder::new().name("link-proxy".into()).spawn(move || {
        for client in listener.incoming().flatten() {
            // Only this thread adds, so the count cannot pass the cap.
            if open.load(Ordering::SeqCst) >= gate.most {
                refuse(&client, "503 Service Unavailable", "");
                continue;
            }
            open.fetch_add(1, Ordering::SeqCst);
            let slot = Slot(open.clone());
            let (via, gate) = (via.clone(), gate.clone());
            let _ = std::thread::Builder::new().name("link-proxy-conn".into()).spawn(move || {
                proxied(&*via, &gate, client);
                drop(slot);
            });
        }
    })?;
    Ok(at)
}

/// An answer that ends the connection.
fn refuse(client: &TcpStream, status: &str, headers: &str) {
    let mut client = client;
    let _ = client.write_all(format!("HTTP/1.1 {status}\r\n{headers}Content-Length: 0\r\nConnection: close\r\n\r\n").as_bytes());
    let _ = client.shutdown(Shutdown::Write);
}

/// One line of a request, at most `LINE` bytes; `None` if longer.
fn request_line(reader: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut line = Vec::new();
    reader.take(LINE as u64).read_until(b'\n', &mut line)?;
    if line.ends_with(b"\n") {
        return Ok(Some(String::from_utf8_lossy(&line).into_owned()));
    }
    if line.len() == LINE {
        return Ok(None);
    }
    Err(io::ErrorKind::UnexpectedEof.into())
}

/// One proxied connection: its `CONNECT` request, then its bytes.
fn proxied(via: &Via, gate: &Gate, client: TcpStream) {
    let _ = client.set_read_timeout(Some(WITHIN));
    let mut reader = BufReader::new(&client);
    let first = match request_line(&mut reader) {
        Ok(Some(line)) => line,
        Ok(None) => return refuse(&client, "400 Bad Request", ""),
        Err(_) => return,
    };
    // Of the headers, only the password matters here.
    let mut allowed = false;
    let mut headers = 0;
    loop {
        let header = match request_line(&mut reader) {
            Ok(Some(line)) => line,
            Ok(None) => return refuse(&client, "431 Request Header Fields Too Large", ""),
            Err(_) => return,
        };
        if header.trim().is_empty() {
            break;
        }
        headers += 1;
        if headers > HEADERS {
            return refuse(&client, "431 Request Header Fields Too Large", "");
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.trim().eq_ignore_ascii_case("proxy-authorization") {
                allowed |= gate.lets_in(value);
            }
        }
    }
    if !allowed {
        return refuse(&client, "407 Proxy Authentication Required", "Proxy-Authenticate: Basic realm=\"link\"\r\n");
    }
    let target = match first.split_ascii_whitespace().collect::<Vec<_>>()[..] {
        ["CONNECT", target, _] => target.to_owned(),
        _ => return refuse(&client, "405 Method Not Allowed", ""),
    };
    // The link only for the dial: a new one may come while the bytes flow.
    let outside = match via().map(|link| link.connect(&target)) {
        Some(Ok(s)) => s,
        _ => return refuse(&client, "502 Bad Gateway", ""),
    };
    // Bytes the client sent after its request, before our answer, are its own.
    let early = reader.buffer().to_vec();
    drop(reader);
    let _ = client.set_read_timeout(None);
    if (&client).write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").is_err() || (&outside).write_all(&early).is_err() {
        return;
    }
    splice(client, outside);
}

/// A byte stream both ways between `a` and `b` until both have ended.
fn splice<A, B>(a: A, b: B)
where
    A: Half + Send + Sync + 'static,
    B: Half + Send + Sync + 'static,
    for<'x> &'x A: Read + Write,
    for<'x> &'x B: Read + Write,
{
    let (a, b) = (Arc::new(a), Arc::new(b));
    let (a2, b2) = (a.clone(), b.clone());
    let back = std::thread::spawn(move || {
        let _ = io::copy(&mut &*b2, &mut &*a2);
        a2.end_writes();
    });
    let _ = io::copy(&mut &*a, &mut &*b);
    b.end_writes();
    let _ = back.join();
}

/// A stream whose writing half can be ended alone.
trait Half {
    fn end_writes(&self);
}

impl Half for TcpStream {
    fn end_writes(&self) {
        let _ = self.shutdown(Shutdown::Write);
    }
}

impl Half for UnixStream {
    fn end_writes(&self) {
        let _ = self.shutdown(Shutdown::Write);
    }
}

/// The program's side: answers the game's requests on `control` until the
/// game's end closes.
pub fn serve(control: OwnedFd) -> io::Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let mut bytes = [0u8; MOST];
    loop {
        let (n, channel) = match receive(control.as_raw_fd(), &mut bytes, 0) {
            Ok(got) => got,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if n == 0 {
            return Ok(());
        }
        let (Ok(request), Some(channel)) = (std::str::from_utf8(&bytes[..n]), channel) else { continue };
        let (verb, arg) = request.split_once(' ').unwrap_or((request, ""));
        match verb {
            "udp" => {
                let _guard = runtime.enter();
                if let Some(relay) = udp_relay(channel) {
                    runtime.spawn(relay);
                }
            }
            "resolve" => {
                let arg = arg.to_owned();
                std::thread::spawn(move || {
                    let line = match lookup_by(&arg, Instant::now() + WITHIN) {
                        Ok(all) => format!("ok {}\n", all.iter().map(|a| a.to_string()).collect::<Vec<_>>().join(" ")),
                        Err(e) => format!("err {e}\n"),
                    };
                    let _ = UnixStream::from(channel).write_all(line.as_bytes());
                });
            }
            "connect" => {
                let arg = arg.to_owned();
                std::thread::spawn(move || dial(&arg, UnixStream::from(channel), WITHIN));
            }
            "listen" => {
                let arg = arg.to_owned();
                std::thread::spawn(move || listen_outside(&arg, channel));
            }
            // Not ours: the channel closes.
            _ => {}
        }
    }
}

/// A relay for `channel`, the program's end of a request's `SOCK_SEQPACKET`
/// pair, over a new UDP socket.
fn udp_relay(channel: OwnedFd) -> Option<impl Future<Output = ()>> {
    let unix = UnixDatagram::from(channel);
    unix.set_nonblocking(true).ok()?;
    let unix = tokio::net::UnixDatagram::from_std(unix).ok()?;
    let udp = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    // LAN discovery (`nearby`) asks the whole network.
    let _ = udp.set_broadcast(true);
    udp.set_nonblocking(true).ok()?;
    let udp = tokio::net::UdpSocket::from_std(udp).ok()?;
    Some(async move {
        let _ = crate::tunnel::relay(unix, udp).await;
    })
}

/// `connect <target>`: the answer on `channel`, then the bytes. The lookup
/// and every address tried all within `within`, so that the answer comes
/// before the game stops waiting.
fn dial(target: &str, channel: UnixStream, within: Duration) {
    let by = Instant::now() + within;
    let connected = lookup_by(target, by).and_then(|all| reach(all, by));
    match connected {
        Ok(tcp) => {
            if (&channel).write_all(b"ok\n").is_ok() {
                splice(channel, tcp);
            }
        }
        Err(e) => {
            let _ = (&channel).write_all(format!("err {e}\n").as_bytes());
        }
    }
}

/// `listen <port>`: `127.0.0.1:<port>` here, each connection passed on
/// `channel`, until the game's end closes. Only loopback, and only a port.
fn listen_outside(port: &str, channel: OwnedFd) {
    let fd = channel.as_raw_fd();
    let listener = match port.parse::<u16>() {
        Ok(p) if p != 0 => TcpListener::bind(("127.0.0.1", p)),
        _ => Err(io::Error::new(io::ErrorKind::InvalidInput, "not a port")),
    };
    let listener = match listener {
        Ok(l) => l,
        // A port that is taken is said apart (`err in-use`): the game then
        // tries another, where any other error ends its search.
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
            let _ = say(fd, format!("err {IN_USE} {e}").as_bytes());
            return;
        }
        Err(e) => {
            let _ = say(fd, format!("err {e}").as_bytes());
            return;
        }
    };
    if say(fd, b"ok").is_err() {
        return;
    }
    loop {
        let mut both = [
            libc::pollfd { fd: listener.as_raw_fd(), events: libc::POLLIN, revents: 0 },
            // The game never writes here: anything readable is its end closing.
            libc::pollfd { fd, events: libc::POLLIN, revents: 0 },
        ];
        // SAFETY: two pollfds, ours for the call.
        if unsafe { libc::poll(both.as_mut_ptr(), 2, -1) } < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return;
        }
        if both[1].revents != 0 {
            return;
        }
        if both[0].revents & libc::POLLIN != 0 {
            if let Ok((stream, _)) = listener.accept() {
                if send(fd, b"connection", stream.as_raw_fd()).is_err() {
                    return;
                }
            }
        }
    }
}

/// `target`'s addresses, if looked up by `by`. A lookup cannot be stopped:
/// one that takes longer finishes alone.
fn lookup_by(target: &str, by: Instant) -> io::Result<Vec<SocketAddr>> {
    let (said, heard) = std::sync::mpsc::channel();
    let target = target.to_owned();
    std::thread::Builder::new().name("link-lookup".into()).spawn(move || {
        let _ = said.send(target.to_socket_addrs().map(Vec::from_iter));
    })?;
    heard
        .recv_timeout(by.saturating_duration_since(Instant::now()))
        .unwrap_or_else(|_| Err(io::Error::new(io::ErrorKind::TimedOut, "the lookup took too long")))
}

/// A connection to the first of `all` that answers, all of them tried by `by`.
fn reach(all: impl IntoIterator<Item = SocketAddr>, by: Instant) -> io::Result<TcpStream> {
    let mut last = io::Error::new(io::ErrorKind::NotFound, "no address");
    for at in all {
        let left = by.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "no address answered in time"));
        }
        match TcpStream::connect_timeout(&at, left) {
            Ok(s) => return Ok(s),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// For other modules' tests: a proxy, with its password, over a link whose
/// program side runs in a thread of the test.
#[cfg(test)]
pub(crate) fn test_proxy() -> ureq::Proxy {
    let (ours, theirs) = pair().unwrap();
    std::thread::spawn(move || serve(theirs));
    let l = Arc::new(Link::new(ours));
    let credentials = format!("{USER}:{}", password().unwrap());
    let at = serve_proxy(Arc::new(move || Some(l.clone())), Gate { credentials: credentials.clone(), most: CONNECTIONS }).unwrap();
    ureq::Proxy::new(&format!("http://{credentials}@{at}")).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A link whose program side runs in a thread of this test.
    fn link() -> Arc<Link> {
        let (ours, theirs) = pair().unwrap();
        std::thread::spawn(move || serve(theirs));
        Arc::new(Link::new(ours))
    }

    /// A TCP server on loopback answering each line with `echo:` and it.
    fn echo_server() -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for c in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut r = BufReader::new(&c);
                    let mut line = String::new();
                    while r.read_line(&mut line).is_ok_and(|n| n > 0) {
                        let _ = (&c).write_all(format!("echo:{line}").as_bytes());
                        line.clear();
                    }
                });
            }
        });
        at
    }

    /// A proxy over `l` letting in at most `most` at once: where, and its
    /// `user:password`.
    fn proxy_over(l: Arc<Link>, most: usize) -> (SocketAddr, String) {
        let credentials = format!("{USER}:{}", password().unwrap());
        let at = serve_proxy(Arc::new(move || Some(l.clone())), Gate { credentials: credentials.clone(), most }).unwrap();
        (at, credentials)
    }

    fn basic(credentials: &str) -> String {
        format!("Proxy-Authorization: Basic {}\r\n", base64::engine::general_purpose::STANDARD.encode(credentials))
    }

    /// A connection to the proxy at `at` that has sent `request`.
    fn to_proxy(at: SocketAddr, request: &[u8]) -> TcpStream {
        let c = TcpStream::connect(at).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        (&c).write_all(request).unwrap();
        c
    }

    /// All the proxy says on `c` until it closes (or 5 s pass).
    fn said(c: &TcpStream) -> String {
        let mut all = Vec::new();
        let mut b = [0u8; 1024];
        // A reset after the answer, for what the proxy left unread, ends it too.
        while let Ok(n @ 1..) = (&*c).read(&mut b) {
            all.extend_from_slice(&b[..n]);
        }
        String::from_utf8_lossy(&all).into_owned()
    }

    #[test]
    fn names_are_looked_up_outside() {
        let l = link();
        let local = SocketAddr::from(([127, 0, 0, 1], 80));
        assert_eq!(l.resolve("127.0.0.1:80").unwrap(), [local]);
        assert!(l.resolve("localhost:80").unwrap().iter().all(|a| a.ip().is_loopback() && a.port() == 80));
        assert!(l.resolve("no-such-host.invalid:1").is_err());
        assert!(l.resolve("no port").is_err());
    }

    #[test]
    fn a_connection_carries_bytes_both_ways_and_a_refused_one_is_an_error() {
        let l = link();
        let at = echo_server();
        let s = l.connect(&at.to_string()).unwrap();
        (&s).write_all(b"hi\n").unwrap();
        let mut line = String::new();
        BufReader::new(&s).read_line(&mut line).unwrap();
        assert_eq!(line, "echo:hi\n");
        let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        assert!(l.connect(&closed.to_string()).is_err());
    }

    /// The game waits 12 s for a dial: all addresses together get one
    /// deadline, not one each.
    #[test]
    fn a_dial_tries_all_addresses_within_one_deadline() {
        // Addresses that never answer.
        let silent: Vec<SocketAddr> = (1..=3).map(|i| SocketAddr::from(([10, 255, 255, i], 9))).collect();
        let within = Duration::from_millis(400);
        let began = Instant::now();
        assert!(reach(silent, began + within).is_err());
        let took = began.elapsed();
        assert!(took < within * 2, "{took:?} for three addresses within {within:?}");
    }

    #[test]
    fn a_udp_socket_outside_answers_through_the_tunnel() {
        let l = link();
        let echo = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let echo_at = echo.local_addr().unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        // The link stays up while its relays are used: the program ends with it.
        let held = l.clone();
        let tunnel = rt.block_on(async { tokio::task::spawn_blocking(move || held.udp()).await.unwrap().unwrap() });
        let outside = quinn::AsyncUdpSocket::local_addr(&*tunnel).unwrap();
        assert_ne!(outside.port(), 0);
        tunnel.send_to(b"ping", SocketAddr::from(([127, 0, 0, 1], echo_at.port())));
        let mut b = [0u8; 16];
        echo.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let (n, from) = echo.recv_from(&mut b).unwrap();
        assert_eq!((&b[..n], from.port()), (&b"ping"[..], outside.port()));
        drop(l);
    }

    /// The program's relay for a tunnel ends when the game drops the tunnel:
    /// its UDP port (on every address) is free again.
    #[test]
    fn a_relay_outside_ends_with_its_tunnel() {
        let l = link();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let held = l.clone();
        let tunnel = rt.block_on(async { tokio::task::spawn_blocking(move || held.udp()).await.unwrap().unwrap() });
        let outside = quinn::AsyncUdpSocket::local_addr(&*tunnel).unwrap();
        drop(tunnel);
        let freed = Instant::now();
        while std::net::UdpSocket::bind(SocketAddr::from(([0, 0, 0, 0], outside.port()))).is_err() {
            assert!(freed.elapsed() < Duration::from_secs(5), "the relay's port {} stays taken", outside.port());
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(l);
    }

    /// The next connection from `l`, waiting up to 5 s.
    fn accepted(l: &Listener) -> TcpStream {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if let Some(s) = l.accept().unwrap() {
                return s;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no connection came through");
    }

    /// A browser outside reaches a port the game listens on through the link,
    /// its bytes both ways on a socket of its own; the port is free again once
    /// the game lets go of it, and a taken one is an error.
    #[test]
    fn a_port_listened_on_outside_hands_its_connections_in() {
        let l = link();
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let listener = l.listen(port, &AtomicBool::new(false)).unwrap();
        assert!(listener.accept().unwrap().is_none(), "nothing came yet, and accept doesn't wait");

        let browser = TcpStream::connect(("127.0.0.1", port)).unwrap();
        browser.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        (&browser).write_all(b"GET /fluxer?code=1 HTTP/1.1\r\n\r\n").unwrap();
        let inside = accepted(&listener);
        let mut line = String::new();
        BufReader::new(&inside).read_line(&mut line).unwrap();
        assert_eq!(line, "GET /fluxer?code=1 HTTP/1.1\r\n");
        (&inside).write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
        drop(inside);
        let mut back = String::new();
        (&browser).read_to_string(&mut back).unwrap();
        assert_eq!(back, "HTTP/1.1 200 OK\r\n\r\n");

        let taken = l.listen(port, &AtomicBool::new(false)).unwrap_err();
        assert_eq!(taken.kind(), io::ErrorKind::AddrInUse, "a taken port is said apart: {taken}");
        let not_a_port = l.listen(0, &AtomicBool::new(false)).unwrap_err();
        assert_ne!(not_a_port.kind(), io::ErrorKind::AddrInUse, "only a port is listened on: {not_a_port}");

        drop(listener);
        let until = Instant::now() + Duration::from_secs(5);
        while TcpListener::bind(("127.0.0.1", port)).is_err() {
            assert!(Instant::now() < until, "the port outside stays taken after the game let go");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A sign-in cancelled while the program has not answered ends its wait
    /// at once, rather than after the program's whole time.
    #[test]
    fn waiting_for_a_listen_ends_as_soon_as_it_is_stopped() {
        // A link whose program end is held but never served.
        let (ours, _program_end) = pair().unwrap();
        let l = Link::new(ours);
        let stop = Arc::new(AtomicBool::new(false));
        let stopper = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            stopper.store(true, Ordering::Relaxed);
        });
        let started = Instant::now();
        let stopped = l.listen(53682, &stop).unwrap_err();
        assert_eq!(stopped.kind(), io::ErrorKind::Interrupted, "{stopped}");
        assert!(started.elapsed() < Duration::from_secs(1), "a stop ends the wait: {:?}", started.elapsed());
    }

    #[test]
    fn http_goes_through_the_proxy() {
        let l = link();
        let site = TcpListener::bind("127.0.0.1:0").unwrap();
        let site_at = site.local_addr().unwrap();
        std::thread::spawn(move || {
            for c in site.incoming().flatten() {
                let mut r = BufReader::new(&c);
                let mut line = String::new();
                while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                    line.clear();
                }
                let _ = (&c).write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nlinks");
            }
        });
        let (at, credentials) = proxy_over(l, CONNECTIONS);
        let through = |url: String| -> ureq::Agent { ureq::Agent::config_builder().proxy(Some(ureq::Proxy::new(&url).unwrap())).build().into() };
        let agent = through(format!("http://{credentials}@{at}"));
        let mut response = agent.get(&format!("http://{site_at}/")).call().unwrap();
        let body = response.body_mut().read_to_string().unwrap();
        assert_eq!(body, "links");
        let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        assert!(agent.get(&format!("http://{closed}/")).call().is_err(), "a target that refuses");
        assert!(through(format!("http://{at}")).get(&format!("http://{site_at}/")).call().is_err(), "no password");
    }

    /// Anyone in the namespace can reach the proxy: only who has its password
    /// gets through, and the others get no connection at all.
    #[test]
    fn the_proxy_lets_in_only_who_has_its_password() {
        let (at, credentials) = proxy_over(link(), CONNECTIONS);
        let watched = TcpListener::bind("127.0.0.1:0").unwrap();
        watched.set_nonblocking(true).unwrap();
        let w = watched.local_addr().unwrap();
        let wrong = format!("{USER}:{}", password().unwrap());
        for (who, headers) in [
            ("none", String::new()),
            ("a wrong password", basic(&wrong)),
            ("another scheme", format!("Proxy-Authorization: Bearer {credentials}\r\n")),
        ] {
            let c = to_proxy(at, format!("CONNECT {w} HTTP/1.1\r\nHost: {w}\r\n{headers}\r\n").as_bytes());
            let answer = said(&c);
            assert!(answer.starts_with("HTTP/1.1 407 "), "{who}: {answer:?}");
            assert!(answer.contains("Proxy-Authenticate: Basic"), "{who}: {answer:?}");
            assert_eq!(watched.accept().unwrap_err().kind(), io::ErrorKind::WouldBlock, "{who}: no connection made");
        }
        let echo = echo_server();
        let c = to_proxy(at, format!("CONNECT {echo} HTTP/1.1\r\nHost: {echo}\r\n{}\r\n", basic(&credentials)).as_bytes());
        let mut r = BufReader::new(&c);
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        assert!(line.starts_with("HTTP/1.1 200 "), "{line:?}");
        r.read_line(&mut line).unwrap();
        (&c).write_all(b"hi\n").unwrap();
        line.clear();
        r.read_line(&mut line).unwrap();
        assert_eq!(line, "echo:hi\n");
    }

    /// A request that never ends its line, or never ends its headers, is
    /// turned away at the limit and not read on.
    #[test]
    fn the_proxy_turns_away_lines_too_long_and_too_many_headers() {
        let (at, credentials) = proxy_over(link(), CONNECTIONS);
        let long = "x".repeat(LINE + 100);
        let many = "X-Any: 1\r\n".repeat(HEADERS + 1);
        let cases = [
            ("a long request line", long.clone(), "HTTP/1.1 400 "),
            ("a long header", format!("CONNECT a:1 HTTP/1.1\r\nX-Long: {long}"), "HTTP/1.1 431 "),
            ("too many headers", format!("CONNECT a:1 HTTP/1.1\r\n{}{many}", basic(&credentials)), "HTTP/1.1 431 "),
        ];
        for (what, request, want) in cases {
            let answer = said(&to_proxy(at, request.as_bytes()));
            assert!(answer.starts_with(want), "{what}: {answer:?}");
        }
    }

    /// Past its cap of connections at once, the proxy answers 503 at once;
    /// a connection that ends makes room again.
    #[test]
    fn the_proxy_turns_away_connections_over_its_cap() {
        let (at, _) = proxy_over(link(), 2);
        // Two that say nothing yet, and hold their places.
        let first = TcpStream::connect(at).unwrap();
        let _second = TcpStream::connect(at).unwrap();
        let answer = said(&to_proxy(at, b""));
        assert!(answer.starts_with("HTTP/1.1 503 "), "{answer:?}");
        drop(first);
        let freed = Instant::now();
        loop {
            let answer = said(&to_proxy(at, b"CONNECT a:1 HTTP/1.1\r\n\r\n"));
            if answer.starts_with("HTTP/1.1 407 ") {
                break;
            }
            assert!(answer.starts_with("HTTP/1.1 503 "), "{answer:?}");
            assert!(freed.elapsed() < Duration::from_secs(5), "no room after one ended");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn the_program_ends_when_the_game_lets_go() {
        let (ours, theirs) = pair().unwrap();
        let program = std::thread::spawn(move || serve(theirs));
        drop(ours);
        assert!(program.join().unwrap().is_ok());
    }

    /// Waits until `program` (a `serve`) has returned, at most 5 s.
    fn ended(program: std::thread::JoinHandle<io::Result<()>>, what: &str) {
        let since = Instant::now();
        while !program.is_finished() {
            assert!(since.elapsed() < Duration::from_secs(5), "{what}: the program still runs");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(program.join().unwrap().is_ok(), "{what}");
    }

    /// A program that ends is replaced by the next use of the link, not at
    /// once but after the first wait; another link installed closes the one
    /// before; a shutdown ends the program and starts none.
    #[test]
    fn a_link_whose_program_ended_is_started_again_after_a_wait() {
        let links = Links::new();
        let starts = Arc::new(AtomicUsize::new(0));
        let programs = Arc::new(Mutex::new(Vec::new()));
        let (s, p) = (starts.clone(), programs.clone());
        links.set_restart(Arc::new(move || {
            s.fetch_add(1, Ordering::SeqCst);
            let (ours, theirs) = pair().ok()?;
            lock(&p).push(std::thread::spawn(move || serve(theirs)));
            Some(ours)
        }));

        // A program that runs, then another installed in its place.
        let (ours, theirs) = pair().unwrap();
        let replaced = std::thread::spawn(move || serve(theirs));
        assert!(links.install(ours));
        let (ours, theirs) = pair().unwrap();
        assert!(links.install(ours));
        ended(replaced, "the replaced link's");
        assert!(links.get().is_some());

        // Its program ends.
        drop(theirs);
        let died = Instant::now();
        assert!(links.get().is_none(), "no link while waiting");
        assert_eq!(starts.load(Ordering::SeqCst), 0, "not started again at once");
        let link = loop {
            if let Some(l) = links.get() {
                break l;
            }
            assert!(died.elapsed() < Duration::from_secs(5), "started again within 5 s");
            std::thread::sleep(Duration::from_millis(50));
        };
        assert!(died.elapsed() >= FIRST_WAIT, "started again after {:?}", died.elapsed());
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        assert_eq!(link.resolve("127.0.0.1:80").unwrap(), [SocketAddr::from(([127, 0, 0, 1], 80))]);
        drop(link);

        links.shutdown();
        let program = lock(&programs).pop().unwrap();
        ended(program, "after a shutdown");
        assert!(links.get().is_none());
        assert_eq!(starts.load(Ordering::SeqCst), 1, "none started after a shutdown");
    }

    /// Many uses at once of a link that is due a start start one program.
    #[test]
    fn a_program_is_started_once_at_a_time() {
        let links = Arc::new(Links::new());
        let (starts, inside, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (s, i, m) = (starts.clone(), inside.clone(), most.clone());
        links.set_restart(Arc::new(move || {
            s.fetch_add(1, Ordering::SeqCst);
            m.fetch_max(i.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(300));
            i.fetch_sub(1, Ordering::SeqCst);
            let (ours, theirs) = pair().ok()?;
            std::thread::spawn(move || serve(theirs));
            Some(ours)
        }));
        let together = Arc::new(std::sync::Barrier::new(4));
        let users: Vec<_> = (0..4)
            .map(|_| {
                let (links, together) = (links.clone(), together.clone());
                std::thread::spawn(move || {
                    together.wait();
                    links.get().is_some()
                })
            })
            .collect();
        for u in users {
            u.join().unwrap();
        }
        assert_eq!((starts.load(Ordering::SeqCst), most.load(Ordering::SeqCst)), (1, 1));
        assert!(links.get().is_some());
        links.shutdown();
    }

    #[test]
    fn waits_double_up_to_a_cap_and_start_over_after_a_link_that_answered() {
        let s = Duration::from_secs;
        let t = Instant::now();
        let mut w = Waits::new();
        assert!(w.due(t), "nothing has ended yet");
        w.died(t, false);
        assert!(!w.due(t + s(2) - Duration::from_millis(1)));
        assert!(w.due(t + s(2)));
        // Starts that give no link.
        let mut at = t + s(2);
        for wait in [4, 8, 16, 30, 30] {
            w.started(at, false);
            assert!(!w.due(at + s(wait) - Duration::from_millis(1)), "{wait} s");
            assert!(w.due(at + s(wait)), "{wait} s");
            at += s(wait);
        }
        // A link that ends before it answered anything: the wait goes on.
        w.started(at, true);
        w.died(at, false);
        assert!(!w.due(at + s(29)));
        // One that worked: from the start.
        w.died(at, true);
        assert!(w.due(at + s(2)));
    }

    #[test]
    fn answers_are_read_as_said() {
        let cases: [(&str, Result<&str, &str>); 4] = [
            ("ok 1.2.3.4:5 [::1]:6\n", Ok("1.2.3.4:5 [::1]:6")),
            ("ok\n", Ok("")),
            ("err no such host\n", Err("no such host")),
            ("", Err("the link program said nothing")),
        ];
        for (line, want) in cases {
            assert_eq!(answer(line).map_err(|e| e.to_string()), want.map_err(str::to_owned), "{line:?}");
        }
    }
}
