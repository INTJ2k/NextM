//! sixm as a PengVIn mod: how it runs on Linux.
//!
//! PengVIn runs the title on Linux and loads native mods from its mods
//! folder. It calls [`pengvin_mod_entry`] with its host table (native mod
//! ABI 1.4), which is turned here into the larp mod API (version 4) the rest
//! of sixm is written against: sixm's own `larp_mod_main` then starts as it
//! does under larp on Windows. What each call of the larp API becomes is in
//! `PORT-REPORT.md`.
//!
//! - Ticks run on the title's script thread, where PengVIn lets natives run.
//! - Keys and the first pad come from PengVIn's input callbacks; while sixm
//!   captures input (a menu) they are kept from the title.
//! - sixm's egui interface is painted through PengVIn's HUD ([`overlay`]).
//! - The title's base and PengVIn's memory services go to [`crate::platform`],
//!   which stands in for the Win32 calls sixm makes about the title's process.
//! - Its network goes through `fastermp-link`, a program beside it that
//!   PengVIn starts outside the title's network ([`start_link`]).
//!
//! `SIXM_PENGVIN=0` refuses the load. Commands (`mod sixm …` or `sixm …`)
//! are lines of `sixm-control.txt` in the mod's data folder; the answers go
//! to `sixm-control.log` beside it.

mod create;
mod overlay;

use larp_mod_api::{Api, CommandFn, RawPad, RawRow, ScriptStartFn, TickFn, pad};
use pengvin_mod::{Host, HostApi, LogLevel, ModCallbacks, input::Pad, overlay::Overlay};
use std::{
    ffi::{CStr, CString, c_char, c_void},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Mutex, MutexGuard, OnceLock,
        atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, AtomicU64, Ordering::*},
    },
    time::{Duration, Instant},
};

/// PE timestamp required by the offsets below.
const BUILD: u32 = 0x6AF7_83D4;

const META: &[u8] = br#"{"name":"NextM","author":"NextM contributors","version":"196","description":"Multiplayer for the title: the NextM client for protocol 11."}"#;
/// What PengVIn's Mods page shows before the library is loaded.
#[used]
#[unsafe(link_section = ".pengvin.mod")]
static DESCRIPTION: [u8; META.len()] = {
    let mut bytes = [0; META.len()];
    let mut i = 0;
    while i < META.len() {
        bytes[i] = META[i];
        i += 1;
    }
    bytes
};

/// PengVIn pins its host table until after `shutdown`, and its functions
/// are thread-safe.
static HOST: OnceLock<Host> = OnceLock::new();

fn host() -> Option<&'static HostApi> {
    HOST.get().map(Host::raw)
}

/// The first `max` bytes of `s` at a character boundary: PengVIn drops a log
/// line over 8192 bytes whole.
fn cut(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

pub(crate) fn log(line: &str) {
    if let Some(h) = HOST.get() {
        h.log(LogLevel::Info, cut(&line.replace(['\n', '\r'], " "), 8000))
    }
}

/// Answers to the command being run from the control file.
static REPLIES: Mutex<Vec<String>> = Mutex::new(Vec::new());

static DIR: OnceLock<CString> = OnceLock::new();
static START: OnceLock<Instant> = OnceLock::new();
static FRAME: AtomicU64 = AtomicU64::new(0);
static CAPTURE: AtomicBool = AtomicBool::new(false);
static TEXT: AtomicBool = AtomicBool::new(false);
/// PengVIn has typed text for mods: the keys are no longer turned into text here.
static TYPED_BY_HOST: AtomicBool = AtomicBool::new(false);
/// Pad buttons held now, and those pressed while the menu had the input.
static PAD_HELD: AtomicU32 = AtomicU32::new(0);
static PAD_KEPT: AtomicU32 = AtomicU32::new(0);
/// Buttons the resources keep from the title (`input.hide_pad`), and the
/// shortcut buttons the last poll kept (`keys::kept_from_game`): PengVIn's pad
/// filter takes them where Windows has the title hook and the pad hooks.
static PAD_HIDDEN: AtomicU32 = AtomicU32::new(0);
static PAD_SHORTCUT: AtomicU32 = AtomicU32::new(0);
/// What a menu takes from the title: A, B and the D-pad.
const PAD_MENU: u32 = pad::A | pad::B | pad::UP | pad::DOWN | pad::LEFT | pad::RIGHT;
/// Mouse buttons held (bit 0 left, 1 right, 2 middle), and wheel notches
/// not yet read by the interface and by the ticks.
static MOUSE: AtomicU8 = AtomicU8::new(0);
static WHEEL: AtomicI32 = AtomicI32::new(0);
static TICK_WHEEL: AtomicI32 = AtomicI32::new(0);
/// Where sixm's pointer is in the window while it has the mouse: PengVIn
/// keeps the system's pointer locked, so the motion moves this one.
static AIM: Mutex<Option<(f32, f32)>> = Mutex::new(None);

type Callback = (TickFn, usize);
static TICKS: Mutex<Vec<Callback>> = Mutex::new(Vec::new());
static UNLOAD: Mutex<Vec<Callback>> = Mutex::new(Vec::new());
static COMMANDS: Mutex<Vec<(String, CommandFn, usize)>> = Mutex::new(Vec::new());
static FILTERS: Mutex<Vec<(ScriptStartFn, usize)>> = Mutex::new(Vec::new());

fn lock<T>(m: &'static Mutex<T>) -> MutexGuard<'static, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Where a panic was caught and logged: each place once, as it may come back every frame.
static PANICKED: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// Runs `f` for a call across the C ABI (PengVIn's callbacks, and the larp
/// API sixm calls): a panic unwinding into the caller would abort the title.
/// It is caught here instead, logged the first time at `site`, and `None` given back.
fn guarded<T>(site: &'static str, f: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|panic| {
        let first = {
            let mut sites = lock(&PANICKED);
            !sites.contains(&site) && { sites.push(site); true }
        };
        if first {
            let why = panic.downcast_ref::<&str>().copied().or_else(|| panic.downcast_ref::<String>().map(String::as_str));
            log(&format!("sixm: {site} panicked: {}", why.unwrap_or("no message")));
        }
    }).ok()
}

