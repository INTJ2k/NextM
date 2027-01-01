//! The pure half of the Linux helper: the player's input (Windows virtual
//! keys and client pixels, as `input.rs` carries them over the pipe) made
//! GDK events for a WebKitGTK view, WebKit's snapshots made straight RGBA,
//! and where a page lies in the game's frame. Nothing here needs GTK, so it
//! is tested on every platform.

use crate::input::{InputEvent, MouseButton};
use std::collections::BTreeMap;

/// GDK's modifier bits (`GdkModifierType`).
pub const SHIFT: u32 = 1;
pub const CONTROL: u32 = 1 << 2;
pub const ALT: u32 = 1 << 3;
pub const BUTTON1: u32 = 1 << 8;
pub const BUTTON2: u32 = 1 << 9;
pub const BUTTON3: u32 = 1 << 10;

/// `GdkScrollDirection`.
pub const SCROLL_UP: i32 = 0;
pub const SCROLL_DOWN: i32 = 1;
pub const SCROLL_LEFT: i32 = 2;
pub const SCROLL_RIGHT: i32 = 3;

/// One GDK event for the view, in the view's own pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Gdk {
    Motion {
        x: f64,
        y: f64,
        state: u32,
    },
    Button {
        press: bool,
        button: u32,
        x: f64,
        y: f64,
        state: u32,
    },
    Scroll {
        direction: i32,
        x: f64,
        y: f64,
        state: u32,
    },
    Key {
        press: bool,
        keyval: u32,
        /// X11's key code (evdev's plus 8): what WebKit makes `KeyboardEvent.code` of.
        keycode: u16,
        state: u32,
        /// What the key types, if anything.
        text: Option<String>,
        modifier: bool,
    },
}

/// A Windows virtual key as GDK's key value (US layout, `shift` held or
/// not) and evdev's key code. `None` for keys the pages have no use for.
pub fn key(vk: u16, shift: bool) -> Option<(u32, u16)> {
    let pick = |plain: u8, shifted: u8| u32::from(if shift { shifted } else { plain });
    Some(match vk {
        0x08 => (0xff08, 14),        // Backspace
        0x09 => (0xff09, 15),        // Tab
        0x0D => (0xff0d, 28),        // Enter
        0x10 | 0xA0 => (0xffe1, 42), // Shift
        0xA1 => (0xffe2, 54),
        0x11 | 0xA2 => (0xffe3, 29), // Control
        0xA3 => (0xffe4, 97),
        0x12 | 0xA4 => (0xffe9, 56), // Alt
        0xA5 => (0xffea, 100),
        0x13 => (0xff13, 119), // Pause
        0x14 => (0xffe5, 58),  // Caps Lock
        0x1B => (0xff1b, 1),   // Escape
        0x20 => (0x20, 57),    // Space
        0x21 => (0xff55, 104), // Page Up
        0x22 => (0xff56, 109), // Page Down
        0x23 => (0xff57, 107), // End
        0x24 => (0xff50, 102), // Home
        0x25 => (0xff51, 105), // Left
        0x26 => (0xff52, 103), // Up
        0x27 => (0xff53, 106), // Right
        0x28 => (0xff54, 108), // Down
        0x2D => (0xff63, 110), // Insert
        0x2E => (0xffff, 111), // Delete
        0x30..=0x39 => {
            const SHIFTED: &[u8; 10] = b")!@#$%^&*(";
            const CODES: [u16; 10] = [11, 2, 3, 4, 5, 6, 7, 8, 9, 10];
            let i = usize::from(vk - 0x30);
            (pick(b'0' + i as u8, SHIFTED[i]), CODES[i])
        }
        0x41..=0x5A => {
            const CODES: [u16; 26] = [
                30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22,
                47, 17, 45, 21, 44,
            ];
            let letter = vk as u8;
            (
                pick(letter.to_ascii_lowercase(), letter),
                CODES[usize::from(vk - 0x41)],
            )
        }
        0x5B => (0xffeb, 125), // Windows key: Super
        0x5C => (0xffec, 126),
        0x60..=0x69 => {
            const CODES: [u16; 10] = [82, 79, 80, 81, 75, 76, 77, 71, 72, 73];
            (0xffb0 + u32::from(vk - 0x60), CODES[usize::from(vk - 0x60)])
        }
        0x6A => (0xffaa, 55),
        0x6B => (0xffab, 78),
        0x6D => (0xffad, 74),
        0x6E => (0xffae, 83),
        0x6F => (0xffaf, 98),
        0x70..=0x7B => {
            const CODES: [u16; 12] = [59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 87, 88];
            (0xffbe + u32::from(vk - 0x70), CODES[usize::from(vk - 0x70)])
        }
        0xBA => (pick(b';', b':'), 39),
        0xBB => (pick(b'=', b'+'), 13),
        0xBC => (pick(b',', b'<'), 51),
        0xBD => (pick(b'-', b'_'), 12),
        0xBE => (pick(b'.', b'>'), 52),
        0xBF => (pick(b'/', b'?'), 53),
        0xC0 => (pick(b'`', b'~'), 41),
        0xDB => (pick(b'[', b'{'), 26),
        0xDC => (pick(b'\\', b'|'), 43),
        0xDD => (pick(b']', b'}'), 27),
        0xDE => (pick(b'\'', b'"'), 40),
        _ => return None,
    })
}

