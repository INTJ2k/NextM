//! The game's own ATM with a resource's page on its screen, in place of the
//! game's menu (`atm.takeover`).
//!
//! The title's `gamemodes` script runs an ATM as it runs the phone. When the
//! player uses one, the ATM's controller has a render target made for the
//! screen (`_ALLOCATE_RENDER_TARGET`), the script UI draws a menu into it, and
//! when the player leaves, the controller lets go of it
//! (`_DEALLOCATE_RENDER_TARGET`). Seen in the game on 2026-12-23, at machines
//! `atm.near` knows and at others: one target for each visit, 1024x1024, made as
//! it begins and gone as it ends. So the target is the visit. Nothing else would
//! do: not every machine is of a model we know, the menu's events don't come by
//! `EVENTS_UI_PEEK_MESSAGE` as the phone's do, and `IS_GAMEPLAY_CAM_RENDERING`
//! stays true all the while.
//!
//! The controller is known on the script's call stack by its name, the hash of
//! `atm` ([`NAME`]); the phone's carries the one of `cellphone`. Its target is
//! told to `sixm_egui::screen`, which shows a texture of ours on the glass from
//! the first view, and the resource's page, captured off screen as the phone's
//! is, goes into that texture. The game's camera, hand, prompts and its way in
//! and out stay as they are.
//!
//! The game's menu is still there behind the page and answers to the same
//! buttons. So while the ATM is in use, those the page has ([`PAGES`]: accept
//! and the directions) are taken out where the title reads its pad
//! (`rig::title_hook`), the keyboard's stand-in pad among them. The button that
//! leaves the ATM stays the game's, unless the resource keeps it for a step back
//! ([`keep`]). What the player presses goes to the resource as `atm_key` events.
//! The left stick stays the game's too: whatever goes wrong here, the player can
//! walk away, and that ends it ([`FAR`]).
//!
//! The ATM's controller, its name at +0xC, and the script thread's frames
//! ([`callers`]) are read as BetterMoneyTransfer does (neocromicon/
//! BetterMoneyTransfer, MIT, `src/vm.rs`). The natives' addresses are from VISE's
//! notes for this build (letilav0/VISE, MIT); each is taken only when the
//! native's own hash is in its code. No code of either is copied.
//!
//! [`callers`]: hooks::callers

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::Instant;

use larp_mod_api::{Args, Guid, Mod, game, natives as n, pad, vk};
use serde_json::{Value as Json, json};

/// What the ATM's controller is called: the name hash of `atm`.
const NAME: u32 = 0x81B0_0DFB;

/// The page's size, in device pixels.
#[cfg(windows)]
const PAGE_SIZE: (u32, u32) = (sixm_egui::screen::WIDTH, sixm_egui::screen::HEIGHT);
#[cfg(not(windows))]
const PAGE_SIZE: (u32, u32) = (1280, 960);

/// The buttons that are the page's while the ATM is in use.
const PAGES: u32 = pad::A | pad::X | pad::UP | pad::DOWN | pad::LEFT | pad::RIGHT;

/// Milliseconds a screen may take to show our texture; then this visit does not.
const MISSED: u64 = 4000;
/// The press that brought the player to the ATM is over by then.
const FIRST: u64 = 300;
/// How long [`leave`] goes on asking, and how often: not while the title may
/// still be on the way out.
const LEAVING: u64 = 4000;
const AGAIN: u64 = 1500;
/// Metres from where the player uses the ATM: they are not at it any more,
/// whether the title let go of its screen or not. The title may bring them to
/// it first: where they stand counts from [`SETTLED`] on.
const FAR: f32 = 3.0;
const SETTLED: u64 = 4000;

/// Milliseconds since the first call, never 0 (which stands for "never").
fn ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

// ---- who has the screens -----------------------------------------------------

/// The resource that has the ATMs' screens (`atm.takeover`).
static OWNER: Mutex<Option<String>> = Mutex::new(None);
/// A resource has the screens.
static HELD: AtomicBool = AtomicBool::new(false);
/// Its page is drawn for them (`atm.screen_page`), and no longer over the game.
static PAGE: AtomicBool = AtomicBool::new(false);
/// The player uses an ATM whose screen is ours.
static OPEN: AtomicBool = AtomicBool::new(false);
/// The button that leaves the ATM is the page's for now ([`keep`]).
static KEEP: AtomicBool = AtomicBool::new(false);
/// Until when the ATM is asked to be left ([`leave`]), 0 for not.
static LEAVE_UNTIL: AtomicU64 = AtomicU64::new(0);
/// Whether what is found goes to the log.
static LOG: AtomicBool = AtomicBool::new(true);

static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());
static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// An event for the resource that has the screens.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Event {
    pub name: &'static str,
    pub args: Vec<Json>,
}

fn owner() -> std::sync::MutexGuard<'static, Option<String>> {
    OWNER.lock().unwrap_or_else(|e| e.into_inner())
}

fn tell(name: &'static str, args: Vec<Json>) {
    let mut held = EVENTS.lock().unwrap_or_else(|e| e.into_inner());
    if held.len() < 64 {
        held.push(Event { name, args });
    }
}

/// A line for the log, written by the next tick. Never waits.
fn note(line: String) {
    if LOG.load(Ordering::Acquire)
        && let Ok(mut held) = NOTES.try_lock()
        && held.len() < 64
    {
        held.push(line);
    }
}

/// The events since the last call and the resource they are for.
pub(crate) fn take_events() -> Option<(String, Vec<Event>)> {
    if !HELD.load(Ordering::Acquire) {
        return None;
    }
    let events = std::mem::take(&mut *EVENTS.lock().unwrap_or_else(|e| e.into_inner()));
    if events.is_empty() {
        None
    } else {
        owner().clone().map(|o| (o, events))
    }
}

/// Whether the player uses an ATM whose screen is a resource's: the keys are
/// that page's, as with any other page that has the focus.
pub(crate) fn in_use() -> bool {
    OPEN.load(Ordering::Acquire)
}

/// `atm.using`: whether the player uses an ATM whose screen is `resource`'s.
pub(crate) fn used_by(resource: &str) -> bool {
    in_use() && owner().as_deref() == Some(resource)
}

/// Whether the keys are another resource's now (its page is on the ATM in use).
pub(crate) fn covers(resource: &str) -> bool {
    in_use() && owner().as_deref() != Some(resource)
}

/// `atm.takeover`: from the next ATM on, its screen shows `resource`'s page.
/// False where that can't be: another build of the game, or not Windows.
pub(crate) fn takeover(resource: &str, on: bool) -> Result<bool, String> {
    let mut held = owner();
    if !on {
        if held.as_deref() == Some(resource) {
            *held = None;
            drop(held);
            let_go(resource);
        }
        return Ok(false);
    }
    if let Some(other) = held.as_deref().filter(|o| *o != resource) {
        return Err(format!("atm.takeover: {other} has the ATMs' screens"));
    }
    if let Err(why) = watch() {
        note(format!("the screens stay the game's: {why}"));
        return Ok(false);
    }
    *held = Some(resource.to_owned());
    drop(held);
    HELD.store(true, Ordering::Release);
    arm();
    Ok(true)
}

/// `atm.screen_page`: `resource`'s page is drawn for the ATM's screen (on), or
/// over the game as any page (off).
pub(crate) fn screen_page(resource: &str, on: bool) -> Result<bool, String> {
    if owner().as_deref() != Some(resource) {
        return if on {
            Err("atm.screen_page: call atm.takeover first".into())
        } else {
            Ok(false)
        };
    }
    if on == PAGE.load(Ordering::Acquire) {
        return Ok(on);
    }
    if on && crate::game_picture::has_screen_page(resource) {
        return Err(
            "atm.screen_page: this resource's page is on the phone's screen (phone.screen_page)"
                .into(),
        );
    }
    crate::nui::phone_screen(resource, on.then_some(PAGE_SIZE))?;
    PAGE.store(false, Ordering::Release);
    dark();
    PAGE.store(on, Ordering::Release);
    Ok(on)
}

/// Whether `resource`'s page is drawn for an ATM's screen now.
pub(crate) fn has_page(resource: &str) -> bool {
    PAGE.load(Ordering::Acquire) && owner().as_deref() == Some(resource)
}

/// `atm.keep`: the button that leaves the ATM is the page's (a `back` key), not
/// the game's way out. Given back when the ATM is left.
pub(crate) fn keep(resource: &str, on: bool) -> bool {
    let on = on && in_use();
    if owner().as_deref() != Some(resource) {
        return false;
    }
    KEEP.store(on, Ordering::Release);
    on
}

/// `atm.leave`: the player leaves the ATM, as with the game's own button.
pub(crate) fn leave(resource: &str) -> bool {
    if !used_by(resource) {
        return false;
    }
    KEEP.store(false, Ordering::Release);
    LEAVE_UNTIL.store(ms() + LEAVING, Ordering::Release);
    true
}

/// `resource` stops, or gives the screens back.
pub(crate) fn release(resource: &str) {
    let mut held = owner();
    if held.as_deref() == Some(resource) {
        *held = None;
        drop(held);
        let_go(resource);
    }
}

fn let_go(resource: &str) {
    HELD.store(false, Ordering::Release);
    if PAGE.swap(false, Ordering::AcqRel) {
        let _ = crate::nui::phone_screen(resource, None);
    }
    for flag in [&KEEP, &OPEN] {
        flag.store(false, Ordering::Release);
    }
    LEAVE_UNTIL.store(0, Ordering::Release);
    EVENTS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    *WORK.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let _ = hands::take(0);
    arm();
}

/// While a resource has the screens, the next one shows our texture from its
/// first view, whether the page is there by then or not: dark until it is.
fn arm() {
    #[cfg(windows)]
    {
        let on = HELD.load(Ordering::Acquire);
        if on != sixm_egui::screen::is_on() {
            sixm_egui::screen::turn(on);
        }
    }
}

fn dark() {
    #[cfg(windows)]
    sixm_egui::screen::dark();
}

