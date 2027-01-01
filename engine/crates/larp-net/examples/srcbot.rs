// test tool for the PS5's sync_source: a PC player who joins AFTER the PS5 and only looks. Each 2 s: who is the source of the street, and
// the cars that game shares with us. srcbot SERVER x y z secs [people] [paint] [take]   (people: lists only those on foot; paint: their
// looks too, and the latest of each model in looks.txt here, for carbot; take: at half time it sits down in the nearest parked one, drives
// it 12 m and gets out; jack: the same with the nearest one that has a driver, as a PC does it: no word to the server about whose car it was;
// hitcar: from half time on it takes 100 thousandths off the nearest parked car each second, 6 times, and prints what damage that car tells.
// hit: from half time on it shoots the nearest person on foot, 40 points each second, until that one is dead). Stand within 80 m of the PS5 player, at about the same height (6 m).
use larp_net::{Client, EntityRef, Event, Identity, Impact, ImpactKind, ObjectKind, PARKED_TAG, PlayerState, flags};
use std::time::{Duration, Instant};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let f = |i: usize| a[i].parse::<f32>().unwrap();
    let c = Client::connect_build(&a[1], "PC Stand-in", Identity::generate().unwrap(), None, Some(larp_net::BUILD)).unwrap();
    let (at, secs, take) = ([f(2), f(3), f(4)], f(5), a[6..].iter().any(|w| w == "take"));
    let jack = a[6..].iter().any(|w| w == "jack");
    let (hitcar, mut knocks, mut knocked) = (a[6..].iter().any(|w| w == "hitcar"), 0, Instant::now());
    let (hit, mut shot) = (a[6..].iter().any(|w| w == "hit"), Instant::now());
    let paint = a[6..].iter().any(|w| w == "paint");
    let mut seen = std::collections::BTreeMap::new();
    let people = a[6..].iter().any(|w| w == "people");
    let (t0, mut seq, mut said, mut came, mut went) = (Instant::now(), 0u32, Instant::now(), 0, 0);
    let mut car: Option<(u32, u64, [f32; 3], Instant)> = None;
    while t0.elapsed().as_secs_f32() < secs {
        let v = c.view();
        for e in c.events() { match e { Event::Object(o) if Some(o.owner) != v.id => came += 1, Event::Removed(_) => went += 1, _ => {} } }
        seq += 1;
        let time = t0.elapsed().as_millis() as u32;
        let mut s = PlayerState { seq, time, pos: at, health: 200, ..Default::default() };
        let parked = |o: &&larp_net::NetObject| o.kind == ObjectKind::Vehicle && o.tag & PARKED_TAG != 0 && Some(o.owner) != v.id;
        let place = |o: &larp_net::NetObject| v.object_states.get(&o.id).map_or(o.pos, |(s, _)| s.pos);
        let far = |p: [f32; 3]| (0..3).map(|k| (p[k] - at[k]).powi(2)).sum::<f32>().sqrt();
        if take && car.is_none() && t0.elapsed().as_secs_f32() > secs * 0.5
            && let Some(o) = v.objects.values().filter(parked).min_by(|a, b| far(place(a)).total_cmp(&far(place(b)))) {
            println!("sitting down in car {} of #{}", o.id, o.owner);
            car = Some((o.id, o.model, place(o), Instant::now()));
        }
        if jack && car.is_none() && t0.elapsed().as_secs_f32() > secs * 0.5
            && let Some((o, st)) = v.objects.values().filter(|o| o.kind == ObjectKind::Ped && Some(o.owner) != v.id).filter_map(|o| v.object_states.get(&o.id).map(|(s, _)| (o, s)))
                .filter(|(_, s)| s.vehicle != 0).min_by(|a, b| far(a.1.pos).total_cmp(&far(b.1.pos))) {
            println!("taking car {} of #{} from its driver, model {:x}", o.id, o.owner, st.vehicle);
            car = Some((o.id, st.vehicle, st.pos, Instant::now()));
        }
        if let Some((id, model, p, since)) = car {
            let t = since.elapsed().as_secs_f32();
            let way = ((t - 2.0) * 3.0).clamp(0.0, 12.0);
            let here = [p[0], p[1] + way, p[2]];
            if t < 8.0 {
                s.pos = here; s.seat_parent = if jack { 0 } else { id }; s.seat = -1; s.vehicle = model; s.flags = flags::IN_VEHICLE | flags::DRIVER | flags::ENGINE;
                if t < 2.0 { if !jack { c.take(id); } } else if way < 12.0 { s.velocity = [0.0, 3.0, 0.0]; s.speed = 3.0; }
            } else { s.pos = [here[0] - 2.5, here[1], here[2]]; }
            if v.objects.get(&id).is_some_and(|o| Some(o.owner) == v.id) { c.send_object_state(id, PlayerState { seq, time, pos: here, vehicle: model, health: 200, ..Default::default() }); }
        }
        let on_foot = |o: &larp_net::NetObject| o.kind == ObjectKind::Ped && v.object_states.get(&o.id).is_some_and(|(s, _)| s.vehicle == 0);
        c.send_state(s);
        if hitcar && knocks < 6 && t0.elapsed().as_secs_f32() > secs * 0.5 && knocked.elapsed() >= Duration::from_secs(1) {
            let v = c.view();
            let me = [a[2].parse::<f32>().unwrap(), a[3].parse().unwrap(), a[4].parse().unwrap()];
            let far = |p: [f32; 3]| (0..3).map(|k| (p[k] - me[k]).powi(2)).sum::<f32>();
            if let Some((id, st)) = v.objects.values().filter(|o| o.kind == ObjectKind::Vehicle && Some(o.owner) != v.id).filter_map(|o| Some((o.id, v.object_states.get(&o.id)?.0.clone()))).min_by(|x, y| far(x.1.pos).total_cmp(&far(y.1.pos))) {
                (knocks, knocked) = (knocks + 1, Instant::now());
                let mut i = Impact::hit(0, ImpactKind::Other, 100, 0, st.pos);
                i.target = EntityRef::Object(id);
                c.impact(i);
                println!("took 100 off car {id}; before that it told {:?} (body, -, parts + 65536)", st.aim);
            }
        }
        if hit && t0.elapsed().as_secs_f32() > secs * 0.5 && shot.elapsed() >= Duration::from_secs(1)
            && let Some((o, st)) = v.objects.values().filter(|o| Some(o.owner) != v.id && on_foot(o)).filter_map(|o| v.object_states.get(&o.id).map(|(s, _)| (o, s)))
                .filter(|(_, s)| s.flags & flags::DEAD == 0).min_by(|a, b| far(a.1.pos).total_cmp(&far(b.1.pos))) {
            shot = Instant::now();
            println!("shooting person {} of #{}, health {}", o.id, o.owner, st.health);
            let mut i = Impact::hit(0, ImpactKind::Bullet, 40, 0x1b06d571, st.pos);
            i.target = EntityRef::Object(o.id);
            c.impact(i);
        }
        if v.id.is_some() && said.elapsed() >= Duration::from_secs(2) {
            said = Instant::now();
            let who = match v.population_source { None => "nobody".into(), x if x == v.id => "THIS BOT: it must join after the PS5".into(), Some(x) => format!("#{x} {}", v.players.get(&x).map_or("?", |p| &p.name)) };
            let theirs: Vec<_> = v.objects.values().filter(|o| Some(o.owner) != v.id).collect();
            let n = theirs.iter().filter(|o| parked(o)).count();
            println!("{:.0} s: source {who}; parked {n}, driven {}, on foot {}; came {came} went {went}", t0.elapsed().as_secs_f32(), theirs.iter().filter(|o| o.kind == ObjectKind::Ped && !on_foot(o)).count(), theirs.iter().filter(|o| on_foot(o)).count());
            for o in theirs {
                if people && !on_foot(o) { continue; }
                let state = v.object_states.get(&o.id);
                let p = place(o);
                let (speed, age) = state.map_or((0.0, -1.0), |(s, t)| (s.speed, t.elapsed().as_secs_f32()));
                let kind = if on_foot(o) { "on foot" } else if o.kind == ObjectKind::Ped { "driven" } else if parked(&o) { "parked" } else { "car" };
                println!("   {kind} {} of #{} model {:x} at {:.1} {:.1} {:.1}, {:.0} m off, {speed:.1} m/s, heard {age:.1} s ago", o.id, o.owner, state.filter(|(s, _)| s.vehicle != 0).map_or(o.model, |(s, _)| s.vehicle), p[0], p[1], p[2], far(p));
                if let Some(l) = o.looks.as_ref().filter(|_| paint) {
                    println!("      kit {:08x} preset {:08x}, {} parts{}, paint and livery {:08x?}, version {}", l.kit, l.preset, l.parts.len(), if l.parts_complete { "" } else { " (not all)" }, l.paint_and_livery(), l.version);
                    seen.insert(l.model, format!("{:x} {:x} {:x}{}", l.model, l.kit, l.preset, l.parts.iter().map(|(s, i)| format!(" {:x}", u64::from(*s) << 32 | u64::from(*i))).collect::<String>()));
                } else if paint && !on_foot(o) { println!("      no look told"); }
                if let Some((s, _)) = state.filter(|_| on_foot(o)) { println!("      heading {:.0}, health {}{}{}", s.heading, s.health, if s.flags & flags::DEAD != 0 { ", dead" } else { "" }, if s.flags & flags::RAGDOLL != 0 { ", down" } else { "" }); }
            }
            if paint && !seen.is_empty() { let _ = std::fs::write("looks.txt", seen.values().cloned().collect::<Vec<_>>().join("\n")); }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
