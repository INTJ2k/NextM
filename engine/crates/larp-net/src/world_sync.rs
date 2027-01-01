//! Shared world state for vehicle doors (all 8 doors, including rear truck
//! doors and on-foot non-owner opens), map doors (unlocked and forced, with
//! swing direction/ratio), and dynamic map objects (3D position, height, 3D
//! rotation, velocity, settled pose, and broken state).
//!
//! Negotiated per connection without a `mod_v1` bit (all 32 bits are taken)
//! and without adding `ClientMsg` / `ServerMsg` variants (so older clients and
//! servers under `same_build = false` never fail JSON decoding):
//! - Once connected, a capable game sends [`READY`] with no arguments.
//! - A capable server sets `takes_world_sync` on that peer, replies once with
//!   [`EVENT`] `["ok"]`, and pushes nearby delta state.
//! - A game never sends [`EVENT`] reports until it receives `["ok"]`, and the
//!   server never sends [`EVENT`] to a peer that has not sent [`READY`].

use std::time::Duration;

use serde_json::Value;

/// Argument-free handshake from a capable client, sent once on connect.
/// Older servers pass it to scripts (which ignore it) and never reply.
pub const READY: &str = "sixm:wsync:ok";
/// Internal bidirectional world-sync event. Server scripts may not emit it.
pub const EVENT: &str = "sixm:wsync";

/// Highest vehicle door index supported on the wire (`0..=7`: front/rear
/// sides, hood, boot, and rear cargo/truck doors `back` / `back2`).
pub const MAX_VEH_DOOR: u8 = 7;
/// Maximum map doors sent in a single delta batch.
pub const MAX_DOORS_BATCH: usize = 32;
/// Maximum dynamic map objects sent in a single delta batch.
pub const MAX_OBJECTS_BATCH: usize = 32;
/// Maximum allowed displacement (m) from a map object's rest origin.
pub const MAX_OBJ_DISPLACEMENT: f32 = 60.0;
/// Maximum allowed 3D linear speed (m/s) for a dynamic map object.
pub const MAX_OBJ_SPEED: f32 = 45.0;
/// Small quantization rounding tolerance (m) when decoding quantized coordinates.
const DECODE_DISP_SLACK: f32 = 0.005;
/// Small quantization rounding tolerance (m/s) when decoding quantized 3D velocity.
const DECODE_SPEED_SLACK: f32 = 0.05;

/// Map object has come to rest at `pos` / `rot` (zero velocity).
pub const OBJ_FLAG_SETTLED: u8 = 1 << 0;
/// Map object was destroyed / broken.
pub const OBJ_FLAG_BROKEN: u8 = 1 << 1;
/// Valid mask of map object state flags.
pub const OBJ_FLAGS_MASK: u8 = OBJ_FLAG_SETTLED | OBJ_FLAG_BROKEN;

/// Per-player rate limit for [`EVENT`] reports (sustained ~8.3/s, burst 24).
pub const LIMIT: crate::server::Limit = crate::server::Limit {
    burst: 24.0,
    every: Duration::from_millis(120),
};

const MAX_PLACE_MM: i64 = (crate::proto::MAX_PLACE as i64) * 1000;
const MAX_DEG_CENTI: i64 = 18_000;
const MAX_VEL_CM: i64 = (MAX_OBJ_SPEED as i64) * 100;
const MAX_RATIO_CENTI: i64 = 100;

/// On-foot non-owner request to open or close one door on a shared vehicle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VehDoor {
    pub obj: u32,
    pub door: u8,
    pub open: bool,
}

impl VehDoor {
    pub fn valid(&self) -> bool {
        self.obj != 0 && self.door <= MAX_VEH_DOOR
    }
}

/// State of a registered map door (open/closed, swing direction & ratio, and
/// whether it was forced open).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapDoor {
    /// Engine door registry hash (`u64`, identical across all clients).
    pub id: u64,
    /// World coordinates of the door (`x, y, z` in metres).
    pub at: [f32; 3],
    /// Signed open ratio in `-1.0..=1.0` (`0.0` = closed).
    pub ratio: f32,
    /// Whether the player forced a locked door open.
    pub forced: bool,
}

