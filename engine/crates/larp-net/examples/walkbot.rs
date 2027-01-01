// test tool: walks a circle unarmed for half the time, then stands with a gun in hand. walkbot SERVER x y z secs weapon_hex [held]
// `held`: armour 60, and the phone out (9), the camera (13), a call (4) and away, 8 s each, walking and standing.
use larp_net::{Client, Identity, PlayerState, flags};
use std::time::{Duration, Instant};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let f = |i: usize| a[i].parse::<f32>().unwrap();
    let c = Client::connect_build(&a[1], "PC Stand-in", Identity::generate().unwrap(), None, Some(larp_net::BUILD)).unwrap();
    let (at, secs, gun) = ([f(2), f(3), f(4)], f(5), u64::from_str_radix(&a[6], 16).unwrap());
    let (t0, mut seq, mut begun) = (Instant::now(), 0u32, None::<Instant>);
    while t0.elapsed().as_secs_f32() < secs {
        c.events();
        if begun.is_none() && c.view().id.is_some() { begun = Some(Instant::now()); println!("in"); }
        let t = begun.map_or(0.0, |b| b.elapsed().as_secs_f32());
        let (r, v, walk) = (2.5f32, 1.4f32, t < secs * 0.5);
        let w = v / r * t.min(secs * 0.5);
        let dir = [-w.sin(), w.cos()];
        let mut s = PlayerState { pos: [at[0] + r * w.cos(), at[1] + r * w.sin(), at[2]], heading: (-dir[0]).atan2(dir[1]).to_degrees().rem_euclid(360.0), health: 200, ..Default::default() };
        if walk { s.flags = flags::WALKING; s.speed = v; s.velocity = [dir[0] * v, dir[1] * v, 0.0]; } else { s.weapon = gun; }
        if a.get(7).is_some_and(|w| w == "held") { s.armour = Some(60.0); s.phone = [Some(9), Some(13), Some(4), None][(t / 8.0) as usize % 4]; s.weapon = 0; }
        seq += 1; s.seq = seq; s.time = t0.elapsed().as_millis() as u32;
        c.send_state(s);
        std::thread::sleep(Duration::from_millis(40));
    }
}
