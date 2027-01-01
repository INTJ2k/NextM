//! A resource's own minimap (`minimap = "maps/x.minimap.json"`): on a server with another map,
//! the minimap in the corner and the big map show that map's picture, with the player, the other
//! players, the scripts' marks, blips and numbers, the waypoint and the way to it.
//!
//! FasterMP draws it itself, over the game's own minimap, which is hidden meanwhile
//! ([`radar`]). The other way, our picture inside the game's own map, was not taken: that map is
//! drawn by effects and streamed picture tiles of the game's own with fixed extents, fog and road
//! lines, and no checked way into them is known; a drawn one can be tested without the game and
//! is the same on every runner.
//!
//! It shows only while the player is inside the picture's bounds, and only while the game's own
//! would show. The game's map is untouched everywhere else, and comes back when the resource
//! stops or the player leaves.

mod marks;
mod paint;
mod radar;
mod view;

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Mod, Vector3, game, natives as n, pad, vk};
use sixm_egui::egui::epaint::{ClippedPrimitive, ImageDelta, Mesh, Primitive};
use sixm_egui::egui::{self, Color32, ColorImage, TextureId, TextureOptions, TexturesDelta};
use sixm_script::minimap::Checked;

use marks::Blip;
use paint::{Number, Pictures, Scene, Scratch};
use view::{Area, Big, Bounds, P, View};

/// The longest side of the small picture for a map far out.
const SMALL: usize = 1024;
/// How near the picture the player is, in metres, when it is made ready (and kept).
const NEAR: f32 = 300.0;
/// Two presses of the map's key within this are one.
const AGAIN: Duration = Duration::from_millis(300);
/// The first of the texture numbers used here, out of the way of egui's own. Never used twice: a
/// change that frees one and one that sets one may reach the painter together.
const TEXTURES: u64 = 0x5159_0000;

/// Whether a running resource has a minimap: everything here rests while none has.
static ANY: AtomicBool = AtomicBool::new(false);
static CORNER: AtomicBool = AtomicBool::new(false);
static BIG: AtomicBool = AtomicBool::new(false);
/// The corner map moved since it was last drawn.
static NEW: AtomicBool = AtomicBool::new(false);
/// Textures to hand to the painter, and frames still to be drawn so that it takes them.
static WAITING: AtomicUsize = AtomicUsize::new(0);
static LINGER: AtomicU32 = AtomicU32::new(0);
/// When [`tick`] last ran, in ms: with no tick there is no map either.
static TICKED: AtomicU64 = AtomicU64::new(0);
/// The FiveM scripts' blips, by the game's handles.
static SCRIPTS: Mutex<BTreeMap<i32, P>> = Mutex::new(BTreeMap::new());

fn ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// The minimap whose bounds count now.
struct Active {
    owner: String,
    map: Arc<Checked>,
    bounds: Bounds,
    /// Tells its pictures from an earlier one's that the worker still makes.
    generation: u64,
    asked: bool,
    /// Once all of them are made.
    pictures: Option<Pictures>,
    /// Why it can't be shown: said once, the game's own map stays.
    failed: bool,
}

/// What the worker made.
enum Made {
    /// The tiles, and after them the small picture if there is one.
    Pictures(u64, Result<(Vec<ColorImage>, Option<ColorImage>), String>),
    Atlas(Vec<u64>, ColorImage),
}

struct State {
    maps: BTreeMap<String, Arc<Checked>>,
    active: Option<Active>,
    generation: u64,
    /// The icons in the atlas, by their handles' numbers, and its texture.
    atlas: Option<(Vec<u64>, TextureId)>,
    /// The next one, until the painter has it.
    atlas_next: Option<(Vec<u64>, TextureId)>,
    tokens: Vec<u64>,
    worker: Option<JoinHandle<Made>>,
    stop: Arc<AtomicBool>,
    next_texture: u64,
    sets: VecDeque<(TextureId, ColorImage)>,
    frees: Vec<TextureId>,
    /// The player: where they are and the way they look.
    me: Option<(Vector3, f32)>,
    /// The way the camera looks: up on the corner map.
    turn: f32,
    vehicle: bool,
    /// How many metres the corner map is wide now.
    wide: f32,
    /// The console's own width, to compare with the game's.
    wide_asked: Option<f32>,
    blips: Vec<Blip>,
    /// Names on the big map; only while it is open.
    labels: Vec<(P, String, bool)>,
    numbers: Vec<Number>,
    number_labels: Vec<String>,
    numbers_seen: Option<u64>,
    route: Vec<P>,
    waypoint: Option<P>,
    waypoint_read: Option<Instant>,
    big: Option<Big>,
    big_area: Area,
    big_since: Option<Instant>,
    pad_used: bool,
    keep: Scratch,
    meshes: Vec<Mesh>,
    last: Option<Instant>,
    /// Between the last two ticks.
    seconds: f32,
    slot: usize,
    notes: Vec<String>,
    /// What a tick and a drawn frame took, in microseconds, smoothed.
    cost: [f32; 2],
}