/// The modifier bit a key is, if it is one.
fn modifier_of(vk: u16) -> u32 {
    match vk {
        0x10 | 0xA0 | 0xA1 => SHIFT,
        0x11 | 0xA2 | 0xA3 => CONTROL,
        0x12 | 0xA4 | 0xA5 => ALT,
        _ => 0,
    }
}

/// GDK's key value for a character (`gdk_unicode_to_keyval`'s rule).
pub fn unicode_keyval(c: char) -> u32 {
    let u = u32::from(c);
    if (0x20..0x7f).contains(&u) || (0xa0..=0xff).contains(&u) {
        u
    } else {
        0x0100_0000 | u
    }
}

/// The character a key value types, for keys that type one.
fn typed(keyval: u32) -> Option<char> {
    match keyval {
        0x20..=0x7e | 0xa0..=0xff => char::from_u32(keyval),
        0xffb0..=0xffb9 => char::from_u32(u32::from(b'0') + keyval - 0xffb0),
        0xffaa => Some('*'),
        0xffab => Some('+'),
        0xffad => Some('-'),
        0xffae => Some('.'),
        0xffaf => Some('/'),
        _ => None,
    }
}

fn button(b: MouseButton) -> (u32, u32) {
    match b {
        MouseButton::Left => (1, BUTTON1),
        MouseButton::Middle => (2, BUTTON2),
        MouseButton::Right => (3, BUTTON3),
        MouseButton::Back => (8, 0),
        MouseButton::Forward => (9, 0),
    }
}

/// A key pressed that types something, held back for the character the
/// mod sends after it: the character decides what is typed (the player's
/// layout), the key where (`KeyboardEvent.code`). Without one, the key types
/// what it does on a US layout.
#[derive(Clone, Debug)]
struct Waiting {
    vk: u16,
    keyval: u32,
    keycode: u16,
    state: u32,
    /// Its release came too, before the character.
    released: bool,
}

/// One view's input: what it holds down, and its keys' modifiers.
#[derive(Default)]
pub struct Translator {
    /// Keys held: their key value and code as pressed.
    keys: BTreeMap<u16, (u32, u16)>,
    buttons: u32,
    held_buttons: Vec<u32>,
    modifiers: u32,
    waiting: Option<Waiting>,
}

impl Translator {
    fn state(&self) -> u32 {
        self.modifiers | self.buttons
    }

