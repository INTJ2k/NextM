// test tool: stands in for a PC player beside the PS5 player. pcbot SERVER ps5_id x y z secs
// 8-20 s: three punches, then three bullets at them (5 points each). 25-60 s: waits to be hit, and loses health as a PC would.
// With a 7th word (car): no hits, and the car part starts at 8 s.
// 7th word mirror: no hits and no car; the PS5 player's own pose (send_pose) comes back as ours, so our puppet there must do as they do.
// 7th word arm, then the bones from the root to the right upper arm as the PS5's log has them ("np: show: way to the right arm 0,1,.."):
// the first pose that came is kept, with the right arm up, whatever the PS5 player does. They should stand with hanging arms for it.
// From 60 s: takes the newest street car the PS5 player shared and parked, and drives it 12 m. Says who shows whose traffic.
use larp_net::{Client, Event, Identity, Impact, ImpactKind, ObjectKind, PlayerState, flags};
use std::time::{Duration, Instant};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let f = |i: usize| a[i].parse::<f32>().unwrap();
    let c = Client::connect_build(&a[1], "PC Stand-in", Identity::generate().unwrap(), None, Some(larp_net::BUILD)).unwrap();
    let (ps5, at, secs) = (a[2].parse::<u32>().unwrap(), [f(3), f(4), f(5)], f(6));
    let t0 = Instant::now();
    let word = a.get(7).map_or("", String::as_str);
    let shows = matches!(word, "mirror" | "arm");
    let way: Vec<usize> = a.get(8).map(|w| w.split(',').map(|b| b.trim().parse().expect("bones: 0,1,2,..")).collect()).unwrap_or_default();
    assert!(word != "arm" || way.len() > 1, "arm needs the way to the right arm, from the PS5's log");
    let (mut kept, mut posed, mut refused) = (None::<Vec<u8>>, 0u32, false);
    let mut pose = (0u32, 0u32, Vec::<u8>::new());
    let (mut seq, mut hp, mut sent, mut pop, mut their_hp, mut car, mut took, mut drove) = (0u32, 200i32, 0, None, 0i32, None, false, None::<(Instant, PlayerState)>);
    while t0.elapsed().as_secs_f32() < secs {
        let t = t0.elapsed().as_secs_f32();
        for e in c.events() {
            match &e {
                Event::Impact { from, impact } => { hp -= impact.damage; println!("{t:5.1} HIT BY #{from}: {:?} {} points, bone {}, weapon {:x}; health {hp}", impact.kind, impact.damage, impact.bone, impact.weapon); if hp < 60 { hp = 200; } }
                Event::Melee { from, target } => println!("{t:5.1} #{from} swings at {target:?}"),
                Event::Object(o) if o.kind == ObjectKind::Vehicle => {
                    println!("{t:5.1} car {} model {:x} owner #{} tag {}", o.id, o.model, o.owner, o.tag);
                    if o.owner == ps5 && o.tag != 0 { car = Some((o.id, o.model, o.pos, o.heading)); }
                }
                Event::Removed(id) => println!("{t:5.1} object {id} removed"),
                _ => {}
            }
        }
        let v = c.view();
        let me = v.id;
        let now = (v.population_source, v.population_leader, v.population_followers);
        if pop != Some(now) { pop = Some(now); println!("{t:5.1} I am {me:?}; traffic source {:?}, leader {:?}, followers {}", now.0, now.1, now.2); }
        if let Some((s, _)) = v.states.get(&ps5) && i32::from(s.health) != their_hp { println!("{t:5.1} PS5 player's health {their_hp} -> {}", s.health); their_hp = s.health.into(); }
        if let Some((n, b, _)) = v.poses.get(&ps5) && pose.1 != *n {
            let diff = if pose.2.len() == b.len() { pose.2.iter().zip(b.iter()).filter(|(x, y)| x != y).count() } else { 999 };
            pose = (pose.0 + 1, *n, b.to_vec());
            if pose.0 % 30 == 1 { println!("{t:5.1} pose {} of the PS5 player: {} bytes, {diff} changed", pose.0, b.len()); }
            if word == "mirror" { posed += 1; c.send_pose(posed, pose.2.clone()); if posed == 1 { println!("{t:5.1} their pose goes back as ours"); } }
            if word == "arm" && kept.is_none() && !refused {
                match arm_up(&pose.2, &way) {
                    Ok(p) => { println!("{t:5.1} a pose with the right arm up is made"); kept = Some(p); }
                    Err(why) => { println!("{t:5.1} no pose with the arm up: {why}"); refused = true; }
                }
            }
        }
        let target = v.states.get(&ps5).map(|s| s.0.pos).unwrap_or(at);
        if let Some(p) = &kept { posed += 1; c.send_pose(posed, p.clone()); }
        if a.len() < 8 && me.is_some() && sent < 6 && t > 8.0 + 2.0 * sent as f32 {
            let kind = if sent < 3 { ImpactKind::Melee } else { ImpactKind::Bullet };
            if sent < 3 { c.melee(Some(ps5)); }
            c.impact(Impact::hit(ps5, kind, 5, if sent < 3 { 0 } else { 0x1b06d571 }, target));
            println!("{t:5.1} I hit the PS5 player: {kind:?} 5 points"); sent += 1;
        }
        // 7th word shove: a swing and a shove each 4 s, 0.9 to 2.0 strong, the last ones a knockdown. Stand beside them.
        if word == "shove" && me.is_some() && sent < 8 && t > 8.0 + 4.0 * sent as f32 {
            let (dx, dy) = (target[0] - at[0], target[1] - at[1]); let l = dx.hypot(dy).max(0.01); let k = (0.9 + 0.15 * sent as f32).min(2.0);
            c.melee(Some(ps5));
            let mut i = Impact::hit(ps5, ImpactKind::Push, 0, 0x5595_784f, target);
            (i.shove_id, i.impulse, i.ragdoll) = (Some(100 + sent as u32), [dx / l * k, dy / l * k, 0.0], sent >= 6);
            println!("{t:5.1} I shove the PS5 player: {k:.2}, valid {}; they stand at {target:?}", i.valid_shove()); c.impact(i); sent += 1;
        }
        if t > (if a.len() < 8 { 60.0 } else { 8.0 }) && !shows && word != "shove" && !took && let Some((id, ..)) = car { took = true; println!("{t:5.1} sitting in car {id}"); }
        let mut s = PlayerState { pos: at, heading: 90.0, health: hp.max(0) as _, model: if shows { v.states.get(&ps5).map_or(0, |s| s.0.model) } else { 0 }, ..Default::default() };
        // as a PC does: at the wheel first (the server wants an admitted driver), then ask for the car
        if took && drove.is_none() && let Some((id, model, pos, heading)) = car {
            s = PlayerState { pos, heading, vehicle: model, seat: -1, seat_parent: id, health: hp.max(0) as _, flags: flags::IN_VEHICLE | flags::DRIVER, ..Default::default() };
            if seq % 12 == 11 { println!("{t:5.1} asking for car {id}"); c.take(id); }
        }
        if took && let Some((id, model, pos, heading)) = car && v.objects.get(&id).is_some_and(|o| Some(o.owner) == me) {
            let place = v.object_states.get(&id).map_or((pos, heading), |x| (x.0.pos, x.0.heading));
            let (since, from) = *drove.get_or_insert_with(|| { println!("{t:5.1} car {id} is mine: driving off from {:?}", place.0); (Instant::now(), PlayerState { pos: place.0, heading: place.1, ..Default::default() }) });
            let gone = (since.elapsed().as_secs_f32() * 3.0).min(12.0);
            let (h, v) = (from.heading.to_radians(), if gone < 12.0 { 3.0 } else { 0.0 });
            s = PlayerState { pos: [from.pos[0] - h.sin() * gone, from.pos[1] + h.cos() * gone, from.pos[2]], heading: from.heading, speed: v, velocity: [-h.sin() * v, h.cos() * v, 0.0],
                vehicle: model, seat: -1, seat_parent: id, health: hp.max(0) as _, flags: flags::IN_VEHICLE | flags::DRIVER | flags::ENGINE, ..Default::default() };
            let mut o = s.clone();
            (o.seq, o.time, o.seat_parent, o.flags) = (seq + 1, t0.elapsed().as_millis() as u32, 0, flags::ENGINE);
            c.send_object_state(id, o);
        }
        seq += 1; s.seq = seq; s.time = t0.elapsed().as_millis() as u32;
        c.send_state(s);
        std::thread::sleep(Duration::from_millis(40));
    }
}

