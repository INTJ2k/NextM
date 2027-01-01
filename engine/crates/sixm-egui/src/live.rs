//! Pictures of the game kept live: new pixels copied into one of the
//! game's own textures on the queue the frame is presented with, so what the
//! game draws with that texture (a phone screen's picture) changes while it
//! is on screen.
//!
//! The game's texture object is the title's; the D3D12 resource it draws
//! with is found inside it by the resource's vtable (one of our own
//! resources has the same) and its size, then kept. Research: no barriers
//! but the copy's own, the texture's state before the copy is a guess
//! ([`Target::state`]).

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::Mutex;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows_core::{HRESULT, Interface};

/// The newest pixels for each texture object, not yet copied.
pub(crate) struct Job {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Vec<u8>,
}

struct Found {
    resource: Option<ID3D12Resource>,
    why: String,
}

struct Copier {
    queue: usize,
    device: ID3D12Device,
    allocators: Vec<ID3D12CommandAllocator>,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    next: u64,
    done: Vec<u64>,
    uploads: Vec<Option<(ID3D12Resource, u64)>>,
    vtable: usize,
}

// SAFETY: D3D12 objects may be used from any thread; the mutex serialises us.
unsafe impl Send for Copier {}
unsafe impl Send for Found {}

#[derive(Default)]
struct State {
    jobs: HashMap<usize, Job>,
    found: HashMap<usize, Found>,
    tried: HashMap<usize, (u32, std::time::Instant)>,
    copier: Option<Copier>,
    copies: u64,
    barrier: bool,
    error: Option<String>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut held = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(held.get_or_insert_with(State::default))
}

/// New pixels (RGBA8, `width` x `height`) for the texture of the game's
/// texture object `object`; copied at the next present. A newer call before
/// then replaces it.
pub fn set(object: usize, width: u32, height: u32, rgba: Vec<u8>) {
    if object == 0 || rgba.len() != (width * height * 4) as usize {
        return;
    }
    with(|s| {
        s.jobs.insert(
            object,
            Job {
                width,
                height,
                rgba,
            },
        );
    });
}

/// Whether the copy goes between shader-resource and copy states with
/// barriers of its own (true) or leans on the common state's promotion.
pub fn use_barrier(on: bool) {
    with(|s| s.barrier = on);
}

/// A present's copy failed: kept for [`status`].
pub(crate) fn note(e: String) {
    with(|s| s.error = Some(e));
}

/// Forgets the jobs not yet copied (the game's textures stay as last copied;
/// the resources found are kept, they come only once from the device watch).
pub fn clear() {
    with(|s| {
        s.jobs.clear();
    });
}

/// What is known: copies done and each texture's resource or why none.
pub fn status() -> String {
    with(|s| {
        let found: Vec<String> = s
            .found
            .iter()
            .map(|(o, f)| {
                format!(
                    "{o:x}: {}",
                    if f.resource.is_some() {
                        format!("resource found ({})", f.why)
                    } else {
                        f.why.clone()
                    }
                )
            })
            .collect();
        format!(
            "live pictures: {} copies, {} waiting, barriers {}; {}; {}{}",
            s.copies,
            s.jobs.len(),
            if s.barrier { "on" } else { "off" },
            watch_status(),
            found.join("; "),
            s.error
                .as_ref()
                .map(|e| format!("; last error: {e}"))
                .unwrap_or_default()
        )
    })
}

fn readable(at: usize, most: usize) -> bool {
    crate::hook::readable(at, most) >= most
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut usize) -> i32;
    fn GetModuleFileNameW(module: usize, name: *mut u16, size: u32) -> u32;
}

/// The module (DLL base) an address is inside, 0 for none.
fn module_of(at: usize) -> usize {
    let mut m = 0usize;
    // FROM_ADDRESS | UNCHANGED_REFCOUNT
    // SAFETY: only reads the loader's list; `m` is ours.
    if unsafe { GetModuleHandleExW(4 | 2, at as *const u16, &mut m) } == 0 {
        return 0;
    }
    m
}

