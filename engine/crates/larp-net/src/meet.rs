//! Joining a server behind a router that lets no one in, with no tunnel. A
//! router does let in whoever its own side wrote to first, so both sides
//! write to each other at once, and for that each must hear of the other. An
//! *introducer* (a sixm server started with `--introduce`, that anyone can
//! reach) tells them:
//!
//! 1. The host's server learns its address outside ([`crate::socket`]), signs
//!    in at the introducer with its certificate, and stays connected.
//! 2. A game that can't reach it asks the introducer for it, by fingerprint or
//!    by invite code, giving its own address outside.
//! 3. The introducer tells each the other's address. Both knock, both routers
//!    open, and the game connects to the server directly. The introducer
//!    carries none of the play.
//!
//! The introducer is found on the server list by its key ([`INTRODUCER`]): it
//! hears players' addresses, so not just any server may be it. It need not be
//! trusted further: only a server with the certificate asked for is joined,
//! and a host proves it has the certificate it signs in with.
//!
//! An *invite code* (`sixm-k3f9-…`) is the start of a server's fingerprint: it
//! stays the same when the host's address changes, and holds no address.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rustls::SignatureScheme;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};

use crate::proto::{read_msg, reader, write_msg};
use crate::socket::{Heard, Shared};
use crate::{Error, tls};

/// What the introducer is spoken to in; other servers don't offer it.
pub const ALPN: &[u8] = b"sixm-meet/1";
/// The introducer's key on the server list (sixm's public server).
pub const INTRODUCER: &str = "cb470bc20d32537b2de5f74211095e077f7bacee0bd3023c7ec1446a6bd3d77c";
/// Who says which address we have outside.
const STUN: [&str; 2] = ["stun.cloudflare.com:3478", "stun.l.google.com:19302"];
/// A router forgets a quiet port after half a minute or so.
const KEEP_OPEN: Duration = Duration::from_secs(20);
const ANSWER_IN: Duration = Duration::from_secs(5);
const MOST_HOSTS: usize = 4096;
/// The most that sign in from one address (an IPv6 network is one): one address alone can't fill the table.
const HOSTS_PER_ADDRESS: usize = 8;
/// Introductions to one host: so many at once, then so many a second.
const MOST_VISITS: f32 = 40.0;
const VISITS_A_SECOND: f32 = 8.0;
/// A host's outside test ([`probe`]): once per address in so long.
const PROBE_EVERY: Duration = Duration::from_secs(10);

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "say", rename_all = "snake_case")]
enum Say {
    /// A host: my certificate (DER, hex).
    Host { cert: String },
    /// Sign this with its key.
    Sign { nonce: String },
    /// Signed; and where I am outside.
    Signed { signature: String, at: SocketAddr },
    Hosting,
    /// Not taken in, and why: said before the stream is finished, so a host
    /// that is turned away is not left to guess.
    Refused { why: String },
    /// The host's address outside is another now.
    Moved { at: SocketAddr },
    /// A game: the server I want (fingerprint or code), and where I am.
    Want { server: String, at: SocketAddr },
    Found { fingerprint: String, at: SocketAddr },
    Unknown,
    /// To a host: a game wants in from there.
    Visit { at: SocketAddr },
    /// A host's check (`sixm-server check`): knock at UDP `port` of the
    /// address this is asked from, from a port never written to.
    Probe { port: u16 },
    /// Knocked; or not (`sent: false`), when asked again too soon.
    Probed { sent: bool },
}

const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// A server's invite code.
pub fn code(fingerprint: &str) -> String {
    let start = u64::from_str_radix(fingerprint.get(..16).unwrap_or("0"), 16).unwrap_or(0);
    let c: String = (0..12).map(|i| char::from(ALPHABET[(start >> (59 - 5 * i) & 31) as usize])).collect();
    format!("sixm-{}-{}-{}", &c[..4], &c[4..8], &c[8..])
}

