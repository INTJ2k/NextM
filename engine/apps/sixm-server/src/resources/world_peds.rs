//! `world_ped.*`: server-managed synced AI people ([`larp_net::server::world_peds`]).
//! Directives are pushed over reliable event [`EVENT`] to clients that opt in with [`READY`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use larp_net::server::Handle;
use larp_net::server::world_peds::{
    DrivingConfig, DrivingPatch, MAX_SEAT, MIN_SEAT, WorldPedChange, WorldPedSpec, WorldPedView,
};
use mlua::Value;
use sixm_script::{Json, Vm};

pub const EVENT: &str = "sixm:world_peds";
pub const READY: &str = larp_net::server::world_peds::READY;

const FURTHEST: f64 = 100_000.0;
const MAX_OFFSET: f64 = 200.0;
const MAX_AMMO: u32 = 9_999;

/// Tracks opted-in clients and the zone each was last synced for.
#[derive(Default)]
pub struct SyncState {
    ready: BTreeSet<u32>,
    told: BTreeMap<u32, u32>,
}

impl SyncState {
    pub fn ready(&mut self, id: u32) {
        self.ready.insert(id);
    }

    pub fn left(&mut self, id: u32) {
        self.ready.remove(&id);
        self.told.remove(&id);
    }

    pub fn has_ready(&self) -> bool {
        !self.ready.is_empty()
    }

    pub fn needs_snapshot(&self, players: &[(u32, u32)]) -> bool {
        players
            .iter()
            .any(|&(pid, zone)| self.ready.contains(&pid) && self.told.get(&pid) != Some(&zone))
    }

    pub fn prune(&mut self, players: &[(u32, u32)]) {
        let live: BTreeSet<u32> = players.iter().map(|(id, _)| *id).collect();
        self.told
            .retain(|id, _| live.contains(id) && self.ready.contains(id));
    }

    pub fn sync(
        &mut self,
        players: &[(u32, u32)],
        current: &[WorldPedView],
        changes: &[WorldPedChange],
    ) -> Vec<(u32, Vec<Json>)> {
        let live: BTreeSet<u32> = players.iter().map(|(id, _)| *id).collect();
        self.told
            .retain(|id, _| live.contains(id) && self.ready.contains(id));
        let (mut out, mut fresh) = (Vec::new(), BTreeSet::new());
        for &(pid, zone) in players {
            if !self.ready.contains(&pid) || self.told.get(&pid) == Some(&zone) {
                continue;
            }
            if self.told.contains_key(&pid) {
                out.push((pid, vec![Json::from("reset")]));
            }
            for ped in current.iter().filter(|p| p.spec.zone == zone) {
                out.push((pid, upsert_args(ped)));
            }
            self.told.insert(pid, zone);
            fresh.insert(pid);
        }
        for change in changes {
            let (zone, args) = match change {
                WorldPedChange::Upsert(v) => (v.spec.zone, upsert_args(v)),
                WorldPedChange::Removed { id, zone } => {
                    (*zone, vec![Json::from("gone"), Json::from(*id)])
                }
            };
            for (&pid, &pz) in &self.told {
                if pz == zone && !fresh.contains(&pid) {
                    out.push((pid, args.clone()));
                }
            }
        }
        out
    }
}

pub(super) fn upsert_args(v: &WorldPedView) -> Vec<Json> {
    let s = &v.spec;
    let mut b = serde_json::json!({
        "rev": v.rev, "model": format!("{:016x}", s.model),
        "pos": s.pos, "heading": s.heading, "invincible": s.invincible,
        "ammo": s.ammo, "driving": s.driving, "task": s.task,
        "task_seq": v.task_seq, "revive_seq": v.revive_seq,
    });
    if let Some(p) = s.preset {
        b["preset"] = Json::from(format!("{p:08x}"));
    }
    if let Some(w) = s.weapon {
        b["weapon"] = Json::from(format!("{w:016x}"));
    }
    if let Some((car, seat)) = s.car {
        (b["car"], b["seat"]) = (Json::from(car), Json::from(seat));
    }
    vec![Json::from("ped"), Json::from(v.id), b]
}

