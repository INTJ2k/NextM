//! Local release comparison. Run with --ignored --nocapture --test-threads=1.
//! Use the identical test on both revisions. One observer has an impaired link.
//! QA_TRACE=1 shows timing and disconnect causes. QA_TAKEOVER=1 adds a
//! reconnect during motion (QA_SECONDS >= 32). QA_CHECK_TAIL requires fewer
//! than 1% of player samples over 300 ms. Set QA_MAX_LATE_MS to reject
//! runs where the generator fell behind and replayed frames in a burst.
#[allow(dead_code)]
mod support {
    pub mod relay;
}
use larp_net::{Client, Identity, ObjectKind, PlayerState, flags, server};
use std::{
    thread,
    time::{Duration, Instant},
};
use support::relay::{Profile, Relay};
#[path = "support/population.rs"]
mod population;
fn until(why: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(16), "{why}");
        thread::sleep(Duration::from_millis(15));
    }
}
#[test]
#[ignore = "local release load test"]
fn crowd_join_drive_and_reconnect() {
    let n: usize = std::env::var("QA_PLAYERS")
        .unwrap_or("30".into())
        .parse()
        .unwrap();
    assert!(matches!(n, 30 | 60 | 100 | 150 | 200 | 500));
    // A full server and a single packed intersection exercise different paths.
    let spread = std::env::var_os("QA_DISTRICTS").is_some();
    if spread { assert_eq!(n, 500); }
    let local = if spread { 24 } else { n - 1 };
    let offset = |i: usize| if spread { ((i + 1) / 25) as f32 * 700. } else { 0. };
    let mut near_ages = Vec::new();
    let extended = std::env::var_os("QA_EXTENDED").is_some();
    let check_tail = std::env::var_os("QA_CHECK_TAIL").is_some();
    let seconds: u32 = std::env::var("QA_SECONDS")
        .unwrap_or("7".into())
        .parse()
        .unwrap();
    assert!((7..=600).contains(&seconds));
    let late_limit = std::env::var("QA_MAX_LATE_MS")
        .ok()
        .map(|s| s.parse::<u32>().expect("QA_MAX_LATE_MS must be a number"));
    let last = 1 + seconds * 20;
    let fast = |i: usize| extended && (2..12).contains(&i);
    let seed = std::env::var("QA_SEED")
        .unwrap_or("509".into())
        .parse()
        .unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let trace = std::env::var_os("QA_TRACE").is_some();
    let server = rt
        .block_on(server::start(
            server::ServerOptions {
                bind: (std::net::Ipv4Addr::LOCALHOST, 0).into(),
                max_players: n + 2,
                ..Default::default()
            },
            move |line| {
                if trace && line == "most crowded connections are delayed: pacing routine movement"
                {
                    println!("PRESSURE severe");
                }
                if trace
                    && !line.contains("old connection out: ")
                    && let Some((_, reason)) = line.split_once("out: ")
                    && reason != "away for a moment"
                    && reason != "said bye"
                {
                    let cause = if reason.contains("timed out") {
                        "timeout"
                    } else if reason.contains("closed") {
                        "closed"
                    } else {
                        "other"
                    };
                    println!("DEPART cause={cause}");
                }
            },
        ))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let id = || Identity::load_or_create(&dir.path().join("observer")).unwrap();
    let connect = |seed| {
        let link = Relay::new(server.addr, seed, Profile::WAN);
        let client = Client::connect(&link.addr.to_string(), "observer", id()).unwrap();
        until("observer admission", || client.joined());
        (link, client)
    };
    let (link, observer) = connect(seed);
    let key = |i| Identity::load_or_create(&dir.path().join(format!("actor{i}"))).unwrap();
    let mut actors: Vec<_> = (1..n)
        .map(|i| {
            if i % 10 == 0 {
                thread::sleep(Duration::from_millis(150));
            }
            Client::connect(
                &server.addr.to_string(),
                &format!("actor{i}"),
                if extended && i <= 12 {
                    key(i)
                } else {
                    Identity::generate().unwrap()
                },
            )
            .unwrap()
        })
        .collect();
    until("all joined", || {
        actors.iter().all(Client::joined) && observer.view().players.len() == n - 1
    });
    let ids: Vec<_> = actors.iter().map(|c| c.view().id.unwrap()).collect();
    let pos = [1., 0., 1.];
    for (i, c) in actors.iter().enumerate() {
        c.send_state(PlayerState {
            seq: 1,
            pos: [pos[0] + offset(i), pos[1], pos[2]],
            ..Default::default()
        });
    }
    observer.send_state(PlayerState {
        seq: 1,
        pos,
        ..Default::default()
    });
    actors[0].spawn_object(ObjectKind::Vehicle, 99, pos, 0.);
    until("spawn", || {
        observer.view().objects.values().any(|o| o.owner == ids[0])
    });
    let car = observer
        .view()
        .objects
        .values()
        .find(|o| o.owner == ids[0])
        .unwrap()
        .id;
    until("both drivers see the shared car", || {
        actors[..2]
            .iter()
            .all(|c| c.with_view(|v| v.objects.contains_key(&car)))
    });
    let observer_id = observer.view().id.unwrap();
    let mut measurements = Window::default();
    let mut ages = Vec::new();
    let mut missing = 0;
    let mut wrong = 0;
    let mut vehicle = 0;
    // A separate connection takes over its own ID under motion load.
    // Keep every measured actor uninterrupted: a Joined deliberately
    // clears old motion, and missing samples must still fail this test.
    let takeover = std::env::var_os("QA_TAKEOVER").is_some();
    assert!(!takeover || seconds >= 32);
    let probe = || Client::connect(&server.addr.to_string(), "returning", key(n + 1)).unwrap();
    let mut prior = takeover.then(probe);
    let probe_id = prior.as_ref().map(|c| {
        until("probe admission", || {
            c.joined() && c.with_view(|v| v.players.len()) == n
        });
        c.with_view(|v| v.id.unwrap())
    });
    let street = std::env::var_os("QA_POPULATION").map(|_| {
        population::Street::start(&server.handle(), &actors[..local], &observer)
    });
    let mut street_ages = Vec::new();
    let mut returning = None;
    let mut resumed = None;
    let start = Instant::now();
    let rx = link.bytes().1;
    let mut last_rx = rx;
    let mut fast_ages = vec![];
    let mut worst_late = 0;
    let mut prev_tick = Instant::now();
    let mut max_gap = Duration::ZERO;
    for seq in 2..=last {
        max_gap = max_gap.max(prev_tick.elapsed());
        prev_tick = Instant::now();
        let now = start.elapsed().as_millis() as u32;
        worst_late = worst_late.max(now.saturating_sub((seq - 2) * 50));
        if takeover && seq == 302 {
            let id = probe_id.unwrap();
            assert!(observer.with_view(|v| v.states.get(&id).is_some_and(|(s, _)| s.model == 80)));
            println!("PROBE wall_ms={now}");
            returning = Some((Instant::now(), probe()));
        }
        if let Some((begin, c)) = &returning {
            assert!(
                begin.elapsed() < Duration::from_secs(16),
                "mid-drive reconnect"
            );
            if c.joined() && c.with_view(|v| v.players.len()) == n {
                assert_eq!(c.with_view(|v| v.id), probe_id);
                if resumed.is_none() {
                    println!("TAKEOVER ms={}", begin.elapsed().as_millis());
                    resumed = Some(seq);
                    prior.take().unwrap().close_in_background();
                }
                let id = probe_id.unwrap();
                if observer.with_view(|v| v.states.get(&id).is_some_and(|(s, _)| s.model == 81)) {
                    println!("RESUMED motion_ms={}", begin.elapsed().as_millis());
                    returning.take().unwrap().1.close_in_background();
                } else {
                    c.send_state(PlayerState {
                        seq: seq - resumed.unwrap() + 1,
                        time: now,
                        pos,
                        model: 81,
                        ..Default::default()
                    });
                }
            }
        } else if let Some(c) = &prior {
            c.send_state(PlayerState {
                seq,
                time: now,
                pos,
                model: 80,
                ..Default::default()
            });
        }
        let driver = usize::from(seq >= 72);
        observer.send_state(PlayerState {
            seq,
            time: now,
            pos,
            ..Default::default()
        });
        for (i, c) in actors.iter().enumerate() {
            let angle = now as f32 * 0.0007 + (i as f32) * 0.36;
            let (sin, cos) = angle.sin_cos();
            let mut s = PlayerState {
                seq,
                time: now,
                heading: angle.to_degrees().rem_euclid(360.),
                model: 42 + (seq / 20) as u64,
                health: 200,
                speed: 7.,
                velocity: [-sin * 7., cos * 7., 0.],
                pos: [cos * 10., sin * 10., 1.],
                ..Default::default()
            };
            if fast(i) {
                // A moving outer group making abrupt reversals outside the nearest 20.
                let t = (now % 4000) as f32 * 0.001;
                let direction = if t < 2. { 1. } else { -1. };
                s.pos = [25. + i as f32, (1. - (t - 2.).abs()) * 18., 1.];
                s.velocity = [0., direction * 18., 0.];
                s.speed = 18.;
            }
            if i < 2 {
                s.pos = [1. + now as f32 * 0.001, 0., 1.];
                s.velocity = [1., 0., 0.];
                s.speed = 1.;
            }
            if i == driver {
                s.seat = -1;
                s.seat_parent = car;
                s.vehicle = 99;
                s.flags = flags::DRIVER | flags::IN_VEHICLE;
                let grant = c.with_view(|v| v.objects.get(&car).map(|o| o.owner_epoch));
                c.send_granted_object_state(
                    car,
                    grant.expect("shared car in driver's view"),
                    PlayerState {
                        seq,
                        time: now,
                        pos: s.pos,
                        model: 99,
                        velocity: s.velocity,
                        ..Default::default()
                    },
                );
            }
            s.pos[0] += offset(i);
            c.send_state(s);
        }
        if let Some(street) = &street {
            if seq % 2 == 0 {
                street.frame(&actors[12], seq, now);
            }
            if seq >= 60 {
                street.sample(&observer, now, &mut street_ages);
            }
        }
        if [74, 94, 114].contains(&seq)
            && actors[1]
                .view()
                .objects
                .get(&car)
                .is_some_and(|o| o.owner != ids[1])
        {
            actors[1].take(car);
        }
        if seq >= 42 {
            let v = observer.view();
            let ms = start.elapsed().as_millis() as u32;
            for (i, id) in ids.iter().enumerate() {
                match v.states.get(id) {
                    Some((s, at)) => {
                        if trace {
                            let delivered = at.saturating_duration_since(start).as_millis() as u32;
                            measurements.record(ms, s.time, delivered, seq.saturating_sub(s.seq));
                        }
                        let age = ms.saturating_sub(s.time);
                        if spread && i < local { near_ages.push(age); }
                        ages.push(age);
                        if fast(i) {
                            fast_ages.push(age);
                        }
                        if s.model != 42 + (s.seq / 20) as u64 {
                            wrong += 1;
                        }
                    }
                    None => missing += 1,
                }
            }
            if v.object_states
                .get(&car)
                .is_some_and(|(s, _)| s.seq >= 80 && s.pos[0] > 4.)
            {
                vehicle += 1;
            }
        }
        if trace && (seq - 1) % 20 == 0 {
            let local = actors[n / 2].view();
            let ms = start.elapsed().as_millis() as u32;
            measurements.local.extend(
                local
                    .states
                    .values()
                    .map(|(s, _)| ms.saturating_sub(s.time)),
            );
            measurements
                .ping
                .push(server.handle().ping(observer_id).unwrap_or(0));
            if (seq - 1) % 100 == 0 || seq == last {
                let bytes = link.bytes().1;
                measurements.report((seq - 1) / 20, bytes - last_rx);
                println!(
                    "LOAD gap_ms={} server={} joined={} observer={} wall_ms={} late_ms={worst_late}",
                    max_gap.as_millis(),
                    server.players().len(),
                    actors.iter().filter(|a| a.joined()).count(),
                    observer.joined(),
                    start.elapsed().as_millis()
                );
                max_gap = Duration::ZERO;
                last_rx = bytes;
                measurements = Window::default();
            }
        }
        thread::sleep(Duration::from_millis(50 * (seq - 1) as u64).saturating_sub(start.elapsed()));
    }
    assert!(returning.is_none() && prior.is_none());
    let bytes = link.bytes().1 - rx;
    let owner = observer.view().objects.get(&car).map(|o| o.owner);
    assert_eq!(owner, Some(ids[1]), "vehicle handoff");
    assert!(vehicle > 0, "no movement from new driver");
    ages.sort_unstable();
    let len = ages.len();
    assert!(len > 0);
    observer.close_for_now();
    drop(link);
    let begin = Instant::now();
    let (_r, rejoined) = connect(seed + 123);
    assert_eq!(rejoined.with_view(|v| v.id), Some(observer_id));
    if trace {
        println!(
            "READMIT observer={} peers={} server={}",
            rejoined.joined(),
            rejoined.with_view(|v| v.players.len()),
            server.players().len()
        );
    }
    until("reconnect", || {
        rejoined.view().players.len() == n - 1 && server.players().len() == n
    });
    println!(
        "CROWD n={n} seed={seed} p95={} stale={} samples={len} missing={missing} wrong={wrong} bytes={bytes} moved={vehicle} rejoin_ms={}",
        ages[len * 95 / 100],
        ages.iter().filter(|&&a| a > 200).count(),
        begin.elapsed().as_millis()
    );
    let over = |a: &[u32], ms| a.iter().filter(|&&age| age > ms).count();
    println!(
        "TAIL seconds={seconds} late={worst_late} p99={} over250={} over300={} fast={} fast200={} fast250={}",
        ages[len * 99 / 100],
        over(&ages, 250),
        over(&ages, 300),
        fast_ages.len(),
        over(&fast_ages, 200),
        over(&fast_ages, 250)
    );
    if spread {
        near_ages.sort_unstable();
        let n = near_ages.len();
        assert_eq!(n, local * (last as usize - 41));
        println!("DISTRICTS groups=20 viewers=25 near_samples={n} near_p95={} near_p99={} near_over300={}",
            near_ages[n*95/100], near_ages[n*99/100], over(&near_ages,300));
    }
    assert_eq!((wrong, missing), (0, 0));
    assert_eq!(len, (n - 1) * (last as usize - 41));
    if extended {
        let keys: Vec<_> = (1..=12).map(key).collect();
        thread::scope(|scope| {
            for actor in actors.drain(..12) {
                scope.spawn(move || actor.close_for_now());
            }
        });
        let start = Instant::now();
        let burst: Vec<_> = keys
            .into_iter()
            .enumerate()
            .map(|(i, k)| {
                Client::connect(&server.addr.to_string(), &format!("actor{}", i + 1), k).unwrap()
            })
            .collect();
        until("group reconnect with original ids", || {
            burst.iter().zip(&ids).all(|(c, id)| {
                c.joined() && c.view().id == Some(*id) && c.view().players.len() == n - 1
            }) && rejoined.view().players.len() == n - 1
                && server.players().len() == n
        });
        println!("BURST resumed=12 ms={}", start.elapsed().as_millis());
        actors.extend(burst);
        // Restore the original district order before checking nearby replicas.
        actors.rotate_right(12);
    }
    if let Some(street) = &street {
        street.finish(&server.handle(), &actors[..local], &rejoined);
        street_ages.sort_unstable();
        let n = street_ages.len();
        assert_eq!(n, 6 * (last as usize - 59));
        println!("POP samples={n} p95={} p99={} max={} over300={}",
            street_ages[n * 95 / 100], street_ages[n * 99 / 100], street_ages[n - 1],
            street_ages.iter().filter(|&&ms| ms > 300).count());
    }
    // Check this after the full roster and burst so a slow generator
    // cannot hide a separate reconnect failure.
    if let Some(limit) = late_limit {
        assert!(
            worst_late <= limit,
            "motion generator late by {worst_late} ms (limit {limit} ms)"
        );
    }
    // Opt in on a healthy, sustained 200-player run. Always exercise the
    // reconnect and seat assertions first, even if delivery fell behind.
    if check_tail {
        assert!(extended && n == 200 && seconds >= 60 && late_limit.is_some(),
            "QA_CHECK_TAIL needs 200 players, QA_EXTENDED, >=60 seconds and QA_MAX_LATE_MS");
        let delayed = over(&ages, 300);
        assert!(delayed * 100 < len, "{delayed}/{len} player updates over 300 ms (target <1%)");
    }
    // Avoid spending most of a large test waiting on sequential disconnects.
    while !actors.is_empty() {
        thread::scope(|scope| {
            for c in actors.drain(..actors.len().min(12)) {
                scope.spawn(move || c.close());
            }
        });
    }
}

