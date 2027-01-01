//! Everyone the game has made, read from its own ped pool.
//!
//! The searches by place (`GET_CLOSEST_PED`, `GET_CLOSEST_VEHICLE`) leave
//! most of the traffic out: the vehicle one passes only a few population
//! types and refuses cars by who sits in them (title+0x4AAD3A0).
//!
//! The addresses are one build's. They are used only where the title's code
//! at them is the code they were read from.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use larp_mod_api::Guid;

const LOCK: (usize, [u8; 8]) = (0x4B40, [0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53]);
const UNLOCK: (usize, [u8; 8]) = (0x4D9_DAB0, [0x48, 0x8B, 0x01, 0xFF, 0x49, 0x10, 0x75, 0x2A]);
/// `(object, out guid, 2)`: the script guid of an entity.
const GUID_OF: (usize, [u8; 8]) = (0x1FB_BAC0, [0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0xC5]);
const NATIVE_LOCK: usize = 0xAAD_44E0;
/// Entity pools by the pool bits of a handle; 3 holds the peds.
pub(crate) const POOLS: usize = 0xABB_E7C0;
const PEDS: usize = 3;
pub(crate) const OBJECTS: usize = 4;
const VEHICLES: usize = 2;
const MOST: usize = 4096;

#[repr(C)]
struct Region {
    base: usize,
    allocation: usize,
    allocation_protect: u32,
    partition: u16,
    size: usize,
    state: u32,
    protect: u32,
    kind: u32,
}

#[cfg_attr(windows, link(name = "kernel32"))]
unsafe extern "win64" {
    fn VirtualQuery(at: *const u8, info: *mut [usize; 6], size: usize) -> usize;
    fn ReadProcessMemory(process: isize, at: *const u8, to: *mut u8, size: usize, got: *mut usize) -> i32;
    fn GetModuleHandleA(name: *const u8) -> usize;
}

/// Copies `to.len()` bytes from `at`, if all can be read. Asking about one
/// address with `VirtualQuery` walks every page of the region it is in:
/// milliseconds in the title's heaps, and a game stood still in one for 30 s
/// until its own watchdog ended it (2026-12-12).
pub(crate) fn copy(at: usize, to: &mut [u8]) -> bool {
    let mut got = 0;
    // SAFETY: into our own buffer; from ourselves (-1), where a bad address
    // fails the call.
    at > 0x1_0000 && unsafe { ReadProcessMemory(-1, at as *const u8, to.as_mut_ptr(), to.len(), &mut got) } != 0 && got == to.len()
}

fn query(at: usize) -> Option<Region> {
    // SAFETY: an all-zero Region is a value; the call only fills it.
    let mut r: Region = unsafe { std::mem::zeroed() };
    // SAFETY: VirtualQuery reads no memory at `at`.
    let n = unsafe { VirtualQuery(at as *const u8, (&raw mut r).cast(), size_of::<Region>()) };
    (n != 0).then_some(r)
}

fn holds(at: usize, code: &[u8; 8]) -> bool {
    let mut there = [0; 8];
    copy(at, &mut there) && there == *code
}

/// Where the title is: only ever set to one that was found.
static BASE: OnceLock<usize> = OnceLock::new();

/// When memory was last looked through for [`title`], in ms after [`EPOCH`]
/// (0: never). A look takes long, so it is done again only every
/// [`LOOK_AGAIN_MS`]: a title mapped late, or its lock replaced late by the
/// runner, is still found, and a build these addresses aren't for costs one
/// look every half minute.
static LOOKED_AT: AtomicU64 = AtomicU64::new(0);
static EPOCH: OnceLock<Instant> = OnceLock::new();
const LOOK_AGAIN_MS: u64 = 30_000;

/// Whether a look through memory is due, `now` ms after [`EPOCH`] (from 1),
/// when the last was at `last` (0: never).
fn look_due(last: u64, now: u64) -> bool {
    last == 0 || now.saturating_sub(last) >= LOOK_AGAIN_MS
}

/// Where the title is mapped, if it is the build these addresses are for.
/// Looks through memory the first time, then every half minute at most; in
/// between a title not found yet is one that comes under larp's name or the
/// host's base, or that [`title_if_there`] finds.
pub(crate) fn title() -> Option<usize> {
    title_at_hand().or_else(|| {
        let now = EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1;
        let last = LOOKED_AT.load(Relaxed);
        if look_due(last, now) && LOOKED_AT.compare_exchange(last, now, Relaxed, Relaxed).is_ok() {
            title_if_there()
        } else {
            None
        }
    })
}

/// [`title`] for where it may not be mapped yet, as when this mod loads: looks
/// through memory each time, until it is found.
pub(crate) fn title_if_there() -> Option<usize> {
    kept(&BASE, find_title)
}

/// [`title_if_there`] that gives up between regions once `stop` is set (a search off the game's
/// threads that an unload must not wait out). Stopped: None, though the title may be there.
pub(crate) fn title_unless_stopped(stop: &AtomicBool) -> Option<usize> {
    kept(&BASE, || find_title_until(stop))
}

/// [`title`] for ticks: one found before, or under larp's name for it. Never
/// looks through memory.
pub(crate) fn title_at_hand() -> Option<usize> {
    kept(&BASE, named)
}

/// Whether `at` is inside the title's image, once it was found.
pub(crate) fn in_title(at: usize) -> bool {
    title_at_hand().is_some_and(|base| (base..base + IMAGE_SIZE as usize).contains(&at))
}

/// What `slot` has, or what `look` finds now, which is kept. That nothing was
/// found is not: it may be there the next time.
fn kept(slot: &OnceLock<usize>, look: impl FnOnce() -> Option<usize>) -> Option<usize> {
    slot.get().copied().or_else(|| look().map(|found| *slot.get_or_init(|| found)))
}

/// The build these addresses are for, by its PE header: the time stamp and
/// image size sixm-host checks in the title's file.
const STAMP: u32 = 1_794_606_036;
const IMAGE_SIZE: u32 = 184_995_840;

/// How one entry the title is known by reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    /// The bytes it was read from.
    Same,
    /// `jmp rel32` over its first five bytes, the rest as they were (how
    /// Larp-More-Better's `larp-recomp` sync pass replaces the title's
    /// critical-section lock and unlock) or int3 traps (its
    /// `larp_loader::replace`, which LMB 0.8.1 puts over the lock alone).
    Detoured,
    /// Anything else: another build, or a change we don't know.
    Other,
}

fn entry(there: &[u8; 8], code: &[u8; 8]) -> Entry {
    if there == code {
        Entry::Same
    } else if there[0] == 0xE9 && (there[5..] == code[5..] || there[5..].iter().all(|&b| b == 0xCC)) {
        Entry::Detoured
    } else {
        Entry::Other
    }
}

/// A native's handler, title+0x44608F0, as this build has it:
/// `lea rsi, [NATIVE_LOCK]; mov rcx, rsi; call LOCK; call ...; mov rcx, rsi;
/// add rsp, 20h; pop rsi; jmp UNLOCK`. The title's own code taking the
/// native lock with LOCK and giving it back with UNLOCK, called exactly as
/// this file calls them: whatever a runner put at those two entries is the
/// lock pair the game itself runs on.
const HANDLER: (usize, [u8; 44]) = (0x446_08F0, [
    0x56, 0x48, 0x83, 0xEC, 0x20, 0x83, 0x79, 0x10, 0x00, 0x78, 0x21, 0x48, 0x8D, 0x35, 0xDE, 0x3B,
    0x67, 0x06, 0x48, 0x89, 0xF1, 0xE8, 0x36, 0x42, 0xBA, 0xFB, 0xE8, 0xB1, 0x18, 0x02, 0x00, 0x48,
    0x89, 0xF1, 0x48, 0x83, 0xC4, 0x20, 0x5E, 0xE9, 0x94, 0xD1, 0x93, 0x00,
]);

