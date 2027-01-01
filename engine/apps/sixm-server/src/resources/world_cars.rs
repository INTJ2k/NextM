//! `world_car.*`: cars a resource keeps in the world, such as
//! parked cars that stay. The network keeps them ([`larp_net::server::world_cars`]):
//! made by a nearby game while a player is near, parked when nobody is,
//! under one id all along. The props (`plate`, `fuel`) are put on in
//! `car_props.luau`, which wraps `world_car.create`.

use std::sync::Arc;

use larp_net::server::Handle;
use larp_net::server::world_cars::WorldCarView;
use mlua::{LuaSerdeExt, Value};
use sixm_script::{Json, Vm};

use super::{CarLooks, car_looks_json};

/// A world car as a script sees it.
pub(super) fn json(c: &WorldCarView) -> Json {
    let [x, y, z] = c.pos;
    let mut j = serde_json::json!({
        "id": c.id, "resource": c.resource, "model": format!("{:016x}", c.model),
        "x": x, "y": y, "z": z, "heading": c.heading, "zone": c.zone,
        "parked": c.holder.is_none(),
    });
    if let Some(h) = c.holder {
        j["holder"] = Json::from(h);
    }
    if let Some(l) = c.looks.as_ref().filter(|l| l.kit != 0)
        && let Json::Object(looks) = car_looks_json(l)
    {
        for (k, v) in looks {
            j[k] = v;
        }
    }
    j
}

fn hex64(text: &str) -> Option<u64> {
    let digits = text.strip_prefix("0x").unwrap_or(text);
    if digits.is_empty() || digits.len() > 16 {
        return None;
    }
    u64::from_str_radix(digits, 16).ok().filter(|&m| m != 0)
}

pub(super) fn bind(vm: &Vm, handle: &Handle, instance: Arc<()>) -> Result<(), String> {
    let resource = vm.name().to_owned();
    let (h, mine) = (handle.clone(), instance.clone());
    vm.function("world_car", "create", move |lua, t: mlua::Table| {
        let fail = |why: &str| mlua::Error::runtime(format!("world_car.create: {why}"));
        let model = match t.raw_get::<Value>("model")? {
            Value::String(s) => hex64(&s.to_string_lossy()),
            _ => None,
        }
        .ok_or_else(|| fail("model is 1 to 16 hex digits, as spawn_car takes it"))?;
        let num = |k: &str| -> mlua::Result<Option<f64>> {
            match t.raw_get::<Value>(k)? {
                Value::Nil => Ok(None),
                Value::Integer(n) => Ok(Some(n as f64)),
                Value::Number(n) if n.is_finite() => Ok(Some(n)),
                _ => Err(fail(&format!("{k} is a number"))),
            }
        };
        let (Some(x), Some(y), Some(z)) = (num("x")?, num("y")?, num("z")?) else {
            return Err(fail("x, y and z are needed"));
        };
        let heading = num("heading")?.unwrap_or(0.);
        // `bucket` is FiveM's name for a zone.
        let zone = match num("zone")?.or(num("bucket")?) {
            None => 0,
            Some(z) if z >= 0. && z.fract() == 0. && z <= f64::from(u32::MAX) => z as u32,
            Some(_) => return Err(fail("zone is a whole number from 0")),
        };
        let looks = match t.raw_get::<Value>("looks")? {
            Value::Nil => None,
            v => Some(
                lua.from_value::<CarLooks>(v)
                    .map_err(|_| fail("looks is {kit, parts = {{slot, item}, ...}, dirt}, hashes as hex strings"))?
                    .checked()
                    .map_err(fail)?,
            ),
        };
        Ok(match h.add_world_car(&mine, &resource, model, [x as f32, y as f32, z as f32], heading as f32, zone, looks) {
            Some(id) => (Some(id), None),
            None => (None, Some(format!(
                "a resource keeps at most {} world cars, the server {}",
                larp_net::server::world_cars::MOST_EACH,
                larp_net::server::world_cars::MOST
            ))),
        })
    })?;
    let (h, mine) = (handle.clone(), instance);
    vm.function("world_car", "remove", move |_, id: u32| Ok(h.remove_world_car(&mine, id)))?;
    let h = handle.clone();
    vm.function("world_car", "get", move |lua, id: u32| match h.world_car(id) {
        Some(c) => sixm_script::to_lua(lua, &json(&c)),
        None => Ok(Value::Nil),
    })?;
    let h = handle.clone();
    vm.function("world_car", "list", move |lua, zone: Option<u32>| {
        let list: Vec<Json> = h.world_cars().iter().filter(|c| zone.is_none_or(|z| c.zone == z)).map(json).collect();
        sixm_script::to_lua(lua, &Json::Array(list))
    })?;
    // What FiveM's `GetAllVehicles` lists, without building every object
    // (`objects`) and world car (`world_car.list`) to keep only their ids.
    let h = handle.clone();
    vm.function("", "vehicle_ids", move |_, ()| Ok(h.vehicle_ids()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_is_up_to_sixteen_hex_digits_and_never_zero() {
        assert_eq!(hex64("3d45"), Some(0x3d45));
        assert_eq!(hex64("0x3d45"), Some(0x3d45));
        assert_eq!(hex64("ffffffffffffffff"), Some(u64::MAX));
        for bad in ["", "0", "0x", "1ffffffffffffffff", "car"] {
            assert_eq!(hex64(bad), None, "{bad}");
        }
    }
}