fn module_name(m: usize) -> String {
    let mut buf = [0u16; 260];
    // SAFETY: buf is ours, size given.
    let n = unsafe { GetModuleFileNameW(m, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    let full = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
    full.rsplit('\\').next().unwrap_or(&full).to_string()
}

/// Inside the game's texture object (and one pointer deeper), a pointer to a
/// D3D12 resource of the texture's size. A candidate is any object whose
/// vtable is in the same DLL as our own resource's (committed, placed and
/// reserved resources are different classes there), asked for
/// ID3D12Resource with QueryInterface.
unsafe fn find(object: usize, vtable: usize, width: u32, height: u32) -> Found {
    let d3d = module_of(vtable);
    let mut seen = 0;
    let mut wrong = Vec::new();
    let mut others: HashMap<usize, u32> = HashMap::new();
    let mut look = |p: usize,
                    seen: &mut usize,
                    wrong: &mut Vec<String>,
                    others: &mut HashMap<usize, u32>|
     -> Option<ID3D12Resource> {
        if p < 0x10000 || p % 8 != 0 || !readable(p, 8) {
            return None;
        }
        // SAFETY: readable, checked above.
        let vt = unsafe { (p as *const usize).read() };
        if vt < 0x10000 || vt % 8 != 0 || !readable(vt, 24) {
            return None;
        }
        let m = module_of(vt);
        if m == 0 {
            return None;
        }
        if m != d3d {
            *others.entry(m).or_default() += 1;
            return None;
        }
        let raw = p as *mut c_void;
        // SAFETY: a COM object of the D3D12 runtime (vtable in its DLL).
        let unknown = unsafe { windows_core::IUnknown::from_raw_borrowed(&raw) }?;
        let r: ID3D12Resource = unknown.cast().ok()?;
        *seen += 1;
        // SAFETY: a D3D12 resource.
        let d = unsafe { r.GetDesc() };
        if d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
            && d.Width as u32 == width
            && d.Height == height
        {
            Some(r)
        } else {
            wrong.push(format!("{}x{} f{}", d.Width, d.Height, d.Format.0));
            None
        }
    };
    if !readable(object, 0x400) {
        return Found {
            resource: None,
            why: "the texture object can't be read".into(),
        };
    }
    for off in (0..0x400).step_by(8) {
        // SAFETY: readable, checked above.
        let p = unsafe { ((object + off) as *const usize).read() };
        if let Some(r) = look(p, &mut seen, &mut wrong, &mut others) {
            return Found {
                resource: Some(r),
                why: format!("at +{off:x}"),
            };
        }
    }
    for off in (0..0x400).step_by(8) {
        // SAFETY: readable, checked above.
        let q = unsafe { ((object + off) as *const usize).read() };
        if q < 0x10000 || q % 8 != 0 || !readable(q, 0x200) {
            continue;
        }
        for off2 in (0..0x200).step_by(8) {
            // SAFETY: readable, checked above.
            let p = unsafe { ((q + off2) as *const usize).read() };
            if let Some(r) = look(p, &mut seen, &mut wrong, &mut others) {
                return Found {
                    resource: Some(r),
                    why: format!("at +{off:x} then +{off2:x}"),
                };
            }
        }
    }
    let mut others: Vec<_> = others.into_iter().collect();
    others.sort_by(|a, b| b.1.cmp(&a.1));
    Found {
        resource: None,
        why: format!(
            "no resource of {width}x{height} in {} ({seen} resources seen: {}; other objects by dll: {})",
            module_name(d3d),
            wrong.join(", "),
            others
                .iter()
                .take(6)
                .map(|(m, n)| format!("{} x{n}", module_name(*m)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn upload(device: &ID3D12Device, size: u64) -> windows_core::Result<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_UPLOAD,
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
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a buffer of our own on the game's device.
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_GENERIC_READ,
            None,
            &mut made,
        )?
    };
    made.ok_or_else(|| windows_core::Error::from_hresult(HRESULT(-1)))
}

fn transition(
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // SAFETY: a borrowed pointer in a struct that is never dropped.
                pResource: unsafe { std::mem::transmute_copy(resource) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

const SLOTS: usize = 2;

/// At a present, on the queue it presents with: the waiting copies.
pub(crate) unsafe fn run(queue: &ID3D12CommandQueue) -> Result<(), String> {
    let text = |e: windows_core::Error| e.to_string();
    // SAFETY: the presenting queue (before our lock: it may note).
    unsafe { hook_device(queue) };
    let mut held = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = held.as_mut() else {
        return Ok(());
    };
    take_given(s);
    if s.jobs.is_empty() && !takeover_busy() && !crate::screen::busy() {
        return Ok(());
    }
    // SAFETY: the presenting queue, its device and objects of our own.
    unsafe {
        if s.copier
            .as_ref()
            .is_none_or(|c| c.queue != queue.as_raw() as usize)
        {
            if let Some(old) = s.copier.take() {
                // Ours in flight on another queue: let it finish before dropping.
                let last = old.done.iter().copied().max().unwrap_or(0);
                if old.fence.GetCompletedValue() < last {
                    let _ = old.fence.SetEventOnCompletion(last, Default::default());
                }
            }
            let mut device: Option<ID3D12Device> = None;
            queue.GetDevice(&mut device).map_err(text)?;
            let device = device.ok_or("no device")?;
            let mut allocators = Vec::new();
            for _ in 0..SLOTS {
                allocators.push(
                    device
                        .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                        .map_err(text)?,
                );
            }
            let list: ID3D12GraphicsCommandList = device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocators[0], None)
                .map_err(text)?;
            list.Close().map_err(text)?;
            let fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(text)?;
            let probe = upload(&device, 256).map_err(text)?;
            let vtable = (probe.as_raw() as *const usize).read();
            s.copier = Some(Copier {
                queue: queue.as_raw() as usize,
                device,
                allocators,
                list,
                fence,
                next: 0,
                done: vec![0; SLOTS],
                uploads: vec![None, None],
                vtable,
            });
            // `found` stays: the game's resources don't depend on our queue.
        }
        let barrier = s.barrier;
        if let Some(c) = s.copier.as_ref() {
            if let Err(e) = takeover_step(&c.device) {
                s.error = Some(format!("takeover: {e}"));
            }
            if let Err(e) = crate::screen::step(&c.device) {
                s.error = Some(format!("screen: {e}"));
            }
        }
        let jobs = std::mem::take(&mut s.jobs);
        let c = s.copier.as_mut().ok_or("no copier")?;
        // Resources first: a texture not found is dropped (status says why).
        let mut todo = Vec::new();
        for (object, job) in jobs {
            // Only resources the device watch saw the game make (reading
            // the texture object's memory found nothing and stalled frames).
            let Some(f) = s.found.get(&object) else {
                continue;
            };
            if let Some(r) = f.resource.clone() {
                todo.push((r, job));
            }
        }
        // Ours to change: the phone's screen and the other screen's texture.
        let ours = todo.len();
        todo.extend(takeover_job());
        todo.extend(crate::screen::job());
        if todo.is_empty() {
            return Ok(());
        }
        let mut places = Vec::new();
        let mut total = 0u64;
        for (_, job) in &todo {
            let pitch = (job.width as u64 * 4).next_multiple_of(256);
            places.push((total, pitch));
            total += (pitch * job.height as u64).next_multiple_of(512);
        }
        c.next += 1;
        let i = c.next as usize % SLOTS;
        if c.fence.GetCompletedValue() < c.done[i] {
            c.fence
                .SetEventOnCompletion(c.done[i], Default::default())
                .map_err(text)?;
        }
        if c.uploads[i].as_ref().is_none_or(|u| u.1 < total) {
            c.uploads[i] = Some((upload(&c.device, total).map_err(text)?, total));
        }
        let (buffer, _) = c.uploads[i].clone().ok_or("no upload")?;
        let mut mapped = std::ptr::null_mut();
        buffer.Map(0, None, Some(&mut mapped)).map_err(text)?;
        for ((_, job), &(at, pitch)) in todo.iter().zip(&places) {
            for y in 0..job.height as usize {
                let row = job.width as usize * 4;
                std::ptr::copy_nonoverlapping(
                    job.rgba.as_ptr().add(y * row),
                    (mapped as *mut u8).add(at as usize + y * pitch as usize),
                    row,
                );
            }
        }
        buffer.Unmap(0, None);
        c.allocators[i].Reset().map_err(text)?;
        c.list.Reset(&c.allocators[i], None).map_err(text)?;
        let shader = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE
            | D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
        for (k, ((r, job), &(at, pitch))) in todo.iter().zip(&places).enumerate() {
            // A screen texture of ours: shader resource <-> copy dest around the copy.
            let is_ours = k >= ours;
            if is_ours {
                c.list.ResourceBarrier(&[transition(r, shader, D3D12_RESOURCE_STATE_COPY_DEST)]);
            } else if barrier {
                c.list
                    .ResourceBarrier(&[transition(r, shader, D3D12_RESOURCE_STATE_COPY_DEST)]);
            }
            let format = r.GetDesc().Format;
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&buffer),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: at,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: if format == DXGI_FORMAT_UNKNOWN || format == DXGI_FORMAT_R8G8B8A8_TYPELESS {
                                DXGI_FORMAT_R8G8B8A8_UNORM
                            } else {
                                format
                            },
                            Width: job.width,
                            Height: job.height,
                            Depth: 1,
                            RowPitch: pitch as u32,
                        },
                    },
                },
            };
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(r),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: 0,
                },
            };
            c.list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
            if is_ours {
                c.list.ResourceBarrier(&[transition(r, D3D12_RESOURCE_STATE_COPY_DEST, shader)]);
            } else if barrier {
                c.list
                    .ResourceBarrier(&[transition(r, D3D12_RESOURCE_STATE_COPY_DEST, shader)]);
            }
        }
        c.list.Close().map_err(text)?;
        queue.ExecuteCommandLists(&[Some(c.list.cast::<ID3D12CommandList>().map_err(text)?)]);
        queue.Signal(&c.fence, c.next).map_err(text)?;
        c.done[i] = c.next;
        s.copies += todo.len() as u64;
    }
    Ok(())
}