impl State {
    fn new() -> Self {
        let empty = Area {
            low: [0.0; 2],
            high: [1.0; 2],
        };
        Self {
            maps: BTreeMap::new(),
            active: None,
            generation: 0,
            atlas: None,
            atlas_next: None,
            tokens: Vec::new(),
            worker: None,
            stop: Arc::default(),
            next_texture: TEXTURES,
            sets: VecDeque::new(),
            frees: Vec::new(),
            me: None,
            turn: 0.0,
            vehicle: false,
            wide: 0.0,
            wide_asked: None,
            blips: Vec::new(),
            labels: Vec::new(),
            numbers: Vec::new(),
            number_labels: Vec::new(),
            numbers_seen: None,
            route: Vec::new(),
            waypoint: None,
            waypoint_read: None,
            big: None,
            big_area: empty,
            big_since: None,
            pad_used: false,
            keep: Scratch::default(),
            meshes: Vec::new(),
            last: None,
            seconds: 0.0,
            slot: radar::COMPONENT,
            notes: Vec::new(),
            cost: [0.0; 2],
        }
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(lock().get_or_insert_with(State::new))
}

// ---- resources come and go ---------------------------------------------------

/// Takes the minimap in a started resource's bundle, if it has one. Checked again here: the
/// server's word is not taken for its content.
/// `read`: [`sixm_script::minimap::from_bundle`] of its files.
pub(crate) fn load(m: &Mod, owner: &str, read: Result<Option<Checked>, String>) {
    match read {
        Ok(None) => release(owner),
        Ok(Some(map)) => {
            m.log(&format!(
                "minimap: {owner}'s: {} pictures of {}x{}, {:?}",
                map.pngs.len(),
                map.size[0],
                map.size[1],
                map.map.bounds
            ));
            with(|s| s.put(owner, map));
        }
        Err(e) => {
            release(owner);
            m.log(&format!("minimap: [{owner}] not used: {e}"));
        }
    }
}

/// `owner` stops: its minimap goes, and the game's own comes back.
pub(crate) fn release(owner: &str) {
    if ANY.load(Ordering::Acquire) {
        with(|s| s.take(owner));
    }
}

/// Every resource's, as they all stop.
pub(crate) fn release_all() {
    if ANY.load(Ordering::Acquire) {
        with(|s| {
            let owners: Vec<String> = s.maps.keys().cloned().collect();
            owners.iter().for_each(|o| s.take(o));
        });
    }
}

/// FasterMP unloads: the game's own minimap back, the worker ended and joined.
pub(crate) fn unload() {
    release_all();
    hide();
    let worker = lock().as_mut().and_then(|s| {
        s.stop.store(true, Ordering::Release);
        s.worker.take()
    });
    if let Some(worker) = worker {
        let _ = worker.join();
    }
    *lock() = None;
}

/// Nothing of ours on the screen, and the game's own back.
fn hide() {
    CORNER.store(false, Ordering::Release);
    BIG.store(false, Ordering::Release);
    radar::give_back();
}

/// A FiveM script's blip, by the game's handle: where it is now, or gone. A blip is on the map as
/// long as its script wants it, so these are kept with or without a minimap.
pub(crate) fn script_blip(handle: i32, at: Option<P>) {
    let mut held = SCRIPTS.lock().unwrap_or_else(|e| e.into_inner());
    match at {
        Some(at) => held.insert(handle, at),
        None => held.remove(&handle),
    };
}

impl State {
    fn put(&mut self, owner: &str, map: Checked) {
        self.take(owner);
        self.maps.insert(owner.to_owned(), Arc::new(map));
        ANY.store(true, Ordering::Release);
    }

    fn take(&mut self, owner: &str) {
        if self.maps.remove(owner).is_none() {
            return;
        }
        if self.active.as_ref().is_some_and(|a| a.owner == owner) {
            self.leave();
        }
        if self.maps.is_empty() {
            for (_, id) in [self.atlas.take(), self.atlas_next.take()]
                .into_iter()
                .flatten()
            {
                self.free(id);
            }
            // The lists too: nothing is kept for a map that may never come again.
            self.numbers = Vec::new();
            self.number_labels = Vec::new();
            self.numbers_seen = None;
            self.blips = Vec::new();
            self.labels = Vec::new();
            self.route = Vec::new();
            self.waypoint = None;
            ANY.store(false, Ordering::Release);
        }
    }

    /// The active one no longer counts.
    fn leave(&mut self) {
        hide();
        self.wide = 0.0;
        if let Some(p) = self.active.take().and_then(|a| a.pictures) {
            p.tiles
                .into_iter()
                .chain(p.small)
                .for_each(|id| self.free(id));
        }
    }

    // ---- textures

    fn set(&mut self, image: ColorImage) -> TextureId {
        let id = TextureId::User(self.next_texture);
        self.next_texture += 1;
        self.sets.push_back((id, image));
        self.waiting();
        id
    }

    fn free(&mut self, id: TextureId) {
        let had = self.sets.len();
        self.sets.retain(|(i, _)| *i != id);
        // One the painter never saw needs no freeing.
        if self.sets.len() == had {
            self.frees.push(id);
        }
        self.waiting();
    }

