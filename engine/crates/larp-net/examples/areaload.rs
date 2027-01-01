//! What a big map's area resources cost a player, without a game: clients that take the areas near
//! them as a game does (`mods/sixm/src/area_reach.rs`: within the area's reach of 300 to 600 m,
//! nearest first, eight asked for at once, let go 200 m past that) and drive along a route.
//!
//!     cargo run --release -p larp-net --example areaload -- SERVER [--clients 32] [--check town.check.json]
//!         [--route loop] [--at X,Y] [--to X,Y] [--speed 40] [--seconds 60] [--areas N] [--plain]
//!
//! `--check` drives a route of `tools/make_test_town.py`'s check file; `--at` and `--to` a straight
//! line; neither: every client stands at 0,0. `--areas N` waits until every client knows N areas.
//! `--plain` asks as a game from before compact parts does. It prints the join, the list of areas, what each client fetched on arrival and per km, and how
//! long an area whose box is within 150 m of the player was still missing. With one client also
//! what that was on the line: the files packed again, as the server sent them.
use larp_net::client::{Client, Event, OFFER_AREA_MAPS, OFFER_COMPACT_PARTS, OFFER_SHARED_PICTURES, OFFER_UNCAPPED_CONTENT};
use larp_net::proto::ResourceRef;
use larp_net::{Identity, PlayerState};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

const ASKING: usize = 8;

struct Options {
    addr: String,
    route: Vec<[f32; 2]>,
    speed: f32,
    seconds: f32,
    areas: usize,
    line: bool,
}

#[derive(Default, Debug, Clone)]
struct Seen {
    joined: f32,
    listed: usize,
    list_bytes: usize,
    learnt: f32,
    known: usize,
    arrival_areas: usize,
    arrival_bytes: usize,
    arrival: f32,
    first_near: f32,
    drive_bytes: usize,
    drive_areas: usize,
    line: [usize; 2],
    pictures: usize,
    again: usize,
    km: f32,
    late: f32,
    late_most: f32,
    error: String,
}

fn number(a: &[String], name: &str, or: f32) -> f32 {
    text(a, name).map_or(or, |v| v.parse().unwrap_or_else(|_| panic!("{name}: a number")))
}

fn text(a: &[String], name: &str) -> Option<String> {
    a.iter().position(|v| v == name).and_then(|i| a.get(i + 1)).cloned()
}

fn point(t: &str) -> [f32; 2] {
    let v: Vec<f32> = t.split(',').filter_map(|v| v.trim().parse().ok()).collect();
    [v[0], v[1]]
}

fn away(r: &ResourceRef, at: [f32; 2]) -> f32 {
    let [lx, ly, hx, hy] = r.area.unwrap_or_default().map(|v| v as f32);
    let (dx, dy) = ((lx - at[0]).max(at[0] - hx).max(0.0), (ly - at[1]).max(at[1] - hy).max(0.0));
    dx.hypot(dy)
}

/// Where `d` metres along the route is.
fn along(route: &[[f32; 2]], mut d: f32) -> [f32; 2] {
    for w in route.windows(2) {
        let n = (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
        if d <= n && n > 0.0 {
            return [w[0][0] + (w[1][0] - w[0][0]) * d / n, w[0][1] + (w[1][1] - w[0][1]) * d / n];
        }
        d -= n;
    }
    *route.last().unwrap()
}

/// The shared pictures a part's models wear and its files don't hold: its compact sidecars name
/// them. (A game's own reader is `sixm_script::compact::head`.)
fn pictures_of(b: &larp_net::proto::Bundle) -> BTreeSet<String> {
    use base64::Engine as _;
    use std::io::Read;
    let named = b.files.iter().filter(|(p, _)| p.starts_with(".sixm-model-pictures/")).filter_map(|(_, text)| {
        let packed = base64::engine::general_purpose::STANDARD.decode(text.strip_prefix("SXB1")?).ok()?;
        let mut z = flate2::read::ZlibDecoder::new(packed.get(4..)?);
        let mut n = [0; 4];
        z.read_exact(&mut n).ok()?;
        let mut head = Vec::new();
        z.take(u64::from(u32::from_le_bytes(n))).read_to_end(&mut head).ok()?;
        Some(serde_json::from_slice::<serde_json::Value>(&head).ok()?.get("picture")?.as_str()?.to_owned())
    });
    named.filter(|d| !b.files.contains_key(&format!(".sixm-model-pictures/p/{d}.b64"))).collect()
}

struct Areas {
    known: BTreeMap<String, ResourceRef>,
    held: BTreeSet<String>,
    asked: BTreeMap<String, Instant>,
    had: BTreeSet<String>,
}

impl Areas {
    fn learn(&mut self, r: ResourceRef) -> usize {
        let n = serde_json::to_vec(&r).map_or(0, |v| v.len());
        if r.area.is_some() {
            self.known.insert(r.name.clone(), r);
        }
        n
    }

    /// Lets go of what is far and asks for what is near; whether every area within reach is here.
    fn reach(&mut self, c: &Client, at: [f32; 2]) -> bool {
        let known = &self.known;
        let reach = |r: &ResourceRef| f32::from(r.reach.unwrap_or(0)).clamp(300.0, 600.0);
        self.held.retain(|n| known.get(n).is_some_and(|r| away(r, at) <= reach(r) + 200.0));
        self.asked.retain(|_, t| t.elapsed() < Duration::from_secs(30));
        let mut missing: Vec<(f32, &String)> = known.values().map(|r| (away(r, at), r)).filter(|(d, r)| *d <= reach(r) && !self.held.contains(&r.name))
            .map(|(d, r)| (d, &r.name)).collect();
        missing.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, n) in &missing {
            if self.asked.len() >= ASKING {
                break;
            }
            if !self.asked.contains_key(*n) {
                self.asked.insert((*n).clone(), Instant::now());
                c.fetch(n);
            }
        }
        missing.is_empty()
    }
}

