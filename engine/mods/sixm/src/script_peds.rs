//! Owner-side runner for server-managed synced AI peds (`world_ped.*`).
//!
//! Directives arrive over reliable event [`EVENT`] after opting in with [`READY`].
//! For every live `NetObject { kind: Ped, tag: SCRIPT_PED_TAG, owner: me }`, the
//! owning client spawns the ped (or promotes an existing remote clone on handoff),
//! safely seats it in any bound `world_car`, executes its active task under
//! [`world::can_take_task`], applies driving parameters, handles revives, and
//! publishes [`larp_net::proto::Datagram::Object`] states carrying `seat_parent` (`SP01`).

use std::collections::{BTreeMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use larp_mod_api::natives as n;
use larp_mod_api::{Args, Guid, Mod, Vector3, game};
use larp_net::server::world_peds::DrivingConfig;
use larp_net::{Client, EntityRef, Impact, PlayerState, View, flags};
use serde_json::Value as Json;

use crate::{puppets, world};

pub const EVENT: &str = "sixm:world_peds";
pub const READY: &str = larp_net::server::world_peds::READY;

const SEND_CAR_EVERY: Duration = Duration::from_millis(50);
const SEND_FOOT_EVERY: Duration = Duration::from_millis(100);
const FIND_WAIT: Duration = Duration::from_secs(5);
const ABANDON_KEEP: Duration = Duration::from_secs(7);
const RETRY_WAIT: Duration = Duration::from_secs(2);
const FOUND_WITHIN: f32 = 12.0;
const MOST_DIRECTIVES: usize = 512;
const MOST_ABANDONED: usize = 16;

type Block = Box<crate::anim::PlayBlock>;

struct AnimBlock {
    ped: Guid,
    dict: u32,
    clip: u32,
    block: Block,
}

enum TaskOutcome {
    None,
    Anim(AnimBlock),
    Halted(Guid),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TaskSpec {
    Idle,
    Clear,
    DriveTo([f32; 3], f32, Option<i32>, f32),
    Chase(u32),
    Follow(u32, f32, Option<i32>, f32),
    Flee(u32, f32, Option<i32>),
    HeliChase(u32, [f32; 3]),
    Halt(i32),
    EnterVehicle(Option<u32>, i8, f32),
    LeaveVehicle,
    GoToEntity(u32, f32, f32),
    GoToCoord([f32; 3], f32),
    Combat(u32),
    HandsUp,
    Cower,
    Scenario(u32),
    Wander(Option<f32>, Option<i32>),
}

impl TaskSpec {
    // Wander chooses its native from the actual seat. Do not consume a
    // driver's task as a foot wander while the shared car is still loading.
    fn waits_for_seat(&self, assigned: bool) -> bool {
        self.needs_vehicle() || (assigned && matches!(self, Self::Wander(..)))
    }

    fn needs_vehicle(&self) -> bool {
        matches!(
            self,
            Self::DriveTo(..)
                | Self::Chase(_)
                | Self::Follow(..)
                | Self::Flee(..)
                | Self::HeliChase(..)
                | Self::Halt(_)
        )
    }

    fn target_player(&self) -> Option<u32> {
        match *self {
            Self::Chase(t)
            | Self::Follow(t, ..)
            | Self::Flee(t, ..)
            | Self::HeliChase(t, _)
            | Self::GoToEntity(t, ..)
            | Self::Combat(t) => Some(t),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Directive {
    pub rev: u64,
    pub model: u64,
    pub pos: [f32; 3],
    pub heading: f32,
    pub preset: Option<u32>,
    pub invincible: bool,
    pub weapon: Option<u64>,
    pub ammo: u32,
    pub car: Option<(u32, i8)>,
    pub driving: DrivingConfig,
    pub task: TaskSpec,
    pub task_seq: u32,
    pub revive_seq: u32,
}

#[derive(Debug, PartialEq)]
enum EventMsg {
    Reset,
    Gone(u32),
    Upsert(u32, Directive),
}

enum SpawnPhase {
    Pending,
    Requested(HashSet<Guid>, [f32; 3], u64, Instant),
    Retry(Instant),
    Live(Guid),
}

struct OwnedPed {
    phase: SpawnPhase,
    configured: bool,
    last_invincible: Option<bool>,
    weapon_requested: Option<(Guid, u64)>,
    weapon_given: Option<(Guid, u64, u32)>,
    last_driving: Option<DrivingConfig>,
    applied_chase_flags: i32,
    applied_task_seq: Option<u32>,
    applied_target_guid: Option<Guid>,
    last_revive_seq: Option<u32>,
    anim_block: Option<AnimBlock>,
    halted_car: Option<Guid>,
    last_sent: Option<Instant>,
}

impl OwnedPed {
    fn new(phase: SpawnPhase) -> Self {
        Self {
            phase,
            configured: false,
            last_invincible: None,
            weapon_requested: None,
            weapon_given: None,
            last_driving: None,
            applied_chase_flags: 0,
            applied_task_seq: None,
            applied_target_guid: None,
            last_revive_seq: None,
            anim_block: None,
            halted_car: None,
            last_sent: None,
        }
    }

    fn guid(&self) -> Option<Guid> {
        match self.phase {
            SpawnPhase::Live(g) => Some(g),
            _ => None,
        }
    }
}

#[derive(Default)]
struct State {
    directives: BTreeMap<u32, Directive>,
    owned: BTreeMap<u32, OwnedPed>,
    managed: HashSet<Guid>,
    retired_blocks: Vec<(Instant, AnimBlock)>,
    abandoned_spawns: Vec<(HashSet<Guid>, [f32; 3], u64, Instant)>,
    seq: u32,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(State::default))
}

fn with_ped(id: u32, f: impl FnOnce(&mut OwnedPed)) {
    with(|s| {
        if let Some(p) = s.owned.get_mut(&id) {
            f(p);
        }
    });
}

fn push_abandoned(s: &mut State, phase: SpawnPhase) {
    if let SpawnPhase::Requested(before, at, model, asked) = phase {
        if s.abandoned_spawns.len() >= MOST_ABANDONED {
            s.abandoned_spawns.remove(0);
        }
        s.abandoned_spawns.push((before, at, model, asked));
    }
}

fn release_halt(m: &Mod, car: Option<Guid>) {
    if let Some(car) = car
        && !puppets::retired(car)
        && world::existence(m, car) == Some(true)
    {
        m.call(n::STOP_BRINGING_VEHICLE_TO_HALT, &Args::new().guid(car));
    }
}

fn stop_anim_block(m: &Mod, a: &AnimBlock) {
    if world::exists(m, a.ped) {
        crate::anim::stop_on(m, a.ped, a.dict, a.clip, 2.0);
    }
}

fn halt_seconds(ms: i32) -> i32 {
    ((ms + 999) / 1000).clamp(1, 60)
}

fn should_revive(last: Option<u32>, next: u32, dead: bool, injured: bool) -> bool {
    match last {
        None => next > 0 && (dead || injured),
        Some(prev) => next > prev,
    }
}

fn resolve_seat_parent(vehicle_oid: Option<u32>, bound_car: Option<u32>) -> u32 {
    match vehicle_oid {
        Some(oid) => oid,
        None if bound_car.is_some() => larp_net::UNRESOLVED_SEAT_PARENT,
        None => 0,
    }
}

pub fn is_managed(g: Guid) -> bool {
    with(|s| s.managed.contains(&g))
}

pub fn clear() {
    with(|s| s.directives.clear());
}

/// Drops session tracking on title/session transitions without freeing script-anim
/// blocks the engine may still read.
pub fn forget_session() {
    with(|s| {
        s.directives.clear();
        s.managed.clear();
        s.abandoned_spawns.clear();
        for mut ped in std::mem::take(&mut s.owned).into_values() {
            if let Some(a) = ped.anim_block.take() {
                std::mem::forget(a.block);
            }
        }
        for (_, a) in std::mem::take(&mut s.retired_blocks) {
            std::mem::forget(a.block);
        }
    });
}

/// Stops halts and active scripted clips, retires live owned peds, and leaks any
/// live script-anim blocks so the engine never reads freed memory after DLL unload.
pub(crate) fn unload(m: &Mod) {
    let (guids, cars, anims) = with(|s| {
        s.directives.clear();
        s.managed.clear();
        s.abandoned_spawns.clear();
        let (mut guids, mut cars, mut anims) = (Vec::new(), Vec::new(), Vec::new());
        for mut ped in std::mem::take(&mut s.owned).into_values() {
            if let Some(c) = ped.halted_car.take() {
                cars.push(c);
            }
            if let Some(a) = ped.anim_block.take() {
                anims.push(a);
            }
            if let Some(g) = ped.guid() {
                guids.push(g);
            }
        }
        for (_, a) in std::mem::take(&mut s.retired_blocks) {
            std::mem::forget(a.block);
        }
        (guids, cars, anims)
    });
    for car in cars {
        release_halt(m, Some(car));
    }
    for a in anims {
        stop_anim_block(m, &a);
        std::mem::forget(a.block);
    }
    if crate::story::free(m) {
        for g in guids {
            if world::existence(m, g) == Some(true) {
                puppets::retire(m, g);
            }
        }
    }
}

/// Retires every locally owned world ped (never touching vehicles) and clears state.
pub fn clear_all(m: &Mod) {
    let now = Instant::now();
    let (guids, cars, stop_anims) = with(|s| {
        s.directives.clear();
        s.managed.clear();
        let (mut guids, mut cars, mut stop_anims) = (Vec::new(), Vec::new(), Vec::new());
        for mut ped in std::mem::take(&mut s.owned).into_values() {
            if let Some(c) = ped.halted_car.take() {
                cars.push(c);
            }
            if let Some(a) = ped.anim_block.take() {
                stop_anims.push((a.ped, a.dict, a.clip));
                s.retired_blocks.push((now, a));
            }
            if let Some(g) = ped.guid() {
                guids.push(g);
            } else {
                push_abandoned(s, ped.phase);
            }
        }
        (guids, cars, stop_anims)
    });
    for car in cars {
        release_halt(m, Some(car));
    }
    for (ped, dict, clip) in stop_anims {
        if world::exists(m, ped) {
            crate::anim::stop_on(m, ped, dict, clip, 2.0);
        }
    }
    for g in guids {
        if world::existence(m, g) == Some(true) {
            puppets::retire(m, g);
        }
    }
}

pub fn apply(args: &[Json]) {
    let Some(msg) = parse_event(args) else { return };
    with(|s| match msg {
        EventMsg::Reset => s.directives.clear(),
        EventMsg::Gone(id) => {
            s.directives.remove(&id);
        }
        EventMsg::Upsert(id, d)
            if s.directives.len() < MOST_DIRECTIVES || s.directives.contains_key(&id) =>
        {
            s.directives.insert(id, d);
        }
        _ => {}
    });
}

pub fn apply_impact(m: &Mod, impact: &Impact, source: Option<Guid>) -> bool {
    let EntityRef::Object(id) = impact.target else {
        return false;
    };
    let (guid, inv) = with(|s| {
        let g = s.owned.get(&id).and_then(OwnedPed::guid);
        (g, s.directives.get(&id).is_some_and(|d| d.invincible))
    });
    let Some(g) = guid else { return false };
    if !inv && world::exists(m, g) && !world::is_dead(m, g) {
        world::apply_damage(m, g, impact.damage, impact.bone, source, impact.weapon);
    }
    true
}

fn f32_at(o: &serde_json::Map<String, Json>, k: &str) -> Option<f32> {
    o.get(k)?
        .as_f64()
        .map(|v| v as f32)
        .filter(|v| v.is_finite())
}
fn u32_at(o: &serde_json::Map<String, Json>, k: &str) -> Option<u32> {
    u32::try_from(o.get(k)?.as_u64()?).ok()
}
fn i32_at(o: &serde_json::Map<String, Json>, k: &str) -> Option<i32> {
    i32::try_from(o.get(k)?.as_i64()?).ok()
}
fn vec3_json(v: &Json) -> Option<[f32; 3]> {
    let a = v.as_array().filter(|a| a.len() == 3)?;
    let f = |i: usize| a[i].as_f64().map(|x| x as f32).filter(|x| x.is_finite());
    Some([f(0)?, f(1)?, f(2)?])
}
fn hex_at(o: &serde_json::Map<String, Json>, k: &str) -> Option<u64> {
    u64::from_str_radix(o.get(k)?.as_str()?, 16)
        .ok()
        .filter(|&v| v != 0)
}

fn parse_task(v: Option<&Json>) -> Option<TaskSpec> {
    let Some(o) = v.and_then(Json::as_object) else {
        return Some(TaskSpec::Idle);
    };
    let target = || u32_at(o, "target").filter(|&t| t != 0);
    let spd = |def: f32, hi: f32| f32_at(o, "speed").unwrap_or(def).clamp(0.5, hi);
    Some(match o.get("kind")?.as_str()? {
        "idle" => TaskSpec::Idle,
        "clear" => TaskSpec::Clear,
        "hands_up" => TaskSpec::HandsUp,
        "cower" => TaskSpec::Cower,
        "leave_vehicle" => TaskSpec::LeaveVehicle,
        "drive_to" => {
            let p = [f32_at(o, "x")?, f32_at(o, "y")?, f32_at(o, "z")?];
            let stop = f32_at(o, "stop_range").unwrap_or(5.0).clamp(0.5, 200.0);
            TaskSpec::DriveTo(p, spd(20.0, 90.0).max(1.0), i32_at(o, "style"), stop)
        }
        "chase" => TaskSpec::Chase(target()?),
        "follow" => {
            let dist = f32_at(o, "distance").unwrap_or(15.0).clamp(2.0, 200.0);
            TaskSpec::Follow(
                target()?,
                spd(25.0, 90.0).max(1.0),
                i32_at(o, "style"),
                dist,
            )
        }
        "flee" => TaskSpec::Flee(target()?, spd(30.0, 90.0).max(1.0), i32_at(o, "style")),
        "heli_chase" => {
            let off = o
                .get("offset")
                .and_then(vec3_json)
                .unwrap_or([0.0, -25.0, 35.0]);
            TaskSpec::HeliChase(target()?, off)
        }
        "halt" => TaskSpec::Halt(i32_at(o, "duration_ms").unwrap_or(3000).clamp(100, 60_000)),
        "enter_vehicle" => {
            let seat = i32_at(o, "seat").unwrap_or(-1).clamp(-1, 14) as i8;
            TaskSpec::EnterVehicle(u32_at(o, "car").filter(|&c| c != 0), seat, spd(2.0, 3.0))
        }
        "go_to" => {
            let (s, stop) = (
                spd(2.0, 10.0),
                f32_at(o, "stop_range").unwrap_or(2.0).clamp(0.5, 100.0),
            );
            if let Some(t) = target() {
                TaskSpec::GoToEntity(t, s, stop)
            } else {
                TaskSpec::GoToCoord([f32_at(o, "x")?, f32_at(o, "y")?, f32_at(o, "z")?], s)
            }
        }
        "combat" => TaskSpec::Combat(target()?),
        "scenario" => TaskSpec::Scenario(u32::try_from(hex_at(o, "scenario")?).ok()?),
        "wander" => TaskSpec::Wander(
            f32_at(o, "speed").map(|s| s.clamp(1.0, 90.0)),
            i32_at(o, "style"),
        ),
        _ => return None,
    })
}

fn parse_event(args: &[Json]) -> Option<EventMsg> {
    match (args.first()?.as_str()?, args.len()) {
        ("reset", 1) => Some(EventMsg::Reset),
        ("gone", 2) => Some(EventMsg::Gone(u32::try_from(args[1].as_u64()?).ok()?)),
        ("ped", 3) => {
            let (id, o) = (u32::try_from(args[1].as_u64()?).ok()?, args[2].as_object()?);
            let driving = o
                .get("driving")
                .and_then(|v| serde_json::from_value::<DrivingConfig>(v.clone()).ok())
                .map_or_else(DrivingConfig::default, DrivingConfig::clamped);
            let seat = i32_at(o, "seat").unwrap_or(-1).clamp(-1, 14) as i8;
            let car = u32_at(o, "car").filter(|&c| c != 0).map(|c| (c, seat));
            Some(EventMsg::Upsert(
                id,
                Directive {
                    rev: o.get("rev").and_then(Json::as_u64).unwrap_or(0),
                    model: hex_at(o, "model")?,
                    pos: vec3_json(o.get("pos")?)?,
                    heading: f32_at(o, "heading")?.rem_euclid(360.0),
                    preset: hex_at(o, "preset").and_then(|v| u32::try_from(v).ok()),
                    invincible: o.get("invincible").and_then(Json::as_bool).unwrap_or(false),
                    weapon: hex_at(o, "weapon"),
                    ammo: u32_at(o, "ammo").unwrap_or(0),
                    car,
                    driving,
                    task: parse_task(o.get("task"))?,
                    task_seq: u32_at(o, "task_seq").unwrap_or(1),
                    revive_seq: u32_at(o, "revive_seq").unwrap_or(0),
                },
            ))
        }
        _ => None,
    }
}

fn resolve_target(m: &Mod, view: &View, target_id: u32) -> Option<Guid> {
    let ped = if view.id == Some(target_id) {
        game::player_ped(m)
    } else {
        puppets::ped_of(target_id)
    }?;
    (world::existence(m, ped) == Some(true)).then_some(ped)
}

fn find_spawned_ped(
    m: &Mod,
    model: u64,
    at: [f32; 3],
    before: &HashSet<Guid>,
    managed: &HashSet<Guid>,
) -> Option<Guid> {
    let target = Vector3::new(at[0], at[1], at[2]);
    let me = game::player_ped(m);
    let mut best: Option<(f32, Guid)> = None;
    for g in crate::pool::ped_snapshot()? {
        if Some(g) == me
            || before.contains(&g)
            || managed.contains(&g)
            || crate::skin::is_own(g)
            || crate::objects::is_object(g)
            || crate::npcs::is_shared(g)
            || puppets::is_puppet(g)
            || puppets::retired(g)
            || crate::is_ours(g)
            || world::model_of(m, g) != Some(model)
            || !m
                .call(
                    n::DOES_ENTITY_BELONG_TO_THIS_SCRIPT,
                    &Args::new().guid(g).bool(false),
                )
                .is_some_and(|r| r.bool())
        {
            continue;
        }
        if let Some(d) = game::coords(m, g).map(|c| c.distance(target))
            && d <= FOUND_WITHIN
            && best.is_none_or(|(bd, _)| d < bd)
        {
            best = Some((d, g));
        }
    }
    best.map(|(_, g)| g)
}

fn apply_driving(m: &Mod, ped: Guid, d: DrivingConfig, prev_chase_flags: i32) {
    let p = || Args::new().guid(ped);
    m.call(n::SET_DRIVER_ABILITY, &p().float(d.ability));
    m.call(n::SET_DRIVER_AGGRESSIVENESS, &p().float(d.aggressiveness));
    m.call(n::SET_DRIVE_TASK_CRUISE_SPEED, &p().float(d.cruise_speed));
    m.call(n::SET_DRIVE_TASK_DRIVING_STYLE, &p().int(d.style));
    m.call(
        n::SET_TASK_VEHICLE_CHASE_IDEAL_PURSUIT_DISTANCE,
        &p().float(d.chase_distance),
    );
    let cleared = prev_chase_flags & !d.chase_flags;
    if cleared != 0 {
        m.call(
            n::SET_TASK_VEHICLE_CHASE_BEHAVIOR_FLAG,
            &p().int(cleared).int(0),
        );
    }
    if d.chase_flags != 0 {
        m.call(
            n::SET_TASK_VEHICLE_CHASE_BEHAVIOR_FLAG,
            &p().int(d.chase_flags).int(1),
        );
    }
}

fn run_task(m: &Mod, view: &View, ped: Guid, dir: &Directive) -> Option<TaskOutcome> {
    if !world::can_take_task(m, ped) {
        return None;
    }
    let d = dir.driving;
    let p = || Args::new().guid(ped);
    match &dir.task {
        TaskSpec::Idle | TaskSpec::Clear => {
            world::end_tasks(m, ped)?;
            Some(TaskOutcome::None)
        }
        TaskSpec::DriveTo([x, y, z], speed, style, stop) => {
            let car = world::vehicle_of(m, ped)?;
            let a = p()
                .guid(car)
                .vector(Vector3::new(*x, *y, *z))
                .float(*speed)
                .int(0)
                .u64(0)
                .int(style.unwrap_or(d.style))
                .float(*stop)
                .float(-1.0);
            m.call(n::TASK_VEHICLE_DRIVE_TO_COORD, &a)?;
            Some(TaskOutcome::None)
        }
        TaskSpec::Chase(target) => {
            let (_, tp) = (
                world::vehicle_of(m, ped)?,
                resolve_target(m, view, *target)?,
            );
            m.call(n::TASK_VEHICLE_CHASE, &p().guid(tp).int(0))?;
            Some(TaskOutcome::None)
        }
        TaskSpec::Follow(target, speed, style, dist) => {
            let (car, tp) = (
                world::vehicle_of(m, ped)?,
                resolve_target(m, view, *target)?,
            );
            let a = p()
                .guid(car)
                .guid(tp)
                .int(7)
                .float(*speed)
                .int(style.unwrap_or(d.style))
                .float(*dist)
                .float(-1.0)
                .int(1);
            m.call(n::TASK_VEHICLE_MISSION_PED_TARGET, &a)?;
            Some(TaskOutcome::None)
        }
        TaskSpec::Flee(target, speed, style) => {
            let (car, tp) = (
                world::vehicle_of(m, ped)?,
                resolve_target(m, view, *target)?,
            );
            let a = p()
                .guid(car)
                .guid(tp)
                .int(8)
                .float(*speed)
                .int(style.unwrap_or(d.style))
                .float(100_000.0)
                .float(-1.0)
                .int(1);
            m.call(n::TASK_VEHICLE_MISSION_PED_TARGET, &a)?;
            Some(TaskOutcome::None)
        }
        TaskSpec::HeliChase(target, [ox, oy, oz]) => {
            let (car, tp) = (
                world::vehicle_of(m, ped)?,
                resolve_target(m, view, *target)?,
            );
            let car_model = world::model_of(m, car)?;
            if crate::flight::kind(m, car_model) != crate::flight::Kind::Heli {
                return Some(TaskOutcome::None);
            }
            m.call(
                n::TASK_HELI_CHASE,
                &p().guid(tp).vector(Vector3::new(*ox, *oy, *oz)),
            )?;
            Some(TaskOutcome::None)
        }
        TaskSpec::Halt(ms) => {
            let car = world::vehicle_of(m, ped)?;
            let h = Args::new()
                .guid(car)
                .float(8.0)
                .int(halt_seconds(*ms))
                .bool(false)
                .bool(false);
            m.call(n::BRING_VEHICLE_TO_HALT, &h)?;
            m.call(n::TASK_VEHICLE_TEMP_ACTION, &p().guid(car).int(27).int(*ms))?;
            Some(TaskOutcome::Halted(car))
        }
        TaskSpec::EnterVehicle(car, seat, speed) => {
            let cg = crate::objects::seat_vehicle((*car).or(dir.car.map(|(c, _)| c))?)?;
            let a = p()
                .guid(cg)
                .int(20_000)
                .int(i32::from(*seat))
                .float(*speed)
                .int(1);
            m.call(n::TASK_ENTER_VEHICLE, &a)?;
            Some(TaskOutcome::None)
        }
        TaskSpec::LeaveVehicle => {
            if let Some(car) = world::vehicle_of(m, ped) {
                release_halt(m, Some(car));
                let a = p().guid(car).int(0).guid(Guid::NONE).u64(0).int(0);
                m.call(n::TASK_LEAVE_VEHICLE, &a)?;
            }
            Some(TaskOutcome::None)
        }
        TaskSpec::GoToEntity(target, speed, stop) => {
            let tp = resolve_target(m, view, *target)?;
            m.call(
                n::TASK_GO_TO_ENTITY,
                &p().guid(tp).int(-1).float(*stop).float(*speed),
            )?;
            Some(TaskOutcome::None)
        }
        TaskSpec::GoToCoord([x, y, z], speed) => {
            world::go_to_around(m, ped, Vector3::new(*x, *y, *z), *speed)?;
            Some(TaskOutcome::None)
        }
        TaskSpec::Combat(target) => {
            let tp = resolve_target(m, view, *target)?;
            world::make_fightable(m, ped);
            m.call(
                n::TASK_COMBAT_PED,
                &p().guid(tp).int(0).int(16).int(0).int(0),
            )?;
            Some(TaskOutcome::None)
        }
        TaskSpec::HandsUp => {
            let dict = crate::script_markers::joaat("gameplay@interaction_ped@surrender@idle");
            let clip = crate::script_markers::joaat("idle");
            m.call(n::REQUEST_ANIM_DICT, &Args::new().hash(dict));
            if !m
                .call(n::HAS_ANIM_DICT_LOADED, &Args::new().hash(dict))
                .is_some_and(|r| r.bool())
            {
                return None;
            }
            let c = crate::placed_acts::Clip {
                dict,
                clip,
                once: false,
                duration: None,
            };
            let block = crate::anim::play_on(m, ped, &c)?;
            Some(TaskOutcome::Anim(AnimBlock {
                ped,
                dict,
                clip,
                block,
            }))
        }
        TaskSpec::Cower => {
            m.call(n::TASK_COWER, &p().int(-1).guid(Guid::NONE).int(0))?;
            Some(TaskOutcome::None)
        }
        TaskSpec::Scenario(hash) => {
            if world::vehicle_of(m, ped).is_some() {
                return None;
            }
            world::end_tasks(m, ped);
            let a = p()
                .hash(*hash)
                .int(-1)
                .bool(true)
                .uint(0)
                .float(-1.0)
                .bool(false);
            m.call(n::TASK_START_SCENARIO_IN_PLACE_HASH, &a)?;
            Some(TaskOutcome::None)
        }
        TaskSpec::Wander(speed, style) => {
            let vehicle = world::vehicle_of(m, ped);
            if let Some((id, _)) = dir.car
                && (vehicle.is_none() || vehicle != crate::objects::seat_vehicle(id))
            {
                return None;
            }
            if let Some(car) = vehicle {
                let a = p()
                    .guid(car)
                    .float(speed.unwrap_or(d.cruise_speed))
                    .int(style.unwrap_or(d.style))
                    .int(0);
                m.call(n::TASK_VEHICLE_DRIVE_WANDER, &a)?;
            } else {
                m.call(n::TASK_WANDER_STANDARD, &p().float(10.0).int(10))?;
            }
            Some(TaskOutcome::None)
        }
    }
}

fn find_seat(m: &Mod, ped: Guid, car: Guid, pref: Option<i8>) -> Option<i8> {
    if let Some(s) = pref
        && world::seat_occupant(m, car, i32::from(s)) == Some(Some(ped))
    {
        return Some(s);
    }
    (-1..world::passenger_seats(m, car))
        .find(|&s| world::seat_occupant(m, car, s) == Some(Some(ped)))
        .map(|s| s as i8)
}

fn sample_state(
    m: &Mod,
    ped: Guid,
    seq: u32,
    time: u32,
    fallback_model: u64,
    bound_car: Option<(u32, i8)>,
) -> Option<PlayerState> {
    let mut f = world::move_flags(m, ped);
    if world::is_ragdoll(m, ped) {
        f |= flags::RAGDOLL;
    }
    if world::is_dead(m, ped) {
        f |= flags::DEAD;
    }
    if world::shooting(m, ped) {
        f |= flags::SHOOTING;
    }
    let health = world::health(m, ped)
        .unwrap_or(0)
        .clamp(0, i32::from(i16::MAX)) as i16;
    let (weapon, model) = (
        world::weapon(m, ped),
        world::model_of(m, ped).unwrap_or(fallback_model),
    );

    if let Some(car) = world::vehicle_of(m, ped)
        && let Some(seat) = find_seat(m, ped, car, bound_car.map(|(_, s)| s))
    {
        let (at, v, car_model) = (
            game::coords(m, car)?,
            world::velocity(m, car),
            world::model_of(m, car)?,
        );
        let seat_flags =
            flags::IN_VEHICLE | flags::ENGINE | if seat == -1 { flags::DRIVER } else { 0 };
        let seat_parent = resolve_seat_parent(
            crate::objects::object_id_for_vehicle(car),
            bound_car.map(|(c, _)| c),
        );
        let mut s = PlayerState {
            seq,
            time,
            pos: [at.x, at.y, at.z],
            heading: world::heading(m, car).unwrap_or(0.0),
            speed: world::speed(m, car),
            velocity: [v.x, v.y, v.z],
            health,
            flags: seat_flags | (f & (flags::DEAD | flags::SHOOTING)),
            weapon,
            vehicle: car_model,
            model,
            seat,
            seat_parent,
            ..PlayerState::default()
        };
        if let Some(r) = world::rotation(m, car) {
            (s.pitch, s.roll) = (r.x, r.y);
        }
        return Some(s);
    }

    let (c, v) = (game::coords(m, ped)?, world::velocity(m, ped));
    Some(PlayerState {
        seq,
        time,
        pos: [c.x, c.y, c.z],
        heading: world::heading(m, ped).unwrap_or(0.0),
        speed: world::speed(m, ped),
        velocity: [v.x, v.y, v.z],
        health,
        flags: f,
        weapon,
        model,
        seat: larp_net::NO_SEAT,
        seat_parent: 0,
        ..PlayerState::default()
    })
}

fn step_live(
    m: &Mod,
    client: &Client,
    view: &View,
    id: u32,
    obj_model: u64,
    guid: Guid,
    dir: Option<&Directive>,
    now: Instant,
) {
    if world::existence(m, guid) == Some(false) {
        let halt = with(|s| {
            s.managed.remove(&guid);
            let p = s.owned.get_mut(&id)?;
            if let Some(a) = p.anim_block.take() {
                s.retired_blocks.push((now, a));
            }
            (
                p.phase,
                p.configured,
                p.applied_task_seq,
                p.applied_target_guid,
            ) = (SpawnPhase::Retry(now + RETRY_WAIT), false, None, None);
            p.halted_car.take()
        });
        release_halt(m, halt);
        return;
    }

    let dead = world::is_dead(m, guid);
    if dead {
        let (halt, stop) = with(|s| {
            let Some(p) = s.owned.get_mut(&id) else {
                return (None, None);
            };
            let stop = p.anim_block.take().map(|a| {
                let info = (a.ped, a.dict, a.clip);
                s.retired_blocks.push((now, a));
                info
            });
            (p.halted_car.take(), stop)
        });
        release_halt(m, halt);
        if let Some((ped, dict, clip)) = stop {
            crate::anim::stop_on(m, ped, dict, clip, 2.0);
        }
    }

    if let Some(dir) = dir {
        let (cfg, inv, wep_req, wep_given, drv, prev_flags, rev, tseq, target_g, has_anim, halted) =
            with(|s| {
                let p = &s.owned[&id];
                (
                    p.configured,
                    p.last_invincible,
                    p.weapon_requested,
                    p.weapon_given,
                    p.last_driving,
                    p.applied_chase_flags,
                    p.last_revive_seq,
                    p.applied_task_seq,
                    p.applied_target_guid,
                    p.anim_block.is_some(),
                    p.halted_car,
                )
            });
        let p = || Args::new().guid(guid);
        if !cfg {
            m.call(n::SET_ENTITY_AS_MISSION_ENTITY, &p().bool(true).bool(true));
            m.call(n::SET_PED_KEEP_TASK, &p().int(1));
            m.call(n::SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, &p().bool(true));
            m.call(n::FREEZE_ENTITY_POSITION, &p().bool(false));
            with_ped(id, |o| o.configured = true);
        }
        if inv != Some(dir.invincible) {
            m.call(n::SET_ENTITY_INVINCIBLE, &p().bool(dir.invincible));
            with_ped(id, |o| o.last_invincible = Some(dir.invincible));
        }
        if let Some(w) = dir.weapon
            && wep_given != Some((guid, w, dir.ammo))
        {
            let request = wep_req != Some((guid, w));
            let ammo = (dir.ammo > 0).then_some(dir.ammo);
            let has = world::equip_with(m, guid, w, request, ammo);
            with_ped(id, |o| {
                if request {
                    o.weapon_requested = Some((guid, w));
                }
                if has {
                    o.weapon_given = Some((guid, w, dir.ammo));
                }
            });
        }
        let injured = m
            .call(n::IS_PED_FATALLY_INJURED, &p())
            .is_some_and(|r| r.bool());
        if should_revive(rev, dir.revive_seq, dead, injured) {
            if dead {
                m.call(n::RESURRECT_PED, &p());
            }
            if dead || injured {
                m.call(n::REVIVE_INJURED_PED, &p());
            }
            world::set_health(m, guid, world::max_health(m, guid).unwrap_or(200).max(100));
            world::end_tasks(m, guid);
            release_halt(m, halted);
            let stop = with(|s| {
                let p = s.owned.get_mut(&id)?;
                p.halted_car = None;
                p.last_revive_seq = Some(dir.revive_seq);
                p.applied_task_seq = None;
                p.applied_target_guid = None;
                p.last_driving = None;
                p.anim_block.take().map(|a| {
                    let info = (a.ped, a.dict, a.clip);
                    s.retired_blocks.push((now, a));
                    info
                })
            });
            if let Some((ped, dict, clip)) = stop {
                crate::anim::stop_on(m, ped, dict, clip, 2.0);
            }
        } else if rev.is_none() {
            with_ped(id, |o| o.last_revive_seq = Some(dir.revive_seq));
        }

        let mut seat_ready = true;
        if let Some((car_id, seat)) = dir.car
            && !matches!(
                dir.task,
                TaskSpec::LeaveVehicle | TaskSpec::EnterVehicle(..)
            )
        {
            match crate::objects::seat_vehicle(car_id) {
                Some(car) if world::seat_occupant(m, car, i32::from(seat)) == Some(Some(guid)) => {}
                Some(car) => {
                    seat_ready = false;
                    let in_bounds = seat == -1 || i32::from(seat) < world::passenger_seats(m, car);
                    if in_bounds && world::seat_occupant(m, car, i32::from(seat)) == Some(None) {
                        let _ = world::try_put_in(m, guid, car, i32::from(seat));
                    }
                }
                None => seat_ready = false,
            }
        }

        let cur_target = dir
            .task
            .target_player()
            .and_then(|t| resolve_target(m, view, t));
        let target_changed = cur_target.is_some() && cur_target != target_g;
        let want_task = (tseq != Some(dir.task_seq) || target_changed)
            && (seat_ready || !dir.task.waits_for_seat(dir.car.is_some()));
        let mut task_ran = false;
        if want_task && world::can_take_task(m, guid) {
            if has_anim && !matches!(dir.task, TaskSpec::HandsUp) {
                let stop = with(|s| {
                    let p = s.owned.get_mut(&id)?;
                    p.anim_block.take().map(|a| {
                        let info = (a.ped, a.dict, a.clip);
                        s.retired_blocks.push((now, a));
                        info
                    })
                });
                if let Some((ped, dict, clip)) = stop {
                    crate::anim::stop_on(m, ped, dict, clip, 2.0);
                    world::end_tasks(m, guid);
                }
            }
            if halted.is_some() && !matches!(dir.task, TaskSpec::Halt(_)) {
                release_halt(m, halted);
                with_ped(id, |o| o.halted_car = None);
            }
            if let Some(outcome) = run_task(m, view, guid, dir) {
                task_ran = true;
                with(|s| {
                    if let Some(o) = s.owned.get_mut(&id) {
                        match outcome {
                            TaskOutcome::Anim(block) => {
                                if let Some(prev) = o.anim_block.replace(block) {
                                    s.retired_blocks.push((now, prev));
                                }
                            }
                            TaskOutcome::Halted(car) => {
                                o.halted_car = Some(car);
                            }
                            TaskOutcome::None => {}
                        }
                        o.applied_task_seq = Some(dir.task_seq);
                        o.applied_target_guid = cur_target;
                    }
                });
            }
        }

        if (task_ran || drv != Some(dir.driving)) && !world::is_dead(m, guid) {
            apply_driving(m, guid, dir.driving, prev_flags);
            with_ped(id, |o| {
                o.last_driving = Some(dir.driving);
                o.applied_chase_flags = dir.driving.chase_flags;
            });
        }
    }

    let last = with(|s| s.owned.get(&id).and_then(|p| p.last_sent));
    let every = if world::vehicle_of(m, guid).is_some() {
        SEND_CAR_EVERY
    } else {
        SEND_FOOT_EVERY
    };
    if last.is_none_or(|t| now.saturating_duration_since(t) >= every) {
        let seq = with(|s| {
            s.seq = s.seq.wrapping_add(1);
            s.seq
        });
        let bound_car = dir.and_then(|d| d.car);
        if let Some(st) = sample_state(
            m,
            guid,
            seq,
            crate::net::sample_clock(),
            obj_model,
            bound_car,
        ) {
            if let Some(obj) = view.objects.get(&id) {
                client.send_granted_object_state(id, obj.owner_epoch, st);
            }
        }
        with_ped(id, |o| o.last_sent = Some(now));
    }
}

/// Per-tick runner called right after `objects::tick` and before `npcs::tick`.
pub fn tick(m: &Mod, client: &Client, view: &View) {
    if !crate::story::free(m) || !world::screen_faded_in(m) {
        return;
    }
    let Some(me) = view.id else { return };
    let now = Instant::now();

    // Free retired script-anim blocks only once KEEP_BLOCK elapsed AND the clip no longer plays.
    let mut ready_to_check = Vec::new();
    with(|s| {
        for (i, (at, a)) in s.retired_blocks.iter().enumerate() {
            if now.saturating_duration_since(*at) >= crate::placed_acts::KEEP_BLOCK {
                ready_to_check.push((i, a.ped, a.dict, a.clip));
            }
        }
    });
    let drop_indices: HashSet<usize> = ready_to_check
        .into_iter()
        .filter(|&(_, ped, dict, clip)| match world::existence(m, ped) {
            Some(false) => true,
            Some(true) => !crate::anim::plays(m, ped, dict, clip),
            None => false,
        })
        .map(|(i, ..)| i)
        .collect();
    if !drop_indices.is_empty() {
        with(|s| {
            let mut idx = 0usize;
            s.retired_blocks.retain(|_| {
                let keep = !drop_indices.contains(&idx);
                idx += 1;
                keep
            });
        });
    }

    // Reap any ped that materialized after its SpawnPhase::Requested was cancelled.
    let (abandoned, managed_snap) = with(|s| {
        s.abandoned_spawns
            .retain(|(_, _, _, asked)| now.saturating_duration_since(*asked) < ABANDON_KEEP);
        (s.abandoned_spawns.clone(), s.managed.clone())
    });
    if !abandoned.is_empty() {
        let mut reaped = HashSet::new();
        for (idx, (before, at, model, _)) in abandoned.iter().enumerate() {
            if let Some(g) = find_spawned_ped(m, *model, *at, before, &managed_snap) {
                puppets::retire(m, g);
                reaped.insert(idx);
            }
        }
        if !reaped.is_empty() {
            with(|s| {
                let mut idx = 0usize;
                s.abandoned_spawns.retain(|_| {
                    let keep = !reaped.contains(&idx);
                    idx += 1;
                    keep
                });
            });
        }
    }

    let owned_objs: BTreeMap<u32, larp_net::NetObject> = view
        .objects
        .iter()
        .filter(|(_, o)| o.is_script_ped() && o.owner == me)
        .map(|(&id, o)| (id, o.clone()))
        .collect();

    // 1. Retire local ped ONLY for handed-off or removed objects (never delete vehicles).
    let (lost_guids, lost_halts, lost_anims) = with(|s| {
        let gone: Vec<u32> = s
            .owned
            .keys()
            .copied()
            .filter(|id| !owned_objs.contains_key(id))
            .collect();
        let (mut guids, mut halts, mut anims) = (Vec::new(), Vec::new(), Vec::new());
        for id in gone {
            let Some(mut ped) = s.owned.remove(&id) else {
                continue;
            };
            if let Some(c) = ped.halted_car.take() {
                halts.push(c);
            }
            if let Some(a) = ped.anim_block.take() {
                anims.push((a.ped, a.dict, a.clip));
                s.retired_blocks.push((now, a));
            }
            if let Some(g) = ped.guid() {
                s.managed.remove(&g);
                guids.push(g);
            } else {
                push_abandoned(s, ped.phase);
            }
        }
        (guids, halts, anims)
    });
    for car in lost_halts {
        release_halt(m, Some(car));
    }
    for (ped, dict, clip) in lost_anims {
        if world::exists(m, ped) {
            crate::anim::stop_on(m, ped, dict, clip, 2.0);
        }
    }
    for g in lost_guids {
        if world::existence(m, g) == Some(true) {
            puppets::retire(m, g);
        }
    }

    // 2. Register newly owned objects, promoting remote clones without releasing or wandering.
    for (&id, obj) in &owned_objs {
        if with(|s| s.owned.contains_key(&id)) {
            continue;
        }
        let (clone_ped, made_car) = puppets::take_npc(m, id);
        if let Some(car) = made_car
            && !crate::objects::is_object(car)
        {
            puppets::retire_car(m, car);
        }
        let promoted = match clone_ped {
            Some(g)
                if !puppets::retired(g)
                    && world::existence(m, g) == Some(true)
                    && world::model_of(m, g) == Some(obj.model) =>
            {
                Some(g)
            }
            Some(g) => {
                if world::existence(m, g) == Some(true) {
                    puppets::retire(m, g);
                }
                None
            }
            None => None,
        };
        if let Some(guid) = promoted {
            m.call(
                n::FREEZE_ENTITY_POSITION,
                &Args::new().guid(guid).bool(false),
            );
            with(|s| {
                s.managed.insert(guid);
                s.owned.insert(id, OwnedPed::new(SpawnPhase::Live(guid)));
            });
        } else {
            with(|s| s.owned.insert(id, OwnedPed::new(SpawnPhase::Pending)));
        }
    }

    // 3. Drive spawns and live updates.
    let mut spawned = false;
    for (&id, obj) in &owned_objs {
        let dir = with(|s| s.directives.get(&id).cloned());
        let phase = with(|s| match s.owned.get(&id).map(|p| &p.phase) {
            Some(SpawnPhase::Pending) => (0u8, None),
            Some(SpawnPhase::Requested(..)) => (1, None),
            Some(SpawnPhase::Retry(until)) if now >= *until => (0, None),
            Some(SpawnPhase::Live(g)) => (3, Some(*g)),
            _ => (2, None),
        });
        match phase {
            (0, _) if !spawned => {
                let Some(d) = dir.as_ref() else { continue };
                if !world::model_valid(m, d.model) || !world::load_model(m, d.model) {
                    continue;
                }
                let Some(snap) = crate::pool::ped_snapshot() else {
                    continue;
                };
                let at = d
                    .car
                    .and_then(|(c, _)| crate::objects::seat_vehicle(c))
                    .and_then(|g| game::coords(m, g))
                    .map_or(d.pos, |v| [v.x, v.y, v.z]);
                let before: HashSet<Guid> = snap.into_iter().collect();
                let v = Vector3::new(at[0], at[1], at[2]);
                let next = if world::request_ped_with_preset(m, d.model, v, d.heading, d.preset).0 {
                    spawned = true;
                    SpawnPhase::Requested(before, at, d.model, now)
                } else {
                    SpawnPhase::Retry(now + RETRY_WAIT)
                };
                with_ped(id, |p| p.phase = next);
            }
            (1, _) => {
                let req = with(|s| match s.owned.get(&id).map(|p| &p.phase) {
                    Some(SpawnPhase::Requested(b, at, model, asked)) => {
                        Some((b.clone(), *at, *model, *asked, s.managed.clone()))
                    }
                    _ => None,
                });
                let Some((before, at, model, asked, managed)) = req else {
                    continue;
                };
                if let Some(guid) = find_spawned_ped(m, model, at, &before, &managed) {
                    m.call(
                        n::SET_ENTITY_AS_MISSION_ENTITY,
                        &Args::new().guid(guid).bool(true).bool(true),
                    );
                    with(|s| {
                        s.managed.insert(guid);
                        if let Some(p) = s.owned.get_mut(&id) {
                            (
                                p.phase,
                                p.configured,
                                p.applied_task_seq,
                                p.applied_target_guid,
                            ) = (SpawnPhase::Live(guid), false, None, None);
                        }
                    });
                } else if now.saturating_duration_since(asked) >= FIND_WAIT {
                    with(|s| {
                        if let Some(p) = s.owned.get_mut(&id) {
                            let old = std::mem::replace(
                                &mut p.phase,
                                SpawnPhase::Retry(now + RETRY_WAIT),
                            );
                            push_abandoned(s, old);
                        }
                    });
                }
            }
            (3, Some(guid)) => step_live(m, client, view, id, obj.model, guid, dir.as_ref(), now),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wander_waits_only_for_an_assigned_vehicle() {
        let task = TaskSpec::Wander(None, None);
        assert!(task.waits_for_seat(true));
        assert!(!task.waits_for_seat(false));
    }

    #[test]
    fn directive_event_parsing_and_state_updates() {
        let raw = vec![
            Json::from("ped"),
            Json::from(42),
            serde_json::json!({
                "rev": 3, "model": "0c612b03bf8bde40", "pos": [10.0, 20.0, 30.0], "heading": 450.0,
                "preset": "c3cf4581", "invincible": true, "weapon": "1b06d571", "ammo": 150,
                "car": 7, "seat": -1,
                "driving": { "ability": 1.0, "aggressiveness": 0.9, "cruise_speed": 35.0, "style": 524863, "chase_distance": 12.0, "chase_flags": 32 },
                "task": { "kind": "drive_to", "x": 100.0, "y": 200.0, "z": 5.0, "speed": 30.0, "stop_range": 6.0 },
                "task_seq": 4, "revive_seq": 2
            }),
        ];
        let EventMsg::Upsert(id, d) = parse_event(&raw).expect("valid") else {
            panic!("upsert")
        };
        assert_eq!(id, 42);
        assert_eq!(
            (d.model, d.heading, d.preset, d.weapon),
            (
                0x0c61_2b03_bf8b_de40,
                90.0,
                Some(0xc3cf_4581),
                Some(0x1b06_d571)
            )
        );
        assert_eq!((d.car, d.task_seq, d.revive_seq), (Some((7, -1)), 4, 2));
        assert!(d.task.needs_vehicle());

        clear();
        apply(&raw);
        assert!(with(|s| s.directives.contains_key(&42)));
        apply(&[Json::from("gone"), Json::from(42)]);
        assert!(with(|s| !s.directives.contains_key(&42)));
        apply(&raw);
        apply(&[Json::from("reset")]);
        assert!(with(|s| s.directives.is_empty()));
    }

    #[test]
    fn parse_task_handles_all_supported_kinds_and_rejects_malformed() {
        for v in [
            serde_json::json!({"kind": "idle"}),
            serde_json::json!({"kind": "clear"}),
            serde_json::json!({"kind": "chase", "target": 3}),
            serde_json::json!({"kind": "follow", "target": 3, "speed": 20.0, "distance": 10.0}),
            serde_json::json!({"kind": "flee", "target": 3, "speed": 40.0}),
            serde_json::json!({"kind": "heli_chase", "target": 3, "offset": [0.0, -20.0, 30.0]}),
            serde_json::json!({"kind": "halt", "duration_ms": 2500}),
            serde_json::json!({"kind": "enter_vehicle", "car": 9, "seat": 0, "speed": 2.0}),
            serde_json::json!({"kind": "leave_vehicle"}),
            serde_json::json!({"kind": "go_to", "target": 3, "speed": 2.0, "stop_range": 1.5}),
            serde_json::json!({"kind": "go_to", "x": 1.0, "y": 2.0, "z": 3.0, "speed": 2.0}),
            serde_json::json!({"kind": "combat", "target": 3}),
            serde_json::json!({"kind": "hands_up"}),
            serde_json::json!({"kind": "cower"}),
            serde_json::json!({"kind": "scenario", "scenario": "03f4c5c7"}),
            serde_json::json!({"kind": "wander", "speed": 15.0}),
        ] {
            assert!(parse_task(Some(&v)).is_some(), "should parse: {v}");
        }
        for bad in [
            serde_json::json!({"kind": "unknown"}),
            serde_json::json!({"kind": "chase", "target": 0}),
            serde_json::json!({"kind": "drive_to", "x": 1.0}),
            serde_json::json!({"kind": "scenario", "scenario": "00000000"}),
        ] {
            assert!(parse_task(Some(&bad)).is_none(), "should reject: {bad}");
        }
    }

    #[test]
    fn halt_revive_and_seat_parent_helpers_behave_safely() {
        assert_eq!(halt_seconds(100), 1);
        assert_eq!(halt_seconds(1000), 1);
        assert_eq!(halt_seconds(2500), 3);
        assert_eq!(halt_seconds(120_000), 60);

        // First directive adoption must not fire a spurious revive on a healthy ped.
        assert!(!should_revive(None, 3, false, false));
        assert!(should_revive(None, 3, true, false));
        assert!(should_revive(None, 3, false, true));
        assert!(!should_revive(Some(3), 3, true, true));
        assert!(should_revive(Some(3), 4, false, false));

        // Bound cars with unresolved local vehicle handles emit UNRESOLVED_SEAT_PARENT, never 0.
        assert_eq!(resolve_seat_parent(Some(7), Some(7)), 7);
        assert_eq!(
            resolve_seat_parent(None, Some(7)),
            larp_net::UNRESOLVED_SEAT_PARENT
        );
        assert_eq!(resolve_seat_parent(None, None), 0);

        assert_eq!(TaskSpec::Chase(5).target_player(), Some(5));
        assert_eq!(TaskSpec::Combat(9).target_player(), Some(9));
        assert_eq!(TaskSpec::Idle.target_player(), None);
    }
}