    fn waiting(&self) {
        WAITING.store(self.sets.len() + self.frees.len(), Ordering::Release);
        LINGER.store(30, Ordering::Release);
    }

    /// One picture a frame, so that no frame carries all of a large map to the graphics card.
    fn hand_over(&mut self, out: &mut TexturesDelta) {
        if self.sets.is_empty() && self.frees.is_empty() {
            return;
        }
        if let Some((id, image)) = self.sets.pop_front() {
            out.push(id, ImageDelta::full(image, TextureOptions::LINEAR));
        }
        self.frees.drain(..).for_each(|id| out.free(id));
        self.waiting();
    }

    // ---- the worker

    /// Takes what the worker made and gives it the next thing to make.
    fn work(&mut self) {
        if let Some(worker) = self.worker.take_if(|w| w.is_finished()) {
            match worker.join() {
                Ok(made) => self.made(made),
                Err(_) => self.fail("its pictures could not be made"),
            }
        }
        if let Some(next) = self
            .atlas_next
            .take_if(|(_, id)| !self.sets.iter().any(|(i, _)| i == id))
        {
            self.use_atlas(next);
        }
        if self.worker.is_some() {
            return;
        }
        let stop = Arc::clone(&self.stop);
        let job: Box<dyn FnOnce() -> Made + Send> = match &mut self.active {
            Some(a) if !a.asked && !a.failed => {
                a.asked = true;
                let (generation, map) = (a.generation, Arc::clone(&a.map));
                Box::new(move || Made::Pictures(generation, pictures(&map, &stop)))
            }
            Some(_)
                if self.atlas_next.is_none()
                    && self
                        .atlas
                        .as_ref()
                        .is_none_or(|(had, _)| *had != self.tokens) =>
            {
                let icons = crate::map_icons::pictures();
                // The list it is made from is the one it is compared with until the next tick.
                self.tokens = icons.iter().map(|(t, _)| *t).collect();
                Box::new(move || {
                    let white: Vec<Vec<u8>> =
                        icons.iter().map(|(_, png)| paint::icon(png)).collect();
                    let tokens = icons.iter().map(|(t, _)| *t).collect();
                    Made::Atlas(tokens, ColorImage::new(paint::ATLAS, paint::atlas(&white)))
                })
            }
            _ => return,
        };
        self.worker = std::thread::Builder::new()
            .name("minimap".into())
            .spawn(job)
            .ok();
        if self.worker.is_none() {
            self.fail("no thread for its pictures");
        }
    }

    fn made(&mut self, made: Made) {
        match made {
            Made::Atlas(tokens, image) => {
                // With no map left, not wanted any more.
                if self.maps.is_empty() {
                    return;
                }
                let next = (tokens, self.set(image));
                // The one in use stays until the painter has this one: the map never blinks.
                if self.atlas.is_some() {
                    self.atlas_next = Some(next)
                } else {
                    self.use_atlas(next)
                }
            }
            Made::Pictures(generation, result) => {
                // Of one that has gone meanwhile: dropped.
                let Some((bounds, map)) = self
                    .active
                    .as_ref()
                    .filter(|a| a.generation == generation)
                    .map(|a| (a.bounds, Arc::clone(&a.map)))
                else {
                    return;
                };
                match result {
                    Err(e) => self.fail(&e),
                    Ok((tiles, small)) => {
                        let tiles = tiles.into_iter().map(|i| self.set(i)).collect();
                        let small = small.map(|i| self.set(i));
                        // The atlas follows; until then nothing is drawn.
                        let atlas = self
                            .atlas
                            .as_ref()
                            .map_or(TextureId::User(0), |(_, id)| *id);
                        let made = Pictures {
                            bounds,
                            grid: map.map.grid(),
                            size: map.size,
                            tiles,
                            small,
                            atlas,
                        };
                        if let Some(a) = &mut self.active {
                            a.pictures = Some(made);
                        }
                    }
                }
            }
        }
    }

    fn use_atlas(&mut self, next: (Vec<u64>, TextureId)) {
        if let Some(p) = self.active.as_mut().and_then(|a| a.pictures.as_mut()) {
            p.atlas = next.1;
        }
        if let Some((_, old)) = self.atlas.replace(next) {
            self.free(old);
        }
    }

    fn fail(&mut self, why: &str) {
        if let Some(a) = self.active.as_mut().filter(|a| !a.failed) {
            a.failed = true;
            self.notes
                .push(format!("minimap: {}'s is not shown: {why}", a.owner));
        }
    }

