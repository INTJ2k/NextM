//! A page-file-backed ledger that outlives replaceable sixm DLLs.
use std::{cell::UnsafeCell, ffi::c_void, mem::size_of, ptr::NonNull,
    sync::atomic::{AtomicU32, Ordering::{Acquire, Release, Relaxed}}};

pub(super) const BUSY: &str = "picture store is busy";
pub(super) const OPEN: &str = "picture store unavailable: restart the game to change pictures";
pub(super) const LAYOUT: &str = "picture store from another build: restart the game to change pictures";
const READY: u32 = 0x3650_5542;
const MAGIC: u64 = 0x5349_584d_5049_4353;
/// 2: records can be freed and their room used again; freed and peak counts. 3: 1024 records.
/// 4: 16,384 records, bytes limited by the memory the computer can spare, not a fixed cap.
const VERSION: u32 = 4;
/// Records of textures at once: the ledger's fixed shared layout (64 bytes a record, 1 MiB in
/// all). 1024 was full with a city's full-detail sector in reach; freed records are used again.
/// Bytes have no fixed cap: a texture is made while this computer can spare its memory
/// ([`bytes_fit`]; a texture is its RGBA: 171 KiB on average live, 4 MiB at 1024 x 1024).
#[cfg(not(test))]
const LIMIT: usize = 16_384;
/// The same code with fewer records, so the tests that fill it stay quick.
#[cfg(test)]
const LIMIT: usize = 1024;
/// [`LIMIT`] for the area budget.
pub(in super::super) const LIMIT_RECORDS: u64 = LIMIT as u64;
const PENDING: u32 = 1;
const COMPLETE: u32 = 2;
const FAILED: u32 = 3;
/// Its texture was given back to the game; the record's room may be used again.
const FREED: u32 = 4;
/// Being given back right now (by one generation, under the native lock).
const FREEING: u32 = 5;

