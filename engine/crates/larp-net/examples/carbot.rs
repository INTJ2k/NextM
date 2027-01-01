// test tool for the PS5's sync_traffic: a PC stand-in with 3 parked cars and one NPC's car going round in a circle. At half time its
// player drives the first parked car 12 m and gets out; at three quarters the third one goes. Start it BEFORE the PS5's bridge: the
// server lets only the game that was there first share a street's cars. carbot SERVER x y z secs [car_hex] [people] [damage] [paint=FILE]   (x y z: level open ground)
// damage: for sync_damage and sync_carhits. Car 2 loses windows 1 and 2, a door and 30 % at a quarter of the time, and is whole again at
// 60 %. All three can be hit: says so, and tells what is left. Car 1 goes on telling while its player drives it.
// paint=FILE: for sync_paint. The cars are those of FILE (written by `srcbot ... paint`), with their looks; at a quarter of the time car 2
// gets the paint of the next car in FILE.
// people: for sync_people. 4 on foot as well, 8 m west: one walks in a circle, one runs up and down 12 m, one stands, and one stands,
// says when the PS5 player hits one of them (200 points each; the one at 0 falls dead). The last one
// falls at 40 % of the time, dies at half time and goes at three quarters.
use larp_net::proto::PARKED_TAG;
use larp_net::{VEHICLE_LOOKS_SLOT_PAINT_PRIMARY, VehicleLooks};
use larp_net::{Client, EntityRef, Event, Identity, ObjectKind, PlayerState, flags};
use std::time::{Duration, Instant};
fn main() {
    let mut a: Vec<String> = std::env::args().collect();
    let people = a.iter().position(|w| w == "people").map(|i| a.remove(i)).is_some();
    let damage = a.iter().position(|w| w == "damage").map(|i| a.remove(i)).is_some();
    let looks: Vec<VehicleLooks> = a.iter().position(|w| w.starts_with("paint=")).map(|i| a.remove(i)).map_or(Vec::new(), |w| {
        std::fs::read_to_string(&w[6..]).expect("the file of srcbot ... paint").lines().map(|l| {
            let mut x = l.split_whitespace().map(|h| u64::from_str_radix(h, 16).unwrap());
            let (model, kit, preset) = (x.next().unwrap(), x.next().unwrap() as u32, x.next().unwrap() as u32);
            VehicleLooks { version: 1, model, kit, preset, parts: x.map(|p| ((p >> 32) as u32, p as u32)).collect(), ..Default::default() }
        }).collect()
    });
    let f = |i: usize| a[i].parse::<f32>().unwrap();
    let car = a.get(6).map_or(0xda58_f0e6_efc4_0711, |h| u64::from_str_radix(h.trim_start_matches("0x"), 16).unwrap());
    let model = |i: usize| if looks.is_empty() { car } else { looks[i % looks.len()].model };
    const NPC: u64 = 0xc023_4446_bb03_2630;
    let c = Client::connect_build(&a[1], "PC Stand-in", Identity::generate().unwrap(), None, Some(larp_net::BUILD)).unwrap();
    let (at, secs) = ([f(2), f(3), f(4)], f(5));
    let spot = |i: usize| [at[0] + 6.0 * i as f32, at[1] + 10.0, at[2]];
    let (t0, mut seq, mut begun, mut shared, mut said, mut gone) = (Instant::now(), 0u32, None::<Instant>, None::<Instant>, String::new(), false);
    let mut painted = [None::<Instant>; 4];
    let mut hp = [200i32; 4];
    let (mut taken, mut rest) = ([0i32; 3], Instant::now());
    let (mut folks, mut body_gone, mut folk_said) = (None::<Instant>, false, 0);
    while t0.elapsed().as_secs_f32() < secs {
        let v = c.view();
        for e in c.events() {
            let Event::Impact { from, impact } = e else { continue };
            let EntityRef::Object(id) = impact.target else { continue };
            if let Some(i) = v.objects.get(&id).filter(|o| o.kind == ObjectKind::Vehicle && o.tag & PARKED_TAG != 0).map(|o| (o.tag & !PARKED_TAG) as usize - 1).filter(|i| *i < 3) {
                taken[i] += impact.damage;
                println!("{:.0} s: #{from} HIT car {}: {:?} {} thousandths; {} in all", t0.elapsed().as_secs_f32(), i + 1, impact.kind, impact.damage, taken[i]);
                continue;
            }
            let Some(i) = v.objects.get(&id).and_then(|o| (o.tag as usize).checked_sub(5)).filter(|i| *i < 4) else { continue };
            hp[i] = (hp[i] - impact.damage).max(0);
            println!("{:.0} s: #{from} HIT person {}: {:?} {} points, weapon {:x}; health {}", t0.elapsed().as_secs_f32(), i + 1, impact.kind, impact.damage, impact.weapon, hp[i]);
        }
        if begun.is_none() && v.id.is_some() { begun = Some(Instant::now()); println!("in"); }
        let t = begun.map_or(0.0, |b| b.elapsed().as_secs_f32());
        let mine = |tag: u32| v.objects.values().find(|o| Some(o.owner) == v.id && o.tag == tag).map(|o| o.id);
        let (cars, npc) = ([1, 2, 3].map(|i| mine(PARKED_TAG | i)), mine(4));
        // asked again every 5 s while refused
        if t > 1.0 && shared.is_none_or(|s| s.elapsed().as_secs() >= 5) && t < secs * 0.5 && (npc.is_none() || cars.contains(&None)) {
            shared = Some(Instant::now());
            for i in 0..3 { if cars[i].is_none() { c.share(ObjectKind::Vehicle, model(i), spot(i), 0.0, PARKED_TAG | (i as u32 + 1)); } }
            if npc.is_none() { c.share(ObjectKind::Ped, NPC, at, 0.0, 4); }
        }
        let time = t0.elapsed().as_millis() as u32;
        seq += 1;
        let mut s = PlayerState { seq, time, pos: [at[0] - 3.0, at[1] + 10.0, at[2]], health: 200, ..Default::default() };
        let state_of = |i: usize| {
            if !damage { return [0.0; 3]; }
            let broken = i == 1 && t > secs * 0.25 && t < secs * 0.6;
            [(if broken { 0.7 } else { 1.0 } - taken[i] as f32 / 1000.0).max(0.2), 0.0, (1u32 << 16 | if broken { 0x0103 } else { 0 }) as f32]
        };
        let (begin, speed) = (secs * 0.5, 3.0f32);
        let way = ((t - begin).max(0.0) * speed).min(12.0);
        let phase = if t < begin { "parked" } else if t < begin + 6.0 { "a player drives car 1" } else { "car 1 left 12 m on" };
        if let (Some(id), true) = (cars[0], t >= begin) {
            let here = [spot(0)[0], spot(0)[1] + way, spot(0)[2]];
            if t < begin + 6.0 {
                s.pos = here; s.seat_parent = id; s.seat = -1; s.vehicle = model(0); s.flags = flags::IN_VEHICLE | flags::DRIVER | flags::ENGINE;
                s.aim = state_of(0);
                if way < 12.0 { s.velocity = [0.0, speed, 0.0]; s.speed = speed; }
            } else { s.pos = [here[0] - 2.5, here[1], here[2]]; }
            c.send_object_state(id, PlayerState { seq, time, pos: here, vehicle: model(0), health: 200, aim: state_of(0), ..Default::default() });
        }
        c.send_state(s);
        if damage && rest.elapsed() > Duration::from_millis(300) { // parked: their place and damage now and then
            rest = Instant::now();
            for i in 0..3 {
                let Some(id) = cars[i].filter(|_| i > 0 || t < begin) else { continue };
                c.send_object_state(id, PlayerState { seq, time, pos: spot(i), vehicle: model(i), health: 200, aim: state_of(i), ..Default::default() });
            }
        }
        if let Some(id) = npc {
            let (r, v) = (14.0f32, 7.0f32);
            let w = v / r * t;
            let dir = [-w.sin(), w.cos()];
            c.send_object_state(id, PlayerState { seq, time, model: NPC, vehicle: model(0), seat: -1, health: 200, speed: v, velocity: [dir[0] * v, dir[1] * v, 0.0],
                pos: [at[0] + r * w.cos(), at[1] - 10.0 + r * w.sin(), at[2]], heading: (-dir[0]).atan2(dir[1]).to_degrees().rem_euclid(360.0),
                flags: flags::IN_VEHICLE | flags::DRIVER | flags::ENGINE, ..Default::default() });
        }
        if let (Some(id), true, false) = (cars[2], t > secs * 0.75, gone) { c.remove_object(id); gone = true; }
        if !looks.is_empty() && t > 1.0 {
            for (i, id) in [cars[0], cars[1], cars[2], npc].into_iter().enumerate() {
                let Some(o) = id.and_then(|id| v.objects.get(&id)) else { continue };
                let mut want = looks[if i == 3 { 0 } else { i % looks.len() }].clone();
                if i == 1 && t > secs * 0.25 {
                    let other = looks[2 % looks.len()].parts.iter().find(|p| p.0 == VEHICLE_LOOKS_SLOT_PAINT_PRIMARY).copied();
                    for p in &mut want.parts { if let Some(o) = other.filter(|o| o.0 == p.0) { *p = o; } }
                }
                want.version = o.looks.as_ref().map_or(1, |l| l.version + 1);
                let want = want.canonicalized();
                if o.looks.as_ref().is_some_and(|l| (l.kit, l.preset, &l.parts) == (want.kit, want.preset, &want.parts)) || painted[i].is_some_and(|p: Instant| p.elapsed().as_secs() < 3) { continue; }
                painted[i] = Some(Instant::now());
                println!("{t:.0} s: the look of car {} goes out, {} parts", i + 1, want.parts.len());
                c.vehicle_looks(o.id, want);
            }
        }
        if people {
            let folk = [5, 6, 7, 8].map(mine);
            let west = |x: f32, y: f32| [at[0] - 8.0 + x, at[1] + y, at[2]];
            if t > 1.0 && folks.is_none_or(|s| s.elapsed().as_secs() >= 5) && t < secs * 0.4 && folk.contains(&None) {
                folks = Some(Instant::now());
                for (i, id) in folk.iter().enumerate() { if id.is_none() { c.share(ObjectKind::Ped, NPC, west(0.0, 3.0 * i as f32), 0.0, i as u32 + 5); } }
            }
            for (i, id) in folk.iter().enumerate() {
                let Some(id) = *id else { continue };
                let mut p = PlayerState { seq, time, model: NPC, health: 200, pos: west(3.0, 3.0 * i as f32), ..Default::default() };
                match i {
                    0 => { let w = 1.4 / 4.0 * t; p.pos = west(4.0 * w.cos(), 4.0 * w.sin()); p.velocity = [-1.4 * w.sin(), 1.4 * w.cos(), 0.0]; p.speed = 1.4; p.flags = flags::WALKING; }
                    1 => { let (way, back) = ((t * 3.5) % 24.0, (t * 3.5) % 24.0 > 12.0); p.pos = west(-5.0, if back { 24.0 - way } else { way } - 6.0); p.velocity[1] = if back { -3.5 } else { 3.5 }; p.speed = 3.5; p.flags = flags::RUNNING; }
                    3 if t > secs * 0.75 => { if !body_gone { c.remove_object(id); body_gone = true; println!("{t:.0} s: the body goes"); } continue; }
                    3 if t > secs * 0.5 => { p.flags = flags::DEAD | flags::RAGDOLL; p.health = 0; }
                    3 if t > secs * 0.4 => p.flags = flags::RAGDOLL,
                    _ => {}
                }
                if hp[i] == 0 { p.flags = flags::DEAD | flags::RAGDOLL; p.velocity = [0.0; 3]; p.speed = 0.0; }
                p.health = p.health.min(hp[i] as i16);
                p.heading = if p.speed > 0.0 { (-p.velocity[0]).atan2(p.velocity[1]).to_degrees().rem_euclid(360.0) } else { 90.0 };
                c.send_object_state(id, p);
            }
            let n = folk.iter().flatten().count();
            if n != folk_said { println!("{t:.0} s: {n} of 4 on foot at the server"); folk_said = n; }
        }
        let source = match v.population_source { None => "not known", s if s == v.id => "this bot (good)", _ => "ANOTHER GAME: the cars are refused, start the bot first" };
        let now = format!("{phase}{}; parked {} of 3, driven {}; street source: {source}", if gone { ", car 3 removed" } else { "" }, cars.iter().flatten().count(), u8::from(npc.is_some()));
        if now != said { println!("{t:.0} s: {now}"); said = now; }
        std::thread::sleep(Duration::from_millis(50));
    }
}