    /// Whether all it needs is with the painter.
    fn ready(&self) -> bool {
        let here = self
            .active
            .as_ref()
            .filter(|a| !a.failed)
            .and_then(|a| a.pictures.as_ref());
        self.atlas.is_some()
            && here.is_some_and(|p| {
                let needs =
                    |id: TextureId| p.atlas == id || p.small == Some(id) || p.tiles.contains(&id);
                !self.sets.iter().any(|(id, _)| needs(*id))
            })
    }
}

/// `map`'s tiles as the painter takes them, and the whole of it small where it is large.
fn pictures(
    map: &Checked,
    stop: &AtomicBool,
) -> Result<(Vec<ColorImage>, Option<ColorImage>), String> {
    let [columns, rows] = map.map.grid().map(|v| v as usize);
    let [w, h] = map.size.map(|v| v as usize);
    let longest = (columns * w).max(rows * h);
    // Each tile's part of the small picture; the same whole number for all, so they meet.
    let part = [w, h].map(|side| (side * SMALL / longest).max(1));
    let mut small =
        (longest > SMALL * 3 / 2).then(|| vec![0u8; columns * part[0] * rows * part[1] * 4]);
    let mut tiles = Vec::new();
    for i in 0..map.pngs.len() {
        if stop.load(Ordering::Acquire) {
            return Err("NextM unloads".into());
        }
        let rgba = map.decode(i)?;
        if let Some(small) = &mut small {
            let cut = crate::bc7::resize(w, h, &rgba, part[0], part[1]);
            for y in 0..part[1] {
                let to = ((i / columns * part[1] + y) * columns + i % columns) * part[0] * 4;
                small[to..to + part[0] * 4].copy_from_slice(&cut[y * part[0] * 4..][..part[0] * 4]);
            }
        }
        tiles.push(ColorImage::from_rgba_unmultiplied([w, h], &rgba));
    }
    let small =
        small.map(|s| ColorImage::from_rgba_unmultiplied([columns * part[0], rows * part[1]], &s));
    Ok((tiles, small))
}

/// Which of the minimaps counts at `at`: the one that counted, as long as the player is on it;
/// else the first by name they are on; else the nearest of those within [`NEAR`].
fn choose<'a>(
    maps: impl Iterator<Item = (&'a str, Bounds)>,
    now: Option<&str>,
    at: P,
) -> Option<&'a str> {
    maps.map(|(name, b)| (b.outside(at), Some(name) != now, name))
        .filter(|(away, ..)| *away <= NEAR)
        .min_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| (a.1, a.2).cmp(&(b.1, b.2)))
        })
        .map(|(.., name)| name)
}

/// The way to the waypoint along the server's own roads, when there are any. The road network of
/// a resource (`roads = ...`) comes with a change of its own; with it this is
/// `crate::roads::current_route()`'s points.
fn road_route() -> Option<Vec<[f32; 3]>> {
    crate::roads::current_route().map(|r| r.points.to_vec())
}

// ---- every tick --------------------------------------------------------------

/// What the scripts and the server have on the map now.
pub(crate) struct Feed<'a> {
    pub view: Option<&'a larp_net::View>,
    /// Whether the other players are on the map (`playerblips.enable`).
    pub players: bool,
    pub race: &'a [crate::race::Mark],
    pub marks: &'a [crate::race::Mark],
    pub numbers: &'a crate::map_numbers::Wanted,
    /// The console, a menu, a page or a box has the keys.
    pub busy: bool,
}

/// What a tick asks of the game once the state is let go.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ask {
    Waypoint(Option<P>),
}

pub(crate) fn tick(m: &Mod, feed: &Feed) {
    if !ANY.load(Ordering::Acquire) {
        return;
    }
    let began = Instant::now();
    TICKED.store(ms(), Ordering::Release);
    with(|s| {
        s.tick(m, feed, began);
        s.notes.drain(..).for_each(|line| m.log(&line));
        smooth(&mut s.cost[0], began);
    });
    if big_open() {
        let mut act = Act::default();
        crate::ui::map(m, |ui| {
            act = Act::default();
            with(|s| s.big_frame(ui, &mut act));
        });
        let ask = with(|s| s.big_input(m, &act));
        if let Some(Ask::Waypoint(to)) = ask {
            let z = with(|s| s.me.map_or(0.0, |(at, _)| at.z));
            use larp_mod_api::script::map;
            crate::waypoint_host::call(m, || match to {
                Some([x, y]) => map::set_new_waypoint_at_coord(m, x, y, z, 0),
                None => map::set_waypoint_off(m),
            });
            with(|s| s.waypoint_read = None);
        }
    }
}

fn smooth(kept: &mut f32, began: Instant) {
    let us = began.elapsed().as_secs_f32() * 1e6;
    *kept = if *kept == 0.0 {
        us
    } else {
        *kept + (us - *kept) * 0.02
    };
}