impl MapDoor {
    pub fn valid(&self) -> bool {
        self.id != 0
            && on_map(self.at)
            && self.ratio.is_finite()
            && (-1.0..=1.0).contains(&self.ratio)
    }

    pub fn is_open(&self) -> bool {
        self.ratio.abs() > 0.05
    }
}

/// Full 6-DOF dynamic state of an ambient map `CObject`, keyed by its model
/// hash and undisturbed map origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapObject {
    /// 64-bit model hash of the map object.
    pub model: u64,
    /// Undisturbed world spawn/rest coordinates (`x, y, z` in metres).
    pub origin: [f32; 3],
    /// Current world coordinates including height (`x, y, z` in metres).
    pub pos: [f32; 3],
    /// Current 3D Euler rotation in degrees (`pitch, roll, yaw`, order 2, wrapped to `[-180, 180]`).
    pub rot: [f32; 3],
    /// Current linear velocity in m/s (`vx, vy, vz`).
    pub vel: [f32; 3],
    /// Bitmask of [`OBJ_FLAG_SETTLED`] and [`OBJ_FLAG_BROKEN`].
    pub flags: u8,
}

impl MapObject {
    /// Strict validation before encoding/sending.
    pub fn valid(&self) -> bool {
        self.valid_with_slack(0.0, 0.0)
    }

    /// Validation allowing small millimetre / centimetre-per-second quantization
    /// rounding slack after decoding from the wire.
    fn valid_decoded(&self) -> bool {
        self.valid_with_slack(DECODE_DISP_SLACK, DECODE_SPEED_SLACK)
            && self.rot.iter().all(|v| (-180.0..=180.0).contains(v))
    }

    fn valid_with_slack(&self, disp_slack: f32, speed_slack: f32) -> bool {
        self.model != 0
            && on_map(self.origin)
            && on_map(self.pos)
            && dist3(self.origin, self.pos) <= MAX_OBJ_DISPLACEMENT + disp_slack
            && self.rot.iter().all(|v| v.is_finite())
            && self
                .vel
                .iter()
                .all(|v| v.is_finite() && v.abs() <= MAX_OBJ_SPEED)
            && dist3(self.vel, [0.0; 3]) <= MAX_OBJ_SPEED + speed_slack
            && (self.flags & !OBJ_FLAGS_MASK) == 0
    }

    pub fn settled(&self) -> bool {
        self.flags & OBJ_FLAG_SETTLED != 0
    }

    pub fn broken(&self) -> bool {
        self.flags & OBJ_FLAG_BROKEN != 0
    }
}

/// Server-assigned record for a tracked dynamic map object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ServerMapObject {
    pub id: u32,
    pub obj: MapObject,
}

/// Client-to-server world-sync payload inside [`EVENT`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ClientWorldMsg {
    VehDoor(VehDoor),
    MapDoor(MapDoor),
    MapObject(MapObject),
}

/// Server-to-client world-sync payload inside [`EVENT`].
#[derive(Clone, Debug, PartialEq)]
pub enum ServerWorldMsg {
    Ok,
    Clear,
    VehDoor(VehDoor),
    DoorsSet(Vec<MapDoor>),
    DoorsDel(Vec<u64>),
    ObjectsSet(Vec<ServerMapObject>),
    ObjectsDel(Vec<u32>),
}

/// Normalizes a finite angle in degrees into `[-180.0, 180.0]`.
pub fn wrap_deg(deg: f32) -> f32 {
    if !deg.is_finite() {
        return 0.0;
    }
    let mut a = deg.rem_euclid(360.0);
    if a > 180.0 {
        a -= 360.0;
    }
    if a == -0.0 {
        0.0
    } else {
        a
    }
}

/// Euclidean distance in 3D metres.
pub fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn on_map(p: [f32; 3]) -> bool {
    p.iter()
        .all(|v| v.is_finite() && v.abs() <= crate::proto::MAX_PLACE)
}