fn drive(o: &Options, i: usize) -> Seen {
    let (mut s, begun) = (Seen::default(), Instant::now());
    let since = || begun.elapsed().as_secs_f32();
    let c = match Client::connect_game_with_model_keys(&o.addr, &format!("Load {i}"), Identity::generate().unwrap(), None, Some(larp_net::BUILD), false,
        std::env::temp_dir().join(format!("areaload-{}-{i}", std::process::id())), true) {
        Ok(c) => c,
        Err(e) => return Seen { error: e.to_string(), ..s },
    };
    let mut a = Areas { known: BTreeMap::new(), held: BTreeSet::new(), asked: BTreeMap::new(), had: BTreeSet::new() };
    let total: f32 = o.route.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum();
    let mut worn = BTreeSet::new();
    let (mut seq, mut off, mut chosen, mut missing) = (0u32, None::<Instant>, Instant::now(), None::<Instant>);
    loop {
        let d = off.map_or(0.0, |t| (t.elapsed().as_secs_f32() * o.speed).min(total));
        let at = along(&o.route, d);
        for e in c.events() {
            match e {
                Event::Resources(r) => {
                    s.joined = since();
                    s.listed = r.len();
                    s.list_bytes += r.into_iter().map(|r| a.learn(r)).sum::<usize>();
                }
                Event::Started(r) => s.list_bytes += a.learn(r),
                Event::Bundle(b) => {
                    let n = b.size();
                    if o.line {
                        s.line[usize::from(off.is_some())] += serde_json::to_vec(&b).ok().and_then(|v| larp_net::proto::pack(&v).ok()).map_or(n, |v| v.len());
                    }
                    if b.name.starts_with(larp_net::server::PICTURE) {
                        s.pictures += 1;
                        if off.is_none() { s.arrival_bytes += n } else { s.drive_bytes += n }
                        continue;
                    }
                    for d in pictures_of(&b) {
                        if worn.insert(d.clone()) {
                            c.fetch(&format!("{}{d}", larp_net::server::PICTURE));
                        }
                    }
                    if a.asked.remove(&b.name).is_some() {
                        s.again += usize::from(!a.had.insert(b.name.clone()));
                        a.held.insert(b.name);
                        if off.is_none() {
                            (s.arrival_areas, s.arrival_bytes) = (s.arrival_areas + 1, s.arrival_bytes + n);
                        } else {
                            (s.drive_areas, s.drive_bytes) = (s.drive_areas + 1, s.drive_bytes + n);
                        }
                    }
                }
                Event::Refused(r) => return Seen { error: r, ..s },
                _ => {}
            }
        }
        if s.learnt == 0.0 && s.joined > 0.0 && a.known.len() >= o.areas {
            s.learnt = since();
        }
        if s.learnt > 0.0 {
            let near_missing = a.known.values().any(|r| away(r, at) <= 150.0 && !a.held.contains(&r.name));
            if off.is_none() && s.first_near == 0.0 && !near_missing {
                s.first_near = since();
            }
            if off.is_some() {
                if near_missing {
                    let t = *missing.get_or_insert_with(Instant::now);
                    s.late_most = s.late_most.max(t.elapsed().as_secs_f32());
                } else if let Some(t) = missing.take() {
                    s.late += t.elapsed().as_secs_f32();
                }
            }
            if chosen.elapsed() >= Duration::from_millis(if off.is_some() { 1000 } else { 50 }) || !a.asked.is_empty() {
                chosen = Instant::now();
                if a.reach(&c, at) && off.is_none() {
                    s.arrival = since();
                    off = Some(Instant::now());
                }
            }
        }
        seq += 1;
        c.send_state(PlayerState { pos: [at[0], at[1], 10.0], health: 200, seq, time: begun.elapsed().as_millis() as u32, ..Default::default() });
        if since() > 600.0 || off.is_some_and(|t| t.elapsed().as_secs_f32() >= o.seconds) || off.is_some() && total > 0.0 && d >= total {
            s.known = a.known.len();
            s.km = d / 1000.0;
            return s;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    for offer in [&OFFER_AREA_MAPS, &OFFER_SHARED_PICTURES, &OFFER_UNCAPPED_CONTENT] {
        offer.store(true, Relaxed);
    }
    OFFER_COMPACT_PARTS.store(!a.iter().any(|v| v == "--plain"), Relaxed);
    let route = match text(&a, "--check") {
        Some(f) => {
            let v: serde_json::Value = serde_json::from_slice(&std::fs::read(f).expect("the check file")).expect("the check file's JSON");
            let name = text(&a, "--route").unwrap_or_else(|| "loop".into());
            v[&name].as_array().expect("that route").iter().map(|p| [p[0].as_f64().unwrap() as f32, p[1].as_f64().unwrap() as f32]).collect()
        }
        None => {
            let at = text(&a, "--at").map_or([0.0; 2], |t| point(&t));
            vec![at, text(&a, "--to").map_or(at, |t| point(&t))]
        }
    };
    let o = Options { addr: a.first().expect("a server's address").clone(), route, speed: number(&a, "--speed", 40.0),
        seconds: number(&a, "--seconds", 60.0), areas: number(&a, "--areas", 1.0) as usize,
        line: number(&a, "--clients", 1.0) as usize == 1 };
    let clients = number(&a, "--clients", 1.0) as usize;
    let seen: Vec<Seen> = std::thread::scope(|scope| {
        let all: Vec<_> = (0..clients).map(|i| { let o = &o; scope.spawn(move || drive(o, i)) }).collect();
        all.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let failed: Vec<&Seen> = seen.iter().filter(|s| !s.error.is_empty()).collect();
    println!("clients {clients}, refused {}{}", failed.len(), failed.first().map_or(String::new(), |s| format!(" ({})", s.error)));
    let row = |what: &str, f: &dyn Fn(&Seen) -> f32| {
        let mut v: Vec<f32> = seen.iter().filter(|s| s.error.is_empty()).map(f).collect();
        v.sort_by(f32::total_cmp);
        if let Some(most) = v.last() {
            println!("{what:<44} middle {:>10.2}  most {most:>10.2}", v[v.len() / 2]);
        }
    };
    row("joined, s", &|s| s.joined);
    row("areas and others in the join message", &|s| s.listed as f32);
    row("areas known", &|s| s.known as f32);
    row("bytes of the list, KiB", &|s| s.list_bytes as f32 / 1024.0);
    row("whole list learnt, s", &|s| s.learnt);
    row("nothing missing within 150 m, s", &|s| s.first_near);
    row("everything in reach here, s", &|s| s.arrival);
    row("areas fetched on arrival", &|s| s.arrival_areas as f32);
    row("fetched on arrival, MiB", &|s| s.arrival_bytes as f32 / 1048576.0);
    row("driven, km", &|s| s.km);
    row("fetched per km, MiB", &|s| s.drive_bytes as f32 / 1048576.0 / s.km.max(0.001));
    if o.line {
        row("on the line on arrival, MiB", &|s| s.line[0] as f32 / 1048576.0);
        row("on the line per km, MiB", &|s| s.line[1] as f32 / 1048576.0 / s.km.max(0.001));
    }
    row("shared pictures fetched", &|s| s.pictures as f32);
    row("areas fetched while driving", &|s| s.drive_areas as f32);
    row("of them fetched before (again)", &|s| s.again as f32);
    row("an area within 150 m missing, s in all", &|s| s.late);
    row("the longest of those, s", &|s| s.late_most);
}