impl State {
    fn tick(&mut self, m: &Mod, feed: &Feed, now: Instant) {
        self.seconds = self
            .last
            .replace(now)
            .map_or(0.0, |t| (now - t).as_secs_f32());
        let ped = game::player_ped(m);
        let at = ped
            .and_then(|p| game::coords(m, p))
            .filter(|v| v.x.is_finite() && v.y.is_finite());
        let (Some(ped), Some(at)) = (ped, at) else {
            hide();
            return;
        };
        let here = [at.x, at.y];
        self.settle(here);
        crate::map_icons::tokens(&mut self.tokens);
        self.work();
        let inside = self.active.as_ref().is_some_and(|a| a.bounds.holds(here));
        if !inside || !self.ready() || !crate::ui::usable(m) || self.refused() {
            hide();
            return;
        }
        self.me = Some((at, game::heading(m, ped).unwrap_or(0.0)));
        let hidden = radar::hide(m, self.slot);
        // The game's own answer, where it is known; else whether its HUD is there at all.
        let wanted = match radar::would_show().filter(|_| hidden) {
            Some(shows) => shows,
            None => crate::money_hud::hud_visible() != Some(false),
        };
        let clear = crate::world::screen_faded_in(m) && !crate::map_visibility::title_open();
        self.big_key(m, feed, clear, now);
        let corner = wanted && clear && !big_open();
        if !corner && !big_open() {
            CORNER.store(false, Ordering::Release);
            return;
        }
        let turn = m
            .call(n::GET_FINAL_RENDERED_CAM_ROT, &Args::new().int(2))
            .map(|r| r.vector().z)
            .filter(|z| z.is_finite());
        self.turn = turn.unwrap_or(self.me.map_or(0.0, |(_, h)| h));
        self.vehicle = game::in_any_vehicle(m, ped) == Some(true);
        let speed = if self.vehicle {
            m.call(n::GET_ENTITY_SPEED, &Args::new().guid(ped))
                .map_or(0.0, |r| r.float())
        } else {
            0.0
        };
        let wide = self
            .wide_asked
            .unwrap_or_else(|| view::wide(self.vehicle, speed));
        self.wide = view::eased(self.wide, wide, self.seconds);
        if self
            .waypoint_read
            .is_none_or(|t| now - t > Duration::from_millis(100))
        {
            self.waypoint_read = Some(now);
            self.waypoint = crate::resources::current_waypoint(m).map(|v| [v.x, v.y]);
        }
        self.collect(feed, now);
        NEW.store(true, Ordering::Release);
        CORNER.store(corner, Ordering::Release);
    }

    /// The minimap that counts where the player is now.
    fn settle(&mut self, here: P) {
        let now = self.active.as_ref().map(|a| a.owner.as_str());
        let to = choose(
            self.maps
                .iter()
                .map(|(name, c)| (name.as_str(), Bounds::of(c.map.bounds))),
            now,
            here,
        );
        if to == now {
            return;
        }
        let to = to
            .and_then(|name| self.maps.get_key_value(name))
            .map(|(name, map)| (name.clone(), Arc::clone(map)));
        self.leave();
        self.generation += 1;
        self.active = to.map(|(owner, map)| Active {
            owner,
            bounds: Bounds::of(map.map.bounds),
            map,
            generation: self.generation,
            asked: false,
            pictures: None,
            failed: false,
        });
    }

    /// Whether the painter had no room for one of its pictures (a runner that lends us its own).
    fn refused(&mut self) -> bool {
        let refused = self
            .active
            .as_ref()
            .and_then(|a| a.pictures.as_ref())
            .is_some_and(|p| {
                p.tiles
                    .iter()
                    .copied()
                    .chain(p.small)
                    .chain([p.atlas])
                    .any(sixm_egui::refused)
            });
        if refused {
            self.fail("this runner has no room for its pictures");
        }
        refused
    }

    /// Everything on the map, first what lies lowest.
    fn collect(&mut self, feed: &Feed, now: Instant) {
        self.blips.clear();
        self.labels.clear();
        let big = big_open();
        let icons = self.atlas.as_ref().map_or(&[][..], |(tokens, _)| tokens);
        for mark in feed.marks {
            self.blips.push(marks::mark(mark, icons));
            if big && !mark.label.is_empty() {
                self.labels
                    .push(([mark.pos[0], mark.pos[1]], mark.label.clone(), false));
            }
        }
        self.blips.extend(
            SCRIPTS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .values()
                .map(|at| marks::script(*at)),
        );
        for mark in feed.race {
            self.blips.push(marks::mark(mark, icons));
        }
        if let Some(view) = feed.view.filter(|_| feed.players && !crate::tp::busy()) {
            let hidden = crate::gamemode::hidden_players();
            for (id, pos) in crate::playerblips::map_targets(view, now) {
                if hidden.contains(&id) {
                    continue;
                }
                self.blips.push(marks::player([pos[0], pos[1]]));
                if big && let Some(player) = view.players.get(&id) {
                    self.labels.push((
                        [pos[0], pos[1]],
                        crate::playerblips::label_text(&player.name),
                        true,
                    ));
                }
            }
        }
        self.blips.extend(self.waypoint.map(marks::waypoint));
        if self.numbers_seen != Some(feed.numbers.edits()) {
            self.numbers_seen = Some(feed.numbers.edits());
            self.numbers.clear();
            self.number_labels.clear();
            for (text, at, label) in feed.numbers.each() {
                if let Ok(glyphs) = crate::map_numbers::glyphs(text) {
                    self.numbers.push(Number { glyphs, at });
                    self.number_labels.push(label.to_owned());
                }
            }
        }
        self.route.clear();
        // As the game's own route: only in a vehicle.
        if let (Some(to), Some((me, _)), true) = (self.waypoint, self.me, self.vehicle) {
            match road_route() {
                Some(points) => self.route.extend(points.iter().map(|p| [p[0], p[1]])),
                None => self.route.extend([[me.x, me.y], to]),
            }
        }
    }