/// `s` as an invite code, as written by [`code`]; `None` if it isn't one.
/// Case, spaces and dashes don't matter, nor o for 0 and i or l for 1.
pub fn read_code(s: &str) -> Option<String> {
    let s = s.trim().to_lowercase();
    let c: String = s
        .strip_prefix("sixm")?
        .chars()
        .filter(|c| !matches!(c, '-' | ' ' | '_'))
        .map(|c| match c {
            'o' => '0',
            'i' | 'l' => '1',
            c => c,
        })
        .collect();
    (c.len() == 12 && c.bytes().all(|b| ALPHABET.contains(&b))).then(|| format!("sixm-{}-{}-{}", &c[..4], &c[4..8], &c[8..]))
}

/// Whether `what` (a fingerprint or a code) means the server with
/// `fingerprint`.
pub fn means(what: &str, fingerprint: &str) -> bool {
    what.eq_ignore_ascii_case(fingerprint) || read_code(what).is_some_and(|c| c == code(fingerprint))
}

/// Whom to ask: the usual ones, or stand-ins for tests.
#[derive(Clone, Debug, Default)]
pub struct Ways {
    pub(crate) retry: bool,
    #[cfg(test)]
    rows: Option<Vec<crate::list::Listed>>,
    stun: Vec<String>,
    /// Address and fingerprint; `None`, looked up on the list.
    introducer: Option<(String, String)>,
    /// A test on one PC: private addresses are fine.
    pub(crate) test: bool,
}

impl Ways {
    /// `SIXM_STUN` (addresses, with commas) and `SIXM_INTRODUCER` (`address
    /// fingerprint`) stand in, to test on one PC: a game and a server then also
    /// act as if each were behind a router.
    pub fn usual() -> Ways {
        let var = |n: &str| std::env::var(n).ok().filter(|v| !v.is_empty());
        match (var("SIXM_STUN"), var("SIXM_INTRODUCER").as_deref().and_then(|v| v.split_once(' '))) {
            (Some(stun), Some((at, fp))) => Ways::test(stun.split(',').map(str::to_owned).collect(), at, fp),
            _ => Ways { stun: STUN.map(str::to_owned).to_vec(), ..Default::default() },
        }
    }

    pub(crate) fn test(stun: Vec<String>, at: &str, fingerprint: &str) -> Ways {
        Ways { stun, introducer: Some((at.to_owned(), fingerprint.to_owned())), test: true, ..Default::default() }
    }

    /// Only a real internet address is ever knocked at: an introducer must not
    /// turn anyone's game or server on their own network.
    fn fit(&self, at: SocketAddr) -> bool {
        self.test || is_public(at)
    }

    /// Connects to the introducer.
    async fn introducer(&self) -> Result<(quinn::Endpoint, quinn::Connection), Error> {
        self.introducer_with_list(None).await
    }

    async fn directory(&self) -> Result<Vec<crate::list::Listed>, Error> {
        #[cfg(test)]
        if let Some(rows) = &self.rows {
            return Ok(rows.clone());
        }
        let retry = self.retry;
        tokio::task::spawn_blocking(move || if retry { crate::list::retry_routes() }
            else { crate::list::fetch(crate::list::DEFAULT_LIST) })
            .await.map_err(|e| Error::Io(e.to_string()))?
    }