fn hex16(v: u64) -> Value {
    Value::String(format!("{v:016x}"))
}

fn read_hex16(v: &Value) -> Option<u64> {
    let s = v.as_str().filter(|s| s.len() == 16)?;
    u64::from_str_radix(s, 16).ok().filter(|id| *id != 0)
}

fn q_mm(v: f32) -> Option<Value> {
    if !v.is_finite() || v.abs() > crate::proto::MAX_PLACE {
        return None;
    }
    let n = (f64::from(v) * 1000.0).round() as i64;
    (-MAX_PLACE_MM..=MAX_PLACE_MM)
        .contains(&n)
        .then(|| Value::from(n))
}

fn read_mm(v: &Value) -> Option<f32> {
    let n = v.as_i64()?;
    (-MAX_PLACE_MM..=MAX_PLACE_MM)
        .contains(&n)
        .then_some((n as f64 / 1000.0) as f32)
}

fn q_deg(v: f32) -> Option<Value> {
    if !v.is_finite() {
        return None;
    }
    let w = wrap_deg(v);
    let n = (f64::from(w) * 100.0)
        .round()
        .clamp(-MAX_DEG_CENTI as f64, MAX_DEG_CENTI as f64) as i64;
    Some(Value::from(n))
}

fn read_deg(v: &Value) -> Option<f32> {
    let n = v.as_i64()?;
    (-MAX_DEG_CENTI..=MAX_DEG_CENTI)
        .contains(&n)
        .then_some((n as f64 / 100.0) as f32)
}

fn q_vel(v: f32) -> Option<Value> {
    if !v.is_finite() || v.abs() > MAX_OBJ_SPEED {
        return None;
    }
    let n = (f64::from(v) * 100.0)
        .round()
        .clamp(-MAX_VEL_CM as f64, MAX_VEL_CM as f64) as i64;
    Some(Value::from(n))
}

fn read_vel(v: &Value) -> Option<f32> {
    let n = v.as_i64()?;
    (-MAX_VEL_CM..=MAX_VEL_CM)
        .contains(&n)
        .then_some((n as f64 / 100.0) as f32)
}

fn q_ratio(v: f32) -> Option<Value> {
    if !v.is_finite() {
        return None;
    }
    let c = v.clamp(-1.0, 1.0);
    let n = (f64::from(c) * 100.0)
        .round()
        .clamp(-MAX_RATIO_CENTI as f64, MAX_RATIO_CENTI as f64) as i64;
    Some(Value::from(n))
}

fn read_ratio(v: &Value) -> Option<f32> {
    let n = v.as_i64()?;
    (-MAX_RATIO_CENTI..=MAX_RATIO_CENTI)
        .contains(&n)
        .then_some((n as f64 / 100.0) as f32)
}

fn read_u32_nz(v: &Value) -> Option<u32> {
    let n = v.as_u64()?;
    let n = u32::try_from(n).ok()?;
    (n != 0).then_some(n)
}

fn decode_veh_door(args: &[Value]) -> Option<VehDoor> {
    let [_, obj, door, open] = args else {
        return None;
    };
    let door = u8::try_from(door.as_u64()?).ok()?;
    let open = match open.as_u64() {
        Some(0) => false,
        Some(1) => true,
        _ => open.as_bool()?,
    };
    let v = VehDoor {
        obj: read_u32_nz(obj)?,
        door,
        open,
    };
    v.valid().then_some(v)
}

fn encode_door_fields(d: &MapDoor) -> Option<Vec<Value>> {
    if !d.valid() {
        return None;
    }
    Some(vec![
        hex16(d.id),
        q_mm(d.at[0])?,
        q_mm(d.at[1])?,
        q_mm(d.at[2])?,
        q_ratio(d.ratio)?,
        Value::from(u8::from(d.forced)),
    ])
}