    // ---- the big map

    /// The game's map key opens and closes this map while it shows; the game's own map stays shut.
    fn big_key(&mut self, m: &Mod, feed: &Feed, clear: bool, now: Instant) {
        let gone = feed.busy || !clear || crate::combat::dead();
        if gone {
            BIG.store(false, Ordering::Release);
            return;
        }
        let key = Args::new()
            .int(crate::control_actions::PLAYER)
            .int(crate::map_open::INPUT_MAP as i32);
        // The control as the player has it bound, read before it is kept from the game; and its
        // key on a keyboard as it comes, as a control kept from the game may read as let go.
        let pressed = m
            .call(n::IS_CONTROL_JUST_PRESSED, &key)
            .is_some_and(|r| r.bool())
            || m.key_pressed(u32::from(b'V'));
        crate::control_actions::keep(m, &["INPUT_MAP"]);
        let shut =
            big_open() && (m.key_pressed(vk::ESCAPE) || crate::pad_source::pressed(m, pad::B));
        let again = self.big_since.is_some_and(|t| now - t < AGAIN);
        if shut || (pressed && !again) {
            self.big_since = Some(now);
            self.big = None;
            BIG.store(!big_open(), Ordering::Release);
        }
    }

    /// Draws the big map and says what the mouse did on it.
    fn big_frame(&mut self, ui: &mut egui::Ui, act: &mut Act) {
        let Some(pictures) = self.active.as_ref().and_then(|a| a.pictures.as_ref()) else {
            return;
        };
        let Some((me, heading)) = self.me else { return };
        let rect = ui.max_rect();
        let area = Area {
            low: [rect.min.x, rect.min.y],
            high: [rect.max.x, rect.max.y],
        };
        self.big_area = area;
        let bounds = pictures.bounds;
        let big = self
            .big
            .get_or_insert_with(|| Big::open(&bounds, area, [me.x, me.y]))
            .kept(&bounds, area);
        let hand = ui.interact(
            rect,
            egui::Id::unique("sixm-minimap-hand"),
            egui::Sense::click_and_drag(),
        );
        act.drag = [hand.drag_delta().x, hand.drag_delta().y];
        act.click = hand
            .clicked()
            .then(|| hand.interact_pointer_pos())
            .flatten()
            .map(|p| [p.x, p.y]);
        let (pointer, wheel) = ui.input(|i| {
            let wheel = i.events.iter().map(|e| {
                if let egui::Event::MouseWheel { delta, .. } = e {
                    delta.y
                } else {
                    0.0
                }
            });
            (i.pointer.hover_pos(), wheel.sum::<f32>())
        });
        (act.pointer, act.wheel) = (pointer.map(|p| [p.x, p.y]), wheel);

        let view = big.view(area);
        let scene = Scene {
            pictures,
            area,
            round: 0.0,
            view,
            hud: 1.35,
            pixels: ui.ctx().pixels_per_point(),
            blips: &self.blips,
            numbers: &self.numbers,
            route: &self.route,
            me: Some(([me.x, me.y], heading)),
            corner: false,
        };
        self.meshes.clear();
        paint::paint(&scene, &mut self.keep, &mut self.meshes);
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::unique("sixm-minimap"),
        ));
        for mesh in self.meshes.drain(..) {
            painter.add(egui::Shape::mesh(mesh));
        }
        let at = if self.pad_used {
            Some(area.middle())
        } else {
            act.pointer
        };
        let near = |to: P| at.is_some_and(|p| (p[0] - to[0]).hypot(p[1] - to[1]) < 14.0);
        let words = |to: P, text: &str| {
            let font = egui::FontId::proportional(15.0);
            let galley = painter.layout_no_wrap(text.to_owned(), font, Color32::from_gray(240));
            let place = egui::pos2(to[0] - galley.size().x / 2.0, to[1] - 34.0);
            painter.rect_filled(
                egui::Rect::from_min_size(place, galley.size()).expand2(egui::vec2(6.0, 2.0)),
                4.0,
                Color32::from_black_alpha(190),
            );
            painter.galley(place, galley, Color32::WHITE);
        };
        // The players' names always, a mark's when it is pointed at.
        for (at, text, always) in &self.labels {
            let to = view.to_screen(*at);
            if area.holds(to) && (*always || near(to)) {
                words(to, text);
            }
        }
        if let Some((number, label)) = self
            .numbers
            .iter()
            .zip(&self.number_labels)
            .find(|(n, _)| near(view.to_screen(n.at)))
        {
            words(view.to_screen(number.at), label);
        }
        if self.pad_used {
            let c = area.middle();
            let stroke = egui::Stroke::new(2.0, Color32::WHITE);
            painter.line_segment(
                [egui::pos2(c[0] - 10.0, c[1]), egui::pos2(c[0] + 10.0, c[1])],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(c[0], c[1] - 10.0), egui::pos2(c[0], c[1] + 10.0)],
                stroke,
            );
        }
        let hint = crate::strings::t(if self.pad_used {
            "minimap.hint_pad"
        } else {
            "minimap.hint"
        });
        words([area.middle()[0], area.high[1] - 16.0], &hint);
    }

    /// Moves the big map as the mouse and the pad say, and gives what a click asks for.
    fn big_input(&mut self, m: &Mod, act: &Act) -> Option<Ask> {
        let bounds = self.active.as_ref()?.bounds;
        let area = self.big_area;
        let mut big = self.big?.kept(&bounds, area).dragged(act.drag);
        if act.wheel != 0.0 {
            big = big.zoomed(
                &bounds,
                area,
                1.25f32.powf(act.wheel.clamp(-8.0, 8.0)),
                act.pointer.unwrap_or(area.middle()),
            );
        }
        let mut click = act.click;
        if act.click.is_some() || act.wheel != 0.0 || act.drag != [0.0; 2] {
            self.pad_used = false;
        }
        if let Some(p) = crate::pad_source::sample(m) {
            let stick = |v: f32| {
                if v.is_finite() && v.abs() > 0.2 {
                    v.clamp(-1.0, 1.0)
                } else {
                    0.0
                }
            };
            let frame = self.seconds.min(0.1);
            let (x, y, zoom) = (
                stick(p.left_x),
                stick(p.left_y),
                stick(p.right_trigger) - stick(p.left_trigger),
            );
            if (x, y, zoom) != (0.0, 0.0, 0.0) {
                self.pad_used = true;
                big = big.dragged([-x * 900.0 * frame, y * 900.0 * frame]);
                big = big.zoomed(&bounds, area, (zoom * 2.0 * frame).exp(), area.middle());
            }
            if crate::pad_source::pressed(m, pad::A) {
                self.pad_used = true;
                click = Some(area.middle());
            }
        }
        let big = big.kept(&bounds, area);
        self.big = Some(big);
        clicked(big.view(area), &bounds, self.waypoint, click?)
    }
}