// ---- a pose as PC packs it: "SXR2", u64 model, u16 bones, u32 print, a mask, 6 bytes a turn (against the parent) ----
type Quat = [f32; 4];
fn mul(a: Quat, b: Quat) -> Quat {
    [a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1], a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
     a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3], a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2]]
}
fn unpack(p: &[u8]) -> Quat {
    let bits = (0..6).fold(0u64, |v, i| v | u64::from(p[i]) << (8 * i));
    let big = (bits & 3) as usize;
    let mut q = [0.0f32; 4];
    for (k, i) in (0..4).filter(|&i| i != big).enumerate() { q[i] = ((bits >> (2 + 15 * k) & 0x7fff) as f32 / 16383.0 - 1.0) / std::f32::consts::SQRT_2; }
    q[big] = (1.0 - q.iter().map(|v| v * v).sum::<f32>()).max(0.0).sqrt();
    q
}
/// The top bit is the sender's own (a clock spread over the turns): it stays.
fn pack(q: Quat, p: &mut [u8]) {
    let big = (0..4).max_by(|&a, &b| q[a].abs().total_cmp(&q[b].abs())).unwrap();
    let sign = if q[big] < 0.0 { -1.0 } else { 1.0 };
    let mut bits = big as u64 | u64::from(p[5] >> 7) << 47;
    for (k, i) in (0..4).filter(|&i| i != big).enumerate() { bits |= (((q[i] * sign * std::f32::consts::SQRT_2).clamp(-1.0, 1.0) + 1.0) * 16383.0).round() as u64 * (1 << (2 + 15 * k)); }
    p[..6].copy_from_slice(&bits.to_le_bytes()[..6]);
}
/// `pose` with the last bone of `way` (root first) turned 160 degrees outward about the body's forward axis: a hanging right arm is up.
fn arm_up(pose: &[u8], way: &[usize]) -> Result<Vec<u8>, String> {
    if pose.len() < 18 || !pose.starts_with(b"SXR2") { return Err("no pose".into()); }
    let shared = usize::from(u16::from_le_bytes([pose[12], pose[13]]));
    let mask = pose.get(18..18 + shared.div_ceil(8)).ok_or("too short")?;
    let has = |i: usize| mask[i / 8] >> (i % 8) & 1 != 0;
    let place = |i: usize| -> Result<usize, String> {
        if i >= shared || !has(i) { return Err(format!("bone {i} is not in it")); }
        let at = 18 + mask.len() + 6 * (0..i).filter(|&k| has(k)).count();
        if at + 6 > pose.len() { return Err("too short".into()); }
        Ok(at)
    };
    let (&arm, above) = way.split_last().ok_or("no bones")?;
    let mut parent = [0.0, 0.0, 0.0, 1.0];
    for &i in above { parent = mul(parent, unpack(&pose[place(i)?..])); }
    let at = place(arm)?;
    let (s, c) = (-80f32).to_radians().sin_cos();
    let up = mul([0.0, s, 0.0, c], mul(parent, unpack(&pose[at..])));
    let mut out = pose.to_vec();
    pack(mul([-parent[0], -parent[1], -parent[2], parent[3]], up), &mut out[at..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn turned(q: Quat, v: [f32; 3]) -> [f32; 3] { let t = mul(mul(q, [v[0], v[1], v[2], 0.0]), [-q[0], -q[1], -q[2], q[3]]); [t[0], t[1], t[2]] }
    #[test]
    fn a_hanging_arm_goes_up_whatever_the_bones_above_do() {
        // six bones, 4 not sent; the way: 0, 2, 3, 5. The arm's bone lies along its own x, as a person's does
        let unit = |q: Quat| { let n = q.iter().map(|v| v * v).sum::<f32>().sqrt(); q.map(|v| v / n) };
        let above = [unit([0.1, 0.0, 0.3, 1.0]), unit([0.0, -0.4, 0.2, 1.0]), unit([0.5, 0.1, 0.0, -1.0])];
        let p = above.iter().fold([0.0, 0.0, 0.0, 1.0], |a, &b| mul(a, b));
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let hangs = [0.0, half, 0.0, half]; // x to -z
        assert!(turned(hangs, [1.0, 0.0, 0.0])[2] < -0.99);
        let arm = mul([-p[0], -p[1], -p[2], p[3]], hangs);
        let mut b = b"SXR2\0\0\0\0\0\0\0\0\x06\0\0\0\0\0\x2f".to_vec();
        for (i, q) in [above[0], [0.0, 0.0, 0.0, 1.0], above[1], above[2], arm].into_iter().enumerate() { let mut t = [0, 0, 0, 0, 0, (i as u8 & 1) << 7]; pack(q, &mut t); b.extend(t); }
        b.push(0);
        let o = arm_up(&b, &[0, 2, 3, 5]).unwrap();
        let at = 19 + 4 * 6;
        assert!(o.len() == b.len() && o[..at] == b[..at] && o[at + 6..] == b[at + 6..] && o[at + 5] >> 7 == b[at + 5] >> 7);
        let d = turned(mul(p, unpack(&o[at..])), [1.0, 0.0, 0.0]);
        assert!((d[0] - 0.342).abs() < 0.01 && d[1].abs() < 0.01 && (d[2] - 0.940).abs() < 0.01, "{d:?}");
        for (way, cut) in [(&[0, 4][..], b.len()), (&[0, 9], b.len()), (&[], b.len()), (&[0, 5], 30), (&[0, 5], 10)] { assert!(arm_up(&b[..cut], way).is_err()); }
    }
}