/// A new picture of `resource`'s captured page (off the game's thread), if the
/// page is drawn for an ATM's screen.
pub(crate) fn page_frame(resource: &str, image: &sixm_egui::egui::ColorImage) -> bool {
    if !has_page(resource) {
        return false;
    }
    #[cfg(windows)]
    sixm_egui::screen::set(crate::game_picture::scaled(image, PAGE_SIZE.0, PAGE_SIZE.1));
    #[cfg(not(windows))]
    let _ = image;
    true
}

/// The buttons that are the page's while an ATM is in use: kept from the game's
/// menu behind it, and read, where the title reads its pad.
#[cfg(all(windows, not(test)))]
mod hands {
    pub(super) use crate::rig::title_hook::{down, take, watch};

    /// Presses `buttons` for the player, as long as a short press takes.
    pub(super) fn press(buttons: u32) {
        crate::rig::title_hook::press(buttons, std::time::Duration::from_millis(120));
    }
}
#[cfg(all(not(windows), not(test)))]
mod hands {
    pub(super) fn take(_: u32) -> Result<(), String> {
        Err("Windows only".into())
    }
    pub(super) fn down() -> u32 {
        0
    }
    pub(super) fn press(_: u32) {}
}
/// A pad of a test's own, not the one hook they all would share.
#[cfg(test)]
mod hands {
    use std::cell::Cell;
    thread_local! {
        pub(super) static TAKEN: Cell<u32> = const { Cell::new(0) };
        pub(super) static DOWN: Cell<u32> = const { Cell::new(0) };
        pub(super) static PRESSED: Cell<u32> = const { Cell::new(0) };
    }
    pub(super) fn watch() -> Result<(), String> {
        Ok(())
    }
    pub(super) fn take(buttons: u32) -> Result<(), String> {
        TAKEN.set(buttons);
        Ok(())
    }
    pub(super) fn down() -> u32 {
        DOWN.get()
    }
    pub(super) fn press(buttons: u32) {
        PRESSED.set(buttons);
    }
}

// ---- the screen's target ---------------------------------------------------------

/// The render target of the ATM the player uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Target {
    /// The title's id for it, as its script has it; below 0 if it can't be read.
    id: i32,
    /// `sixm_egui::screen`'s.
    ticket: u64,
    /// When it was asked for.
    at: u64,
}

static TARGET: Mutex<Option<Target>> = Mutex::new(None);
/// How many screens were asked for so far.
static ASKED: AtomicU32 = AtomicU32::new(0);
/// The entity a target was put on, by the target's ticket: the machine.
static MACHINE: Mutex<Option<(u64, Guid)>> = Mutex::new(None);