/// The mod is going: wait for our copies, then let everything go.
pub(crate) fn release() {
    let mut held = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = held.as_mut()
        && let Some(c) = s.copier.take()
    {
        let last = c.done.iter().copied().max().unwrap_or(0);
        // SAFETY: our own fence.
        unsafe {
            if c.fence.GetCompletedValue() < last {
                let _ = c.fence.SetEventOnCompletion(last, Default::default());
            }
        }
    }
    *held = None;
}

// ---- which D3D12 resource the game makes for a texture ---------------------
//
// The game's texture object holds its D3D12 resource somewhere we could not
// find by reading memory, so the device's resource-making methods are watched
// instead: between `watch` and `made` (and up to 5 s after, if the game makes
// the resource later on another thread), a 2D texture of the asked size that
// the device makes is that texture's.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

struct Wanted {
    object: usize,
    width: u32,
    height: u32,
    since: Instant,
}

#[derive(Default)]
struct Watch {
    /// Sizes asked between `watch` and `made`.
    open: Vec<(u32, u32)>,
    /// Made while one was open, not yet given to an object.
    made_open: Vec<(u32, u32, usize)>,
    /// Objects still waiting for a resource made later.
    wanted: Vec<Wanted>,
    /// Given, not yet taken into `State::found`.
    given: Vec<(usize, usize, String)>,
    textures_seen: u64,
    /// Textures of a waiting picture's size made (one is that picture's).
    hits: HashMap<(u32, u32), u64>,
    /// Portrait render targets the game made (the phone's screen
    /// is one): (resource, width, height, format), newest last.
    rts: Vec<(usize, u32, u32, i32)>,
    rts_made: u64,
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);
static HOOKED: AtomicBool = AtomicBool::new(false);

fn watching<R>(f: impl FnOnce(&mut Watch) -> R) -> R {
    let mut held = WATCH.lock().unwrap_or_else(|e| e.into_inner());
    f(held.get_or_insert_with(Watch::default))
}

/// The game is about to make a texture of this size for a picture.
pub fn watch(width: u32, height: u32) {
    watching(|w| w.open.push((width, height)));
}

/// The game made `object` (after `watch`): its resource, if the device made
/// it in between, is kept; else the next one of its size it makes (pictures
/// get their resource when first drawn). Give pictures an unusual size so that
/// one is theirs.
pub fn made(object: usize, width: u32, height: u32) {
    watching(|w| {
        if let Some(i) = w.open.iter().position(|&s| s == (width, height)) {
            w.open.remove(i);
        }
        if let Some(i) = w
            .made_open
            .iter()
            .position(|&(a, b, _)| (a, b) == (width, height))
        {
            let (_, _, r) = w.made_open.remove(i);
            w.given.push((object, r, "made with it".into()));
        } else if object != 0 {
            w.wanted.push(Wanted {
                object,
                width,
                height,
                since: Instant::now(),
            });
        }
        if w.open.is_empty() {
            // Ones made while open but never claimed: let them go.
            for (_, _, r) in w.made_open.drain(..) {
                drop_ref(r);
            }
        }
    });
}