    /// The player's events for a view whose corner lies at `at` in the
    /// game's frame, as GDK events in the view's pixels. A key that types
    /// waits for its character to the end of the events at most.
    pub fn translate(&mut self, events: &[InputEvent], at: (i32, i32)) -> Vec<Gdk> {
        let mut out = Vec::new();
        let local = |x: i32, y: i32| (f64::from(x - at.0), f64::from(y - at.1));
        for e in events {
            if !matches!(
                e,
                InputEvent::Char { .. } | InputEvent::Key { down: false, .. }
            ) {
                self.settle(&mut out);
            }
            match e {
                InputEvent::Move { x, y } => {
                    let (x, y) = local(*x, *y);
                    out.push(Gdk::Motion {
                        x,
                        y,
                        state: self.state(),
                    });
                }
                InputEvent::Button {
                    button: b,
                    down,
                    x,
                    y,
                } => {
                    let (x, y) = local(*x, *y);
                    let (number, mask) = button(*b);
                    let state = self.state();
                    if *down {
                        if self.held_buttons.contains(&number) {
                            continue;
                        }
                        self.held_buttons.push(number);
                        self.buttons |= mask;
                    } else {
                        if !self.held_buttons.contains(&number) {
                            continue;
                        }
                        self.held_buttons.retain(|n| *n != number);
                        self.buttons &= !mask;
                    }
                    out.push(Gdk::Button {
                        press: *down,
                        button: number,
                        x,
                        y,
                        state,
                    });
                }
                InputEvent::Wheel { dx, dy, x, y } => {
                    let (x, y) = local(*x, *y);
                    let notches = |d: i32| ((d.unsigned_abs() + 60) / 120).clamp(1, 10);
                    let mut push = |d: i32, positive: i32, negative: i32| {
                        if d != 0 {
                            for _ in 0..notches(d) {
                                out.push(Gdk::Scroll {
                                    direction: if d > 0 { positive } else { negative },
                                    x,
                                    y,
                                    state: self.state(),
                                });
                            }
                        }
                    };
                    push(*dy, SCROLL_UP, SCROLL_DOWN);
                    push(*dx, SCROLL_RIGHT, SCROLL_LEFT);
                }
                InputEvent::Key { vk, down, .. } => self.key(*vk, *down, &mut out),
                InputEvent::Char { text } => self.text(text, &mut out),
                // Alt and a key: a shortcut, which types nothing.
                InputEvent::SysChar { .. } => {}
                InputEvent::Reset => out.extend(self.release_all()),
            }
        }
        self.settle(&mut out);
        out
    }

    fn key(&mut self, vk: u16, down: bool, out: &mut Vec<Gdk>) {
        if !down {
            if let Some(w) = self.waiting.as_mut()
                && w.vk == vk
            {
                w.released = true;
                return;
            }
            self.settle(out);
            let Some((keyval, keycode)) = self.keys.remove(&vk) else {
                return;
            };
            let modifier = modifier_of(vk);
            let state = self.state();
            if modifier != 0 && !self.keys.keys().any(|k| modifier_of(*k) == modifier) {
                self.modifiers &= !modifier;
            }
            out.push(Gdk::Key {
                press: false,
                keyval,
                keycode: keycode + 8,
                state,
                text: None,
                modifier: modifier != 0,
            });
            return;
        }
        let Some((keyval, keycode)) = key(vk, self.modifiers & SHIFT != 0) else {
            return;
        };
        let state = self.state();
        let shortcut = self.modifiers & (CONTROL | ALT) != 0;
        if typed(keyval).is_some() && !shortcut {
            self.waiting = Some(Waiting {
                vk,
                keyval,
                keycode,
                state,
                released: false,
            });
            return;
        }
        let modifier = modifier_of(vk);
        self.modifiers |= modifier;
        self.keys.insert(vk, (keyval, keycode));
        out.push(Gdk::Key {
            press: true,
            keyval,
            keycode: keycode + 8,
            state,
            text: None,
            modifier: modifier != 0,
        });
    }

    /// Characters: the one a waiting key typed, or ones typed with no key
    /// (an input method), each pressed and released at once.
    fn text(&mut self, text: &str, out: &mut Vec<Gdk>) {
        let mut chars = text.chars().filter(|c| !c.is_control());
        if let Some(w) = self.waiting.take() {
            match chars.next() {
                Some(c) => self.press_waiting(&w, Some(c), out),
                None => {
                    self.waiting = Some(w);
                    return;
                }
            }
        }
        for c in chars {
            let keyval = unicode_keyval(c);
            for press in [true, false] {
                out.push(Gdk::Key {
                    press,
                    keyval,
                    keycode: 0,
                    state: self.state(),
                    text: press.then(|| c.to_string()),
                    modifier: false,
                });
            }
        }
    }

