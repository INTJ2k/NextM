//! Entities made on PengVIn's invoke (route C in `PORT-REPORT.md`).
//!
//! larp makes peds, vehicles and objects by calling the create native as the
//! story's script, in the arena that script keeps its objects in, with a
//! last argument naming the title's built-in 16-byte id box
//! ([`crate::world::ID_BOX`]). PengVIn calls natives inside the script thread
//! it elected, in that thread's own run and arena, where larp's call is
//! refused. The title's own scripts call these natives with a different last
//! argument: the token of the create-task type in the calling script's
//! program. With it the native gives back a task that finishes a few frames
//! later with the entity at +28h.
//!
//! So the bridge swaps the id box for that token, the way Kerosene does it
//! (`mods/kerosene/upstream/src/spawn.cpp` in PengVIn, MIT, after ViceHook's
//! `spawn.cpp`): the token from the running program's type table, the task
//! pinned with the title's strong-handle helper, polled on later ticks until
//! its status is 5, then released. A task still running is never released
//! (that corrupted the heap in ViceHook's tests): after [`MAX_TICKS`] it is
//! left pinned. sixm finds what was made by place and model, as under larp
//! (`world::request_ped`), so nothing is handed back through the result.
//!
//! Offsets are for the image accepted by the bridge.

use larp_mod_api::natives as n;
use pengvin_mod::HostApi;

/// The title's strong-handle helpers: `pin(&holder, task)`, `unpin(&holder, null)`.
const PIN: usize = 0x381_A110;
const UNPIN: usize = 0x205_D410;
/// The create-task types, by hash in a program's type table.
const PED_TASK: u64 = 0x50C4_00F3_3D4A_0D55;
const VEHICLE_TASK: u64 = 0xB160_382E_3F59_FF92;
const OBJECT_TASK: u64 = 0x5A67_CA80_1EB4_3EC7;
/// Ticks a task may take before it is left pinned.
pub(super) const MAX_TICKS: u32 = 300;
/// Status a task has once done (then +20h is its error, +28h/+30h the entity).
const DONE: u8 = 5;

/// What one create call is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Kind {
    pub what: &'static str,
    pub task: u64,
}

/// The kind of create call `hash` with `args` is, when its last slot is larp's
/// id box: then that slot takes the token instead. The slot counts are
/// sixm's own calls (`world::ped_args`, `world::request_vehicle`,
/// `map_objects::ask`, `held`), the same as the title's scripts make.
pub(super) fn kind(hash: u64, args: &[u64]) -> Option<Kind> {
    let (what, task, count) = match hash {
        n::CREATE_PED => ("ped", PED_TASK, 14),
        n::CREATE_VEHICLE => ("vehicle", VEHICLE_TASK, 14),
        n::CREATE_OBJECT => ("object", OBJECT_TASK, 11),
        _ => return None,
    };
    (args.len() == count && args[count - 1] == crate::world::ID_BOX).then_some(Kind { what, task })
}

/// Reads of the title's memory that fail rather than fault.
pub(super) trait Memory {
    fn read(&self, at: usize, out: &mut [u8]) -> bool;
    fn u64(&self, at: usize) -> Option<u64> {
        let mut b = [0; 8];
        self.read(at, &mut b).then(|| u64::from_le_bytes(b))
    }
    fn u32(&self, at: usize) -> Option<u32> {
        let mut b = [0; 4];
        self.read(at, &mut b).then(|| u32::from_le_bytes(b))
    }
}

/// A program's type table: +144h the count, +148h 24-byte entries (+0 a
/// pointer whose +30h is the records, +10h the first token, +14h the end).
/// Records are 136 bytes, the type's hash at +10h; a type's token is its
/// record's index from 0.
const RECORD: usize = 136;
const BLOCK: u32 = 1024;