fn drop_ref(r: usize) {
    if r != 0 {
        // SAFETY: a reference we added (AddRef) in `seen`.
        unsafe { drop(ID3D12Resource::from_raw(r as *mut c_void)) };
    }
}

/// A resource the device just made.
unsafe fn seen(desc: *const D3D12_RESOURCE_DESC, made: *mut c_void) {
    if desc.is_null() || made.is_null() {
        return;
    }
    // SAFETY: the caller's description (DESC and DESC1 start the same).
    let d = unsafe { &*desc };
    if d.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D {
        return;
    }
    let (width, height) = (d.Width as u32, d.Height);
    let render_target = (d.Flags.0 & D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET.0) != 0;
    // SAFETY: the object the device returned, of some resource interface.
    let Some(unknown) = (unsafe { windows_core::IUnknown::from_raw_borrowed(&made) }) else {
        return;
    };
    let Ok(r) = unknown.cast::<ID3D12Resource>() else {
        return;
    };
    crate::screen::made(&r, d);
    watching(|w| {
        w.textures_seen += 1;
        if render_target && height > width && width >= 128 {
            // A ring: every pull-out makes a new phone with a new screen.
            // The last 48 are kept referenced (a few MB) so no pointer here
            // dangles; the one a slot held is let go once the slot has another
            // (out of RT_FAST first, so its address is never matched again).
            let raw = r.clone().into_raw() as usize;
            let slot = (w.rts_made % 48) as usize;
            w.rts_made += 1;
            RT_FAST[slot].store(raw, Ordering::Release);
            RT_SHAPE[slot].store(shape(width, height, d.Format.0), Ordering::Release);
            if w.rts.len() < 48 {
                w.rts.push((raw, width, height, d.Format.0));
            } else {
                let old = std::mem::replace(&mut w.rts[slot], (raw, width, height, d.Format.0)).0;
                drop_ref(old);
            }
        }
        if w.open.contains(&(width, height)) {
            w.made_open.push((width, height, r.into_raw() as usize));
            return;
        }
        if w.wanted
            .iter()
            .any(|x| (x.width, x.height) == (width, height))
        {
            *w.hits.entry((width, height)).or_default() += 1;
        }
        if let Some(i) = w
            .wanted
            .iter()
            .position(|x| (x.width, x.height) == (width, height))
        {
            let x = w.wanted.remove(i);
            w.given
                .push((x.object, r.into_raw() as usize, "made after it".into()));
        }
    });
}

type Committed = unsafe extern "system" fn(
    *mut c_void,
    *const c_void,
    u32,
    *const D3D12_RESOURCE_DESC,
    u32,
    *const c_void,
    *const windows_core::GUID,
    *mut *mut c_void,
) -> HRESULT;
type Placed = unsafe extern "system" fn(
    *mut c_void,
    *mut c_void,
    u64,
    *const D3D12_RESOURCE_DESC,
    u32,
    *const c_void,
    *const windows_core::GUID,
    *mut *mut c_void,
) -> HRESULT;
type Committed1 = unsafe extern "system" fn(
    *mut c_void,
    *const c_void,
    u32,
    *const D3D12_RESOURCE_DESC,
    u32,
    *const c_void,
    *mut c_void,
    *const windows_core::GUID,
    *mut *mut c_void,
) -> HRESULT;
type Committed3 = unsafe extern "system" fn(
    *mut c_void,
    *const c_void,
    u32,
    *const D3D12_RESOURCE_DESC,
    u32,
    *const c_void,
    *mut c_void,
    u32,
    *const c_void,
    *const windows_core::GUID,
    *mut *mut c_void,
) -> HRESULT;
type Placed2 = unsafe extern "system" fn(
    *mut c_void,
    *mut c_void,
    u64,
    *const D3D12_RESOURCE_DESC,
    u32,
    *const c_void,
    u32,
    *const c_void,
    *const windows_core::GUID,
    *mut *mut c_void,
) -> HRESULT;

static O_COMMITTED: AtomicUsize = AtomicUsize::new(0);
static O_PLACED: AtomicUsize = AtomicUsize::new(0);
static O_COMMITTED1: AtomicUsize = AtomicUsize::new(0);
static O_COMMITTED2: AtomicUsize = AtomicUsize::new(0);
static O_PLACED1: AtomicUsize = AtomicUsize::new(0);
static O_COMMITTED3: AtomicUsize = AtomicUsize::new(0);
static O_PLACED2: AtomicUsize = AtomicUsize::new(0);

fn after(hr: HRESULT, desc: *const D3D12_RESOURCE_DESC, out: *mut *mut c_void) {
    if hr.is_ok() && !out.is_null() {
        // SAFETY: the device wrote its result there.
        unsafe { seen(desc, *out) };
    }
}