    fn press_waiting(&mut self, w: &Waiting, c: Option<char>, out: &mut Vec<Gdk>) {
        let keyval = c.map_or(w.keyval, unicode_keyval);
        let text = c.or_else(|| typed(w.keyval)).map(String::from);
        out.push(Gdk::Key {
            press: true,
            keyval,
            keycode: w.keycode + 8,
            state: w.state,
            text,
            modifier: false,
        });
        if w.released {
            out.push(Gdk::Key {
                press: false,
                keyval,
                keycode: w.keycode + 8,
                state: self.state(),
                text: None,
                modifier: false,
            });
        } else {
            self.keys.insert(w.vk, (keyval, w.keycode));
        }
    }

    /// A key still waiting for its character types what it does on a US layout.
    fn settle(&mut self, out: &mut Vec<Gdk>) {
        if let Some(w) = self.waiting.take() {
            self.press_waiting(&w, None, out);
        }
    }

    /// Lets go of every key and button held (the page lost the input, or
    /// what came before was lost).
    pub fn release_all(&mut self) -> Vec<Gdk> {
        let mut out = Vec::new();
        self.waiting = None;
        for (_, (keyval, keycode)) in std::mem::take(&mut self.keys) {
            out.push(Gdk::Key {
                press: false,
                keyval,
                keycode: keycode + 8,
                state: 0,
                text: None,
                modifier: false,
            });
        }
        for number in std::mem::take(&mut self.held_buttons) {
            out.push(Gdk::Button {
                press: false,
                button: number,
                x: -1.0,
                y: -1.0,
                state: 0,
            });
        }
        self.buttons = 0;
        self.modifiers = 0;
        out
    }

    /// Whether anything is held down.
    #[cfg(test)]
    pub fn holds(&self) -> bool {
        !self.keys.is_empty() || !self.held_buttons.is_empty()
    }
}

/// Cairo's `ARGB32` snapshot (premultiplied, native-endian words: B, G, R,
/// A bytes here) as straight RGBA rows without padding.
pub fn straight_rgba(src: &[u8], width: usize, height: usize, stride: usize) -> Option<Vec<u8>> {
    if stride < width * 4 || src.len() < stride * height.saturating_sub(1) + width * 4 {
        return None;
    }
    let mut out = Vec::with_capacity(width * height * 4);
    for row in 0..height {
        let line = &src[row * stride..row * stride + width * 4];
        for p in line.as_chunks::<4>().0 {
            let (b, g, r, a) = (p[0], p[1], p[2], p[3]);
            if a == 0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let un =
                |c: u8| ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8;
            out.extend_from_slice(&[un(r), un(g), un(b), a]);
        }
    }
    Some(out)
}

/// Where a page lies in a frame of `frame` pixels and how large it is: the
/// whole frame, or the part its rect op gave (fractions of the frame).
pub fn place(rect: Option<[f64; 4]>, frame: (u32, u32)) -> ((i32, i32), (i32, i32)) {
    let (w, h) = (f64::from(frame.0.max(1)), f64::from(frame.1.max(1)));
    match rect {
        None => ((0, 0), (w as i32, h as i32)),
        Some([left, top, width, height]) => {
            let x = (left * w).round() as i32;
            let y = (top * h).round() as i32;
            let pw = ((width * w).round() as i32).clamp(1, w as i32 - x.min(w as i32 - 1));
            let ph = ((height * h).round() as i32).clamp(1, h as i32 - y.min(h as i32 - 1));
            ((x, y), (pw, ph))
        }
    }
}