/// The token of `task` in `program`'s type table, if it has that type.
pub(super) fn token(mem: &impl Memory, program: usize, task: u64) -> Option<u32> {
    let table = mem.u64(program + 0x148)? as usize;
    let count = mem.u32(program + 0x144)?.min(64) as usize;
    let mut block = vec![0u8; BLOCK as usize * RECORD];
    for i in 0..count {
        let entry = table + i * 24;
        let Some(records) = mem.u64(entry).and_then(|e| mem.u64(e as usize + 0x30)) else { break };
        let (Some(first), Some(end)) = (mem.u32(entry + 0x10), mem.u32(entry + 0x14)) else { break };
        if records == 0 || end <= first || end - first > 200_000 {
            continue;
        }
        let mut at = first;
        while at < end {
            let n = BLOCK.min(end - at);
            let bytes = &mut block[..n as usize * RECORD];
            if !mem.read(records as usize + (at - first) as usize * RECORD, bytes) {
                break;
            }
            if let Some(t) = bytes.chunks_exact(RECORD).position(|r| u64::from_le_bytes(r[0x10..0x18].try_into().unwrap()) == task) {
                return Some(at + t as u32);
            }
            at += n;
        }
    }
    None
}

/// Where a strong handle's object is now (the collector moves objects): the
/// heap at TLS+1470h, its slots at +1610h with the stride at +161Ch, each
/// slot `object | flags << 56`.
pub(super) fn resolve(mem: &impl Memory, heap: usize, handle: u32) -> Option<usize> {
    let slots = mem.u64(heap + 0x1610)? as usize;
    let stride = mem.u32(heap + 0x161C)? as usize;
    if slots == 0 || stride == 0 {
        return None;
    }
    let at = mem.u64(slots + ((handle >> 4) & 0xFF_FFFF) as usize * stride)? & 0x00FF_FFFF_FFFF_FFFF;
    (at != 0).then_some(at as usize)
}

/// A task's status, and its error once done.
pub(super) fn status(mem: &impl Memory, task: usize) -> Option<(u8, u64)> {
    let state = mem.u64(task + 0x10)?;
    Some((((state >> 16) & 0xFF) as u8, mem.u64(task + 0x20)?))
}

/// What polling a pinned task found.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Poll {
    /// Not done (or not readable now): asked again next tick.
    Running,
    /// Done, with the title's error (0: made).
    Done(u64),
    /// Still running after [`MAX_TICKS`]: left pinned.
    Abandoned,
}

pub(super) fn poll(mem: &impl Memory, heap: usize, handle: u32, ticks: u32) -> Poll {
    match resolve(mem, heap, handle).and_then(|at| status(mem, at)) {
        Some((DONE, error)) => Poll::Done(error),
        _ if ticks >= MAX_TICKS => Poll::Abandoned,
        _ => Poll::Running,
    }
}

/// A task pinned until it is done. The holder stays where the title wrote it.
struct Pending {
    kind: Kind,
    holder: Box<[u64; 4]>,
    heap: usize,
    ticks: u32,
}

#[derive(Default)]
struct State {
    pending: Vec<Pending>,
    /// The holders of tasks left pinned. The title still holds the task
    /// through them and may write to them, so they are never freed.
    left: Vec<Box<[u64; 4]>>,
    /// The last token found for each task type: (program, task type, token).
    cached: Vec<(usize, u64, u32)>,
    made: u64,
    said_no_token: bool,
}

static STATE: std::sync::Mutex<State> =
    std::sync::Mutex::new(State { pending: Vec::new(), left: Vec::new(), cached: Vec::new(), made: 0, said_no_token: false });

/// The token of `task` last found in `program`.
fn cached(cache: &[(usize, u64, u32)], program: usize, task: u64) -> Option<u32> {
    cache.iter().find(|&&(p, t, _)| p == program && t == task).map(|&(_, _, token)| token)
}

/// Keeps `token` as `task`'s, in place of the one it had.
fn remember(cache: &mut Vec<(usize, u64, u32)>, program: usize, task: u64, token: u32) {
    cache.retain(|&(_, t, _)| t != task);
    cache.push((program, task, token));
}

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

impl Memory for HostApi {
    fn read(&self, at: usize, out: &mut [u8]) -> bool {
        // SAFETY: PengVIn's guarded read into our buffer.
        at >= 0x1_0000 && unsafe { (self.memory.read)(at, out.as_mut_ptr(), out.len()) }
    }
}

