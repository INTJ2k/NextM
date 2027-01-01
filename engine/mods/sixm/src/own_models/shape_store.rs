//! Keyed parts' grown shapes that outlive a replaced sixm DLL, in a page-file-backed mapping of
//! the game's process (as [`super::pictures`]' store).
//!
//! A keyed model's shape slot stays loaded in the game past a reload, so the new DLL's finder never
//! sees it load and has no shape for it: its map objects would wait until the game restarts. The
//! new DLL reads the shape the one before saw here instead, by the key and the part's digest (a
//! changed part is a new digest), and [`super::bounds::fit`] still finds it in the loaded model
//! before it counts. Only plain data is kept: the size, the head and the box of the grown block.
//! The part's collision comes from its plan, as for a shape seen loading.
//!
//! It holds [`LIMIT`] parts, found by a hash index. A
//! session that has made more (resources started, changed and stopped) makes room by the clock:
//! the part not looked for or seen the longest goes, never a new one refused.
use std::{cell::UnsafeCell, ffi::c_void, mem::size_of, ptr::NonNull,
    sync::{OnceLock, atomic::{AtomicU32, Ordering::{Acquire, Release, Relaxed}}}};

use super::bounds::Shape;

const READY: u32 = 0x3653_4850;
const MAGIC: u64 = 0x5349_584d_5348_4150;
const VERSION: u32 = 2;
/// The most parts remembered at once. A server's models have no fixed cap; past this the store
/// makes room by the clock. The size is part of the layout every DLL of one game shares.
const LIMIT: usize = 1 << 18;
/// The index's rows: twice the records, so a probe stays short.
const SLOTS: usize = 2 * LIMIT;
const HEAD: usize = 128;
const _: () = assert!(SLOTS.is_power_of_two() && LIMIT < u32::MAX as usize);

#[repr(C)]
#[derive(Clone, Copy)]
struct Record {
    key: u64,
    digest: u64,
    len: u64,
    low: [f32; 3],
    high: [f32; 3],
    head: [u8; HEAD],
}

#[repr(C)]
struct Ledger {
    magic: u64,
    version: u32,
    size: u32,
    process_started: u64,
    used: u32,
    /// The clock's hand: the record looked at next when one must make room.
    hand: u32,
    /// Open addressing by (key, digest): a record's index + 1, 0 for an empty row.
    index: [u32; SLOTS],
    /// Per record: looked for or written since the hand last passed it.
    marks: [u8; LIMIT],
    records: [Record; LIMIT],
}

// Fixed layout of plain integers and arrays, never DLL pointers.
#[repr(C)]
struct Shared {
    ready: AtomicU32,
    lock: AtomicU32,
    ledger: UnsafeCell<Ledger>,
}
const _: () = assert!(size_of::<Record>() == 176);
const _: () = assert!(size_of::<Shared>() == 8 + 32 + 4 * SLOTS + LIMIT + 176 * LIMIT);