struct Input {
    held: [bool; 256],
    edge: [bool; 256],
    /// Pressed while the menu had the input: the title gets it only after its release.
    kept: [bool; 256],
    text: Vec<u32>,
    pad: RawPad,
    buttons: u32,
}

static INPUT: Mutex<Input> = Mutex::new(Input {
    held: [false; 256],
    edge: [false; 256],
    kept: [false; 256],
    text: Vec::new(),
    pad: RawPad {
        connected: 0,
        buttons: 0,
        left_trigger: 0.,
        right_trigger: 0.,
        left_x: 0.,
        left_y: 0.,
        right_x: 0.,
        right_y: 0.,
    },
    buttons: 0,
});

fn input() -> MutexGuard<'static, Input> {
    lock(&INPUT)
}

/// The character a key types on a US layout, for when PengVIn has no typed text.
fn character(k: u32, shift: bool) -> Option<char> {
    match k {
        65..=90 => Some((k as u8 + if shift { 0 } else { 32 }) as char),
        48..=57 => Some(if shift { b")!@#$%^&*("[(k - 48) as usize] as char } else { k as u8 as char }),
        96..=105 => Some((k as u8 - 96 + b'0') as char),
        32 => Some(' '),
        190 | 110 => Some(if shift { '>' } else { '.' }),
        188 => Some(if shift { '<' } else { ',' }),
        189 | 109 => Some(if shift { '_' } else { '-' }),
        186 => Some(if shift { ':' } else { ';' }),
        191 | 111 => Some(if shift { '?' } else { '/' }),
        187 => Some(if shift { '+' } else { '=' }),
        222 => Some(if shift { '"' } else { '\'' }),
        8 | 9 | 13 | 27 => char::from_u32(k),
        _ => None,
    }
}

/// One poll of the held keys: their presses, and text if wanted.
fn press(a: &mut Input, down: &[u8], text: bool, capture: bool) {
    let mut now = [false; 256];
    for &k in down {
        now[k as usize] = true;
    }
    let shift = now[16] || now[160] || now[161];
    for k in 0..256 {
        a.kept[k] &= now[k];
        if now[k] && !a.held[k] {
            a.edge[k] = true;
            a.kept[k] |= capture;
            if text
                && a.text.len() < 128
                && let Some(ch) = character(k as u32, shift)
            {
                a.text.push(ch as u32)
            }
        }
    }
    a.held = now;
}

fn keys(down: &[u8]) {
    // Asked under the lock: [`host_types`] sets it under the same one.
    let mut a = input();
    let text = TEXT.load(Relaxed) && !TYPED_BY_HOST.load(Relaxed);
    press(&mut a, down, text, CAPTURE.load(Relaxed))
}

/// PengVIn has typed text: the keys are no longer turned into text, and
/// what they made before is dropped, as PengVIn hands that over too.
fn host_types(by_host: &AtomicBool, a: &mut Input) {
    if !by_host.swap(true, Relaxed) {
        a.text.clear()
    }
}

/// Keys held now, as PengVIn's edges tell them.
static HELD: Mutex<[bool; 256]> = Mutex::new([false; 256]);

/// PengVIn's virtual keys for pad buttons: the pad's own callback has those.
fn pad_key(vk: u8) -> bool {
    (0xC3..=0xD2).contains(&vk)
}

/// The keys held after `vk` went `down`.
fn held_after(held: &mut [bool; 256], vk: u8, down: bool) -> Vec<u8> {
    held[vk as usize] = down;
    (0..=255u8).filter(|&k| held[k as usize]).collect()
}

/// A key's edge: the held keys polled as larp polls them, and whether the
/// title is kept from it.
unsafe extern "C" fn on_key(_: usize, vk: u8, down: bool, repeats: u16, _modifiers: u8) -> bool {
    if pad_key(vk) {
        return false;
    }
    guarded("on_key", || {
        let pressed = down;
        let down = held_after(&mut lock(&HELD), vk, down);
        keys(&down);
        nui_key(vk, pressed, repeats > 0, &down);
        captures(vk)
    })
    .unwrap_or(false)
}

/// A key for the browser page that takes the input (`nui_input`), and the
/// character it types on a US layout while PengVIn types none itself.
fn nui_key(vk: u8, down: bool, repeat: bool, held: &[u8]) {
    use crate::nui_input::InputEvent;
    if !crate::nui_input::armed() {
        return;
    }
    let any = |keys: &[u8]| held.iter().any(|k| keys.contains(k));
    let (shift, ctrl, alt) = (any(&[16, 160, 161]), any(&[17, 162, 163]), any(&[18, 164, 165]));
    crate::nui_input::push(InputEvent::Key {
        vk: u16::from(vk),
        scan: 0,
        extended: false,
        down,
        repeat: down && repeat,
        sys: alt,
    });
    if down
        && !ctrl
        && !alt
        && !TYPED_BY_HOST.load(Relaxed)
        && let Some(c) = character(u32::from(vk), shift).filter(|c| !c.is_control())
    {
        crate::nui_input::push(InputEvent::Char { text: c.to_string() });
    }
}