pub(super) fn view_json(v: &WorldPedView) -> Json {
    let s = &v.spec;
    let [x, y, z] = s.pos;
    let mut j = serde_json::json!({
        "id": v.id, "resource": v.resource, "model": format!("{:016x}", s.model),
        "x": x, "y": y, "z": z, "heading": s.heading, "zone": s.zone,
        "parked": v.holder.is_none(), "health": v.health, "dead": v.dead,
        "invincible": s.invincible, "driving": s.driving, "task": s.task,
    });
    if let Some(h) = v.holder {
        j["holder"] = Json::from(h);
    }
    if let Some(p) = s.preset {
        j["preset"] = Json::from(format!("{p:08x}"));
    }
    if let Some(w) = s.weapon {
        (j["weapon"], j["ammo"]) = (Json::from(format!("{w:016x}")), Json::from(s.ammo));
    }
    if let Some((car, seat)) = s.car {
        (j["car"], j["seat"]) = (Json::from(car), Json::from(seat));
    }
    j
}

fn hex_u64(text: &str, max: usize) -> Option<u64> {
    let d = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    (!d.is_empty() && d.len() <= max && d.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u64::from_str_radix(d, 16).ok().filter(|&m| m != 0))
        .flatten()
}

fn err(ctx: &str, why: impl std::fmt::Display) -> mlua::Error {
    mlua::Error::runtime(format!("{ctx}: {why}"))
}

fn opt_f64(t: &mlua::Table, k: &str, ctx: &str) -> mlua::Result<Option<f64>> {
    match t.raw_get::<Value>(k)? {
        Value::Nil => Ok(None),
        Value::Integer(n) => Ok(Some(n as f64)),
        Value::Number(n) if n.is_finite() => Ok(Some(n)),
        _ => Err(err(ctx, format!("{k} must be a finite number"))),
    }
}

fn opt_i64(t: &mlua::Table, k: &str, ctx: &str) -> mlua::Result<Option<i64>> {
    match t.raw_get::<Value>(k)? {
        Value::Nil => Ok(None),
        Value::Integer(n) => Ok(Some(n)),
        Value::Number(n)
            if n.is_finite()
                && n.fract() == 0.0
                && (i64::MIN as f64..=i64::MAX as f64).contains(&n) =>
        {
            Ok(Some(n as i64))
        }
        _ => Err(err(ctx, format!("{k} must be an integer"))),
    }
}

fn opt_f32_in(t: &mlua::Table, k: &str, lo: f64, hi: f64, ctx: &str) -> mlua::Result<Option<f32>> {
    opt_f64(t, k, ctx)?
        .map(|v| {
            if (lo..=hi).contains(&v) {
                Ok(v as f32)
            } else {
                Err(err(ctx, format!("{k} must be in {lo}..={hi}")))
            }
        })
        .transpose()
}

fn opt_i32(t: &mlua::Table, k: &str, ctx: &str) -> mlua::Result<Option<i32>> {
    opt_i64(t, k, ctx)?
        .map(|v| i32::try_from(v).map_err(|_| err(ctx, format!("{k} must fit in i32"))))
        .transpose()
}

fn opt_pos_u32(t: &mlua::Table, k: &str, ctx: &str) -> mlua::Result<Option<u32>> {
    opt_i64(t, k, ctx)?
        .map(|n| {
            if (1..=i64::from(u32::MAX)).contains(&n) {
                Ok(n as u32)
            } else {
                Err(err(ctx, format!("{k} must be a positive id")))
            }
        })
        .transpose()
}

fn req_target(t: &mlua::Table, ctx: &str) -> mlua::Result<u32> {
    opt_pos_u32(t, "target", ctx)?.ok_or_else(|| err(ctx, "target is required"))
}

fn coords(t: &mlua::Table, ctx: &str) -> mlua::Result<[f32; 3]> {
    let x = opt_f32_in(t, "x", -FURTHEST, FURTHEST, ctx)?;
    let y = opt_f32_in(t, "y", -FURTHEST, FURTHEST, ctx)?;
    let z = opt_f32_in(t, "z", -FURTHEST, FURTHEST, ctx)?;
    match (x, y, z) {
        (Some(x), Some(y), Some(z)) => Ok([x, y, z]),
        _ => Err(err(ctx, "x, y, and z are required")),
    }
}

