//! The reliable messages waiting for one player's stream. Bounded: a game that stops reading
//! its stream must not grow the server's memory without end. A reliable message is never
//! dropped alone: past the bound the connection is closed (and said why in the log), and the
//! game joins again and is sent everything afresh.
use super::{ServerMsg, projected};
use bytes::Bytes;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use tokio::sync::mpsc;

/// Most messages waiting for one player. A join is the most a normal game is sent at once:
/// the objects past the welcome's 1 MiB (about 200 B each; 64 players' objects and shared
/// people are some 13,000), the area resources past its catalogue, the others' looks.
/// Afterwards a player is sent some 50 to 100 a second (most of them pings).
pub const MAX_WAITING: usize = 65_536;
/// Most bytes (as sent) waiting for one player. A game asks for at most 28 resources at once,
/// each sent on this stream up to 768 KiB: 21 MiB, on a slow line all waiting together.
pub const MAX_WAITING_BYTES: usize = 64 << 20;
/// The code a connection whose messages piled up past either bound is closed with, and its words.
pub const BEHIND: u32 = 5;
pub const BEHIND_WORDS: &str = "your game fell too far behind in reading the server's messages";

/// A message as it waits: whole, made into JSON by the writer (for this player's looks, or a
/// resource's files: too large to make while the server is held), or already made.
pub(crate) enum Queued {
    Msg(ServerMsg),
    Body(Bytes),
}

impl Queued {
    /// Whether this is the files of resource `name`.
    pub(crate) fn is_bundle(&self, name: &str) -> bool {
        matches!(self, Queued::Msg(ServerMsg::Bundle { bundle }) if bundle.name == name)
    }
}

/// What waits, counted; set once past a bound, with the count then.
#[derive(Default)]
struct Backlog {
    messages: AtomicUsize,
    bytes: AtomicUsize,
    over: OnceLock<(usize, usize)>,
}

impl Backlog {
    fn free(&self, size: usize) {
        self.messages.fetch_sub(1, Ordering::Relaxed);
        self.bytes.fetch_sub(size, Ordering::Relaxed);
    }
}

/// The sending end, kept by the player's [`super::Peer`]: `send` as an unbounded channel's.
#[derive(Clone)]
pub(crate) struct Sender {
    tx: mpsc::UnboundedSender<(Queued, usize)>,
    backlog: Arc<Backlog>,
    conn: Option<quinn::Connection>,
}

/// The writer's end.
pub(crate) struct Receiver {
    rx: mpsc::UnboundedReceiver<(Queued, usize)>,
    backlog: Arc<Backlog>,
}

/// Whether a connection's messages piled up, for its session to say why it ended.
pub(crate) struct Watch(Arc<Backlog>);

/// A queue for `conn`, closed past the bounds (never, without one: for tests).
pub(crate) fn channel(conn: Option<quinn::Connection>) -> (Sender, Receiver) {
    let (tx, rx) = mpsc::unbounded_channel();
    let backlog = Arc::new(Backlog::default());
    (
        Sender {
            tx,
            backlog: backlog.clone(),
            conn,
        },
        Receiver { rx, backlog },
    )
}

/// The bytes `msg` takes as sent, its length in front counted. A bundle's files are almost all
/// of it, and going over them for that is not worth it.
fn weight(msg: &ServerMsg) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0 += b.len();
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let body = match msg {
        ServerMsg::Bundle { bundle } => bundle.size(),
        _ => {
            let mut n = Count(0);
            let _ = serde_json::to_writer(&mut n, msg);
            n.0
        }
    };
    4 + body
}

impl Sender {
    /// Queues `msg`; as a channel's, an error when the writer is gone, and also once the
    /// messages piled up past the bounds. Made into JSON here, once, which also counts its
    /// bytes, unless the writer has to make it ([`Queued::Msg`]). One too large is refused
    /// (and said so) and goes nowhere, as the writer did with it.
    pub(crate) fn send(&self, msg: ServerMsg) -> Result<(), mpsc::error::SendError<ServerMsg>> {
        if self.tx.is_closed() {
            return Err(mpsc::error::SendError(msg));
        }
        if !projected(&msg) && !matches!(msg, ServerMsg::Bundle { .. }) {
            let Ok(body) = crate::proto::checked_body(&msg, crate::proto::MAX_MESSAGE) else {
                return Ok(());
            };
            return if self.send_body(body.into()) {
                Ok(())
            } else {
                Err(mpsc::error::SendError(msg))
            };
        }
        let size = weight(&msg);
        if !self.room(size) {
            return Err(mpsc::error::SendError(msg));
        }
        self.tx.send((Queued::Msg(msg), size)).map_err(|e| {
            self.backlog.free(size);
            match e.0.0 {
                Queued::Msg(msg) => mpsc::error::SendError(msg),
                Queued::Body(_) => unreachable!(),
            }
        })
    }