// Optional diagnostics split the age of the last visible state into the
// time before delivery and the wait for the next update. All clients and
// the server share this process's monotonic clock.
#[derive(Default)]
struct Window {
    total: Vec<u32>,
    delivery: Vec<u32>,
    held: Vec<u32>,
    local: Vec<u32>,
    ping: Vec<u32>,
    four: usize,
    late: usize,
}
impl Window {
    fn record(&mut self, now: u32, sent: u32, delivered: u32, behind: u32) {
        let age = now.saturating_sub(sent);
        self.total.push(age);
        self.delivery.push(delivered.saturating_sub(sent));
        self.held.push(now.saturating_sub(delivered));
        self.four += usize::from(behind == 4);
        self.late += usize::from(age > 200);
    }

    fn report(&mut self, sec: u32, bytes: u64) {
        fn p(a: &mut [u32], percentile: usize) -> u32 {
            a.sort_unstable();
            a.get(a.len() * percentile / 100).copied().unwrap_or(0)
        }
        println!(
            "WINDOW sec={sec} age95={} age99={} delivered95={} held95={} local95={} rtt={} four={} stale={} n={} bytes={bytes}",
            p(&mut self.total, 95),
            p(&mut self.total, 99),
            p(&mut self.delivery, 95),
            p(&mut self.held, 95),
            p(&mut self.local, 95),
            p(&mut self.ping, 50),
            self.four,
            self.late,
            self.total.len()
        );
    }
}