fn parse_seat(v: Option<i64>, ctx: &str) -> mlua::Result<i8> {
    let s = v.unwrap_or(-1);
    if (i64::from(MIN_SEAT)..=i64::from(MAX_SEAT)).contains(&s) {
        Ok(s as i8)
    } else {
        Err(err(ctx, format!("seat must be in {MIN_SEAT}..={MAX_SEAT}")))
    }
}

fn parse_driving_patch(t: &mlua::Table, ctx: &str) -> mlua::Result<DrivingPatch> {
    Ok(DrivingPatch {
        ability: opt_f32_in(t, "ability", 0.0, 1.0, ctx)?,
        aggressiveness: opt_f32_in(t, "aggressiveness", 0.0, 1.0, ctx)?,
        cruise_speed: opt_f32_in(t, "cruise_speed", 1.0, 90.0, ctx)?,
        style: opt_i32(t, "style", ctx)?,
        chase_distance: opt_f32_in(t, "chase_distance", 2.0, 100.0, ctx)?,
        chase_flags: opt_i32(t, "chase_flags", ctx)?,
    })
}

fn parse_task(t: &mlua::Table, ctx: &str) -> mlua::Result<Json> {
    let kind = match t.raw_get::<Value>("kind")? {
        Value::String(s) => s
            .to_str()
            .map_err(|_| err(ctx, "kind must be UTF-8"))?
            .to_owned(),
        _ => return Err(err(ctx, "task.kind is required")),
    };
    let mut j = serde_json::json!({ "kind": kind });
    let style = opt_i32(t, "style", ctx)?;
    match kind.as_str() {
        "idle" | "clear" | "hands_up" | "cower" | "leave_vehicle" => {}
        "drive_to" => {
            let [x, y, z] = coords(t, ctx)?;
            let speed = opt_f32_in(t, "speed", 1.0, 90.0, ctx)?.unwrap_or(20.0);
            let stop = opt_f32_in(t, "stop_range", 0.5, 200.0, ctx)?.unwrap_or(5.0);
            j = serde_json::json!({"kind": kind, "x": x, "y": y, "z": z, "speed": speed, "stop_range": stop});
            if let Some(s) = style {
                j["style"] = Json::from(s);
            }
        }
        "chase" | "combat" => j["target"] = Json::from(req_target(t, ctx)?),
        "follow" => {
            let speed = opt_f32_in(t, "speed", 1.0, 90.0, ctx)?.unwrap_or(25.0);
            let dist = opt_f32_in(t, "distance", 2.0, 200.0, ctx)?
                .or(opt_f32_in(t, "stop_range", 2.0, 200.0, ctx)?)
                .unwrap_or(15.0);
            j = serde_json::json!({"kind": kind, "target": req_target(t, ctx)?, "speed": speed, "distance": dist});
            if let Some(s) = style {
                j["style"] = Json::from(s);
            }
        }
        "flee" => {
            let speed = opt_f32_in(t, "speed", 1.0, 90.0, ctx)?.unwrap_or(30.0);
            j = serde_json::json!({"kind": kind, "target": req_target(t, ctx)?, "speed": speed});
            if let Some(s) = style {
                j["style"] = Json::from(s);
            }
        }
        "heli_chase" => {
            let off = match t.raw_get::<Value>("offset")? {
                Value::Nil => [0.0f32, -25.0, 35.0],
                Value::Table(ot) => [
                    opt_f32_in(&ot, "x", -MAX_OFFSET, MAX_OFFSET, ctx)?.unwrap_or(0.0),
                    opt_f32_in(&ot, "y", -MAX_OFFSET, MAX_OFFSET, ctx)?.unwrap_or(-25.0),
                    opt_f32_in(&ot, "z", -MAX_OFFSET, MAX_OFFSET, ctx)?.unwrap_or(35.0),
                ],
                _ => return Err(err(ctx, "offset must be {x, y, z}")),
            };
            j = serde_json::json!({"kind": kind, "target": req_target(t, ctx)?, "offset": off});
        }
        "halt" => {
            let ms = opt_i64(t, "duration_ms", ctx)?.unwrap_or(3000);
            if !(100..=60_000).contains(&ms) {
                return Err(err(ctx, "duration_ms must be in 100..=60000"));
            }
            j["duration_ms"] = Json::from(ms as i32);
        }
        "enter_vehicle" => {
            let seat = parse_seat(opt_i64(t, "seat", ctx)?, ctx)?;
            let speed = opt_f32_in(t, "speed", 0.5, 3.0, ctx)?.unwrap_or(2.0);
            j = serde_json::json!({"kind": kind, "seat": seat, "speed": speed});
            if let Some(c) = opt_pos_u32(t, "car", ctx)? {
                j["car"] = Json::from(c);
            }
        }
        "go_to" => {
            let speed = opt_f32_in(t, "speed", 0.5, 10.0, ctx)?.unwrap_or(2.0);
            let stop = opt_f32_in(t, "stop_range", 0.5, 100.0, ctx)?.unwrap_or(2.0);
            j = if let Some(target) = opt_pos_u32(t, "target", ctx)? {
                serde_json::json!({"kind": kind, "target": target, "speed": speed, "stop_range": stop})
            } else {
                let [x, y, z] = coords(t, ctx)?;
                serde_json::json!({"kind": kind, "x": x, "y": y, "z": z, "speed": speed, "stop_range": stop})
            };
        }
        "scenario" => {
            let h = match t.raw_get::<Value>("scenario")? {
                Value::String(s) => hex_u64(&s.to_string_lossy(), 8).map(|v| v as u32),
                Value::Integer(n) if (1..=i64::from(u32::MAX)).contains(&n) => Some(n as u32),
                Value::Number(n)
                    if n.is_finite()
                        && n.fract() == 0.0
                        && (1.0..=f64::from(u32::MAX)).contains(&n) =>
                {
                    Some(n as u32)
                }
                _ => None,
            }
            .ok_or_else(|| {
                err(
                    ctx,
                    "scenario must be 1 to 8 hex digits or a positive 32-bit hash",
                )
            })?;
            j["scenario"] = Json::from(format!("{h:08x}"));
        }
        "wander" => {
            if let Some(s) = opt_f32_in(t, "speed", 1.0, 90.0, ctx)? {
                j["speed"] = Json::from(s);
            }
            if let Some(s) = style {
                j["style"] = Json::from(s);
            }
        }
        _ => return Err(err(ctx, "unknown task kind")),
    }
    Ok(j)
}

