//! Players attached to players: someone led by the arm, someone carried.
//!
//! The server says who hangs on whom (`attach_player` there) in the props'
//! event, [`crate::attached::EVENT`], with kinds of its own: `("hold", id,
//! to, tag, offset, rotation, mode)` and `("release", id)`. An older game
//! passes over both. This game hangs its copy of player `id` on its copy of
//! `to`; when `id` is us, it hangs our own character on the copy of `to` and
//! keeps the controls that would move it from the game. Our own position goes
//! on being sent as the game has it: hung on the copy, so the others' games,
//! even ones that know nothing of this, see us where we are.
//!
//! A resource may also hang our own character on another player's copy here
//! alone (`ped.attach`, FiveM's `AttachEntityToEntity` on `PlayerPedId()`):
//! no other game is told; they see us follow by our position. The server's
//! word goes first.
//!
//! The game's own carry ([`crate::native_carry`]) comes back from the server
//! as a hold of mode `"native"` with two more arguments, `true` and the
//! clips `[carried, carrier]` (16 hex digits each, "0" for none). It is hung
//! as any other, and the carried clip is played, looping, on the body hung:
//! the carried player's own character on their screen, their copy on
//! everyone else's. The carrier's own game leaves the body to the game's own
//! carry: it neither hangs nor lets go of it, and when the server lets go
//! while the game still carries it (a rule, `detach_player`), it asks the
//! game to put it down. The carrier's clip is not played on the carrier's
//! copy: a clip played from a script takes the whole body in this build, so
//! the copy could no longer walk. Near enough for body poses, the carrier's
//! copy shows the carry through them.
//!
//! On another player's copy, once lifted, the game's own carry takes the body
//! (`TASK_CARRIABLE` on the two copies): it hangs it on the carrier's
//! shoulders and plays its own carried clip, which a script can't on a copy
//! kept down (a dead body). Our own character, carried, is hung and plays the
//! clip as before.
//!
//! A new native hold whose body is still away from where it hangs (lying
//! where it fell) is lifted there as the game lifts it ([`lift_at`]): drawn
//! to the carrier's hands, kept on the ground while they take it, raised to
//! the waist, then swung onto the shoulders, over [`LIFT`], re-hung every
//! frame meanwhile, in the carrier's own frame. Meanwhile the carrier's copy
//! plays the game's own pick-up ([`PICK_UP`], the carrier's clip on the
//! carrier's screen: crouched, hands on the body, standing up with it over
//! the shoulder) for [`PICK_UP_FOR`], neither steered nor posed from its
//! player's state ([`picking_up`]); the body's path follows that clip's
//! hands. The carrier's game says so from the start of the pick-up
//! ([`crate::native_carry`]), so it lines up with the carrier's own clip.
//!
//! `ATTACH_ENTITY_TO_ENTITY` is called as [`crate::held`] calls it for props
//! (seen in the game with objects on players): thing, holder, bone index,
//! offset, turn, four flags off, rotation order 2. The turn is given in
//! radians, as this title's entity rotations are (VISE's notes on the
//! native for the supported image; `ped.face` sets a heading in radians too).
//! On a ped hung on a ped it has not been seen in the game yet.
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, Vector3, game, natives as n};
use serde_json::Value as Json;

/// How often what is hung is checked against what should be.
const EVERY: Duration = Duration::from_millis(200);
/// Furthest from the bone (m) and the largest turn (degrees) taken.
pub const FURTHEST: f32 = 2.0;
pub const MOST_TURN: f32 = 180.0;
/// What is kept from the game while our own character hangs on someone:
/// walking (all three of the game's walk controls: forward and back, left
/// and right, and forward alone), running, jumping, getting into cars,
/// attacking and aiming.
const KEPT: [&str; 10] = [
    "input_move_ud", "input_move_lr", "input_move_up_only", "input_sprint", "jump", "enter", "attack", "aim",
    "punch", "grapple",
];

/// Where one player hangs on another: the bone's tag on `to`'s body (0 for
/// the body itself, its own frame), offset in metres, turn in degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hold {
    pub to: u32,
    pub tag: u16,
    pub offset: [f32; 3],
    pub rotation: [f32; 3],
    /// The game's own carry, with its clips `[carried, carrier]` (clip keys,
    /// 0 for none); None for any other hold.
    pub native: Option<[u64; 2]>,
}

/// Whether an offset and a turn are ones this game takes.
pub fn fits(offset: [f32; 3], rotation: [f32; 3]) -> bool {
    offset.iter().chain(&rotation).all(|v| v.is_finite())
        && offset.iter().map(|v| v * v).sum::<f32>() <= FURTHEST * FURTHEST
        && rotation.iter().all(|v| v.abs() <= MOST_TURN)
}

/// What this game holds: whose character, on whose, how.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Done {
    ped: Guid,
    carrier: Guid,
    hold: Hold,
    /// The carried clip was last asked for then.
    clip_at: Option<Instant>,
    /// This game made the bond. One it found already there (another script
    /// hung the same character on the same carrier) is not its to undo.
    ours: bool,
}

/// The game's own pick-up, from the moment the carrier's game says so to
/// the body on the shoulders.
pub(crate) const LIFT: Duration = Duration::from_millis(1050);
/// A body nearer than this (m) to where it hangs is hung at once.
const LIFT_FROM: f32 = 0.3;
/// The carrier's clip of the game's own pick-up (dictionary hash << 32 |
/// clip hash), as the carrier's game plays it from the start of the pick-up
/// (4.3 s; seen 2026-12-20): crouched with the hands on the body until
/// [`LIFT_TAKEN`], swinging it up over the right shoulder by about 1 s,
/// standing up with it by 1.9 s, then holding it.
pub(crate) const PICK_UP: u64 = 0x4369_f0c4_ece9_6a9c;
/// How long the carrier's copy plays [`PICK_UP`]: up and holding the body,
/// before its player's own movements take it again.
pub(crate) const PICK_UP_FOR: Duration = Duration::from_millis(2300);
/// How fast [`PICK_UP`] blends out at its end.
const PICK_UP_BLEND: f32 = 2.0;

/// A body being lifted here: where it was in the carrier's frame (offset,
/// turn) and since when.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lift {
    from: [f32; 3],
    from_turn: [f32; 3],
    since: Instant,
}

/// A carrier's copy playing the pick-up here: the copy, since when, and
/// whether the clip was started yet (its dictionary may still load).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Picking {
    ped: Guid,
    since: Instant,
    started: bool,
}