/// Where a `disp32` that ends at `end` (relative to the image) points.
fn rel(end: usize, disp: &[u8]) -> usize {
    end.wrapping_add_signed(i32::from_le_bytes(disp.try_into().unwrap()) as isize)
}

/// The jump target a detour stub leads to: `jmp [rip+0]` and the address
/// (Larp-More-Better's `tail_jump_stub`, and the relay of its loader's
/// detours). Any other stub isn't followed.
fn stub_target(stub: &[u8; 14]) -> Option<usize> {
    (stub[..6] == [0xFF, 0x25, 0, 0, 0, 0]).then(|| u64::from_le_bytes(stub[6..].try_into().unwrap()) as usize)
}

/// Where an entry's `jmp rel32` to `landing` (the bytes there) really goes:
/// on through a `jmp [rip+0]` relay, or `landing` itself when the hook was
/// in reach of the jump (`larp_loader::replace` jumps straight to it then).
/// Either way the caller still wants the end in a loaded image that isn't
/// the title.
fn jump_target(landing: usize, bytes: &[u8; 14]) -> usize {
    stub_target(bytes).unwrap_or(landing)
}

/// A detoured entry, followed: the allocation the entry's jump lands in (a
/// stub block, or the hook's own image), where it ends up, and the loaded
/// image that is in (`None`: not in one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Detour {
    stub_alloc: usize,
    target: usize,
    target_image: Option<usize>,
}

/// Whether a detoured lock and unlock were replaced together, the same way:
/// both stubs from one stub block, both going into one loaded image that
/// isn't the title, to two different functions. A pair replaced by different
/// hands, or one not followed, isn't taken.
fn pair_compatible(lock: Option<Detour>, unlock: Option<Detour>, title: usize) -> bool {
    match (lock, unlock) {
        (Some(l), Some(u)) => {
            l.stub_alloc == u.stub_alloc
                && l.target != u.target
                && l.target_image.is_some()
                && l.target_image == u.target_image
                && l.target_image != Some(title)
        }
        _ => false,
    }
}

/// Whether a lock detoured on its own was followed into a loaded image that
/// isn't the title: a runner's replacement, not a jump we can't place.
fn lock_alone_ok(lock: Option<Detour>, title: usize) -> bool {
    lock.is_some_and(|l| l.target_image.is_some() && l.target_image != Some(title))
}

/// Whether the title's entries make it the build these addresses are for.
/// The exact bytes always do. Otherwise the guid entry exact, the header
/// this build's and the title's own native handler still calling LOCK and
/// UNLOCK (`handler_ok`), and one of:
/// - a lock AND unlock detoured as one compatible pair (`pair_ok`);
/// - the lock alone detoured, into a runner's image (`lock_alone_ok`), the
///   unlock exact. LMB 0.8.1 (#1452) does that: its lock keeps the title's
///   layout, the title's own unlock gives it back, and the whole game runs
///   on that mixed pair. The handler check is what makes it safe to take:
///   the native lock is taken and given back through exactly these two
///   entries by the title itself, so calling them is calling what the game
///   calls.
///
/// Anything else stays off: an unlock detoured with the lock exact (no
/// runner is known to do that), unknown jumps, or a lock sent back into the
/// title.
fn entries_ok(
    lock: Entry,
    unlock: Entry,
    guid_of: Entry,
    header_ok: bool,
    handler_ok: bool,
    pair_ok: bool,
    lock_alone_ok: bool,
) -> bool {
    let all_same = [lock, unlock, guid_of].iter().all(|e| *e == Entry::Same);
    let pair = pair_ok && unlock == Entry::Detoured;
    let alone = lock_alone_ok && unlock == Entry::Same;
    all_same || (header_ok && handler_ok && guid_of == Entry::Same && lock == Entry::Detoured && (pair || alone))
}

fn read8(at: usize) -> Option<[u8; 8]> {
    let mut there = [0; 8];
    copy(at, &mut there).then_some(there)
}

fn read_u32(at: usize) -> Option<u32> {
    let mut b = [0; 4];
    copy(at, &mut b).then(|| u32::from_le_bytes(b))
}

/// Whether the PE header at `base` is this build's.
fn header_ok(base: usize) -> bool {
    let Some(pe) = read_u32(base + 0x3C).filter(|&o| o < 0x400).map(|o| base + o as usize) else { return false };
    read_u32(base).is_some_and(|w| w & 0xFFFF == 0x5A4D)
        && read_u32(pe) == Some(0x4550)
        && read_u32(pe + 8) == Some(STAMP)
        && read_u32(pe + 24 + 56) == Some(IMAGE_SIZE)
}

/// Whether the handler's bytes are this build's and lead to the lock, the
/// lock function and the unlock function these addresses name.
fn handler_leads_to_pair(code: &[u8; 44]) -> bool {
    let at = HANDLER.0;
    *code == HANDLER.1
        && rel(at + 18, &code[14..18]) == NATIVE_LOCK
        && rel(at + 26, &code[22..26]) == LOCK.0
        && rel(at + 44, &code[40..44]) == UNLOCK.0
}

fn handler_ok(base: usize) -> bool {
    let mut code = [0; 44];
    copy(base + HANDLER.0, &mut code) && handler_leads_to_pair(&code)
}

fn entry_at(base: usize, (rva, code): (usize, [u8; 8])) -> Entry {
    read8(base + rva).map_or(Entry::Other, |there| entry(&there, &code))
}

/// Follows a detoured entry through its stub.
fn detour_at(base: usize, (rva, code): (usize, [u8; 8])) -> Option<Detour> {
    let there = read8(base + rva)?;
    if entry(&there, &code) != Entry::Detoured {
        return None;
    }
    let stub = rel(base + rva + 5, &there[1..5]);
    let mut bytes = [0; 14];
    if !copy(stub, &mut bytes) {
        return None;
    }
    let target = jump_target(stub, &bytes);
    read8(target)?;
    let image = query(target).filter(|r| r.kind == 0x100_0000).map(|r| r.allocation);
    Some(Detour { stub_alloc: query(stub)?.allocation, target, target_image: image })
}

fn is_title(base: usize) -> bool {
    let exact = [LOCK, UNLOCK, GUID_OF].iter().all(|(rva, code)| holds(base + rva, code));
    exact || {
        let lock = detour_at(base, LOCK);
        entries_ok(
            entry_at(base, LOCK),
            entry_at(base, UNLOCK),
            entry_at(base, GUID_OF),
            header_ok(base),
            handler_ok(base),
            pair_compatible(lock, detour_at(base, UNLOCK), base),
            lock_alone_ok(lock, base),
        )
    }
}

/// The base sixm-host found the title at (`SIXM_TITLE_BASE`, hex).
fn parse_base(text: &str) -> Option<usize> {
    let t = text.trim();
    let digits = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
    usize::from_str_radix(digits, 16).ok().filter(|&b| b > 0x1_0000)
}

fn host_base() -> Option<usize> {
    std::env::var("SIXM_TITLE_BASE").ok().as_deref().and_then(parse_base)
}

fn larp_named() -> usize {
    // SAFETY: looks a loaded module up by name.
    unsafe { GetModuleHandleA(c"larp-image-b99f876b74d4a77f.dll".as_ptr().cast()) }
}

/// The title under the name larp and its forks give it, or where sixm-host
/// found it by its header.
fn named() -> Option<usize> {
    let base = larp_named();
    if base != 0 && is_title(base) {
        return Some(base);
    }
    host_base().filter(|&b| is_title(b))
}

