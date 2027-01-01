//! A working screen of a thing in the world, shown through a texture of ours
//! (`atm.takeover`: the screen of the game's own ATM).
//!
//! The title allocates a render target for such a screen, draws its own menu
//! into it every frame, and the model samples the target through a shader
//! resource view. Copying into the target does not last (it is drawn again
//! every frame), so, as with the phone's screen (`live`), the view is made on
//! a texture of ours instead: the model shows our page, and the title goes on
//! drawing into its target unseen.
//!
//! The phone's screen is known by its shape. This one is told: [`expect`]
//! right before the title allocates it, with the size and format it asks for.
//! What the device then makes of that size (or inside that very call) is the
//! screen's, until [`gone`]. So is the first target made right after that is
//! only like it ([`alike`]): the phone's script asks for 512x512, say VISE's
//! notes, and the phone's screen was seen to be twice as tall as wide.

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows_core::Interface;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;

use crate::live::{Job, own_texture};

/// Our texture, in pixels: 4:3, as an ATM's glass is.
pub const WIDTH: u32 = 1280;
pub const HEIGHT: u32 = 960;

/// How long after the title asked for a target its texture may still be made
/// (seen in the game: 50 ms), and how long a second one of its size is its too.
const LATE: Duration = Duration::from_secs(5);
const TWO: Duration = Duration::from_millis(500);
/// How soon one that is only like it has to be.
const SOON: Duration = Duration::from_secs(2);
/// A target of the asked size the title made before is taken for this one only
/// when none was made for it by then.
const REUSED_AFTER: Duration = Duration::from_millis(250);
/// Targets followed at once.
const MOST: usize = 8;
/// Notes kept until they are read.
const NOTES: usize = 48;

/// A target the title asked for.
struct Asked {
    ticket: u64,
    width: u32,
    height: u32,
    format: i32,
    /// The thread that asks, and whether it is still inside the title's call.
    thread: u32,
    inside: bool,
    at: Instant,
    /// Textures found for it.
    found: u32,
}

/// A texture of the device's, as far as it matters here.
#[derive(Clone, Copy, Debug)]
struct Seen {
    width: u32,
    height: u32,
    format: i32,
    /// The GPU may write it (a render target, or an unordered access view).
    written: bool,
    /// Just made, rather than looked at again.
    fresh: bool,
    thread: u32,
}

#[derive(Default)]
struct Look {
    asked: Vec<Asked>,
    notes: Vec<String>,
    /// Other targets made while one was looked for (said a few times only).
    others: u32,
}

/// The formats that hold the same bytes: typeless, plain and sRGB.
fn family(format: i32) -> i32 {
    match DXGI_FORMAT(format) {
        DXGI_FORMAT_R8G8B8A8_TYPELESS
        | DXGI_FORMAT_R8G8B8A8_UNORM
        | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => DXGI_FORMAT_R8G8B8A8_TYPELESS.0,
        DXGI_FORMAT_B8G8R8A8_TYPELESS
        | DXGI_FORMAT_B8G8R8A8_UNORM
        | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => DXGI_FORMAT_B8G8R8A8_TYPELESS.0,
        _ => format,
    }
}

/// Whether what was made may be what was asked for in another size: the same
/// kind of format, and a side or the shape the same. The title's own buffers
/// are other formats or the window's size.
fn alike(asked: &Asked, seen: &Seen) -> bool {
    let sizes = 128..=4096;
    let shape = u64::from(asked.width) * u64::from(seen.height)
        == u64::from(asked.height) * u64::from(seen.width);
    family(asked.format) == family(seen.format)
        && sizes.contains(&seen.width)
        && sizes.contains(&seen.height)
        && (asked.width == seen.width || asked.height == seen.height || shape)
}

impl Look {
    /// The allocation `seen` belongs to, if it is a target looked for.
    fn judge(&mut self, seen: Seen, now: Instant) -> Option<u64> {
        self.asked
            .retain(|a| a.inside || now.saturating_duration_since(a.at) < LATE);
        if !seen.written {
            return None;
        }
        let same = |a: &Asked| (a.width, a.height) == (seen.width, seen.height);
        // The newest first: what is made now is for what was asked last.
        let i = if seen.fresh {
            let its =
                |a: &Asked| same(a) && (a.found == 0 || now.saturating_duration_since(a.at) < TWO);
            let here = |a: &Asked| a.inside && a.thread == seen.thread;
            let soon = |a: &Asked| {
                a.found == 0 && now.saturating_duration_since(a.at) < SOON && alike(a, &seen)
            };
            self.asked
                .iter()
                .rposition(its)
                .or_else(|| self.asked.iter().rposition(here))
                .or_else(|| self.asked.iter().rposition(soon))
        } else {
            self.asked.iter().rposition(|a| {
                same(a) && a.found == 0 && now.saturating_duration_since(a.at) >= REUSED_AFTER
            })
        }?;
        self.asked[i].found += 1;
        Some(self.asked[i].ticket)
    }

    fn note(&mut self, line: String) {
        if self.notes.len() < NOTES {
            self.notes.push(line);
        }
    }
}

/// A target of the screen's: its resource (kept referenced, so its address is
/// no other's meanwhile), the allocation it is of, its format and the views of
/// it made on our texture.
struct Target {
    at: AtomicUsize,
    ticket: AtomicU64,
    format: AtomicI32,
    views: AtomicU64,
}

