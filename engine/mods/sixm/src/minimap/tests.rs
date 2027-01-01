use super::*;

/// The statics are the process's: one test at a time.
static TURN: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

/// A checked minimap of `grid` tiles, `side` pixels each, tile n all of brightness 20 n + 10.
fn checked(bounds: [[f64; 2]; 2], grid: [u32; 2], side: u32) -> Checked {
    let text =
        serde_json::json!({"version": 1, "picture": "maps/a.png", "bounds": bounds, "tiles": grid})
            .to_string();
    let pngs = (0..grid[0] * grid[1])
        .map(|n| {
            let mut out = Vec::new();
            let mut e = png::Encoder::new(&mut out, side, side);
            e.set_color(png::ColorType::Grayscale);
            let mut w = e.write_header().unwrap();
            w.write_image_data(&vec![n as u8 * 20 + 10; (side * side) as usize])
                .unwrap();
            w.finish().unwrap();
            out
        })
        .collect();
    sixm_script::minimap::check(sixm_script::minimap::parse(&text).unwrap(), pngs).unwrap()
}

const HERE: [[f64; 2]; 2] = [[-100.0, -100.0], [100.0, 100.0]];

/// Runs the worker until there is nothing left for it, handing every picture over.
fn settled(s: &mut State) -> TexturesDelta {
    let mut all = TexturesDelta::default();
    for _ in 0..2000 {
        s.work();
        s.hand_over(&mut all);
        if s.worker.is_none() && s.sets.is_empty() && s.frees.is_empty() && s.atlas_next.is_none() {
            return all;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("the worker never ended");
}

#[test]
fn the_minimap_the_player_is_on_counts_and_stays() {
    let b = |x0: f32, x1: f32| Bounds {
        low: [x0, 0.0],
        high: [x1, 100.0],
    };
    let maps = [
        ("a", b(0.0, 100.0)),
        ("b", b(50.0, 150.0)),
        ("c", b(1000.0, 1100.0)),
    ];
    let at = |now, x| choose(maps.into_iter(), now, [x, 50.0]);
    assert_eq!(at(None, 75.0), Some("a"));
    assert_eq!(at(Some("b"), 75.0), Some("b"), "on both: the one there was");
    assert_eq!(at(Some("a"), 120.0), Some("b"));
    assert_eq!(at(None, 800.0), Some("c"), "made ready before they come");
    assert_eq!(at(Some("b"), 200.0), Some("b"));
    assert_eq!(at(Some("c"), 600.0), None);
}

#[test]
fn a_click_sets_the_waypoint_and_on_it_takes_it_off() {
    let bounds = Bounds::of(HERE);
    let view = View {
        centre: [0.0, 0.0],
        at: [500.0, 300.0],
        scale: 2.0,
        turn: 0.0,
    };
    assert_eq!(
        clicked(view, &bounds, None, [520.0, 280.0]),
        Some(Ask::Waypoint(Some([10.0, 10.0])))
    );
    assert_eq!(
        clicked(view, &bounds, Some([10.0, 10.0]), [522.0, 281.0]),
        Some(Ask::Waypoint(None))
    );
    assert_eq!(
        clicked(view, &bounds, Some([10.0, 10.0]), [560.0, 280.0]),
        Some(Ask::Waypoint(Some([30.0, 10.0])))
    );
    assert_eq!(
        clicked(view, &bounds, None, [500.0, 900.0]),
        None,
        "beyond the picture"
    );
}

#[test]
fn its_pictures_are_made_shown_and_let_go() {
    let _turn = turn();
    let mut s = State::new();
    s.put("town", checked(HERE, [2, 1], 16));
    assert!(ANY.load(Ordering::Acquire));
    s.settle([0.0, 0.0]);
    assert!(!s.ready(), "not before the painter has all of it");
    let mut first = settled(&mut s);
    assert!(s.ready());
    // Two tiles and the atlas; no small picture of so small a one.
    assert_eq!((first.set.len(), first.free.len()), (3, 0));
    let shown = s.active.as_ref().unwrap().pictures.clone().unwrap();
    assert_eq!((shown.tiles.len(), shown.small), (2, None));
    assert!(first.set.contains_key(&shown.atlas));

    // Far away it is let go, and made again under new names on the way back.
    s.settle([0.0, 5000.0]);
    assert!(s.active.is_none() && !s.ready());
    let mut gone = settled(&mut s);
    assert!(shown.tiles.iter().all(|t| gone.free.contains(t)) && gone.set.is_empty());
    s.settle([0.0, 200.0]);
    let mut again = settled(&mut s);
    assert!(s.ready() && shown.tiles.iter().all(|t| !again.set.contains_key(t)));

    // The resource stops: everything of it goes, the atlas too.
    CORNER.store(true, Ordering::Release);
    BIG.store(true, Ordering::Release);
    s.take("town");
    assert!(
        ![&ANY, &CORNER, &BIG]
            .iter()
            .any(|f| f.load(Ordering::Acquire))
    );
    let mut end = settled(&mut s);
    assert_eq!((end.free.len(), end.set.len()), (3, 0));
    assert!(needs_frame(), "a frame more, for the painter to let go");
    assert!(s.active.is_none() && s.atlas.is_none() && s.maps.is_empty());
    for d in [&mut first, &mut gone, &mut again, &mut end] {
        d.clear();
    }
    LINGER.store(0, Ordering::Release);
}

#[test]
fn what_the_worker_made_for_a_stopped_resource_is_dropped() {
    let _turn = turn();
    let mut s = State::new();
    s.put("old", checked(HERE, [1, 1], 16));
    s.settle([0.0, 0.0]);
    s.work(); // its pictures are being made
    s.put("new", checked(HERE, [2, 2], 16));
    s.take("old");
    s.settle([0.0, 0.0]);
    let mut d = settled(&mut s);
    assert_eq!(s.active.as_ref().unwrap().owner, "new");
    assert_eq!(
        s.active
            .as_ref()
            .unwrap()
            .pictures
            .as_ref()
            .unwrap()
            .tiles
            .len(),
        4
    );
    assert_eq!(d.set.len(), 5, "nothing of the old one reached the painter");
    d.clear();
    // One that stops while its pictures wait for the painter: neither set nor freed there.
    let mut s = State::new();
    s.put("a", checked(HERE, [1, 1], 16));
    s.settle([0.0, 0.0]);
    while s.active.as_ref().unwrap().pictures.is_none() {
        s.work();
    }
    s.take("a");
    if let Some(w) = s.worker.take() {
        let made = w.join().unwrap();
        s.made(made);
    }
    assert!(s.sets.is_empty() && s.frees.is_empty());
    s.waiting();
    LINGER.store(0, Ordering::Release);
}

#[test]
fn a_new_icon_does_not_make_the_map_blink() {
    let _turn = turn();
    let mut s = State::new();
    s.put("a", checked(HERE, [1, 1], 16));
    s.settle([0.0, 0.0]);
    settled(&mut s).clear();
    let atlas = |s: &State| s.active.as_ref().unwrap().pictures.as_ref().unwrap().atlas;
    let old = atlas(&s);
    let image = ColorImage::filled(paint::ATLAS, Color32::WHITE);
    s.tokens = vec![5];
    s.made(Made::Atlas(vec![5], image));
    assert!(
        s.ready() && atlas(&s) == old,
        "the old one until the painter has the new one"
    );
    let mut d = TexturesDelta::default();
    s.hand_over(&mut d);
    assert!(d.free.is_empty());
    s.work();
    assert!(s.ready() && atlas(&s) != old);
    s.hand_over(&mut d);
    assert!(d.free.contains(&old));
    d.clear();
    s.take("a");
    settled(&mut s).clear();
    LINGER.store(0, Ordering::Release);
}

/// The small picture keeps each tile in its place.
#[test]
fn a_large_picture_is_made_small_whole() {
    let map = checked(HERE, [4, 2], 512);
    let (tiles, small) = pictures(&map, &AtomicBool::new(false)).unwrap();
    let small = small.unwrap();
    assert_eq!((tiles.len(), small.resolution()), (8, [1024, 512]));
    let at = |x: usize, y: usize| small.pixels()[y * 1024 + x].r();
    assert_eq!(
        [at(10, 10), at(1000, 10), at(10, 500), at(1000, 500)],
        [10, 70, 90, 150]
    );
    assert!(
        pictures(&checked(HERE, [1, 1], 1024), &AtomicBool::new(false))
            .unwrap()
            .1
            .is_none()
    );
    assert!(
        pictures(&map, &AtomicBool::new(true)).is_err(),
        "stops when NextM unloads"
    );
}

#[test]
fn the_corner_lies_where_the_games_does_whatever_the_interfaces_size() {
    let _turn = turn();
    let mut s = State::new();
    s.put("a", checked(HERE, [1, 1], 64));
    s.settle([0.0, 0.0]);
    settled(&mut s).clear();
    s.me = Some((Vector3::new(0.0, 0.0, 30.0), 0.5));
    s.wide = 170.0;
    s.blips = vec![marks::player([10.0, 10.0])];
    let mut ends = Vec::new();
    for points in [1.0f32, 1.333, 2.5] {
        let mut out = Vec::new();
        s.corner((2560, 1440), points, &mut out);
        assert!(!out.is_empty() && out.iter().all(|p| p.clip_rect.is_finite()));
        let Primitive::Mesh(field) = &out[0].primitive else {
            panic!()
        };
        let b = field.calc_bounds();
        ends.push([b.min.x, b.min.y, b.max.x, b.max.y].map(|v| (v * points).round()));
    }
    assert!(ends.iter().all(|e| *e == ends[0]), "{ends:?}");
    assert_eq!(ends[0], [42.0, 1178.0, 445.0, 1402.0]);
    s.take("a");
    settled(&mut s).clear();
    LINGER.store(0, Ordering::Release);
}

/// With no tick (the player left, or the scripts rest) nothing of it stays on the screen.
#[test]
fn a_map_nobody_ticks_goes() {
    let _turn = turn();
    CORNER.store(true, Ordering::Release);
    BIG.store(true, Ordering::Release);
    let _ = ms(); // the clock starts
    std::thread::sleep(Duration::from_millis(1100));
    TICKED.store(ms(), Ordering::Release);
    assert!(corner_shown() && big_open());
    TICKED.store(ms() - 1001, Ordering::Release);
    assert!(!corner_shown() && !big_open());
    assert!(!CORNER.load(Ordering::Acquire), "for good");
}

#[test]
fn a_scripts_blips_are_kept_by_their_handles() {
    let _turn = turn();
    let of = |h: i32| SCRIPTS.lock().unwrap().get(&h).copied();
    script_blip(-7, Some([1.0, 2.0]));
    script_blip(-7, Some([3.0, 4.0]));
    assert_eq!(of(-7), Some([3.0, 4.0]));
    script_blip(-7, None);
    assert_eq!(of(-7), None);
}