/// Why the title isn't taken, for the log: each place it may be and how its
/// header and the three entries read there (the first 8 bytes found).
pub(crate) fn why_not_title() -> String {
    let mut places = Vec::new();
    let named = larp_named();
    if named != 0 { places.push(("by name", named)); }
    if let Some(b) = host_base() { places.push(("from the host", b)); }
    if places.is_empty() {
        return "no image by larp's name and no base from the host".into();
    }
    places.iter().map(|&(how, base)| {
        let bytes = |(rva, _): (usize, [u8; 8])| match read8(base + rva) {
            Some(b) => b.iter().map(|x| format!("{x:02x}")).collect::<String>(),
            None => "unreadable".into(),
        };
        format!("{how} at +{:x}: header {}, lock {:?} {}, unlock {:?} {}, guid {:?} {}, handler {}, pair {}",
            base & 0xFFFF_FFFF, if header_ok(base) { "this build" } else { "another" },
            entry_at(base, LOCK), bytes(LOCK), entry_at(base, UNLOCK), bytes(UNLOCK),
            entry_at(base, GUID_OF), bytes(GUID_OF),
            if handler_ok(base) { "same" } else { "other" },
            if pair_compatible(detour_at(base, LOCK), detour_at(base, UNLOCK), base) {
                "one runner's"
            } else if lock_alone_ok(detour_at(base, LOCK), base) {
                "lock into a runner's image"
            } else {
                "not shown compatible"
            })
    }).collect::<Vec<_>>().join("; ")
}

/// Walks all of memory where the title has another name: not for ticks.
fn find_title() -> Option<usize> {
    find_title_until(&AtomicBool::new(false))
}

fn find_title_until(stop: &AtomicBool) -> Option<usize> {
    if let Some(base) = named() { return Some(base); }
    // Under another name, or mapped by hand.
    let mut at = 0x1_0000;
    let mut last = 0;
    while let Some(r) = query(at) {
        if stop.load(Relaxed) {
            return None;
        }
        if r.state != 0x1_0000 && r.allocation != last {
            last = r.allocation;
            if is_title(last) {
                return Some(last);
            }
        }
        at = r.base.checked_add(r.size)?;
    }
    None
}

/// A ped's skeleton (its vtable+A8h).
const SKELETON: (usize, [u8; 8]) = (0x4E2_58A0, [0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xCE]);

/// Runs `f` on the skeleton of `ped`, under the lock natives take.
pub fn with_skeleton<T>(ped: Guid, f: impl FnOnce(usize) -> T) -> Option<T> {
    let base = title()?;
    if !holds(base + SKELETON.0, &SKELETON.1) {
        return None;
    }
    // SAFETY: the code at the functions is this build's; the pool is walked
    // under the lock natives take, and bounded.
    unsafe {
        let lock: extern "win64" fn(usize) = std::mem::transmute(base + LOCK.0);
        let unlock: extern "win64" fn(usize) = std::mem::transmute(base + UNLOCK.0);
        let guid_of: extern "win64" fn(usize, *mut u64, u32) = std::mem::transmute(base + GUID_OF.0);
        let skeleton: extern "win64" fn(usize) -> usize = std::mem::transmute(base + SKELETON.0);
        lock(base + NATIVE_LOCK);
        let mut found = None;
        let pool = *((base + POOLS + PEDS * 8) as *const usize);
        if pool != 0 {
            let items = *(pool as *const usize);
            let size = *((pool + 8) as *const u32) as usize;
            let capacity = (*((pool + 12) as *const u32) as usize).min(MOST);
            let flags = *((pool + 40) as *const *const u32);
            let mask = *((pool + 48) as *const u32);
            for i in 0..capacity {
                if *flags.add(i) & mask != mask {
                    continue;
                }
                let mut guid = [0u64; 2];
                guid_of(items + i * size, guid.as_mut_ptr(), 2);
                if guid[0] == ped.low && guid[1] == ped.high {
                    let s = skeleton(items + i * size);
                    if s != 0 {
                        found = Some(s);
                    }
                    break;
                }
            }
        }
        let out = found.map(f);
        unlock(base + NATIVE_LOCK);
        out
    }
}

#[cfg_attr(windows, link(name = "kernel32"))]
unsafe extern "win64" {
    pub(crate) fn VirtualAlloc(at: *const std::ffi::c_void, len: usize, kind: u32, protect: u32) -> *mut u8;
    fn VirtualProtect(at: *const u8, len: usize, protect: u32, old: *mut u32) -> i32;
    fn FlushInstructionCache(process: isize, at: *const u8, len: usize) -> i32;
    fn CreateToolhelp32Snapshot(flags: u32, process: u32) -> isize;
    fn Thread32First(snap: isize, e: *mut [u32; 7]) -> i32;
    fn Thread32Next(snap: isize, e: *mut [u32; 7]) -> i32;
    fn OpenThread(access: u32, inherit: i32, id: u32) -> isize;
    fn SuspendThread(t: isize) -> u32;
    fn ResumeThread(t: isize) -> u32;
    fn CloseHandle(h: isize) -> i32;
    fn GetCurrentThreadId() -> u32;
    fn GetCurrentProcessId() -> u32;
}

/// Writes the title's code at `at` with every other thread stopped.
pub(crate) fn patch(at: usize, code: &[u8]) {
    patch_many(&[(at, code)]);
}

/// Writes several places of the title's code with every other thread
/// stopped once for all of them.
pub(crate) fn patch_many(edits: &[(usize, &[u8])]) {
    let mut held = Vec::with_capacity(512);
    // SAFETY: every thread suspended here is resumed below; nothing between
    // allocates or locks. `at` is code of the title's the caller compared.
    unsafe {
        let snap = CreateToolhelp32Snapshot(4, 0);
        let mut e = [0u32; 7];
        e[0] = size_of_val(&e) as u32;
        let mut more = Thread32First(snap, &mut e);
        while more != 0 && held.len() < 512 {
            // THREADENTRY32: the thread's id at +8, its process's at +12.
            if e[3] == GetCurrentProcessId() && e[2] != GetCurrentThreadId() {
                let t = OpenThread(2, 0, e[2]);
                if t != 0 {
                    SuspendThread(t);
                    held.push(t);
                }
            }
            more = Thread32Next(snap, &mut e);
        }
        CloseHandle(snap);
        for &(at, code) in edits {
            let mut old = 0;
            if VirtualProtect(at as *const u8, code.len(), 0x40, &mut old) != 0 {
                std::ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, code.len());
                VirtualProtect(at as *const u8, code.len(), old, &mut old);
                FlushInstructionCache(-1, at as *const u8, code.len());
            }
        }
        for t in held {
            ResumeThread(t);
            CloseHandle(t);
        }
    }
}

/// Every ped there is; `None` on a build this does not know.
pub fn peds() -> Option<Vec<Guid>> {
    all(PEDS,false)
}

/// Every vehicle there is, likewise.
pub fn vehicles() -> Option<Vec<Guid>> {
    all(VEHICLES,false)
}

/// Unlike the best-effort traffic list, a binding snapshot must never silently
/// turn an unavailable/truncated pool or unreadable handle into a missing car.
pub fn ped_snapshot() -> Option<Vec<Guid>> { all(PEDS,true) }

pub fn vehicle_snapshot() -> Option<Vec<Guid>> { all(VEHICLES,true) }

fn all(which: usize, strict: bool) -> Option<Vec<Guid>> {
    let base = title()?;
    let mut found = Vec::new();
    let mut complete=false;
    // SAFETY: the code at the three functions is this build's; the pool's
    // layout is read under the lock natives take, and bounded.
    unsafe {
        let lock: extern "win64" fn(usize) = std::mem::transmute(base + LOCK.0);
        let unlock: extern "win64" fn(usize) = std::mem::transmute(base + UNLOCK.0);
        let guid_of: extern "win64" fn(usize, *mut u64, u32) = std::mem::transmute(base + GUID_OF.0);
        lock(base + NATIVE_LOCK);
        let pool = *((base + POOLS + which * 8) as *const usize);
        if pool != 0 {
            let items = *(pool as *const usize);
            let size = *((pool + 8) as *const u32) as usize;
            let raw_capacity = *((pool + 12) as *const u32) as usize;
            let capacity = raw_capacity.min(MOST);
            let flags = *((pool + 40) as *const *const u32);
            let mask = *((pool + 48) as *const u32);
            complete=raw_capacity<=MOST && size>0 && items!=0 && !flags.is_null() && mask!=0;
            let scan = if strict && !complete { 0 } else { capacity };
            for i in 0..scan {
                if *flags.add(i) & mask != mask {
                    continue;
                }
                let mut guid = [0u64; 2];
                guid_of(items + i * size, guid.as_mut_ptr(), 2);
                let g = Guid { low: guid[0], high: guid[1] };
                if g.is_some() {
                    found.push(g);
                } else { complete=false; }
            }
        }
        unlock(base + NATIVE_LOCK);
    }
    (!strict || complete).then_some(found)
}