    /// Queues a message already made ([`Once`]). Whether it was.
    pub(crate) fn send_body(&self, body: Bytes) -> bool {
        let size = 4 + body.len();
        if !self.room(size) {
            return false;
        }
        let sent = self.tx.send((Queued::Body(body), size)).is_ok();
        if !sent {
            self.backlog.free(size);
        }
        sent
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }

    pub(crate) fn watch(&self) -> Watch {
        Watch(self.backlog.clone())
    }

    /// Counts `size` more in, if it fits; else closes the connection, the first time.
    fn room(&self, size: usize) -> bool {
        let b = &self.backlog;
        if b.over.get().is_some() {
            return false;
        }
        let messages = b.messages.fetch_add(1, Ordering::Relaxed) + 1;
        let bytes = b.bytes.fetch_add(size, Ordering::Relaxed) + size;
        if messages <= MAX_WAITING && bytes <= MAX_WAITING_BYTES {
            return true;
        }
        b.free(size);
        if b.over.set((messages, bytes)).is_ok()
            && let Some(conn) = &self.conn
        {
            conn.close(BEHIND.into(), BEHIND_WORDS.as_bytes());
        }
        false
    }
}

impl Receiver {
    pub(crate) async fn recv(&mut self) -> Option<Queued> {
        let (item, size) = self.rx.recv().await?;
        self.backlog.free(size);
        Some(item)
    }

    /// The next message, as the writer would send it to a player without look bits.
    #[cfg(test)]
    pub(crate) fn try_recv(&mut self) -> Result<ServerMsg, mpsc::error::TryRecvError> {
        let (item, size) = self.rx.try_recv()?;
        self.backlog.free(size);
        Ok(match item {
            Queued::Msg(msg) => msg,
            Queued::Body(body) => serde_json::from_slice(&body).unwrap(),
        })
    }
}

impl Watch {
    /// Why the connection was closed, if its messages piled up.
    pub(crate) fn fell_behind(&self) -> Option<String> {
        self.0.over.get().map(|(messages, bytes)| {
            format!(
                "{BEHIND_WORDS} ({messages} messages, {} KiB waiting)",
                bytes / 1024
            )
        })
    }
}

/// One message for many players: made into JSON for the first, the same bytes for the rest.
/// Unless the players' looks bits make it each one's own ([`projected`]): that one goes whole
/// to each, as before.
pub(crate) struct Once<'a> {
    msg: &'a ServerMsg,
    body: Option<Option<Bytes>>,
}

impl<'a> Once<'a> {
    pub(crate) fn new(msg: &'a ServerMsg) -> Self {
        Once { msg, body: None }
    }