fn decode_door_fields(a: &[Value]) -> Option<MapDoor> {
    let [id, x, y, z, ratio, forced] = a else {
        return None;
    };
    let forced = match forced.as_u64() {
        Some(0) => false,
        Some(1) => true,
        _ => forced.as_bool()?,
    };
    let door = MapDoor {
        id: read_hex16(id)?,
        at: [read_mm(x)?, read_mm(y)?, read_mm(z)?],
        ratio: read_ratio(ratio)?,
        forced,
    };
    door.valid().then_some(door)
}

fn encode_obj_fields(o: &MapObject) -> Option<Vec<Value>> {
    if !o.valid() {
        return None;
    }
    Some(vec![
        hex16(o.model),
        q_mm(o.origin[0])?,
        q_mm(o.origin[1])?,
        q_mm(o.origin[2])?,
        q_mm(o.pos[0])?,
        q_mm(o.pos[1])?,
        q_mm(o.pos[2])?,
        q_deg(o.rot[0])?,
        q_deg(o.rot[1])?,
        q_deg(o.rot[2])?,
        q_vel(o.vel[0])?,
        q_vel(o.vel[1])?,
        q_vel(o.vel[2])?,
        Value::from(o.flags),
    ])
}

fn decode_obj_fields(a: &[Value]) -> Option<MapObject> {
    let [model, ox, oy, oz, px, py, pz, rx, ry, rz, vx, vy, vz, flags] = a else {
        return None;
    };
    let flags = u8::try_from(flags.as_u64()?).ok()?;
    let obj = MapObject {
        model: read_hex16(model)?,
        origin: [read_mm(ox)?, read_mm(oy)?, read_mm(oz)?],
        pos: [read_mm(px)?, read_mm(py)?, read_mm(pz)?],
        rot: [read_deg(rx)?, read_deg(ry)?, read_deg(rz)?],
        vel: [read_vel(vx)?, read_vel(vy)?, read_vel(vz)?],
        flags,
    };
    obj.valid_decoded().then_some(obj)
}

/// Encodes a client-to-server world-sync message as JSON [`EVENT`] arguments.
pub fn encode_client(msg: &ClientWorldMsg) -> Option<Vec<Value>> {
    match msg {
        ClientWorldMsg::VehDoor(v) => {
            if !v.valid() {
                return None;
            }
            Some(vec![
                Value::from("vd"),
                Value::from(v.obj),
                Value::from(v.door),
                Value::from(u8::from(v.open)),
            ])
        }
        ClientWorldMsg::MapDoor(d) => {
            let mut out = Vec::with_capacity(7);
            out.push(Value::from("md"));
            out.extend(encode_door_fields(d)?);
            Some(out)
        }
        ClientWorldMsg::MapObject(o) => {
            let mut out = Vec::with_capacity(15);
            out.push(Value::from("mo"));
            out.extend(encode_obj_fields(o)?);
            Some(out)
        }
    }
}

/// Decodes a client-to-server [`EVENT`] argument list, rejecting malformed or
/// out-of-range fields.
pub fn decode_client(args: &[Value]) -> Option<ClientWorldMsg> {
    let tag = args.first()?.as_str()?;
    match tag {
        "vd" => Some(ClientWorldMsg::VehDoor(decode_veh_door(args)?)),
        "md" => Some(ClientWorldMsg::MapDoor(decode_door_fields(&args[1..])?)),
        "mo" => Some(ClientWorldMsg::MapObject(decode_obj_fields(&args[1..])?)),
        _ => None,
    }
}

