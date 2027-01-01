//! `ped.describe(id?)`: what can be seen of a player, as plain words and
//! numbers: their clothes by kind, whether they are on foot or in a vehicle
//! (its model, kind, plate and paint), which way they face and the street.
//! Only what this game reads: a field it can't read is left out (nil), never
//! guessed. No call of the game for a written description of a person is
//! known, so it is put together from the readers below.

use larp_mod_api::{Args, Guid, Mod, Vector3, game};

/// The kinds of clothes a description names, and the game's categories for
/// each, the one worn over the others first.
const SLOTS: [(&str, &[&str]); 7] = [
    (
        "top",
        &[
            "coats",
            "jackets",
            "hoodies",
            "sweatshirts",
            "vests",
            "gilets",
            "dress",
            "shirts",
            "tshirts",
            "tanktops",
        ],
    ),
    ("legs", &["pants", "shorts", "skirts", "dress"]),
    ("shoes", &["boots", "shoes"]),
    ("hat", &["helmets", "hats"]),
    ("glasses", &["shades", "goggles"]),
    ("mask", &["masks", "bandanas"]),
    ("bag", &["backpacks", "dufflebags", "handbags", "slings"]),
];

/// A category's plain name: its `alt` and `proxy` versions are the same
/// kind of clothes.
fn plain(name: &str) -> &str {
    name.strip_prefix("alt")
        .or_else(|| name.strip_prefix("proxy"))
        .unwrap_or(name)
}

/// For each kind of clothes, the piece worn there and its category, from the
/// pieces drawn (`piece text`, category name): the outermost category of the
/// kind that has a piece. Kinds with none are left out.
pub(crate) fn outfit<'a>(drawn: &'a [(String, &'a str)]) -> Vec<(&'static str, &'a str, &'a str)> {
    let mut out = Vec::new();
    for (kind, categories) in SLOTS {
        let worn = categories
            .iter()
            .find_map(|c| drawn.iter().find(|(_, name)| plain(name) == *c));
        if let Some((piece, name)) = worn {
            out.push((kind, plain(name), piece.as_str()));
        }
    }
    out
}

/// Which way a heading faces, in degrees as this game gives them (0 north,
/// counter-clockwise: 90 is west), as one of eight compass words.
pub(crate) fn direction(heading: f32) -> Option<&'static str> {
    const WORDS: [&str; 8] = [
        "north",
        "north-west",
        "west",
        "south-west",
        "south",
        "south-east",
        "east",
        "north-east",
    ];
    if !heading.is_finite() {
        return None;
    }
    let step = ((heading.rem_euclid(360.0) + 22.5) / 45.0) as usize % 8;
    Some(WORDS[step])
}

/// The nearest plain colour word to a paint's colour (r, g, b), worked out
/// here from the numbers: the game gives its paints no names.
pub(crate) fn colour_word([r, g, b]: [u8; 3]) -> &'static str {
    let (r, g, b) = (
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let chroma = max - min;
    if max < 0.15 {
        return "black";
    }
    if chroma < 0.12 {
        return match max {
            v if v > 0.85 => "white",
            v if v > 0.55 => "silver",
            _ => "grey",
        };
    }
    let hue = if max == r {
        60.0 * ((g - b) / chroma).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / chroma + 2.0)
    } else {
        60.0 * ((r - g) / chroma + 4.0)
    };
    match hue {
        h if !(15.0..345.0).contains(&h) => {
            if max < 0.5 {
                "maroon"
            } else if min > 0.55 {
                "pink"
            } else {
                "red"
            }
        }
        h if h < 45.0 => {
            if max < 0.6 {
                "brown"
            } else {
                "orange"
            }
        }
        h if h < 70.0 => {
            if max < 0.6 {
                "olive"
            } else {
                "yellow"
            }
        }
        h if h < 165.0 => "green",
        h if h < 200.0 => "teal",
        h if h < 255.0 => "blue",
        h if h < 290.0 => "purple",
        _ => "pink",
    }
}

/// What kind of vehicle a class is, as a word, or nothing for one this
/// build can't tell.
fn class_word(class: crate::carinput::VehicleClass) -> Option<&'static str> {
    use crate::carinput::VehicleClass::*;
    match class {
        Road => Some("car"),
        Bike => Some("motorbike"),
        Boat => Some("boat"),
        Heli => Some("helicopter"),
        Plane => Some("plane"),
        Other => None,
    }
}

/// A paint on a car: its catalog item and colour, with the colour's word.
pub(crate) struct Paint {
    pub item: u32,
    pub rgb: [u8; 3],
    pub word: &'static str,
}

/// The vehicle a person is in.
pub(crate) struct Vehicle {
    pub model: Option<u64>,
    pub class: Option<&'static str>,
    pub plate: Option<String>,
    pub object: Option<u32>,
    pub driver: Option<bool>,
    pub primary: Option<Paint>,
    pub secondary: Option<Paint>,
}

