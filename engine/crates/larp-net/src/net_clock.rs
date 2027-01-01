//! One clock for the server and every game on it: the server's own, in
//! milliseconds since it started. Scripts read it as `net.time()` and as
//! FiveM's `GetNetworkTime`, so a countdown or a cooldown ends at the same
//! moment for everyone.
//!
//! A game asks for it in the echo it sends the server every second (the
//! [`ASK`] bit of the nonce). A server that knows it answers that echo with
//! [`TAG`]: the echo's own fields and the server's clock as it answered. Each
//! answer is one sample of how far the server's clock is from ours, true to
//! within half its round trip; [`NetClock`] keeps the last few and follows
//! the one with the shortest round trip. An older server echoes the bytes as
//! they are, and an older game never asks: then there is no shared clock and
//! scripts keep the game's own.
//!
//! The capability word in [`crate::world`] has no bit left, so the offer
//! rides in the request itself and the answer has a datagram tag of its own,
//! which an older game would drop.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Instant;

#[cfg(test)]
use crate::proto::Datagram;

/// The bit of an echo's nonce that asks for the server's clock.
pub const ASK: u64 = 1 << 63;
/// The server's answer: tag, the echo's nonce and sent time, then the
/// server's clock in microseconds, each 8 bytes.
pub const TAG: u8 = 0x8f;
const LEN: usize = 25;

/// How many of the latest answers the best is taken from: at one a second,
/// the last 8 s, so a route that got slower is followed after that.
const KEPT: usize = 8;
/// A round trip longer than this says nothing useful about the clock.
const LONGEST_US: u64 = 2_000_000;
/// A correction up to this is taken half at a time; a larger one at once.
const STEP_US: i64 = 250_000;

static ORIGIN: LazyLock<Instant> = LazyLock::new(Instant::now);

/// The server's clock, in microseconds since this server process first read it.
pub fn server_micros() -> u64 {
    u64::try_from(ORIGIN.elapsed().as_micros()).unwrap_or(u64::MAX)
}

/// The server's clock in milliseconds: what its scripts read.
pub fn server_ms() -> u64 {
    server_micros() / 1000
}

/// Whether a datagram is an echo that asks for the server's clock.
#[cfg(test)]
fn asks(b: &[u8]) -> bool {
    matches!(Datagram::decode(b), Some(Datagram::Echo { nonce, .. }) if nonce & ASK != 0)
}

#[cfg(test)]
pub(crate) fn answer(echo: &[u8], server_us: u64) -> Option<Vec<u8>> {
    let Datagram::Echo { nonce, sent_micros } = Datagram::decode(echo)? else { return None };
    answer_echo(nonce, sent_micros, server_us)
}

/// Only called from the decoded echo arm. Movement is never parsed a second time.
pub(crate) fn answer_echo(nonce: u64, sent_micros: u64, server_us: u64) -> Option<Vec<u8>> {
    if nonce & ASK == 0 {
        return None;
    }
    let mut b = Vec::with_capacity(LEN);
    b.push(TAG);
    b.extend_from_slice(&nonce.to_le_bytes());
    b.extend_from_slice(&sent_micros.to_le_bytes());
    b.extend_from_slice(&server_us.to_le_bytes());
    Some(b)
}

/// An answer read back: the echo's sent time and the server's clock.
pub fn decode(b: &[u8]) -> Option<(u64, u64)> {
    if b.len() != LEN || b[0] != TAG {
        return None;
    }
    let at = |i: usize| {
        b.get(i..i + 8)
            .and_then(|s| s.try_into().ok())
            .map(u64::from_le_bytes)
    };
    Some((at(9)?, at(17)?))
}

/// A game's estimate of the server's clock. Clones share what was last read,
/// so no copy of it ever shows an earlier time than another did.
#[derive(Clone, Debug, Default)]
pub struct NetClock {
    /// The zero of the sent and arrival times given to [`NetClock::heard`].
    origin: Option<Instant>,
    /// The latest answers: round trip and offset (server minus ours), in µs.
    kept: VecDeque<(u64, i64)>,
    /// The offset in use, in µs.
    offset: Option<i64>,
    /// The latest time read, in ms.
    shown: Arc<AtomicU64>,
}

impl NetClock {
    /// An answer: our echo left at `sent_us` and came back at `got_us`, both
    /// counted from `origin`, and the server read `server_us` in between.
    pub fn heard(&mut self, origin: Instant, sent_us: u64, got_us: u64, server_us: u64) {
        if self.origin.is_some_and(|o| o != origin) {
            self.kept.clear();
            self.offset = None;
        }
        self.origin = Some(origin);
        let Some(rtt) = got_us.checked_sub(sent_us).filter(|r| *r <= LONGEST_US) else {
            return;
        };
        // Taken as answered halfway through the round trip.
        let mid = i128::from(sent_us) + i128::from(rtt / 2);
        let offset =
            (i128::from(server_us) - mid).clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
        if self.kept.len() == KEPT {
            self.kept.pop_front();
        }
        self.kept.push_back((rtt, offset));
        // The answer with the shortest round trip waited least on the way.
        let Some(&(_, best)) = self.kept.iter().min_by_key(|(rtt, _)| *rtt) else {
            return;
        };
        self.offset = Some(match self.offset {
            Some(now) if best.saturating_sub(now).abs() <= STEP_US => now + (best - now) / 2,
            _ => best,
        });
    }