/// The mouse for the browser page that takes the input: its buttons'
/// changes and the wheel, where the pointer is.
fn nui_mouse(before: u8, buttons: u8, notches: i32) {
    use crate::nui_input::{InputEvent, MouseButton};
    if !crate::nui_input::armed() {
        return;
    }
    let Some((x, y)) = pointer(crate::nui_input::frame()).map(|(x, y)| (x as i32, y as i32)) else {
        return;
    };
    for (bit, button) in [(1, MouseButton::Left), (2, MouseButton::Right), (4, MouseButton::Middle)] {
        if (before ^ buttons) & bit != 0 {
            crate::nui_input::push(InputEvent::Button { button, down: buttons & bit != 0, x, y });
        }
    }
    if notches != 0 {
        crate::nui_input::push(InputEvent::Wheel { dx: 0, dy: notches.saturating_mul(120), x, y });
    }
}

/// Text PengVIn typed for the browser page that has the keyboard (`on`),
/// asked of PengVIn only meanwhile. The first it ever types was already
/// sent as the keys' US-layout characters ([`nui_key`]), and is dropped.
pub(crate) fn nui_text(on: bool) -> String {
    static ASKED: AtomicBool = AtomicBool::new(false);
    let Some(h) = HOST.get() else { return String::new() };
    if ASKED.swap(on, Relaxed) != on {
        h.input_ext().set_want_text(on || TEXT.load(Relaxed));
    }
    if !on {
        return String::new();
    }
    let mut typed = String::new();
    h.input_ext().drain_typed(&mut typed);
    if !typed.is_empty() && !TYPED_BY_HOST.load(Relaxed) {
        host_types(&TYPED_BY_HOST, &mut input());
        return String::new();
    }
    typed
}

/// The browser helper beside libsixm.so (`sixm-nui-host`), if it was packed.
pub(crate) fn nui_helper() -> Option<std::path::PathBuf> {
    let path = std::path::Path::new(HOST.get()?.mod_dir()).join("sixm-nui-host");
    path.is_file().then_some(path)
}

/// Starts a program of ours through PengVIn (one the title started itself
/// would hang on the card's file), with `input` as its input and no network.
pub(crate) fn start_program(argv: &[&str], input: std::os::fd::BorrowedFd<'_>) -> Result<pengvin_mod::programs::Started, String> {
    let host = HOST.get().ok_or("PengVIn's host is not there")?;
    host.programs()
        .start(argv, Some(input), 0, false)
        .map_err(|e| format!("PengVIn could not start {}: {e}", argv.first().copied().unwrap_or("?")))
}

/// Asked per key, before the title reads it. A key that closed the menu
/// (Esc, Enter) stays with sixm until released, so the title never sees it.
fn captures(vk: u8) -> bool {
    CAPTURE.load(Relaxed) || input().kept[vk as usize]
}

/// The buttons to take from the title this poll, and those to keep until released.
fn pad_taken(buttons: u32, held: u32, kept: u32, capture: bool) -> (u32, u32) {
    let kept = (kept | if capture { buttons & !held } else { 0 }) & buttons;
    (kept | if capture { PAD_MENU & buttons } else { 0 }, kept)
}

fn pad_filter(buttons: u32) -> u32 {
    let held = PAD_HELD.swap(buttons, Relaxed);
    let (taken, kept) = pad_taken(buttons, held, PAD_KEPT.load(Relaxed), CAPTURE.load(Relaxed));
    PAD_KEPT.store(kept, Relaxed);
    let shortcut = crate::keys::kept_from_game(crate::keys::PadId::Runner(0), buttons, !0);
    PAD_SHORTCUT.store(shortcut, Relaxed);
    taken | shortcut | buttons & PAD_HIDDEN.load(Relaxed)
}

/// `input.hide_pad` on Linux: PengVIn's pad filter ([`on_gamepad`]) takes
/// these buttons from the title from the next poll on.
pub(crate) fn hide_pad(buttons: u32) {
    PAD_HIDDEN.store(buttons, Relaxed);
}

/// The shortcut buttons (a FasterMP chord such as RB + D-pad Up) the pad
/// filter keeps from the title now.
pub(crate) fn shortcut_buttons() -> u32 {
    PAD_SHORTCUT.load(Relaxed)
}

fn turned(notches: i32) {
    WHEEL.fetch_add(notches, Relaxed);
    TICK_WHEEL.fetch_add(notches, Relaxed);
}

/// The system's pointer if PengVIn knows where it is, and the window's size,
/// in output pixels.
fn pointer_abs() -> Option<(Option<(f32, f32)>, (f32, f32))> {
    let h = host()?;
    let (mut x, mut y, mut w, mut ht) = (0f32, 0f32, 0u32, 0u32);
    // SAFETY: two out values each.
    let known = unsafe {
        (h.memory_ext.output_size)(h.memory_ext.ctx, &mut w, &mut ht);
        (h.input.pointer_pos)(&mut x, &mut y)
    };
    (w >= 1 && ht >= 1).then_some((known.then_some((x, y)), (w as f32, ht as f32)))
}

/// Whether the system's pointer is the one to use: shown over the title
/// while sixm holds the input, and known to PengVIn. sixm then draws none
/// of its own.
pub(crate) fn system_pointer() -> bool {
    CAPTURE.load(Relaxed) && pointer_abs().is_some_and(|(at, _)| at.is_some())
}

/// sixm's pointer after a motion of `by`, from where it was (or the middle
/// of the window), kept inside the window.
fn aimed(was: Option<(f32, f32)>, by: (i32, i32), window: (f32, f32)) -> (f32, f32) {
    let (x, y) = was.unwrap_or((window.0 / 2.0, window.1 / 2.0));
    ((x + by.0 as f32).clamp(0.0, window.0 - 1.0), (y + by.1 as f32).clamp(0.0, window.1 - 1.0))
}