/// When the body has been drawn to the carrier's hands, still at its height.
const LIFT_DRAWN: f32 = 0.35;
/// When the carrier's hands start to raise it.
const LIFT_TAKEN: f32 = 0.45;
/// The pick-up's path in the carrier's own frame, after it is taken (time in
/// seconds, offset): raised to the chest as the carrier's arm swings up, then
/// laid on the shoulders, where the game's own carry takes it. Timed to
/// [`PICK_UP`] as it plays on a copy, so that a body that can't bend (a copy
/// kept down) spends as little time stiff in the air as it can; the root
/// stays turned with the carrier until the last step.
const LIFT_PATH: [(f32, [f32; 3]); 2] = [(0.75, [0.0, 0.28, 0.42]), (1.05, [f32::NAN; 3])];

/// Where a body lifted for `t` seconds hangs, from `from`/`from_turn` (where
/// it lay) to `to`/`to_turn` (where it hangs once lifted).
pub(crate) fn lift_at(from: [f32; 3], from_turn: [f32; 3], to: [f32; 3], to_turn: [f32; 3], t: f32) -> ([f32; 3], [f32; 3]) {
    let ease = |x: f32| {
        let x = x.clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    };
    let mix = |a: [f32; 3], b: [f32; 3], k: f32| [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k];
    let wrap = |d: f32| {
        let x = d.rem_euclid(360.0);
        if x > 180.0 { x - 360.0 } else { x }
    };
    let turn_mix = |a: [f32; 3], b: [f32; 3], k: f32| [a[0] + wrap(b[0] - a[0]) * k, a[1] + wrap(b[1] - a[1]) * k, a[2] + wrap(b[2] - a[2]) * k];
    let flat = [0.0; 3];
    if t <= 0.0 {
        return (from, from_turn);
    }
    let drawn = [0.0, 0.35, from[2]];
    if t < LIFT_DRAWN {
        let k = ease(t / LIFT_DRAWN);
        return (mix(from, drawn, k), turn_mix(from_turn, flat, k));
    }
    if t < LIFT_TAKEN {
        return (drawn, flat);
    }
    let (mut at, mut was) = (LIFT_TAKEN, drawn);
    for (i, (until, step)) in LIFT_PATH.iter().enumerate() {
        let last = i + 1 == LIFT_PATH.len();
        let step = if last { to } else { *step };
        if t < *until {
            let k = ease((t - at) / (until - at));
            let turn = if last { turn_mix(flat, to_turn, k) } else { flat };
            return (mix(was, step, k), turn);
        }
        (at, was) = (*until, step);
    }
    (to, to_turn)
}

/// At unload, a character is tried this many times to be let go.
pub(crate) const STOP_TRIES: u32 = 3;

#[derive(Default)]
struct State {
    /// The server's, by the player who hangs.
    server: BTreeMap<u32, Hold>,
    /// A resource's, on our own character: the resource and the hold.
    local: Option<(String, Hold)>,
    /// What this game holds, by the player who hangs.
    done: BTreeMap<u32, Done>,
    next: Option<Instant>,
    /// Our own character hangs on someone now.
    me_held: bool,
    /// Native holds on us the server let go of: the game is asked to put
    /// the body down if it still carries it.
    put_down: Vec<u32>,
    /// The play blocks the game may still read, kept until it is done with
    /// them (as a placed person's).
    blocks: crate::server_npcs::Blocks,
    /// Bodies being lifted here, by the player who hangs.
    lifts: BTreeMap<u32, Lift>,
    /// Carriers' copies playing the pick-up here, by the carrier.
    picking: BTreeMap<u32, Picking>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(s.get_or_insert_with(State::default))
}

fn three(v: &Json) -> Option<[f32; 3]> {
    let a = v.as_array().filter(|a| a.len() == 3)?;
    let f = |i: usize| a[i].as_f64().map(|x| x as f32).filter(|x| x.is_finite());
    Some([f(0)?, f(1)?, f(2)?])
}

/// What one event says: a player hung (`Some`) or let go (`None`). None for
/// any other kind (the props' own) or a bad one.
/// A clip key as the server sends it: up to 16 hex digits.
pub(crate) fn clip_key(v: &Json) -> Option<u64> {
    let w = v.as_str().filter(|w| !w.is_empty() && w.len() <= 16)?;
    u64::from_str_radix(w, 16).ok()
}

fn read(args: &[Json]) -> Option<(u32, Option<Hold>)> {
    let id = u32::try_from(args.get(1)?.as_u64()?).ok()?;
    match (args.first()?.as_str()?, args.len()) {
        ("release", 2) => Some((id, None)),
        // The mode (7th) is for scripts; where to hang says it all here. The
        // game's own carry adds `true` and its clips.
        ("hold", 7 | 9) => {
            let to = u32::try_from(args[2].as_u64()?).ok()?;
            let tag = u16::try_from(args[3].as_u64()?).ok()?;
            let (offset, rotation) = (three(&args[4])?, three(&args[5])?);
            let native = match args.get(7..9) {
                None => None,
                Some([on, clips]) if on.as_bool() == Some(true) => {
                    let c = clips.as_array().filter(|c| c.len() == 2)?;
                    Some([clip_key(&c[0])?, clip_key(&c[1])?])
                }
                Some(_) => return None,
            };
            (to != id && fits(offset, rotation)).then_some((id, Some(Hold { to, tag, offset, rotation, native })))
        }
        _ => None,
    }
}

/// Whether one of the props' events is ours ("hold" or "release"), taking it
/// if so.
pub fn apply(args: &[Json]) -> bool {
    let kind = args.first().and_then(Json::as_str);
    if !matches!(kind, Some("hold" | "release")) {
        return false;
    }
    if let Some((id, hold)) = read(args) {
        with(|s| match hold {
            Some(h) => {
                s.server.insert(id, h);
            }
            None => {
                if s.server.remove(&id).is_some_and(|h| h.native.is_some()) {
                    s.put_down.push(id);
                }
            }
        });
    }
    true
}

/// The connection ended: the server's holds are over. What this game hung
/// is let go at the next tick.
pub fn clear() {
    with(|s| s.server.clear());
}

/// `ped.attach`: resource `owner` hangs our own character on player `to`'s
/// copy, here alone (`None` lets go of its own).
pub fn ask_local(owner: &str, hold: Option<Hold>) {
    with(|s| match hold {
        Some(h) => s.local = Some((owner.to_owned(), h)),
        None if s.local.as_ref().is_some_and(|(o, _)| o == owner) => s.local = None,
        None => {}
    });
}

/// Resource `owner` stopped: its own hold goes.
pub fn release(owner: &str) {
    ask_local(owner, None);
}

/// Whether this game hung its copy `ped` of player `id` on someone: the copy
/// is not to be walked to its player's position meanwhile.
pub fn held_here(id: u32, ped: Guid) -> bool {
    with(|s| s.done.get(&id).is_some_and(|d| d.ped == ped))
}