fn target() -> Option<Target> {
    *TARGET.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether our texture is what the glass shows of `t`.
fn is_shown(t: Target) -> bool {
    #[cfg(test)]
    if tests::GLASS.get() {
        return true;
    }
    #[cfg(windows)]
    {
        sixm_egui::screen::views(t.ticket) > 0
    }
    #[cfg(not(windows))]
    {
        let _ = t;
        false
    }
}

/// What calls a native now: the script's frames, innermost first, with the
/// object whose method each is in (its class and first two words).
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Caller {
    program: u32,
    at: usize,
    class: u32,
    words: [u32; 2],
}

/// Whether the script that runs now does it for an ATM: its controller is among
/// the callers.
#[cfg_attr(not(windows), allow(dead_code))]
fn by_an_atm(callers: &[Caller]) -> bool {
    callers.iter().any(|c| c.words.contains(&NAME))
}

/// The natives watched: the screen's life, and what it is put on.
#[cfg(windows)]
mod hooks {
    use super::*;
    use crate::entry_hook::{self, Entry, Hooked};
    use crate::game_home::args;
    use std::sync::atomic::AtomicUsize;

    struct Native {
        what: &'static str,
        hash: u64,
        rva: usize,
        /// Whether the ATMs work without it.
        needed: bool,
    }

    const ALLOCATE: usize = 0;
    const FREE: usize = 1;
    const PUT: usize = 2;
    const NATIVES: [Native; 3] = [
        Native {
            what: "allocate",
            hash: 0x1C97_BB4B_5767_1734,
            rva: 0x3C0_52D0,
            needed: true,
        },
        Native {
            what: "free",
            hash: 0xB349_B422_3936_5CDF,
            rva: 0x3C0_6EF0,
            needed: true,
        },
        Native {
            what: "put on entity",
            hash: 0x8322_B519_6D98_C143,
            rva: 0x3C1_7F90,
            needed: false,
        },
    ];
    /// A native's handler names its own hash (for the error it gives when it is
    /// called wrongly) this near its start.
    const WITHIN: usize = 0x180;

    static TRAMPOLINES: [AtomicUsize; NATIVES.len()] =
        [const { AtomicUsize::new(0) }; NATIVES.len()];
    static HOOKED: AtomicBool = AtomicBool::new(false);
    static TRIED: Mutex<Option<Result<(), String>>> = Mutex::new(None);
    static UNDO: Mutex<Vec<Hooked>> = Mutex::new(Vec::new());

    extern "win64" fn on<const WHICH: usize>(cell: usize, ctx: usize) {
        // A target let go of is let go of here too, whoever has the screens now.
        let live =
            HOOKED.load(Ordering::Acquire) && (WHICH == FREE || HELD.load(Ordering::Acquire));
        let ticket = if live && WHICH == ALLOCATE {
            std::panic::catch_unwind(|| asking(cell)).unwrap_or(0)
        } else {
            0
        };
        // Read before the title runs: it may use the cells for its answer.
        let ends =
            live && WHICH == FREE && std::panic::catch_unwind(|| ends_ours(cell)).unwrap_or(false);
        // SAFETY: set before the entry was changed; the trampoline does what the
        // title's entry did.
        let go: extern "win64" fn(usize, usize) =
            unsafe { std::mem::transmute(TRAMPOLINES[WHICH].load(Ordering::Acquire)) };
        go(cell, ctx);
        if live {
            let _ = std::panic::catch_unwind(|| match WHICH {
                ALLOCATE => asked(cell, ticket),
                FREE if ends => ended(),
                PUT => put(cell),
                _ => {}
            });
        }
    }

    const ONS: [extern "win64" fn(usize, usize); NATIVES.len()] = [on::<0>, on::<1>, on::<2>];

    /// What a native answered, as a whole number.
    fn answer(cell: usize) -> Option<i32> {
        read(cell, 8).and_then(|at| read(at, 0)).map(|v| v as i32)
    }

    /// A script asks for a target: told to the device's side before the title
    /// makes it, if it is an ATM's.
    fn asking(cell: usize) -> u64 {
        let callers = callers();
        if !by_an_atm(&callers) {
            return 0;
        }
        let Some([w, h, format, _]) = args::<4>(cell) else {
            return 0;
        };
        let (w, h, format) = (w as i32, h as i32, format as i32);
        let ticket = if w > 0 && h > 0 {
            sixm_egui::screen::expect(w as u32, h as u32, format)
        } else {
            0
        };
        note(format!(
            "an ATM's screen is asked for, {w}x{h} (format {format}){}: {}",
            if ticket == 0 {
                ", and stays the game's"
            } else {
                ""
            },
            stack(&callers),
        ));
        ticket
    }

    fn asked(cell: usize, ticket: u64) {
        if ticket == 0 {
            return;
        }
        sixm_egui::screen::expected(ticket);
        let new = Target {
            id: answer(cell).unwrap_or(-1),
            ticket,
            at: ms(),
        };
        ASKED.fetch_add(1, Ordering::AcqRel);
        note(format!("screen #{ticket} is target {}", new.id));
        let old = TARGET
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(new);
        if let Some(old) = old {
            sixm_egui::screen::gone(old.ticket);
        }
    }

    /// Whether the target the script lets go of is the ATM's.
    fn ends_ours(cell: usize) -> bool {
        let (Some(t), Some([id])) = (target(), args::<1>(cell)) else {
            return false;
        };
        t.id == id as i32 || t.id < 0 && by_an_atm(&callers())
    }

    fn ended() {
        let was = TARGET.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(t) = was {
            sixm_egui::screen::gone(t.ticket);
            note(format!("target {} is let go of", t.id));
        }
    }

    /// The script puts a target on an entity: the machine, if it is the ATM's.
    /// The call as seen in the game: the entity (two cells), 0, and the target
    /// in the lower half of the fourth.
    fn put(cell: usize) {
        let Some(t) = target() else { return };
        let mut machine = MACHINE.lock().unwrap_or_else(|e| e.into_inner());
        if machine.is_some_and(|(ticket, _)| ticket == t.ticket) {
            return;
        }
        if let Some([low, high, _, id]) = args::<4>(cell)
            && t.id == id as i32
        {
            *machine = Some((t.ticket, Guid { low, high }));
        }
    }

    // ---- the script's frames ------------------------------------------------

    const FRAME: usize = 56;
    const DEEPEST: usize = 24;

    /// Words of memory nobody vouches for: copied as another process's would
    /// be, so that a wrong address is a `None` and never a fault.
    fn words<const N: usize>(at: usize) -> Option<[usize; N]> {
        let mut b = vec![0u8; N * 8];
        if !crate::pool::copy(at, &mut b) {
            return None;
        }
        let mut out = [0usize; N];
        for (o, c) in out.iter_mut().zip(b.chunks_exact(8)) {
            *o = u64::from_le_bytes(c.try_into().unwrap_or_default()) as usize;
        }
        Some(out)
    }

    /// The word at `at` + `offset`, read the same way.
    fn read(at: usize, offset: usize) -> Option<usize> {
        words::<1>(at.checked_add(offset)?).map(|w| w[0])
    }

    /// The script thread running on this one: in the title's own thread storage
    /// at +0x1478, an object with its class's functions in the title. Which
    /// place of the thread's table is the title's is found by trying: what is in
    /// the others, or after the table's end, can be anything.
    fn script_thread() -> Option<usize> {
        static SLOT: AtomicUsize = AtomicUsize::new(usize::MAX);
        let slots: usize;
        // SAFETY: the thread's own table of thread storage, as Windows keeps it.
        unsafe {
            std::arch::asm!("mov {}, gs:[0x58]", out(reg) slots, options(nostack, readonly, preserves_flags))
        };
        let at = |slot: usize| -> Option<usize> {
            let thread = read(read(slots, slot * 8)?, 0x1478)?;
            let functions = read(thread, 0)?;
            (crate::pool::in_title(functions) && crate::pool::in_title(read(functions, 0x20)?))
                .then_some(thread)
        };
        match SLOT.load(Ordering::Relaxed) {
            usize::MAX => (0..128).find_map(|slot| {
                let thread = at(slot)?;
                SLOT.store(slot, Ordering::Relaxed);
                Some(thread)
            }),
            slot => at(slot),
        }
    }

    /// Who calls the native this runs in; empty if it can't be told.
    pub(super) fn callers() -> Vec<Caller> {
        #[cfg(test)]
        if let Some(as_if) = tests::AS_IF.with(|c| c.borrow().clone()) {
            return as_if;
        }
        script_thread().and_then(frames).unwrap_or_default()
    }

    /// The frames of a script thread: the first, the current and the end of
    /// their table at +0x40, +0x48 and +0x58, the script's stack at +0x80 to
    /// +0x88. Each frame: where the script is, its program and its locals.
    fn frames(thread: usize) -> Option<Vec<Caller>> {
        let t = words::<20>(thread)?;
        let (first, mut frame, end) = (t[8], t[9], t[11]);
        let stack = t[16]..t[17];
        if first == 0
            || frame < first
            || frame >= end
            || end - frame < FRAME
            || (frame - first) % FRAME != 0
        {
            return None;
        }
        let mut out = Vec::new();
        for _ in 0..DEEPEST {
            let [at, program, locals] = words::<3>(frame)?;
            let mut c = Caller::default();
            if let Some(name) = read(program, 0x10) {
                c.program = name as u32;
                c.at = at.wrapping_sub(read(program, 0xE8).unwrap_or(0));
            }
            // The object whose method it is: its class, and its first words.
            if stack.contains(&locals)
                && let Some(object) = read(locals, 0)
                && let Some([class, fields]) = words::<2>(object)
                && let Some(name) = read(class, 0x18)
            {
                c.class = name as u32;
                c.words = [fields as u32, (fields >> 32) as u32];
            }
            out.push(c);
            if frame == first {
                break;
            }
            frame -= FRAME;
        }
        Some(out)
    }

    fn stack(callers: &[Caller]) -> String {
        let list: Vec<String> = callers
            .iter()
            .take(8)
            .map(|c| {
                format!(
                    "{:08x}+{:x} of {:08x} [{:08x} {:08x}]",
                    c.program, c.at, c.class, c.words[0], c.words[1]
                )
            })
            .collect();
        list.join(" < ")
    }

    // ---- the entries ------------------------------------------------------------

    fn entry(base: usize, native: &Native) -> Result<Entry, String> {
        let mut code = [0u8; WITHIN];
        if !crate::pool::copy(base + native.rva, &mut code) {
            return Err(format!("{}: not readable", native.what));
        }
        if !code.windows(8).any(|w| w == native.hash.to_le_bytes()) {
            return Err(format!("{}: not where this build has it", native.what));
        }
        let moved = entry_hook::head(&code[..32]).ok_or_else(|| {
            format!(
                "{}: its entry can't move: {:02X?}",
                native.what,
                &code[..16]
            )
        })?;
        // As long as the mod is there: a few bytes for each native, once.
        let bytes: &'static [u8] = Box::leak(code[..moved.max(8)].to_vec().into_boxed_slice());
        Ok(Entry {
            what: native.what,
            rva: native.rva,
            bytes,
            moved,
        })
    }

    fn hook() -> Result<(), String> {
        let base = crate::pool::title().ok_or("not the build of the game this is for")?;
        let mut done = Vec::new();
        for (i, native) in NATIVES.iter().enumerate() {
            let one = || -> Result<(), String> {
                let entry = entry(base, native)?;
                let ready = entry_hook::prepare(base, &[(&entry, ONS[i] as *const () as usize)])?;
                TRAMPOLINES[i].store(
                    *ready.trampolines.first().ok_or("no trampoline")?,
                    Ordering::Release,
                );
                UNDO.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(entry_hook::commit(ready)?);
                Ok(())
            };
            match one() {
                Ok(()) => done.push(native.what),
                Err(why) if native.needed => {
                    undo();
                    return Err(why);
                }
                Err(why) => note(format!("not watched: {why}")),
            }
        }
        HOOKED.store(true, Ordering::Release);
        note(format!("watched: {}", done.join(", ")));
        Ok(())
    }

    fn undo() {
        let hooked = std::mem::take(&mut *UNDO.lock().unwrap_or_else(|e| e.into_inner()));
        for h in &hooked {
            entry_hook::restore_entries(h);
        }
        if !hooked.is_empty() {
            // Calls already in ours finish in code of ours.
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }

    /// The natives watched, from the first `atm.takeover` that finds them on.
    pub(super) fn start() -> Result<(), String> {
        let mut tried = TRIED.lock().unwrap_or_else(|e| e.into_inner());
        if !matches!(*tried, Some(Ok(()))) {
            *tried = Some(hook());
        }
        tried.clone().unwrap_or(Ok(()))
    }

    pub(super) fn stop() {
        if HOOKED.swap(false, Ordering::AcqRel) {
            undo();
        }
    }

    pub(super) fn status() -> String {
        match &*TRIED.lock().unwrap_or_else(|e| e.into_inner()) {
            None => "not watched yet".into(),
            Some(Ok(())) => "watched".into(),
            Some(Err(why)) => format!("not watched: {why}"),
        }
    }

    /// The way through the changed entries, on handlers built as the title's
    /// are: the same first instructions, the look at the argument count, their
    /// own hash for the error.
    #[cfg(test)]
    mod tests {
        use super::*;
        use std::cell::RefCell;

        thread_local! {
            /// The callers a test stands in for.
            pub(super) static AS_IF: RefCell<Option<Vec<Caller>>> = const { RefCell::new(None) };
        }

        /// As the game's log had them (2026-12-23): the helper that makes the
        /// target, and the ATM's controller that asks for it.
        fn an_atm() -> Vec<Caller> {
            vec![
                Caller {
                    program: 0x08D1_7348,
                    at: 0x51_5211,
                    class: 0x7C66_D4A4,
                    words: [0, 0],
                },
                Caller {
                    program: 0x17CA_1D94,
                    at: 0x25_0AB3,
                    class: 0x5B70_DEA0,
                    words: [1, NAME],
                },
            ]
        }

        /// The phone asks the same helper, in the same script.
        fn a_phone() -> Vec<Caller> {
            let mut phone = an_atm();
            phone[1].words[1] = crate::game_phone::CHANNEL;
            phone
        }

        /// What a native is called with: its arguments, where its answer goes
        /// and how many arguments there are.
        #[repr(C)]
        struct Cell {
            args: *const u64,
            answer: *mut u64,
            count: i32,
            answers: i32,
        }

        /// A page with `handlers` a kilobyte apart.
        fn title(handlers: &[Vec<u8>]) -> usize {
            let page = entry_hook::page().unwrap();
            for (i, code) in handlers.iter().enumerate() {
                // SAFETY: a fresh page of our own, 1 KiB for each.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        code.as_ptr(),
                        (page + i * 0x400) as *mut u8,
                        code.len(),
                    )
                };
            }
            entry_hook::flush(page, 4096);
            page
        }

        /// A handler that answers its first two arguments' sum, or its own
        /// hash when the argument count is below zero.
        fn handler(hash: u64, start: &[u8], end: &[u8]) -> Vec<u8> {
            let mut code = start.to_vec();
            code.extend([0x83, 0x79, 0x10, 0x00]); // cmp dword ptr [rcx+10h], 0
            code.extend([0x78, 0x13 + end.len() as u8]); // js wrong
            code.extend([0x48, 0x8B, 0x01]); // mov rax, [rcx]
            code.extend([0x8B, 0x10]); // mov edx, [rax]
            code.extend([0x03, 0x50, 0x08]); // add edx, [rax+8]
            code.extend([0x48, 0x8B, 0x41, 0x08]); // mov rax, [rcx+8]
            code.extend([0x48, 0x63, 0xD2]); // movsxd rdx, edx
            code.extend([0x48, 0x89, 0x10]); // mov [rax], rdx
            code.extend(end);
            code.push(0xC3); // ret
            code.extend([0x48, 0xBA]); // wrong: mov rdx, hash
            code.extend(hash.to_le_bytes());
            code.extend([0x48, 0x8B, 0x41, 0x08]); // mov rax, [rcx+8]
            code.extend([0x48, 0x89, 0x10]); // mov [rax], rdx
            code.extend(end);
            code.push(0xC3);
            code
        }

        fn call(at: usize, args: &[u64], count: i32) -> u64 {
            let mut answer = 0u64;
            let mut cell = Cell {
                args: args.as_ptr(),
                answer: &mut answer,
                count,
                answers: 0,
            };
            // SAFETY: a handler of the test's own, with what it reads.
            let f: extern "win64" fn(usize, usize) = unsafe { std::mem::transmute(at) };
            f(&raw mut cell as usize, 0);
            answer
        }

        static SEEN: AtomicUsize = AtomicUsize::new(0);
        static THROUGH: AtomicUsize = AtomicUsize::new(0);
        extern "win64" fn counted(cell: usize, ctx: usize) {
            SEEN.fetch_add(1, Ordering::AcqRel);
            // SAFETY: the trampoline of the handler under test.
            let go: extern "win64" fn(usize, usize) =
                unsafe { std::mem::transmute(THROUGH.load(Ordering::Acquire)) };
            go(cell, ctx);
        }

        /// The starts handlers of this build have, and one without a push,
        /// where the look at the argument count moves too.
        #[test]
        fn a_handler_works_through_its_moved_entry_and_comes_back_whole() {
            let hash = 0x1C97_BB4B_5767_1734;
            for (start, end, moved) in [
                (
                    &[0x56u8, 0x48, 0x83, 0xEC, 0x20][..],
                    &[0x48u8, 0x83, 0xC4, 0x20, 0x5E][..],
                    5,
                ),
                (
                    &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x28],
                    &[0x48, 0x83, 0xC4, 0x28, 0x5F, 0x5E],
                    6,
                ),
                (&[0x48, 0x83, 0xEC, 0x28], &[0x48, 0x83, 0xC4, 0x28], 8),
            ] {
                let page = title(&[handler(hash, start, end)]);
                let native = Native {
                    what: "test",
                    hash,
                    rva: 0,
                    needed: true,
                };
                assert_eq!(call(page, &[1024, 768], 2), 1792);
                assert_eq!(call(page, &[1024, 768], -1), hash);
                let e = entry(page, &native).unwrap();
                assert_eq!(e.moved, moved, "{start:02X?}");
                let ready =
                    entry_hook::prepare(page, &[(&e, counted as *const () as usize)]).unwrap();
                THROUGH.store(ready.trampolines[0], Ordering::Release);
                let hooked = entry_hook::commit(ready).unwrap();
                let before = SEEN.load(Ordering::Acquire);
                assert_eq!(
                    call(page, &[640, 480], 2),
                    1120,
                    "the title's code runs as before"
                );
                assert_eq!(
                    call(page, &[640, 480], -1),
                    hash,
                    "and branches as before: a jump keeps the flags"
                );
                assert_eq!(SEEN.load(Ordering::Acquire), before + 2);
                entry_hook::restore_entries(&hooked);
                assert_eq!(call(page, &[3, 4], 2), 7);
                assert_eq!(SEEN.load(Ordering::Acquire), before + 2, "ours no longer");
                let wrong = Native {
                    hash: hash + 1,
                    ..native
                };
                assert!(
                    entry(page, &wrong).is_err_and(|e| e.contains("not where this build has it"))
                );
            }
        }

        /// The table of thread storage is short, and what follows it is not
        /// ours: every place is tried, none may fault.
        #[test]
        fn a_thread_that_runs_no_script_has_no_callers() {
            assert_eq!(callers(), Vec::new());
            assert_eq!(read(usize::MAX - 2, 8), None);
            assert_eq!(read(usize::MAX - 2, 0), None);
            assert_eq!(read(0, 0x18), None);
            assert_eq!(words::<20>(0x7FFF_FFFF_0000), None);
            let here = [7usize, 9];
            assert_eq!(words::<2>(here.as_ptr() as usize), Some(here));
            assert_eq!(read(here.as_ptr() as usize, 8), Some(9));
        }

        /// A script thread laid out as the title's, with the callers the game's
        /// log had.
        #[test]
        fn the_atms_controller_is_found_among_the_callers() {
            let mut code = vec![0u8; 0x1000];
            let program = |name: u32, code: *mut u8| {
                let mut p = vec![0u64; 0x20];
                p[2] = u64::from(name) | 0xAAAA_AAAA_0000_0000;
                p[0xE8 / 8] = code as u64;
                p
            };
            let class = |name: u32| [0u64, 0, 0, u64::from(name) | 0xBBBB_BBBB_0000_0000];
            let wanted = an_atm();
            let programs = [&wanted[1], &wanted[0]].map(|c| program(c.program, code.as_mut_ptr()));
            let classes = [&wanted[1], &wanted[0]].map(|c| class(c.class));
            let objects = [
                [classes[0].as_ptr() as u64, u64::from(NAME) << 32 | 1],
                [classes[1].as_ptr() as u64, 0],
            ];
            let stack = [
                0u64,
                objects[0].as_ptr() as u64,
                0,
                objects[1].as_ptr() as u64,
                0,
            ];
            let mut table = vec![0u64; 7 * 4];
            for (i, local) in [1usize, 3].into_iter().enumerate() {
                let at = [&wanted[1], &wanted[0]][i].at;
                table[i * 7] = (code.as_ptr() as usize + at) as u64;
                table[i * 7 + 1] = programs[i].as_ptr() as u64;
                table[i * 7 + 2] = &raw const stack[local] as u64;
            }
            let mut thread = [0u64; 20];
            thread[8] = table.as_ptr() as u64;
            thread[9] = table[7..].as_ptr() as u64;
            thread[11] = table[21..].as_ptr() as u64;
            thread[16] = stack.as_ptr() as u64;
            thread[17] = stack.as_ptr() as u64 + 40;
            let found = frames(thread.as_ptr() as usize).unwrap();
            assert_eq!(found, wanted);
            assert!(by_an_atm(&found) && !by_an_atm(&found[..1]));
            assert_eq!(
                super::stack(&found),
                "08d17348+515211 of 7c66d4a4 [00000000 00000000] < \
                 17ca1d94+250ab3 of 5b70dea0 [00000001 81b00dfb]"
            );
            // Out of its table, or between two frames: no script thread.
            thread[9] += 8;
            assert_eq!(frames(thread.as_ptr() as usize), None);
            thread[9] = thread[11];
            assert_eq!(frames(thread.as_ptr() as usize), None);
        }

        /// Visits as the title's script makes them: the controller asks for a
        /// target, puts it on the machine, and lets go of it as the player leaves.
        #[test]
        fn a_target_is_the_atms_from_its_asking_to_its_end() {
            let _alone = crate::atm_screen::tests::alone();
            let start = &[0x56u8, 0x57, 0x48, 0x83, 0xEC, 0x28][..];
            let end = &[0x48u8, 0x83, 0xC4, 0x28, 0x5F, 0x5E][..];
            let page = title(&[
                handler(NATIVES[ALLOCATE].hash, start, end),
                handler(NATIVES[FREE].hash, start, end),
                handler(NATIVES[PUT].hash, start, end),
            ]);
            let mut undo = Vec::new();
            for i in [ALLOCATE, FREE, PUT] {
                let rva = i * 0x400;
                let e = entry(page, &Native { rva, ..NATIVES[i] }).unwrap();
                let ready =
                    entry_hook::prepare(page, &[(&e, ONS[i] as *const () as usize)]).unwrap();
                TRAMPOLINES[i].store(ready.trampolines[0], Ordering::Release);
                undo.push(entry_hook::commit(ready).unwrap());
            }
            let allocate = || call(page, &[1024, 1024, 28, 0], 4) as u32 as i32;
            let free = |id: i32| call(page + 0x400, &[id as u64, 0], 1);
            // As the game's log had it, the rest of the last cell included.
            let put = |low: u64, id: i32| {
                let id = 0x2_0000_0000 | u64::from(id as u32);
                call(page + 0x800, &[low, 0x0002_007D_6B2B_5C6D, 0, id, 1, 1], 6)
            };
            let as_if = |callers: Vec<Caller>| AS_IF.with(|c| *c.borrow_mut() = Some(callers));
            HOOKED.store(true, Ordering::Release);

            // Nobody has the screens: the game's own ATM, untouched.
            as_if(an_atm());
            assert_eq!(allocate(), 2048);
            assert_eq!(target(), None);

            // A resource has them, its page not there yet.
            *owner() = Some("bank".into());
            HELD.store(true, Ordering::Release);
            arm();
            as_if(a_phone());
            assert_eq!(allocate(), 2048);
            assert_eq!(target(), None, "the phone's screen");
            as_if(Vec::new());
            assert_eq!(allocate(), 2048);
            assert_eq!(target(), None, "nobody can tell whose");

            as_if(an_atm());
            let mut last = 0;
            for visit in 1..=3u64 {
                let id = allocate();
                let t = target().expect("the ATM's screen");
                assert_eq!(t.id, id, "the title's own id for it");
                assert!(t.ticket > last, "a new one for each visit");
                last = t.ticket;
                let on = || {
                    let machine = *MACHINE.lock().unwrap();
                    machine.filter(|m| m.0 == t.ticket).map(|m| m.1)
                };
                put(99, id + 1);
                assert_eq!(on(), None, "another target");
                let machine = Guid {
                    low: 0x379F_D1D3_A042_1E65 + visit,
                    high: 0x0002_007D_6B2B_5C6D,
                };
                put(machine.low, id);
                put(88, id);
                assert_eq!(on(), Some(machine), "the first it is put on");
                free(id + 1);
                assert_eq!(target(), Some(t), "another target");
                free(id);
                assert_eq!(target(), None);
                free(id);
            }
            // One begun before the last was let go of takes its place.
            let first = (allocate(), target().unwrap()).1;
            allocate();
            assert!(target().is_some_and(|t| t.ticket > first.ticket));
            // The resource stops: the title's end of it still counts.
            let_go("bank");
            *owner() = None;
            assert!(target().is_some());
            free(2048);
            assert_eq!(target(), None);

            HOOKED.store(false, Ordering::Release);
            for h in &undo {
                entry_hook::restore_entries(h);
            }
            AS_IF.with(|c| *c.borrow_mut() = None);
            let said = std::mem::take(&mut *NOTES.lock().unwrap());
            assert!(
                said.iter()
                    .any(|l| l.contains("1024x1024 (format 28): 08d17348+515211")),
                "{said:?}"
            );
        }
    }
}