    async fn introducer_with_list(&self, share: Option<DirectoryTx>) -> Result<(quinn::Endpoint, quinn::Connection), Error> {
        let (at, fingerprint) = match &self.introducer {
            Some(i) => i.clone(),
            None => {
                let rows = self.directory().await?;
                let service = rows.iter().find(|s| s.key == INTRODUCER)
                    .map(|it| (it.join.clone(), it.listing.fingerprint.clone()));
                // Reuse the one directory read immediately, even if the
                // introducer itself is missing or its handshake stalls.
                if let Some(tx) = share { let _ = tx.send(rows); }
                service.ok_or_else(|| Error::Io("the introducer is not on the server list".into()))?
            }
        };
        let retry = self.retry;
        let at = tokio::time::timeout(Duration::from_secs(2),
            tokio::task::spawn_blocking(move || crate::client::resolve_attempt(&at, retry)))
            .await.map_err(|_| Error::Io("introducer lookup timed out".into()))?
            .map_err(|e| Error::Io(e.to_string()))??;
        let bind: SocketAddr = if at.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" }.parse().expect("address");
        let endpoint = crate::socket::bind_game(bind, false, self.retry).await.and_then(|s| s.endpoint(None)).map_err(crate::socket::refused)?;
        let connecting = endpoint.connect_with(tls::meet_config(fingerprint)?, at, "sixm").map_err(|e| Error::Io(e.to_string()))?;
        let conn = within(async { connecting.await.map_err(|e| Error::Io(format!("the introducer: {e}"))) }).await?;
        Ok((endpoint, conn))
    }
}

fn is_public(at: SocketAddr) -> bool {
    let IpAddr::V4(v) = at.ip().to_canonical() else { return false };
    let [a, b, ..] = v.octets();
    at.port() != 0
        && !(v.is_private() || v.is_loopback() || v.is_link_local() || v.is_documentation() || v.is_unspecified())
        && !(a == 100 && (64..128).contains(&b))
        && a != 0
        && a < 224
}

/// What a limit per address counts by: the address itself; for IPv6 one network, its first 64 bits
/// (one machine has a whole range of its own); an IPv4 address written as IPv6 is that address.
pub fn one_address(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => {
            let [a, b, c, d, ..] = v6.segments();
            IpAddr::V6(Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0))
        }
        v4 => v4,
    }
}

async fn within<T>(f: impl Future<Output = Result<T, Error>>) -> Result<T, Error> {
    tokio::time::timeout(ANSWER_IN, f).await.unwrap_or_else(|_| Err(Error::Io("the introducer didn't answer".into())))
}

/// Knocks at `at` for long enough that the other side has begun too.
async fn knock(socket: &Shared, at: SocketAddr) {
    for wait in [0, 60, 120, 200, 300, 400, 600, 800] {
        tokio::time::sleep(Duration::from_millis(wait)).await;
        socket.knock(at);
    }
}

// ---------------------------------------------------------------- the game

/// Finds the server `what` (a fingerprint or a code) and opens the way to it
/// from `socket`. Gives where it is and its fingerprint.
pub async fn reach(socket: &Arc<Shared>, ways: &Ways, what: &str) -> Result<(SocketAddr, String), Error> {
    let mut route = introduced(socket, ways, what, None).await?;
    let at = tokio::time::timeout(Duration::from_millis(1500), route.knock(false))
        .await.ok().flatten().unwrap_or(route.at);
    Ok((at, route.fingerprint))
}

type DirectoryTx = tokio::sync::oneshot::Sender<Vec<crate::list::Listed>>;

// A listed server may be directly reachable even if the introducer is down.
// Story and free-roam entries can share a target. Never guess between targets
// or replace a full certificate pin with a short invite.
pub(crate) async fn listed_route(
    rows: &[crate::list::Listed],
    what: &str,
    direct: Option<SocketAddr>,
    local_test: bool,
) -> Option<(SocketAddr, String)> {
    let mut matches = rows.iter().filter(|r| {
        let fp = &r.listing.fingerprint;
        fp.len() == 64 && fp.bytes().all(|b| b.is_ascii_hexdigit()) && means(what, fp)
    });
    let row = matches.next()?;
    if row.listing.version != crate::proto::VERSION || matches.any(|other| {
        other.join != row.join || other.listing.fingerprint != row.listing.fingerprint
            || other.listing.version != row.listing.version
    }) {
        return None;
    }
    let mut addresses = tokio::time::timeout(Duration::from_secs(2), crate::reach::lookup_host(&row.join))
        .await.ok()?.ok()?;
    let at = addresses.find(|at| {
        at.is_ipv4() && at.port() == row.listing.port && Some(*at) != direct
            && (is_public(*at) || (cfg!(test) && local_test && at.ip().is_loopback()))
    })?;
    Some((at, row.listing.fingerprint.clone()))
}