static TARGETS: [Target; MOST] = [const {
    Target {
        at: AtomicUsize::new(0),
        ticket: AtomicU64::new(0),
        format: AtomicI32::new(0),
        views: AtomicU64::new(0),
    }
}; MOST];
static LOOK: Mutex<Look> = Mutex::new(Look {
    asked: Vec::new(),
    notes: Vec::new(),
    others: 0,
});
/// A target is looked for: read by every texture and view the title makes.
static LOOKING: AtomicBool = AtomicBool::new(false);
static ON: AtomicBool = AtomicBool::new(false);
static TICKETS: AtomicU64 = AtomicU64::new(0);
/// Our texture: made once, never let go of (a view may still name it).
static OURS: AtomicUsize = AtomicUsize::new(0);
/// New pixels for it, not yet copied.
static PIXELS: Mutex<Option<Vec<u8>>> = Mutex::new(None);

fn look<R>(f: impl FnOnce(&mut Look) -> R) -> R {
    let mut held = LOOK.lock().unwrap_or_else(|e| e.into_inner());
    let r = f(&mut held);
    LOOKING.store(!held.asked.is_empty(), Ordering::Release);
    r
}

/// On: a screen allocated from now on (after an [`expect`]) shows our texture.
/// Off: the next ones are the title's own again. One that shows ours keeps it
/// until the title lets go of it, and is [`dark`].
pub fn turn(on: bool) {
    ON.store(on, Ordering::Release);
    if !on {
        look(|l| l.asked.clear());
    }
    dark();
}

/// Nothing on the screen: before a page's first picture, and after its last.
pub fn dark() {
    let black = || [0, 0, 0, 255].repeat((WIDTH * HEIGHT) as usize);
    let shown = is_on() || OURS.load(Ordering::Acquire) != 0;
    *PIXELS.lock().unwrap_or_else(|e| e.into_inner()) = shown.then(black);
}

pub fn is_on() -> bool {
    ON.load(Ordering::Acquire)
}

/// The title is about to allocate the screen's target, `width` x `height` in
/// (DXGI) `format`, on this thread. The allocation's ticket, for [`expected`],
/// [`views`] and [`gone`]; 0 while off.
pub fn expect(width: u32, height: u32, format: i32) -> u64 {
    if !is_on() {
        return 0;
    }
    let ticket = TICKETS.fetch_add(1, Ordering::AcqRel) + 1;
    // SAFETY: a plain question about this thread.
    let thread = unsafe { GetCurrentThreadId() };
    look(|l| {
        if l.asked.len() == MOST {
            l.asked.remove(0);
        }
        l.others = 0;
        l.asked.push(Asked {
            ticket,
            width,
            height,
            format,
            thread,
            inside: true,
            at: Instant::now(),
            found: 0,
        });
    });
    ticket
}

/// The title's allocation returned.
pub fn expected(ticket: u64) {
    look(|l| {
        if let Some(a) = l.asked.iter_mut().find(|a| a.ticket == ticket) {
            a.inside = false;
        }
    });
}

/// The title let go of the screen: its targets are no longer ours to show on.
pub fn gone(ticket: u64) {
    if ticket == 0 {
        return;
    }
    look(|l| l.asked.retain(|a| a.ticket != ticket));
    for t in TARGETS
        .iter()
        .filter(|t| t.ticket.load(Ordering::Acquire) == ticket)
    {
        drop_target(t);
    }
}

fn drop_target(t: &Target) {
    let was = t.at.swap(0, Ordering::AcqRel);
    t.ticket.store(0, Ordering::Release);
    t.views.store(0, Ordering::Release);
    if was != 0 {
        // SAFETY: the reference `keep` added.
        unsafe { drop(ID3D12Resource::from_raw(was as *mut c_void)) };
    }
}

/// How many views of the screen were made on our texture: none yet means the
/// title's own menu is what the glass shows.
pub fn views(ticket: u64) -> u64 {
    TARGETS
        .iter()
        .filter(|t| ticket != 0 && t.ticket.load(Ordering::Acquire) == ticket)
        .map(|t| t.views.load(Ordering::Acquire))
        .sum()
}

/// The page's pixels (WIDTH x HEIGHT, RGBA8), copied at the next present.
pub fn set(rgba: Vec<u8>) {
    if rgba.len() == (WIDTH * HEIGHT * 4) as usize && is_on() {
        *PIXELS.lock().unwrap_or_else(|e| e.into_inner()) = Some(rgba);
    }
}

/// What was found since the last call, for the log.
pub fn take_notes() -> Vec<String> {
    look(|l| std::mem::take(&mut l.notes))
}

pub fn status() -> String {
    let targets: Vec<String> = TARGETS
        .iter()
        .filter(|t| t.at.load(Ordering::Acquire) != 0)
        .map(|t| {
            format!(
                "#{} format {} views {}",
                t.ticket.load(Ordering::Acquire),
                t.format.load(Ordering::Acquire),
                t.views.load(Ordering::Acquire)
            )
        })
        .collect();
    format!(
        "screen {}: texture {}, targets: {}",
        if is_on() { "on" } else { "off" },
        if OURS.load(Ordering::Acquire) != 0 {
            "made"
        } else {
            "not yet"
        },
        if targets.is_empty() {
            "none".into()
        } else {
            targets.join("; ")
        }
    )
}

// ---- what the device makes ---------------------------------------------------

/// Whether the GPU may write a texture of these flags.
fn written(flags: D3D12_RESOURCE_FLAGS) -> bool {
    flags.0
        & (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET.0 | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0)
        != 0
}

/// Follows `r` as a target of allocation `ticket`.
fn keep(r: &ID3D12Resource, ticket: u64, seen: Seen) -> bool {
    let raw = r.as_raw() as usize;
    if TARGETS.iter().any(|t| t.at.load(Ordering::Acquire) == raw) {
        return true;
    }
    let Some(t) = TARGETS.iter().find(|t| t.at.load(Ordering::Acquire) == 0) else {
        return false;
    };
    t.ticket.store(ticket, Ordering::Release);
    t.format.store(seen.format, Ordering::Release);
    t.views.store(0, Ordering::Release);
    t.at.store(r.clone().into_raw() as usize, Ordering::Release);
    true
}