fn watch() -> Result<(), String> {
    #[cfg(windows)]
    {
        hooks::start()?;
        if let Err(why) = hands::watch() {
            no_hands(&why);
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err("Windows only".into())
    }
}

/// Before the mod unloads.
pub(crate) fn unhook() {
    HELD.store(false, Ordering::Release);
    let _ = hands::take(0);
    #[cfg(windows)]
    {
        hooks::stop();
        sixm_egui::screen::turn(false);
        if let Some(t) = TARGET.lock().unwrap_or_else(|e| e.into_inner()).take() {
            sixm_egui::screen::gone(t.ticket);
        }
    }
}

// ---- each tick ----------------------------------------------------------------------

/// The player at an ATM, by the target its script asked for.
#[derive(Default)]
struct Visit {
    /// The ticket of the target in use, 0 while none is, and since when.
    open: u64,
    since: u64,
    /// One that is over for us, though the title may still have it.
    over: u64,
    /// One that was said not to show the page.
    missed: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Turn {
    Opened,
    Closed,
    Missed,
}

impl Visit {
    /// One look: `shown`: the glass has our texture; `far`: the player is not
    /// where they were when `target` was asked for.
    fn step(&mut self, now: u64, target: Option<Target>, shown: bool, far: bool) -> Option<Turn> {
        if self.open != 0 {
            if !far && target.is_some_and(|t| t.ticket == self.open) {
                return None;
            }
            self.over = std::mem::take(&mut self.open);
            return Some(Turn::Closed);
        }
        let t = target.filter(|t| !far && t.ticket != self.over)?;
        if shown {
            (self.open, self.since) = (t.ticket, now);
            return Some(Turn::Opened);
        }
        if self.missed != t.ticket && now.saturating_sub(t.at) >= MISSED {
            self.missed = t.ticket;
            return Some(Turn::Missed);
        }
        None
    }
}

/// Where the player uses an ATM, and since when they are away from there.
#[derive(Default)]
struct Place {
    /// The target it is of, and when that was first looked at.
    ticket: u64,
    since: u64,
    at: [f32; 3],
    away: Option<u64>,
}

impl Place {
    /// Whether the player, at `me`, is gone from where they used the ATM whose
    /// target is `ticket`.
    fn left(&mut self, now: u64, ticket: u64, me: Option<[f32; 3]>) -> bool {
        let Some(me) = me else { return false };
        if ticket != self.ticket {
            (self.ticket, self.since) = (ticket, now);
        }
        if now.saturating_sub(self.since) < SETTLED {
            self.at = me;
        }
        if crate::map_parts::dist(me, self.at) <= FAR {
            self.away = None;
            return false;
        }
        now.saturating_sub(*self.away.get_or_insert(now)) >= 500
    }
}

/// What the player can press on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    Up,
    Down,
    Left,
    Right,
    Select,
    Erase,
    Back,
    Digit(u8),
}

impl Key {
    const ALL: [Key; 17] = [
        Key::Up,
        Key::Down,
        Key::Left,
        Key::Right,
        Key::Select,
        Key::Erase,
        Key::Back,
        Key::Digit(0),
        Key::Digit(1),
        Key::Digit(2),
        Key::Digit(3),
        Key::Digit(4),
        Key::Digit(5),
        Key::Digit(6),
        Key::Digit(7),
        Key::Digit(8),
        Key::Digit(9),
    ];

    fn name(self) -> String {
        match self {
            Key::Up => "up".into(),
            Key::Down => "down".into(),
            Key::Left => "left".into(),
            Key::Right => "right".into(),
            Key::Select => "select".into(),
            Key::Erase => "erase".into(),
            Key::Back => "back".into(),
            Key::Digit(d) => d.to_string(),
        }
    }

    /// Its keys on the keyboard. The game's prompts name the runner's own for A
    /// and B (Shift and R, seen on Vodka); another key they are on comes by the
    /// title's pad ([`GAME`]).
    fn keyboard(self) -> Vec<u32> {
        match self {
            Key::Up => vec![vk::UP, vk::key('W')],
            Key::Down => vec![vk::DOWN, vk::key('S')],
            Key::Left => vec![vk::LEFT, vk::key('A')],
            Key::Right => vec![vk::RIGHT, vk::key('D')],
            Key::Select => vec![vk::ENTER, vk::SPACE, vk::key('E'), 0x10, 0xA0, 0xA1],
            Key::Erase => vec![vk::BACK, vk::DELETE],
            Key::Back => vec![vk::key('R')],
            Key::Digit(d) => vec![0x30 + u32::from(d), 0x60 + u32::from(d)],
        }
    }

    fn pad(self) -> u32 {
        match self {
            Key::Up => pad::UP,
            Key::Down => pad::DOWN,
            Key::Left => pad::LEFT,
            Key::Right => pad::RIGHT,
            Key::Select => pad::A,
            Key::Erase => pad::X,
            Key::Back => pad::B,
            Key::Digit(_) => 0,
        }
    }

    /// Whether it goes on while held.
    fn repeats(self) -> bool {
        !matches!(self, Key::Select | Key::Back | Key::Digit(_))
    }
}

/// The keyboard, the pad and the title's own reading of either all tell of one
/// press, a frame or two apart: it counts once.
#[derive(Default)]
struct Keys {
    /// The last press that counted of each key, and where it was seen.
    last: Vec<(Key, u64, u8)>,
    held: Option<(Key, u64)>,
}

/// A press seen by two readers this close together is one.
const SAME: u64 = 150;
const HOLD: u64 = 420;
const REPEAT: u64 = 110;

impl Keys {
    /// `key` went down as `reader` (one bit) sees it: whether it counts.
    fn press(&mut self, key: Key, reader: u8, now: u64) -> bool {
        if let Some(l) = self.last.iter_mut().find(|l| l.0 == key) {
            if now.saturating_sub(l.1) < SAME && l.2 & reader == 0 {
                l.2 |= reader;
                return false;
            }
            (l.1, l.2) = (now, reader);
        } else {
            self.last.push((key, now, reader));
        }
        self.held = key.repeats().then_some((key, now + HOLD));
        true
    }

    /// The key that repeats now, while `down` says it is held.
    fn repeat(&mut self, now: u64, down: impl Fn(Key) -> bool) -> Option<Key> {
        let (key, next) = self.held?;
        if !down(key) {
            self.held = None;
            return None;
        }
        if now < next {
            return None;
        }
        self.held = Some((key, now + REPEAT));
        Some(key)
    }
}

const KEYBOARD: u8 = 1;
const PAD: u8 = 2;
/// The title's reading of its pad, before the page's buttons are taken out.
const GAME: u8 = 4;

/// The title's pad has accept and the button that leaves on keys of the
/// player's own settings: what no other reader knows is told by it.
#[derive(Default)]
struct Title {
    down: u32,
    /// B went down, and nothing says yet which key that was.
    back: Option<u64>,
    /// An erase was typed or held. Backspace may be the title's B as well.
    erased: u64,
}

/// How long a reader of the keys may take to tell what the title's B was.
const TOLD: u64 = 60;

impl Title {
    /// Accept and back, as pressed since the last look. `erasing`: an erase is
    /// typed or held; `known`: another reader has this press of back.
    fn step(&mut self, now: u64, down: u32, erasing: bool, known: bool) -> (bool, bool) {
        let new = down & !std::mem::replace(&mut self.down, down);
        if erasing {
            self.erased = now;
        }
        if new & pad::B != 0 {
            self.back = Some(now);
        }
        if known || self.erased != 0 && now.saturating_sub(self.erased) < 4 * TOLD {
            self.back = None;
        }
        let back = self.back.is_some_and(|at| now.saturating_sub(at) >= TOLD);
        if back {
            self.back = None;
        }
        (new & pad::A != 0, back)
    }
}

#[derive(Default)]
struct Work {
    visit: Visit,
    place: Place,
    keys: Keys,
    title: Title,
    /// The pad's left stick as a direction, at the last look.
    stick: u32,
    /// The buttons that are the page's now.
    taken: u32,
    /// When the way out is asked for again, and how often it was.
    next_leave: u64,
    asked_out: u32,
    /// The visit whose machine was looked at.
    known: u64,
    /// Presses said in the log, who has the keys, and that the title's pad has
    /// the player's accept.
    said: u32,
    keys_with: Option<&'static str>,
    pad_seen: bool,
}

static WORK: Mutex<Option<Work>> = Mutex::new(None);

/// The title's pad can't be changed: its own actions for the page's buttons are
/// switched off instead, each frame.
static NO_HANDS: AtomicBool = AtomicBool::new(false);

fn no_hands(why: &str) {
    if !NO_HANDS.swap(true, Ordering::AcqRel) {
        note(format!(
            "buttons can't be kept from the game's pad ({why}): its own actions for them are switched off instead"
        ));
    }
}

/// Who has the keys now, if not the page on the ATM.
fn elsewhere() -> Option<&'static str> {
    #[cfg(test)]
    if let Some(busy) = tests::BUSY.get() {
        return busy.then_some("a test");
    }
    let claims: [(fn() -> bool, &str); 6] = [
        (crate::console::is_open, "the console"),
        (crate::menu::is_open, "a NextM menu"),
        (crate::nui::captures_game_input, "a page over the game"),
        (crate::resources::holding_input, "a script or its text box"),
        (crate::map_visibility::open, "the game's pause menu or map"),
        (|| !crate::controller::foreground(), "another window"),
    ];
    claims
        .into_iter()
        .find(|(has, _)| has())
        .map(|(_, who)| who)
}