/// What this game does about one player, from what should be (`want`: their
/// character and the one it should hang on), what it did (`done`) and what
/// the wanted character hangs on now (`parent`: None when the game didn't say).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Plan {
    /// Let this character go first.
    detach: Option<Guid>,
    attach: bool,
}

fn plan(want: Option<(Guid, Guid)>, done: Option<Done>, parent: Option<Guid>, hold: Option<&Hold>) -> Plan {
    match want {
        None => Plan { detach: done.map(|d| d.ped), attach: false },
        Some((ped, carrier)) => {
            // Another body than the one hung (a new character, a new copy):
            // the old one goes.
            let detach = done.filter(|d| d.ped != ped || d.carrier != carrier).map(|d| d.ped);
            // Hung there with other numbers (the game's own carry measured
            // anew): hung again.
            let moved = done.is_some_and(|d| d.ped == ped && hold.is_some_and(|h| !same_place(&d.hold, h)));
            let attach = match parent {
                Some(p) => p != carrier || moved,
                None => false,
            };
            Plan { detach, attach }
        }
    }
}

fn same_place(a: &Hold, b: &Hold) -> bool {
    a.to == b.to && a.tag == b.tag && a.offset == b.offset && a.rotation == b.rotation
}

/// The carried clip, looping, is asked again if it no longer plays, at most
/// this often.
const CLIP_AGAIN: Duration = Duration::from_secs(1);

/// Plays clip `key` (dictionary hash << 32 | clip hash), looping, on `ped`
/// if it doesn't play it: the dictionary is asked for first and the clip
/// started once it is in. Whether it was asked for now. The block handed to
/// the game is kept in `blocks` as `ped`'s; the one before is spent there,
/// freed only once the game is done with it.
pub(crate) fn keep_clip(m: &Mod, ped: Guid, key: u64, blocks: &mut crate::server_npcs::Blocks, now: Instant) -> bool {
    let (dict, clip) = ((key >> 32) as u32, key as u32);
    if dict == 0 || clip == 0 {
        return false;
    }
    if !crate::anim::loaded(m, dict) {
        crate::anim::load(m, dict);
        return false;
    }
    if crate::anim::plays(m, ped, dict, clip) {
        return false;
    }
    let looping = crate::placed_acts::Clip { dict, clip, once: false, duration: None };
    let Some(block) = crate::anim::play_on(m, ped, &looping) else { return false };
    blocks.played(now, ped, crate::server_npcs::Clip { dict, clip, looped: true }, block);
    true
}

/// After a turn: the blocks of the bodies no longer playing a carried clip
/// here (`playing`) are spent, and the spent ones the game is done with
/// freed.
pub(crate) fn keep_blocks(m: &Mod, blocks: &mut crate::server_npcs::Blocks, playing: &[Guid], now: Instant) {
    blocks.keep(now, |p| playing.contains(&p));
    blocks.free_in(m, now);
}

/// Ends clip `key` on `ped`, if it still is.
pub(crate) fn end_clip(m: &Mod, ped: Guid, key: u64) {
    let (dict, clip) = ((key >> 32) as u32, key as u32);
    if key != 0 && crate::world::existence(m, ped) == Some(true) && crate::anim::plays(m, ped, dict, clip) {
        crate::anim::stop_on(m, ped, dict, clip, 2.);
    }
}

/// Whether hold `h` of player `id` is the game's own carry on our own
/// character: the game holds that body, not us.
fn carried_by_us(h: &Hold, me: Option<u32>) -> bool {
    h.native.is_some() && Some(h.to) == me
}

/// Every hold to apply now, by player: the server's, and ours from a
/// resource unless the server holds us.
fn wanted(s: &State, me: Option<u32>) -> BTreeMap<u32, Hold> {
    let mut all = s.server.clone();
    if let (Some(me), Some((_, h))) = (me, &s.local)
        && h.to != me
    {
        all.entry(me).or_insert(*h);
    }
    all
}

pub(crate) fn parent_of(m: &Mod, g: Guid) -> Option<Guid> {
    m.call(n::GET_ENTITY_ATTACHED_TO, &Args::new().guid(g)).map(|r| r.guid())
}

/// The bone index for tag `tag` on `ped`: the body itself (0) for tag 0 or
/// a tag its skeleton lacks.
fn bone(m: &Mod, ped: Guid, tag: u16) -> i32 {
    if tag == 0 {
        return 0;
    }
    let i = m.call(n::GET_PED_BONE_INDEX, &Args::new().guid(ped).int(i32::from(tag))).map_or(-1, |r| r.int());
    let count = crate::pose::bone_count(ped).unwrap_or(0);
    if i >= 0 && (i as usize) < count { i } else { 0 }
}

/// Degrees as the game takes a turn: radians.
fn turn(rotation: [f32; 3]) -> Vector3 {
    Vector3::new(rotation[0].to_radians(), rotation[1].to_radians(), rotation[2].to_radians())
}

pub(crate) fn attach(m: &Mod, ped: Guid, carrier: Guid, h: &Hold) -> bool {
    let [x, y, z] = h.offset;
    let args = Args::new().guid(ped).guid(carrier).int(bone(m, carrier, h.tag))
        .vector(Vector3::new(x, y, z)).vector(turn(h.rotation))
        .bool(false).bool(false).bool(false).bool(false).int(2);
    m.call(n::ATTACH_ENTITY_TO_ENTITY, &args).is_some()
}

/// Lets `ped` go if it still hangs on `carrier`; true once it hangs there
/// no more. False while the game does not say (whether it exists, what it
/// hangs on) or refuses: tried again.
pub(crate) fn detach(m: &Mod, ped: Guid, carrier: Guid) -> bool {
    match crate::world::existence(m, ped) {
        Some(true) => {}
        Some(false) => return true,
        None => return false,
    }
    match parent_of(m, ped) {
        Some(p) if p == carrier => {
            // Back under physics, with collision: it lands on its feet.
            m.call(n::DETACH_ENTITY, &Args::new().guid(ped).bool(true).bool(true));
            parent_of(m, ped).is_some_and(|p| p != carrier)
        }
        Some(_) => true,
        None => false,
    }
}

/// Gives up what this game holds: lets the character go if this game made
/// the bond, leaves somebody else's. True once done.
fn let_go(m: &Mod, d: &Done) -> bool {
    if d.ours && d.hold.native.is_some() && crate::world::existence(m, d.ped) == Some(true) && crate::native_carry::lifted_here(m, d.ped) {
        // The game carries it on the carrier's copy: the game puts it down first.
        m.call(n::DETACH_CARRIABLE_ENTITY, &crate::native_carry::put_down_args(d.ped));
    }
    !d.ours || detach(m, d.ped, d.carrier)
}