/// Runs `f` on `ped`'s pool item (its entity), under the lock natives take.
pub fn with_item<T>(ped: Guid, f: impl FnOnce(usize) -> T) -> Option<T> {
    let base = title()?;
    // SAFETY: as `with_skeleton`: this build's functions, the pool walked
    // under the lock natives take, and bounded.
    unsafe {
        let lock: extern "win64" fn(usize) = std::mem::transmute(base + LOCK.0);
        let unlock: extern "win64" fn(usize) = std::mem::transmute(base + UNLOCK.0);
        let guid_of: extern "win64" fn(usize, *mut u64, u32) = std::mem::transmute(base + GUID_OF.0);
        lock(base + NATIVE_LOCK);
        let mut found = None;
        let pool = *((base + POOLS + PEDS * 8) as *const usize);
        if pool != 0 {
            let items = *(pool as *const usize);
            let size = *((pool + 8) as *const u32) as usize;
            let capacity = (*((pool + 12) as *const u32) as usize).min(MOST);
            let flags = *((pool + 40) as *const *const u32);
            let mask = *((pool + 48) as *const u32);
            for i in 0..capacity {
                if *flags.add(i) & mask != mask {
                    continue;
                }
                let mut guid = [0u64; 2];
                guid_of(items + i * size, guid.as_mut_ptr(), 2);
                if guid[0] == ped.low && guid[1] == ped.high {
                    found = Some(items + i * size);
                    break;
                }
            }
        }
        let out = found.map(f);
        unlock(base + NATIVE_LOCK);
        out
    }
}


/// Runs `f(title base)` with the title's native lock held (the lock natives
/// run under). `None` when the title or its lock functions do not check out.
pub(crate) fn with_native_lock<T>(f: impl FnOnce(usize) -> T) -> Option<T> {
    let base = title()?;
    // SAFETY: title() verified the lock entry points.
    unsafe {
        let lock: extern "win64" fn(usize) = std::mem::transmute(base + LOCK.0);
        let unlock: extern "win64" fn(usize) = std::mem::transmute(base + UNLOCK.0);
        lock(base + NATIVE_LOCK);
        let out = f(base);
        unlock(base + NATIVE_LOCK);
        Some(out)
    }
}

/// Where an entity stands among the game's: its pool and its place in it, as the low 22 bits of a handle
/// to it. None on a build these addresses are not for, or for anything else.
pub(crate) fn place_of(entity: usize) -> Option<u32> {
    let base = title()?;
    let number = |at: usize, len: usize| {
        let mut b = [0u8; 8];
        copy(at, &mut b[..len]).then(|| u64::from_le_bytes(b) as usize)
    };
    (0..31usize).find_map(|which| {
        let pool = number(base + POOLS + which * 8, 8).filter(|&p| p > 0xFFFF)?;
        let (items, stride, capacity) = (number(pool, 8)?, number(pool + 8, 4)?, number(pool + 12, 4)?);
        place_in(items, stride, capacity, entity).map(|i| (which << 17 | i) as u32)
    })
}

fn place_in(items: usize, stride: usize, capacity: usize, entity: usize) -> Option<usize> {
    let sound = items > 0xFFFF && (0x40..0x10000).contains(&stride) && (1..0x1FFFF).contains(&capacity);
    let offset = entity.checked_sub(items).filter(|_| sound)?;
    (offset % stride == 0 && offset / stride < capacity).then(|| offset / stride)
}

#[test]
fn an_entity_is_found_by_its_place_in_a_pool() {
    let at = 0x1_0000_0000;
    assert_eq!(place_in(at, 0x200, 8000, at), Some(0));
    assert_eq!(place_in(at, 0x200, 8000, at + 0x200 * 7999), Some(7999));
    for wrong in [at - 0x200, at + 0x200 * 8000, at + 0x10] {
        assert_eq!(place_in(at, 0x200, 8000, wrong), None);
    }
    assert_eq!(place_in(0, 0x200, 8000, 0), None);
    assert_eq!(place_in(at, 0, 8000, at), None);
}

/// Runs `f(title base, item)` on slot `slot` of the object pool, under the lock
/// natives take, if `generation` still has it.
pub(crate) fn with_object<T>(slot: usize, generation: u32, f: impl FnOnce(usize, usize) -> T) -> Option<T> {
    with_native_lock(|base| {
        // SAFETY: as `with_item`: this build's pool, under the lock, in bounds.
        unsafe {
            let pool = *((base + POOLS + OBJECTS * 8) as *const usize);
            if pool == 0 || slot >= *((pool + 12) as *const u32) as usize {
                return None;
            }
            let flag = *(*((pool + 40) as *const *const u32)).add(slot);
            let mask = *((pool + 48) as *const u32);
            let item = *(pool as *const usize) + slot * *((pool + 8) as *const u32) as usize;
            // +0x30: what kind of entity it is, 4 an object.
            (mask != 0 && flag & mask == mask && flag >> 17 & 0x3ff == generation && *((item + 0x30) as *const u8) == 4)
                .then(|| f(base, item))
        }
    })?
}

/// Runs `f` on an object's skeleton, if it has one: its class (the table at
/// title+0x633E180) finds it by the same function as a ped's. And on the one
/// its breakable part has (+0xF0, then +0x10: that function's other answer),
/// when that is another with as many bones.
pub(crate) fn with_object_skeleton<T>(
    slot: usize,
    generation: u32,
    f: impl FnOnce(usize, Option<usize>) -> T,
) -> Option<T> {
    with_object(slot, generation, |base, item| {
        if !holds(base + SKELETON.0, &SKELETON.1) {
            return None;
        }
        // SAFETY: the code there is this build's; the lock it needs is held.
        let s = unsafe {
            let skeleton: extern "win64" fn(usize) -> usize = std::mem::transmute(base + SKELETON.0);
            skeleton(item)
        };
        let word = |at: usize| {
            let mut b = [0; 8];
            copy(at, &mut b).then(|| usize::from_le_bytes(b)).filter(|p| *p != 0)
        };
        let count = |s: usize| word(s + 0x1D8).map(|n| n as u32);
        let other = word(item + 0xF0)
            .and_then(|part| word(part + 0x10))
            .filter(|o| *o != s && s != 0 && count(*o).is_some() && count(*o) == count(s));
        (s != 0).then(|| f(s, other))
    })?
}

/// How the title puts a bone its physics hold: the link's place under the
/// bone's rest. Where it frees the table of those as the object goes, whoever
/// made it. And how it gives an object such a table, of turns of nothing, where
/// it has none: from the title's own memory, as only that can be freed there.
const REST_PUT: (usize, [u8; 8]) = (0x4E3_5050, [0x48, 0x83, 0xEC, 0x28, 0xC5, 0xF8, 0x29, 0x7C]);
const REST_FREED: (usize, [u8; 8]) = (0x268_E2E8, [0x48, 0x8B, 0x8E, 0x48, 0x01, 0x00, 0x00, 0x48]);
const REST_MADE: (usize, [u8; 13]) = (0x1A0_E5D0, [0x56, 0x57, 0x48, 0x83, 0xEC, 0x48, 0x83, 0xB9, 0x44, 0x01, 0x00, 0x00, 0x00]);