/// The mouse is sixm's while it captures input (a menu is open); the wheel
/// is counted by this one then, and by [`wheel`] otherwise.
fn mouse(buttons: u8, dx: i32, dy: i32, wheel: i32) -> bool {
    MOUSE.store(buttons, Relaxed);
    let capture = CAPTURE.load(Relaxed);
    let mut aim = lock(&AIM);
    match (capture, pointer_abs()) {
        // PengVIn shows the system's pointer and says where it is.
        (true, Some((Some(_), _))) => *aim = None,
        // It does not: sixm's own, moved by the mouse's motion.
        (true, Some((None, window))) => *aim = Some(aimed(*aim, (dx, dy), window)),
        (true, None) => {}
        (false, _) => *aim = None,
    }
    if capture {
        turned(wheel);
    }
    capture
}

fn wheel(notches: i32) -> bool {
    turned(notches);
    CAPTURE.load(Relaxed)
}

unsafe extern "C" fn on_mouse(_: usize, buttons: u8, dx: i32, dy: i32, notches: i32) -> bool {
    guarded("on_mouse", || {
        let before = MOUSE.load(Relaxed);
        let taken = mouse(buttons, dx, dy, notches);
        nui_mouse(before, buttons, notches);
        if notches != 0 && !taken {
            return wheel(notches);
        }
        taken
    })
    .unwrap_or(false)
}

/// The first pad, connected: the buttons a menu takes from the title.
unsafe extern "C" fn on_gamepad(_: usize, slot: u32, connected: bool, pad: *mut Pad) -> u32 {
    if slot != 0 || !connected || pad.is_null() {
        return 0;
    }
    // SAFETY: PengVIn's pad, for this call.
    let buttons = unsafe { (*pad).buttons };
    guarded("on_gamepad", || pad_filter(buttons)).unwrap_or(0)
}

/// The pointer in a frame of `size` pixels, if PengVIn knows where it is.
pub(crate) fn pointer(size: (u32, u32)) -> Option<(f32, f32)> {
    let (at, (w, h)) = pointer_abs()?;
    let (x, y) = at.or(*lock(&AIM))?;
    Some((x * size.0 as f32 / w, y * size.1 as f32 / h))
}

/// Whether a key is held now, by its Windows virtual key.
pub(crate) fn key_held(vk: u32) -> bool {
    input().held.get(vk as usize).copied().unwrap_or(false)
}

/// Whether the title's window has the focus.
pub(crate) fn in_view() -> bool {
    host().is_some_and(|h| (h.input.window_focused)())
}

/// Whether a mouse button is held, by its Windows virtual key (1 left, 2 right, 4 middle).
pub(crate) fn mouse_down(vk: u32) -> bool {
    let bit = match vk {
        1 => 1,
        2 => 2,
        4 => 4,
        _ => return false,
    };
    MOUSE.load(Relaxed) & bit != 0
}

/// Wheel notches since the last call.
pub(crate) fn take_wheel() -> i32 {
    WHEEL.swap(0, Relaxed)
}

/// Wheel notches since the last tick.
pub(crate) fn take_tick_wheel() -> i32 {
    TICK_WHEEL.swap(0, Relaxed)
}

fn read_pad() {
    let p = host().and_then(|h| {
        let mut pad = Pad::default();
        // SAFETY: one Pad out.
        unsafe { (h.input.pad_state)(0, &mut pad) }.then_some(pad)
    });
    let q = p.unwrap_or_default();
    let mut a = input();
    a.buttons = q.buttons & !a.pad.buttons;
    a.pad = RawPad {
        connected: p.is_some() as u32,
        buttons: q.buttons,
        left_trigger: q.left_trigger,
        right_trigger: q.right_trigger,
        left_x: q.left_x,
        left_y: q.left_y,
        right_x: q.right_x,
        right_y: q.right_y,
    };
}

fn text(s: *const c_char) -> Option<String> {
    // SAFETY: a NUL-ended string from sixm.
    (!s.is_null()).then(|| unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned())
}

extern "C" fn api_log(_: *const c_char, s: *const c_char) {
    guarded("log", || {
        if let Some(t) = text(s) {
            log(&t)
        }
    });
}

extern "C" fn api_reply(s: *const c_char) {
    guarded("reply", || {
        if let Some(t) = text(s) {
            log(&t);
            lock(&REPLIES).push(t);
        }
    });
}

extern "C" fn api_notify(s: *const c_char, ms: u32) {
    guarded("notify", || {
        if let (Some(h), Some(t)) = (HOST.get(), text(s)) {
            h.toast(&t, ms)
        }
    });
}

extern "C" fn api_data_dir() -> *const c_char {
    guarded("data_dir", || DIR.get().map_or(c"".as_ptr(), |v| v.as_ptr())).unwrap_or(c"".as_ptr())
}

extern "C" fn api_tick_count() -> u64 {
    FRAME.load(Relaxed)
}

extern "C" fn api_seconds() -> f64 {
    guarded("seconds", || START.get_or_init(Instant::now).elapsed().as_secs_f64()).unwrap_or(0.0)
}

extern "C" fn api_on_tick(f: TickFn, p: *mut c_void) {
    guarded("on_tick", || lock(&TICKS).push((f, p as usize)));
}

extern "C" fn api_on_unload(f: TickFn, p: *mut c_void) {
    guarded("on_unload", || lock(&UNLOAD).push((f, p as usize)));
}

extern "C" fn api_native_exists(h: u64) -> bool {
    guarded("native_exists", || host().is_some_and(|api| (api.natives.exists)(h))).unwrap_or(false)
}