pub(crate) struct Introduction {
    pub(crate) at: SocketAddr,
    pub(crate) fingerprint: String,
    heard: tokio::sync::broadcast::Receiver<Heard>,
}

impl Introduction {
    /// A router can translate the server port after registration. A knock
    /// only suggests a port on the same host, never a different identity.
    pub(crate) async fn knock(&mut self, alternate: bool) -> Option<SocketAddr> {
        loop {
            match self.heard.recv().await {
                Ok(Heard::Knock(from)) if from.ip() == self.at.ip() && from.port() != 0
                    && (!alternate || from != self.at) => return Some(from),
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                _ => {}
            }
        }
    }
}

pub(crate) async fn introduced(
    socket: &Arc<Shared>, ways: &Ways, what: &str, rows: Option<DirectoryTx>,
) -> Result<Introduction, Error> {
    let (outside, introducer) = tokio::join!(socket.first_outside(&ways.stun, ways.retry), ways.introducer_with_list(rows));
    let (mine, (_endpoint, conn)) = with_outside(&outside, introducer)?;
    // Subscribe before asking: a peer can knock before Found reaches us.
    let heard = socket.listen();
    let (fingerprint, at) = within(async {
        let (mut send, mut recv) = conn.open_bi().await.map_err(|e| Error::Io(e.to_string()))?;
        write_msg(&mut send, &Say::Want { server: what.to_owned(), at: mine }).await?;
        match read_msg::<Say>(&mut recv).await? {
            Some(Say::Found { fingerprint, at }) => Ok((fingerprint, at)),
            Some(Say::Unknown) => Err(Error::Io("that server isn't running, or isn't open to others".into())),
            other => Err(Error::Protocol(format!("the introducer said {other:?}"))),
        }
    })
    .await?;
    conn.close(0u32.into(), b"thanks");
    if !means(what, &fingerprint) || !ways.fit(at) {
        return Err(Error::Protocol("the introducer named another server".into()));
    }
    let s = socket.clone();
    tokio::spawn(async move { knock(&s, at).await });
    Ok(Introduction { at, fingerprint, heard })
}

// ---------------------------------------------------------------- the host

/// The addresses this socket has outside, as the STUN servers saw it (see
/// [`Shared::outside`]): one for each that answered.
pub async fn outside(socket: &Shared, ways: &Ways) -> Vec<SocketAddr> {
    socket.outside(&ways.stun).await
}

/// A host's outside test: asks the introducer to knock at UDP `port` of the
/// address this asks from. Gives the address the knocks come from (any port of
/// it): one that gets in shows that anyone outside can reach that port.
///
/// The introducer knocks only at the address that asks, a few small datagrams,
/// once per address in [`PROBE_EVERY`]: it can't be made to write to others.
pub async fn probe(ways: &Ways, port: u16) -> Result<IpAddr, Error> {
    let (_endpoint, conn) = ways.introducer().await?;
    let from = conn.remote_address().ip().to_canonical();
    let sent = within(async {
        let (mut send, mut recv) = conn.open_bi().await.map_err(|e| Error::Io(e.to_string()))?;
        write_msg(&mut send, &Say::Probe { port }).await?;
        match read_msg::<Say>(&mut recv).await {
            Ok(Some(Say::Probed { sent })) => Ok(sent),
            // An older introducer hangs up on a word it doesn't know.
            _ => Err(Error::Refused("the introducer doesn't offer the outside test yet".into())),
        }
    })
    .await?;
    conn.close(0u32.into(), b"thanks");
    if !sent {
        return Err(Error::Refused("tested from this address a moment ago; try again in a minute".into()));
    }
    Ok(from)
}