/// Encodes a server-to-client world-sync message as JSON [`EVENT`] arguments.
pub fn encode_server(msg: &ServerWorldMsg) -> Vec<Value> {
    match msg {
        ServerWorldMsg::Ok => vec![Value::from("ok")],
        ServerWorldMsg::Clear => vec![Value::from("clr")],
        ServerWorldMsg::VehDoor(v) => vec![
            Value::from("vd"),
            Value::from(v.obj),
            Value::from(v.door),
            Value::from(u8::from(v.open)),
        ],
        ServerWorldMsg::DoorsSet(list) => {
            let items: Vec<Value> = list
                .iter()
                .take(MAX_DOORS_BATCH)
                .filter_map(|d| encode_door_fields(d).map(Value::Array))
                .collect();
            vec![Value::from("ds"), Value::Array(items)]
        }
        ServerWorldMsg::DoorsDel(ids) => {
            let items: Vec<Value> = ids
                .iter()
                .copied()
                .filter(|id| *id != 0)
                .take(MAX_DOORS_BATCH)
                .map(hex16)
                .collect();
            vec![Value::from("dd"), Value::Array(items)]
        }
        ServerWorldMsg::ObjectsSet(list) => {
            let items: Vec<Value> = list
                .iter()
                .take(MAX_OBJECTS_BATCH)
                .filter(|s| s.id != 0)
                .filter_map(|s| {
                    let mut row = Vec::with_capacity(15);
                    row.push(Value::from(s.id));
                    row.extend(encode_obj_fields(&s.obj)?);
                    Some(Value::Array(row))
                })
                .collect();
            vec![Value::from("os"), Value::Array(items)]
        }
        ServerWorldMsg::ObjectsDel(ids) => {
            let items: Vec<Value> = ids
                .iter()
                .copied()
                .filter(|id| *id != 0)
                .take(MAX_OBJECTS_BATCH)
                .map(Value::from)
                .collect();
            vec![Value::from("od"), Value::Array(items)]
        }
    }
}