extern "C" fn api_invoke(h: u64, args: *const u64, n: u32, out: *mut u64) -> bool {
    guarded("invoke", || {
        let Some(s) = host() else { return false };
        if n > 32 || (n != 0 && args.is_null()) || !(s.natives.exists)(h) {
            return false;
        }
        let mut result = [0u64; 4];
        let slots: &[u64] = if n == 0 { &[] } else {
            // SAFETY: by the larp ABI, `n` slots at `args`.
            unsafe { std::slice::from_raw_parts(args, n as usize) }
        };
        let called = match create::invoke(s, h, slots, &mut result) {
            Some(made) => made,
            // SAFETY: `n` slots at `args`; PengVIn checks the thread and guards the handler.
            None => unsafe { (s.natives.invoke)(h, args, n as usize, result.as_mut_ptr(), 4) },
        };
        if !called {
            return false;
        }
        if !out.is_null() {
            // SAFETY: by the larp ABI, four slots at `out`.
            unsafe { std::ptr::copy_nonoverlapping(result.as_ptr(), out, 4) }
        }
        true
    })
    .unwrap_or(false)
}

extern "C" fn api_key_pressed(k: u32) -> bool {
    guarded("key_pressed", || input().edge.get(k as usize).copied().unwrap_or(false)).unwrap_or(false)
}

extern "C" fn api_key_down(k: u32) -> bool {
    guarded("key_down", || key_held(k)).unwrap_or(false)
}

extern "C" fn api_want_text(on: bool) {
    guarded("want_text", || {
        TEXT.store(on, Relaxed);
        if let Some(h) = host() {
            // SAFETY: PengVIn's table.
            unsafe { (h.input_ext.set_want_text)(h.input_ext.ctx, on) };
        }
        if !on {
            input().text.clear()
        }
    });
}

extern "C" fn api_typed(out: *mut u32, max: u32) -> u32 {
    if out.is_null() || max == 0 {
        return 0;
    }
    guarded("typed", || {
        if let Some(h) = host() {
            // SAFETY: room for `max` characters.
            let n = unsafe { (h.input_ext.drain_typed)(h.input_ext.ctx, out, max as usize) };
            if n > 0 {
                host_types(&TYPED_BY_HOST, &mut input());
                return n as u32;
            }
        }
        let mut a = input();
        let n = a.text.len().min(max as usize);
        // SAFETY: room for `max` characters, `n` of them written.
        unsafe { std::ptr::copy_nonoverlapping(a.text.as_ptr(), out, n) }
        a.text.drain(..n);
        n as u32
    })
    .unwrap_or(0)
}

extern "C" fn api_capture_input(on: bool) {
    guarded("capture_input", || {
        CAPTURE.store(on, Relaxed);
        if let Some(h) = host() {
            (h.input.focus)(h.input.ctx, on);
            (h.input.set_cursor_visible)(h.input.ctx, on);
        }
    });
}

extern "C" fn api_pad(out: *mut RawPad) -> bool {
    if out.is_null() {
        return false;
    }
    let Some(p) = guarded("pad", || input().pad) else { return false };
    // SAFETY: the caller's RawPad.
    unsafe { out.write(p) }
    p.connected != 0
}

extern "C" fn api_pad_pressed(b: u32) -> bool {
    guarded("pad_pressed", || input().buttons & b != 0).unwrap_or(false)
}

/// PengVIn has no control file yet: commands are kept and run from [`run_commands`].
extern "C" fn api_on_command(name: *const c_char, command: CommandFn, user: *mut c_void) {
    guarded("on_command", || {
        if let Some(name) = text(name) {
            lock(&COMMANDS).push((name, command, user as usize));
        }
    });
}

/// What was written to the control file at `path` since it was last taken.
/// It is moved to a name of ours first: a line written after that goes to a
/// new file, read next time, not into one that is then emptied.
fn take_control(path: &std::path::Path) -> Option<Vec<u8>> {
    let taken = path.with_extension("taken");
    std::fs::rename(path, &taken).ok()?;
    let all = std::fs::read(&taken);
    let _ = std::fs::remove_file(&taken);
    all.ok()
}

/// The control file's lines with something on them; `None` for one that is
/// not UTF-8.
fn control_lines(all: &[u8]) -> Vec<Option<&str>> {
    all.split(|&b| b == b'\n')
        .map(|line| std::str::from_utf8(line).ok().map(str::trim))
        .filter(|line| line.is_none_or(|l| !l.is_empty()))
        .collect()
}

/// Lines of `sixm-control.txt` in the mod's data folder (`mod sixm status`
/// or `sixm status`), as larp's control file takes them: read twice a
/// second, each run once; what they answer goes to `sixm-control.log`
/// beside it.
fn run_commands() {
    let Some(dir) = DIR.get() else { return };
    if FRAME.load(Relaxed) % 15 != 0 {
        return;
    }
    let dir = std::path::Path::new(dir.to_str().unwrap_or_default());
    let Some(all) = take_control(&dir.join("sixm-control.txt")) else { return };
    let commands = lock(&COMMANDS).clone();
    let mut out = String::new();
    for line in control_lines(&all) {
        let Some(line) = line else {
            log("sixm: a line of sixm-control.txt is not UTF-8; not run");
            out.push_str("a line not UTF-8, not run\n");
            continue;
        };
        let rest = line.strip_prefix("mod ").unwrap_or(line);
        let (name, args) = rest.split_once(' ').unwrap_or((rest, ""));
        out.push_str(&format!("> {line}\n"));
        match commands.iter().find(|(n, _, _)| n == name) {
            Some((_, command, user)) => {
                lock(&REPLIES).clear();
                let args = CString::new(args).unwrap_or_default();
                if guarded("a command", || command(args.as_ptr(), *user as *mut c_void)).is_none() {
                    out.push_str("the command panicked\n");
                }
                for reply in lock(&REPLIES).drain(..) {
                    out.push_str(&reply);
                    out.push('\n');
                }
            }
            None => out.push_str(&format!("no command {name}\n")),
        }
    }
    if out.is_empty() {
        return;
    }
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("sixm-control.log")) {
        let _ = f.write_all(out.as_bytes());
    }
}

