//! Server-synchronized world fires (`fire.*`).
//!
//! Broadcasts fire lifecycle events on [`EVENT`] (`"sixm:fire"`) strictly to
//! clients in the matching zone that opted in via [`READY`] (`"sixm:fire:ok"`).
//! Replays active zone fires once on opt-in and sends `"clear"` plus the new
//! zone's active fires when a capable player changes zone. Fires automatically
//! expire after `duration_ms` or when their owning resource stops.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

use larp_net::server::{Handle, Target};
use mlua::Value;
use sixm_script::{Json, Vm};

/// The server event; resources may not send it directly via `net.emit`.
pub const EVENT: &str = "sixm:fire";
/// Argument-free capability handshake sent by clients that handle [`EVENT`].
pub const READY: &str = "sixm:fire:ok";
pub const MAX_FIRES: usize = 32;
pub const DEFAULT_DURATION_MS: u64 = 180_000;
pub const MAX_DURATION_MS: u64 = 600_000;
pub const DEFAULT_MAX_CHILDREN: i32 = 5;
pub const DEFAULT_GAS: bool = true;
const RATE: usize = 20;
const RATE_WINDOW: Duration = Duration::from_secs(1);
const FURTHEST: f64 = 100_000.0;

#[derive(Clone, Debug, PartialEq)]
pub struct FireRow {
    pub owner: u64,
    pub pos: [f32; 3],
    pub zone: u32,
    pub max_children: i32,
    pub gas: bool,
    pub expires_at: Instant,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Out {
    pub to: u32,
    pub args: Vec<Json>,
}

#[derive(Default)]
pub struct Fires {
    last: u64,
    rows: BTreeMap<u64, FireRow>,
    asked: BTreeMap<u64, VecDeque<Instant>>,
    ready: BTreeSet<u32>,
    /// The zone each ready client was last synced to.
    told: BTreeMap<u32, u32>,
    pending: Vec<Out>,
}

fn start_args(id: u64, r: &FireRow) -> Vec<Json> {
    vec![
        Json::from("start"),
        Json::from(id),
        Json::from(f64::from(r.pos[0])),
        Json::from(f64::from(r.pos[1])),
        Json::from(f64::from(r.pos[2])),
        Json::from(r.max_children),
        Json::from(r.gas),
    ]
}

fn stop_args(id: u64) -> Vec<Json> {
    vec![Json::from("stop"), Json::from(id)]
}

fn clear_args() -> Vec<Json> {
    vec![Json::from("clear")]
}

fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

impl Fires {
    /// Whether there are no active fires, opted-in clients, or queued events.
    pub fn idle(&self) -> bool {
        self.rows.is_empty()
            && self.ready.is_empty()
            && self.told.is_empty()
            && self.pending.is_empty()
    }

    fn queue_zone(&mut self, zone: u32, args: &[Json]) {
        for (&to, &z) in &self.told {
            if z == zone && self.ready.contains(&to) {
                self.pending.push(Out {
                    to,
                    args: args.to_vec(),
                });
            }
        }
    }

    fn expire_due(&mut self, now: Instant) {
        let gone: Vec<(u64, u32)> = self
            .rows
            .iter()
            .filter(|(_, r)| now >= r.expires_at)
            .map(|(&id, r)| (id, r.zone))
            .collect();
        for (id, zone) in gone {
            self.rows.remove(&id);
            self.queue_zone(zone, &stop_args(id));
        }
    }

    pub fn take_out(&mut self) -> Vec<Out> {
        std::mem::take(&mut self.pending)
    }

    /// Marks `player_id` as capable of handling [`EVENT`] and returns a snapshot
    /// of active fires in `zone` strictly to that player. Repeated calls for an
    /// already-ready player are a no-op (preventing replay amplification).
    pub fn ready(&mut self, player_id: u32, zone: Option<u32>, now: Instant) -> Vec<Out> {
        self.expire_due(now);
        if !self.ready.insert(player_id) {
            return self.take_out();
        }
        if let Some(z) = zone {
            self.told.insert(player_id, z);
            let snap: Vec<Out> = self
                .rows
                .iter()
                .filter(|(_, r)| r.zone == z)
                .map(|(&id, r)| Out {
                    to: player_id,
                    args: start_args(id, r),
                })
                .collect();
            self.pending.extend(snap);
        }
        self.take_out()
    }