/// Gives `body` to the game's own carry on `carrier` (both copies here): the game hangs it
/// on the shoulders and plays its carried clip. `TASK_CARRIABLE(carried, 0, carrier, 0, 0)`,
/// seen in the game: the body goes straight to carried (state 5), with no pick-up of its own.
fn carry_on(m: &Mod, body: Guid, carrier: Guid) -> bool {
    m.call(n::TASK_CARRIABLE, &Args::new().guid(body).hash(0).guid(carrier).hash(0).int(0)).is_some()
}

/// What a player's hold is now: the bond is ours if this game made it now
/// (`attached`) or before, on the same two bodies; one found already there
/// is held but not ours. The carried clip's last ask is kept on the same body.
fn receipt(was: Option<Done>, ped: Guid, carrier: Guid, hold: Hold, attached: bool, parent: Option<Guid>) -> Option<Done> {
    let ours = attached || was.is_some_and(|d| d.ours && d.ped == ped && d.carrier == carrier);
    let clip_at = was.filter(|w| w.ped == ped).and_then(|w| w.clip_at);
    (attached || parent == Some(carrier)).then_some(Done { ped, carrier, hold, clip_at, ours })
}

/// Lets go of everything in `done`, `tries` times at most; what is still
/// hung afterwards.
fn let_go_all(m: &Mod, mut done: BTreeMap<u32, Done>, tries: u32) -> BTreeMap<u32, Done> {
    for _ in 0..tries {
        done.retain(|_, d| !let_go(m, d));
        if done.is_empty() {
            break;
        }
    }
    done
}

/// Keeps the controls that would move our own character from the game, for
/// this frame.
fn keep_controls(m: &Mod) {
    for name in KEPT {
        if let Some(action) = crate::control_actions::action(name) {
            let args = Args::new().int(crate::control_actions::PLAYER).int(action as i32).bool(false);
            m.call(n::DISABLE_CONTROL_ACTION, &args);
        }
    }
}

/// Once a frame.
pub fn tick(m: &Mod) {
    let now = Instant::now();
    let (due, me_held, idle) = with(|s| {
        let idle = s.server.is_empty() && s.local.is_none() && s.done.is_empty();
        (s.next.is_none_or(|t| now >= t), s.me_held, idle)
    });
    if me_held {
        keep_controls(m);
    }
    lift_step(m, now);
    pick_up_step(m, now);
    if idle || !due {
        return;
    }
    let me = crate::net::with_client(|c| c.with_view(|v| v.id)).flatten();
    let own = game::player_ped(m);
    let ped_of = |id: u32| if Some(id) == me { own } else { crate::puppets::ped_of(id) };
    let (want, done, put_down, mut blocks) = with(|s| {
        s.next = Some(now + EVERY);
        (wanted(s, me), s.done.clone(), std::mem::take(&mut s.put_down), std::mem::take(&mut s.blocks))
    });
    // The server let go of a body the game still carries on us: put down.
    for id in put_down {
        if let Some(ped) = crate::puppets::ped_of(id) {
            crate::native_carry::put_down(m, ped);
        }
    }
    let mut ids: Vec<u32> = want.keys().chain(done.keys()).copied().collect();
    ids.sort_unstable();
    ids.dedup();
    let mut kept = BTreeMap::new();
    for id in ids {
        let hold = want.get(&id);
        let bodies = hold.and_then(|h| Some((ped_of(id)?, ped_of(h.to)?)));
        let was = done.get(&id).copied();
        let parent = bodies.and_then(|(ped, _)| parent_of(m, ped));
        // The game's own carry on us: the game holds the body; it counts as
        // held here while it hangs on us, and is never hung nor let go here.
        if let Some(h) = hold.filter(|h| carried_by_us(h, me)) {
            if let Some((ped, carrier)) = bodies
                && parent == Some(carrier)
            {
                kept.insert(id, Done { ped, carrier, hold: *h, clip_at: None, ours: false });
            }
            continue;
        }
        if was.is_some_and(|d| carried_by_us(&d.hold, me)) {
            continue;
        }
        let mut p = plan(bodies, was, parent, hold);
        // Being lifted (the lift hangs it, toward the hold as it is now), or carried by the
        // game on the carrier's copy (it hangs it): not hung again for a hold measured anew.
        let lifting = with(|s| s.lifts.contains_key(&id));
        let carried_here = hold.is_some_and(|h| h.native.is_some()) && bodies.is_some_and(|(b, _)| Some(b) != own && crate::native_carry::lifted_here(m, b));
        if (lifting || carried_here) && p.detach.is_none() && parent.is_some() && bodies.is_some_and(|(_, c)| parent == Some(c)) {
            p.attach = false;
        }
        // Another player's copy, hung once and no longer being lifted: the game's own carry
        // takes it from there (below). A copy kept down is a dead body, which does not stay
        // hung by a script; hanging it again each time would only undo the game's carry.
        let given = hold.is_some_and(|h| h.native.is_some()) && !lifting && p.detach.is_none()
            && bodies.is_some_and(|(b, c)| Some(b) != own && was.is_some_and(|w| w.ped == b && w.carrier == c));
        if given {
            p.attach = false;
        }
        if let (Some(old), Some(d)) = (p.detach, was) {
            if let Some([clip, _]) = d.hold.native {
                end_clip(m, old, clip);
            }
            if !let_go(m, &Done { ped: old, ..d }) {
                // Not let go yet: tried again next time.
                kept.insert(id, d);
                continue;
            }
        }
        let (Some((ped, carrier)), Some(h)) = (bodies, hold) else { continue };
        if p.attach {
            // A new carry of a body still lying away: lifted, from where it lies.
            let new = h.native.is_some() && was.is_none_or(|w| w.ped != ped || w.carrier != carrier);
            let from = if new { lift_from(m, ped, carrier, h) } else { None };
            let first = from.map_or(*h, |(offset, rotation)| Hold { offset, rotation, ..*h });
            if !attach(m, ped, carrier, &first) {
                continue;
            }
            with(|s| match from {
                Some((from, from_turn)) => {
                    s.lifts.insert(id, Lift { from, from_turn, since: now });
                    if Some(carrier) != own {
                        s.picking.insert(h.to, Picking { ped: carrier, since: now, started: false });
                    }
                }
                None => {
                    s.lifts.remove(&id);
                }
            });
            if from.is_some() {
                m.log(&format!("player attach: #{id} lifted onto #{} from {:?}", h.to, first.offset));
            }
            m.log(&format!("player attach: #{id} on #{} (bone tag {}{})", h.to, h.tag, if h.native.is_some() { ", the game's own carry" } else { "" }));
        }
        // Given to the game's own carry on the carrier's copy: held there, as if hung.
        let held = if given { Some(carrier) } else { parent };
        if let Some(mut d) = receipt(was, ped, carrier, *h, p.attach, held) {
            // Another player's copy carried with the game's own carry, once lifted: the game
            // carries it on the carrier's copy (the shoulders, its own clip), as on the
            // carrier's screen. A copy kept down is a dead body, which plays no clip a script
            // gives it.
            let game_carries = h.native.is_some() && Some(ped) != own && !with(|s| s.lifts.contains_key(&id));
            if game_carries {
                if d.clip_at.is_none_or(|t| now.saturating_duration_since(t) >= CLIP_AGAIN) && !crate::native_carry::lifted_here(m, ped) {
                    let done = carry_on(m, ped, carrier);
                    d.clip_at = Some(now);
                    m.log(&format!("player attach: #{id} given to the game's own carry on #{} ({done}; hung there before: {})", h.to, parent == Some(carrier)));
                }
            } else if let Some([clip, _]) = h.native
                && clip != 0
                && d.clip_at.is_none_or(|t| now.saturating_duration_since(t) >= CLIP_AGAIN)
                && keep_clip(m, ped, clip, &mut blocks, now)
            {
                d.clip_at = Some(now);
            }
            kept.insert(id, d);
        }
    }
    let me_held = me.is_some_and(|me| kept.get(&me).is_some_and(|d| Some(d.ped) == own));
    let playing: Vec<Guid> = kept.values().filter(|d| d.hold.native.is_some_and(|[c, _]| c != 0)).map(|d| d.ped).collect();
    keep_blocks(m, &mut blocks, &playing, now);
    with(|s| {
        s.lifts.retain(|id, _| kept.contains_key(id));
        s.done = kept;
        s.me_held = me_held;
        s.blocks = blocks;
    });
}

