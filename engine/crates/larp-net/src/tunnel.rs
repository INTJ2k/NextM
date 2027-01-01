//! UDP through a relay outside the game's network, for a game that runs
//! with none of its own (PengVIn runs the title in a network namespace with
//! only loopback). QUIC, TLS and everything sent stay here; the relay only
//! moves datagrams between a Unix socket and a real UDP socket.
//!
//! Each datagram on the Unix socket starts with whom it is for (going out)
//! or from (coming in): 16 bytes of address (IPv4 mapped into IPv6) and the
//! port, big-endian. [`Tunnel`] is the game's end, a QUIC socket; [`relay`]
//! is the other, run by a program outside (`link`). The relay's first
//! datagram is its own UDP socket's address, with nothing after it.
//!
//! The Unix socket is one end of a `SOCK_SEQPACKET` pair ([`crate::link::pair`]),
//! used through the datagram calls: it keeps each datagram whole as a
//! datagram pair does, and unlike one, each end sees the other close (a
//! read of 0 bytes). No datagram is ever empty, so 0 bytes is always that.

use std::io::{self, IoSliceMut};
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use quinn::udp::{RecvMeta, Transmit};
use quinn::{AsyncUdpSocket, UdpPoller};
use tokio::io::ReadBuf;
use tokio::net::{UdpSocket, UnixDatagram};

/// The address and port before each datagram.
pub const HEADER: usize = 18;
/// The largest datagram either side passes on.
const MOST: usize = 65_535;

/// `payload` for `to`, as it goes over the Unix socket.
pub fn frame(to: SocketAddr, payload: &[u8], out: &mut Vec<u8>) {
    let ip = match to.ip() {
        IpAddr::V4(v4) => v4.to_ipv6_mapped(),
        IpAddr::V6(v6) => v6,
    };
    out.clear();
    out.extend_from_slice(&ip.octets());
    out.extend_from_slice(&to.port().to_be_bytes());
    out.extend_from_slice(payload);
}

/// Whom a datagram from the Unix socket is for or from, and what it holds.
pub fn unframe(d: &[u8]) -> Option<(SocketAddr, &[u8])> {
    let ip = Ipv6Addr::from(<[u8; 16]>::try_from(d.get(..16)?).ok()?);
    let port = u16::from_be_bytes([*d.get(16)?, *d.get(17)?]);
    let ip = ip.to_ipv4_mapped().map_or(IpAddr::V6(ip), IpAddr::V4);
    Some((SocketAddr::new(ip, port), &d[HEADER..]))
}

/// The game's end: a QUIC socket whose datagrams go through a relay.
#[derive(Debug)]
pub struct Tunnel {
    socket: UnixDatagram,
    /// The same socket for sends beside QUIC: Tokio's would answer "would
    /// block" until its reactor has seen the socket writable.
    raw: std::os::unix::net::UnixDatagram,
    /// The relay's UDP socket's address.
    local: SocketAddr,
}

/// How long a relay may take to say where it is.
const HELLO_WITHIN: Duration = Duration::from_secs(5);

impl Tunnel {
    /// Over `socket`, connected to a relay, once the relay has said its
    /// address (within a Tokio runtime).
    pub fn new(socket: std::os::unix::net::UnixDatagram) -> io::Result<Arc<Tunnel>> {
        socket.set_read_timeout(Some(HELLO_WITHIN))?;
        let mut hello = [0u8; HEADER];
        let n = socket.recv(&mut hello)?;
        let Some((local, &[])) = unframe(&hello[..n]) else {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "the relay did not say its address"));
        };
        socket.set_read_timeout(None)?;
        socket.set_nonblocking(true)?;
        let raw = socket.try_clone()?;
        Ok(Arc::new(Tunnel { socket: UnixDatagram::from_std(socket)?, raw, local }))
    }

    /// Sends `payload` to `to` beside QUIC (STUN, knocks); lost is lost.
    pub fn send_to(&self, payload: &[u8], to: SocketAddr) {
        let mut out = Vec::with_capacity(HEADER + payload.len());
        frame(to, payload, &mut out);
        let _ = self.raw.send(&out);
    }
}

#[derive(Debug)]
struct Writable(Arc<Tunnel>);

impl UdpPoller for Writable {
    fn poll_writable(self: Pin<&mut Self>, cx: &mut Context) -> Poll<io::Result<()>> {
        self.0.socket.poll_send_ready(cx)
    }
}

impl AsyncUdpSocket for Tunnel {
    fn create_io_poller(self: Arc<Self>) -> Pin<Box<dyn UdpPoller>> {
        Box::pin(Writable(self))
    }