/// Runs `f` on the physics of an object, if it has some of its own: from what
/// is drawn of it (+0x38), +0x170, which points back at that by +0x100. `f` also
/// gets what has the title make its table of rests.
pub(crate) fn with_object_physics<T>(slot: usize, generation: u32, f: impl FnOnce(usize, &dyn Fn()) -> T) -> Option<T> {
    with_object(slot, generation, |base, item| {
        let word = |at: usize| {
            let mut b = [0; 8];
            copy(at, &mut b).then(|| usize::from_le_bytes(b)).filter(|p| *p != 0)
        };
        if !holds(base + REST_PUT.0, &REST_PUT.1)
            || !holds(base + REST_FREED.0, &REST_FREED.1)
            || !matches_code(REST_MADE.0, &REST_MADE.1)
        {
            return None;
        }
        let drawn = word(item + 0x38)?;
        let physics = word(drawn + 0x170)?;
        let make = || {
            // SAFETY: this build's code, given a live object's physics under the
            // lock natives take. It does nothing where there is a table.
            unsafe {
                let made: extern "win64" fn(usize) = std::mem::transmute(base + REST_MADE.0);
                made(physics);
            }
        };
        (word(physics + 0x100) == Some(drawn)).then(|| f(physics, &make))
    })?
}

/// How the title looks up what an entity hangs on, by the id at +0x9C; and
/// where it keeps that, the bone, and the place and turn under it (as
/// title+0xADF7B0 writes them: +0x10, +0x148, +0x50 and +0x60).
const HUNG: (usize, [u8; 8]) = (0x4DE_6250, [0xB8, 0x11, 0x05, 0x00, 0x00, 0x48, 0x8D, 0x15]);
const HUNG_ON: (usize, [u8; 4]) = (0xAD_F7FE, [0x48, 0x89, 0x5E, 0x10]);
const HUNG_BONE: (usize, [u8; 8]) = (0xAD_F80C, [0xC5, 0xF9, 0x7E, 0x86, 0x48, 0x01, 0x00, 0x00]);
const HUNG_AT: (usize, [u8; 20]) = (
    0xAD_F82F,
    [
        0xC5, 0xF8, 0x28, 0x47, 0x20, 0xC5, 0xF8, 0x29, 0x46, 0x50, 0xC5, 0xF8, 0x28, 0x47, 0x30, 0xC5, 0xF8, 0x29,
        0x46, 0x60,
    ],
);

/// An object that hangs on somebody: from which bone (-1: none), and where and
/// how it is turned under that.
pub(crate) struct Hung {
    pub guid: Guid,
    pub bone: i16,
    pub place: [f32; 3],
    pub turn: [f32; 4],
}

/// The objects that hang on `ped`. `None` where it can't be read.
pub(crate) fn hung_on(ped: Guid) -> Option<Vec<Hung>> {
    if !matches_code(HUNG.0, &HUNG.1)
        || !matches_code(HUNG_ON.0, &HUNG_ON.1)
        || !matches_code(HUNG_BONE.0, &HUNG_BONE.1)
        || !matches_code(HUNG_AT.0, &HUNG_AT.1)
    {
        return None;
    }
    let holder = with_item(ped, |item| item)?;
    with_native_lock(|base| {
        let mut found = Vec::new();
        // SAFETY: as `with_object`: this build's pool and functions, under the
        // lock natives take, in bounds. `holder` is only compared.
        unsafe {
            let hung: extern "win64" fn(u32) -> usize = std::mem::transmute(base + HUNG.0);
            let guid_of: extern "win64" fn(usize, *mut u64, u32) = std::mem::transmute(base + GUID_OF.0);
            let pool = *((base + POOLS + OBJECTS * 8) as *const usize);
            if pool == 0 {
                return None;
            }
            let items = *(pool as *const usize);
            let size = *((pool + 8) as *const u32) as usize;
            let capacity = *((pool + 12) as *const u32) as usize;
            let flags = *((pool + 40) as *const *const u32);
            let mask = *((pool + 48) as *const u32);
            if items == 0 || flags.is_null() || mask == 0 || capacity > 1 << 17 {
                return None;
            }
            for i in 0..capacity {
                let item = items + i * size;
                if *flags.add(i) & mask != mask || *((item + 0x30) as *const u8) != 4 {
                    continue;
                }
                let by = hung(*((item + 0x9C) as *const u32));
                let mut on = [0; 8];
                if by == 0 || !copy(by + 0x10, &mut on) || usize::from_le_bytes(on) != holder {
                    continue;
                }
                let (mut bone, mut raw) = ([0; 2], [0; 32]);
                if !copy(by + 0x148, &mut bone) || !copy(by + 0x50, &mut raw) {
                    continue;
                }
                let f = |k: usize| f32::from_le_bytes([raw[k * 4], raw[k * 4 + 1], raw[k * 4 + 2], raw[k * 4 + 3]]);
                let mut guid = [0u64; 2];
                guid_of(item, guid.as_mut_ptr(), 2);
                found.push(Hung {
                    guid: Guid { low: guid[0], high: guid[1] },
                    bone: i16::from_le_bytes(bone),
                    place: [f(0), f(1), f(2)],
                    turn: [f(4), f(5), f(6), f(7)],
                });
            }
        }
        Some(found)
    })?
}

/// The script guid of an object: the game makes one if it has none.
pub(crate) fn object_guid(slot: usize, generation: u32) -> Option<Guid> {
    let guid = with_object(slot, generation, |base, item| {
        let mut guid = [0u64; 2];
        // SAFETY: title() verified the function; the lock it needs is held.
        unsafe {
            let guid_of: extern "win64" fn(usize, *mut u64, u32) = std::mem::transmute(base + GUID_OF.0);
            guid_of(item, guid.as_mut_ptr(), 2);
        }
        Guid { low: guid[0], high: guid[1] }
    })?;
    guid.is_some().then_some(guid)
}

/// Recheck guarded entry bytes without calling the target.
pub(crate) fn matches_code(rva: usize, bytes: &[u8]) -> bool {
    let Some(at) = title().and_then(|base| base.checked_add(rva)) else { return false };
    !bytes.is_empty() && readable(at, bytes.len())
        // SAFETY: the byte range in the build-checked title is readable.
        && unsafe { std::slice::from_raw_parts(at as *const u8, bytes.len()) } == bytes
}

/// A fresh engine receipt names a pool item, not a script handle.
#[allow(dead_code)]
pub(crate) enum CreatedKind { Ped, Vehicle }

fn item_slot(items: usize, stride: usize, capacity: usize, item: usize) -> Option<usize> {
    if items == 0 || stride == 0 || capacity == 0 || capacity > MOST {
        return None;
    }
    // A malformed pool must not wrap the range back into low memory.
    items.checked_add(stride.checked_mul(capacity)?)?;
    let offset = item.checked_sub(items)?;
    if offset % stride != 0 || offset / stride >= capacity {
        return None;
    }
    Some(offset / stride)
}