/// Where `ped` lies in `carrier`'s frame (offset, turn), if far enough from
/// hold `h` to be lifted there and near enough to be hung.
fn lift_from(m: &Mod, ped: Guid, carrier: Guid, h: &Hold) -> Option<([f32; 3], [f32; 3])> {
    let (p, c) = (game::coords(m, ped)?, game::coords(m, carrier)?);
    let heading = crate::world::heading(m, carrier)?;
    let from = crate::native_carry::in_frame([c.x, c.y, c.z], heading, [p.x, p.y, p.z]);
    let v = |r: Vector3| [r.x, r.y, r.z];
    let from_turn = crate::native_carry::turn_between(v(crate::world::rotation(m, ped)?), v(crate::world::rotation(m, carrier)?));
    let away = (0..3).map(|i| (from[i] - h.offset[i]).powi(2)).sum::<f32>().sqrt();
    (away > LIFT_FROM && fits(from, from_turn)).then_some((from, from_turn))
}

/// Whether player `id`'s copy plays the game's own pick-up here now: it is
/// neither steered nor posed from its player's state meanwhile.
pub(crate) fn picking_up(id: u32) -> bool {
    with(|s| s.picking.contains_key(&id))
}

/// Each frame: the carriers' copies picking up play [`PICK_UP`] (started
/// once its dictionary is in, ended after [`PICK_UP_FOR`]).
fn pick_up_step(m: &Mod, now: Instant) {
    let picking: Vec<(u32, Picking)> = with(|s| s.picking.iter().map(|(id, p)| (*id, *p)).collect());
    let (dict, clip) = ((PICK_UP >> 32) as u32, PICK_UP as u32);
    for (id, p) in picking {
        let gone = crate::world::existence(m, p.ped) != Some(true);
        if gone || now.saturating_duration_since(p.since) >= PICK_UP_FOR {
            if !gone && p.started && crate::anim::plays(m, p.ped, dict, clip) {
                crate::anim::stop_on(m, p.ped, dict, clip, PICK_UP_BLEND);
            }
            with(|s| {
                s.picking.remove(&id);
                s.blocks.retire(now, p.ped);
            });
            continue;
        }
        if p.started {
            continue;
        }
        crate::anim::load(m, dict);
        if !crate::anim::loaded(m, dict) {
            continue;
        }
        let once = crate::placed_acts::Clip { dict, clip, once: true, duration: None };
        let Some(block) = crate::anim::play_on(m, p.ped, &once) else { continue };
        with(|s| {
            s.blocks.played(now, p.ped, crate::server_npcs::Clip { dict, clip, looped: false }, block);
            if let Some(p) = s.picking.get_mut(&id) {
                p.started = true;
            }
        });
        m.log(&format!("player attach: #{id} plays the pick-up ({PICK_UP:016x})"));
    }
}

/// Each frame: the bodies being lifted are hung where the lift has them
/// now; a lift done is hung where its hold says.
fn lift_step(m: &Mod, now: Instant) {
    let lifts: Vec<(u32, Lift, Done)> = with(|s| {
        if s.lifts.is_empty() {
            return Vec::new();
        }
        s.lifts.iter().filter_map(|(id, l)| Some((*id, *l, *s.done.get(id)?))).collect()
    });
    for (id, l, d) in lifts {
        let t = now.saturating_duration_since(l.since);
        let (offset, rotation) = lift_at(l.from, l.from_turn, d.hold.offset, d.hold.rotation, t.as_secs_f32());
        attach(m, d.ped, d.carrier, &Hold { offset, rotation, ..d.hold });
        if t >= LIFT {
            with(|s| s.lifts.remove(&id));
        }
    }
}

/// Whether our own character hangs on someone now (an attach or the game's
/// own carry by another player).
pub fn me_held() -> bool {
    with(|s| s.me_held)
}

