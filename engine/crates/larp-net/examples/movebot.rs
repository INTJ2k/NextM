// test tool for the sync seen on EU: many players, most far away (the PS5's list is full), and near ones. movebot SERVER x y z secs far_count car_hex gun_hex
// From the start: the far ones, and one on foot near, in turns of 60 s: 20 s running a circle at 2.6 m/s, 20 s walking while aiming (the word
// for aiming drops out 0.4 s of every 1.5), 10 s standing and aiming, 10 s running 4.5 m/s up and down.
// At 45 s a driver and a passenger come from far off, sitting in a car already; it stands for 60 s of every 80, then goes round.
use larp_net::{Client, Identity, PlayerState, flags};
use std::time::{Duration, Instant};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let f = |i: usize| a[i].parse::<f32>().unwrap();
    let (at, secs, far) = ([f(2), f(3), f(4)], f(5), f(6) as usize);
    let hex = |i: usize| u64::from_str_radix(a[i].trim_start_matches("0x"), 16).unwrap();
    let (car, gun) = (hex(7), hex(8));
    let join = |n: String| { std::thread::sleep(Duration::from_millis(250)); Client::connect_build(&a[1], &n, Identity::generate().unwrap(), None, Some(larp_net::BUILD)).unwrap() };
    let mut all: Vec<Client> = (0..far).map(|i| join(format!("Far {i}"))).collect();
    for n in ["Walker", "Driver", "Passenger"] { all.push(join(n.into())); }
    let (t0, mut seq, mut told) = (Instant::now(), 0u32, 0);
    while t0.elapsed().as_secs_f32() < secs {
        let t = t0.elapsed().as_secs_f32();
        seq += 1;
        let time = t0.elapsed().as_millis() as u32;
        if t as u32 / 10 >= told { told += 1; println!("{t:.0} s: {} of {} in", all.iter().filter(|c| c.view().id.is_some()).count(), all.len()); }
        for (i, c) in all.iter().enumerate() {
            c.events();
            let mut s = PlayerState { seq, time, pos: [at[0] + 600.0 + 20.0 * i as f32, at[1], at[2]], health: 200, ..Default::default() };
            let circle = |s: &mut PlayerState, mid: [f32; 2], r: f32, v: f32, t: f32| {
                let w = v / r * t; let dir = [-w.sin(), w.cos()];
                s.pos = [mid[0] + r * w.cos(), mid[1] + r * w.sin(), at[2]]; s.speed = v; s.velocity = [dir[0] * v, dir[1] * v, 0.0];
                s.heading = (-dir[0]).atan2(dir[1]).to_degrees().rem_euclid(360.0);
            };
            if i == far && a.get(9).is_some_and(|w| w == "sprint") { // sprint x1 y1 x2 y2: up and down at 7 m/s, 1 s of rest at each end
                let (p, q) = ([f(10), f(11)], [f(12), f(13)]);
                let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
                let l = dx.hypot(dy);
                let leg = l / 7.0 + 1.0;
                let n = (t / leg) as u32 % 2;
                let w = t % leg * 7.0;
                let (run, w) = (w < l, w.min(l));
                let (o, d) = if n == 0 { (p, 1.0) } else { (q, -1.0) };
                let u = [dx / l * d, dy / l * d];
                s.pos = [o[0] + u[0] * w, o[1] + u[1] * w, at[2]]; s.heading = (-u[0]).atan2(u[1]).to_degrees().rem_euclid(360.0);
                if run { s.speed = 7.0; s.velocity = [u[0] * 7.0, u[1] * 7.0, 0.0]; s.flags = flags::SPRINTING; }
            } else if i == far {
                let p = t % 60.0;
                let mid = [at[0], at[1] + 12.0];
                if p < 20.0 { circle(&mut s, mid, 6.0, 2.6, p); s.flags = flags::RUNNING; }
                else if p < 50.0 {
                    let q = (p - 20.0).min(20.0);
                    circle(&mut s, mid, 6.0, 1.5, q + 20.0 * 2.6 / 1.5);
                    s.weapon = gun; s.aim = [at[0], at[1] + 12.0, at[2] + 1.0];
                    if p < 40.0 { s.flags = flags::WALKING } else { s.speed = 0.0; s.velocity = [0.0; 3]; }
                    if p % 1.5 > 0.4 { s.flags |= flags::AIMING; }
                } else {
                    let q = (p - 50.0) * 4.5 % 24.0; let (y, d) = if q < 12.0 { (q, 1.0) } else { (24.0 - q, -1.0) };
                    s.pos = [at[0] + 6.0, at[1] + 6.0 + y, at[2]]; s.speed = 4.5; s.velocity = [0.0, 4.5 * d, 0.0]; s.heading = if d > 0.0 { 0.0 } else { 180.0 }; s.flags = flags::RUNNING;
                }
            } else if i > far && t > 45.0 {
                let p = (t - 45.0) % 80.0;
                let mid = [at[0] - 16.0, at[1] + 4.0];
                circle(&mut s, mid, 10.0, 5.0, (p - 60.0).max(0.0));
                if p < 60.0 { s.speed = 0.0; s.velocity = [0.0; 3]; }
                s.vehicle = car; s.flags = flags::IN_VEHICLE | flags::ENGINE; s.seat = 0;
                if i == far + 1 { s.flags |= flags::DRIVER; s.seat = -1; }
            }
            c.send_state(s);
        }
        std::thread::sleep(Duration::from_millis(45));
    }
}