pub(super) type Digest = [u8; 32];

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Receipt {
    pub texture: u64,
    pub view: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Record {
    digest: Digest,
    name: u32,
    state: u32,
    bytes: u64,
    receipt: Receipt,
}

#[repr(C)]
struct Ledger {
    magic: u64,
    version: u32,
    size: u32,
    process_started: u64,
    generation: u64,
    bytes: u64,
    used: u32,
    /// Textures made and not given back.
    made: u32,
    freed: u32,
    peak: u32,
    records: [Record; LIMIT],
}

// Fixed layout, only integer fields and arrays, never DLL pointers/references.
// The two words' offsets must stay fixed for future incompatible versions.
#[repr(C)]
struct Shared {
    ready: AtomicU32,
    lock: AtomicU32,
    ledger: UnsafeCell<Ledger>,
}
const _: () = assert!(size_of::<Shared>() == 64 + 64 * LIMIT);

/// Fills in a ledger in place: its header, every record empty. Never built on the stack and moved
/// in: at 16,384 records it is 1 MiB, the whole stack of a game thread.
fn init_ledger(l: &mut Ledger, instance: u64) {
    l.magic = MAGIC;
    l.version = VERSION;
    l.size = size_of::<Shared>() as u32;
    l.process_started = instance;
    l.generation = 1;
    l.bytes = 0;
    l.used = 0;
    l.made = 0;
    l.freed = 0;
    l.peak = 0;
    for r in l.records.iter_mut() {
        *r = Record::default();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Decision {
    Reuse(Receipt),
    Reserved(Ticket),
    Wait,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Ticket {
    index: usize,
    digest: Digest,
    pub name: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Stats {
    pub made: u32,
    pub bytes: u64,
    pub freed: u32,
    pub peak: u32,
}

struct Held<'a>(&'a AtomicU32);
impl Drop for Held<'_> {
    fn drop(&mut self) { self.0.store(0, Release); }
}

pub(super) struct Store {
    ptr: NonNull<Shared>,
    pub generation: u64,
    pub adopted: bool,
}
// SAFETY: the mapped pages stay alive until this view is dropped. Ledger data
// is accessed only under the inter-generation atomic lock.
unsafe impl Send for Store {}
unsafe impl Sync for Store {}

#[cfg_attr(windows, link(name = "kernel32"))]
unsafe extern "win64" {
    fn GetCurrentProcess() -> *mut c_void;
    fn GetProcessTimes(p: *mut c_void, create: *mut u64, exit: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
    fn GetLastError() -> u32;
    fn CreateFileMappingW(file: *mut c_void, attr: *const c_void, protect: u32, hi: u32, lo: u32, name: *const u16) -> *mut c_void;
    fn OpenFileMappingW(access: u32, inherit: i32, name: *const u16) -> *mut c_void;
    fn MapViewOfFile(handle: *mut c_void, access: u32, hi: u32, lo: u32, bytes: usize) -> *mut c_void;
    fn UnmapViewOfFile(view: *const c_void) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

fn started() -> Result<u64, &'static str> {
    let (mut create, mut exit, mut kernel, mut user) = (0, 0, 0, 0);
    // SAFETY: GetCurrentProcess yields a pseudo-handle; all four FILETIMEs
    // are writable eight-byte slots and used only during the call.
    let ok = unsafe { GetProcessTimes(GetCurrentProcess(), &mut create, &mut exit, &mut kernel, &mut user) };
    (ok != 0 && create != 0).then_some(create).ok_or(OPEN)
}

impl Store {
    pub(super) fn open() -> Result<Self, &'static str> {
        Self::open_named(&format!(r"Local\sixm-pictures-{}", std::process::id()), started()?)
    }

    fn open_named(name: &str, instance: u64) -> Result<Self, &'static str> {
        const FILE_MAP_WRITE: u32 = 2;
        const PAGE_READWRITE: u32 = 4;
        const ERROR_ALREADY_EXISTS: u32 = 183;
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // SAFETY: the name has one trailing NUL and is live throughout. The
        // INVALID_HANDLE_VALUE pseudo-handle makes this mapping page-file-backed.
        let (handle, created) = unsafe {
            let existing = OpenFileMappingW(FILE_MAP_WRITE, 0, name.as_ptr());
            if existing.is_null() {
                let h = CreateFileMappingW(
                    (-1isize) as *mut c_void, std::ptr::null(), PAGE_READWRITE,
                    0, size_of::<Shared>() as u32, name.as_ptr(),
                );
                let created = !h.is_null() && GetLastError() != ERROR_ALREADY_EXISTS;
                (h, created)
            } else {
                (existing, false)
            }
        };
        if handle.is_null() { return Err(OPEN); }
        // SAFETY: map precisely the length used by Shared, read/write.
        let ptr = NonNull::new(unsafe { MapViewOfFile(handle, FILE_MAP_WRITE, 0, 0, size_of::<Shared>()) }.cast::<Shared>());
        let Some(ptr) = ptr else {
            // Keep an existing store untouched, and do not keep a failed new
            // mapping alive. A different-size mapping also fails closed here.
            unsafe { CloseHandle(handle); }
            return Err(if created { OPEN } else { LAYOUT });
        };
        let mut store = Self { ptr, generation: 0, adopted: !created };
        if created {
            // New page-file pages are zeroed. Only the creator writes the
            // initial POD; another opener cannot read it until READY.
            // SAFETY: the view is exactly Shared, freshly zeroed and not yet READY.
            unsafe { init_ledger(&mut *(*ptr.as_ptr()).ledger.get(), instance); }
            store.shared().ready.store(READY, Release);
            store.generation = 1;
            // Intentionally keep this one creator handle open until process exit.
        } else {
            // The creator's process anchor remains open. Each later DLL keeps
            // a mapped view, not another permanently leaked handle.
            unsafe { CloseHandle(handle); }
            let generation = store.with_ledger(|l| {
                if l.process_started != instance { return Err(LAYOUT); }
                l.generation = l.generation.checked_add(1).ok_or(LAYOUT)?;
                Ok(l.generation)
            })??;
            store.generation = generation;
        }
        Ok(store)
    }

    fn shared(&self) -> &Shared {
        // SAFETY: valid exact-size mapped view, held for self's lifetime.
        unsafe { self.ptr.as_ref() }
    }

    fn with_ledger<R>(&self, f: impl FnOnce(&mut Ledger) -> R) -> Result<R, &'static str> {
        let shared = self.shared();
        match shared.ready.load(Acquire) {
            0 => return Err(BUSY), // the current creator has not published yet
            READY => (),
            _ => return Err(LAYOUT),
        }
        if shared.lock.compare_exchange(0, 1, Acquire, Relaxed).is_err() { return Err(BUSY); }
        let _held = Held(&shared.lock);
        // SAFETY: READY published the initialized data. This is the only holder
        // of the single shared lock; no reference escapes through the closure.
        let l = unsafe { &mut *shared.ledger.get() };
        if l.magic != MAGIC || l.version != VERSION || l.size != size_of::<Shared>() as u32
            || l.used as usize > LIMIT || l.made > l.used {
            return Err(LAYOUT);
        }
        Ok(f(l))
    }

    pub(super) fn stats(&self) -> Result<Stats, &'static str> {
        self.with_ledger(|l| Stats { made: l.made, bytes: l.bytes, freed: l.freed, peak: l.peak })
    }

    /// A tagged stock reference needs no test. A plain view is eligible for
    /// replacement only if it was previously recorded in our process store.
    pub(super) fn knows_view(&self, view: usize) -> Result<bool, &'static str> {
        self.with_ledger(|l| l.records[..l.used as usize].iter()
            .any(|r| r.state == COMPLETE && r.receipt.view == view as u64))
    }

    pub(super) fn reserve(&self, digest: Digest, bytes: usize, may_make: bool) -> Result<Decision, &'static str> {
        self.with_ledger(|l| {
            let used = l.used as usize;
            let entries = &l.records[..used];
            let same = entries.iter().position(|r| r.digest == digest);
            if let Some(r) = same.map(|i| &entries[i]) {
                match r.state {
                    COMPLETE => return Ok(Decision::Reuse(r.receipt)),
                    PENDING | FREEING => return Ok(Decision::Wait),
                    FAILED => return Err("picture factory failed earlier"),
                    FREED => {}
                    _ => return Err(LAYOUT),
                }
            }
            if !may_make { return Ok(Decision::Wait); }
            // The picture's own freed record, else any freed one, else a new one.
            let index = same.or_else(|| entries.iter().position(|r| r.state == FREED))
                .unwrap_or(used);
            if index == LIMIT { return Err("process picture count reached"); }
            let charge = u64::try_from(bytes).map_err(|_| LAYOUT)?;
            let total = l.bytes.checked_add(charge).filter(|_| bytes_fit(charge))
                .ok_or("no memory to spare for this picture")?;
            // A texture made again gets a name the old one never had.
            let mut name = u32::from_be_bytes(digest[..4].try_into().unwrap());
            if index < used { name = l.records[index].name.wrapping_add(1); }
            if entries.iter().enumerate().any(|(i, r)| i != index && r.name == name) {
                return Err("picture name collision");
            }
            l.records[index] = Record { digest, name, state: PENDING, bytes: charge, receipt: Receipt::default() };
            if index == used { l.used += 1; }
            l.bytes = total; // Charge before unlocking and before calling the factory.
            Ok(Decision::Reserved(Ticket { index, digest, name }))
        })?
    }

    pub(super) fn finish(&self, ticket: Ticket, receipt: Option<Receipt>) -> Result<(), &'static str> {
        self.with_ledger(|l| {
            let r = l.records.get_mut(ticket.index).filter(|r| r.state == PENDING && r.digest == ticket.digest)
                .ok_or(LAYOUT)?;
            if let Some(receipt) = receipt {
                r.receipt = receipt;
                r.state = COMPLETE;
                l.made += 1;
                l.peak = l.peak.max(l.made);
            } else {
                r.state = FAILED;
            }
            Ok(())
        })?
    }

    /// Starts giving back the texture of `digest`: its receipt, while no other generation may
    /// reuse or free it. `None`: there is no made texture of it.
    pub(super) fn begin_free(&self, digest: Digest) -> Result<Option<(usize, Receipt)>, &'static str> {
        self.with_ledger(|l| {
            let used = l.used as usize;
            let Some(i) = l.records[..used].iter().position(|r| r.digest == digest && r.state == COMPLETE)
            else { return None };
            l.records[i].state = FREEING;
            Some((i, l.records[i].receipt))
        })
    }

    /// Ends [`Store::begin_free`]: `gone`, the texture was given back (its bytes and count with
    /// it); otherwise it is made and usable again.
    pub(super) fn end_free(&self, index: usize, digest: Digest, gone: bool) -> Result<(), &'static str> {
        self.with_ledger(|l| {
            let r = l.records.get_mut(index).filter(|r| r.state == FREEING && r.digest == digest)
                .ok_or(LAYOUT)?;
            if gone {
                r.state = FREED;
                r.receipt = Receipt::default();
                l.bytes = l.bytes.saturating_sub(r.bytes);
                l.made = l.made.saturating_sub(1);
                l.freed = l.freed.saturating_add(1);
            } else {
                r.state = COMPLETE;
            }
            Ok(())
        })?
    }
}