unsafe extern "system" fn h_committed(
    d: *mut c_void,
    hp: *const c_void,
    f: u32,
    desc: *const D3D12_RESOURCE_DESC,
    st: u32,
    cl: *const c_void,
    iid: *const windows_core::GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: the method that was in the slot, with its own arguments.
    let o: Committed = unsafe { std::mem::transmute(O_COMMITTED.load(Ordering::Acquire)) };
    let hr = unsafe { o(d, hp, f, desc, st, cl, iid, out) };
    after(hr, desc, out);
    hr
}
unsafe extern "system" fn h_placed(
    d: *mut c_void,
    heap: *mut c_void,
    off: u64,
    desc: *const D3D12_RESOURCE_DESC,
    st: u32,
    cl: *const c_void,
    iid: *const windows_core::GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: as above.
    let o: Placed = unsafe { std::mem::transmute(O_PLACED.load(Ordering::Acquire)) };
    let hr = unsafe { o(d, heap, off, desc, st, cl, iid, out) };
    after(hr, desc, out);
    hr
}
unsafe extern "system" fn h_committed1(
    d: *mut c_void,
    hp: *const c_void,
    f: u32,
    desc: *const D3D12_RESOURCE_DESC,
    st: u32,
    cl: *const c_void,
    ps: *mut c_void,
    iid: *const windows_core::GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: as above.
    let o: Committed1 = unsafe { std::mem::transmute(O_COMMITTED1.load(Ordering::Acquire)) };
    let hr = unsafe { o(d, hp, f, desc, st, cl, ps, iid, out) };
    after(hr, desc, out);
    hr
}
unsafe extern "system" fn h_committed2(
    d: *mut c_void,
    hp: *const c_void,
    f: u32,
    desc: *const D3D12_RESOURCE_DESC,
    st: u32,
    cl: *const c_void,
    ps: *mut c_void,
    iid: *const windows_core::GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: as above (same shape as CreateCommittedResource1).
    let o: Committed1 = unsafe { std::mem::transmute(O_COMMITTED2.load(Ordering::Acquire)) };
    let hr = unsafe { o(d, hp, f, desc, st, cl, ps, iid, out) };
    after(hr, desc, out);
    hr
}
unsafe extern "system" fn h_placed1(
    d: *mut c_void,
    heap: *mut c_void,
    off: u64,
    desc: *const D3D12_RESOURCE_DESC,
    st: u32,
    cl: *const c_void,
    iid: *const windows_core::GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: as above (same shape as CreatePlacedResource).
    let o: Placed = unsafe { std::mem::transmute(O_PLACED1.load(Ordering::Acquire)) };
    let hr = unsafe { o(d, heap, off, desc, st, cl, iid, out) };
    after(hr, desc, out);
    hr
}
unsafe extern "system" fn h_committed3(
    d: *mut c_void,
    hp: *const c_void,
    f: u32,
    desc: *const D3D12_RESOURCE_DESC,
    lay: u32,
    cl: *const c_void,
    ps: *mut c_void,
    nc: u32,
    cf: *const c_void,
    iid: *const windows_core::GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: as above.
    let o: Committed3 = unsafe { std::mem::transmute(O_COMMITTED3.load(Ordering::Acquire)) };
    let hr = unsafe { o(d, hp, f, desc, lay, cl, ps, nc, cf, iid, out) };
    after(hr, desc, out);
    hr
}
unsafe extern "system" fn h_placed2(
    d: *mut c_void,
    heap: *mut c_void,
    off: u64,
    desc: *const D3D12_RESOURCE_DESC,
    lay: u32,
    cl: *const c_void,
    nc: u32,
    cf: *const c_void,
    iid: *const windows_core::GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: as above.
    let o: Placed2 = unsafe { std::mem::transmute(O_PLACED2.load(Ordering::Acquire)) };
    let hr = unsafe { o(d, heap, off, desc, lay, cl, nc, cf, iid, out) };
    after(hr, desc, out);
    hr
}

/// Watches the device's resource-making methods (once, at the first present).
pub(crate) unsafe fn hook_device(queue: &ID3D12CommandQueue) {
    if HOOKED.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: the presenting queue.
    if unsafe { queue.GetDevice(&mut device) }.is_err() {
        return;
    }
    let Some(device) = device else { return };
    let raw = device.as_raw();
    let mut hooked = Vec::new();
    let mut put = |index: usize, hook: usize, original: &AtomicUsize, name: &str| {
        // SAFETY: the device's vtable has this slot (its version checked).
        if unsafe { crate::hook::patch(raw, index, hook, original) } {
            hooked.push(name.to_string());
        }
    };
    put(
        27,
        h_committed as *const () as usize,
        &O_COMMITTED,
        "committed",
    );
    put(29, h_placed as *const () as usize, &O_PLACED, "placed");
    if device.cast::<ID3D12Device4>().is_ok() {
        put(
            53,
            h_committed1 as *const () as usize,
            &O_COMMITTED1,
            "committed1",
        );
    }
    if device.cast::<ID3D12Device8>().is_ok() {
        put(
            69,
            h_committed2 as *const () as usize,
            &O_COMMITTED2,
            "committed2",
        );
        put(70, h_placed1 as *const () as usize, &O_PLACED1, "placed1");
    }
    if device.cast::<ID3D12Device10>().is_ok() {
        put(
            76,
            h_committed3 as *const () as usize,
            &O_COMMITTED3,
            "committed3",
        );
        put(77, h_placed2 as *const () as usize, &O_PLACED2, "placed2");
    }
    put(18, h_csrv as *const () as usize, &O_CSRV, "views");
    note(format!("device watched: {}", hooked.join(" ")));
}

/// Moves resources given by the watch into `found`.
fn take_given(s: &mut State) {
    let given = watching(|w| std::mem::take(&mut w.given));
    for (object, r, why) in given {
        // SAFETY: the reference `seen` added (into_raw); now owned here.
        let r = unsafe { ID3D12Resource::from_raw(r as *mut c_void) };
        s.found.insert(
            object,
            Found {
                resource: Some(r),
                why: why.into(),
            },
        );
        s.tried.insert(object, (99, Instant::now()));
    }
}