/// Decodes a server-to-client [`EVENT`] argument list.
pub fn decode_server(args: &[Value]) -> Option<ServerWorldMsg> {
    let tag = args.first()?.as_str()?;
    match tag {
        "ok" if args.len() == 1 => Some(ServerWorldMsg::Ok),
        "clr" if args.len() == 1 => Some(ServerWorldMsg::Clear),
        "vd" => Some(ServerWorldMsg::VehDoor(decode_veh_door(args)?)),
        "ds" => {
            let [_, Value::Array(items)] = args else {
                return None;
            };
            if items.len() > MAX_DOORS_BATCH {
                return None;
            }
            let doors = items
                .iter()
                .map(|row| decode_door_fields(row.as_array()?))
                .collect::<Option<Vec<_>>>()?;
            Some(ServerWorldMsg::DoorsSet(doors))
        }
        "dd" => {
            let [_, Value::Array(items)] = args else {
                return None;
            };
            if items.len() > MAX_DOORS_BATCH {
                return None;
            }
            let ids = items
                .iter()
                .map(read_hex16)
                .collect::<Option<Vec<_>>>()?;
            Some(ServerWorldMsg::DoorsDel(ids))
        }
        "os" => {
            let [_, Value::Array(items)] = args else {
                return None;
            };
            if items.len() > MAX_OBJECTS_BATCH {
                return None;
            }
            let objs = items
                .iter()
                .map(|row| {
                    let row = row.as_array()?;
                    let id = read_u32_nz(row.first()?)?;
                    let obj = decode_obj_fields(&row[1..])?;
                    Some(ServerMapObject { id, obj })
                })
                .collect::<Option<Vec<_>>>()?;
            Some(ServerWorldMsg::ObjectsSet(objs))
        }
        "od" => {
            let [_, Value::Array(items)] = args else {
                return None;
            };
            if items.len() > MAX_OBJECTS_BATCH {
                return None;
            }
            let ids = items
                .iter()
                .map(read_u32_nz)
                .collect::<Option<Vec<_>>>()?;
            Some(ServerWorldMsg::ObjectsDel(ids))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close3(a: [f32; 3], b: [f32; 3], eps: f32) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() <= eps)
    }

    #[test]
    fn client_messages_round_trip_with_quantization() {
        let vd = VehDoor {
            obj: 42,
            door: 7,
            open: true,
        };
        let wire = encode_client(&ClientWorldMsg::VehDoor(vd)).unwrap();
        assert_eq!(decode_client(&wire), Some(ClientWorldMsg::VehDoor(vd)));

        let md = MapDoor {
            id: 0x00f0_ab5a_722a_b8ad,
            at: [123.456, -78.901, 4.321],
            ratio: -0.75,
            forced: true,
        };
        let wire = encode_client(&ClientWorldMsg::MapDoor(md)).unwrap();
        let Some(ClientWorldMsg::MapDoor(got)) = decode_client(&wire) else {
            panic!("expected map door");
        };
        assert_eq!(got.id, md.id);
        assert!(close3(got.at, md.at, 0.002));
        assert!((got.ratio - md.ratio).abs() <= 0.011);
        assert_eq!(got.forced, md.forced);

        let mo = MapObject {
            model: 0x1234_5678_9abc_def0,
            origin: [-300.125, 412.5, 11.25],
            pos: [-298.75, 415.0, 12.625],
            rot: [15.25, -42.5, 270.0],
            vel: [3.2, -1.45, 0.8],
            flags: OBJ_FLAG_SETTLED,
        };
        let wire = encode_client(&ClientWorldMsg::MapObject(mo)).unwrap();
        let Some(ClientWorldMsg::MapObject(got)) = decode_client(&wire) else {
            panic!("expected map object");
        };
        assert_eq!(got.model, mo.model);
        assert!(close3(got.origin, mo.origin, 0.002));
        assert!(close3(got.pos, mo.pos, 0.002));
        assert!(close3(got.rot, [15.25, -42.5, -90.0], 0.02));
        assert!(close3(got.vel, mo.vel, 0.02));
        assert_eq!(got.flags, mo.flags);
    }

    #[test]
    fn server_messages_round_trip() {
        assert_eq!(
            decode_server(&encode_server(&ServerWorldMsg::Ok)),
            Some(ServerWorldMsg::Ok)
        );
        assert_eq!(
            decode_server(&encode_server(&ServerWorldMsg::Clear)),
            Some(ServerWorldMsg::Clear)
        );
        let vd = VehDoor {
            obj: 9,
            door: 6,
            open: false,
        };
        assert_eq!(
            decode_server(&encode_server(&ServerWorldMsg::VehDoor(vd))),
            Some(ServerWorldMsg::VehDoor(vd))
        );
        let door = MapDoor {
            id: 0xdead_beef_0000_0001,
            at: [1.0, 2.0, 3.0],
            ratio: 0.9,
            forced: false,
        };
        assert_eq!(
            decode_server(&encode_server(&ServerWorldMsg::DoorsSet(vec![door]))),
            Some(ServerWorldMsg::DoorsSet(vec![door]))
        );
        assert_eq!(
            decode_server(&encode_server(&ServerWorldMsg::DoorsDel(vec![door.id]))),
            Some(ServerWorldMsg::DoorsDel(vec![door.id]))
        );
        let obj = ServerMapObject {
            id: 77,
            obj: MapObject {
                model: 0xaaaa_bbbb_cccc_dddd,
                origin: [10.0, 20.0, 30.0],
                pos: [12.0, 21.0, 30.5],
                rot: [0.0, 45.0, -135.0],
                vel: [0.0, 0.0, 0.0],
                flags: OBJ_FLAG_BROKEN,
            },
        };
        assert_eq!(
            decode_server(&encode_server(&ServerWorldMsg::ObjectsSet(vec![obj]))),
            Some(ServerWorldMsg::ObjectsSet(vec![obj]))
        );
        assert_eq!(
            decode_server(&encode_server(&ServerWorldMsg::ObjectsDel(vec![77]))),
            Some(ServerWorldMsg::ObjectsDel(vec![77]))
        );
    }

    #[test]
    fn quantization_boundary_and_i64_min_and_3d_speed_are_handled_safely() {
        // Exact boundary displacement that rounds up by 0.001 m on millimeter quantization.
        let edge = MapObject {
            model: 0x1111_2222_3333_4444,
            origin: [-0.0005, 0.0, 0.0],
            pos: [MAX_OBJ_DISPLACEMENT - 0.0005, 0.0, 0.0],
            rot: [0.0; 3],
            vel: [0.0; 3],
            flags: 0,
        };
        let wire = encode_client(&ClientWorldMsg::MapObject(edge)).unwrap();
        assert!(
            decode_client(&wire).is_some(),
            "boundary millimeter rounding must still decode cleanly"
        );

        // 3D speed norm exceeding MAX_OBJ_SPEED rejected even when each component <= MAX_OBJ_SPEED.
        let fast_diag = MapObject {
            model: 0x1111,
            origin: [0.0; 3],
            pos: [1.0, 0.0, 0.0],
            rot: [0.0; 3],
            vel: [35.0, 35.0, 35.0], // norm ~60.6 > 45.0
            flags: 0,
        };
        assert!(encode_client(&ClientWorldMsg::MapObject(fast_diag)).is_none());

        // i64::MIN must never panic (debug) or wrap-bypass (release) in any quantized field.
        let min_v = Value::from(i64::MIN);
        assert!(read_mm(&min_v).is_none());
        assert!(read_deg(&min_v).is_none());
        assert!(read_vel(&min_v).is_none());
        assert!(read_ratio(&min_v).is_none());
        assert!(decode_client(&[
            Value::from("md"),
            Value::from("00f0ab5a722ab8ad"),
            min_v.clone(),
            Value::from(0),
            Value::from(0),
            Value::from(100),
            Value::from(0),
        ])
        .is_none());
        assert!(decode_client(&[
            Value::from("mo"),
            Value::from("00f0ab5a722ab8ad"),
            Value::from(0),
            Value::from(0),
            Value::from(0),
            Value::from(0),
            Value::from(0),
            Value::from(0),
            min_v,
            Value::from(0),
            Value::from(0),
            Value::from(0),
            Value::from(0),
            Value::from(0),
            Value::from(0),
        ])
        .is_none());
    }

    #[test]
    fn malformed_and_out_of_range_payloads_are_rejected() {
        assert!(encode_client(&ClientWorldMsg::VehDoor(VehDoor {
            obj: 1,
            door: 8,
            open: true,
        }))
        .is_none());
        assert!(decode_client(&[
            Value::from("vd"),
            Value::from(1),
            Value::from(8),
            Value::from(1)
        ])
        .is_none());
        assert!(decode_client(&[
            Value::from("vd"),
            Value::from(0),
            Value::from(0),
            Value::from(1)
        ])
        .is_none());

        let bad_disp = MapObject {
            model: 1,
            origin: [0.0, 0.0, 0.0],
            pos: [MAX_OBJ_DISPLACEMENT + 10.0, 0.0, 0.0],
            rot: [0.0; 3],
            vel: [0.0; 3],
            flags: 0,
        };
        assert!(encode_client(&ClientWorldMsg::MapObject(bad_disp)).is_none());

        let bad_nan = MapObject {
            model: 1,
            origin: [f32::NAN, 0.0, 0.0],
            pos: [0.0; 3],
            rot: [0.0; 3],
            vel: [0.0; 3],
            flags: 0,
        };
        assert!(encode_client(&ClientWorldMsg::MapObject(bad_nan)).is_none());

        let bad_flags = MapObject {
            model: 1,
            origin: [0.0; 3],
            pos: [0.0; 3],
            rot: [0.0; 3],
            vel: [0.0; 3],
            flags: 0x04,
        };
        assert!(encode_client(&ClientWorldMsg::MapObject(bad_flags)).is_none());

        let too_many: Vec<Value> = (1..=(MAX_OBJECTS_BATCH + 1))
            .map(|i| Value::from(i as u32))
            .collect();
        assert!(decode_server(&[Value::from("od"), Value::Array(too_many)]).is_none());

        assert!(decode_client(&[
            Value::from("md"),
            Value::from("0000000000000000"),
            Value::from(0),
            Value::from(0),
            Value::from(0),
            Value::from(100),
            Value::from(0),
        ])
        .is_none());
        assert!(decode_client(&[
            Value::from("md"),
            Value::from("1234"),
            Value::from(0),
            Value::from(0),
            Value::from(0),
            Value::from(100),
            Value::from(0),
        ])
        .is_none());
    }
}