impl Store {
    /// The texture made of `digest` now, if one is.
    pub(super) fn current(&self, digest: Digest) -> Result<Option<Receipt>, &'static str> {
        self.with_ledger(|l| l.records[..l.used as usize].iter()
            .find(|r| r.digest == digest && r.state == COMPLETE).map(|r| r.receipt))
    }

    /// A name for a sharper texture of `digest` (made beside the one there now): one no record
    /// has. `None`: there is no made texture of it.
    pub(super) fn sharper_name(&self, digest: Digest) -> Result<Option<u32>, &'static str> {
        self.with_ledger(|l| {
            let entries = &l.records[..l.used as usize];
            let r = entries.iter().find(|r| r.digest == digest && r.state == COMPLETE)?;
            let mut name = r.name;
            for _ in 0..64 {
                name = name.wrapping_add(1);
                if !entries.iter().any(|o| o.name == name) {
                    return Some(name);
                }
            }
            None
        })
    }

    /// The sharper texture `new` (named `name`, `bytes` of pixels) takes the place of `old` as
    /// `digest`'s texture. False, and nothing changed, when `old` isn't its texture any more (given
    /// back, or replaced) or the name was taken meanwhile: `new` is then nobody's.
    pub(super) fn replace(&self, digest: Digest, old: Receipt, new: Receipt, name: u32, bytes: usize)
        -> Result<bool, &'static str> {
        let bytes = u64::try_from(bytes).map_err(|_| LAYOUT)?;
        self.with_ledger(|l| {
            let used = l.used as usize;
            let Some(i) = l.records[..used].iter()
                .position(|r| r.digest == digest && r.state == COMPLETE && r.receipt == old) else { return false };
            if l.records[..used].iter().enumerate().any(|(j, r)| j != i && r.name == name) {
                return false;
            }
            let r = &mut l.records[i];
            l.bytes = l.bytes.saturating_sub(r.bytes).saturating_add(bytes);
            r.bytes = bytes;
            r.name = name;
            r.receipt = new;
            true
        })
    }
}