/// The script program PengVIn runs natives in: the elected thread's frame
/// (+48h), whose +8 is the program. 0 outside a script tick.
fn program(s: &HostApi) -> usize {
    let thread = (s.natives.script_thread)();
    if thread == 0 {
        return 0;
    }
    s.u64(thread + 0x48).and_then(|frame| s.u64(frame as usize + 8)).unwrap_or(0) as usize
}

/// A Win64 call into the title, fault-guarded by PengVIn.
fn call(s: &HostApi, rva: usize, args: [u64; 2]) -> bool {
    let (mut rax, mut signal) = (0u64, 0u32);
    // SAFETY: a title function by its build's offset; PengVIn catches a fault.
    unsafe { (s.memory.call_win64)(s.title_base + rva, args.as_ptr(), 2, &mut rax, &mut signal) }
}

/// Calls create native `hash` with `args` the way the title's scripts do (see
/// the module); `None` when this is no create call larp would have made with
/// its id box, and the caller invokes it as it is.
pub(super) fn invoke(s: &HostApi, hash: u64, args: &[u64], out: &mut [u64; 4]) -> Option<bool> {
    let kind = kind(hash, args)?;
    let program = program(s);
    let mut st = state();
    let token = cached(&st.cached, program, kind.task).or_else(|| (program != 0).then(|| token(s, program, kind.task)).flatten());
    let Some(token) = token else {
        if !std::mem::replace(&mut st.said_no_token, true) {
            super::log(&format!("sixm: no {} task type in the script program PengVIn runs natives in ({program:#x}); not made", kind.what));
        }
        return Some(false);
    };
    remember(&mut st.cached, program, kind.task, token);
    let mut slots = args.to_vec();
    *slots.last_mut()? = u64::from(token);
    // SAFETY: the native's own slot count; PengVIn checks the thread and guards the handler.
    if !unsafe { (s.natives.invoke)(hash, slots.as_ptr(), slots.len(), out.as_mut_ptr(), 4) } {
        return Some(false);
    }
    let task = out[0] as usize;
    let heap = s.u64((s.memory.title_tls_block)() + 0x1470).unwrap_or(0) as usize;
    if task == 0 || heap == 0 || !(s.memory.is_readable)(task, 0x40) {
        super::log(&format!("sixm: the {} create native gave no task", kind.what));
        return Some(false);
    }
    let mut holder = Box::new([0u64; 4]);
    if !call(s, PIN, [holder.as_mut_ptr() as u64, task as u64]) || holder[0] as u32 == 0 {
        super::log(&format!("sixm: the {} task could not be held", kind.what));
        // Unheld, it is the title's own to finish, as any script's dropped task.
        return Some(true);
    }
    st.pending.push(Pending { kind, holder, heap, ticks: 0 });
    Some(true)
}

/// Once a tick: the pinned tasks that are done are released, with a line for
/// each refused and each left pinned.
pub(super) fn tick(s: &HostApi) {
    let heap = s.u64((s.memory.title_tls_block)() + 0x1470).unwrap_or(0) as usize;
    let mut st = state();
    let made = settle(&mut st, s, heap, |holder| {
        call(s, UNPIN, [holder.as_mut_ptr() as u64, 0]);
    });
    let before = st.made;
    st.made += made;
    if made > 0 && (before < 3 || st.made / 100 != before / 100) {
        super::log(&format!("sixm: {} entities made through the create task", st.made));
    }
}

