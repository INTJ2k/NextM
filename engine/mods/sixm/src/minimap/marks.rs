//! What lies on a resource's minimap: the marks, blips and numbers scripts put on the game's map,
//! the other players, the waypoint. Collected from what FasterMP already holds of them; the
//! game's own blips stay on the game's map, which shows again when this one goes.

use super::view::P;
use crate::race::{Kind, Mark};

/// A picture in the atlas (paint.rs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Shape {
    Disc,
    /// The race's finish.
    Check,
    /// The waypoint.
    Target,
    /// A resource's own icon (`map.icon`), by its place in the atlas; on a pin of the blip's
    /// colour, or alone in that colour.
    Icon {
        place: u8,
        pin: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Blip {
    /// World metres.
    pub at: P,
    pub shape: Shape,
    pub rgb: [u8; 3],
    /// Across, before the HUD's enlargement.
    pub size: f32,
    /// Out of sight it stays on the corner map's edge, in its direction.
    pub held: bool,
}

/// A colour as scripts name it. The game's own shades are its style data; these are close.
pub(super) fn rgb(name: &str) -> [u8; 3] {
    match name {
        "black" => [40, 40, 44],
        "blue" => [72, 148, 255],
        "green" => [98, 205, 104],
        "grey" => [158, 164, 172],
        "pink" => [255, 128, 196],
        "purple" => [172, 112, 255],
        "red" => [240, 74, 68],
        "teal" => [56, 204, 196],
        "yellow" => [255, 208, 64],
        _ => [245, 247, 250],
    }
}

const YELLOW: [u8; 3] = [255, 208, 64];
pub(super) const WAYPOINT: [u8; 3] = [186, 104, 255];
/// Other players, as the game's own blue dots for them.
const PLAYER: [u8; 3] = [72, 148, 255];
/// A FiveM blip: the teal its kind has on the game's map.
const SCRIPT: [u8; 3] = [56, 204, 196];

/// A script's mark. `icons`: the custom icons in the atlas, by their handles' numbers. A sprite of
/// the game's own is the game's picture and can't be drawn here: a plain dot stands for it.
pub(super) fn mark(mark: &Mark, icons: &[u64]) -> Blip {
    let at = [mark.pos[0], mark.pos[1]];
    let of = |shape, rgb, size, held| Blip {
        at,
        shape,
        rgb,
        size,
        held,
    };
    match mark.kind {
        Kind::Next => return of(Shape::Disc, YELLOW, 16.0, true),
        Kind::After => return of(Shape::Disc, YELLOW, 10.0, false),
        Kind::Finish => return of(Shape::Check, [255; 3], 18.0, true),
        _ => {}
    }
    let (name, pin) = mark.look();
    let place = mark
        .custom_icon
        .and_then(|token| icons.iter().position(|t| *t == token));
    match place {
        Some(place) => of(
            Shape::Icon {
                place: place as u8,
                pin,
            },
            rgb(name),
            if pin { 22.0 } else { 18.0 },
            false,
        ),
        None => of(Shape::Disc, rgb(name), 12.0, false),
    }
}

pub(super) fn player(at: P) -> Blip {
    Blip {
        at,
        shape: Shape::Disc,
        rgb: PLAYER,
        size: 12.0,
        held: true,
    }
}

pub(super) fn script(at: P) -> Blip {
    Blip {
        at,
        shape: Shape::Disc,
        rgb: SCRIPT,
        size: 12.0,
        held: true,
    }
}

pub(super) fn waypoint(at: P) -> Blip {
    Blip {
        at,
        shape: Shape::Target,
        rgb: WAYPOINT,
        size: 20.0,
        held: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks(lua: &str) -> Vec<Mark> {
        crate::race::parse(&mlua::Lua::new().load(lua).eval().unwrap()).unwrap()
    }

    #[test]
    fn a_scripts_marks_keep_their_kind_and_colour() {
        let got = marks(
            r#"{{x=1,y=2,z=3,kind="next"},{x=1,y=2,z=3,kind="finish"},{x=4,y=5,z=6,kind="place"},
                {x=4,y=5,z=6,kind="place",icon="map-icon:7",colour="red"},
                {x=4,y=5,z=6,kind="place",icon="map-icon:9",icon_colour="grey"},
                {x=4,y=5,z=6,kind="place",icon="0x12345678",colour="green"}}"#,
        );
        let b: Vec<Blip> = got.iter().map(|m| mark(m, &[3, 7, 9])).collect();
        assert_eq!(
            (b[0].at, b[0].held, b[1].shape),
            ([1.0, 2.0], true, Shape::Check)
        );
        assert_eq!(
            (b[2].shape, b[2].rgb, b[2].held),
            (Shape::Disc, rgb("white"), false)
        );
        assert_eq!(
            (b[3].shape, b[3].rgb),
            (
                Shape::Icon {
                    place: 1,
                    pin: true
                },
                rgb("red")
            )
        );
        assert_eq!(
            (b[4].shape, b[4].rgb),
            (
                Shape::Icon {
                    place: 2,
                    pin: false
                },
                rgb("grey")
            )
        );
        assert_eq!(
            (b[5].shape, b[5].rgb),
            (Shape::Disc, rgb("green")),
            "a sprite of the game's own"
        );
        // An icon not made yet, or gone: the dot too.
        assert_eq!(mark(&got[3], &[]).shape, Shape::Disc);
    }

    /// Every name a script may give has a colour of its own here.
    #[test]
    fn every_colour_scripts_can_name_is_told_apart() {
        let names = [
            "white", "black", "blue", "green", "grey", "pink", "purple", "red", "teal", "yellow",
        ];
        for (i, a) in names.iter().enumerate() {
            assert!(names[i + 1..].iter().all(|b| rgb(a) != rgb(b)), "{a}");
        }
        for (field, names) in [
            ("colour", [&names[..4], &names[5..]].concat()),
            ("icon_colour", [&names[..1], &names[2..]].concat()),
        ] {
            for name in names {
                let m = marks(&format!(
                    r#"{{{{x=1,y=2,z=3,kind="place",icon="map-icon:1",{field}="{name}"}}}}"#
                ));
                assert_eq!(m[0].look(), (name, field == "colour"));
            }
        }
    }
}