/// Resolve a verified creation receipt without scanning unrelated entities.
///
/// # Safety
/// Use only on the game thread outside the native lock. The caller must hold
/// an engine lifetime proof that this exact incarnation reached the active
/// pool and cannot be freed/reused through this call. A raw callback pointer
/// carried to a later tick is not such a proof.
#[allow(dead_code)]
pub(crate) unsafe fn guid_for_created(kind: CreatedKind, item: usize) -> Option<Guid> {
    let base = title()?;
    let which = match kind { CreatedKind::Ped => PEDS, CreatedKind::Vehicle => VEHICLES };
    let entry = base.checked_add(POOLS + which * 8)?;
    if !readable(entry, size_of::<usize>()) {
        return None;
    }
    // SAFETY: title() verified the three entry points. The caller guarantees
    // thread and incarnation; the lock protects the active pool and flags.
    unsafe {
        let lock: extern "win64" fn(usize) = std::mem::transmute(base + LOCK.0);
        let unlock: extern "win64" fn(usize) = std::mem::transmute(base + UNLOCK.0);
        let guid_of: extern "win64" fn(usize, *mut u64, u32) = std::mem::transmute(base + GUID_OF.0);
        lock(base + NATIVE_LOCK);
        let out = (|| {
            let pool = (entry as *const usize).read();
            if pool % std::mem::align_of::<usize>() != 0 || !readable(pool, 52) { return None; }
            let items = (pool as *const usize).read();
            let stride = ((pool + 8) as *const u32).read() as usize;
            let capacity = ((pool + 12) as *const u32).read() as usize;
            let flags = ((pool + 40) as *const usize).read();
            let mask = ((pool + 48) as *const u32).read();
            let slot = item_slot(items, stride, capacity, item)?;
            let flag = flags.checked_add(slot.checked_mul(size_of::<u32>())?)?;
            if mask == 0 || flags == 0 || flag % std::mem::align_of::<u32>() != 0 || !readable(flag, size_of::<u32>())
                || (flag as *const u32).read() & mask != mask
            {
                return None;
            }
            if !readable(item, size_of::<usize>()) { return None; }
            let mut words = [0u64; 2];
            guid_of(item, words.as_mut_ptr(), 2);
            let guid = Guid { low: words[0], high: words[1] };
            guid.is_some().then_some(guid)
        })();
        unlock(base + NATIVE_LOCK);
        out
    }
}

#[cfg(test)]
#[test]
fn checked_pool_slot_requires_an_exact_bounded_item_base() {
    assert_eq!(item_slot(0x20000, 0x80, 3, 0x20100), Some(2));
    assert_eq!(item_slot(0x20000, 0x80, 3, 0x20101), None);
    assert_eq!(item_slot(0x20000, 0x80, 3, 0x20180), None);
    assert_eq!(item_slot(0x20000, 0x80, 3, 0x10000), None);
    assert_eq!(item_slot(0x20000, 0, 3, 0x20000), None);
    assert_eq!(item_slot(0x20000, 0x80, MOST + 1, 0x20000), None);
    assert_eq!(item_slot(usize::MAX - 16, 0x80, 3, usize::MAX - 16), None);
}

/// Whether `n` bytes at `at` can be read: a byte of each page is.
pub fn readable(at: usize, n: usize) -> bool {
    let Some(last) = at.checked_add(n.saturating_sub(1)).filter(|&l| l < 0x7FFF_FFFF_0000) else { return false };
    let byte = |at| copy(at, &mut [0]);
    byte(at) && (at / 4096 + 1..=last / 4096).all(|page| byte(page * 4096))
}

#[cfg(test)]
#[test]
fn memory_is_asked_about_a_page_at_a_time_and_quickly() {
    // SAFETY: address space of our own: three pages, the last not committed.
    let p = unsafe {
        let p = VirtualAlloc(std::ptr::null(), 3 * 4096, 0x2000, 1) as usize;
        assert!(p != 0 && !VirtualAlloc(p as *const _, 2 * 4096, 0x1000, 4).is_null());
        p
    };
    assert!(readable(p, 1) && readable(p + 4095, 2) && readable(p + 8, 2 * 4096 - 8));
    assert!(!readable(p, 2 * 4096 + 1) && !readable(p + 2 * 4096, 1) && !readable(p + 4096, 2 * 4096));
    assert!(!readable(0, 8) && !readable(0x10, 8) && !readable(usize::MAX - 3, 8) && !readable(0x7FFF_FFFF_FFF0, 8));
    assert!(holds(p, &[0; 8]) && !holds(p, &[1; 8]) && !holds(p + 2 * 4096 - 4, &[0; 8]));
    // In the middle of 4 GB, as in the title's heaps: not a walk of it.
    // SAFETY: as above.
    let big = unsafe { VirtualAlloc(std::ptr::null(), 4 << 30, 0x3000, 4) } as usize;
    if big != 0 {
        let started = std::time::Instant::now();
        assert!((0..1000).all(|i| readable(big + (i << 21), 8)));
        assert!(started.elapsed().as_millis() < 500, "{:?}", started.elapsed());
    }
}

// Read counters only. Neither a title call nor a retained engine pointer.
// A sampled free slot isn't a reservation against another producer.
fn header<const N: usize>(global: usize, offset: usize) -> Option<[u8; N]> {
    let addr = title()?.checked_add(global)?;
    let mut ptr = [0; 8];
    let mut out = [0; N];
    let mut again = [0; 8];
    if !copy(addr, &mut ptr) { return None; }
    let at = usize::from_le_bytes(ptr).checked_add(offset)?;
    (copy(at, &mut out) && copy(addr, &mut again) && ptr == again).then_some(out)
}
fn word(buf: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(buf[i..i+4].try_into().unwrap())
}
fn checked(rva: usize, bytes: &[u8]) -> bool {
    let mut buf = [0; 16];
    title().is_some_and(|b| copy(b + rva, &mut buf[..bytes.len()]) && &buf[..bytes.len()] == bytes)
}
fn counts(global: usize) -> Option<(u32,u32)> {
    let h = header::<8>(global, 12)?;
    let (cap, used) = (word(&h,0), word(&h,4));
    (cap != 0 && used <= cap).then_some((used, cap))
}
fn requests() -> Option<[u8; 112]> {
    (checked(0x115b32f, &[0x4c,0x8b,0x25,0x9a,0x89,0x97,0x09])
        && checked(0x115b425, &[0x41,0x8b,0x74,0x24,0x18,0x41,0x8b,0x6c,0x24,0x1c]))
        .then(|| header(0xaad3cd0, 24))?
}
fn records() -> Option<(u32,u32)> {
    if !checked(0xc50873, &[0x48,0x8b,0x0d,0xce,0x8e,0x64,0x08])
        || !checked(0xc50893, &[0x48,0x8b,0x41,0x20,0x3d,0xfe,0xff,1,0])
        || !checked(0xc508c7, &[0xf0,0xff,0x41,0x10])
        || !checked(0x5b5cb92, &[0x48,0x8b,5,0xaf,0xcb,0x73,3,0x8b,0x58,0x0c]) { return None; }
    let h = header::<28>(0x9299748,8)?;
    let (cap, used, head) = (word(&h,4), word(&h,8), word(&h,24));
    if word(&h,0) != 1536 || cap == 0 || cap > 0x1fffe || used > cap { return None; }
    Some((if head == 0x1fffe { cap } else { used }, cap))
}

/// The two settings the title's limit on people is made of (title+4E4BC80):
/// far fewer than the pool holds would stop every new person.
fn people_setting() -> Option<(u32,u32)> {
    if !checked(0x4e4bc84, &[0x48,0x8b,0x05,0x65,0x32,0xd7,5,0x48,0x8b,0x40,0x20,0x8b,0x50,0x58,0x8b,0x48]) { return None; }
    let table = usize::from_le_bytes(header::<8>(0xabbeef0,0x20)?);
    let mut both = [0; 8];
    copy(table.checked_add(0x58)?, &mut both).then(|| (word(&both,0), word(&both,4)))
}
/// People requests the game holds in its line now (queued and promised),
/// for the create line's log. Counters only.
pub(crate) fn people_waiting() -> Option<u32> {
    let q = requests()?;
    let promised = (checked(0x115b980, &[0x48,0x83,0xc1,0x60,0xe8,0x17,0xf4,0xc9,0])
        && checked(0x1dfae37, &[0xff,0x41,4])).then(|| word(&q,76)).unwrap_or(0);
    Some(word(&q,4).saturating_add(promised))
}
/// The same, only when both counts can be read: what `tailor` takes as the
/// requests the game still has to answer. That none is left to come when it
/// reads 0 is checked in the game by E107, not before.
pub(crate) fn people_line() -> Option<u32> {
    let q = requests()?;
    (checked(0x115b980, &[0x48,0x83,0xc1,0x60,0xe8,0x17,0xf4,0xc9,0])
        && checked(0x1dfae37, &[0xff,0x41,4])).then(|| word(&q,4).saturating_add(word(&q,76)))
}
pub(crate) fn request_room() -> Option<u32> {
    let q = requests()?;
    let (used, cap) = records()?;
    Some(room_left(cap,used,word(&q,0),word(&q,4)))
}
fn room_left(cap:u32, used:u32, size:u32, queued:u32) -> u32 {
    cap.saturating_sub(used).min(size.saturating_sub(queued))
}
#[cfg(test)]
#[test]
fn tighter_resource_wins() {
    assert_eq!(room_left(64,63,64,5),1);
    assert_eq!(room_left(64,1,64,64),0);
    assert_eq!(room_left(64,65,64,1),0);
}