/// Where (key, digest) starts its probe in the index.
fn home(key: u64, digest: u64) -> usize {
    let h = (key ^ digest.rotate_left(32)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    (h >> (64 - SLOTS.trailing_zeros())) as usize
}

impl Ledger {
    /// The part's index row and record, or the empty row its probe ended on. None when the index
    /// doesn't read as one (not a record in use, or no empty row).
    fn find(&self, key: u64, digest: u64) -> Option<Result<(usize, usize), usize>> {
        let mut at = home(key, digest);
        for _ in 0..SLOTS {
            match self.index[at] as usize {
                0 => return Some(Err(at)),
                v if v > self.used as usize => return None,
                v if self.records[v - 1].key == key && self.records[v - 1].digest == digest => return Some(Ok((at, v - 1))),
                _ => at = (at + 1) & (SLOTS - 1),
            }
        }
        None
    }

    /// Empties index row `at`, moving up the rows after it that probed past it.
    fn unindex(&mut self, mut at: usize) {
        self.index[at] = 0;
        let mut next = at;
        loop {
            next = (next + 1) & (SLOTS - 1);
            let v = self.index[next] as usize;
            if v == 0 || v > self.used as usize { return; }
            let r = &self.records[v - 1];
            let from = home(r.key, r.digest);
            // It may fill the hole only if its probe passed the hole: its home isn't in (at, next].
            if (next.wrapping_sub(from) & (SLOTS - 1)) >= (next.wrapping_sub(at) & (SLOTS - 1)) {
                self.index[at] = v as u32;
                self.index[next] = 0;
                at = next;
            }
        }
    }

    /// The record that makes room: the first the hand finds unmarked, clearing marks on its way.
    fn evict(&mut self) -> usize {
        for _ in 0..=LIMIT {
            let at = self.hand as usize % LIMIT;
            self.hand = ((at + 1) % LIMIT) as u32;
            if self.marks[at] == 0 { return at; }
            self.marks[at] = 0;
        }
        self.hand as usize
    }

    fn put(&mut self, r: Record) {
        let row = match self.find(r.key, r.digest) {
            Some(Ok((_, i))) => {
                self.records[i] = r;
                self.marks[i] = 1;
                return;
            }
            Some(Err(row)) => row,
            None => return,
        };
        let (i, row) = if (self.used as usize) < LIMIT {
            self.used += 1;
            (self.used as usize - 1, row)
        } else {
            let i = self.evict();
            let old = self.records[i];
            let Some(Ok((old_row, _))) = self.find(old.key, old.digest) else { return };
            self.unindex(old_row);
            // The hole may have moved rows: the new part's probe ends elsewhere now.
            let Some(Err(row)) = self.find(r.key, r.digest) else { return };
            (i, row)
        };
        self.records[i] = r;
        self.marks[i] = 1;
        self.index[row] = i as u32 + 1;
    }

    fn get(&mut self, key: u64, digest: u64) -> Option<Record> {
        let (_, i) = self.find(key, digest)?.ok()?;
        self.marks[i] = 1;
        Some(self.records[i])
    }
}

struct Store {
    at: NonNull<Shared>,
}
// SAFETY: the mapped pages stay for the process; the ledger is used only under its lock.
unsafe impl Send for Store {}
unsafe impl Sync for Store {}

struct Held<'a>(&'a AtomicU32);
impl Drop for Held<'_> {
    fn drop(&mut self) { self.0.store(0, Release); }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
    fn GetProcessTimes(p: *mut c_void, create: *mut u64, exit: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
    fn GetLastError() -> u32;
    fn CreateFileMappingW(file: *mut c_void, attr: *const c_void, protect: u32, hi: u32, lo: u32, name: *const u16) -> *mut c_void;
    fn OpenFileMappingW(access: u32, inherit: i32, name: *const u16) -> *mut c_void;
    fn MapViewOfFile(handle: *mut c_void, access: u32, hi: u32, lo: u32, bytes: usize) -> *mut c_void;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

fn started() -> Option<u64> {
    let (mut create, mut exit, mut kernel, mut user) = (0, 0, 0, 0);
    // SAFETY: a pseudo-handle and four writable FILETIMEs, used only during the call.
    let ok = unsafe { GetProcessTimes(GetCurrentProcess(), &mut create, &mut exit, &mut kernel, &mut user) };
    (ok != 0 && create != 0).then_some(create)
}

impl Store {
    fn open_named(name: &str, instance: u64) -> Option<Store> {
        const FILE_MAP_WRITE: u32 = 2;
        const PAGE_READWRITE: u32 = 4;
        const ERROR_ALREADY_EXISTS: u32 = 183;
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // SAFETY: a NUL-ended name live throughout; INVALID_HANDLE_VALUE backs it by the page file.
        let (handle, created) = unsafe {
            let existing = OpenFileMappingW(FILE_MAP_WRITE, 0, name.as_ptr());
            if existing.is_null() {
                let h = CreateFileMappingW((-1isize) as *mut c_void, std::ptr::null(), PAGE_READWRITE,
                    0, size_of::<Shared>() as u32, name.as_ptr());
                (h, !h.is_null() && GetLastError() != ERROR_ALREADY_EXISTS)
            } else {
                (existing, false)
            }
        };
        if handle.is_null() { return None; }
        // SAFETY: maps exactly Shared's length; a mapping of another size fails here.
        let Some(ptr) = NonNull::new(unsafe { MapViewOfFile(handle, FILE_MAP_WRITE, 0, 0, size_of::<Shared>()) }.cast::<Shared>()) else {
            unsafe { CloseHandle(handle); }
            return None;
        };
        let store = Store { at: ptr };
        if created {
            // Fresh page-file pages are zeroed; only the creator writes the header, before READY.
            unsafe {
                let l = (*ptr.as_ptr()).ledger.get();
                (*l).magic = MAGIC;
                (*l).version = VERSION;
                (*l).size = size_of::<Shared>() as u32;
                (*l).process_started = instance;
            }
            store.shared().ready.store(READY, Release);
            // The creator's handle stays open: the mapping lasts as long as the process.
        } else {
            unsafe { CloseHandle(handle); }
            if store.with(|l| l.process_started == instance) != Some(true) { return None; }
        }
        Some(store)
    }

    fn shared(&self) -> &Shared {
        // SAFETY: an exact-size view, mapped for the process.
        unsafe { self.at.as_ref() }
    }

    /// `f` on the ledger, or None when it is busy, not ready, or of another layout.
    fn with<R>(&self, f: impl FnOnce(&mut Ledger) -> R) -> Option<R> {
        let s = self.shared();
        if s.ready.load(Acquire) != READY { return None; }
        let mut tries = 0;
        while s.lock.compare_exchange(0, 1, Acquire, Relaxed).is_err() {
            tries += 1;
            if tries > 64 { return None; }
            std::hint::spin_loop();
        }
        let _held = Held(&s.lock);
        // SAFETY: READY published it; the lock makes this the only holder.
        let l = unsafe { &mut *s.ledger.get() };
        if l.magic != MAGIC || l.version != VERSION || l.size != size_of::<Shared>() as u32 || l.used as usize > LIMIT
            || l.hand as usize >= LIMIT {
            return None;
        }
        Some(f(l))
    }

    fn put(&self, key: u64, digest: u64, s: &Shape) {
        let Ok(head) = <[u8; HEAD]>::try_from(s.head.as_slice()) else { return };
        let r = Record { key, digest, len: s.len as u64, low: s.low, high: s.high, head };
        self.with(|l| l.put(r));
    }

    fn get(&self, key: u64, digest: u64) -> Option<Shape> {
        let r = self.with(|l| l.get(key, digest))??;
        Some(Shape { len: r.len as usize, head: r.head.to_vec(), low: r.low, high: r.high, pieces: Default::default() })
    }
}

fn store() -> Option<&'static Store> {
    static STORE: OnceLock<Option<Store>> = OnceLock::new();
    STORE.get_or_init(|| Store::open_named(&format!(r"Local\sixm-shapes-v{VERSION}-{}", std::process::id()), started()?)).as_ref()
}