    /// Clears readiness and zone state when `player_id` disconnects or reconnects.
    pub fn forget(&mut self, player_id: u32) {
        self.ready.remove(&player_id);
        self.told.remove(&player_id);
        self.pending.retain(|o| o.to != player_id);
    }

    /// Expires timed-out fires and brings each ready player up to date with its
    /// current zone (sending `"clear"` plus the new zone's fires on zone change).
    pub fn sync(&mut self, players: &[(u32, u32)], now: Instant) -> Vec<Out> {
        self.expire_due(now);
        let live: BTreeSet<u32> = players
            .iter()
            .filter(|(id, _)| self.ready.contains(id))
            .map(|(id, _)| *id)
            .collect();
        self.told.retain(|id, _| live.contains(id));
        for &(id, zone) in players {
            if !self.ready.contains(&id) {
                continue;
            }
            let prev = self.told.get(&id).copied();
            if prev == Some(zone) {
                continue;
            }
            if prev.is_some() {
                self.pending.push(Out {
                    to: id,
                    args: clear_args(),
                });
            }
            let snap: Vec<Out> = self
                .rows
                .iter()
                .filter(|(_, r)| r.zone == zone)
                .map(|(&fid, r)| Out {
                    to: id,
                    args: start_args(fid, r),
                })
                .collect();
            self.pending.extend(snap);
            self.told.insert(id, zone);
        }
        self.take_out()
    }

    fn allow_rate(&mut self, owner: u64, now: Instant) -> Result<(), String> {
        let times = self.asked.entry(owner).or_default();
        while times
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= RATE_WINDOW)
        {
            times.pop_front();
        }
        if times.len() >= RATE {
            return Err(format!("at most {RATE} fire changes a second"));
        }
        times.push_back(now);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &mut self,
        owner: u64,
        pos: [f32; 3],
        zone: u32,
        max_children: i32,
        gas: bool,
        duration_ms: u64,
        now: Instant,
    ) -> Result<(u64, Vec<Out>), String> {
        self.expire_due(now);
        if self.rows.len() >= MAX_FIRES {
            return Err(format!("at most {MAX_FIRES} active server fires"));
        }
        self.allow_rate(owner, now)?;
        self.last += 1;
        let id = self.last;
        let row = FireRow {
            owner,
            pos,
            zone,
            max_children: max_children.clamp(0, 25),
            gas,
            expires_at: now + Duration::from_millis(duration_ms.clamp(1_000, MAX_DURATION_MS)),
        };
        self.queue_zone(zone, &start_args(id, &row));
        self.rows.insert(id, row);
        Ok((id, self.take_out()))
    }

    pub fn extinguish(
        &mut self,
        owner: u64,
        pos: [f32; 3],
        radius: f32,
        zone: u32,
        now: Instant,
    ) -> Result<(usize, Vec<Out>), String> {
        self.expire_due(now);
        self.allow_rate(owner, now)?;
        let reach = radius + 2.0;
        let hit: Vec<u64> = self
            .rows
            .iter()
            .filter(|(_, r)| r.zone == zone && dist3(r.pos, pos) <= reach)
            .map(|(&id, _)| id)
            .collect();
        for &id in &hit {
            self.rows.remove(&id);
            self.queue_zone(zone, &stop_args(id));
        }
        self.queue_zone(
            zone,
            &[
                Json::from("extinguish"),
                Json::from(f64::from(pos[0])),
                Json::from(f64::from(pos[1])),
                Json::from(f64::from(pos[2])),
                Json::from(f64::from(radius)),
            ],
        );
        Ok((hit.len(), self.take_out()))
    }

    pub fn remove(&mut self, owner: u64, id: u64) -> Option<Vec<Out>> {
        if self.rows.get(&id)?.owner != owner {
            return None;
        }
        let row = self.rows.remove(&id)?;
        self.queue_zone(row.zone, &stop_args(id));
        Some(self.take_out())
    }