pub(crate) fn people_snapshot() -> String {
    let pair = |v: Option<(u32,u32)>| v.map_or_else(|| "na".to_string(), |(a,b)| format!("{a}_{b}"));
    let mut out = format!("req={} ", pair(records()));
    if let Some(q) = requests() {
        out += &format!("q={}_{} ", word(&q,4),word(&q,0));
        if checked(0x115b980, &[0x48,0x83,0xc1,0x60,0xe8,0x17,0xf4,0xc9,0])
            && checked(0x1dfae37, &[0xff,0x41,4]) {
            out += &format!("promises={}_{} ",word(&q,76),word(&q,72));
        }
        if checked(0x3b4aa9a, &[0x8b,0x81,0x84,0,0,0])
            && checked(0x3b4aaae, &[0x8b,0xb9,0x80,0,0,0])
            && checked(0x3b4aac4, &[0xc7,0x46,0x74,0,0,0,0]) {
            out += &format!("selected={} budget={}_{} ",word(&q,92),word(&q,104),word(&q,108));
        }
    } else { out += "q=na "; }
    if checked(0x3b4aab4, &[0x48,0x8b,0x0d,0x75,2,0xe6,5])
        && checked(0x3f30890, &[0x0f,0xb7,0x81,0x52,0x39,0,0,0x66,0x83,0xf8,0x63])
        && checked(0x3f3089d, &[0x0f,0xb7,0x81,0x50,0x39,0,0,0x66,0x3d,0xcc,1])
        && let Some(h) = header::<4>(0x99aad30,0x3950) {
        out += &format!("work={}_460 burst={}_100 ",word(&h,0)&65535,word(&h,0)>>16);
    }
    let ped = checked(0x4e4bc59, &[0x48,0x8b,0x0d,0xb8,0xac,0xd6,5,0x2b,0x41,0x10])
        && checked(0x4e4bca1, &[0x48,0x8b,0x0d,0x70,0xac,0xd6,5,0x8b,0x49,0x0c]);
    let script = checked(0xcb594d, &[0x48,0x8b,0x0d,0x84,0xf6,0xf0,6])
        && checked(0xcb599a, &[0xf0,0xff,0x41,0x10]);
    out += &format!("ped={} script={} ",pair(if ped {counts(0xabb6918)} else {None}),
        pair(if script {counts(0x7bc4fd8)} else {None}));
    out += &format!("limit={} ",pair(people_setting()));
    // Free records for the conditional resource gates in title+184A330,
    // in instruction order (one entry per distinct global). No heap walks.
    let free = [
        (0x184a3cf,0x99AAD48),
        (0x184a3f0,0x99AAD50),
        (0x184a4e7,0x99AAD58),
        (0x184a50e,0x99AAD60),
        (0x184a5dc,0x99AAD68),
        (0x184a60d,0x99AAD70),
        (0x184a629,0x99AAD78),
        (0x184a669,0x99AAD80),
        (0x184a68e,0x99AAD88),
        (0x184a6bb,0x99AAD98),
        (0x184a6d2,0xA21B6A0),
        (0x184a6e9,0x99AADA0),
        (0x184a71c,0x99AADA8),
        (0x184a738,0x99AADB0),
        (0x184a754,0x99AADB8),
        (0x184a770,0xA4B9970),
        (0x184a790,0x99AADC0),
        (0x184a7af,0x99AADC8),
        (0x184a7cd,0x99AADD0),
        (0x184a7ed,0x99AB7A8),
        (0x184a80c,0x99AADD8),
        (0x184a82b,0x99AADE0),
        (0x184a84b,0x99AADE8),
        (0x184a88e,0xAAD4590),
        (0x184a8a9,0x99AADF0),
        (0x184a8c0,0x99AADF8),
        (0x184abf7,0x99AAE08),
        (0x184ac18,0x99AAE00),
        (0x184b1a6,0x99AAE10),
    ].map(|(rva, global): (usize,usize)| {
        let mut sig = [0x48,0x8b,5,0,0,0,0];
        sig[3..].copy_from_slice(&((global-rva-7) as u32).to_le_bytes());
        if checked(rva,&sig) && let Some((n,c))=counts(global) {
            return format!("{:04x}", (c-n).min(0xfffe));
        }
        "ffff".to_string()
    });
    out + "free=" + &free.join("")
}

// Aggregate pressure only. Even clear counters cannot prove request completion.
pub(crate) fn ped_drained() -> Option<bool> {
    if !checked(0x115b980, &[0x48,0x83,0xc1,0x60,0xe8,0x17,0xf4,0xc9,0])
        || !checked(0x1dfae37, &[0xff,0x41,4]) { return None; }
    let q = requests()?;
    Some(word(&q,4) == 0 && word(&q,76) == 0 && records()?.0 == 0)
}

#[cfg(test)]
mod found {
    use super::*;

    #[test]
    fn a_title_not_there_yet_is_found_later() {
        let slot = OnceLock::new();
        assert_eq!(kept(&slot, || None), None);
        assert_eq!(kept(&slot, || Some(7)), Some(7), "an early miss was kept");
        assert_eq!(kept(&slot, || panic!("looked again")), Some(7));
    }
}

#[cfg(test)]
mod search_stop {
    use std::sync::atomic::AtomicBool;

    /// A search told to stop ends before its first region: an unload never waits out a walk.
    #[test]
    fn a_stopped_search_ends_at_once() {
        let started = std::time::Instant::now();
        assert_eq!(super::find_title_until(&AtomicBool::new(true)), None);
        assert!(started.elapsed() < std::time::Duration::from_millis(50));
    }
}

#[cfg(test)]
mod title_tests {
    use super::*;

    const LOCK_CODE: [u8; 8] = LOCK.1;
    const UNLOCK_CODE: [u8; 8] = UNLOCK.1;

    fn detoured(code: [u8; 8]) -> [u8; 8] {
        let mut b = code;
        b[..5].copy_from_slice(&[0xE9, 0x10, 0x20, 0x30, 0x40]);
        b
    }

    #[test]
    fn a_runner_detour_over_the_first_five_bytes_is_told_from_other_code() {
        assert_eq!(entry(&LOCK_CODE, &LOCK_CODE), Entry::Same);
        assert_eq!(entry(&detoured(LOCK_CODE), &LOCK_CODE), Entry::Detoured);
        assert_eq!(entry(&detoured(UNLOCK_CODE), &UNLOCK_CODE), Entry::Detoured);
        let mut other = detoured(LOCK_CODE);
        other[6] ^= 0xFF;
        assert_eq!(entry(&other, &LOCK_CODE), Entry::Other);
        assert_eq!(entry(&[0xCC; 8], &LOCK_CODE), Entry::Other);
        let mut abs = LOCK_CODE;
        abs[..2].copy_from_slice(&[0xFF, 0x25]);
        assert_eq!(entry(&abs, &LOCK_CODE), Entry::Other);
    }