/// What can be seen of a person.
pub(crate) struct Description {
    pub on_foot: bool,
    pub heading: Option<f32>,
    pub direction: Option<&'static str>,
    pub street: Option<String>,
    pub cross: Option<String>,
    /// (kind, category, piece), as [`outfit`] gives them; none when the
    /// pieces can't be read.
    pub outfit: Option<Vec<(&'static str, String, String)>>,
    pub vehicle: Option<Vehicle>,
}

/// One paint slot of `car`, through its catalog colour.
fn paint(m: &Mod, car: Guid, slot: u32) -> Option<Paint> {
    use crate::vehicle_paint::{SLOT_ITEM, catalog_rgb};
    let item = m
        .call(SLOT_ITEM, &Args::new().guid(car).uint(slot))
        .map(|r| r.uint())?;
    if item == 0 || item == u32::MAX {
        return None;
    }
    let rgb = catalog_rgb(m, item)?;
    Some(Paint {
        item,
        rgb,
        word: colour_word(rgb),
    })
}

fn vehicle(m: &Mod, ped: Guid, car: Guid) -> Vehicle {
    use crate::vehicle_paint::PAINT_SLOTS;
    let reads_paint = m.native_exists(crate::vehicle_paint::SLOT_ITEM);
    let driver = m
        .call(
            larp_mod_api::natives::GET_PED_IN_VEHICLE_SEAT,
            &Args::new().guid(car).int(-1),
        )
        .map(|r| r.guid() == ped);
    Vehicle {
        model: crate::world::model_of(m, car),
        class: crate::carinput::vehicle_class(car).and_then(class_word),
        plate: crate::plate::read(m, car),
        object: crate::objects::object_id_for_vehicle(car),
        driver,
        primary: reads_paint.then(|| paint(m, car, PAINT_SLOTS[0])).flatten(),
        secondary: reads_paint.then(|| paint(m, car, PAINT_SLOTS[1])).flatten(),
    }
}

/// What can be seen of `ped`, a player's ped here (our own, or a copy).
/// `None` when it is not there.
pub(crate) fn of(m: &Mod, ped: Guid) -> Option<Description> {
    if crate::world::existence(m, ped) != Some(true) {
        return None;
    }
    let car = crate::world::vehicle_of(m, ped);
    let heading = car.or(Some(ped)).and_then(|e| crate::world::heading(m, e));
    let at: Option<Vector3> = game::coords(m, ped);
    let place = at.and_then(|at| crate::location::at(m, at));
    let outfit = crate::outfit::drawn_named(ped).map(|drawn| {
        outfit(&drawn)
            .into_iter()
            .map(|(kind, category, piece)| (kind, category.to_owned(), piece.to_owned()))
            .collect()
    });
    Some(Description {
        on_foot: car.is_none(),
        heading,
        direction: heading.and_then(direction),
        street: place.as_ref().and_then(|p| p.street.clone()),
        cross: place.and_then(|p| p.cross),
        outfit,
        vehicle: car.map(|car| vehicle(m, ped, car)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(list: &[(&str, &'static str)]) -> Vec<(String, &'static str)> {
        list.iter().map(|(p, c)| (p.to_string(), *c)).collect()
    }

    #[test]
    fn the_outermost_piece_of_each_kind_is_named() {
        let d = drawn(&[
            ("00000001", "tshirts"),
            ("00000002", "altjackets"),
            ("00000003", "pants"),
            ("00000004", "boots"),
            ("00000005", "proxyhats"),
            ("00000006", "shades"),
            ("00000007", "bodyuppers"),
            ("00000008", "backpacks"),
        ]);
        let out = outfit(&d);
        assert_eq!(
            out,
            [
                ("top", "jackets", "00000002"),
                ("legs", "pants", "00000003"),
                ("shoes", "boots", "00000004"),
                ("hat", "hats", "00000005"),
                ("glasses", "shades", "00000006"),
                ("bag", "backpacks", "00000008"),
            ]
        );
    }

    #[test]
    fn nothing_worn_of_a_kind_leaves_it_out() {
        let d = drawn(&[("00000009", "basetops"), ("0000000a", "dress")]);
        assert_eq!(
            outfit(&d),
            [("top", "dress", "0000000a"), ("legs", "dress", "0000000a")]
        );
        assert!(outfit(&[]).is_empty());
    }

    #[test]
    fn headings_turn_counter_clockwise_from_north() {
        assert_eq!(direction(0.0), Some("north"));
        assert_eq!(direction(359.0), Some("north"));
        assert_eq!(direction(22.4), Some("north"));
        assert_eq!(direction(22.6), Some("north-west"));
        assert_eq!(direction(90.0), Some("west"));
        assert_eq!(direction(180.0), Some("south"));
        assert_eq!(direction(270.0), Some("east"));
        assert_eq!(direction(-90.0), Some("east"));
        assert_eq!(direction(f32::NAN), None);
    }

    #[test]
    fn a_paint_colour_gets_the_nearest_plain_word() {
        for (rgb, word) in [
            ([5, 5, 8], "black"),
            ([250, 250, 250], "white"),
            ([180, 180, 185], "silver"),
            ([90, 90, 90], "grey"),
            ([200, 20, 20], "red"),
            ([90, 10, 10], "maroon"),
            ([240, 140, 20], "orange"),
            ([110, 60, 20], "brown"),
            ([230, 220, 30], "yellow"),
            ([30, 160, 40], "green"),
            ([20, 60, 200], "blue"),
            ([120, 30, 170], "purple"),
            ([240, 150, 190], "pink"),
        ] {
            assert_eq!(colour_word(rgb), word, "{rgb:?}");
        }
    }
}