    pub fn list(&mut self, zone: Option<u32>, now: Instant) -> (Vec<Json>, Vec<Out>) {
        self.expire_due(now);
        let rows = self
            .rows
            .iter()
            .filter(|(_, r)| zone.is_none_or(|z| r.zone == z))
            .map(|(&id, r)| {
                serde_json::json!({
                    "id": id,
                    "x": r.pos[0],
                    "y": r.pos[1],
                    "z": r.pos[2],
                    "zone": r.zone,
                    "max_children": r.max_children,
                    "gas": r.gas,
                })
            })
            .collect();
        (rows, self.take_out())
    }

    pub fn expire(&mut self, now: Instant) -> Vec<Out> {
        self.expire_due(now);
        self.take_out()
    }

    pub fn stopped(&mut self, owner: u64) -> Vec<Out> {
        self.asked.remove(&owner);
        let gone: Vec<(u64, u32)> = self
            .rows
            .iter()
            .filter(|(_, r)| r.owner == owner)
            .map(|(&id, r)| (id, r.zone))
            .collect();
        for (id, zone) in gone {
            self.rows.remove(&id);
            self.queue_zone(zone, &stop_args(id));
        }
        self.take_out()
    }
}

pub fn send(handle: &Handle, out: Vec<Out>) {
    for o in out {
        handle.emit(Target::Player(o.to), EVENT, o.args);
    }
}

fn coord(v: f64, ctx: &str, name: &str) -> mlua::Result<f32> {
    if v.is_finite() && (-FURTHEST..=FURTHEST).contains(&v) {
        Ok(v as f32)
    } else {
        Err(mlua::Error::runtime(format!(
            "{ctx}: {name} must be finite within ±{FURTHEST}"
        )))
    }
}

fn parse_zone_value(v: &Value, ctx: &str, field: &str) -> mlua::Result<Option<u32>> {
    match v {
        Value::Nil => Ok(None),
        Value::Integer(n) => u32::try_from(*n).map(Some).map_err(|_| {
            mlua::Error::runtime(format!("{ctx}: {field} must be a non-negative integer"))
        }),
        Value::Number(f)
            if f.is_finite() && f.fract() == 0.0 && *f >= 0.0 && *f <= f64::from(u32::MAX) =>
        {
            Ok(Some(*f as u32))
        }
        _ => Err(mlua::Error::runtime(format!(
            "{ctx}: {field} must be a non-negative integer"
        ))),
    }
}

fn table_zone(t: &mlua::Table, ctx: &str) -> mlua::Result<u32> {
    let z = parse_zone_value(&t.raw_get::<Value>("zone")?, ctx, "zone")?;
    let b = parse_zone_value(&t.raw_get::<Value>("bucket")?, ctx, "bucket")?;
    match (z, b) {
        (Some(_), Some(_)) => Err(mlua::Error::runtime(format!(
            "{ctx}: pass either zone or bucket, not both"
        ))),
        (Some(v), None) | (None, Some(v)) => Ok(v),
        (None, None) => Ok(0),
    }
}