/// Knocks at `at` from a new port of this machine: one `at`'s side never wrote to.
async fn knock_from_elsewhere(at: SocketAddr) {
    let bind: SocketAddr = if at.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" }.parse().expect("address");
    let Ok(socket) = tokio::net::UdpSocket::bind(bind).await else { return };
    for wait in [0, 300, 500, 700] {
        tokio::time::sleep(Duration::from_millis(wait)).await;
        let _ = socket.send_to(crate::socket::KNOCK, at).await;
    }
}

/// How a host stands with the introducer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Not known yet.
    Trying,
    /// Games are led here.
    Open,
    /// They are, but this router gives everyone another port: only some get in.
    Strict,
    /// The introducer, or the way to learn our address, can't be had now.
    Down,
}

/// What a host signs in with, and the socket it serves on.
#[derive(Clone)]
pub struct Host {
    pub(crate) socket: Arc<Shared>,
    pub(crate) cert: Arc<Vec<u8>>,
    pub(crate) key: Arc<Vec<u8>>,
}

/// A host's standing with the introducer, until dropped.
pub struct Signed {
    standing: watch::Receiver<Standing>,
    refused: Arc<Mutex<Option<String>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Signed {
    pub fn standing(&self) -> Standing {
        *self.standing.borrow()
    }

    /// Why the introducer last turned this host away, if it said (`Refused`).
    /// None when it gave no reason: it could not be reached, or it signed this
    /// host in and the connection went later.
    pub fn refused(&self) -> Option<String> {
        self.refused.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Drop for Signed {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn registration_delay(registered: bool, elapsed: Duration, previous: u64) -> u64 {
    if registered || elapsed > Duration::from_secs(60) { 2 } else { (previous * 2).min(60) }
}

impl Host {
    /// Signs in and stays so. `mapped`: the port the router opened for good, if
    /// it did: games come in there without knocking.
    pub fn sign_in(&self, ways: Ways, mapped: Option<u16>) -> Signed {
        let (tx, standing) = watch::channel(Standing::Trying);
        let refused: Arc<Mutex<Option<String>>> = Arc::default();
        let kept = refused.clone();
        let host = self.clone();
        let task = tokio::spawn(async move {
            let mut wait = 5;
            loop {
                let began = Instant::now();
                let said = host.stay(&ways, mapped, &tx).await;
                // Only a refusal is an answer about this host; anything else
                // (no answer, a maze of a network) says nothing about it.
                *kept.lock().unwrap_or_else(PoisonError::into_inner) =
                    match said { Err(Error::Refused(why)) => Some(why), _ => None };
                let registered = matches!(tx.send_replace(Standing::Down), Standing::Open | Standing::Strict);
                // A restart of the introducer ends every host's stay at once:
                // they don't all come back in the same second.
                // A short-lived but accepted registration also deserves fast
                // recovery. Keep exponential backoff for failed sign-ins.
                wait = registration_delay(registered, began.elapsed(), wait);
                let spread = u64::from(host.cert.last().copied().unwrap_or(0)) * 10;
                tokio::time::sleep(Duration::from_millis(wait * 1000 + spread)).await;
            }
        });
        Signed { standing, refused, task }
    }

    async fn stay(&self, ways: &Ways, mapped: Option<u16>, tx: &watch::Sender<Standing>) -> Result<(), Error> {
        let at = |outside: &[SocketAddr]| {
            let first = *outside.first()?;
            Some(mapped.map_or(first, |p| SocketAddr::new(first.ip(), p)))
        };
        let standing = |outside: &[SocketAddr]| match mapped {
            None if outside.windows(2).any(|w| w[0] != w[1]) => Standing::Strict,
            _ => Standing::Open,
        };
        let outside = self.socket.outside(&ways.stun).await;
        let mut here = at(&outside).ok_or_else(|| Error::Io("no address outside".into()))?;
        let (_endpoint, conn) = ways.introducer().await?;
        let (mut send, mut recv) = conn.open_bi().await.map_err(|e| Error::Io(e.to_string()))?;
        within(async {
            write_msg(&mut send, &Say::Host { cert: tls::hex(&self.cert) }).await?;
            let Some(Say::Sign { nonce }) = read_msg(&mut recv).await? else { return Err(Error::Protocol("no nonce".into())) };
            let signature = sign(&self.key, &nonce)?;
            write_msg(&mut send, &Say::Signed { signature, at: here }).await?;
            match read_msg(&mut recv).await? {
                Some(Say::Hosting) => Ok(()),
                Some(Say::Refused { why }) => Err(Error::Refused(why)),
                _ => Err(Error::Protocol("not taken in".into())),
            }
        })
        .await?;
        tx.send_replace(standing(&outside));
        let mut said = reader::<Say>(recv);
        // A refresh can take longer than a peer's entire knock burst. Keep
        // receiving visits on this registration while DNS and STUN run.
        let refresh = || async {
            tokio::time::sleep(KEEP_OPEN).await;
            self.socket.outside(&ways.stun).await
        };
        let mapping = refresh();
        tokio::pin!(mapping);
        loop {
            tokio::select! {
                msg = said.recv() => match msg {
                    Some(Ok(Some(Say::Visit { at }))) if ways.fit(at) => {
                        let s = self.socket.clone();
                        tokio::spawn(async move { knock(&s, at).await });
                    }
                    Some(Ok(Some(_))) => {}
                    _ => return Ok(()),
                },
                outside = &mut mapping => {
                    mapping.set(refresh());
                    if let Some(now) = at(&outside) {
                        tx.send_replace(standing(&outside));
                        if now != here {
                            here = now;
                            write_msg(&mut send, &Say::Moved { at: here }).await?;
                        }
                    }
                }
            }
        }
    }
}

fn words(nonce: &str) -> Vec<u8> {
    format!("sixm host {nonce}").into_bytes()
}

fn sign(key: &[u8], nonce: &str) -> Result<String, Error> {
    let no = |e: &dyn std::fmt::Display| Error::Key(format!("the certificate's key: {e}"));
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key));
    let key = rustls::crypto::ring::sign::any_supported_type(&key).map_err(|e| no(&e))?;
    let signer = key.choose_scheme(&[SignatureScheme::ED25519, SignatureScheme::ECDSA_NISTP256_SHA256, SignatureScheme::ECDSA_NISTP384_SHA384]).ok_or_else(|| no(&"of no known kind"))?;
    signer.sign(&words(nonce)).map(|s| tls::hex(&s)).map_err(|e| no(&e))
}

fn signed(cert: &[u8], nonce: &str, signature: &str) -> bool {
    let der = CertificateDer::from(cert);
    let (Ok(c), Some(s)) = (webpki::EndEntityCert::try_from(&der), tls::unhex(signature)) else { return false };
    // The one for the certificate's kind of key; the others say no.
    [webpki::ring::ED25519, webpki::ring::ECDSA_P256_SHA256, webpki::ring::ECDSA_P384_SHA384].into_iter().any(|kind| c.verify_signature(kind, &words(nonce), &s).is_ok())
}

// ---------------------------------------------------------- the introducer

struct Known {
    at: SocketAddr,
    /// The network it signed in from ([`one_address`]).
    address: IpAddr,
    tell: mpsc::Sender<Say>,
    /// Which sign-in this is: an older one ending leaves a newer alone.
    sign_in: u64,
    visits: (f32, Instant),
}

/// Whether the server `fingerprint` may sign in from `address`: one address brings at most
/// [`HOSTS_PER_ADDRESS`] servers, and there are at most [`MOST_HOSTS`] in all. A server already in
/// is not one more.
fn room(known: &HashMap<String, Known>, fingerprint: &str, address: IpAddr) -> Result<(), Error> {
    let again = known.contains_key(fingerprint);
    if !again && known.values().filter(|h| h.address == address).count() >= HOSTS_PER_ADDRESS {
        return Err(Error::Refused("too many hosts from one address".into()));
    }
    if known.len() >= MOST_HOSTS && !again {
        return Err(Error::Refused("too many hosts".into()));
    }
    Ok(())
}

/// The servers signed in here.
#[derive(Clone, Default)]
pub struct Introducer(Arc<Mutex<(HashMap<String, Known>, u64)>>, bool, Arc<Mutex<HashMap<IpAddr, Instant>>>);

impl std::fmt::Debug for Introducer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Introducer({} hosts)", self.hosts())
    }
}