fn watch_status() -> String {
    watching(|w| {
        format!(
            "device: {} textures made since watched; waiting for the game to make: {}",
            w.textures_seen,
            if w.wanted.is_empty() {
                "none".to_string()
            } else {
                w.wanted
                    .iter()
                    .map(|x| {
                        format!(
                            "{:x} {}x{} ({}s)",
                            x.object,
                            x.width,
                            x.height,
                            x.since.elapsed().as_secs()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        )
    })
}


// ---- The phone's screen: its views ------------------------------------------
//
// Copying into the phone's screen render target does not show: the game draws
// it again every frame. What the phone model samples is a shader resource
// view of it, made with CreateShaderResourceView. Views of the portrait render
// targets the device watch saw made are watched here; while the screen is
// taken over (below), they are made on a texture of ours instead.

/// The portrait render targets' resources, for the view hook to check fast.
static RT_FAST: [AtomicUsize; 48] = [const { AtomicUsize::new(0) }; 48];
static RT_SHAPE: [AtomicU64; 48] = [const { AtomicU64::new(0) }; 48];

fn shape(w: u32, h: u32, format: i32) -> u64 {
    (u64::from(w) << 40) | (u64::from(h) << 16) | (format as u64 & 0xffff)
}

/// The shape of render target `r`, if it is one of the watched.
fn shape_of(r: usize) -> Option<u64> {
    RT_FAST.iter().position(|a| a.load(Ordering::Relaxed) == r).map(|i| RT_SHAPE[i].load(Ordering::Relaxed))
}
static O_CSRV: AtomicUsize = AtomicUsize::new(0);
/// Views made on our texture so far (status).
static REDIRECTED: AtomicU64 = AtomicU64::new(0);

type Csrv = unsafe extern "system" fn(*mut c_void, *mut c_void, *const D3D12_SHADER_RESOURCE_VIEW_DESC, usize);

fn is_rt(r: usize) -> bool {
    r != 0 && RT_FAST.iter().any(|a| a.load(Ordering::Relaxed) == r)
}

/// A view description for our texture (one mip) in place of `d`.
fn own_desc(d: &D3D12_SHADER_RESOURCE_VIEW_DESC) -> D3D12_SHADER_RESOURCE_VIEW_DESC {
    let mut d = *d;
    if d.ViewDimension == D3D12_SRV_DIMENSION_TEXTURE2D {
        // SAFETY: the union member the dimension names.
        unsafe {
            d.Anonymous.Texture2D.MostDetailedMip = 0;
            d.Anonymous.Texture2D.MipLevels = 1;
            d.Anonymous.Texture2D.ResourceMinLODClamp = 0.0;
        }
    }
    d
}

unsafe extern "system" fn h_csrv(
    d: *mut c_void,
    res: *mut c_void,
    desc: *const D3D12_SHADER_RESOURCE_VIEW_DESC,
    handle: usize,
) {
    // SAFETY: the method that was in the slot.
    let o: Csrv = unsafe { std::mem::transmute(O_CSRV.load(Ordering::Acquire)) };
    let r = res as usize;
    let take = TAKE_TO.load(Ordering::Acquire);
    if take != 0 && TAKEOVER.load(Ordering::Acquire) && is_rt(r) {
        if let Some(f) = shape_of(r).and_then(phone_screen_format) {
            REDIRECTED.fetch_add(1, Ordering::Relaxed);
            // SAFETY: the caller's description, if any.
            let copy = (!desc.is_null()).then(|| unsafe { *desc });
            let mut vd = copy.map(|c| own_desc(&c)).unwrap_or_else(|| plain_desc(f));
            if vd.Format == DXGI_FORMAT_UNKNOWN || vd.Format == DXGI_FORMAT_R8G8B8A8_TYPELESS {
                vd.Format = DXGI_FORMAT(f);
            }
            // SAFETY: our texture, kept while TAKE_TO is set.
            return unsafe { o(d, take as *mut c_void, &vd, handle) };
        }
    }
    // SAFETY: the game's own arguments.
    if let Some((ours, vd)) = unsafe { crate::screen::view(res, desc) } {
        // SAFETY: a texture of ours that is never let go of.
        return unsafe { o(d, ours as *mut c_void, &vd, handle) };
    }
    // SAFETY: as the game called it.
    unsafe { o(d, res, desc, handle) }
}

// ---- The phone's screen taken over (phone.takeover) -----------------------
//
// From `takeover(true)` every new phone's screen (a portrait RGBA render
// target, twice as tall as wide: a new one at each pull-out, whatever the
// model) is shown through our own texture from its first view, and the
// resource's page is copied into that texture when it changes.

static TAKEOVER: AtomicBool = AtomicBool::new(false);
static TAKE_TO: AtomicUsize = AtomicUsize::new(0);
static TAKE_OWN: Mutex<Option<ID3D12Resource>> = Mutex::new(None);
/// New pixels for our screen (TAKE_W x TAKE_H RGBA), not yet copied.
static TAKE_PIXELS: Mutex<Option<Vec<u8>>> = Mutex::new(None);
pub const TAKE_W: u32 = 512;
pub const TAKE_H: u32 = 1024;

/// The format of a phone screen render target's shape, if it is one.
fn phone_screen_format(shape: u64) -> Option<i32> {
    let (w, h, f) = ((shape >> 40) as u32, ((shape >> 16) & 0xff_ffff) as u32, (shape & 0xffff) as i32);
    (h == w * 2 && (256..=1024).contains(&w) && matches!(f, 27..=29)).then_some(if f == 27 { 28 } else { f })
}

fn plain_desc(format: i32) -> D3D12_SHADER_RESOURCE_VIEW_DESC {
    let mut d = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT(format),
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: 0x1688,
        ..Default::default()
    };
    d.Anonymous.Texture2D = D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, PlaneSlice: 0, ResourceMinLODClamp: 0.0 };
    d
}

/// On or off: from the next pull-out the phone's screen shows the page.
pub fn takeover(on: bool) {
    TAKEOVER.store(on, Ordering::Release);
    if !on {
        // Views made while on stay on our texture until that phone is put
        // away (each pull-out makes new ones); the texture stays alive.
        TAKE_PIXELS.lock().unwrap_or_else(|e| e.into_inner()).take();
    }
}

pub fn takeover_on() -> bool {
    TAKEOVER.load(Ordering::Acquire)
}

/// The page's pixels for the screen (TAKE_W x TAKE_H, RGBA).
pub fn takeover_set(rgba: Vec<u8>) {
    if rgba.len() == (TAKE_W * TAKE_H * 4) as usize && TAKEOVER.load(Ordering::Acquire) {
        *TAKE_PIXELS.lock().unwrap_or_else(|e| e.into_inner()) = Some(rgba);
    }
}

fn takeover_busy() -> bool {
    TAKEOVER.load(Ordering::Acquire)
        && (TAKE_TO.load(Ordering::Acquire) == 0 || TAKE_PIXELS.lock().unwrap_or_else(|e| e.into_inner()).is_some())
}

/// A texture of our own a page is shown through (RGBA8, one mip), as a shader
/// reads it between the copies into it.
///
/// # Safety
/// `device` is the presenting queue's.
pub(crate) unsafe fn own_texture(
    device: &ID3D12Device,
    width: u32,
    height: u32,
) -> Result<ID3D12Resource, String> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(width),
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8G8B8A8_TYPELESS,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: D3D12_RESOURCE_FLAG_NONE,
        Alignment: 0,
    };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a texture of our own on the game's device.
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE | D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            None,
            &mut made,
        )
    }
    .map_err(|e| e.to_string())?;
    made.ok_or_else(|| "no texture".into())
}