/// Keeps `shape` for the key's part with `digest`, for a DLL loaded after this one.
pub(super) fn put(key: u64, digest: u64, shape: &Shape) {
    if let Some(s) = store() { s.put(key, digest, shape) }
}

/// The shape kept for the key's part with `digest`, by this DLL or one before it.
pub(super) fn get(key: u64, digest: u64) -> Option<Shape> {
    store()?.get(key, digest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name() -> String {
        static N: AtomicU32 = AtomicU32::new(0);
        format!(r"Local\sixm-shapes-test-{}-{}", std::process::id(), N.fetch_add(1, Relaxed))
    }
    fn shape(n: u8) -> Shape {
        Shape { len: 1000 + n as usize, head: vec![n; HEAD], low: [-1.; 3], high: [n as f32; 3], pieces: Default::default() }
    }

    #[test]
    fn a_shape_kept_by_one_dll_is_found_by_the_next_and_only_for_its_part() {
        let name = name();
        let first = Store::open_named(&name, 7).unwrap();
        first.put(1, 10, &shape(1));
        first.put(1, 10, &shape(2));
        first.put(2, 20, &shape(3));
        // The next DLL in the same process: its own view of the same mapping.
        let next = Store::open_named(&name, 7).unwrap();
        let s = next.get(1, 10).unwrap();
        assert_eq!((s.len, s.head[0], s.high), (1002, 2, [2.; 3]), "the newer shape of a part replaces the older");
        assert!(next.get(1, 11).is_none(), "a changed part is a new digest");
        assert!(next.get(3, 10).is_none());
        assert_eq!(next.get(2, 20).unwrap().len, 1003);
        // Another process's mapping under the name is never trusted.
        assert!(Store::open_named(&name, 8).is_none());
        // A head that isn't a whole head is not kept.
        let mut short = shape(4);
        short.head.truncate(5);
        next.put(4, 40, &short);
        assert!(first.get(4, 40).is_none());
    }

    #[test]
    fn a_part_not_there_yet_is_found_once_it_is_kept() {
        let name = name();
        let s = Store::open_named(&name, 1).unwrap();
        s.put(1, 10, &shape(1));
        assert!(s.get(2, 20).is_none());
        assert!(s.get(2, 20).is_none(), "asked again, still missing");
        // Kept now, through another view of the store (another DLL): the miss goes with it.
        Store::open_named(&name, 1).unwrap().put(2, 20, &shape(2));
        assert_eq!(s.get(2, 20).unwrap().head[0], 2);
        assert_eq!(s.get(1, 10).unwrap().head[0], 1);
    }

    #[test]
    fn a_full_store_makes_room_with_the_part_unused_longest() {
        let s = Store::open_named(&name(), 1).unwrap();
        for i in 0..LIMIT as u64 {
            s.put(i, i, &shape(1));
        }
        s.put(5, 5, &shape(9));
        assert_eq!(s.get(5, 5).unwrap().head[0], 9, "a part kept again replaces its record");
        // Full: a new part still goes in, and the first one the clock finds unused goes.
        s.put(1 << 40, 1, &shape(2));
        assert_eq!(s.get(1 << 40, 1).unwrap().head[0], 2);
        assert!(s.get(0, 0).is_none());
        // Looked for since: kept, and the next unused one goes instead.
        assert!(s.get(1, 1).is_some());
        s.put(1 << 41, 2, &shape(3));
        assert!(s.get(1, 1).is_some());
        assert!(s.get(2, 2).is_none());
        // Every other part is still found through the index after the moves.
        assert!((3..LIMIT as u64).all(|i| s.get(i, i).is_some()));
        assert_eq!(s.get(1 << 41, 2).unwrap().head[0], 3);
    }

    #[test]
    fn the_index_finds_parts_past_a_removed_one_on_the_same_probe() {
        let mut l: Box<Ledger> = unsafe { Box::new_zeroed().assume_init() };
        let r = |key: u64, digest: u64| Record { key, digest, len: 1, low: [0.; 3], high: [0.; 3], head: [0; HEAD] };
        // Parts sharing one home row: each probe passes the ones before it.
        let first = (7u64, 9u64);
        let at = home(first.0, first.1);
        let same: Vec<(u64, u64)> = (0..u64::MAX).map(|k| (k, 0)).filter(|&(k, d)| home(k, d) == at).take(3).collect();
        l.put(r(first.0, first.1));
        for &(k, d) in &same { l.put(r(k, d)); }
        let row = l.find(first.0, first.1).unwrap().unwrap().0;
        l.unindex(row);
        assert!(matches!(l.find(first.0, first.1), Some(Err(_))));
        for &(k, d) in &same { assert!(l.get(k, d).is_some(), "{k} still found"); }
    }
}