    /// LMB 0.8.1's lock as the #1452 log read it: the jump, then int3 over
    /// the rest of the entry (`larp_loader::replace`).
    #[test]
    fn a_runner_replacement_with_traps_after_the_jump_is_a_detour() {
        let lmb = [0xE9, 0xFB, 0xBC, 0x2C, 0xFE, 0xCC, 0xCC, 0xCC];
        assert_eq!(entry(&lmb, &LOCK_CODE), Entry::Detoured);
        let mut part = lmb;
        part[7] = 0x90;
        assert_eq!(entry(&part, &LOCK_CODE), Entry::Other);
        assert_eq!(entry(&[0xCC; 8], &LOCK_CODE), Entry::Other);
    }

    #[test]
    fn only_a_whole_detoured_pair_with_every_proof_is_taken() {
        use Entry::*;
        // Exact everywhere: as before.
        assert!(entries_ok(Same, Same, Same, false, false, false, false));
        // Larp-More-Better: both detoured, every proof there.
        assert!(entries_ok(Detoured, Detoured, Same, true, true, true, false));
        // A mixed exact/detoured pair without the lock followed into a
        // runner's image: never, whatever else holds.
        assert!(!entries_ok(Detoured, Same, Same, true, true, true, false));
        assert!(!entries_ok(Same, Detoured, Same, true, true, true, false));
        // Each proof missing alone keeps the pool off.
        assert!(!entries_ok(Detoured, Detoured, Same, false, true, true, false));
        assert!(!entries_ok(Detoured, Detoured, Same, true, false, true, false));
        assert!(!entries_ok(Detoured, Detoured, Same, true, true, false, false));
        assert!(!entries_ok(Detoured, Detoured, Detoured, true, true, true, false));
        assert!(!entries_ok(Other, Other, Same, true, true, true, false));
    }

    /// LMB 0.8.1 (#1452): the lock alone replaced, the title's own unlock.
    #[test]
    fn a_lock_replaced_alone_is_taken_only_while_the_titles_handler_runs_that_pair() {
        use Entry::*;
        assert!(entries_ok(Detoured, Same, Same, true, true, false, true));
        // Without the handler, the header or the exact guid entry: off.
        assert!(!entries_ok(Detoured, Same, Same, true, false, false, true));
        assert!(!entries_ok(Detoured, Same, Same, false, true, false, true));
        assert!(!entries_ok(Detoured, Same, Other, true, true, false, true));
        // Not followed into a runner's image: off.
        assert!(!entries_ok(Detoured, Same, Same, true, true, false, false));
        // The proof is for the lock alone: not an unlock replaced alone, nor
        // a pair that wasn't shown to be one runner's, nor unknown code.
        assert!(!entries_ok(Same, Detoured, Same, true, true, false, true));
        assert!(!entries_ok(Detoured, Detoured, Same, true, true, false, true));
        assert!(!entries_ok(Other, Same, Same, true, true, false, true));
    }

    #[test]
    fn a_lock_alone_must_go_into_an_image_that_isnt_the_title() {
        let title = 0x7ff0_0000_0000;
        let d = |target, target_image| Some(Detour { stub_alloc: 0x10_0000, target, target_image });
        assert!(lock_alone_ok(d(0x7ff6_0000_1000, Some(0x7ff6_0000_0000)), title));
        assert!(!lock_alone_ok(d(0x50_1000, None), title));
        assert!(!lock_alone_ok(d(title + 0x10, Some(title)), title));
        assert!(!lock_alone_ok(None, title));
    }

    #[test]
    fn a_jump_goes_on_through_a_relay_or_ends_where_it_lands() {
        let mut relay = [0xFF, 0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        relay[6..].copy_from_slice(&0x7ff6_1234_5678u64.to_le_bytes());
        assert_eq!(jump_target(0x7ff0_0000_1000, &relay), 0x7ff6_1234_5678);
        // The hook itself (here its first bytes, `push rsi; ...`).
        let hook = [0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xCE, 0, 0, 0, 0, 0, 0];
        assert_eq!(jump_target(0x7ff6_0000_2000, &hook), 0x7ff6_0000_2000);
    }

    #[test]
    fn a_pair_is_compatible_only_from_one_stub_block_into_one_other_image() {
        let title = 0x7ff0_0000_0000;
        let d = |stub_alloc, target, target_image| Some(Detour { stub_alloc, target, target_image });
        let runner = Some(0x7ff6_0000_0000);
        assert!(pair_compatible(d(0x10_0000, 0x7ff6_0000_1000, runner), d(0x10_0000, 0x7ff6_0000_2000, runner), title));
        // Not followed, or only one of them.
        assert!(!pair_compatible(None, d(0x10_0000, 0x7ff6_0000_2000, runner), title));
        assert!(!pair_compatible(d(0x10_0000, 0x7ff6_0000_1000, runner), None, title));
        // Stubs from two blocks: two hands.
        assert!(!pair_compatible(d(0x10_0000, 0x7ff6_0000_1000, runner), d(0x20_0000, 0x7ff6_0000_2000, runner), title));
        // Into two images, into no image, or back into the title.
        assert!(!pair_compatible(d(0x10_0000, 0x7ff6_0000_1000, runner), d(0x10_0000, 0x7ff7_0000_2000, Some(0x7ff7_0000_0000)), title));
        assert!(!pair_compatible(d(0x10_0000, 0x50_1000, None), d(0x10_0000, 0x50_2000, None), title));
        assert!(!pair_compatible(d(0x10_0000, title + 0x10, Some(title)), d(0x10_0000, title + 0x20, Some(title)), title));
        // Lock and unlock sent to one function.
        assert!(!pair_compatible(d(0x10_0000, 0x7ff6_0000_1000, runner), d(0x10_0000, 0x7ff6_0000_1000, runner), title));
    }

    #[test]
    fn stubs_are_followed_only_in_the_known_shape() {
        let mut stub = [0xFF, 0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        stub[6..].copy_from_slice(&0x7ff6_1234_5678u64.to_le_bytes());
        assert_eq!(stub_target(&stub), Some(0x7ff6_1234_5678));
        stub[2] = 1;
        assert_eq!(stub_target(&stub), None);
        assert_eq!(stub_target(&[0xCC; 14]), None);
    }

    #[test]
    fn the_titles_own_handler_calls_this_lock_pair() {
        assert!(handler_leads_to_pair(&HANDLER.1));
        let mut other = HANDLER.1;
        other[22] ^= 1; // the call goes elsewhere
        assert!(!handler_leads_to_pair(&other));
        let mut other = HANDLER.1;
        other[41] ^= 1; // the jump goes elsewhere
        assert!(!handler_leads_to_pair(&other));
    }

    #[test]
    fn the_hosts_base_is_read_as_hex() {
        assert_eq!(parse_base("0x7ffbedcb0000"), Some(0x7ffb_edcb_0000));
        assert_eq!(parse_base(" 7FFBEDCB0000 "), Some(0x7ffb_edcb_0000));
        assert_eq!(parse_base("0x0"), None);
        assert_eq!(parse_base("nope"), None);
        assert_eq!(parse_base(""), None);
    }

    #[test]
    fn memory_is_looked_through_again_after_half_a_minute() {
        assert!(look_due(0, 1));
        assert!(!look_due(1, 29_000));
        assert!(look_due(1, 30_001));
        assert!(!look_due(30_001, 30_002));
    }

    #[test]
    fn a_header_is_checked_by_stamp_and_size() {
        let mut image = vec![0u8; 0x200];
        image[0..2].copy_from_slice(b"MZ");
        image[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        image[0x80..0x84].copy_from_slice(b"PE\0\0");
        image[0x88..0x8C].copy_from_slice(&STAMP.to_le_bytes());
        image[0x80 + 80..0x80 + 84].copy_from_slice(&IMAGE_SIZE.to_le_bytes());
        let base = image.as_ptr() as usize;
        assert!(header_ok(base));
        image[0x88] ^= 1;
        assert!(!header_ok(image.as_ptr() as usize));
    }
}