fn whereabouts(m: &Mod) -> Option<[f32; 3]> {
    let at = game::coords(m, game::player_ped(m)?)?;
    Some([at.x, at.y, at.z])
}

pub(crate) fn tick(m: &Mod) {
    let lines = std::mem::take(&mut *NOTES.lock().unwrap_or_else(|e| e.into_inner()));
    for line in lines {
        m.log(&format!("atm: {line}"));
    }
    #[cfg(windows)]
    for line in sixm_egui::screen::take_notes() {
        if LOG.load(Ordering::Acquire) {
            m.log(&format!("atm: {line}"));
        }
    }
    if !HELD.load(Ordering::Acquire) {
        return;
    }
    let mut work = WORK.lock().unwrap_or_else(|e| e.into_inner());
    let w = work.get_or_insert_with(Work::default);
    let now = ms();
    let target = target();
    let shown = target.is_some_and(is_shown);
    let far = target.is_some_and(|t| w.place.left(now, t.ticket, whereabouts(m)));
    match w.visit.step(now, target, shown, far) {
        Some(Turn::Opened) => {
            OPEN.store(true, Ordering::Release);
            note("in use".into());
            tell("atm_open", vec![place(m, w.place.at)]);
        }
        Some(Turn::Closed) => {
            for flag in [&OPEN, &KEEP] {
                flag.store(false, Ordering::Release);
            }
            LEAVE_UNTIL.store(0, Ordering::Release);
            note(format!(
                "left after {} s{}",
                now.saturating_sub(w.visit.since) / 1000,
                if far { ", by walking away" } else { "" }
            ));
            tell("atm_closed", Vec::new());
        }
        Some(Turn::Missed) => {
            note("the page is not on this ATM's glass".into());
            tell("atm_missed", Vec::new());
        }
        None => {}
    }
    let open = w.visit.open != 0;
    let with = if open { elsewhere() } else { None };
    if open && with != w.keys_with && w.said < 40 {
        w.said += 1;
        note(format!("the keys are with {}", with.unwrap_or("the page")));
    }
    w.keys_with = with;
    let busy = with.is_some();
    // Also while somebody else has the keys: what is held as they come back is
    // no press here.
    let pressed = if target.is_some() {
        read_keys(m, w, now)
    } else {
        Vec::new()
    };
    let keep = KEEP.load(Ordering::Acquire);
    hold(m, w, pages(open && !busy, keep));
    if !open {
        return;
    }
    look_at_machine(m, w, now);
    if !busy && now.saturating_sub(w.visit.since) >= FIRST {
        for key in pressed {
            // Without `atm.keep` that button is the game's, which leaves the ATM.
            if key != Key::Back || keep {
                tell("atm_key", vec![json!(key.name())]);
            }
        }
    }
    let until = LEAVE_UNTIL.load(Ordering::Acquire);
    if until == 0 {
        (w.next_leave, w.asked_out) = (0, 0);
    } else if now >= until {
        LEAVE_UNTIL.store(0, Ordering::Release);
        note("the game did not leave the ATM when asked".into());
        tell("atm_stays", Vec::new());
    } else if now >= w.next_leave {
        w.next_leave = now + AGAIN;
        w.asked_out += 1;
        // The player's own way out, pressed for them.
        hands::press(pad::B);
        if NO_HANDS.load(Ordering::Acquire) || w.asked_out > 2 {
            for id in crate::control_actions::button_actions(pad::B) {
                m.call(
                    n::SET_CONTROL_VALUE_NEXT_FRAME,
                    &Args::new().int(0).hash(id).float(1.0),
                );
            }
        }
    }
}