/// The filters are kept; PengVIn has no way to ask them yet (see `PORT-REPORT.md`).
extern "C" fn api_on_script_start(filter: ScriptStartFn, user: *mut c_void) {
    guarded("on_script_start", || {
        let mut filters = lock(&FILTERS);
        filters.push((filter, user as usize));
        if filters.len() == 1 {
            log("sixm: PengVIn cannot refuse the title's script starts yet; free roam's filter is not asked");
        }
    });
}

/// PengVIn cannot swap the story's content yet (see `PORT-REPORT.md`).
extern "C" fn api_bare_content(on: bool) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if on && !SAID.swap(true, Relaxed) {
        guarded("bare_content", || log("sixm: PengVIn cannot start the title without the story's content yet"));
    }
}

/// No larp panels: sixm draws its own with egui, and falls back to these only without it.
extern "C" fn api_show_panel(_: u32, _: u16, _: *const RawRow, _: u32) -> bool {
    false
}

extern "C" fn api_hide_panel(_: u32) {}

static API: Api = Api {
    size: size_of::<Api>() as u32,
    version: larp_mod_api::VERSION,
    log: api_log,
    on_tick: api_on_tick,
    invoke: api_invoke,
    key_pressed: api_key_pressed,
    key_down: api_key_down,
    native_exists: api_native_exists,
    tick_count: api_tick_count,
    on_command: api_on_command,
    reply: api_reply,
    show_panel: api_show_panel,
    hide_panel: api_hide_panel,
    notify: api_notify,
    capture_input: api_capture_input,
    pad: api_pad,
    pad_pressed: api_pad_pressed,
    data_dir: api_data_dir,
    on_unload: api_on_unload,
    seconds: api_seconds,
    on_script_start: api_on_script_start,
    bare_content: api_bare_content,
    want_text: api_want_text,
    typed: api_typed,
};

/// Once a title frame, on the script thread, after the title's scripts ran.
unsafe extern "C" fn tick(_: usize, _frame: u32, _dt: f64, _player: bool) {
    // Each part on its own, so one that panics every frame does not stop the others.
    guarded("read_pad", read_pad);
    FRAME.fetch_add(1, Relaxed);
    if let Some(h) = host() {
        guarded("create tick", || create::tick(h));
    }
    guarded("run_commands", run_commands);
    for (f, p) in lock(&TICKS).clone() {
        guarded("a tick", || f(p as *mut c_void));
    }
    input().edge.fill(false);
}

unsafe extern "C" fn paint(_: usize, surface: *const Overlay) {
    if !surface.is_null() {
        // SAFETY: PengVIn's surface, for this call.
        let surface = unsafe { &*surface };
        guarded("paint", || overlay::paint(surface));
    }
}

/// The session ends: sixm's own unload, then the link's program.
unsafe extern "C" fn shutdown(_: usize) {
    for (f, p) in lock(&UNLOAD).drain(..) {
        guarded("an unload", || f(p as *mut c_void));
    }
    lock(&TICKS).clear();
    guarded("the link's end", stop_link);
}

/// The link program in sixm's package folder: what it is called there.
const LINK: &str = "fastermp-link";

/// The title has no network of its own here: sixm's goes through the link
/// program beside it, which PengVIn starts with the network (`mod.toml`).
/// Without it sixm runs, offline.
///
/// sixm's end goes in now, before sixm starts, so what it asks at once (the
/// update check) waits in the link for the program. The program's end is
/// kept for [`start_link`], once the load can no longer be refused; dropped
/// before that, what was asked fails.
fn open_link(host: &Host) -> Option<(String, std::os::fd::OwnedFd)> {
    let program = std::path::Path::new(host.mod_dir()).join(LINK);
    if !program.is_file() {
        log(&format!("sixm: no {LINK} beside sixm ({}); no network", program.display()));
        return None;
    }
    let path = program.to_str()?.to_owned();
    match larp_net::link::pair() {
        Ok((ours, theirs)) => {
            larp_net::link::install(ours);
            Some((path, theirs))
        }
        Err(e) => {
            log(&format!("sixm: cannot start {LINK}: {e}; no network"));
            None
        }
    }
}

/// Starts the program on `theirs`, and a new one whenever it has ended
/// (larp-net waits between starts).
fn start_link(path: String, theirs: std::os::fd::OwnedFd) {
    run_link(&path, theirs);
    larp_net::link::set_restart(move || {
        let (ours, theirs) = larp_net::link::pair().map_err(|e| log(&format!("sixm: cannot start {LINK}: {e}"))).ok()?;
        run_link(&path, theirs).then_some(ours)
    });
}

/// The `link-errors` readers of the programs started: each ends when its
/// program has.
static READERS: Mutex<Vec<std::thread::JoinHandle<()>>> = Mutex::new(Vec::new());