/// What a click at `at` on the big map does: takes the waypoint it hits off, or puts it there;
/// nothing beyond the picture.
fn clicked(view: View, bounds: &Bounds, waypoint: Option<P>, at: P) -> Option<Ask> {
    let on = waypoint
        .map(|w| view.to_screen(w))
        .is_some_and(|w| (w[0] - at[0]).hypot(w[1] - at[1]) < 16.0);
    if on {
        return Some(Ask::Waypoint(None));
    }
    let to = view.to_world(at);
    bounds.holds(to).then_some(Ask::Waypoint(Some(to)))
}

/// What the mouse did on the big map in a frame.
#[derive(Default)]
struct Act {
    drag: P,
    click: Option<P>,
    pointer: Option<P>,
    wheel: f32,
}

/// Whether the big map is up: it has the keys and the mouse, and stands for the game's own.
pub(crate) fn big_open() -> bool {
    BIG.load(Ordering::Acquire) && ticking()
}

/// Opens the big map, as the map key does; false where the game's own is the one that shows.
pub(crate) fn open_big() -> bool {
    let can = ANY.load(Ordering::Acquire)
        && with(|s| {
            s.ready()
                && s.active
                    .as_ref()
                    .zip(s.me)
                    .is_some_and(|(a, (at, _))| a.bounds.holds([at.x, at.y]))
        });
    if can {
        with(|s| (s.big, s.big_since) = (None, Some(Instant::now())));
        BIG.store(true, Ordering::Release);
    }
    can
}

// ---- drawing the corner (ui.rs) ----------------------------------------------

/// Whether [`tick`] still runs: when it stops (the player left), nothing stale stays.
fn ticking() -> bool {
    if ms().saturating_sub(TICKED.load(Ordering::Acquire)) < 1000 {
        return true;
    }
    hide();
    false
}

/// Whether the corner map is to be drawn.
pub(crate) fn corner_shown() -> bool {
    CORNER.load(Ordering::Acquire) && ticking()
}

/// Whether it changed since it was drawn.
pub(crate) fn corner_new() -> bool {
    NEW.load(Ordering::Acquire) && corner_shown()
}

/// Whether a frame has to be drawn for the painter to take or let go of pictures.
pub(crate) fn needs_frame() -> bool {
    WAITING.load(Ordering::Acquire) > 0
        || LINGER
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1))
            .is_ok()
}

/// The pictures to set and free, into the frame that is handed over.
pub(crate) fn textures(out: &mut TexturesDelta) {
    if WAITING.load(Ordering::Acquire) > 0 {
        with(|s| s.hand_over(out));
    }
}

/// The corner map as meshes, for a frame of `size` pixels with `points` pixels to a point.
pub(crate) fn corner(size: (u32, u32), points: f32, out: &mut Vec<ClippedPrimitive>) {
    if !corner_shown() {
        return;
    }
    NEW.store(false, Ordering::Release);
    with(|s| {
        let began = Instant::now();
        s.corner(size, points, out);
        smooth(&mut s.cost[1], began);
    });
}