/// The buttons that are the page's: none unless it has the keys now.
fn pages(has_keys: bool, keep: bool) -> u32 {
    match (has_keys, keep) {
        (false, _) => 0,
        (true, false) => PAGES,
        (true, true) => PAGES | pad::B,
    }
}

/// Keeps `buttons` from the game from now on.
fn hold(m: &Mod, w: &mut Work, buttons: u32) {
    if buttons != w.taken {
        w.taken = buttons;
        if let Err(why) = hands::take(buttons) {
            no_hands(&why);
        }
    }
    if buttons != 0 && NO_HANDS.load(Ordering::Acquire) {
        for id in crate::control_actions::button_actions(buttons) {
            m.call(
                n::DISABLE_CONTROL_ACTION,
                &Args::new()
                    .int(crate::control_actions::PLAYER)
                    .int(id as i32)
                    .bool(false),
            );
        }
    }
}

/// The ATM for the script: where it stands and its model if it is one
/// `atm.near` knows, else where the player stands.
fn place(m: &Mod, me: [f32; 3]) -> Json {
    match crate::atm::near(m, FAR) {
        Some(a) => {
            json!({ "x": a.at.x, "y": a.at.y, "z": a.at.z, "model": format!("{:016x}", a.model) })
        }
        None => json!({ "x": me[0], "y": me[1], "z": me[2] }),
    }
}

/// Once a visit: a machine of a kind `atm.near` doesn't know, by the entity its
/// screen was put on. It knows that kind from then on. Where there is no such
/// entity, what stands around goes to the log.
fn look_at_machine(m: &Mod, w: &mut Work, now: u64) {
    let (ticket, me) = (w.visit.open, w.place.at);
    if w.known == ticket {
        return;
    }
    let machine = *MACHINE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, entity)) = machine.filter(|(t, _)| *t == ticket) {
        w.known = ticket;
        let at = game::coords(m, entity).map(|v| [v.x, v.y, v.z]);
        let here = at.is_some_and(|at| crate::map_parts::dist(at, me) <= 2.0 * FAR);
        let model = crate::world::model_of(m, entity).unwrap_or(0);
        let new = here && crate::atm::learn(model);
        note(format!(
            "its screen is on entity {entity}, model {model:016x}, at {at:.1?}{}",
            if new {
                ": a kind of ATM not known before"
            } else {
                ""
            }
        ));
    } else if now.saturating_sub(w.visit.since) >= 2000 {
        w.known = ticket;
        static LOOKED: AtomicU32 = AtomicU32::new(0);
        if crate::atm::near(m, FAR).is_none() && LOOKED.fetch_add(1, Ordering::AcqRel) < 4 {
            let parts = crate::map_parts::near(me, 2.5).unwrap_or_default();
            let around: Vec<String> = crate::map_parts::summary(&parts, me)
                .into_iter()
                .take(12)
                .map(|(model, kind, _, at)| match at {
                    Some((_, d)) => format!("{model:016x} ({kind}, {d:.1} m)"),
                    None => format!("{model:016x} ({kind})"),
                })
                .collect();
            note(format!(
                "an ATM atm.near doesn't find, at {me:.1?}; around it: {}",
                around.join(", ")
            ));
        }
    }
}

/// What the player pressed since the last tick, each press once.
fn read_keys(m: &Mod, w: &mut Work, now: u64) -> Vec<Key> {
    let sample = crate::pad_source::sample(m);
    let stick = sample.map_or(0, |p| crate::controller::stick_bits(p, 0.6));
    let pushed = stick & !std::mem::replace(&mut w.stick, stick);
    let typed = |key: Key| key.keyboard().into_iter().any(|k| m.key_pressed(k));
    let on_pad = |key: Key| {
        key.pad() != 0 && (pushed & key.pad() != 0 || crate::pad_source::pressed(m, key.pad()))
    };
    let (accept, back) = w.title.step(
        now,
        hands::down(),
        typed(Key::Erase) || m.key_down(vk::BACK),
        typed(Key::Back) || on_pad(Key::Back),
    );
    if accept && w.visit.open != 0 && !std::mem::replace(&mut w.pad_seen, true) {
        note("the game's pad has the player's accept too, and it is kept from the game".into());
    }
    let mut out = Vec::new();
    for key in Key::ALL {
        let game = key == Key::Select && accept || key == Key::Back && back;
        for (reader, seen) in [(KEYBOARD, typed(key)), (PAD, on_pad(key)), (GAME, game)] {
            if seen && w.keys.press(key, reader, now) {
                out.push(key);
                // Never a digit: they may be a PIN.
                if w.visit.open != 0 && w.said < 40 && !matches!(key, Key::Digit(_)) {
                    w.said += 1;
                    let by = ["keyboard", "pad", "the game's pad"][reader.ilog2() as usize];
                    note(format!("{} pressed ({by})", key.name()));
                }
            }
        }
    }
    let held = |key: Key| {
        key.keyboard().into_iter().any(|k| m.key_down(k))
            || (sample.map_or(0, |p| p.buttons) | stick) & key.pad() != 0
    };
    out.extend(w.keys.repeat(now, held));
    out
}