impl Introducer {
    #[cfg(test)]
    pub(crate) fn for_tests() -> Introducer {
        Introducer(Arc::default(), true, Arc::default())
    }

    fn known(&self) -> std::sync::MutexGuard<'_, (HashMap<String, Known>, u64)> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How many servers are signed in.
    pub fn hosts(&self) -> usize {
        self.known().0.len()
    }

    /// Whether `address` may have its outside test now (see [`probe`]).
    fn may_probe(&self, address: IpAddr) -> bool {
        let address = one_address(address);
        let mut asked = self.2.lock().unwrap_or_else(PoisonError::into_inner);
        if asked.get(&address).is_some_and(|t| t.elapsed() < PROBE_EVERY) {
            return false;
        }
        if asked.len() >= MOST_HOSTS {
            asked.retain(|_, t| t.elapsed() < PROBE_EVERY);
            if asked.len() >= MOST_HOSTS {
                return false;
            }
        }
        asked.insert(address, Instant::now());
        true
    }

    fn fit(&self, at: SocketAddr) -> bool {
        self.1 || std::env::var_os("SIXM_STUN").is_some() || is_public(at)
    }

    /// One connection: a host, for as long as it stays, or a game's question.
    pub(crate) async fn serve(&self, conn: quinn::Connection) -> Result<(), Error> {
        let (mut send, mut recv) = within(async { conn.accept_bi().await.map_err(|e| Error::Io(e.to_string())) }).await?;
        match within(read_msg::<Say>(&mut recv)).await? {
            Some(Say::Want { server, at }) => {
                let answer = if self.fit(at) { self.visit(&server, at) } else { Say::Unknown };
                write_msg(&mut send, &answer).await?;
                let _ = send.finish();
                // The game closes once it has read it.
                let _ = tokio::time::timeout(ANSWER_IN, conn.closed()).await;
                Ok(())
            }
            Some(Say::Probe { port }) => {
                let at = SocketAddr::new(conn.remote_address().ip().to_canonical(), port);
                let sent = self.fit(at) && self.may_probe(at.ip());
                if sent {
                    tokio::spawn(knock_from_elsewhere(at));
                }
                write_msg(&mut send, &Say::Probed { sent }).await?;
                let _ = send.finish();
                let _ = tokio::time::timeout(ANSWER_IN, conn.closed()).await;
                Ok(())
            }
            Some(Say::Host { cert }) => {
                let cert = tls::unhex(&cert).ok_or_else(|| Error::Protocol("a certificate not hex".into()))?;
                let mut n = [0u8; 32];
                ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut n).map_err(|_| Error::Key("no randomness".into()))?;
                let nonce = tls::hex(&n);
                write_msg(&mut send, &Say::Sign { nonce: nonce.clone() }).await?;
                let Some(Say::Signed { signature, at }) = within(read_msg::<Say>(&mut recv)).await? else { return Err(Error::Protocol("not signed".into())) };
                if !signed(&cert, &nonce, &signature) || !self.fit(at) {
                    return Err(Error::Protocol("a host's certificate or address is no good".into()));
                }
                self.keep(tls::fingerprint(&cert), at, conn.remote_address().ip(), send, recv, &conn).await
            }
            _ => Err(Error::Protocol("neither a host, a game nor a check".into())),
        }
    }

    async fn keep(&self, fingerprint: String, at: SocketAddr, from: IpAddr, mut send: quinn::SendStream, recv: quinn::RecvStream, conn: &quinn::Connection) -> Result<(), Error> {
        let (tell, mut visits) = mpsc::channel(64);
        let from = one_address(from);
        // The table is held only in this block: a guard of it is not `Send`,
        // so it has to be gone before anything is awaited below.
        let sign_in = match {
            let mut k = self.known();
            match room(&k.0, &fingerprint, from) {
                Ok(()) => {
                    k.1 += 1;
                    let n = k.1;
                    k.0.insert(fingerprint.clone(), Known { at, tell, sign_in: n, visits: (MOST_VISITS, Instant::now()), address: from });
                    Ok(n)
                }
                Err(e) => Err(e),
            }
        } {
            Ok(n) => n,
            Err(e) => {
                // Said before the stream is finished: a host that is turned
                // away then knows it was refused, and why, instead of hearing
                // nothing and taking it for an introducer that doesn't answer.
                let why = match &e {
                    Error::Refused(why) => why.clone(),
                    other => other.to_string(),
                };
                let _ = write_msg(&mut send, &Say::Refused { why }).await;
                let _ = send.finish();
                // The host closes once it has read it: a reply written just
                // before the connection is dropped goes with it (as in the
                // Want and Probe branches above).
                let _ = tokio::time::timeout(ANSWER_IN, conn.closed()).await;
                return Err(e);
            }
        };
        let mut said = reader::<Say>(recv);
        let done = async {
            write_msg(&mut send, &Say::Hosting).await?;
            loop {
                tokio::select! {
                    v = visits.recv() => match v {
                        Some(v) => write_msg(&mut send, &v).await?,
                        None => return Ok(()), // signed in again
                    },
                    msg = said.recv() => match msg {
                        Some(Ok(Some(Say::Moved { at }))) if self.fit(at) => {
                            if let Some(h) = self.known().0.get_mut(&fingerprint).filter(|h| h.sign_in == sign_in) {
                                h.at = at;
                            }
                        }
                        Some(Ok(Some(_))) => {}
                        _ => return Ok(()),
                    },
                }
            }
        }
        .await;
        let mut k = self.known();
        if k.0.get(&fingerprint).is_some_and(|h| h.sign_in == sign_in) {
            k.0.remove(&fingerprint);
        }
        done
    }

    /// A game at `at` wants `server`: the host is told, and the game.
    fn visit(&self, server: &str, at: SocketAddr) -> Say {
        let mut k = self.known();
        let found = match k.0.get_mut(&server.to_ascii_lowercase()) {
            Some(h) => Some((server.to_ascii_lowercase(), h)),
            None => k.0.iter_mut().find(|(f, _)| means(server, f)).map(|(f, h)| (f.clone(), h)),
        };
        let Some((fingerprint, h)) = found else { return Say::Unknown };
        let (left, last) = h.visits;
        let left = (left + last.elapsed().as_secs_f32() * VISITS_A_SECOND).min(MOST_VISITS);
        if left < 1.0 || h.tell.try_send(Say::Visit { at }).is_err() {
            h.visits = (left, Instant::now());
            return Say::Unknown;
        }
        h.visits = (left - 1.0, Instant::now());
        Say::Found { fingerprint, at: h.at }
    }
}

#[cfg(test)]
#[path = "meet_tests.rs"]
mod tests;

fn with_outside<T>(outside: &[SocketAddr], introducer: Result<T, Error>) -> Result<(SocketAddr, T), Error> {
    let introducer = match introducer {
        Err(e @ Error::SocketSetup(_)) => return Err(e),
        result => result,
    };
    let mine = *outside.first().ok_or_else(|| Error::Io("our own internet address could not be learnt".into()))?;
    Ok((mine, introducer?))
}

#[test]
fn code_only_keeps_local_socket_error_when_stun_is_down() {
    let result = with_outside::<()>(&[], Err(crate::socket::refused(std::io::Error::from_raw_os_error(10022))));
    assert!(matches!(result, Err(Error::SocketSetup(_))));
    assert!(matches!(with_outside::<()>(&[], Err(Error::Io("timeout".into()))), Err(Error::Io(e)) if e == "our own internet address could not be learnt"));
}