/// The mod unloads: nothing it hung stays hung. One the game would not let
/// go of (or say about) is kept, so a later tick tries it again.
pub fn stop(m: &Mod) {
    let picking = with(|s| std::mem::take(&mut s.picking));
    for p in picking.values().filter(|p| p.started) {
        end_clip(m, p.ped, PICK_UP);
    }
    let done = with(|s| {
        s.server.clear();
        s.local = None;
        s.me_held = false;
        // The game may still read them: left to it, never freed here.
        s.blocks.unload();
        std::mem::take(&mut s.done)
    });
    let me = game::player_ped(m);
    // The game's own carry on us stays the game's.
    let done: BTreeMap<u32, Done> = done.into_iter().filter(|(_, d)| !(d.hold.native.is_some() && Some(d.carrier) == me)).collect();
    for d in done.values() {
        if let Some([clip, _]) = d.hold.native {
            end_clip(m, d.ped, clip);
        }
    }
    let left = let_go_all(m, done, STOP_TRIES);
    if !left.is_empty() {
        m.log(&format!("player attach: {} character(s) could not be let go at unload", left.len()));
    }
    with(|s| s.done.extend(left));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn g(n: u64) -> Guid {
        Guid { low: n, high: 1 }
    }

    const HOLD: Hold = Hold { to: 2, tag: 0, offset: [0.0; 3], rotation: [0.0; 3], native: None };

    /// What this game holds of `ped` on `carrier` with [`HOLD`].
    fn held_as(ped: Guid, carrier: Guid, ours: bool) -> Done {
        Done { ped, carrier, hold: HOLD, clip_at: None, ours }
    }

    /// A carried clip that never starts is asked again each second, with a
    /// new play block each time: none the game may still read is freed. A
    /// spent block goes only once it is [`crate::placed_acts::KEEP_BLOCK`]
    /// old and the game says its body no longer plays the clip, or is gone;
    /// a body no longer carried spends its block; unload leaves them all.
    #[test]
    fn a_carried_clip_asked_again_frees_no_block_the_game_may_read() {
        use crate::placed_acts::KEEP_BLOCK;
        use crate::server_npcs::{Blocks, Clip};
        let t = Instant::now();
        let at = |s: u64| t + Duration::from_secs(s);
        let c = Clip { dict: 1, clip: 2, looped: true };
        let block = || crate::anim::PlayBlock::zeroed();
        // The game still plays (reads) every one of them: all kept, a
        // minute on, far past any ring of a few.
        let mut b = Blocks::default();
        for s in 0..60 {
            b.played(at(s), g(5), c, block());
            b.free(at(s), |_| Some(true), |_, _| true);
        }
        assert_eq!(b.kept(), (1, 59));
        // Young: kept whatever the game says.
        let mut b = Blocks::default();
        for s in 0..60 {
            b.played(at(s), g(5), c, block());
            b.free(at(s), |_| Some(false), |_, _| false);
        }
        let young = KEEP_BLOCK.as_secs() as usize;
        assert_eq!(b.kept(), (1, young), "the blocks spent in the last {young} s");
        // An unread answer keeps them.
        b.free(at(200), |_| None, |_, _| false);
        assert_eq!(b.kept().1, young);
        // The body no longer carried here: its block is spent too.
        b.keep(at(200), |p| p != g(5));
        assert_eq!(b.kept(), (0, young + 1));
        b.free(at(200 + KEEP_BLOCK.as_secs()), |_| Some(false), |_, _| true);
        assert_eq!(b.kept(), (0, 0), "the body gone: freed");
        // Unload: left to the game.
        b.played(t, g(6), c, block());
        b.played(t, g(6), c, block());
        b.unload();
        assert!(b.is_empty());
    }

    #[test]
    fn reads_what_the_server_sends() {
        let hold = [json!("hold"), json!(2), json!(3), json!(0), json!([0.35, 0.45, 0]), json!([0, 0, 180]), json!("escort")];
        assert_eq!(read(&hold), Some((2, Some(Hold { to: 3, tag: 0, offset: [0.35, 0.45, 0.0], rotation: [0.0, 0.0, 180.0], native: None }))));
        assert_eq!(read(&[json!("release"), json!(2)]), Some((2, None)));
        // A hold on themselves, too far, too turned, short or the props' own: no.
        let mut bad = hold.clone();
        bad[2] = json!(2);
        assert_eq!(read(&bad), None);
        bad = hold.clone();
        bad[4] = json!([3, 0, 0]);
        assert_eq!(read(&bad), None);
        bad = hold.clone();
        bad[5] = json!([0, 0, 200]);
        assert_eq!(read(&bad), None);
        assert_eq!(read(&hold[..6]), None);
        assert_eq!(read(&[json!("set"), json!(1)]), None);
        // The game's own carry: `true` and the clips.
        let mut native = hold.to_vec();
        native[6] = json!("native");
        native.push(json!(true));
        native.push(json!(["1122334455667788", "0"]));
        assert_eq!(read(&native).unwrap().1.unwrap().native, Some([0x1122_3344_5566_7788, 0]));
        let mut bad = native.clone();
        bad[8] = json!(["zz", "0"]);
        assert_eq!(read(&bad), None);
        bad = native.clone();
        bad[7] = json!(false);
        assert_eq!(read(&bad), None);
        assert_eq!(read(&native[..8]), None);
    }

    #[test]
    fn only_its_own_kinds_are_taken_from_the_props_event() {
        assert!(!apply(&[json!("set"), json!(1), json!(7), json!("e50a171b5f9e0e4b"), json!(22798), json!([0, 0, 0]), json!([0, 0, 0])]));
        assert!(!apply(&[json!("gone"), json!(1)]));
        assert!(apply(&[json!("release"), json!(9)]));
        // A bad one of ours is still ours: never a prop.
        assert!(apply(&[json!("hold"), json!(9)]));
    }

    #[test]
    fn the_server_goes_before_a_resource_on_our_own_character() {
        let mut s = State::default();
        let h = |to| Hold { to, tag: 0, offset: [0.0; 3], rotation: [0.0; 3], native: None };
        s.local = Some(("holder".into(), h(5)));
        assert_eq!(wanted(&s, Some(1)).get(&1), Some(&h(5)));
        assert!(wanted(&s, None).is_empty(), "not in yet: nobody is us");
        s.server.insert(1, h(6));
        s.server.insert(2, h(7));
        let all = wanted(&s, Some(1));
        assert_eq!(all.get(&1), Some(&h(6)));
        assert_eq!(all.len(), 2);
        // Hanging on ourselves is nothing.
        s.server.clear();
        s.local = Some(("holder".into(), h(1)));
        assert!(wanted(&s, Some(1)).is_empty());
    }

    #[test]
    fn plans() {
        let (ped, carrier) = (g(1), g(2));
        let hold = Hold { to: 2, tag: 0, offset: [0.0; 3], rotation: [0.0; 3], native: None };
        let done = Done { ped, carrier, hold, clip_at: None, ours: true };
        let plan = |want, done, parent| plan(want, done, parent, Some(&hold));
        // Hung where it should be: nothing to do.
        assert_eq!(plan(Some((ped, carrier)), Some(done), Some(carrier)), Plan { detach: None, attach: false });
        // Loose, or on someone else: hung again.
        assert_eq!(plan(Some((ped, carrier)), None, Some(Guid::NONE)), Plan { detach: None, attach: true });
        assert_eq!(plan(Some((ped, carrier)), Some(done), Some(g(9))), Plan { detach: None, attach: true });
        // The game didn't say: wait.
        assert_eq!(plan(Some((ped, carrier)), None, None), Plan { detach: None, attach: false });
        // A new body for either: the old one goes, the new one is hung.
        assert_eq!(plan(Some((g(3), carrier)), Some(done), Some(Guid::NONE)), Plan { detach: Some(ped), attach: true });
        assert_eq!(plan(Some((ped, g(4))), Some(done), Some(carrier)), Plan { detach: Some(ped), attach: true });
        // No longer wanted: let go.
        assert_eq!(plan(None, Some(done), None), Plan { detach: Some(ped), attach: false });
        assert_eq!(plan(None, None, None), Plan { detach: None, attach: false });
        // Hung there with other numbers: hung again in place.
        let moved = Hold { offset: [0.0, 0.3, 0.0], ..hold };
        assert_eq!(super::plan(Some((ped, carrier)), Some(done), Some(carrier), Some(&moved)), Plan { detach: None, attach: true });
    }

    #[test]
    fn the_games_own_carry_on_us_is_left_to_the_game() {
        let native = Hold { to: 5, tag: 0, offset: [0.2, 0.1, 0.6], rotation: [0.0; 3], native: Some([1, 0]) };
        assert!(carried_by_us(&native, Some(5)), "we carry: the game holds it");
        assert!(!carried_by_us(&native, Some(6)), "someone else carries: hung here");
        assert!(!carried_by_us(&Hold { native: None, ..native }, Some(5)), "an attach on us is hung as before");
        assert_eq!(clip_key(&json!("ffffffffffffffff")), Some(u64::MAX));
        assert_eq!(clip_key(&json!("")), None);
        assert_eq!(clip_key(&json!("1ffffffffffffffff")), None);
        assert_eq!(clip_key(&json!(5)), None);
    }

    static LOCAL_TESTS: Mutex<()> = Mutex::new(());

    #[test]
    fn a_failed_start_discards_its_local_attachment() {
        let _turn = LOCAL_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let name = "attach-failing";
        let (kept, stopped, failed) =
            crate::resources::input_tests::claims_at_start(name, "assert(ped.attach(42))", || {
                with(|s| {
                    s.local
                        .as_ref()
                        .is_some_and(|(owner, h)| owner == name && h.to == 42)
                })
            });
        release(name);
        assert!(kept, "another failure keeps the attachment");
        assert!(!stopped, "a stop clears the attachment");
        assert!(!failed, "the failed start left a local attachment");
    }

    #[test]
    fn local_holds_belong_to_their_resource() {
        let _turn = LOCAL_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let h = Hold { to: 4, tag: 0, offset: [0.0; 3], rotation: [0.0; 3], native: None };
        ask_local("a", Some(h));
        release("b");
        assert!(with(|s| s.local.is_some()), "another resource can't let it go");
        release("a");
        assert!(with(|s| s.local.is_none()));
    }

    #[test]
    fn a_bond_found_already_there_is_held_but_not_ours() {
        let (ped, carrier) = (g(1), g(2));
        // Another script hung the same character on the same carrier.
        let found = receipt(None, ped, carrier, HOLD, false, Some(carrier));
        assert_eq!(found, Some(held_as(ped, carrier, false)));
        assert_eq!(receipt(found, ped, carrier, HOLD, false, Some(carrier)), found);
        // This game hung it: ours, and stays ours while it hangs there.
        let made = receipt(None, ped, carrier, HOLD, true, Some(Guid::NONE));
        assert_eq!(made, Some(held_as(ped, carrier, true)));
        assert_eq!(receipt(made, ped, carrier, HOLD, false, Some(carrier)), made);
        // Made again after another script's bond went: ours from then on.
        assert_eq!(receipt(found, ped, carrier, HOLD, true, Some(Guid::NONE)), made);
        // A bond on another body is not carried over.
        assert_eq!(receipt(made, g(3), carrier, HOLD, false, Some(carrier)), Some(held_as(g(3), carrier, false)));
        // Not hung, nor hung now: nothing held.
        assert_eq!(receipt(made, ped, carrier, HOLD, false, Some(Guid::NONE)), None);
        assert_eq!(receipt(made, ped, carrier, HOLD, false, None), None);
        // The carried clip's last ask stays with the same body, not another.
        let asked = Some(Done { clip_at: Some(Instant::now()), ..made.unwrap() });
        assert_eq!(receipt(asked, ped, carrier, HOLD, false, Some(carrier)), asked);
        assert_eq!(receipt(asked, g(3), carrier, HOLD, false, Some(carrier)).and_then(|d| d.clip_at), None);
    }

    mod host {
        //! A fake host for letting go: what the game says, and whether it
        //! takes a detach.
        use super::*;
        use larp_mod_api::{Api, CommandFn, RawPad, RawRow, ScriptStartFn, TickFn, VERSION};
        use std::cell::Cell;
        use std::ffi::{c_char, c_void};

        thread_local! {
            /// `DOES_ENTITY_EXIST`: None when the game does not answer.
            static EXISTS: Cell<Option<bool>> = const { Cell::new(Some(true)) };
            /// `GET_ENTITY_ATTACHED_TO`: None when the game does not answer.
            static PARENT: Cell<Option<Guid>> = const { Cell::new(None) };
            /// `DETACH_ENTITY` takes.
            static TAKES: Cell<bool> = const { Cell::new(true) };
            static DETACHES: Cell<u32> = const { Cell::new(0) };
        }

        extern "C" fn invoke(hash: u64, _: *const u64, _: u32, out: *mut u64) -> bool {
            let words = match hash {
                n::DOES_ENTITY_EXIST => match EXISTS.get() {
                    Some(e) => [u64::from(e), 0],
                    None => return false,
                },
                n::GET_ENTITY_ATTACHED_TO => match PARENT.get() {
                    Some(p) => [p.low, p.high],
                    None => return false,
                },
                n::DETACH_ENTITY => {
                    DETACHES.set(DETACHES.get() + 1);
                    if TAKES.get() {
                        PARENT.set(Some(Guid::NONE));
                    }
                    [0, 0]
                }
                _ => return false,
            };
            // The host ABI supplies four return words.
            unsafe {
                std::ptr::write_bytes(out, 0, 4);
                out.write(words[0]);
                out.add(1).write(words[1]);
            }
            true
        }

        macro_rules! unused {
            ($name:ident($($arg:ident: $ty:ty),*) -> $result:ty) => {
                extern "C" fn $name($($arg: $ty),*) -> $result { unreachable!("unexpected host callback") }
            };
        }
        unused!(log(_module: *const c_char, _text: *const c_char) -> ());
        unused!(register(_tick: TickFn, _user: *mut c_void) -> ());
        unused!(key(_key: u32) -> bool);
        unused!(native(_hash: u64) -> bool);
        unused!(ticks() -> u64);
        unused!(command(_name: *const c_char, _command: CommandFn, _user: *mut c_void) -> ());
        unused!(reply(_text: *const c_char) -> ());
        unused!(panel(_surface: u32, _columns: u16, _rows: *const RawRow, _count: u32) -> bool);
        unused!(hide(_surface: u32) -> ());
        unused!(notify(_text: *const c_char, _ms: u32) -> ());
        unused!(toggle(_on: bool) -> ());
        unused!(pad(_out: *mut RawPad) -> bool);
        unused!(data() -> *const c_char);
        unused!(seconds() -> f64);
        unused!(script(_filter: ScriptStartFn, _user: *mut c_void) -> ());
        unused!(typed(_out: *mut u32, _max: u32) -> u32);
        static API: Api = Api {
            size: std::mem::size_of::<Api>() as u32, version: VERSION, log, on_tick: register,
            invoke, key_pressed: key, key_down: key, native_exists: native, tick_count: ticks,
            on_command: command, reply, show_panel: panel, hide_panel: hide, notify,
            capture_input: toggle, pad, pad_pressed: key, data_dir: data, on_unload: register,
            seconds, on_script_start: script, bare_content: toggle, want_text: toggle, typed,
        };

        fn game(exists: Option<bool>, parent: Option<Guid>, takes: bool) -> Mod {
            EXISTS.set(exists);
            PARENT.set(parent);
            TAKES.set(takes);
            DETACHES.set(0);
            Mod::new(&API, "player-attach-test").unwrap()
        }

        #[test]
        fn a_refused_detach_is_tried_again() {
            let (ped, carrier) = (g(1), g(2));
            let m = game(Some(true), Some(carrier), false);
            assert!(!detach(&m, ped, carrier), "still hung");
            assert_eq!(DETACHES.get(), 1);
            TAKES.set(true);
            assert!(detach(&m, ped, carrier));
            // Hung on somebody else, or gone: done, nothing asked.
            let m = game(Some(true), Some(g(9)), true);
            assert!(detach(&m, ped, carrier));
            let m = game(Some(false), None, true);
            assert!(detach(&m, ped, carrier));
            assert_eq!(DETACHES.get(), 0);
        }

        #[test]
        fn an_unanswered_read_is_not_taken_for_let_go() {
            let (ped, carrier) = (g(1), g(2));
            // Whether it exists: unknown.
            let m = game(None, Some(carrier), true);
            assert!(!detach(&m, ped, carrier));
            // What it hangs on: unknown.
            let m = game(Some(true), None, true);
            assert!(!detach(&m, ped, carrier));
            assert_eq!(DETACHES.get(), 0);
        }

        #[test]
        fn somebody_elses_bond_is_not_let_go() {
            let (ped, carrier) = (g(1), g(2));
            let m = game(Some(true), Some(carrier), true);
            assert!(let_go(&m, &held_as(ped, carrier, false)));
            assert_eq!(DETACHES.get(), 0);
            assert_eq!(PARENT.get(), Some(carrier), "still hung where the other script put it");
            assert!(let_go(&m, &held_as(ped, carrier, true)));
            assert_eq!(DETACHES.get(), 1);
        }

        #[test]
        fn unload_keeps_what_it_could_not_let_go() {
            let (ped, carrier) = (g(1), g(2));
            let held = held_as(ped, carrier, true);
            // Refused every time: tried a few times, then kept.
            let m = game(Some(true), Some(carrier), false);
            let left = let_go_all(&m, BTreeMap::from([(4, held)]), STOP_TRIES);
            assert_eq!(left, BTreeMap::from([(4, held)]));
            assert_eq!(DETACHES.get(), STOP_TRIES);
            // Unanswered, then taken: gone.
            let m = game(Some(true), None, true);
            assert_eq!(let_go_all(&m, BTreeMap::from([(4, held)]), STOP_TRIES).len(), 1);
            PARENT.set(Some(carrier));
            assert!(let_go_all(&m, BTreeMap::from([(4, held)]), STOP_TRIES).is_empty());
            assert_eq!(DETACHES.get(), 1);
        }
    }

    #[test]
    fn a_body_is_lifted_along_the_games_path() {
        let (from, from_turn) = ([0.4, 1.1, -0.7], [60.0, 20.0, 150.0]);
        let (to, to_turn) = ([-0.12, -0.02, 0.67], [-9.0, 1.0, -8.0]);
        let at = |t: f32| lift_at(from, from_turn, to, to_turn, t);
        assert_eq!(at(0.0), (from, from_turn));
        // Drawn to the hands, still on the ground, turned with the carrier,
        // and kept there until the hands raise it.
        for t in [LIFT_DRAWN, (LIFT_DRAWN + LIFT_TAKEN) / 2.0, LIFT_TAKEN] {
            let (o, r) = at(t);
            assert!((o[1] - 0.35).abs() < 1e-4 && (o[2] - from[2]).abs() < 1e-4 && o[0].abs() < 1e-4, "{o:?} at {t}");
            assert!(r.iter().all(|v| v.abs() < 1e-3), "{r:?}");
        }
        // Raised to the waist, then up: never below where it lay, ends on the shoulders.
        let mut z = from[2];
        for i in 0..=11 {
            let (o, _) = at(i as f32 / 10.0);
            assert!(o[2] >= z - 1e-4, "it never sinks: {o:?} at {i}");
            z = o[2];
        }
        assert_eq!(at(LIFT.as_secs_f32()), (to, to_turn));
        assert_eq!(at(10.0), (to, to_turn));
    }

    #[test]
    fn a_lifted_body_turns_the_short_way() {
        let (_, r) = lift_at([0.0; 3], [0.0, 0.0, 170.0], [0.0; 3], [0.0, 0.0, -170.0], LIFT.as_secs_f32());
        assert_eq!(r, [0.0, 0.0, -170.0]);
        let (_, mid) = lift_at([0.0; 3], [0.0; 3], [0.0; 3], [0.0, 0.0, -170.0], 0.9);
        assert!(mid[2] < 0.0 && mid[2] > -170.0, "{mid:?}");
    }

    #[test]
    fn turns_go_to_the_game_in_radians() {
        let t = turn([90.0, -180.0, 0.0]);
        assert!((t.x - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert!((t.y + std::f32::consts::PI).abs() < 1e-6);
        assert!(fits([1.1, 1.1, 1.1], [180.0, -180.0, 0.0]));
        assert!(!fits([2.1, 0.0, 0.0], [0.0; 3]));
    }
}