/// Looks at texture `r` while a target is looked for; whether it is one.
fn found(r: &ID3D12Resource, d: &D3D12_RESOURCE_DESC, fresh: bool) -> bool {
    if d.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D {
        return false;
    }
    let seen = Seen {
        width: d.Width as u32,
        height: d.Height,
        format: d.Format.0,
        written: written(d.Flags),
        fresh,
        // SAFETY: a plain question about this thread.
        thread: unsafe { GetCurrentThreadId() },
    };
    let now = Instant::now();
    look(|l| {
        let ticket = l.judge(seen, now);
        let said = format!(
            "{}x{} format {} flags {:x}",
            seen.width, seen.height, seen.format, d.Flags.0
        );
        match ticket {
            Some(ticket) => {
                let kept = keep(r, ticket, seen);
                let how = if fresh { "made" } else { "used again" };
                l.note(format!(
                    "screen #{ticket}: its texture {said}, {how}{}",
                    if kept { "" } else { " (no room to follow it)" }
                ));
                kept
            }
            None => {
                if fresh && seen.written && l.others < 12 {
                    l.others += 1;
                    l.note(format!("another target made meanwhile: {said}"));
                }
                false
            }
        }
    })
}

/// A texture the device just made (every one the title makes comes by).
pub(crate) fn made(r: &ID3D12Resource, d: &D3D12_RESOURCE_DESC) {
    if LOOKING.load(Ordering::Acquire) {
        found(r, d, true);
    }
}

// ---- its views ----------------------------------------------------------------

/// The format our texture is read in where the title reads its own in `format`:
/// encoded the same way, so the page's colours come out as the menu's do.
fn read_as(format: i32) -> DXGI_FORMAT {
    match DXGI_FORMAT(format) {
        // Decoded as it is read (sRGB), or linear already (floats).
        DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
        | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
        | DXGI_FORMAT_B8G8R8X8_UNORM_SRGB
        | DXGI_FORMAT_R16G16B16A16_TYPELESS
        | DXGI_FORMAT_R16G16B16A16_FLOAT
        | DXGI_FORMAT_R11G11B10_FLOAT => DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
        _ => DXGI_FORMAT_R8G8B8A8_UNORM,
    }
}

/// Whether `format` says nothing of how it is read.
fn open(format: i32) -> bool {
    matches!(
        DXGI_FORMAT(format),
        DXGI_FORMAT_UNKNOWN
            | DXGI_FORMAT_R8G8B8A8_TYPELESS
            | DXGI_FORMAT_B8G8R8A8_TYPELESS
            | DXGI_FORMAT_B8G8R8X8_TYPELESS
            | DXGI_FORMAT_R10G10B10A2_TYPELESS
    )
}

/// The view the title asks for of a target of `format`, made for our texture
/// (one mip, one slice); none for a kind of view it can't give.
fn on_ours(
    asked: Option<&D3D12_SHADER_RESOURCE_VIEW_DESC>,
    format: i32,
) -> Option<D3D12_SHADER_RESOURCE_VIEW_DESC> {
    let mut d = asked
        .copied()
        .unwrap_or_else(|| D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_UNKNOWN,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: 0x1688,
            ..Default::default()
        });
    d.Format = read_as(if open(d.Format.0) { format } else { d.Format.0 });
    match d.ViewDimension {
        D3D12_SRV_DIMENSION_TEXTURE2D => {
            d.Anonymous.Texture2D = D3D12_TEX2D_SRV {
                MostDetailedMip: 0,
                MipLevels: 1,
                PlaneSlice: 0,
                ResourceMinLODClamp: 0.0,
            };
        }
        D3D12_SRV_DIMENSION_TEXTURE2DARRAY => {
            d.Anonymous.Texture2DArray = D3D12_TEX2D_ARRAY_SRV {
                MostDetailedMip: 0,
                MipLevels: 1,
                FirstArraySlice: 0,
                ArraySize: 1,
                PlaneSlice: 0,
                ResourceMinLODClamp: 0.0,
            };
        }
        _ => return None,
    }
    Some(d)
}

/// The title makes a view of `res`: what to make it of instead, if `res` is a
/// screen's target and our texture is there.
///
/// # Safety
/// `res` and `desc` are the title's own arguments (either may be null).
pub(crate) unsafe fn view(
    res: *mut c_void,
    desc: *const D3D12_SHADER_RESOURCE_VIEW_DESC,
) -> Option<(usize, D3D12_SHADER_RESOURCE_VIEW_DESC)> {
    if res.is_null() || !ON.load(Ordering::Acquire) {
        return None;
    }
    let followed = || {
        TARGETS
            .iter()
            .find(|t| t.at.load(Ordering::Acquire) == res as usize)
    };
    let target = match followed() {
        Some(t) => t,
        None if LOOKING.load(Ordering::Acquire) => {
            // SAFETY: the resource the title makes a view of, alive in this call.
            let r = unsafe { ID3D12Resource::from_raw_borrowed(&res) }?;
            // SAFETY: as above.
            let d = unsafe { r.GetDesc() };
            if !found(r, &d, false) {
                return None;
            }
            followed()?
        }
        None => return None,
    };
    let ours = OURS.load(Ordering::Acquire);
    if ours == 0 {
        look(|l| l.note("a view of the screen came before our texture was made".into()));
        return None;
    }
    // SAFETY: the title's description, if any.
    let asked = (!desc.is_null()).then(|| unsafe { &*desc });
    let Some(d) = on_ours(asked, target.format.load(Ordering::Acquire)) else {
        look(|l| {
            l.note(format!(
                "a view of the screen of kind {} stays the title's",
                asked.map_or(0, |d| d.ViewDimension.0)
            ))
        });
        return None;
    };
    if target.views.fetch_add(1, Ordering::AcqRel) == 0 {
        let ticket = target.ticket.load(Ordering::Acquire);
        look(|l| {
            l.note(format!(
                "screen #{ticket}: shown through our texture (read as format {}, asked {})",
                d.Format.0,
                asked.map_or(0, |d| d.Format.0)
            ))
        });
    }
    Some((ours, d))
}