fn bind_with(
    vm: &Vm,
    state: &Rc<RefCell<Fires>>,
    owner: u64,
    emit: Rc<dyn Fn(Vec<Out>)>,
) -> Result<(), String> {
    let (st, tx) = (state.clone(), emit.clone());
    vm.function(
        "fire",
        "start",
        move |_, (x, y, z, opts): (f64, f64, f64, Option<mlua::Table>)| {
            const CTX: &str = "fire.start";
            let pos = [
                coord(x, CTX, "x")?,
                coord(y, CTX, "y")?,
                coord(z, CTX, "z")?,
            ];
            let (mut max_children, mut gas, mut duration_ms, mut zone) =
                (DEFAULT_MAX_CHILDREN, DEFAULT_GAS, DEFAULT_DURATION_MS, 0u32);
            if let Some(t) = opts {
                match t.raw_get::<Value>("max_children")? {
                    Value::Nil => {}
                    Value::Integer(n) if (0..=25).contains(&n) => max_children = n as i32,
                    Value::Number(f)
                        if f.is_finite() && f.fract() == 0.0 && (0.0..=25.0).contains(&f) =>
                    {
                        max_children = f as i32;
                    }
                    _ => {
                        return Err(mlua::Error::runtime(format!(
                            "{CTX}: max_children must be an integer in 0..=25"
                        )));
                    }
                }
                match t.raw_get::<Value>("gas")? {
                    Value::Nil => {}
                    Value::Boolean(b) => gas = b,
                    _ => {
                        return Err(mlua::Error::runtime(format!(
                            "{CTX}: gas must be a boolean"
                        )));
                    }
                }
                match t.raw_get::<Value>("duration_ms")? {
                    Value::Nil => {}
                    Value::Integer(n) if (1_000..=MAX_DURATION_MS as i64).contains(&n) => {
                        duration_ms = n as u64;
                    }
                    Value::Number(f)
                        if f.is_finite()
                            && f.fract() == 0.0
                            && (1_000.0..=MAX_DURATION_MS as f64).contains(&f) =>
                    {
                        duration_ms = f as u64;
                    }
                    _ => {
                        return Err(mlua::Error::runtime(format!(
                            "{CTX}: duration_ms must be in 1000..={MAX_DURATION_MS}"
                        )));
                    }
                }
                zone = table_zone(&t, CTX)?;
            }
            let res = st.borrow_mut().start(
                owner,
                pos,
                zone,
                max_children,
                gas,
                duration_ms,
                Instant::now(),
            );
            match res {
                Ok((id, out)) => {
                    tx(out);
                    Ok(id)
                }
                Err(why) => {
                    let pending = st.borrow_mut().take_out();
                    tx(pending);
                    Err(mlua::Error::runtime(format!("{CTX}: {why}")))
                }
            }
        },
    )?;

    let (st, tx) = (state.clone(), emit.clone());
    vm.function(
        "fire",
        "extinguish",
        move |_, (x, y, z, radius, opts): (f64, f64, f64, f64, Option<Value>)| {
            const CTX: &str = "fire.extinguish";
            let pos = [
                coord(x, CTX, "x")?,
                coord(y, CTX, "y")?,
                coord(z, CTX, "z")?,
            ];
            if !radius.is_finite() || !(0.5..=100.0).contains(&radius) {
                return Err(mlua::Error::runtime(format!(
                    "{CTX}: radius must be in 0.5..=100"
                )));
            }
            let zone = match opts {
                None | Some(Value::Nil) => 0,
                Some(Value::Table(t)) => table_zone(&t, CTX)?,
                Some(v) => parse_zone_value(&v, CTX, "zone")?.unwrap_or(0),
            };
            let res = st
                .borrow_mut()
                .extinguish(owner, pos, radius as f32, zone, Instant::now());
            match res {
                Ok((removed, out)) => {
                    tx(out);
                    Ok(removed)
                }
                Err(why) => {
                    let pending = st.borrow_mut().take_out();
                    tx(pending);
                    Err(mlua::Error::runtime(format!("{CTX}: {why}")))
                }
            }
        },
    )?;

    let (st, tx) = (state.clone(), emit.clone());
    vm.function("fire", "remove", move |_, id: u64| {
        if let Some(out) = st.borrow_mut().remove(owner, id) {
            tx(out);
            Ok(true)
        } else {
            Ok(false)
        }
    })?;

    let (st, tx) = (state.clone(), emit);
    vm.function("fire", "list", move |lua, zone: Option<Value>| {
        const CTX: &str = "fire.list";
        let z = match zone {
            None => None,
            Some(v) => parse_zone_value(&v, CTX, "zone")?,
        };
        let (rows, out) = st.borrow_mut().list(z, Instant::now());
        tx(out);
        sixm_script::to_lua(lua, &Json::Array(rows))
    })?;

    Ok(())
}