    /// Whether an answer came: the time is the server's.
    pub fn synced(&self) -> bool {
        self.offset.is_some()
    }

    /// The server's clock now, in ms, or nothing before the first answer.
    pub fn now_ms(&self) -> Option<u64> {
        self.at_ms(Instant::now())
    }

    /// The server's clock at `at`, in ms. Never earlier than a time read
    /// before: after a correction back it stands still until it is due.
    pub fn at_ms(&self, at: Instant) -> Option<u64> {
        let local = i64::try_from(at.saturating_duration_since(self.origin?).as_micros())
            .unwrap_or(i64::MAX);
        let ms = (local.saturating_add(self.offset?).max(0) / 1000) as u64;
        Some(ms.max(self.shown.fetch_max(ms, Ordering::Relaxed)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A game whose clock started `ahead_us` after the server's, and a line
    /// that takes `up` and `down` µs each way: the answer to an echo sent at
    /// `sent` (the game's µs).
    fn exchange(c: &mut NetClock, origin: Instant, ahead_us: u64, sent: u64, up: u64, down: u64) {
        let server = sent + ahead_us + up;
        c.heard(origin, sent, sent + up + down, server);
    }

    fn at(origin: Instant, us: u64) -> Instant {
        origin + Duration::from_micros(us)
    }

    #[test]
    fn only_an_echo_that_asks_is_answered_and_it_reads_back() {
        let plain = Datagram::Echo {
            nonce: 0,
            sent_micros: 77,
        }
        .encode();
        assert!(!asks(&plain));
        assert_eq!(
            answer(&plain, 5),
            None,
            "an older game's echo goes back as it came"
        );
        let asked = Datagram::Echo {
            nonce: ASK,
            sent_micros: 77,
        }
        .encode();
        let a = answer(&asked, 123_456).unwrap();
        assert_eq!((a.len(), a[0]), (LEN, TAG));
        assert_eq!(decode(&a), Some((77, 123_456)));
        assert_eq!(decode(&a[..LEN - 1]), None);
        assert_eq!(decode(&asked), None);
        // Not an echo: no answer.
        assert_eq!(answer(&[TAG; LEN], 1), None);
        // An older game reads no datagram of this tag.
        assert_eq!(Datagram::decode(&a), None);
        // An older server echoes an asking echo as it is: the game reads it as an echo.
        assert_eq!(
            Datagram::decode(&asked),
            Some(Datagram::Echo {
                nonce: ASK,
                sent_micros: 77
            })
        );
    }

    #[test]
    fn nothing_before_the_first_answer_and_the_first_is_within_half_its_trip() {
        let origin = Instant::now();
        let mut c = NetClock::default();
        assert_eq!(c.now_ms(), None);
        assert!(!c.synced());
        // The server's clock is 40 s ahead; 30 ms up, 10 ms down.
        exchange(&mut c, origin, 40_000_000, 1_000_000, 30_000, 10_000);
        assert!(c.synced());
        let true_ms = (1_040_000 + 40_000_000) / 1000;
        let got = c.at_ms(at(origin, 1_040_000)).unwrap();
        assert!(got.abs_diff(true_ms) <= 20, "{got} vs {true_ms}");
    }

    #[test]
    fn it_converges_on_the_shortest_trip_through_jitter() {
        let origin = Instant::now();
        let mut c = NetClock::default();
        let ahead = 3_600_000_000;
        // 60 ms each way plus up to 40 ms of jitter on either leg, a sample a second.
        let mut seed = 0x2545_f491_u64;
        let mut draw = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % 40_000
        };
        let mut worst_late = 0;
        for i in 0..40u64 {
            let sent = 1_000_000 * (i + 1);
            exchange(
                &mut c,
                origin,
                ahead,
                sent,
                60_000 + draw(),
                60_000 + draw(),
            );
            let now = sent + 500_000;
            let error = c.at_ms(at(origin, now)).unwrap() as i64 - ((now + ahead) / 1000) as i64;
            if i >= 10 {
                worst_late = worst_late.max(error.abs());
            }
        }
        // Each answer alone is off by up to 20 ms; the best of the last few less.
        assert!(worst_late <= 12, "off by {worst_late} ms after converging");
    }

    #[test]
    fn it_never_runs_backwards() {
        let origin = Instant::now();
        let mut c = NetClock::default();
        // A first answer that waited 400 ms on the way there: the clock starts 200 ms ahead.
        exchange(&mut c, origin, 10_000_000, 0, 400_000, 0);
        assert!(c.at_ms(at(origin, 400_000)).unwrap() >= 10_000 + 400 + 150);
        let mut last = 0;
        for step in 1..=200u64 {
            let now = step * 50_000;
            if step % 20 == 0 {
                // Then quick answers, each saying it is earlier than shown.
                exchange(&mut c, origin, 10_000_000, now - 2_000, 1_000, 1_000);
            }
            let ms = c.at_ms(at(origin, now)).unwrap();
            assert!(ms >= last, "went back from {last} to {ms}");
            last = ms;
        }
        // And it came right: within a few ms of the server.
        let true_ms = (200 * 50_000 + 10_000_000) / 1000;
        assert!(last.abs_diff(true_ms) <= 5, "{last} vs {true_ms}");
        // A copy shows no earlier time than the original did.
        let copy = c.clone();
        assert!(copy.at_ms(at(origin, 200 * 50_000)).unwrap() >= last);
    }

    #[test]
    fn a_trip_too_long_or_backwards_is_no_sample() {
        let origin = Instant::now();
        let mut c = NetClock::default();
        c.heard(origin, 10, 5, 99);
        c.heard(origin, 0, LONGEST_US + 1, 99);
        assert!(!c.synced());
        // A server's clock far off the scale clamps, and does not panic.
        c.heard(origin, 0, 1000, u64::MAX);
        assert!(c.at_ms(at(origin, 2000)).is_some());
    }

    /// A server from before the shared clock echoes every echo as it came:
    /// a game of today still has its round trip, and no shared clock.
    #[test]
    fn an_older_server_echoes_the_ask_and_the_game_keeps_its_own_clock() {
        use crate::proto::{ClientMsg, ServerMsg, World, read_msg, write_msg};
        use crate::{Client, Identity, tls};
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let (config, _, _) = tls::server_config(None, false).unwrap();
        let endpoint = rt
            .block_on(async { quinn::Endpoint::server(config, "127.0.0.1:0".parse().unwrap()) })
            .unwrap();
        let at = endpoint.local_addr().unwrap();
        let asked = Arc::new(AtomicU64::new(0));
        let seen = asked.clone();
        rt.spawn(async move {
            let conn = endpoint.accept().await.unwrap().await.unwrap();
            let (mut send, mut recv) = conn.accept_bi().await.unwrap();
            assert!(matches!(
                read_msg::<ClientMsg>(&mut recv).await,
                Ok(Some(ClientMsg::Hello { .. }))
            ));
            let nonce = crate::tls::hex(&[7; 32]);
            write_msg(
                &mut send,
                &ServerMsg::Challenge {
                    nonce,
                    fluxer_required: None,
                    catalogue: None,
                },
            )
            .await
            .unwrap();
            assert!(matches!(
                read_msg::<ClientMsg>(&mut recv).await,
                Ok(Some(ClientMsg::Proof { .. }))
            ));
            let welcome = ServerMsg::Welcome {
                console: None,
                id: 2,
                players: Vec::new(),
                world: World::default(),
                objects: Vec::new(),
                resources: Vec::new(),
                street_session: None,
                vehicle_looks: None,
                things: None,
                mod_v1: None,
                same_build: None,
                discord: None,
            };
            write_msg(&mut send, &welcome).await.unwrap();
            // As an older server's echo: the bytes back as they are.
            while let Ok(bytes) = conn.read_datagram().await {
                if asks(&bytes) {
                    seen.fetch_add(1, Ordering::Relaxed);
                }
                if matches!(Datagram::decode(&bytes), Some(Datagram::Echo { .. })) {
                    let _ = conn.send_datagram(bytes);
                }
            }
        });
        let client =
            Client::connect(&at.to_string(), "new", Identity::generate().unwrap()).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while client.view().server_rtt.is_none() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        let view = client.view();
        assert!(view.server_rtt.is_some(), "{}", view.status);
        assert!(asked.load(Ordering::Relaxed) > 0, "the game asked");
        assert!(!view.net_clock.synced());
        assert_eq!(client.network_time_ms(), None);
        client.close();
    }

    /// A server of today and two games: each game's clock is the server's,
    /// within a few ms.
    #[test]
    fn two_games_read_the_servers_clock() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let options = crate::server::ServerOptions {
            bind: ([127, 0, 0, 1], 0).into(),
            ..Default::default()
        };
        let server = rt.block_on(crate::server::start(options, |_| {})).unwrap();
        let addr = server.addr.to_string();
        let games: Vec<crate::Client> = ["a", "b"]
            .iter()
            .map(|n| {
                crate::Client::connect(&addr, n, crate::Identity::generate().unwrap()).unwrap()
            })
            .collect();
        let until = Instant::now() + Duration::from_secs(10);
        while games.iter().any(|g| g.network_time_ms().is_none()) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        for g in &games {
            let (before, ours, after) = (
                server_ms(),
                g.network_time_ms().expect("synced"),
                server_ms(),
            );
            assert!(
                ours + 20 >= before && ours <= after + 20,
                "{before} {ours} {after}"
            );
        }
        for g in games {
            g.close();
        }
    }
}