fn run_link(path: &str, theirs: std::os::fd::OwnedFd) -> bool {
    use std::os::fd::AsFd;
    let Some(host) = HOST.get() else { return false };
    match host.programs().start(&[path], Some(theirs.as_fd()), 0, true) {
        Ok(started) => {
            log(&format!("sixm: network through {LINK} (pid {})", started.pid));
            // What it says goes to sixm's log; its output it has none of.
            let errors = started.errors;
            let reader = std::thread::Builder::new().name("link-errors".into()).spawn(move || {
                use std::io::BufRead;
                for line in std::io::BufReader::new(errors).lines().map_while(Result::ok) {
                    log(&format!("{LINK}: {line}"));
                }
            });
            let mut readers = lock(&READERS);
            readers.retain(|r| !r.is_finished());
            readers.extend(reader.ok());
            true
        }
        Err(e) => {
            log(&format!("sixm: cannot start {LINK}: {e}; no network until it starts"));
            false
        }
    }
}

/// How long the unload waits for the link's programs to end: a request
/// still being dialled holds the link (up to larp-net's dial deadline).
const LINK_END: Duration = Duration::from_secs(3);

/// No link and no new program; the program ends as its end of the link
/// closes, and its reader with it.
fn stop_link() {
    larp_net::link::shutdown();
    let until = Instant::now() + LINK_END;
    for reader in std::mem::take(&mut *lock(&READERS)) {
        while !reader.is_finished() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        if reader.is_finished() {
            let _ = reader.join();
        } else {
            log(&format!("sixm: {LINK} still runs at unload"));
        }
    }
}

/// PengVIn's `patch_live`: `expected` checked, then `new` written under the
/// right protection (threads are not stopped).
fn patch(at: usize, expected: &[u8], new: &[u8]) -> bool {
    // SAFETY: sixm's code patches are made for running code (see `platform`).
    HOST.get().is_some_and(|h| unsafe { h.memory_ext().patch_live(at, Some(expected), new) })
}

/// PengVIn's entry point: its host table becomes the larp mod API, and sixm starts.
///
/// # Safety
/// PengVIn passes its pinned host table and a zeroed callback table.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pengvin_mod_entry(api: *const HostApi, callbacks: *mut ModCallbacks) -> bool {
    // SAFETY: by the caller's contract. A panic (sixm's own start among
    // them) refuses the load.
    guarded("pengvin_mod_entry", || unsafe { entry(api, callbacks) }).unwrap_or(false)
}