    pub(crate) fn send(&mut self, to: &Sender) {
        if projected(self.msg) {
            let _ = to.send(self.msg.clone());
            return;
        }
        // One too large is refused (and said so) once, and goes to nobody, as it went before.
        let body = self.body.get_or_insert_with(|| {
            crate::proto::checked_body(self.msg, crate::proto::MAX_MESSAGE)
                .ok()
                .map(Bytes::from)
        });
        if let Some(body) = body {
            to.send_body(body.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Server, ServerOptions, Target, hub, project_looks, start};
    use super::*;
    use crate::proto::{Bundle, MAX_MESSAGE, NetObject, VehicleLooks, checked_body};
    use crate::{Client, Event, Identity};
    use std::time::{Duration, Instant};

    fn event(text: &str) -> ServerMsg {
        ServerMsg::Event {
            name: "test".into(),
            args: vec![text.into()],
        }
    }

    /// A car with more looks than an older game takes: each player's own ([`projected`]).
    fn dressed(id: u32) -> ServerMsg {
        let car: NetObject = serde_json::from_str(
            r#"{"id":8,"owner":2,"kind":"vehicle","model":77,"pos":[1.5,2,3],"heading":90}"#,
        )
        .unwrap();
        let looks = VehicleLooks {
            version: 1,
            model: 77,
            parts: (1..200).map(|i| (i, i)).collect(),
            ..Default::default()
        };
        ServerMsg::Object {
            object: NetObject {
                id,
                looks: Some(looks),
                ..car
            },
        }
    }

    #[test]
    fn a_reader_that_stops_is_cut_off_and_its_backlog_stays_bounded() {
        let (tx, mut rx) = channel(None);
        let mut sent = 0;
        while tx.send(ServerMsg::Removed { object: sent }).is_ok() {
            sent += 1;
        }
        assert_eq!(sent as usize, MAX_WAITING);
        // Past the bound nothing more is taken, small or not, made or not.
        assert!(tx.send(ServerMsg::Left { id: 1 }).is_err());
        assert!(tx.send(dressed(1)).is_err());
        assert!(!tx.send_body(Bytes::from_static(b"{}")));
        assert!(
            tx.watch()
                .fell_behind()
                .unwrap()
                .contains(&format!("({} messages", MAX_WAITING + 1))
        );
        // What was taken stays, in order: the connection closes, nothing is dropped alone.
        for i in 0..sent {
            assert_eq!(rx.try_recv().unwrap(), ServerMsg::Removed { object: i });
        }
        assert!(rx.try_recv().is_err());
        assert!(
            tx.send(ServerMsg::Left { id: 1 }).is_err(),
            "once closed, it stays so"
        );

        // By bytes: messages of almost 1 MiB.
        let (tx, _rx) = channel(None);
        let big = event(&"x".repeat(MAX_MESSAGE - 64));
        let size = 4 + checked_body(&big, MAX_MESSAGE).unwrap().len();
        let mut sent = 0;
        while tx.send(big.clone()).is_ok() {
            sent += 1;
        }
        assert_eq!(sent, MAX_WAITING_BYTES / size);
        assert!(tx.backlog.bytes.load(Ordering::Relaxed) <= MAX_WAITING_BYTES);
        assert!(tx.watch().fell_behind().is_some());
    }

    #[test]
    fn a_reader_that_keeps_up_is_never_cut_off() {
        let (tx, mut rx) = channel(None);
        let files =
            std::collections::BTreeMap::from([("big.lua".to_owned(), "x".repeat(760 * 1024))]);
        let bundle = Bundle::new("big", vec!["big.lua".into()], files);
        // A large join at once (28 resources and the objects past the welcome), three times:
        // much more than the bounds in all.
        for round in 0..3 {
            for _ in 0..28 {
                assert!(
                    tx.send(ServerMsg::Bundle {
                        bundle: bundle.clone()
                    })
                    .is_ok(),
                    "round {round}"
                );
            }
            for i in 0..MAX_WAITING - 28 {
                assert!(
                    tx.send(ServerMsg::Removed { object: i as u32 }).is_ok(),
                    "round {round}"
                );
            }
            while rx.try_recv().is_ok() {}
        }
        assert!(tx.watch().fell_behind().is_none());
        assert_eq!(tx.backlog.messages.load(Ordering::Relaxed), 0);
        assert_eq!(tx.backlog.bytes.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_body_made_once_is_what_each_player_would_have_been_sent() {
        let car: NetObject = serde_json::from_str(
            r#"{"id":8,"owner":2,"kind":"vehicle","model":77,"pos":[1.5,2,3],"heading":90}"#,
        )
        .unwrap();
        let plain = [
            event("hello"),
            ServerMsg::Removed { object: 8 },
            ServerMsg::Melee {
                from: 3,
                target: Some(4),
            },
            ServerMsg::Carried {
                from: 3,
                weapons: vec![1, 2, 3],
            },
            ServerMsg::Object { object: car },
        ];
        let all = [
            0,
            u32::MAX,
            crate::world::offer().unwrap_or(0),
            crate::world::LARGE_LOOKS,
        ];
        for msg in &plain {
            assert!(!projected(msg));
            let (tx, mut rx) = channel(None);
            Once::new(msg).send(&tx);
            tx.send(msg.clone()).unwrap();
            for _ in 0..2 {
                let Queued::Body(body) = rx.rx.try_recv().unwrap().0 else {
                    panic!("made once")
                };
                // What the writer made for each player before, whatever their looks bits.
                for bits in all {
                    let mut each = msg.clone();
                    project_looks(&mut each, bits);
                    assert_eq!(checked_body(&each, MAX_MESSAGE).unwrap(), body, "{bits:x}");
                }
            }
        }
        // Looks are cut for an older game: that one stays each player's own.
        let msg = dressed(8);
        assert!(projected(&msg));
        let (tx, mut rx) = channel(None);
        Once::new(&msg).send(&tx);
        assert!(matches!(rx.rx.try_recv().unwrap().0, Queued::Msg(m) if m == msg));
    }

    #[test]
    fn made_and_whole_messages_keep_their_order() {
        let (a, mut ra) = channel(None);
        let (b, mut rb) = channel(None);
        let bundle = Bundle::new("chat", Vec::new(), Default::default());
        let msgs: Vec<ServerMsg> = (0..60)
            .map(|i| match i % 4 {
                0 => event(&i.to_string()),
                1 => dressed(i),
                2 => ServerMsg::Bundle {
                    bundle: bundle.clone(),
                },
                _ => ServerMsg::Removed { object: i },
            })
            .collect();
        for (i, msg) in msgs.iter().enumerate() {
            if i % 2 == 0 {
                let mut once = Once::new(msg);
                once.send(&a);
                once.send(&b);
            } else {
                a.send(msg.clone()).unwrap();
                b.send(msg.clone()).unwrap();
            }
        }
        for rx in [&mut ra, &mut rb] {
            for msg in &msgs {
                assert_eq!(&rx.try_recv().unwrap(), msg);
            }
            assert!(rx.try_recv().is_err());
        }
        // Each player's copy of a made one is the same bytes, not made again.
        let msg = event("shared");
        let mut once = Once::new(&msg);
        once.send(&a);
        once.send(&b);
        let (Queued::Body(x), Queued::Body(y)) =
            (ra.rx.try_recv().unwrap().0, rb.rx.try_recv().unwrap().0)
        else {
            panic!()
        };
        assert_eq!(x.as_ptr(), y.as_ptr());
    }

    #[test]
    fn a_message_too_large_goes_to_nobody() {
        let (tx, mut rx) = channel(None);
        let msg = event(&"x".repeat(MAX_MESSAGE));
        Once::new(&msg).send(&tx);
        assert!(tx.send(msg).is_ok(), "refused as the writer refused it");
        assert!(rx.try_recv().is_err());
        assert!(tx.watch().fell_behind().is_none());
    }

    /// A server on a runtime of one thread, which runs only while the test drives it: what is
    /// queued meanwhile waits as it would for a game that stopped reading. And a player in it.
    fn joined() -> (
        tokio::runtime::Runtime,
        Server,
        Client,
        u32,
        Arc<std::sync::Mutex<Vec<String>>>,
    ) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = lines.clone();
        let options = ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            max_players: 2,
            event_limit: None,
            ..Default::default()
        };
        let server = rt
            .block_on(start(options, move |l| log.lock().unwrap().push(l)))
            .unwrap();
        let c = Client::connect(
            &server.addr.to_string(),
            "alice",
            Identity::generate().unwrap(),
        )
        .unwrap();
        assert!(drive(&rt, || c.view().id.is_some()), "joined");
        // Until what the join queued has gone.
        assert!(drive(&rt, || hub(&server.hub).peers.values().all(|p| p
            .tx
            .backlog
            .messages
            .load(Ordering::Relaxed)
            == 0)));
        let id = c.view().id.unwrap();
        (rt, server, c, id, lines)
    }

    /// Runs the server until `done`, 30 s at most.
    fn drive(rt: &tokio::runtime::Runtime, mut done: impl FnMut() -> bool) -> bool {
        rt.block_on(async {
            let end = Instant::now() + Duration::from_secs(30);
            while !done() {
                if Instant::now() > end {
                    return false;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            true
        })
    }

    #[test]
    fn a_game_that_stops_reading_is_disconnected_and_told_why() {
        let (rt, server, c, id, lines) = joined();
        let handle = server.handle();
        // The server does not run meanwhile: nothing of this is read.
        for i in 0..=MAX_WAITING {
            handle.emit(Target::Player(id), "flood", vec![i.into()]);
        }
        let watch = hub(&server.hub).peers[&id].tx.watch();
        assert!(watch.fell_behind().is_some());
        assert!(
            drive(&rt, || c.view().status.starts_with("not connected")),
            "{}",
            c.view().status
        );
        assert!(
            c.view().status.contains(BEHIND_WORDS),
            "{}",
            c.view().status
        );
        assert!(
            drive(&rt, || lines.lock().unwrap().iter().any(
                |l| l.contains("alice out: your game fell too far behind")
            )),
            "{:?}",
            lines.lock().unwrap()
        );
        drop((c, server));
    }

    #[test]
    fn a_large_burst_to_a_game_that_reads_arrives_whole() {
        let (rt, server, c, id, _lines) = joined();
        let handle = server.handle();
        // As much as a large join: 21 MiB in 28 messages, and 20,000 small ones.
        let text = "x".repeat(768 * 1024);
        for i in 0..20_028u32 {
            let arg = if i % 715 == 0 {
                text.clone().into()
            } else {
                i.into()
            };
            handle.emit(Target::Player(id), "burst", vec![arg]);
        }
        let mut got = 0;
        assert!(
            drive(&rt, || {
                got += c
                    .events()
                    .iter()
                    .filter(|e| matches!(e, Event::Script { name, .. } if name == "burst"))
                    .count();
                got == 20_028
            }),
            "{got} came"
        );
        assert!(
            hub(&server.hub).peers[&id]
                .tx
                .watch()
                .fell_behind()
                .is_none()
        );
        assert!(c.view().id.is_some());
        drop((c, server));
    }
}