    fn try_send(&self, transmit: &Transmit) -> io::Result<()> {
        let mut out = Vec::with_capacity(HEADER + transmit.contents.len());
        frame(transmit.destination, transmit.contents, &mut out);
        self.socket.try_send(&out).map(|_| ())
    }

    fn poll_recv(&self, cx: &mut Context, bufs: &mut [IoSliceMut<'_>], meta: &mut [RecvMeta]) -> Poll<io::Result<usize>> {
        let (Some(buf), Some(m)) = (bufs.first_mut(), meta.first_mut()) else { return Poll::Ready(Ok(0)) };
        let mut whole = [0u8; HEADER + MOST];
        loop {
            let mut read = ReadBuf::new(&mut whole);
            std::task::ready!(self.socket.poll_recv(cx, &mut read))?;
            if read.filled().is_empty() {
                return Poll::Ready(Err(io::Error::new(io::ErrorKind::BrokenPipe, "the relay ended")));
            }
            // Anything not framed is not ours to pass on.
            let Some((from, payload)) = unframe(read.filled()) else { continue };
            let len = payload.len().min(buf.len());
            buf[..len].copy_from_slice(&payload[..len]);
            *m = RecvMeta { addr: from, len, stride: len, ecn: None, dst_ip: None };
            return Poll::Ready(Ok(1));
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.local)
    }

    fn may_fragment(&self) -> bool {
        false
    }
}

/// The relay's end: one real UDP socket for the game at the other end of
/// `unix` (connected to it), until either side closes. Its address first.
/// It ends when the game's end closes or can no longer be sent to, and the
/// UDP socket closes with it.
pub async fn relay(unix: UnixDatagram, udp: UdpSocket) -> io::Result<()> {
    let mut from_game = vec![0u8; HEADER + MOST];
    let mut from_net = vec![0u8; MOST];
    let mut framed = Vec::with_capacity(HEADER + MOST);
    frame(udp.local_addr()?, &[], &mut framed);
    unix.send(&framed).await?;
    loop {
        tokio::select! {
            got = unix.recv(&mut from_game) => {
                let n = got?;
                if n == 0 {
                    // The game's end closed.
                    return Ok(());
                }
                if let Some((to, payload)) = unframe(&from_game[..n]) {
                    // Lost is lost, as for any datagram.
                    let _ = udp.send_to(payload, to).await;
                }
            }
            got = udp.recv_from(&mut from_net) => {
                let (n, from) = got?;
                frame(from, &from_net[..n], &mut framed);
                // A full buffer waits; a failed send is the game's end gone.
                unix.send(&framed).await?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, SocketAddrV6};

    #[test]
    fn addresses_cross_the_frame_both_ways() {
        let v4 = SocketAddr::from((Ipv4Addr::new(203, 0, 113, 9), 30120));
        let v6 = SocketAddr::V6(SocketAddrV6::new("2001:db8::7".parse().unwrap(), 443, 0, 0));
        let cases: [(SocketAddr, &[u8]); 3] = [(v4, b"quic"), (v6, b""), (v4, &[0xC0; 1200])];
        let mut out = Vec::new();
        for (to, payload) in cases {
            frame(to, payload, &mut out);
            assert_eq!(out.len(), HEADER + payload.len(), "{to}");
            assert_eq!(unframe(&out), Some((to, payload)), "{to}");
        }
        // v4 goes as mapped, and its port big-endian.
        frame(v4, b"", &mut out);
        assert_eq!(out, [0u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 203, 0, 113, 9, 0x75, 0xA8]);
        assert_eq!(unframe(&out[..17]), None);
    }

    /// A datagram to a UDP echo on this PC goes out through the relay and
    /// comes back from the echo's address; the tunnel knows the relay's.
    #[test]
    fn a_datagram_goes_out_through_the_relay_and_its_answer_comes_back() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let echo = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let echo_at = echo.local_addr().unwrap();
            tokio::spawn(async move {
                let mut b = [0u8; 2048];
                while let Ok((n, from)) = echo.recv_from(&mut b).await {
                    let mut back = b"echo:".to_vec();
                    back.extend_from_slice(&b[..n]);
                    let _ = echo.send_to(&back, from).await;
                }
            });
            let (tunnel, relay_at, _relay) = started().await;
            assert_eq!(tunnel.local_addr().unwrap(), relay_at);

            let transmit = Transmit { destination: echo_at, ecn: None, contents: b"hello", segment_size: None, src_ip: None };
            // As quinn sends: after "would block", wait until writable.
            let mut writable = tunnel.clone().create_io_poller();
            while let Err(e) = tunnel.try_send(&transmit) {
                assert_eq!(e.kind(), io::ErrorKind::WouldBlock);
                std::future::poll_fn(|cx| writable.as_mut().poll_writable(cx)).await.unwrap();
            }
            assert_eq!(answer(&tunnel).await, (echo_at, b"echo:hello".to_vec()));
            // Beside QUIC, the same way.
            tunnel.send_to(b"knock", echo_at);
            assert_eq!(answer(&tunnel).await, (echo_at, b"echo:knock".to_vec()));
        });
    }