/// # Safety
/// As [`pengvin_mod_entry`].
unsafe fn entry(api: *const HostApi, callbacks: *mut ModCallbacks) -> bool {
    // SAFETY: by the caller's contract.
    let Some(host) = (unsafe { Host::from_raw(api) }) else { return false };
    if callbacks.is_null() {
        return false;
    }
    // SAFETY: the leading `size` only, before the table is taken as ours.
    if (unsafe { (&raw const (*callbacks).size).read() } as usize) < size_of::<ModCallbacks>() {
        host.log(LogLevel::Error, "sixm: PengVIn's callback table is smaller than the ABI's");
        return false;
    }
    if std::env::var("SIXM_PENGVIN").is_ok_and(|v| v.trim() == "0") {
        host.log(LogLevel::Info, "sixm: not started (SIXM_PENGVIN=0)");
        return false;
    }
    if host.title_timestamp() != BUILD {
        host.log(LogLevel::Error, "sixm cannot start: unsupported executable");
        return false;
    }
    let Ok(dir) = CString::new(host.data_dir()) else { return false };
    let _ = std::fs::create_dir_all(host.data_dir());
    if HOST.set(host).is_err() {
        return false;
    }
    DIR.get_or_init(|| dir);
    START.get_or_init(Instant::now);
    let raw = host.raw();
    crate::platform::set_title(raw.title_base, raw.title_image_size as usize, crate::platform::Host {
        patch: Some(patch),
        thread_id: Some(|| self::host().map_or(0, |h| (h.memory.win32_tid)())),
        // SAFETY (both): PengVIn's guarded reads and writes, any address.
        read: Some(|at, out, len| self::host().is_some_and(|h| unsafe { (h.memory.read)(at, out, len) })),
        write: Some(|at, data, len| self::host().is_some_and(|h| unsafe { (h.memory.write)(at, data, len) })),
    });
    let link = open_link(&host);
    sixm_egui::host::attach();
    // SAFETY: PengVIn's zeroed table, ours to fill for this call.
    let cb = unsafe { &mut *callbacks };
    cb.tick = Some(tick);
    cb.overlay = Some(paint);
    cb.on_key = Some(on_key);
    cb.on_mouse = Some(on_mouse);
    cb.on_gamepad = Some(on_gamepad);
    cb.shutdown = Some(shutdown);
    crate::larp_mod_main(&API);
    if lock(&TICKS).is_empty() {
        log("sixm did not start (see the lines before)");
        larp_net::link::shutdown();
        return false;
    }
    // Nothing refuses the load now: no program is started for a refused one.
    if let Some((path, theirs)) = link {
        start_link(path, theirs);
    }
    log(&format!("sixm {} on PengVIn's mod ABI {}.x (larp mod API {})", crate::update::BUILD, host.raw().abi_version, larp_mod_api::VERSION));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_edges_become_the_held_keys_larp_polls() {
        let mut held = [false; 256];
        // vk, down -> held after
        let cases: [(u8, bool, &[u8]); 4] = [(65, true, &[65]), (16, true, &[16, 65]), (65, false, &[16]), (16, false, &[])];
        for (vk, down, want) in cases {
            assert_eq!(held_after(&mut held, vk, down), want, "{vk} {down}");
        }
        assert!(pad_key(0xC3) && pad_key(0xD2) && !pad_key(0xC2) && !pad_key(0xD3) && !pad_key(27));
    }

    #[test]
    fn keys_type_the_characters_of_a_us_layout() {
        let cases = [
            (186, true, Some(':')),
            (190, false, Some('.')),
            (65, false, Some('a')),
            (65, true, Some('A')),
            (50, true, Some('@')),
            (222, true, Some('"')),
            (119, false, None),
        ];
        for (vk, shift, want) in cases {
            assert_eq!(character(vk, shift), want, "{vk} shift {shift}");
        }
    }

    fn blank() -> Input {
        Input { held: [false; 256], edge: [false; 256], kept: [false; 256], text: Vec::new(), pad: RawPad::default(), buttons: 0 }
    }

    #[test]
    fn a_panic_is_caught_and_logged_once_a_place() {
        let site = "a test's place";
        assert_eq!(guarded(site, || 7), Some(7));
        for _ in 0..3 {
            assert_eq!(guarded(site, || -> u32 { panic!("on purpose") }), None);
        }
        assert_eq!(lock(&PANICKED).iter().filter(|s| **s == site).count(), 1);
    }

    #[test]
    fn keys_typed_before_pengvin_types_are_not_typed_twice() {
        let by_host = AtomicBool::new(false);
        let mut a = blank();
        press(&mut a, &[65], true, false);
        assert_eq!(a.text, ['a' as u32]);
        host_types(&by_host, &mut a);
        assert!(a.text.is_empty() && by_host.load(Relaxed));
        // Only the first time: later the keys type nothing here anyway.
        a.text.push('b' as u32);
        host_types(&by_host, &mut a);
        assert_eq!(a.text, ['b' as u32]);
    }

    #[test]
    fn the_control_file_is_moved_away_before_it_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sixm-control.txt");
        assert_eq!(take_control(&path), None, "no file");
        std::fs::write(&path, b"sixm status\n").unwrap();
        assert_eq!(take_control(&path).as_deref(), Some(&b"sixm status\n"[..]));
        // Nothing is left behind: a line written now starts a new file, read next time.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        std::fs::write(&path, b"sixm players\n").unwrap();
        assert_eq!(take_control(&path).as_deref(), Some(&b"sixm players\n"[..]));
    }

    #[test]
    fn a_line_not_utf8_is_skipped_and_the_rest_still_run() {
        let all = b"mod sixm status\n\xff\xfe bad\n  sixm players \r\n\n";
        assert_eq!(control_lines(all), [Some("mod sixm status"), None, Some("sixm players")]);
    }

    #[test]
    fn held_keys_become_one_press_and_typed_text_only_when_asked() {
        let cases: [(&[&[u8]], bool, &[u32], &str); 4] = [
            (&[&[65], &[65], &[]], true, &[65], "a"),
            (&[&[16], &[16, 65]], true, &[16, 65], "A"),
            (&[&[65]], false, &[65], ""),
            (&[&[65], &[], &[65]], true, &[65], "aa"),
        ];
        for (polls, text, pressed, typed) in cases {
            let mut a = blank();
            for p in polls {
                press(&mut a, p, text, false)
            }
            let edges: Vec<u32> = (0..256).filter(|&k| a.edge[k as usize]).collect();
            assert_eq!(edges, pressed, "{polls:?}");
            let got: String = a.text.iter().filter_map(|&c| char::from_u32(c)).collect();
            assert_eq!(got, typed, "{polls:?}");
        }
    }

    /// Polls of held keys, each with whether the menu had the input then.
    #[test]
    fn a_key_pressed_in_the_menu_stays_with_it_until_released() {
        const ESC: u8 = 27;
        const W: u8 = 87;
        let cases: [(&[(&[u8], bool)], &[u8]); 5] = [
            (&[(&[ESC], true), (&[ESC], false)], &[ESC]),
            (&[(&[ESC], true), (&[], false), (&[ESC], false)], &[]),
            (&[(&[W], false), (&[W], true), (&[W], false)], &[]),
            (&[(&[W], true), (&[W, ESC], true), (&[W, ESC], false)], &[W, ESC]),
            (&[(&[], true), (&[W], false)], &[]),
        ];
        for (polls, kept) in cases {
            let mut a = blank();
            for (down, capture) in polls {
                press(&mut a, down, false, *capture)
            }
            let got: Vec<u8> = (0..=255u8).filter(|&k| a.kept[k as usize]).collect();
            let mut want = kept.to_vec();
            want.sort();
            assert_eq!(got, want, "{polls:?}");
        }
    }

    #[test]
    fn the_menus_pointer_follows_the_motion_inside_the_window() {
        let window = (1280.0, 720.0);
        // where it was, the motion -> where it is
        let cases = [
            (None, (0, 0), (640.0, 360.0)),
            (None, (10, -20), (650.0, 340.0)),
            (Some((100.0, 100.0)), (5, 5), (105.0, 105.0)),
            (Some((10.0, 10.0)), (-50, -50), (0.0, 0.0)),
            (Some((1270.0, 710.0)), (50, 50), (1279.0, 719.0)),
        ];
        for (was, by, want) in cases {
            assert_eq!(aimed(was, by, window), want, "{was:?} {by:?}");
        }
    }

    #[test]
    fn pad_buttons_go_to_the_menu_while_open_and_until_released() {
        let (a, b, y) = (pad::A, pad::B, pad::Y);
        // buttons now, held before, kept before, menu open -> (taken, kept)
        let cases = [
            (b, 0, 0, true, (b, b)),
            (b, b, b, false, (b, b)),
            (0, b, b, false, (0, 0)),
            (y, 0, 0, true, (y, y)),
            (y, y, 0, true, (0, 0)),
            (a | y, y, 0, false, (0, 0)),
            (a, 0, 0, false, (0, 0)),
        ];
        for (buttons, held, kept, capture, want) in cases {
            assert_eq!(pad_taken(buttons, held, kept, capture), want, "{buttons:#x} {held:#x} {kept:#x} {capture}");
        }
    }
}