// ---- our texture --------------------------------------------------------------

/// Whether a present has something to do here.
pub(crate) fn busy() -> bool {
    if OURS.load(Ordering::Acquire) == 0 {
        return is_on();
    }
    PIXELS.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// At a present: our texture, made once.
///
/// # Safety
/// `device` is the presenting queue's.
pub(crate) unsafe fn step(device: &ID3D12Device) -> Result<(), String> {
    if !is_on() || OURS.load(Ordering::Acquire) != 0 {
        return Ok(());
    }
    // SAFETY: as the caller says.
    let ours = unsafe { own_texture(device, WIDTH, HEIGHT) }?;
    OURS.store(ours.into_raw() as usize, Ordering::Release);
    // Black until the page's first picture.
    PIXELS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(|| [0, 0, 0, 255].repeat((WIDTH * HEIGHT) as usize));
    Ok(())
}

/// The page's newest pixels for our texture, once each.
pub(crate) fn job() -> Option<(ID3D12Resource, Job)> {
    let raw = OURS.load(Ordering::Acquire) as *mut c_void;
    // SAFETY: our own texture, never let go of.
    let ours = unsafe { ID3D12Resource::from_raw_borrowed(&raw) }?.clone();
    let rgba = PIXELS.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    Some((
        ours,
        Job {
            width: WIDTH,
            height: HEIGHT,
            rgba,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(ticket: u64, width: u32, height: u32, at: Instant) -> Asked {
        Asked {
            ticket,
            width,
            height,
            format: 28,
            thread: 7,
            inside: false,
            at,
            found: 0,
        }
    }

    fn target(width: u32, height: u32) -> Seen {
        Seen {
            width,
            height,
            format: 28,
            written: true,
            fresh: true,
            thread: 9,
        }
    }

    #[test]
    fn a_target_of_the_asked_size_is_the_screens() {
        let t = Instant::now();
        let mut l = Look {
            asked: vec![asked(1, 1024, 768, t)],
            ..Default::default()
        };
        assert_eq!(l.judge(target(512, 500), t), None);
        assert_eq!(
            l.judge(
                Seen {
                    written: false,
                    ..target(1024, 768)
                },
                t
            ),
            None,
            "a picture, not a target"
        );
        assert_eq!(l.judge(target(1024, 768), t), Some(1));
        assert_eq!(
            l.judge(target(1024, 768), t + TWO / 2),
            Some(1),
            "the title may make two"
        );
        assert_eq!(
            l.judge(target(1024, 768), t + TWO),
            None,
            "it has its own: another's"
        );
        let mut l = Look {
            asked: vec![asked(2, 1024, 768, t)],
            ..Default::default()
        };
        let late = t + LATE - Duration::from_millis(1);
        assert_eq!(l.judge(target(1024, 768), late), Some(2), "a slow one");
        assert_eq!(l.judge(target(1024, 768), t + LATE), None, "too late");
        assert!(l.asked.is_empty());
    }

    #[test]
    fn a_target_made_inside_the_titles_call_is_the_screens_whatever_its_size() {
        let t = Instant::now();
        let mut l = Look {
            asked: vec![Asked {
                inside: true,
                ..asked(3, 1024, 768, t)
            }],
            ..Default::default()
        };
        let other = target(2048, 900);
        assert_eq!(l.judge(other, t), None, "another thread's");
        let own = Seen { thread: 7, ..other };
        assert_eq!(l.judge(own, t), Some(3));
        l.asked[0].inside = false;
        assert_eq!(l.judge(own, t), None);
    }

    /// What is asked for in one size and made in another: the same kind of
    /// format with a side or the shape the same, right after, and only one.
    #[test]
    fn a_target_only_like_the_asked_one_counts_right_after_and_once() {
        let t = Instant::now();
        let look = |w, h| Look {
            asked: vec![asked(1, w, h, t)],
            ..Default::default()
        };
        for (asked, made) in [
            ((512, 512), (512, 1024)),
            ((1024, 768), (2048, 1536)),
            ((1024, 512), (1024, 1024)),
        ] {
            let mut l = look(asked.0, asked.1);
            assert_eq!(l.judge(target(made.0, made.1), t), Some(1), "{made:?}");
            assert_eq!(l.judge(target(made.0, made.1), t), None, "one is enough");
            assert_eq!(
                l.judge(target(asked.0, asked.1), t),
                Some(1),
                "but its very size is it"
            );
        }
        let near = Seen {
            format: 27,
            ..target(512, 1024)
        };
        assert_eq!(
            look(512, 512).judge(near, t),
            Some(1),
            "typeless is the same bytes"
        );
        for not in [
            Seen { format: 10, ..near }, // a lighting buffer
            Seen {
                fresh: false,
                ..near
            }, // one that was there before
            Seen {
                written: false,
                ..near
            },
            target(640, 360),
            target(64, 64),
        ] {
            assert_eq!(look(512, 512).judge(not, t), None, "{not:?}");
        }
        assert_eq!(
            look(512, 512).judge(near, t + SOON),
            None,
            "too late for one only like it"
        );
    }

    #[test]
    fn a_target_used_again_is_taken_only_when_none_was_made() {
        let t = Instant::now();
        let again = Seen {
            fresh: false,
            ..target(1024, 768)
        };
        let mut l = Look {
            asked: vec![asked(1, 1024, 768, t)],
            ..Default::default()
        };
        assert_eq!(
            l.judge(again, t + Duration::from_millis(100)),
            None,
            "one may still be made"
        );
        assert_eq!(l.judge(again, t + REUSED_AFTER), Some(1));
        assert_eq!(l.judge(again, t + REUSED_AFTER), None, "one is enough");
        let mut l = Look {
            asked: vec![asked(1, 1024, 768, t)],
            ..Default::default()
        };
        assert_eq!(l.judge(target(1024, 768), t), Some(1));
        assert_eq!(l.judge(again, t + REUSED_AFTER), None, "one was made");
    }

    #[test]
    fn the_newest_of_two_of_one_size_gets_it() {
        let t = Instant::now();
        let mut l = Look {
            asked: vec![asked(1, 1024, 768, t), asked(2, 1024, 768, t)],
            ..Default::default()
        };
        assert_eq!(l.judge(target(1024, 768), t), Some(2));
    }

    #[test]
    fn views_are_read_as_the_title_reads_its_own() {
        let srgb = DXGI_FORMAT_R8G8B8A8_UNORM_SRGB;
        let mut d = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: srgb,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: 0x1688,
            ..Default::default()
        };
        d.Anonymous.Texture2D = D3D12_TEX2D_SRV {
            MostDetailedMip: 2,
            MipLevels: 5,
            PlaneSlice: 0,
            ResourceMinLODClamp: 1.0,
        };
        let v = on_ours(Some(&d), 27).unwrap();
        assert_eq!(v.Format, srgb);
        // SAFETY: the member the kind of view names.
        let two = unsafe { v.Anonymous.Texture2D };
        assert_eq!(
            (two.MostDetailedMip, two.MipLevels, two.ResourceMinLODClamp),
            (0, 1, 0.0)
        );
        // No description, or one that leaves the format open: the target's.
        assert_eq!(
            on_ours(None, DXGI_FORMAT_R8G8B8A8_TYPELESS.0)
                .unwrap()
                .Format,
            DXGI_FORMAT_R8G8B8A8_UNORM
        );
        assert_eq!(on_ours(None, srgb.0).unwrap().Format, srgb);
        d.Format = DXGI_FORMAT_UNKNOWN;
        assert_eq!(on_ours(Some(&d), srgb.0).unwrap().Format, srgb);
        d.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        assert_eq!(
            on_ours(Some(&d), 87).unwrap().Format,
            DXGI_FORMAT_R8G8B8A8_UNORM
        );
        d.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE3D;
        assert!(on_ours(Some(&d), 28).is_none());
    }
}

/// The whole way on a real device: a target is asked for, made, drawn into and
/// looked at as the title does it, through the device's changed methods, and
/// what a shader then reads is compared. Skipped where there is no D3D12.
#[cfg(test)]
mod device_tests {
    use super::*;
    use std::mem::ManuallyDrop;
    use windows::Win32::Foundation::{HANDLE, RECT};
    use windows::Win32::Graphics::Direct3D::{
        D3D_FEATURE_LEVEL_11_0, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob,
    };
    use windows_core::{HRESULT, PCSTR, s};
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};

    const SHADER: &str = r"
Texture2D image : register(t0);
SamplerState near : register(s0);
struct Out { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; };
Out vs(uint i : SV_VertexID) {
    Out o;
    o.uv = float2(i == 1 ? 2.0 : 0.0, i == 2 ? 2.0 : 0.0);
    o.pos = float4(o.uv.x * 2.0 - 1.0, 1.0 - o.uv.y * 2.0, 0.0, 1.0);
    return o;
}
float4 ps(Out i) : SV_TARGET { return image.Sample(near, i.uv); }
";
    type Compile = unsafe extern "system" fn(
        *const c_void,
        usize,
        PCSTR,
        *const c_void,
        *const c_void,
        PCSTR,
        PCSTR,
        u32,
        u32,
        *mut *mut c_void,
        *mut *mut c_void,
    ) -> HRESULT;

    unsafe fn compile(entry: PCSTR, target: PCSTR) -> Option<ID3DBlob> {
        unsafe {
            let library = LoadLibraryA(c"d3dcompiler_47.dll".as_ptr().cast());
            let found = (!library.is_null())
                .then(|| GetProcAddress(library, c"D3DCompile".as_ptr().cast()))
                .flatten()?;
            let compile: Compile = std::mem::transmute(found);
            let (mut code, mut errors) = (std::ptr::null_mut(), std::ptr::null_mut());
            let hr = compile(
                SHADER.as_ptr().cast(),
                SHADER.len(),
                PCSTR::null(),
                std::ptr::null(),
                std::ptr::null(),
                entry,
                target,
                0,
                0,
                &mut code,
                &mut errors,
            );
            if !errors.is_null() {
                let e = ID3DBlob::from_raw(errors);
                eprintln!(
                    "{}",
                    String::from_utf8_lossy(std::slice::from_raw_parts(
                        e.GetBufferPointer().cast::<u8>(),
                        e.GetBufferSize()
                    ))
                );
            }
            (hr.is_ok() && !code.is_null()).then(|| ID3DBlob::from_raw(code))
        }
    }

    fn code(b: &ID3DBlob) -> D3D12_SHADER_BYTECODE {
        // SAFETY: the blob outlives the pipeline's making.
        unsafe {
            D3D12_SHADER_BYTECODE {
                pShaderBytecode: b.GetBufferPointer(),
                BytecodeLength: b.GetBufferSize(),
            }
        }
    }

    struct Rig {
        device: ID3D12Device,
        queue: ID3D12CommandQueue,
        list: ID3D12GraphicsCommandList,
        allocator: ID3D12CommandAllocator,
        fence: ID3D12Fence,
        value: u64,
        root: ID3D12RootSignature,
        pipeline: ID3D12PipelineState,
        rtvs: ID3D12DescriptorHeap,
        srvs: ID3D12DescriptorHeap,
        rtv: usize,
        srv: usize,
    }

    const OUT: u32 = 64;

    /// A target as the title makes one.
    fn made_on(
        device: &ID3D12Device,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        state: D3D12_RESOURCE_STATES,
    ) -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(width),
            Height: height,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..Default::default()
        };
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: a texture of the test's own.
        unsafe {
            device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                state,
                None,
                &mut made,
            )
        }
        .unwrap();
        made.unwrap()
    }

    impl Rig {
        unsafe fn new() -> Option<Self> {
            unsafe {
                let mut device: Option<ID3D12Device> = None;
                D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device).ok()?;
                let device = device?;
                let queue: ID3D12CommandQueue = device
                    .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default())
                    .ok()?;
                let allocator: ID3D12CommandAllocator = device
                    .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                    .ok()?;
                let list: ID3D12GraphicsCommandList = device
                    .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)
                    .ok()?;
                list.Close().ok()?;
                let range = D3D12_DESCRIPTOR_RANGE {
                    RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
                    NumDescriptors: 1,
                    ..Default::default()
                };
                let parameter = D3D12_ROOT_PARAMETER {
                    ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                    Anonymous: D3D12_ROOT_PARAMETER_0 {
                        DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                            NumDescriptorRanges: 1,
                            pDescriptorRanges: &range,
                        },
                    },
                    ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
                };
                let sampler = D3D12_STATIC_SAMPLER_DESC {
                    Filter: D3D12_FILTER_MIN_MAG_MIP_POINT,
                    AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                    AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                    AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                    MaxLOD: f32::MAX,
                    ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
                    ..Default::default()
                };
                let described = D3D12_ROOT_SIGNATURE_DESC {
                    NumParameters: 1,
                    pParameters: &parameter,
                    NumStaticSamplers: 1,
                    pStaticSamplers: &sampler,
                    ..Default::default()
                };
                let mut blob = None;
                D3D12SerializeRootSignature(
                    &described,
                    D3D_ROOT_SIGNATURE_VERSION_1,
                    &mut blob,
                    None,
                )
                .ok()?;
                let blob = blob?;
                let root: ID3D12RootSignature = device
                    .CreateRootSignature(
                        0,
                        std::slice::from_raw_parts(
                            blob.GetBufferPointer().cast::<u8>(),
                            blob.GetBufferSize(),
                        ),
                    )
                    .ok()?;
                let (vs, ps) = (
                    compile(s!("vs"), s!("vs_5_0"))?,
                    compile(s!("ps"), s!("ps_5_0"))?,
                );
                let mut described = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    VS: code(&vs),
                    PS: code(&ps),
                    SampleMask: u32::MAX,
                    RasterizerState: D3D12_RASTERIZER_DESC {
                        FillMode: D3D12_FILL_MODE_SOLID,
                        CullMode: D3D12_CULL_MODE_NONE,
                        ..Default::default()
                    },
                    PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                    NumRenderTargets: 1,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    ..Default::default()
                };
                described.RTVFormats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
                described.BlendState.RenderTarget[0].RenderTargetWriteMask = 15;
                let pipeline: ID3D12PipelineState =
                    device.CreateGraphicsPipelineState(&described).ok()?;
                let heap = |kind, flags| {
                    device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(
                        &D3D12_DESCRIPTOR_HEAP_DESC {
                            Type: kind,
                            NumDescriptors: 8,
                            Flags: flags,
                            NodeMask: 0,
                        },
                    )
                };
                Some(Rig {
                    fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE).ok()?,
                    rtvs: heap(
                        D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                        D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
                    )
                    .ok()?,
                    srvs: heap(
                        D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                        D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    )
                    .ok()?,
                    rtv: device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV)
                        as usize,
                    srv: device
                        .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
                        as usize,
                    device,
                    queue,
                    list,
                    allocator,
                    value: 0,
                    root,
                    pipeline,
                })
            }
        }

        fn texture(
            &self,
            width: u32,
            height: u32,
            format: DXGI_FORMAT,
            state: D3D12_RESOURCE_STATES,
        ) -> ID3D12Resource {
            made_on(&self.device, width, height, format, state)
        }

        fn run(&mut self, work: impl FnOnce(&Self)) {
            // SAFETY: the list is idle: every run waits for its own end.
            unsafe {
                self.allocator.Reset().unwrap();
                self.list.Reset(&self.allocator, None).unwrap();
                work(self);
                self.list.Close().unwrap();
                self.queue
                    .ExecuteCommandLists(&[Some(self.list.cast::<ID3D12CommandList>().unwrap())]);
                self.value += 1;
                self.queue.Signal(&self.fence, self.value).unwrap();
                self.fence
                    .SetEventOnCompletion(self.value, HANDLE::default())
                    .unwrap();
            }
        }

        fn rtv_at(&self, i: usize) -> D3D12_CPU_DESCRIPTOR_HANDLE {
            // SAFETY: our own heap.
            D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: unsafe { self.rtvs.GetCPUDescriptorHandleForHeapStart() }.ptr + i * self.rtv,
            }
        }

        /// The title draws its menu into `target`: one colour here.
        fn menu(&mut self, target: &ID3D12Resource, format: DXGI_FORMAT, colour: [f32; 4]) {
            let at = self.rtv_at(0);
            let view = D3D12_RENDER_TARGET_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_RTV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            // SAFETY: a target in the render target state, cleared and left for shaders.
            unsafe {
                self.device.CreateRenderTargetView(target, Some(&view), at);
                self.run(|r| {
                    r.list.ClearRenderTargetView(at, &colour, None);
                    r.list.ResourceBarrier(&[barrier(
                        target,
                        D3D12_RESOURCE_STATE_RENDER_TARGET,
                        D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                    )]);
                });
            }
        }

        /// The view the title makes for the model, at place `i`.
        fn look_at(
            &self,
            target: &ID3D12Resource,
            i: usize,
            desc: Option<&D3D12_SHADER_RESOURCE_VIEW_DESC>,
        ) {
            // SAFETY: our own heap.
            unsafe {
                let at = D3D12_CPU_DESCRIPTOR_HANDLE {
                    ptr: self.srvs.GetCPUDescriptorHandleForHeapStart().ptr + i * self.srv,
                };
                self.device
                    .CreateShaderResourceView(target, desc.map(|d| d as *const _), at);
            }
        }

        /// What the model shows of place `i`: OUT x OUT pixels.
        fn shown(&mut self, i: usize) -> Vec<[u8; 4]> {
            let out = self.texture(
                OUT,
                OUT,
                DXGI_FORMAT_R8G8B8A8_UNORM,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            );
            let rtv = self.rtv_at(1);
            let size = u64::from(OUT) * 256 * 2;
            let heap = D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_READBACK,
                ..Default::default()
            };
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: size,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let mut buffer: Option<ID3D12Resource> = None;
            // SAFETY: the test's own objects, waited for before they are read.
            unsafe {
                self.device
                    .CreateCommittedResource(
                        &heap,
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        None,
                        &mut buffer,
                    )
                    .unwrap();
                let buffer = buffer.unwrap();
                self.device.CreateRenderTargetView(&out, None, rtv);
                self.run(|r| {
                    let l = &r.list;
                    l.SetGraphicsRootSignature(&r.root);
                    l.SetPipelineState(&r.pipeline);
                    l.SetDescriptorHeaps(&[Some(r.srvs.clone())]);
                    let start = r.srvs.GetGPUDescriptorHandleForHeapStart();
                    l.SetGraphicsRootDescriptorTable(
                        0,
                        D3D12_GPU_DESCRIPTOR_HANDLE {
                            ptr: start.ptr + (i * r.srv) as u64,
                        },
                    );
                    l.OMSetRenderTargets(1, Some(&rtv), false, None);
                    l.RSSetViewports(&[D3D12_VIEWPORT {
                        Width: OUT as f32,
                        Height: OUT as f32,
                        MaxDepth: 1.0,
                        ..Default::default()
                    }]);
                    l.RSSetScissorRects(&[RECT {
                        left: 0,
                        top: 0,
                        right: OUT as i32,
                        bottom: OUT as i32,
                    }]);
                    l.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                    l.DrawInstanced(3, 1, 0, 0);
                    l.ResourceBarrier(&[barrier(
                        &out,
                        D3D12_RESOURCE_STATE_RENDER_TARGET,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                    )]);
                    let from = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::transmute_copy(&out),
                        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                            SubresourceIndex: 0,
                        },
                    };
                    let to = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::transmute_copy(&buffer),
                        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                            PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                                Offset: 0,
                                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                                    Width: OUT,
                                    Height: OUT,
                                    Depth: 1,
                                    RowPitch: 256,
                                },
                            },
                        },
                    };
                    l.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                });
                let mut mapped = std::ptr::null_mut();
                buffer.Map(0, None, Some(&mut mapped)).unwrap();
                let mut pixels = Vec::new();
                for y in 0..OUT as usize {
                    for x in 0..OUT as usize {
                        pixels.push(
                            (mapped as *const u8)
                                .add(y * 256 + x * 4)
                                .cast::<[u8; 4]>()
                                .read_unaligned(),
                        );
                    }
                }
                buffer.Unmap(0, None);
                pixels
            }
        }

        /// The game presents: what waits is copied.
        fn present(&self) {
            // SAFETY: a queue of the device; the test's own.
            unsafe { crate::live::run(&self.queue) }.unwrap();
        }
    }

    fn barrier(
        r: &ID3D12Resource,
        before: D3D12_RESOURCE_STATES,
        after: D3D12_RESOURCE_STATES,
    ) -> D3D12_RESOURCE_BARRIER {
        D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    // SAFETY: borrowed: the struct is never dropped.
                    pResource: unsafe { std::mem::transmute_copy(r) },
                    Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                    StateBefore: before,
                    StateAfter: after,
                }),
            },
        }
    }

    fn near(a: [u8; 4], b: [u8; 4]) -> bool {
        a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 2)
    }

    /// The page of the test: red grows to the right, green downwards.
    fn page() -> Vec<u8> {
        let mut px = Vec::with_capacity((WIDTH * HEIGHT * 4) as usize);
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                px.extend_from_slice(&[
                    (x * 255 / (WIDTH - 1)) as u8,
                    (y * 255 / (HEIGHT - 1)) as u8,
                    77,
                    255,
                ]);
            }
        }
        px
    }

    #[test]
    fn the_model_shows_our_page_and_the_menu_comes_back() {
        // SAFETY: a device of the test's own.
        let Some(mut rig) = (unsafe { Rig::new() }) else {
            eprintln!("no D3D12 (or no shader compiler) here: skipped");
            return;
        };
        let (unorm, srgb) = (DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM_SRGB);
        let green = [0.0, 1.0, 0.0, 1.0];
        let state = D3D12_RESOURCE_STATE_RENDER_TARGET;
        rig.present(); // the device's methods are changed from here on
        // Off: a screen is the title's own.
        assert_eq!(expect(1024, 768, 28), 0);
        let plain = rig.texture(1024, 768, unorm, state);
        rig.menu(&plain, unorm, green);
        rig.look_at(&plain, 0, None);
        assert!(
            rig.shown(0).iter().all(|&p| near(p, [0, 255, 0, 255])),
            "the title's menu"
        );

        turn(true);
        rig.present();
        let ticket = expect(1024, 768, 28);
        assert_ne!(ticket, 0);
        // The title makes other targets meanwhile, on this thread after its call.
        let screen = rig.texture(1024, 768, DXGI_FORMAT_R8G8B8A8_TYPELESS, state);
        expected(ticket);
        let other = rig.texture(512, 512, unorm, state);
        rig.menu(&screen, unorm, green);
        rig.menu(&other, unorm, [0.0, 0.0, 1.0, 1.0]);
        let mut desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: unorm,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: 0x1688,
            ..Default::default()
        };
        desc.Anonymous.Texture2D = D3D12_TEX2D_SRV {
            MipLevels: 1,
            ..Default::default()
        };
        assert_eq!(views(ticket), 0);
        rig.look_at(&screen, 1, Some(&desc));
        rig.look_at(&other, 2, None);
        assert_eq!(views(ticket), 1);
        assert!(
            rig.shown(1).iter().all(|&p| near(p, [0, 0, 0, 255])),
            "black until the page's first picture"
        );
        assert!(
            rig.shown(2).iter().all(|&p| near(p, [0, 0, 255, 255])),
            "another target is left alone"
        );

        // The page's picture arrives; the title goes on drawing its menu.
        set(page());
        rig.present();
        let ours = |rig: &mut Rig, i: usize, what: &str| {
            let got = rig.shown(i);
            for y in 0..OUT {
                for x in 0..OUT {
                    let (u, v) = ((x as f32 + 0.5) / OUT as f32, (y as f32 + 0.5) / OUT as f32);
                    let want = [(u * 255.0) as u8, (v * 255.0) as u8, 77, 255];
                    let p = got[(y * OUT + x) as usize];
                    assert!(near(p, want), "{what}: at {x},{y}: {p:?}, not {want:?}");
                }
            }
        };
        ours(&mut rig, 1, "the page, whole and upright");
        // A new picture shows without a new view.
        set([200, 10, 30, 255].repeat((WIDTH * HEIGHT) as usize));
        rig.present();
        assert!(rig.shown(1).iter().all(|&p| near(p, [200, 10, 30, 255])));

        // Read as the title reads its own: decoded where its view decodes.
        desc.Format = srgb;
        rig.look_at(&screen, 3, Some(&desc));
        let linear =
            |c: u8| (((f32::from(c) / 255.0 + 0.055) / 1.055).powf(2.4) * 255.0).round() as u8;
        assert!(
            rig.shown(3)
                .iter()
                .all(|&p| near(p, [linear(200), linear(10), linear(30), 255])),
            "{:?}",
            rig.shown(3)[0]
        );
        assert_eq!(views(ticket), 2);

        // The title lets go of the screen: the same target is its own again.
        gone(ticket);
        assert_eq!(views(ticket), 0);
        rig.look_at(
            &screen,
            4,
            None.or(Some(&{
                let mut d = desc;
                d.Format = unorm;
                d
            })),
        );
        assert!(
            rig.shown(4).iter().all(|&p| near(p, [0, 255, 0, 255])),
            "the title's menu again"
        );

        // One the title made before and uses again: ours when it makes no other.
        let ticket = expect(1024, 768, 28);
        expected(ticket);
        std::thread::sleep(REUSED_AFTER);
        desc.Format = unorm;
        rig.look_at(&screen, 5, Some(&desc));
        assert_eq!(views(ticket), 1);
        assert!(rig.shown(5).iter().all(|&p| near(p, [200, 10, 30, 255])));

        // Asked for square, made twice as tall on the title's own drawing
        // thread after its call (as the phone's screen is, it seems).
        let like = expect(512, 512, 28);
        expected(like);
        let device = rig.device.clone();
        let tall = std::thread::spawn(move || made_on(&device, 512, 1024, unorm, state))
            .join()
            .unwrap();
        rig.menu(&tall, unorm, green);
        rig.look_at(&tall, 7, Some(&desc));
        assert_eq!(views(like), 1);
        assert!(
            rig.shown(7).iter().all(|&p| near(p, [200, 10, 30, 255])),
            "the page, though the size is another"
        );
        gone(like);

        // Off: the next view is the title's, and one that is still ours goes dark.
        turn(false);
        rig.present();
        assert!(rig.shown(5).iter().all(|&p| near(p, [0, 0, 0, 255])));
        set(page());
        rig.present();
        assert!(
            rig.shown(5).iter().all(|&p| near(p, [0, 0, 0, 255])),
            "nobody's page"
        );
        rig.look_at(&screen, 6, Some(&desc));
        assert!(rig.shown(6).iter().all(|&p| near(p, [0, 255, 0, 255])));
        gone(ticket);

        // As in the game (2026-12-23): 1024x1024 of format 28, made on another
        // thread 50 ms after the script asked, looked at at once, let go of as
        // the player leaves, and a new one the next time.
        turn(true);
        set([9, 99, 199, 255].repeat((WIDTH * HEIGHT) as usize));
        rig.present();
        for visit in 0..3 {
            let ticket = expect(1024, 1024, 28);
            expected(ticket);
            let device = rig.device.clone();
            let screen = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                made_on(&device, 1024, 1024, unorm, state)
            })
            .join()
            .unwrap();
            rig.menu(&screen, unorm, green);
            rig.look_at(&screen, 1, Some(&desc));
            assert_eq!(views(ticket), 1, "visit {visit}");
            assert!(rig.shown(1).iter().all(|&p| near(p, [9, 99, 199, 255])));
            gone(ticket);
            assert_eq!(views(ticket), 0);
        }
        turn(false);
        let notes = take_notes();
        assert!(
            notes
                .iter()
                .any(|n| n.contains("1024x768") && n.contains("made")),
            "{notes:?}"
        );
        assert!(notes.iter().any(|n| n.contains("used again")), "{notes:?}");
        for n in notes {
            eprintln!("{n}");
        }
    }
}
