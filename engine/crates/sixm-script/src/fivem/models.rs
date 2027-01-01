//! A model a FiveM script names, as this game's own: through the bundled
//! lists of people and cars (`category|name|model`, names from Kerosene's
//! lists, MIT, credited in the files). FiveM's model numbers are 32-bit
//! hashes of a name (`GetHashKey`); this game's models are 64-bit, and its
//! own reads give their low 53 bits (`GetEntityModel`). Only a listed name
//! links the two.

use mlua::Value;

use super::joaat;

const PEDS: &str = include_str!("../../../../apps/sixm-server/resources/peds/peds.txt");
const CARS: &str = include_str!("../../../../apps/sixm-server/resources/peds/vehicles.txt");
/// The part of a model the game's reads give a script.
const LOW_BITS: u64 = (1 << 53) - 1;

/// A listed model's kind: a person's or a car's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Listed {
    Ped,
    Car,
}

impl Listed {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Listed::Ped => "ped",
            Listed::Car => "car",
        }
    }
}

fn listed() -> impl Iterator<Item = (&'static str, (u64, Listed))> {
    let of = |text: &'static str, kind: Listed| {
        text.lines().filter(|l| !l.starts_with('#')).filter_map(move |line| {
            let mut parts = line.split('|');
            let (_, name, model) = (parts.next()?, parts.next()?, parts.next()?);
            Some((name, (u64::from_str_radix(model.trim(), 16).ok()?, kind)))
        })
    };
    of(PEDS, Listed::Ped).chain(of(CARS, Listed::Car))
}

/// The listed person's or car's whole model a script's value names: its
/// name (any case), FiveM's hash of that name (`GetHashKey`, signed or
/// not), or the game's own number for it (its low 53 bits). None for
/// anything else, hex digits included (those are a model already). With
/// it, whether the list is the people's or the cars'.
pub(crate) fn listed_model(v: &Value) -> Option<(u64, Listed)> {
    let n = match v {
        Value::String(s) => {
            let name = s.to_string_lossy();
            return listed().find(|(n, _)| n.eq_ignore_ascii_case(&name)).map(|(_, m)| m);
        }
        Value::Integer(n) => *n as f64,
        Value::Number(n) => *n,
        _ => return None,
    };
    if !n.is_finite() || n.fract() != 0.0 {
        return None;
    }
    if (f64::from(i32::MIN)..=f64::from(u32::MAX)).contains(&n) {
        let hash = if n < 0.0 { n as i32 } else { n as u32 as i32 };
        if let Some((_, m)) = listed().find(|(name, _)| joaat(name) == hash) {
            return Some(m);
        }
    }
    if (1.0..=LOW_BITS as f64).contains(&n) {
        let low = n as u64;
        return listed().find(|(_, (m, _))| m & LOW_BITS == low).map(|(_, m)| m);
    }
    None
}

/// A car's model as the game's reads give it (`GetEntityModel`), from what a
/// script names it by: a listed car's name (any case) or FiveM's hash of it,
/// else the number as it is. A name not listed gives FiveM's hash of it, no
/// model of this game. None for anything else.
pub(crate) fn car_token(v: &Value) -> Option<f64> {
    if let Some((m, Listed::Car)) = listed_model(v) {
        return Some((m & LOW_BITS) as f64);
    }
    match v {
        Value::Integer(n) => Some(*n as f64),
        Value::Number(n) => Some(*n),
        Value::String(s) => Some(f64::from(joaat(&s.to_string_lossy()))),
        _ => None,
    }
}

/// FiveM's kind of a car (`GetVehicleType`), from the category of the
/// listed car with this whole model: "bike" (motorcycles and bicycles),
/// "boat", "heli", "plane", else "automobile". None for a model not listed.
pub(crate) fn vehicle_type(model: u64) -> Option<&'static str> {
    CARS.lines().filter(|l| !l.starts_with('#')).find_map(|line| {
        let mut parts = line.split('|');
        let (category, _, m) = (parts.next()?, parts.next()?, parts.next()?);
        (u64::from_str_radix(m.trim(), 16).ok()? == model).then(|| match category {
            "Motorcycles & Bicycles" => "bike",
            "Boats" => "boat",
            "Helicopters" => "heli",
            "Planes" => "plane",
            _ => "automobile",
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listed_name_its_hash_and_the_games_number_give_the_whole_model() {
        let lua = mlua::Lua::new();
        let s = |t: &str| Value::String(lua.create_string(t).unwrap());
        // A person and a car from the lists.
        let ped = 0x682f_7549_0eda_43fb_u64;
        let car = 0x9132_b1fa_6b15_6c7c_u64;
        let (p, c) = (Some((ped, Listed::Ped)), Some((car, Listed::Car)));
        for (v, want) in [
            (s("ag_beu_player01_m_00"), p),
            (s("AG_BEU_PLAYER01_M_00"), p),
            (Value::Integer(joaat("ag_beu_player01_m_00").into()), p),
            (Value::Number(f64::from(joaat("ag_beu_player01_m_00") as u32)), p),
            (Value::Number((ped & LOW_BITS) as f64), p),
            (s("emerus"), c),
            (Value::Integer(joaat("EMERUS").into()), c),
            (Value::Number((car & LOW_BITS) as f64), c),
            // Not listed: a prop's name or hash, hex digits, nonsense.
            (s("prop_atm_01"), None),
            (Value::Integer(joaat("prop_atm_01").into()), None),
            (s("00000000000000ab"), None),
            (Value::Number(1.5), None),
            (Value::Number(f64::NAN), None),
            (Value::Boolean(true), None),
        ] {
            assert_eq!(listed_model(&v), want, "{v:?}");
        }
    }

    #[test]
    fn a_listed_cars_category_gives_fivems_vehicle_type() {
        let model = |name: &str| listed().find(|(n, _)| *n == name).map(|(_, (m, _))| m).unwrap();
        let first_of = |category: &str| {
            let line = CARS.lines().find(|l| l.starts_with(&format!("{category}|"))).unwrap();
            u64::from_str_radix(line.rsplit('|').next().unwrap().trim(), 16).unwrap()
        };
        assert_eq!(vehicle_type(model("emerus")), Some("automobile"));
        assert_eq!(vehicle_type(first_of("Motorcycles & Bicycles")), Some("bike"));
        assert_eq!(vehicle_type(first_of("Boats")), Some("boat"));
        assert_eq!(vehicle_type(first_of("Helicopters")), Some("heli"));
        assert_eq!(vehicle_type(first_of("Planes")), Some("plane"));
        assert_eq!(vehicle_type(0xab), None);
    }
}