impl State {
    fn corner(&mut self, size: (u32, u32), points: f32, out: &mut Vec<ClippedPrimitive>) {
        let Some(pictures) = self.active.as_ref().and_then(|a| a.pictures.as_ref()) else {
            return;
        };
        let Some((me, heading)) = self.me else { return };
        let (place, larger) = view::stock_place(size);
        let area = Area {
            low: place.low.map(|v| v / points),
            high: place.high.map(|v| v / points),
        };
        let hud = larger / points;
        let me = [me.x, me.y];
        let scale = area.size()[0] / self.wide.max(1.0);
        let scene = Scene {
            pictures,
            area,
            round: view::STOCK_ROUND * hud,
            view: View {
                centre: me,
                at: view::player_place(area),
                scale,
                turn: self.turn,
            },
            hud,
            pixels: points,
            blips: &self.blips,
            numbers: &self.numbers,
            route: &self.route,
            me: Some((me, heading)),
            corner: true,
        };
        self.meshes.clear();
        paint::paint(&scene, &mut self.keep, &mut self.meshes);
        // Blips held at the edge lie half over it.
        let clip = area.grown(24.0 * hud);
        let clip_rect = egui::Rect::from_min_max(clip.low.into(), clip.high.into());
        out.extend(self.meshes.drain(..).map(|mesh| ClippedPrimitive {
            clip_rect,
            primitive: Primitive::Mesh(mesh),
        }));
    }
}

// ---- the console -------------------------------------------------------------

/// `minimap ...` in the console: what is shown and what it costs, and the checks for a new title.
pub(crate) fn command(m: &Mod, what: Option<&str>, value: Option<&str>) -> Result<String, String> {
    const USE: &str =
        "minimap [status|open|close|wide <metres>|wide auto|parts|part <number>|part auto]";
    match (what, value) {
        (None | Some("status"), None) => Ok(with(|s| s.status())),
        (Some("open"), None) => Ok(if open_big() {
            "the big map is open"
        } else {
            "no minimap of a resource's shows here"
        }
        .into()),
        (Some("close"), None) => {
            BIG.store(false, Ordering::Release);
            Ok("closed".into())
        }
        (Some("wide"), Some("auto")) => {
            with(|s| s.wide_asked = None);
            Ok("the corner map's width follows the speed".into())
        }
        (Some("wide"), Some(v)) => {
            let v: f32 = v
                .parse()
                .ok()
                .filter(|v| (20.0..=5000.0).contains(v))
                .ok_or("wide: 20 to 5000 metres")?;
            with(|s| s.wide_asked = Some(v));
            Ok(format!(
                "the corner map is {v} m wide until `minimap wide auto`"
            ))
        }
        (Some("parts"), None) => Ok(radar::states()),
        (Some("part"), Some("auto")) => {
            radar::give_back();
            with(|s| s.slot = radar::COMPONENT);
            Ok(format!(
                "the game's HUD part hidden under a minimap is {} again; none is held by hand",
                radar::COMPONENT
            ))
        }
        (Some("part"), Some(v)) => {
            let slot: usize = v
                .parse()
                .ok()
                .filter(|v| *v < radar::COMPONENTS)
                .ok_or("part: a number from `minimap parts`")?;
            with(|s| s.slot = slot);
            Ok(if radar::hide(m, slot) {
                format!("part {slot} of the game's HUD is held hidden until `minimap part auto`")
            } else {
                "the game's HUD can't be held here (see the log)".into()
            })
        }
        _ => Err(USE.into()),
    }
}

impl State {
    fn status(&self) -> String {
        if self.maps.is_empty() {
            return "no running resource has a minimap".into();
        }
        let active = self
            .active
            .as_ref()
            .map_or("none near the player".into(), |a| {
                let state = if a.failed {
                    "not usable"
                } else if self.ready() {
                    "ready"
                } else {
                    "being made ready"
                };
                format!(
                    "{} ({state}, {:?} to {:?})",
                    a.owner, a.bounds.low, a.bounds.high
                )
            });
        format!(
            "minimaps: {} | here: {active} | corner {} | big map {} | the game's own: part {} {} | {:.0} m wide, {} blips, {} numbers, {} route points | tick {:.0} us, corner drawn in {:.0} us",
            self.maps.keys().cloned().collect::<Vec<_>>().join(", "),
            if CORNER.load(Ordering::Acquire) {
                "shown"
            } else {
                "not shown"
            },
            if BIG.load(Ordering::Acquire) {
                "open"
            } else {
                "closed"
            },
            self.slot,
            match radar::would_show() {
                None => "not held",
                Some(true) => "hidden (it would show)",
                Some(false) => "hidden (it would not show either)",
            },
            self.wide,
            self.blips.len(),
            self.numbers.len(),
            self.route.len(),
            self.cost[0],
            self.cost[1],
        )
    }
}

#[cfg(test)]
mod tests;