/// One tick of the pinned tasks in the arena at `heap`: those done are
/// released with `unpin`, those running too long left pinned. How many were made.
fn settle(st: &mut State, mem: &impl Memory, heap: usize, mut unpin: impl FnMut(&mut [u64; 4])) -> u64 {
    let mut made = 0;
    for mut p in std::mem::take(&mut st.pending) {
        p.ticks += 1;
        // In another arena now, its handle means another slot: not read this tick.
        let found = if p.heap == heap { poll(mem, heap, p.holder[0] as u32, p.ticks) } else if p.ticks >= MAX_TICKS { Poll::Abandoned } else { Poll::Running };
        match found {
            Poll::Running => st.pending.push(p),
            Poll::Done(error) => {
                unpin(&mut p.holder);
                if error == 0 {
                    made += 1;
                } else {
                    super::log(&format!("sixm: the title refused a {} (error {error:#x})", p.kind.what));
                }
            }
            Poll::Abandoned => {
                super::log(&format!("sixm: a {} still not made after {MAX_TICKS} ticks; left pinned", p.kind.what));
                st.left.push(p.holder);
            }
        }
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Memory made up of byte runs at addresses; anything else is unreadable.
    #[derive(Default)]
    struct Fake(BTreeMap<usize, Vec<u8>>);

    impl Fake {
        fn put(&mut self, at: usize, bytes: &[u8]) -> &mut Self {
            self.0.insert(at, bytes.to_vec());
            self
        }
        fn set64(&mut self, at: usize, v: u64) -> &mut Self {
            self.put(at, &v.to_le_bytes())
        }
        fn set32(&mut self, at: usize, v: u32) -> &mut Self {
            self.put(at, &v.to_le_bytes())
        }
    }

    impl Memory for Fake {
        fn read(&self, at: usize, out: &mut [u8]) -> bool {
            let Some((start, bytes)) = self.0.range(..=at).next_back() else { return false };
            let off = at - start;
            if off + out.len() > bytes.len() {
                return false;
            }
            out.copy_from_slice(&bytes[off..off + out.len()]);
            true
        }
    }

    fn ped_args(last: u64) -> Vec<u64> {
        let mut a = vec![0u64; 14];
        a[13] = last;
        a
    }

    #[test]
    fn only_larps_id_box_calls_are_retokened() {
        let id = crate::world::ID_BOX;
        let mut object = vec![0u64; 11];
        object[10] = id;
        let mut vehicle = vec![0u64; 14];
        vehicle[13] = id;
        let cases: [(&str, u64, Vec<u64>, Option<&str>); 7] = [
            ("ped", n::CREATE_PED, ped_args(id), Some("ped")),
            ("vehicle", n::CREATE_VEHICLE, vehicle.clone(), Some("vehicle")),
            ("object", n::CREATE_OBJECT, object, Some("object")),
            ("a token already", n::CREATE_PED, ped_args(30611), None),
            ("too few slots", n::CREATE_PED, vec![id; 13], None),
            ("another native", n::CLONE_PED, ped_args(id), None),
            ("object slots on a vehicle", n::CREATE_VEHICLE, vehicle[3..].to_vec(), None),
        ];
        for (name, hash, args, want) in cases {
            assert_eq!(kind(hash, &args).map(|k| k.what), want, "{name}");
        }
        assert_eq!(kind(n::CREATE_VEHICLE, &ped_args(id)).unwrap().task, VEHICLE_TASK);
    }

    /// A program whose type table holds `ranges`: (first token, hashes).
    fn program_with(ranges: &[(u32, &[u64])]) -> Fake {
        let mut m = Fake::default();
        let (program, table) = (0x10_0000, 0x20_0000);
        m.set32(program + 0x144, ranges.len() as u32).set64(program + 0x148, table as u64);
        let mut entries = Vec::new();
        for (i, (first, hashes)) in ranges.iter().enumerate() {
            let (header, records) = (0x30_0000 + i * 0x1000, 0x40_0000 + i * 0x10_0000);
            let mut e = [0u8; 24];
            e[..8].copy_from_slice(&(header as u64).to_le_bytes());
            e[0x10..0x14].copy_from_slice(&first.to_le_bytes());
            e[0x14..0x18].copy_from_slice(&(first + hashes.len() as u32).to_le_bytes());
            entries.extend_from_slice(&e);
            let mut h = vec![0u8; 0x38];
            h[0x30..0x38].copy_from_slice(&(records as u64).to_le_bytes());
            m.put(header, &h);
            let mut r = vec![0u8; hashes.len() * RECORD];
            for (j, hash) in hashes.iter().enumerate() {
                r[j * RECORD + 0x10..j * RECORD + 0x18].copy_from_slice(&hash.to_le_bytes());
            }
            m.put(records, &r);
        }
        m.put(table, &entries);
        m
    }

    #[test]
    fn a_token_is_its_records_index_across_ranges_and_blocks() {
        let mut long = vec![1u64; 1500];
        long[1300] = PED_TASK;
        let m = program_with(&[(10, &[7, VEHICLE_TASK, 9]), (30_000, &long)]);
        assert_eq!(token(&m, 0x10_0000, VEHICLE_TASK), Some(11), "first range");
        assert_eq!(token(&m, 0x10_0000, PED_TASK), Some(31_300), "second range, second block");
        assert_eq!(token(&m, 0x10_0000, OBJECT_TASK), None, "not in the program");
        assert_eq!(token(&m, 0x99_0000, PED_TASK), None, "no program there");
    }

    #[test]
    fn each_task_type_keeps_its_own_token() {
        let mut cache = Vec::new();
        remember(&mut cache, 1, PED_TASK, 10);
        remember(&mut cache, 1, VEHICLE_TASK, 20);
        assert_eq!(cached(&cache, 1, PED_TASK), Some(10), "a vehicle's does not push out a ped's");
        assert_eq!(cached(&cache, 1, VEHICLE_TASK), Some(20));
        assert_eq!(cached(&cache, 2, PED_TASK), None, "another program");
        remember(&mut cache, 2, PED_TASK, 30);
        assert_eq!((cached(&cache, 1, PED_TASK), cached(&cache, 2, PED_TASK)), (None, Some(30)), "one a type");
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn a_task_left_pinned_keeps_its_holder() {
        let kind = Kind { what: "ped", task: PED_TASK };
        let holder = Box::new([0x3Fu64, 0, 0, 0]);
        let at = &*holder as *const [u64; 4];
        let mut st = State::default();
        st.pending.push(Pending { kind, holder, heap: 0x50_0000, ticks: MAX_TICKS - 2 });
        // Nothing readable: still running, then too long.
        let mut unpinned = 0;
        assert_eq!(settle(&mut st, &Fake::default(), 0x50_0000, |_| unpinned += 1), 0);
        assert_eq!((st.pending.len(), st.left.len()), (1, 0));
        settle(&mut st, &Fake::default(), 0x50_0000, |_| unpinned += 1);
        assert_eq!((st.pending.len(), st.left.len(), unpinned), (0, 1, 0));
        assert_eq!(&*st.left[0] as *const [u64; 4], at, "where the title wrote it");
        assert_eq!(st.left[0][0], 0x3F);
    }

    #[test]
    fn a_pinned_task_is_found_through_its_handle_and_done_at_status_five() {
        let (heap, slots, task) = (0x50_0000, 0x60_0000, 0x70_0000);
        let handle = (3 << 4) | 0xF; // slot 3; low bits are not the index
        let state = |status: u64, error: u64| {
            let mut m = Fake::default();
            m.set64(heap + 0x1610, slots as u64).set32(heap + 0x161C, 16);
            let mut s = vec![0u8; 4 * 16];
            s[48..56].copy_from_slice(&((task as u64) | 0x02 << 56).to_le_bytes());
            m.put(slots, &s);
            let mut t = vec![0u8; 0x40];
            t[0x10..0x18].copy_from_slice(&(status << 16 | 0xABCD).to_le_bytes());
            t[0x20..0x28].copy_from_slice(&error.to_le_bytes());
            m.put(task, &t);
            m
        };
        assert_eq!(resolve(&state(5, 0), heap, handle), Some(task));
        let cases = [
            ("made", state(5, 0), 1, Poll::Done(0)),
            ("refused", state(5, 7), 1, Poll::Done(7)),
            ("running", state(2, 0), 1, Poll::Running),
            ("running too long", state(2, 0), MAX_TICKS, Poll::Abandoned),
            ("done on its last tick", state(5, 0), MAX_TICKS, Poll::Done(0)),
            ("unreadable heap", Fake::default(), 1, Poll::Running),
        ];
        for (name, m, ticks, want) in cases {
            assert_eq!(poll(&m, heap, handle, ticks), want, "{name}");
        }
    }
}