/// `mod sixm atm status | log on|off`.
pub(crate) fn command(words: &[&str]) -> Result<String, String> {
    match words {
        [] | ["status"] => {
            let mut out = vec![match owner().as_deref() {
                None => "atm: the game's own screens".into(),
                Some(o) => format!(
                    "atm: {o} has the screens; its page is {}",
                    if PAGE.load(Ordering::Acquire) {
                        "drawn for them"
                    } else {
                        "over the game"
                    }
                ),
            }];
            out.push(match target() {
                None => "at no ATM".into(),
                Some(t) => format!(
                    "at an ATM for {} s: {}, {}",
                    ms().saturating_sub(t.at) / 1000,
                    if is_shown(t) {
                        "its glass is ours"
                    } else {
                        "its glass is the game's"
                    },
                    if in_use() { "in use" } else { "not in use" }
                ),
            });
            out.push(format!(
                "screens asked for so far: {}; buttons are kept from the game {}",
                ASKED.load(Ordering::Acquire),
                if NO_HANDS.load(Ordering::Acquire) {
                    "by its own actions"
                } else {
                    "at its pad"
                }
            ));
            #[cfg(windows)]
            {
                out.push(format!("natives: {}", hooks::status()));
                out.push(sixm_egui::screen::status());
            }
            Ok(out.join("\n"))
        }
        ["log", "on"] => {
            LOG.store(true, Ordering::Release);
            Ok("atm: what is found at an ATM goes to the log".into())
        }
        ["log", "off"] => {
            LOG.store(false, Ordering::Release);
            Ok("atm: no log".into())
        }
        _ => Err("atm: status, log on or log off".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    thread_local! {
        /// Whether the glass has our texture, and whether somebody else has the
        /// keys (none: as it really is).
        pub(super) static GLASS: Cell<bool> = const { Cell::new(false) };
        pub(super) static BUSY: Cell<Option<bool>> = const { Cell::new(None) };
    }

    /// For the tests of what there is only one of.
    pub(super) fn alone() -> std::sync::MutexGuard<'static, ()> {
        static ALONE: Mutex<()> = Mutex::new(());
        ALONE.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A game with a player at a place, a keyboard, and no ATM that
    /// `atm.near` knows.
    mod game_of_a_test {
        use super::*;
        use larp_mod_api::{Api, CommandFn, RawPad, RawRow, ScriptStartFn, TickFn, VERSION};
        use std::ffi::{CStr, c_char, c_void};

        thread_local! {
            pub static AT: Cell<[f32; 3]> = const { Cell::new([-1315.1, -1796.0, 4.0]) };
            pub static DOWN: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
            pub static NEW: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
            pub static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
            pub static CALLS: RefCell<Vec<(u64, u64)>> = const { RefCell::new(Vec::new()) };
        }

        extern "C" fn invoke(hash: u64, args: *const u64, count: u32, out: *mut u64) -> bool {
            // SAFETY: `count` slots in and four out, as `Mod::call` gives them.
            let (args, out) = unsafe {
                (
                    std::slice::from_raw_parts(args, count as usize),
                    std::slice::from_raw_parts_mut(out, 4),
                )
            };
            out.fill(0);
            match hash {
                n::PLAYER_PED_ID => out[..2].copy_from_slice(&[7, 7]),
                n::GET_ENTITY_COORDS => {
                    let v = AT.get();
                    let at = larp_mod_api::Vector3::new(v[0], v[1], v[2]);
                    let slots = Args::new().vector(at);
                    out[..slots.slots().len().min(4)]
                        .copy_from_slice(&slots.slots()[..slots.slots().len().min(4)]);
                }
                _ => CALLS.with_borrow_mut(|c| {
                    c.push((hash, args.get(1).copied().unwrap_or(0)));
                }),
            }
            true
        }
        extern "C" fn log(_: *const c_char, text: *const c_char) {
            // SAFETY: a NUL-ended string.
            let text = unsafe { CStr::from_ptr(text) }
                .to_string_lossy()
                .into_owned();
            LOG.with_borrow_mut(|l| l.push(text));
        }
        extern "C" fn pressed(key: u32) -> bool {
            NEW.with_borrow(|k| k.contains(&key))
        }
        extern "C" fn down(key: u32) -> bool {
            DOWN.with_borrow(|k| k.contains(&key))
        }
        extern "C" fn register(_: TickFn, _: *mut c_void) {}
        extern "C" fn no(_: u32) -> bool {
            false
        }
        extern "C" fn exists(_: u64) -> bool {
            true
        }
        extern "C" fn ticks() -> u64 {
            0
        }
        extern "C" fn command(_: *const c_char, _: CommandFn, _: *mut c_void) {}
        extern "C" fn reply(_: *const c_char) {}
        extern "C" fn panel(_: u32, _: u16, _: *const RawRow, _: u32) -> bool {
            false
        }
        extern "C" fn hide(_: u32) {}
        extern "C" fn notify(_: *const c_char, _: u32) {}
        extern "C" fn toggle(_: bool) {}
        extern "C" fn pad(_: *mut RawPad) -> bool {
            false
        }
        extern "C" fn data() -> *const c_char {
            c"".as_ptr()
        }
        extern "C" fn seconds() -> f64 {
            0.0
        }
        extern "C" fn script(_: ScriptStartFn, _: *mut c_void) {}
        extern "C" fn typed(_: *mut u32, _: u32) -> u32 {
            0
        }
        pub static API: Api = Api {
            size: std::mem::size_of::<Api>() as u32,
            version: VERSION,
            log,
            on_tick: register,
            invoke,
            key_pressed: pressed,
            key_down: down,
            native_exists: exists,
            tick_count: ticks,
            on_command: command,
            reply,
            show_panel: panel,
            hide_panel: hide,
            notify,
            capture_input: toggle,
            pad,
            pad_pressed: no,
            data_dir: data,
            on_unload: register,
            seconds,
            on_script_start: script,
            bare_content: toggle,
            want_text: toggle,
            typed,
        };
    }

    /// The visit that went wrong on 2026-12-23, as it goes now: a machine of a
    /// kind `atm.near` doesn't know, from the script's asking for its screen to
    /// the player's leaving, tick by tick, with what the resource hears.
    #[test]
    fn a_whole_visit_at_a_machine_nobody_knows() {
        use game_of_a_test::{API, AT, CALLS, DOWN, LOG as SAID, NEW};
        let _alone = alone();
        let m = Mod::new(&API, "atm-visit").unwrap();
        let heard = |down: &[u32], new: &[u32], title: u32| -> Vec<String> {
            DOWN.with_borrow_mut(|k| *k = down.to_vec());
            NEW.with_borrow_mut(|k| *k = new.to_vec());
            hands::DOWN.set(title);
            tick(&m);
            take_events().map_or(Vec::new(), |(to, events)| {
                assert_eq!(to, "bank");
                let said = |e: Event| match e.args.first() {
                    Some(Json::String(key)) => format!("{} {key}", e.name),
                    _ => e.name.to_owned(),
                };
                events.into_iter().map(said).collect()
            })
        };
        let none: Vec<String> = Vec::new();
        const SHIFT: u32 = 0xA0;
        const R: u32 = b'R' as u32;
        BUSY.set(Some(false));
        *owner() = Some("bank".into());
        HELD.store(true, Ordering::Release);
        *WORK.lock().unwrap() = None;
        assert_eq!(heard(&[], &[], 0), none, "nobody at an ATM");

        // Asked for with E still held; two frames later the glass is ours.
        let e = [u32::from(b'E')];
        let ask = |ticket| {
            *TARGET.lock().unwrap() = Some(Target {
                id: 32767,
                ticket,
                at: ms(),
            });
        };
        ask(901);
        assert_eq!(heard(&e, &e, pad::RIGHT), none);
        assert_eq!((in_use(), hands::TAKEN.get()), (false, 0));
        GLASS.set(true);
        DOWN.with_borrow_mut(|k| *k = e.to_vec());
        NEW.with_borrow_mut(Vec::clear);
        tick(&m);
        let (_, events) = take_events().expect("the bank hears of it");
        assert_eq!(events[0].name, "atm_open");
        let place = &events[0].args[0];
        assert!(
            (place["x"].as_f64().unwrap() + 1315.1).abs() < 0.01,
            "{place}"
        );
        assert!(place.get("model").is_none(), "no ATM atm.near knows");
        assert!(in_use() && covers("inventory") && !covers("bank"));
        assert!(used_by("bank") && !used_by("inventory"));
        assert_eq!(
            hands::TAKEN.get(),
            PAGES,
            "at once, before a key can do harm"
        );
        // Still the press that brought them here (a first tick takes its time).
        WORK.lock().unwrap().as_mut().unwrap().visit.since = ms();
        assert_eq!(heard(&[SHIFT], &[SHIFT], pad::A), none);
        assert_eq!(heard(&[], &[], 0), none);
        std::thread::sleep(std::time::Duration::from_millis(FIRST + 20));

        // Shift is the game's Select, seen here and by the title's pad: once.
        assert_eq!(heard(&[SHIFT], &[SHIFT], 0), ["atm_key select"]);
        assert_eq!(heard(&[SHIFT], &[], pad::A), none);
        assert_eq!(heard(&[], &[], 0), none);
        assert_eq!(heard(&[], &[vk::DOWN], 0), ["atm_key down"]);
        assert_eq!(heard(&[], &[u32::from(b'4')], 0), ["atm_key 4"]);
        assert_eq!(heard(&[], &[vk::BACK], 0), ["atm_key erase"]);
        // R leaves the machine: the game's, and the page hears nothing.
        assert_eq!(heard(&[R], &[R], pad::B), none);
        assert_eq!(hands::TAKEN.get() & pad::B, 0);
        assert_eq!(heard(&[], &[], 0), none);
        // On a page with a step back it is that.
        assert!(keep("bank", true) && !keep("inventory", false));
        assert_eq!(heard(&[], &[], 0), none);
        assert_eq!(hands::TAKEN.get(), PAGES | pad::B);
        std::thread::sleep(std::time::Duration::from_millis(SAME));
        assert_eq!(heard(&[R], &[R], pad::B), ["atm_key back"]);
        assert_eq!(heard(&[R], &[], pad::B), none);
        assert!(!keep("bank", false));
        assert_eq!(heard(&[], &[], 0), none);
        assert_eq!(hands::TAKEN.get(), PAGES);

        // The chat, a menu or the pause menu is over it: the keys are theirs.
        BUSY.set(Some(true));
        assert_eq!(heard(&[], &[vk::ENTER], 0), none);
        assert_eq!((in_use(), hands::TAKEN.get()), (true, 0));
        BUSY.set(Some(false));
        assert_eq!(heard(&[], &[], 0), none);
        assert_eq!(hands::TAKEN.get(), PAGES);

        // The page's own way out presses the game's button; the target goes.
        assert_eq!(hands::PRESSED.get(), 0);
        assert!(leave("bank") && !leave("inventory"));
        assert_eq!(heard(&[], &[], 0), none);
        assert_eq!(hands::PRESSED.get(), pad::B);
        let native = |hash| CALLS.with_borrow(|c| c.iter().any(|(h, _)| *h == hash));
        assert!(!native(n::SET_CONTROL_VALUE_NEXT_FRAME) && !native(n::DISABLE_CONTROL_ACTION));
        *TARGET.lock().unwrap() = None;
        GLASS.set(false);
        assert_eq!(heard(&[], &[], 0), ["atm_closed"]);
        assert_eq!((in_use(), hands::TAKEN.get()), (false, 0));
        assert!(!keep("bank", true), "nobody is at one");

        // The next one: the game doesn't let go when asked, but the player walks.
        ask(902);
        GLASS.set(true);
        assert_eq!(heard(&[], &[], 0), ["atm_open"]);
        assert!(leave("bank"));
        LEAVE_UNTIL.store(1, Ordering::Release);
        assert_eq!(heard(&[], &[], 0), ["atm_stays"]);
        WORK.lock().unwrap().as_mut().unwrap().place.since = 0;
        std::thread::sleep(std::time::Duration::from_millis(
            SETTLED.saturating_sub(ms()),
        ));
        AT.set([-1305.0, -1796.0, 4.0]);
        assert_eq!(heard(&[], &[], 0), none);
        std::thread::sleep(std::time::Duration::from_millis(520));
        assert_eq!(heard(&[], &[], 0), ["atm_closed"]);
        assert_eq!(hands::TAKEN.get(), 0, "they can run and jump again");
        assert_eq!(heard(&[], &[], 0), none, "and it is not opened anew");

        // The resource restarts while the player uses one: it has it again.
        ask(903);
        assert_eq!(heard(&[], &[], 0), ["atm_open"]);
        let_go("bank");
        assert_eq!((in_use(), hands::TAKEN.get()), (false, 0));
        HELD.store(true, Ordering::Release);
        assert_eq!(heard(&[], &[], 0), ["atm_open"]);

        let_go("bank");
        *owner() = None;
        *TARGET.lock().unwrap() = None;
        GLASS.set(false);
        BUSY.set(None);
        let said = SAID.with_borrow_mut(std::mem::take);
        for wanted in [
            "atm: in use",
            "atm: select pressed (keyboard)",
            "atm: the game's pad has the player's accept too",
            "atm: the keys are with a test",
            "atm: the keys are with the page",
            "by walking away",
        ] {
            assert!(
                said.iter().any(|l| l.contains(wanted)),
                "{wanted}: {said:#?}"
            );
        }
        assert!(
            !said.iter().any(|l| l.contains("4 pressed")),
            "no digits: {said:#?}"
        );
    }

    #[test]
    fn the_controllers_name_is_the_atms() {
        assert_eq!(NAME, crate::script_markers::joaat("atm"));
        let by = |words| {
            [
                Caller::default(),
                Caller {
                    words,
                    ..Default::default()
                },
            ]
        };
        assert!(by_an_atm(&by([1, NAME])));
        assert!(!by_an_atm(&by([1, crate::game_phone::CHANNEL])) && !by_an_atm(&[]));
    }

    fn asked(ticket: u64, at: u64) -> Option<Target> {
        Some(Target {
            id: 32767,
            ticket,
            at,
        })
    }

    /// The visits of the game's log (2026-12-23): the glass is ours two frames
    /// after the script asked, and the target goes as the player leaves.
    #[test]
    fn a_visit_is_the_life_of_its_target() {
        let mut v = Visit::default();
        assert_eq!(v.step(100, None, false, false), None);
        for (ticket, from, to) in [
            (1, 27_692, 40_820),
            (2, 45_520, 56_314),
            (3, 61_804, 99_000),
        ] {
            let t = asked(ticket, from);
            assert_eq!(v.step(from + 16, t, false, false), None);
            assert_eq!(v.step(from + 77, t, true, false), Some(Turn::Opened));
            assert_eq!((v.open, v.since), (ticket, from + 77));
            for now in (from + 100..to).step_by(500) {
                assert_eq!(v.step(now, t, true, false), None);
            }
            assert_eq!(v.step(to + 16, None, false, false), Some(Turn::Closed));
            assert_eq!(v.step(to + 32, None, false, false), None);
        }
    }

    #[test]
    fn one_visit_ends_before_the_next_begins() {
        let mut v = Visit::default();
        assert_eq!(v.step(10, asked(1, 5), true, false), Some(Turn::Opened));
        assert_eq!(v.step(20, asked(2, 15), true, false), Some(Turn::Closed));
        assert_eq!(v.step(30, asked(2, 15), true, false), Some(Turn::Opened));
    }

    #[test]
    fn a_player_who_walks_away_is_not_at_it_whatever_the_title_keeps() {
        let mut v = Visit::default();
        assert_eq!(v.step(10, asked(1, 5), true, false), Some(Turn::Opened));
        assert_eq!(v.step(20, asked(1, 5), true, true), Some(Turn::Closed));
        assert_eq!(
            v.step(30, asked(1, 5), true, false),
            None,
            "back beside it: that target is over"
        );
        assert_eq!(v.step(40, asked(2, 35), true, false), Some(Turn::Opened));

        let mut p = Place::default();
        let at = |x: f32| Some([-1315.1 + x, -1796.0, 4.0]);
        assert!(!p.left(1_000, 1, at(-5.0)) && !p.left(1_900, 1, at(0.0)));
        assert!(!p.left(4_900, 1, at(0.0)), "brought to the machine");
        let from = 1_000 + SETTLED;
        assert!(!p.left(from, 1, at(1.5)), "a step aside");
        assert!(!p.left(from + 100, 1, at(4.0)) && !p.left(from + 500, 1, at(4.5)));
        assert!(p.left(from + 600, 1, at(4.5)));
        assert!(!p.left(from + 700, 1, at(0.5)), "back");
        assert!(!p.left(from + 800, 1, at(9.0)) && p.left(from + 1_300, 1, at(9.0)));
        assert!(!p.left(from + 1_400, 2, at(9.0)), "another machine there");
        assert!(!p.left(9_000, 2, None), "no player to ask about");
    }

    #[test]
    fn a_glass_that_stays_the_games_is_told_of_once() {
        let mut v = Visit::default();
        let t = asked(1, 1_000);
        assert_eq!(v.step(1_000 + MISSED - 1, t, false, false), None);
        assert_eq!(v.step(1_000 + MISSED, t, false, false), Some(Turn::Missed));
        assert_eq!(v.step(9_000, t, false, false), None, "once");
        assert_eq!(
            v.step(9_100, t, true, false),
            Some(Turn::Opened),
            "late, but there"
        );
        assert_eq!(v.step(9_200, None, false, false), Some(Turn::Closed));
        assert_eq!(
            v.step(20_000, asked(2, 12_000), false, false),
            Some(Turn::Missed),
            "the next visit"
        );
    }

    #[test]
    fn the_page_has_its_buttons_only_while_it_has_the_keys() {
        assert_eq!(pages(false, true), 0);
        let has = pages(true, false);
        for button in [pad::A, pad::X, pad::UP, pad::DOWN, pad::LEFT, pad::RIGHT] {
            assert_ne!(has & button, 0);
        }
        assert_eq!(has & pad::B, 0, "the way out stays the game's");
        assert_eq!(pages(true, true), has | pad::B, "a step back is the page's");
        assert_eq!(
            has & (pad::MENU | pad::VIEW),
            0,
            "nor is the pause menu shut off"
        );
    }

    #[test]
    fn one_press_counts_once_whoever_sees_it() {
        let mut k = Keys::default();
        assert!(k.press(Key::Select, KEYBOARD, 1_000));
        assert!(
            !k.press(Key::Select, GAME, 1_016),
            "the title's pad, a frame later"
        );
        assert!(k.press(Key::Select, KEYBOARD, 1_100), "pressed again, fast");
        assert!(!k.press(Key::Select, GAME, 1_116));
        assert!(k.press(Key::Down, KEYBOARD, 1_100));
        assert!(
            k.press(Key::Select, GAME, 1_100 + SAME),
            "long after: a press of its own"
        );
    }

    #[test]
    fn a_held_arrow_goes_on() {
        let mut k = Keys::default();
        k.press(Key::Down, KEYBOARD, 1_000);
        let held = |_| true;
        assert_eq!(k.repeat(1_000 + HOLD - 1, held), None);
        assert_eq!(k.repeat(1_000 + HOLD, held), Some(Key::Down));
        assert_eq!(k.repeat(1_000 + HOLD + 50, held), None);
        assert_eq!(k.repeat(1_000 + HOLD + REPEAT, held), Some(Key::Down));
        assert_eq!(k.repeat(9_000, |_| false), None);
        assert_eq!(k.repeat(9_100, held), None, "let go of");
        for once in [Key::Select, Key::Back, Key::Digit(1)] {
            k.press(once, KEYBOARD, 9_200);
            assert_eq!(k.repeat(19_000, held), None, "a choice is made once");
        }
    }

    /// Accept is told at once, whatever key the player has it on. Back waits a
    /// moment: Backspace may be on the same button, and that is an erase.
    #[test]
    fn the_titles_pad_tells_of_keys_no_other_reader_knows() {
        let mut t = Title::default();
        assert_eq!(t.step(1_000, pad::A, false, false), (true, false));
        assert_eq!(t.step(1_016, pad::A, false, false), (false, false), "held");
        assert_eq!(t.step(1_032, 0, false, false), (false, false));
        assert_eq!(t.step(1_048, pad::A | pad::B, false, false), (true, false));
        assert_eq!(t.step(1_048 + TOLD, pad::B, false, false), (false, true));
        assert_eq!(t.step(1_200, pad::B, false, false), (false, false), "once");

        // Backspace, seen by the title first, by us first, or let go of by then.
        let mut t = Title::default();
        assert_eq!(t.step(2_000, pad::B, false, false), (false, false));
        assert_eq!(t.step(2_016, pad::B, true, false), (false, false));
        assert_eq!(t.step(2_100, 0, false, false), (false, false));
        let mut t = Title::default();
        assert_eq!(t.step(3_000, 0, true, false), (false, false));
        assert_eq!(t.step(3_016, pad::B, false, false), (false, false));
        assert_eq!(t.step(3_100, 0, false, false), (false, false));
        assert_eq!(t.step(4_000, pad::B, false, false), (false, false));
        assert_eq!(t.step(4_100, 0, false, false), (false, true), "R, later on");

        // R itself, known from the keyboard: told once, by that reader.
        let mut t = Title::default();
        assert_eq!(t.step(5_000, pad::B, false, true), (false, false));
        assert_eq!(t.step(5_100, pad::B, false, false), (false, false));
    }

    /// The keys of the game's prompts at an ATM (seen on Vodka): Shift, R.
    #[test]
    fn the_keys_the_games_prompts_name_are_the_pages_too() {
        for (key, vk) in [
            (Key::Select, 0xA0),
            (Key::Select, 0x10),
            (Key::Back, vk::key('R')),
        ] {
            assert!(key.keyboard().contains(&vk));
        }
        let all: Vec<u32> = Key::ALL.into_iter().flat_map(Key::keyboard).collect();
        assert!(
            all.iter()
                .enumerate()
                .all(|(i, k)| !all[i + 1..].contains(k)),
            "no key is two"
        );
        assert!(!all.contains(&vk::ESCAPE), "the pause menu's");
    }
}