/// FasterMP's own menu pages follow the game's size: laid out for 1080
/// rows, zoomed to the frame's (never below their own size).
pub fn menu_zoom(name: &str, frame_height: u32) -> f64 {
    let menu = matches!(
        name,
        "sixm-system-browser" | "sixm-system-console" | "peds" | "chat" | "roster"
    );
    if menu && frame_height > 1080 {
        f64::from(frame_height) / 1080.0
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_event(vk: u16, down: bool) -> InputEvent {
        InputEvent::Key {
            vk,
            scan: 0,
            extended: false,
            down,
            repeat: false,
            sys: false,
        }
    }
    fn ch(s: &str) -> InputEvent {
        InputEvent::Char { text: s.into() }
    }
    fn presses(out: &[Gdk]) -> Vec<(bool, u32, Option<String>)> {
        out.iter()
            .filter_map(|g| match g {
                Gdk::Key {
                    press,
                    keyval,
                    text,
                    ..
                } => Some((*press, *keyval, text.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_letter_and_its_character_are_one_key_typing_once() {
        let mut t = Translator::default();
        // As the mod sends them: the key, its release, then the character typed.
        let out = t.translate(
            &[key_event(0x41, true), key_event(0x41, false), ch("a")],
            (0, 0),
        );
        assert_eq!(
            presses(&out),
            vec![
                (true, 'a' as u32, Some("a".into())),
                (false, 'a' as u32, None)
            ]
        );
        assert!(
            matches!(out[0], Gdk::Key { keycode: 38, .. }),
            "KeyA's X11 code"
        );
        assert!(!t.holds());
    }

    #[test]
    fn the_character_decides_what_is_typed_on_another_layout() {
        let mut t = Translator::default();
        // An AZERTY player's A key (Windows' Q) types "a".
        let out = t.translate(&[key_event(0x51, true), ch("a")], (0, 0));
        assert_eq!(presses(&out), vec![(true, 'a' as u32, Some("a".into()))]);
        let out = t.translate(&[key_event(0x51, false)], (0, 0));
        assert_eq!(
            presses(&out),
            vec![(false, 'a' as u32, None)],
            "released as pressed"
        );
        let out = t.translate(&[key_event(0x45, true), ch("é")], (0, 0));
        assert_eq!(presses(&out), vec![(true, 0xe9, Some("é".into()))]);
    }

    #[test]
    fn a_key_without_its_character_types_the_us_one() {
        let mut t = Translator::default();
        let out = t.translate(&[key_event(0x10, true), key_event(0x31, true)], (0, 0));
        assert_eq!(
            presses(&out),
            vec![(true, 0xffe1, None), (true, '!' as u32, Some("!".into()))]
        );
        assert!(matches!(out[1], Gdk::Key { state: SHIFT, .. }));
    }

    #[test]
    fn named_keys_and_shortcuts_type_nothing() {
        let mut t = Translator::default();
        let out = t.translate(
            &[
                key_event(0x0D, true),
                key_event(0x0D, false),
                key_event(0x11, true),
                key_event(0x41, true),
                ch("\u{1}"),
            ],
            (0, 0),
        );
        assert_eq!(
            presses(&out),
            vec![
                (true, 0xff0d, None),
                (false, 0xff0d, None),
                (true, 0xffe3, None),
                (true, 'a' as u32, None)
            ]
        );
        assert!(
            matches!(out[3], Gdk::Key { state: CONTROL, .. }),
            "Ctrl+A selects"
        );
    }

    #[test]
    fn text_with_no_key_is_typed_as_it_comes() {
        let mut t = Translator::default();
        let out = t.translate(&[ch("日本")], (0, 0));
        assert_eq!(
            presses(&out),
            vec![
                (true, 0x0100_0000 | 0x65e5, Some("日".into())),
                (false, 0x0100_0000 | 0x65e5, None),
                (true, 0x0100_0000 | 0x672c, Some("本".into())),
                (false, 0x0100_0000 | 0x672c, None),
            ]
        );
    }

    #[test]
    fn the_mouse_lands_in_the_views_pixels_and_buttons_pair_up() {
        let mut t = Translator::default();
        let down = InputEvent::Button {
            button: MouseButton::Left,
            down: true,
            x: 110,
            y: 220,
        };
        let out = t.translate(
            &[InputEvent::Move { x: 110, y: 220 }, down.clone(), down],
            (100, 200),
        );
        assert_eq!(
            out,
            vec![
                Gdk::Motion {
                    x: 10.0,
                    y: 20.0,
                    state: 0
                },
                Gdk::Button {
                    press: true,
                    button: 1,
                    x: 10.0,
                    y: 20.0,
                    state: 0
                },
            ],
            "a second press of a held button is dropped"
        );
        let up = InputEvent::Button {
            button: MouseButton::Left,
            down: false,
            x: 110,
            y: 220,
        };
        let out = t.translate(&[up.clone(), up], (100, 200));
        assert_eq!(
            out,
            vec![Gdk::Button {
                press: false,
                button: 1,
                x: 10.0,
                y: 20.0,
                state: BUTTON1
            }]
        );
    }

    #[test]
    fn the_wheel_turns_by_notches() {
        let mut t = Translator::default();
        let out = t.translate(
            &[InputEvent::Wheel {
                dx: 0,
                dy: -240,
                x: 5,
                y: 5,
            }],
            (0, 0),
        );
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|g| matches!(
            g,
            Gdk::Scroll {
                direction: SCROLL_DOWN,
                ..
            }
        )));
        let out = t.translate(
            &[InputEvent::Wheel {
                dx: 30,
                dy: 120,
                x: 5,
                y: 5,
            }],
            (0, 0),
        );
        assert!(matches!(
            out[0],
            Gdk::Scroll {
                direction: SCROLL_UP,
                ..
            }
        ));
        assert!(matches!(
            out[1],
            Gdk::Scroll {
                direction: SCROLL_RIGHT,
                ..
            }
        ));
    }

    #[test]
    fn a_reset_lets_go_of_everything_held() {
        let mut t = Translator::default();
        t.translate(
            &[
                key_event(0x26, true),
                InputEvent::Button {
                    button: MouseButton::Right,
                    down: true,
                    x: 1,
                    y: 1,
                },
            ],
            (0, 0),
        );
        assert!(t.holds());
        let out = t.translate(&[InputEvent::Reset], (0, 0));
        assert_eq!(out.len(), 2);
        assert!(!t.holds());
        assert!(t.release_all().is_empty());
    }

    #[test]
    fn every_key_has_a_distinct_code() {
        let mut seen = std::collections::BTreeMap::new();
        for vk in 0..=255u16 {
            if let Some((_, code)) = key(vk, false) {
                // The generic and left-hand modifiers share theirs.
                let generic = matches!(vk, 0x10..=0x12);
                if let Some(other) = seen.insert(code, vk) {
                    assert!(
                        generic || matches!(other, 0x10..=0x12),
                        "{vk:#x} and {other:#x}"
                    );
                }
            }
        }
    }

    #[test]
    fn snapshots_become_straight_rgba() {
        // Two pixels, a padded row: half-covered red, and clear.
        let src = [0, 0, 128, 128, 9, 9, 9, 0, 0xEE, 0xEE];
        let out = straight_rgba(&src, 2, 1, 10).unwrap();
        assert_eq!(out, vec![255, 0, 0, 128, 0, 0, 0, 0]);
        assert!(straight_rgba(&src, 3, 1, 10).is_none(), "too short");
    }

    #[test]
    fn pages_are_placed_in_the_frame() {
        assert_eq!(place(None, (1920, 1080)), ((0, 0), (1920, 1080)));
        assert_eq!(
            place(Some([0.5, 0.25, 0.5, 0.5]), (1920, 1080)),
            ((960, 270), (960, 540))
        );
        let ((x, y), (w, h)) = place(Some([1.0, 1.0, 1.0, 1.0]), (100, 100));
        assert!(x + w <= 101 && y + h <= 101 && w >= 1 && h >= 1);
        assert_eq!(menu_zoom("chat", 2160), 2.0);
        assert_eq!(menu_zoom("chat", 1080), 1.0);
        assert_eq!(menu_zoom("phone", 2160), 1.0);
    }
}