pub fn bind(
    vm: &Vm,
    handle: &Handle,
    state: &Rc<RefCell<Fires>>,
    owner: u64,
) -> Result<(), String> {
    let h = handle.clone();
    bind_with(vm, state, owner, Rc::new(move |out| send(&h, out)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sixm_script::Limits;

    #[test]
    fn start_extinguish_expire_and_ready_handshake_gating() {
        let mut f = Fires::default();
        let t0 = Instant::now();

        // With no ready clients (legacy clients only), no sixm:fire packets are emitted.
        let (a, out_none) = f
            .start(1, [10.0, 20.0, 3.0], 0, 5, true, 10_000, t0)
            .unwrap();
        assert!(out_none.is_empty());

        // Ready player 7 in zone 0 receives the current snapshot strictly to player 7.
        let snap = f.ready(7, Some(0), t0);
        assert_eq!(snap.len(), 1);
        assert_eq!(snap[0].to, 7);
        assert_eq!(snap[0].args[0], "start");
        assert_eq!(snap[0].args[1], a);

        // Repeated sixm:fire:ok from player 7 produces ZERO replay amplification.
        assert!(f.ready(7, Some(0), t0).is_empty());
        assert!(f.ready(7, Some(0), t0).is_empty());

        // Subsequent broadcasts in zone 0 reach ready player 7 only (never un-ready player 8).
        let (b, out_b) = f
            .start(1, [50.0, 20.0, 3.0], 0, 3, false, 60_000, t0)
            .unwrap();
        assert_eq!(out_b.len(), 1);
        assert_eq!(out_b[0].to, 7);
        assert_eq!(out_b[0].args[1], b);

        // Only the owning resource can remove its fire.
        assert!(f.remove(2, a).is_none());

        let (count, ext_out) = f.extinguish(1, [11.0, 20.0, 3.0], 4.0, 0, t0).unwrap();
        assert_eq!(count, 1);
        assert_eq!(ext_out.len(), 2);
        assert!(ext_out.iter().all(|o| o.to == 7));
        assert_eq!(ext_out[0].args, vec![Json::from("stop"), Json::from(a)]);
        assert_eq!(ext_out[1].args[0], "extinguish");

        assert!(f.expire(t0 + Duration::from_secs(30)).is_empty());
        let exp = f.expire(t0 + Duration::from_secs(60));
        assert_eq!(exp.len(), 1);
        assert_eq!(exp[0].to, 7);
        assert_eq!(exp[0].args, vec![Json::from("stop"), Json::from(b)]);
        let (rows, list_out) = f.list(None, t0 + Duration::from_secs(60));
        assert!(rows.is_empty());
        assert!(list_out.is_empty());

        // After forget(7), no packets are emitted to player 7.
        f.forget(7);
        let (_, after_forget) = f
            .start(1, [1.0, 2.0, 3.0], 0, 2, false, 10_000, t0)
            .unwrap();
        assert!(after_forget.is_empty());
        assert!(f.stopped(1).is_empty());

        // Per-resource rate limit: 20 changes/s.
        let t1 = t0 + Duration::from_secs(10);
        for i in 0..RATE {
            let _ = f.extinguish(2, [i as f32, 0.0, 0.0], 2.0, 0, t1).unwrap();
        }
        assert!(f.extinguish(2, [0.0, 0.0, 0.0], 2.0, 0, t1).is_err());
        assert!(f.extinguish(3, [0.0, 0.0, 0.0], 2.0, 0, t1).is_ok());
    }

    #[test]
    fn zone_isolation_zone_switch_and_eager_expiration() {
        let mut f = Fires::default();
        let t0 = Instant::now();

        // Player 1 in zone 0, player 2 in zone 5.
        assert!(f.ready(1, Some(0), t0).is_empty());
        assert!(f.ready(2, Some(5), t0).is_empty());

        let (z0, out0) = f
            .start(1, [10.0, 20.0, 3.0], 0, 5, true, 10_000, t0)
            .unwrap();
        assert_eq!(out0.len(), 1);
        assert_eq!(out0[0].to, 1);

        let (z5, out5) = f
            .start(1, [30.0, 40.0, 5.0], 5, 4, false, 60_000, t0)
            .unwrap();
        assert_eq!(out5.len(), 1);
        assert_eq!(out5[0].to, 2);

        // Extinguish in zone 5 does not remove or notify zone 0.
        let (removed, ext5) = f.extinguish(1, [10.0, 20.0, 3.0], 5.0, 5, t0).unwrap();
        assert_eq!(removed, 0);
        assert_eq!(ext5.len(), 1);
        assert_eq!(ext5[0].to, 2);

        // Player 1 switches from zone 0 -> zone 5: receives "clear" then zone 5 fire.
        let switched = f.sync(&[(1, 5), (2, 5)], t0);
        assert_eq!(switched.len(), 2);
        assert_eq!(switched[0].to, 1);
        assert_eq!(switched[0].args, vec![Json::from("clear")]);
        assert_eq!(switched[1].to, 1);
        assert_eq!(switched[1].args[0], "start");
        assert_eq!(switched[1].args[1], z5);

        // Eager expiration in list() removes z0 after 10 s without waiting for tick.
        let t_exp = t0 + Duration::from_secs(15);
        let (all, _) = f.list(None, t_exp);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0]["id"], z5);
        assert_eq!(all[0]["zone"], 5);
        assert!(f.list(Some(0), t_exp).0.is_empty());
        assert_eq!(f.list(Some(5), t_exp).0.len(), 1);

        // Late-ready player 3 in zone 0 after z0 expired receives nothing.
        assert!(f.ready(3, Some(0), t_exp).is_empty());
        assert_ne!(z0, z5);
    }

    #[test]
    fn lua_bindings_validate_args_defaults_and_zone_options() {
        let state = Rc::new(RefCell::new(Fires::default()));
        let sent = Rc::new(RefCell::new(Vec::<Out>::new()));
        let sink = sent.clone();
        let vm = Vm::new("fire_test", Limits::SERVER, |_| {}).unwrap();
        bind_with(
            &vm,
            &state,
            1,
            Rc::new(move |out| sink.borrow_mut().extend(out)),
        )
        .unwrap();

        state.borrow_mut().ready(9, Some(0), Instant::now());
        state.borrow_mut().ready(10, Some(3), Instant::now());

        vm.load(
            "ok.luau",
            r#"
            local f1 = fire.start(10, 20, 30)
            assert(f1 == 1)
            local f2 = fire.start(1, 2, 3, { max_children = 12, gas = false, duration_ms = 5000, bucket = 3 })
            assert(f2 == 2)
            local all = fire.list()
            assert(#all == 2)
            assert(all[1].max_children == 5 and all[1].gas == true and all[1].zone == 0)
            assert(all[2].max_children == 12 and all[2].gas == false and all[2].zone == 3)
            local only3 = fire.list(3)
            assert(#only3 == 1 and only3[1].id == f2)
            assert(fire.extinguish(10, 20, 30, 5) == 1)
            assert(fire.remove(f2) == true)
            assert(fire.remove(f2) == false)
            assert(#fire.list() == 0)
        "#,
        )
        .unwrap();

        // Player 9 saw zone 0 events; player 10 saw zone 3 events.
        let s = sent.borrow();
        assert!(
            s.iter()
                .any(|o| o.to == 9 && o.args[0] == "start" && o.args[1] == 1)
        );
        assert!(
            s.iter()
                .any(|o| o.to == 10 && o.args[0] == "start" && o.args[1] == 2)
        );
        assert!(!s.iter().any(|o| o.to == 9 && o.args[1] == 2));
        assert!(!s.iter().any(|o| o.to == 10 && o.args[1] == 1));

        // Invalid arguments raise.
        for bad in [
            "fire.start(0/0, 0, 0)",
            "fire.start(200000, 0, 0)",
            "fire.start(0, 0, 0, { max_children = 26 })",
            "fire.start(0, 0, 0, { gas = 1 })",
            "fire.start(0, 0, 0, { duration_ms = 500 })",
            "fire.start(0, 0, 0, { zone = 1, bucket = 1 })",
            "fire.start(0, 0, 0, { zone = -1 })",
            "fire.extinguish(0, 0, 0, 0.1)",
            "fire.extinguish(0, 0, 0, 101)",
            "fire.extinguish(0, 0, 0, 5, -1)",
            "fire.list(-1)",
        ] {
            assert!(
                vm.load("bad.luau", bad).is_err(),
                "expected error for: {bad}"
            );
        }
    }
}