    /// The next datagram through `tunnel`: whom from, and what.
    async fn answer(tunnel: &Tunnel) -> (SocketAddr, Vec<u8>) {
        let mut buf = [0u8; 64];
        let mut meta = [RecvMeta::default()];
        let got = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            std::future::poll_fn(|cx| tunnel.poll_recv(cx, &mut [IoSliceMut::new(&mut buf)], &mut meta)),
        )
        .await
        .expect("an answer within 5 s")
        .unwrap();
        assert_eq!(got, 1);
        (meta[0].addr, buf[..meta[0].len].to_vec())
    }

    /// The two ends of a request's channel, as the link makes them.
    fn channel() -> (std::os::unix::net::UnixDatagram, std::os::unix::net::UnixDatagram) {
        let (game, outside) = crate::link::pair().unwrap();
        (game.into(), outside.into())
    }

    /// A relay on loopback and the tunnel to it (within a Tokio runtime):
    /// the tunnel, the relay's UDP address, the relay's task.
    async fn started() -> (Arc<Tunnel>, SocketAddr, tokio::task::JoinHandle<io::Result<()>>) {
        let (game, outside) = channel();
        outside.set_nonblocking(true).unwrap();
        let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let relay_at = udp.local_addr().unwrap();
        let task = tokio::spawn(relay(UnixDatagram::from_std(outside).unwrap(), udp));
        let tunnel = tokio::task::spawn_blocking(move || Tunnel::new(game)).await.unwrap().unwrap();
        (tunnel, relay_at, task)
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap()
    }

    /// Server-list refreshes open a tunnel per server: each relay must end
    /// when its tunnel goes, and give its UDP socket back.
    #[test]
    fn a_relay_ends_when_the_game_lets_go_and_its_socket_is_freed() {
        runtime().block_on(async {
            let (tunnel, relay_at, task) = started().await;
            drop(tunnel);
            let ended = tokio::time::timeout(Duration::from_secs(5), task).await.expect("the relay ends within 5 s");
            assert!(ended.unwrap().is_ok());
            assert!(std::net::UdpSocket::bind(relay_at).is_ok(), "{relay_at} is free again");
        });
    }

    /// A datagram from the network for a game that can no longer take it
    /// ends the relay.
    #[test]
    fn a_relay_ends_when_the_game_cannot_be_sent_to() {
        runtime().block_on(async {
            let (game, outside) = channel();
            outside.set_nonblocking(true).unwrap();
            let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let relay_at = udp.local_addr().unwrap();
            let task = tokio::spawn(relay(UnixDatagram::from_std(outside).unwrap(), udp));
            let mut hello = [0u8; HEADER];
            game.recv(&mut hello).unwrap();
            // The game still holds its end, but takes nothing more.
            game.shutdown(std::net::Shutdown::Read).unwrap();
            std::net::UdpSocket::bind("127.0.0.1:0").unwrap().send_to(b"late", relay_at).unwrap();
            let ended = tokio::time::timeout(Duration::from_secs(5), task).await.expect("the relay ends within 5 s");
            assert!(ended.unwrap().is_err());
            assert!(std::net::UdpSocket::bind(relay_at).is_ok(), "{relay_at} is free again");
            drop(game);
        });
    }

    /// QUIC hears that the relay is gone, as an error, and is not left
    /// reading nothing forever.
    #[test]
    fn a_tunnel_whose_relay_ended_says_so() {
        let (game, outside) = channel();
        let mut hello = Vec::new();
        frame(SocketAddr::from(([127, 0, 0, 1], 9)), &[], &mut hello);
        outside.send(&hello).unwrap();
        let (said, heard) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            runtime().block_on(async {
                let tunnel = Tunnel::new(game).unwrap();
                drop(outside);
                let mut buf = [0u8; 64];
                let mut meta = [RecvMeta::default()];
                let got = std::future::poll_fn(|cx| tunnel.poll_recv(cx, &mut [IoSliceMut::new(&mut buf)], &mut meta)).await;
                let _ = said.send(got.map_err(|e| e.kind()));
            });
        });
        let got = heard.recv_timeout(Duration::from_secs(5)).expect("an answer within 5 s");
        assert_eq!(got, Err(io::ErrorKind::BrokenPipe));
    }

    #[test]
    fn a_relay_that_does_not_say_its_address_is_refused() {
        let (game, outside) = channel();
        outside.send(b"not a frame").unwrap();
        assert_eq!(Tunnel::new(game).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}
