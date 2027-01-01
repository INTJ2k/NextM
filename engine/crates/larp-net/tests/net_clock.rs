//! The shared clock over real QUIC through impaired loopback links: two
//! games on different lines read the server's clock within a few ms.
mod support {
    pub mod relay;
}
use larp_net::{Client, Identity, net_clock, server};
use std::{
    thread,
    time::{Duration, Instant},
};
use support::relay::{Profile, Relay};

#[test]
fn games_on_different_lines_share_the_servers_clock() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let options = server::ServerOptions {
        bind: ([127, 0, 0, 1], 0).into(),
        ..Default::default()
    };
    let host = rt.block_on(server::start(options, |_| {})).unwrap();
    // A near line with jitter and loss, and a far one.
    let far = Profile {
        leg_ms: 140,
        jitter_ms: 20,
        loss_per_mille: 10,
        reorder_per_mille: 10,
        bytes_per_s: 512_000,
    };
    let links = [
        Relay::new(host.addr, 501, Profile::WAN),
        Relay::new(host.addr, 502, far),
    ];
    let games: Vec<Client> = links
        .iter()
        .enumerate()
        .map(|(i, l)| {
            Client::connect(
                &l.addr.to_string(),
                &format!("clock-{i}"),
                Identity::generate().unwrap(),
            )
            .unwrap()
        })
        .collect();
    let until = Instant::now() + Duration::from_secs(15);
    while games.iter().any(|g| g.network_time_ms().is_none()) {
        assert!(Instant::now() < until, "never synced");
        thread::sleep(Duration::from_millis(20));
    }
    // Several answers each, so the best of them is kept.
    thread::sleep(Duration::from_secs(8));
    let (mut spread, mut off, mut last) = (0u64, 0u64, [0u64; 2]);
    for _ in 0..50 {
        let s = net_clock::server_ms();
        let t: Vec<u64> = games.iter().map(|g| g.network_time_ms().unwrap()).collect();
        for (i, (&now, was)) in t.iter().zip(last.iter_mut()).enumerate() {
            assert!(now >= *was, "game {i} went back from {was} to {now}");
            *was = now;
            off = off.max(now.abs_diff(s));
        }
        spread = spread.max(t[0].abs_diff(t[1]));
        thread::sleep(Duration::from_millis(100));
    }
    println!(
        "shared clock: games apart by at most {spread} ms, a game off the server by at most {off} ms"
    );
    let rtts: Vec<_> = games
        .iter()
        .map(|g| g.view().server_rtt.unwrap().as_millis())
        .collect();
    println!("round trips: {rtts:?} ms");
    // Each line alone is 154 and 280 ms round; a game's own clock would be far off.
    assert!(spread <= 25 && off <= 25, "apart {spread} ms, off {off} ms");
    for g in games {
        g.close();
    }
}