pub(super) fn bind(vm: &Vm, handle: &Handle, instance: Arc<()>) -> Result<(), String> {
    let resource = vm.name().to_owned();
    let (h, mine) = (handle.clone(), instance.clone());
    vm.function("world_ped", "create", move |_, t: mlua::Table| {
        const CTX: &str = "world_ped.create";
        let model = match t.raw_get::<Value>("model")? {
            Value::String(s) => hex_u64(&s.to_string_lossy(), 16),
            _ => None,
        }
        .ok_or_else(|| err(CTX, "model must be 1 to 16 hex digits"))?;
        let pos = coords(&t, CTX)?;
        let heading = opt_f64(&t, "heading", CTX)?
            .unwrap_or(0.0)
            .rem_euclid(360.0) as f32;
        let zone = match opt_i64(&t, "zone", CTX)?.or(opt_i64(&t, "bucket", CTX)?) {
            None => 0,
            Some(z) if (0..=i64::from(u32::MAX)).contains(&z) => z as u32,
            Some(_) => return Err(err(CTX, "zone must be a whole number from 0")),
        };
        let car = match (opt_pos_u32(&t, "car", CTX)?, opt_i64(&t, "seat", CTX)?) {
            (Some(c), seat) => Some((c, parse_seat(seat, CTX)?)),
            (None, None) => None,
            (None, Some(_)) => return Err(err(CTX, "seat requires car")),
        };
        let preset = match t.raw_get::<Value>("preset")? {
            Value::Nil => None,
            Value::String(s) => {
                Some(hex_u64(&s.to_string_lossy(), 8).ok_or_else(|| err(CTX, "bad preset"))? as u32)
            }
            _ => return Err(err(CTX, "preset must be a hex string")),
        };
        let weapon = match t.raw_get::<Value>("weapon")? {
            Value::Nil => None,
            Value::String(s) => {
                Some(hex_u64(&s.to_string_lossy(), 16).ok_or_else(|| err(CTX, "bad weapon"))?)
            }
            Value::Integer(n) if n > 0 => Some(n as u64),
            Value::Number(n)
                if n.is_finite() && n.fract() == 0.0 && n >= 1.0 && n <= ((1u64 << 53) as f64) =>
            {
                Some(n as u64)
            }
            _ => return Err(err(CTX, "weapon must be a hex string or positive integer")),
        };
        let ammo = match opt_i64(&t, "ammo", CTX)? {
            None => 0,
            Some(a) if (0..=i64::from(MAX_AMMO)).contains(&a) => a as u32,
            Some(_) => return Err(err(CTX, "ammo must be in 0..=9999")),
        };
        let invincible = match t.raw_get::<Value>("invincible")? {
            Value::Nil => false,
            Value::Boolean(b) => b,
            _ => return Err(err(CTX, "invincible must be a boolean")),
        };
        let driving = match t.raw_get::<Value>("driving")? {
            Value::Nil => DrivingConfig::default(),
            Value::Table(dt) => parse_driving_patch(&dt, CTX)?
                .apply(DrivingConfig::default())
                .ok_or_else(|| err(CTX, "invalid driving options"))?,
            _ => return Err(err(CTX, "driving must be a table")),
        };
        let task = match t.raw_get::<Value>("task")? {
            Value::Nil => serde_json::json!({"kind": "idle"}),
            Value::Table(tt) => parse_task(&tt, CTX)?,
            _ => return Err(err(CTX, "task must be a table")),
        };
        let spec = WorldPedSpec {
            model,
            pos,
            heading,
            zone,
            preset,
            invincible,
            weapon,
            ammo,
            car,
            driving,
            task,
        };
        Ok(match h.add_world_ped(&mine, &resource, spec) {
            Ok(id) => (Some(id), None),
            Err(why) => (None, Some(why)),
        })
    })?;

    let (h, mine) = (handle.clone(), instance.clone());
    vm.function("world_ped", "remove", move |_, id: u32| {
        Ok(h.remove_world_ped(&mine, id))
    })?;

    let h = handle.clone();
    vm.function("world_ped", "get", move |lua, id: u32| {
        match h.world_ped(id) {
            Some(p) => sixm_script::to_lua(lua, &view_json(&p)),
            None => Ok(Value::Nil),
        }
    })?;

    let h = handle.clone();
    vm.function("world_ped", "list", move |lua, zone: Option<u32>| {
        let list: Vec<Json> = h
            .world_peds()
            .iter()
            .filter(|p| zone.is_none_or(|z| p.spec.zone == z))
            .map(view_json)
            .collect();
        sixm_script::to_lua(lua, &Json::Array(list))
    })?;

    let (h, mine) = (handle.clone(), instance.clone());
    vm.function(
        "world_ped",
        "set_seat",
        move |_, (id, car, seat): (u32, Option<u32>, Option<i64>)| {
            if seat.is_some() {
                parse_seat(seat, "world_ped.set_seat")?;
            }
            let target = car
                .map(|c| parse_seat(seat, "world_ped.set_seat").map(|s| (c, s)))
                .transpose()?;
            Ok(h.set_world_ped_seat(&mine, id, target))
        },
    )?;

    let (h, mine) = (handle.clone(), instance.clone());
    vm.function(
        "world_ped",
        "task",
        move |_, (id, spec): (u32, mlua::Table)| {
            Ok(h.set_world_ped_task(&mine, id, parse_task(&spec, "world_ped.task")?))
        },
    )?;

    let (h, mine) = (handle.clone(), instance.clone());
    vm.function(
        "world_ped",
        "set_driving",
        move |_, (id, opts): (u32, mlua::Table)| {
            Ok(h.set_world_ped_driving(
                &mine,
                id,
                parse_driving_patch(&opts, "world_ped.set_driving")?,
            ))
        },
    )?;

    let (h, mine) = (handle.clone(), instance);
    vm.function("world_ped", "revive", move |_, id: u32| {
        Ok(h.revive_world_ped(&mine, id))
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use larp_net::server::{ServerOptions, start};
    use larp_net::{Client, Identity, PlayerState};

    use crate::resources::{Admins, Resources};

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(15);
        while !ok() {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn sync_state_delivers_zone_snapshots_resets_and_incremental_updates() {
        let mut sync = SyncState::default();
        let view = |id: u32, zone: u32| WorldPedView {
            id,
            resource: "ai".into(),
            spec: WorldPedSpec {
                model: 0x1234,
                pos: [1.0, 2.0, 3.0],
                heading: 0.0,
                zone,
                preset: None,
                invincible: false,
                weapon: None,
                ammo: 0,
                car: None,
                driving: DrivingConfig::default(),
                task: serde_json::json!({"kind": "idle"}),
            },
            holder: Some(1),
            task_seq: 1,
            revive_seq: 0,
            health: 200,
            dead: false,
            rev: 1,
        };
        let (p0, p5) = (view(10, 0), view(20, 5));
        assert!(
            sync.sync(&[(1, 0), (2, 5)], &[p0.clone(), p5.clone()], &[])
                .is_empty()
        );
        sync.ready(1);
        sync.ready(2);
        let out = sync.sync(&[(1, 0), (2, 5)], &[p0.clone(), p5.clone()], &[]);
        assert_eq!(
            (out.len(), out[0].1[1].as_u64(), out[1].1[1].as_u64()),
            (2, Some(10), Some(20))
        );
        let out = sync.sync(&[(1, 5), (2, 5)], &[p0.clone(), p5], &[]);
        assert_eq!(
            (out[0].1[0].as_str(), out[1].1[1].as_u64()),
            (Some("reset"), Some(20))
        );
        let out = sync.sync(
            &[(1, 5), (2, 5)],
            &[p0],
            &[WorldPedChange::Removed { id: 20, zone: 5 }],
        );
        assert_eq!(
            (out.len(), &out[0].1),
            (2, &vec![Json::from("gone"), Json::from(20)])
        );
    }

    #[test]
    fn world_ped_luau_api_validates_binds_and_syncs_opted_in_clients() {
        let ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("sixm-worldped-{}-{ns}", std::process::id()));
        struct Clean(std::path::PathBuf);
        impl Drop for Clean {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _clean = Clean(root.clone());
        let dir = root.join("ai");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("resource.toml"),
            "server_scripts = [\"server.luau\"]\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("server.luau"),
            r#"
            local function j(a) return json.decode(table.concat(a, " ")) end
            register_command("wc", function(_, a) local ok, id, e = pcall(world_car.create, j(a)) print("wc", ok, id, e) end)
            register_command("wp", function(_, a) local ok, id, e = pcall(world_ped.create, j(a)) print("wp", ok, id, e) end)
            register_command("wptask", function(_, a) local id = tonumber(table.remove(a, 1)) local ok, r = pcall(world_ped.task, id, j(a)) print("wptask", ok, r) end)
            register_command("wpdrive", function(_, a) local id = tonumber(table.remove(a, 1)) local ok, r = pcall(world_ped.set_driving, id, j(a)) print("wpdrive", ok, r) end)
            register_command("wpseat", function(_, a) local ok, r = pcall(world_ped.set_seat, tonumber(a[1]), a[2] ~= "nil" and tonumber(a[2]) or nil, a[3] and tonumber(a[3]) or nil) print("wpseat", ok, r) end)
            register_command("wprevive", function(_, a) print("wprevive", world_ped.revive(tonumber(a[1]))) end)
            register_command("wpget", function(_, a) print("wpget", json.encode(world_ped.get(tonumber(a[1])))) end)
            register_command("wplist", function() print("wplist", #world_ped.list(), #world_ped.list(0), #world_ped.list(9)) end)
            register_command("wprm", function(_, a) print("wprm", world_ped.remove(tonumber(a[1]))) end)
            register_command("forged", function() local ok, e = pcall(net.emit, -1, "sixm:world_peds", "reset") print("forged", ok, e) end)
            "#,
        ).unwrap();

        let rt = tokio::runtime::Runtime::new().unwrap();
        let opts = ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            max_players: 8,
            ..Default::default()
        };
        let srv = rt.block_on(start(opts, |_| {})).unwrap();
        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let l = lines.clone();
        let r = Resources::start(&srv, root, Admins::default(), move |line| {
            l.lock().unwrap().push(line)
        });
        let say = |cmd: &str| {
            lines.lock().unwrap().clear();
            r.console(cmd);
            lines.lock().unwrap().join("\n")
        };

        assert!(say("forged").contains("forged false"));
        assert!(say(r#"wp {"x":1,"y":2,"z":3}"#).contains("wp false"));
        assert!(say(r#"wp {"model":"1234","x":1,"y":2,"z":3,"seat":0}"#).contains("wp false"));
        assert!(
            say(r#"wp {"model":"1234","x":1,"y":2,"z":3,"task":{"kind":"bogus"}}"#)
                .contains("wp false")
        );

        let c = Client::connect(&srv.addr.to_string(), "P", Identity::generate().unwrap()).unwrap();
        until("joined", || c.view().id.is_some());
        let pid = c.view().id.unwrap();
        c.send_state(PlayerState {
            seq: 1,
            pos: [0.0; 3],
            ..Default::default()
        });
        c.emit(READY, Vec::new());
        until("placed", || {
            srv.handle().player(pid).is_some_and(|(_, p)| p.is_some())
        });

        let id_of = |s: String, tag: &str| -> u32 {
            s.split(tag)
                .nth(1)
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap()
                .parse()
                .unwrap()
        };
        let car = id_of(say(r#"wc {"model":"3d45","x":10,"y":0,"z":0}"#), "wc true ");
        let ped = id_of(
            say(&format!(
                r#"wp {{"model":"0c612b03bf8bde40","x":10,"y":0,"z":0,"car":{car},"seat":-1,"weapon":"1b06d571","ammo":200,"driving":{{"cruise_speed":32}},"task":{{"kind":"chase","target":{pid}}}}}"#
            )),
            "wp true ",
        );

        until("directive sent", || {
            c.events().into_iter().any(|e| matches!(e, larp_net::Event::Script { name, args }
                if name == EVENT && args.first().and_then(Json::as_str) == Some("ped") && args.get(1).and_then(Json::as_u64) == Some(u64::from(ped))))
        });

        assert!(
            say(&format!(
                r#"wptask {ped} {{"kind":"drive_to","x":1,"y":2,"z":3,"speed":500}}"#
            ))
            .contains("wptask false")
        );
        assert!(say(&format!(r#"wptask {ped} {{"kind":"go_to"}}"#)).contains("wptask false"));
        assert!(
            say(&format!(
                r#"wptask {ped} {{"kind":"drive_to","x":50,"y":60,"z":5,"speed":28}}"#
            ))
            .contains("wptask true true")
        );
        assert!(say(&format!(r#"wpdrive {ped} {{"ability":1.5}}"#)).contains("wpdrive false"));
        assert!(
            say(&format!(
                r#"wpdrive {ped} {{"ability":1.0,"aggressiveness":0.9}}"#
            ))
            .contains("wpdrive true true")
        );
        assert!(say(&format!("wprevive {ped}")).contains("wprevive true"));
        assert!(say(&format!("wpseat {ped} nil 99")).contains("wpseat false"));
        assert!(say(&format!("wpseat {ped} nil")).contains("wpseat true true"));
        assert!(say("wplist").contains("wplist 1 1 0"));
        assert!(say(&format!("wprm {ped}")).contains("wprm true"));
        assert!(say(&format!("wpget {ped}")).contains("wpget null"));
        c.close();
    }
}