/// At a present: our screen texture, made once (it outlives takeover off).
unsafe fn takeover_step(device: &ID3D12Device) -> Result<(), String> {
    if !TAKEOVER.load(Ordering::Acquire) || TAKE_TO.load(Ordering::Acquire) != 0 {
        return Ok(());
    }
    // SAFETY: as the caller says.
    let own = unsafe { own_texture(device, TAKE_W, TAKE_H) }?;
    TAKE_TO.store(own.as_raw() as usize, Ordering::Release);
    *TAKE_OWN.lock().unwrap_or_else(|e| e.into_inner()) = Some(own);
    // Black until the page's first frame.
    let mut held = TAKE_PIXELS.lock().unwrap_or_else(|e| e.into_inner());
    if held.is_none() {
        let mut px = vec![0u8; (TAKE_W * TAKE_H * 4) as usize];
        for a in px.chunks_exact_mut(4) {
            a[3] = 255;
        }
        *held = Some(px);
    }
    Ok(())
}

/// The page's newest pixels into our screen texture, once each.
fn takeover_job() -> Option<(ID3D12Resource, Job)> {
    let own = TAKE_OWN.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
    let rgba = TAKE_PIXELS.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    Some((own, Job { width: TAKE_W, height: TAKE_H, rgba }))
}

pub fn takeover_status() -> String {
    format!(
        "takeover {}: texture {}, screens shown through it {}",
        if TAKEOVER.load(Ordering::Acquire) { "on" } else { "off" },
        if TAKE_TO.load(Ordering::Acquire) != 0 { "made" } else { "not yet" },
        REDIRECTED.load(Ordering::Relaxed)
    )
}

// ---- Photos: the game's own frame, as it is presented (phone.photo) ----
//
// Asked for, the next present copies its back buffer (before our own menus and
// pages are drawn on it) into a read-back buffer on the presenting queue; a
// present or two later, once the GPU is done, it is read, made RGBA8 and scaled
// down to at most PHOTO_MAX wide. Nothing waits on the GPU.

const PHOTO_MAX: u32 = 1280;
static PHOTO_WANT: AtomicBool = AtomicBool::new(false);

struct Shot {
    buffer: ID3D12Resource,
    fence: ID3D12Fence,
    _allocator: ID3D12CommandAllocator,
    _list: ID3D12GraphicsCommandList,
    width: u32,
    height: u32,
    pitch: u64,
    offset: u64,
    format: DXGI_FORMAT,
    /// The ask ([`photo_want`]) it was started for.
    ask: u64,
}
// SAFETY: D3D12 objects are free-threaded; only touched under the lock.
unsafe impl Send for Shot {}

static PHOTO_PENDING: Mutex<Option<Shot>> = Mutex::new(None);
type Photo = Result<(u32, u32, Vec<u8>), String>;
/// The frame taken, with the ask it was started for.
static PHOTO_DONE: Mutex<Option<(u64, Photo)>> = Mutex::new(None);
/// Counts the asks: a shot keeps the newest ask when it starts, so one from a
/// dropped or timed-out ask is never handed to a later one.
static PHOTO_ASK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The widest a photo is made (taller frames are halved, thirded, ... to fit).
static PHOTO_W: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(PHOTO_MAX);

/// Take the next frame, at most `max_width` wide (64 to PHOTO_MAX). Gives
/// the ask's number, for [`photo_take`].
pub fn photo_want(max_width: u32) -> u64 {
    PHOTO_W.store(max_width.clamp(64, PHOTO_MAX), Ordering::Release);
    let ask = PHOTO_ASK.fetch_add(1, Ordering::AcqRel) + 1;
    PHOTO_WANT.store(true, Ordering::Release);
    ask
}

/// The frame taken for `ask` (width, height, RGBA8), once it is ready; each
/// only once. A shot for an earlier ask is thrown away.
pub fn photo_take(ask: u64) -> Option<Photo> {
    take_for(&mut PHOTO_DONE.lock().unwrap_or_else(|e| e.into_inner()), ask)
}