/// Whether `charge` more bytes of textures fit: what this computer can spare now
/// ([`crate::memory_room`]), the game's own memory staying free.
fn bytes_fit(charge: u64) -> bool {
    #[cfg(test)]
    if let Some(spare) = TEST_SPARE.get() { return charge <= spare; }
    crate::memory_room::fits(charge)
}

#[cfg(test)]
thread_local! {
    static TEST_SPARE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

impl Drop for Store {
    fn drop(&mut self) {
        // SAFETY: this generation owns exactly this view, not the anchor.
        unsafe { UnmapViewOfFile(self.ptr.as_ptr().cast()); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    static N: AtomicUsize = AtomicUsize::new(0);

    fn name() -> String {
        format!(r"Local\sixm-pictures-test-{}-{}", std::process::id(), N.fetch_add(1, Relaxed))
    }
    fn digest(id: u16) -> Digest { std::array::from_fn(|i| id.to_be_bytes()[i % 2]) }

    fn make(store: &Store, id: u16, bytes: usize, calls: &mut usize) -> Result<Receipt, &'static str> {
        match store.reserve(digest(id), bytes, true)? {
            Decision::Reuse(r) => Ok(r),
            Decision::Reserved(t) => {
                *calls += 1;
                let r = Receipt { texture: 100 + u64::from(id), view: 200 + u64::from(id) };
                store.finish(t, Some(r))?;
                Ok(r)
            }
            Decision::Wait => Err(BUSY),
        }
    }

    #[test]
    fn a_new_store_opens_on_a_thread_with_a_small_stack() {
        // The ledger is filled in place: a game thread's stack (1 MiB) is the whole released
        // ledger, and building it on the stack overflowed there. Here a stack well under the
        // test ledger's size.
        assert!(size_of::<Ledger>() > 32 << 10);
        let (name, time) = (name(), started().unwrap());
        let opened = std::thread::Builder::new().stack_size(32 << 10)
            .spawn(move || Store::open_named(&name, time).map(|s| (s.generation, s.adopted)))
            .unwrap().join().unwrap();
        assert_eq!(opened, Ok((1, false)));
    }

    #[test]
    fn later_generation_adopts_and_only_makes_the_new_picture() {
        let (name, time, mut calls) = (name(), started().unwrap(), 0);
        let first = Store::open_named(&name, time).unwrap();
        assert_eq!((first.generation, first.adopted), (1, false));
        let a = make(&first, 1, 64, &mut calls).unwrap();
        drop(first);
        let next = Store::open_named(&name, time).unwrap();
        assert_eq!((next.generation, next.adopted), (2, true));
        assert_eq!(next.stats().unwrap(), Stats { made: 1, bytes: 64, freed: 0, peak: 1 });
        assert_eq!(make(&next, 1, 64, &mut calls).unwrap(), a);
        assert!(next.knows_view(a.view as usize).unwrap());
        assert!(!next.knows_view(999).unwrap());
        make(&next, 2, 128, &mut calls).unwrap();
        assert_eq!(calls, 2);
        assert_eq!(next.stats().unwrap(), Stats { made: 2, bytes: 192, freed: 0, peak: 2 });
    }

    #[test]
    fn capacity_and_reserved_name_survive_reload() {
        let (name, time, mut calls) = (name(), started().unwrap(), 0);
        let first = Store::open_named(&name, time).unwrap();
        for i in 0..LIMIT {
            make(&first, i as u16, 1, &mut calls).unwrap();
        }
        drop(first);
        let next = Store::open_named(&name, time).unwrap();
        assert_eq!(make(&next, 40000, 1, &mut calls), Err("process picture count reached"));
        assert_eq!(calls, LIMIT);
        // Bytes: what the computer can spare, read at each texture, no fixed total. 300 MiB of
        // pictures fit while there is memory to spare (more than the 256 MiB there once was).
        let name = self::name();
        let first = Store::open_named(&name, time).unwrap();
        TEST_SPARE.set(Some(1 << 30));
        make(&first, 7, 300 << 20, &mut calls).unwrap();
        drop(first);
        let next = Store::open_named(&name, time).unwrap();
        TEST_SPARE.set(Some(0));
        assert_eq!(make(&next, 8, 1, &mut calls), Err("no memory to spare for this picture"));
        TEST_SPARE.set(None);
        let mut same_name = digest(7);
        same_name[31] = 3;
        assert_eq!(next.reserve(same_name, 0, true), Err("picture name collision"));
        assert_eq!(next.stats().unwrap().bytes, 300 << 20);
    }

    #[test]
    fn generations_do_not_double_charge_while_factory_is_in_flight() {
        let (name, time) = (name(), started().unwrap());
        let first = Store::open_named(&name, time).unwrap();
        let Decision::Reserved(t) = first.reserve(digest(1), 64, true).unwrap() else { panic!() };
        // The second opener can acquire the shared lock before the first
        // finishes, just as a reentrant/overlapping factory client could.
        let (entered, wait_entered) = std::sync::mpsc::channel();
        let (finished, wait_finished) = std::sync::mpsc::channel();
        let r = Receipt { texture: 100, view: 200 };
        let thread = std::thread::spawn(move || {
            let next = Store::open_named(&name, time).unwrap();
            assert_eq!(next.reserve(digest(1), 64, true), Ok(Decision::Wait));
            assert_eq!(next.stats().unwrap(), Stats { made: 0, bytes: 64, freed: 0, peak: 0 });
            entered.send(()).unwrap();
            wait_finished.recv().unwrap();
            assert_eq!(next.reserve(digest(1), 64, true), Ok(Decision::Reuse(r)));
            assert_eq!(next.stats().unwrap(), Stats { made: 1, bytes: 64, freed: 0, peak: 1 });
        });
        wait_entered.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        first.finish(t, Some(r)).unwrap();
        finished.send(()).unwrap();
        thread.join().unwrap();
    }

    #[test]
    fn mismatched_or_unopenable_store_cannot_create_pictures() {
        let (name, time, mut calls) = (name(), started().unwrap(), 0);
        let first = Store::open_named(&name, time).unwrap();
        assert_eq!(Store::open_named(&name, time + 1).err(), Some(LAYOUT));
        first.with_ledger(|l| l.version += 1).unwrap();
        let open_and_make = |name: &str, calls: &mut usize| {
            Store::open_named(name, time).and_then(|s| make(&s, 4, 64, calls))
        };
        assert_eq!(open_and_make(&name, &mut calls), Err(LAYOUT));
        // A backslash after Local\ is not a valid kernel object name.
        assert_eq!(open_and_make(r"Local\bad\picture", &mut calls), Err(OPEN));
        assert_eq!(calls, 0);
    }

    #[test]
    fn a_freed_texture_gives_back_its_room_and_is_made_again_under_a_new_name() {
        let (name, time, mut calls) = (name(), started().unwrap(), 0);
        let store = Store::open_named(&name, time).unwrap();
        for i in 0..LIMIT {
            make(&store, i as u16, 1, &mut calls).unwrap();
        }
        assert_eq!(make(&store, 40000, 1, &mut calls), Err("process picture count reached"));
        let (index, receipt) = store.begin_free(digest(3)).unwrap().unwrap();
        assert_eq!(receipt.view, 203);
        // While it is being given back, nobody reuses or frees it.
        assert_eq!(store.reserve(digest(3), 1, true), Ok(Decision::Wait));
        assert_eq!(store.begin_free(digest(3)), Ok(None));
        // The game kept it: usable again as it was.
        store.end_free(index, digest(3), false).unwrap();
        assert_eq!(store.reserve(digest(3), 1, true), Ok(Decision::Reuse(receipt)));
        let (index, _) = store.begin_free(digest(3)).unwrap().unwrap();
        store.end_free(index, digest(3), true).unwrap();
        assert!(!store.knows_view(203).unwrap(), "a freed view is no longer ours");
        assert_eq!(store.stats().unwrap(), Stats { made: LIMIT as u32 - 1, bytes: LIMIT as u64 - 1, freed: 1, peak: LIMIT as u32 });
        // Its room takes a new picture; the same picture again gets its old room back later.
        let Decision::Reserved(t) = store.reserve(digest(40000), 1, true).unwrap() else { panic!() };
        assert_eq!(t.index, index);
        store.finish(t, Some(Receipt { texture: 1, view: 2 })).unwrap();
        let (i2, _) = store.begin_free(digest(40000)).unwrap().unwrap();
        store.end_free(i2, digest(40000), true).unwrap();
        let Decision::Reserved(t) = store.reserve(digest(3), 1, true).unwrap() else { panic!() };
        assert_eq!(t.index, index);
        assert_ne!(t.name, u32::from_be_bytes(digest(3)[..4].try_into().unwrap()), "a new name for a new texture");
    }

    #[test]
    fn a_sharper_texture_takes_the_place_of_the_one_made_only_while_that_is_still_it() {
        let (name, time, mut calls) = (name(), started().unwrap(), 0);
        let store = Store::open_named(&name, time).unwrap();
        let old = make(&store, 1, 64, &mut calls).unwrap();
        make(&store, 2, 64, &mut calls).unwrap();
        assert_eq!(store.current(digest(1)).unwrap(), Some(old));
        assert_eq!(store.current(digest(3)).unwrap(), None);
        let fresh = store.sharper_name(digest(1)).unwrap().unwrap();
        let new = Receipt { texture: 900, view: 901 };
        // Not over a texture that isn't it any more.
        assert!(!store.replace(digest(1), Receipt { texture: 1, view: 2 }, new, fresh, 256).unwrap());
        assert!(store.replace(digest(1), old, new, fresh, 256).unwrap());
        assert_eq!(store.current(digest(1)).unwrap(), Some(new));
        assert_eq!(store.stats().unwrap(), Stats { made: 2, bytes: 320, freed: 0, peak: 2 });
        assert!(store.knows_view(901).unwrap() && !store.knows_view(old.view as usize).unwrap());
        // Reused as the sharp one; given back, nothing to make sharper.
        assert_eq!(make(&store, 1, 64, &mut calls).unwrap(), new);
        let (i, r) = store.begin_free(digest(1)).unwrap().unwrap();
        assert_eq!(r, new);
        store.end_free(i, digest(1), true).unwrap();
        assert_eq!(store.sharper_name(digest(1)).unwrap(), None);
        assert!(!store.replace(digest(1), new, Receipt { texture: 5, view: 6 }, fresh.wrapping_add(1), 64).unwrap());
    }

}