/// The shot in `done` when it is `ask`'s; an older one is dropped.
fn take_for<T>(done: &mut Option<(u64, T)>, ask: u64) -> Option<T> {
    match done {
        Some((a, _)) if *a == ask => done.take().map(|(_, t)| t),
        Some((a, _)) if *a < ask => {
            *done = None;
            None
        }
        _ => None,
    }
}

/// At a present, before anything of ours is drawn on `back`.
pub(crate) unsafe fn photo_step(queue: &ID3D12CommandQueue, back: &ID3D12Resource) {
    let mut pending = PHOTO_PENDING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(shot) = pending.as_ref() {
        // SAFETY: our own fence.
        if unsafe { shot.fence.GetCompletedValue() } >= 1 {
            let shot = pending.take().expect("checked above");
            // SAFETY: the copy into it is done.
            let read = unsafe { read_shot(&shot) };
            *PHOTO_DONE.lock().unwrap_or_else(|e| e.into_inner()) = Some((shot.ask, read));
        }
    }
    if pending.is_some() || !PHOTO_WANT.swap(false, Ordering::AcqRel) {
        return;
    }
    // The newest ask: this frame is after it was made.
    let ask = PHOTO_ASK.load(Ordering::Acquire);
    // SAFETY: the presenting queue and its back buffer, in the present state.
    let started = unsafe { start_shot(queue, back, ask) };
    match started {
        Ok(shot) => *pending = Some(shot),
        Err(e) => *PHOTO_DONE.lock().unwrap_or_else(|e| e.into_inner()) = Some((ask, Err(e))),
    }
}

unsafe fn start_shot(queue: &ID3D12CommandQueue, back: &ID3D12Resource, ask: u64) -> Result<Shot, String> {
    let text = |e: windows_core::Error| e.to_string();
    // SAFETY: as the caller says.
    unsafe {
        let desc = back.GetDesc();
        let format = desc.Format;
        if !matches!(format.0, 24 | 27 | 28 | 29 | 87 | 88 | 90 | 91 | 92 | 93) {
            return Err(format!("the screen's format {} can't be read (HDR?)", format.0));
        }
        let mut device: Option<ID3D12Device> = None;
        queue.GetDevice(&mut device).map_err(text)?;
        let device = device.ok_or("no device")?;
        let mut layout = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        let mut total = 0u64;
        device.GetCopyableFootprints(&desc, 0, 1, 0, Some(&mut layout as *mut _), None, None, Some(&mut total as *mut _));
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
        let bdesc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: total,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut buffer: Option<ID3D12Resource> = None;
        device
            .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &bdesc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut buffer)
            .map_err(text)?;
        let buffer = buffer.ok_or("no buffer")?;
        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(text)?;
        let list: ID3D12GraphicsCommandList = device
            .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)
            .map_err(text)?;
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(text)?;
        list.ResourceBarrier(&[transition(back, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        let to = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(&buffer),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: layout },
        };
        let from = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(back),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
        list.ResourceBarrier(&[transition(back, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT)]);
        list.Close().map_err(text)?;
        queue.ExecuteCommandLists(&[Some(list.cast::<ID3D12CommandList>().map_err(text)?)]);
        queue.Signal(&fence, 1).map_err(text)?;
        Ok(Shot {
            buffer,
            fence,
            _allocator: allocator,
            _list: list,
            width: desc.Width as u32,
            height: desc.Height,
            pitch: u64::from(layout.Footprint.RowPitch),
            offset: layout.Offset,
            format,
            ask,
        })
    }
}

unsafe fn read_shot(shot: &Shot) -> Photo {
    let step = shot.width.div_ceil(PHOTO_W.load(Ordering::Acquire)).max(1);
    let (w, h) = (shot.width / step, shot.height / step);
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    // SAFETY: a read-back buffer the GPU has finished writing.
    unsafe {
        let mut mapped = std::ptr::null_mut();
        shot.buffer.Map(0, None, Some(&mut mapped)).map_err(|e| e.to_string())?;
        let base = (mapped as *const u8).add(shot.offset as usize);
        let bgra = matches!(shot.format.0, 87 | 88 | 90 | 91 | 92 | 93);
        for y in 0..h {
            let row = base.add((y * step) as usize * shot.pitch as usize);
            for x in 0..w {
                let px = row.add((x * step) as usize * 4);
                let v = [*px, *px.add(1), *px.add(2), *px.add(3)];
                if shot.format.0 == 24 {
                    let u = u32::from_le_bytes(v);
                    out.extend_from_slice(&[((u & 1023) >> 2) as u8, (((u >> 10) & 1023) >> 2) as u8, (((u >> 20) & 1023) >> 2) as u8, 255]);
                } else if bgra {
                    out.extend_from_slice(&[v[2], v[1], v[0], 255]);
                } else {
                    out.extend_from_slice(&[v[0], v[1], v[2], 255]);
                }
            }
        }
        shot.buffer.Unmap(0, None);
    }
    Ok((w, h, out))
}

#[cfg(test)]
mod photo_ask_tests {
    use super::take_for;

    #[test]
    fn a_shot_is_only_for_its_own_ask() {
        let mut done = Some((1u64, "old"));
        assert_eq!(take_for(&mut done, 2), None, "an earlier ask's shot");
        assert_eq!(done, None, "is thrown away");
        done = Some((2, "mine"));
        assert_eq!(take_for(&mut done, 2), Some("mine"));
        assert_eq!(take_for(&mut done, 2), None, "only once");
        done = Some((3, "newer"));
        assert_eq!(take_for(&mut done, 2), None);
        assert_eq!(done, Some((3, "newer")), "a newer ask's shot stays");
    }
}
