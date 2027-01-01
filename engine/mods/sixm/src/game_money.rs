//! The game's own money as it changes, for client scripts: the
//! `money_changed(now, before)` event.
//!
//! The title keeps the player's money as `CURRENCY_CASH` items in three
//! buckets: the wallet (cash), the bank and the stash. Each time a booking
//! changes them it tells its HUD the new sums, through one function
//! (title+0xB7CA60) called with four numbers: everything, the cash, the stash
//! and the bank, each from the title's own getter (+0xB7CA30, +0xB7C9E0,
//! +0xB7C990, +0xB7C910; the cash one sums bucket 0x96F2DE61, the stash
//! 0xA1768710, the bank 0x545AA73A and 0x3CC9BCDC). It is called from the
//! title's money-change notice (+0xB7C840, seven callers) and from one other
//! place (+0x3325950).
//!
//! A few bytes put inside that function copy the four numbers to memory of
//! ours, between two counts of a sequence (odd while it writes); the scripts'
//! tick reads them there. The odd count is also a lock: a caller takes it
//! with `lock bts` and waits while another holds it, so callers on two
//! threads take turns and a read never mixes two calls' numbers (nothing
//! shows that the title only calls it from one thread). Nothing is called
//! from the title's thread, and the numbers are only read. The first nine bytes of the function are left as
//! they are, so code that checks them before calling it still finds them.
//!
//! The copy goes in only once a client resource listens for `money_changed`.
//! When the patcher declines without writing (another thread stands inside
//! those bytes), it is tried again later; code that is not this build's is
//! never patched.
//!
//! Read from the image recognised by `pool::title`, with
//! a disassembler, not seen running yet: on any other code at that place
//! nothing is put in and the event never comes.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use larp_mod_api::Mod;
use serde_json::{Value as Json, json};

/// The HUD's "money changed" function: `(all, cash, stash, bank)`.
const UPDATED: usize = 0xB7_CA60;
/// Its first bytes, up to where ours go: `sub rsp,48h; lea rax,[rsp+40h]`.
const HEAD: [u8; 9] = [0x48, 0x83, 0xec, 0x48, 0x48, 0x8d, 0x44, 0x24, 0x40];
/// Where ours go: the arguments are still in RCX, RDX, R8 and R9 there.
const AT: usize = UPDATED + HEAD.len();
/// The instructions moved to the stub: `lea r11,[rsp+30h]; lea r10,[rsp+28h];
/// mov [rax],r9; lea r9,[rsp+38h]`. None reads the flags or RIP, and R11 is
/// written by the first, so the stub may use it first.
const MOVED: [u8; 18] = [
    0x4c, 0x8d, 0x5c, 0x24, 0x30, 0x4c, 0x8d, 0x54, 0x24, 0x28, 0x4c, 0x89, 0x08, 0x4c, 0x8d, 0x4c,
    0x24, 0x38,
];
/// The rest of the function, to the end: the arguments' places, the call
/// that does the work, the return.
const TAIL: [u8; 32] = [
    0x49, 0x89, 0x13, 0x49, 0x89, 0x0a, 0x4c, 0x89, 0xd1, 0x4c, 0x89, 0xda, 0x4d, 0x89, 0x01, 0x4d,
    0x89, 0xc8, 0x49, 0x89, 0xc1, 0xe8, 0x1b, 0x01, 0, 0, 0x90, 0x48, 0x83, 0xc4, 0x48, 0xc3,
];

/// The copy: [sequence, all, cash, stash, bank].
type Slots = [AtomicU64; 5];

/// The player's money as the game last told its HUD.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Money {
    pub cash: i64,
    pub bank: i64,
    pub stash: i64,
}

impl Money {
    pub(crate) fn json(self) -> Json {
        json!({ "cash": self.cash, "bank": self.bank, "stash": self.stash })
    }
}

/// Takes the sequence's low bit (odd: being written), waiting while another
/// caller holds it: `lock bts qword [r11],0; jnc taken; pause; jmp back`.
const TAKE: [u8; 12] = [
    0xf0, 0x49, 0x0f, 0xba, 0x2b, 0x00, 0x73, 0x04, 0xf3, 0x90, 0xeb, 0xf4,
];
/// Even again, which lets the next caller in: `lock inc qword [r11]`.
const GIVE: [u8; 4] = [0xf0, 0x49, 0xff, 0x03];

/// The copy of the four numbers: take the sequence, copy, give it back.
/// Uses only R11 and the flags.
fn publish(slots: usize) -> Vec<u8> {
    let mut code = vec![0x49, 0xbb]; // mov r11, slots
    code.extend(slots.to_le_bytes());
    code.extend(TAKE);
    code.extend([0x49, 0x89, 0x4b, 0x08]); // mov [r11+8], rcx (all)
    code.extend([0x49, 0x89, 0x53, 0x10]); // mov [r11+16], rdx (cash)
    code.extend([0x4d, 0x89, 0x43, 0x18]); // mov [r11+24], r8 (stash)
    code.extend([0x4d, 0x89, 0x4b, 0x20]); // mov [r11+32], r9 (bank)
    code.extend(GIVE);
    code
}

/// The stub that goes at [`AT`]: the copy, then the moved instructions and
/// back.
fn stub(base: usize, slots: usize) -> Vec<u8> {
    let mut code = publish(slots);
    code.extend(MOVED);
    code.extend(crate::crashfix::jump(base + AT + MOVED.len()));
    code
}

/// The numbers in `slots`, with their sequence, or none while they are being
/// written.
fn read(slots: &Slots) -> Option<(u64, Money)> {
    let seq = slots[0].load(Ordering::Acquire);
    if seq % 2 == 1 {
        return None;
    }
    let get = |i: usize| slots[i].load(Ordering::Acquire) as i64;
    let money = Money {
        cash: get(2),
        bank: get(4),
        stash: get(3),
    };
    (slots[0].load(Ordering::Acquire) == seq).then_some((seq, money))
}

/// What the scripts were last told.
#[derive(Default)]
struct Watch {
    /// The sequence last read; none before the first read.
    seq: Option<u64>,
    last: Option<Money>,
}

impl Watch {
    /// A change to tell: the money now and before (none when nothing was
    /// written before). The first read only takes what is there: the copy
    /// may be an earlier load's, and what it holds is no change.
    fn see(&mut self, seq: u64, money: Money) -> Option<(Money, Option<Money>)> {
        match self.seq.replace(seq) {
            None => {
                self.last = (seq != 0).then_some(money);
                None
            }
            Some(last) if last == seq => None,
            Some(_) => {
                let before = self.last.replace(money);
                (before != Some(money)).then_some((money, before))
            }
        }
    }

    /// Nobody is told for now: the next read is a first read again, so what
    /// changed meanwhile is never told as a change.
    fn pause(&mut self) {
        *self = Watch::default();
    }
}

/// What came of one try to put the copy in.
enum Attempt {
    In(&'static Slots),
    /// Declined without writing anything (the title not found yet, a peer
    /// thread inside the bytes): may work on a later try.
    Later,
    /// Not this build's code, or written and not as it must be: never again.
    Never,
}

/// Putting the copy in: tried until it is in or can never be.
enum Setup {
    /// Next try at `next` seconds; `wait` after that one.
    Trying {
        next: f64,
        wait: f64,
    },
    In(&'static Slots),
    Off,
}

/// The first wait after a declined try, in seconds, doubled each time.
const FIRST_WAIT: f64 = 1.0;
/// The longest wait between two tries: each one stops every thread a moment.
const LONGEST_WAIT: f64 = 60.0;

impl Setup {
    const NEW: Setup = Setup::Trying {
        next: f64::NEG_INFINITY,
        wait: FIRST_WAIT,
    };

    /// The copy, trying `attempt` if it is not in yet and a try is due.
    fn get(&mut self, now: f64, attempt: impl FnOnce() -> Attempt) -> Option<&'static Slots> {
        match *self {
            Setup::In(slots) => return Some(slots),
            Setup::Off => return None,
            Setup::Trying { next, .. } if now < next => return None,
            Setup::Trying { wait, .. } => {
                *self = match attempt() {
                    Attempt::In(slots) => Setup::In(slots),
                    Attempt::Never => Setup::Off,
                    Attempt::Later => Setup::Trying {
                        next: now + wait,
                        wait: (wait * 2.0).min(LONGEST_WAIT),
                    },
                }
            }
        }
        match *self {
            Setup::In(slots) => Some(slots),
            _ => None,
        }
    }
}

static SETUP: Mutex<Setup> = Mutex::new(Setup::NEW);
static WATCH: Mutex<Watch> = Mutex::new(Watch {
    seq: None,
    last: None,
});

fn install(m: &Mod) -> Attempt {
    let Some(base) = crate::pool::title() else {
        return Attempt::Later;
    };
    if let Some(slots) = crate::crashfix::previous_state(base + AT, 2, |slots| stub(base, slots)) {
        return Attempt::In(slots);
    }
    if !crate::pool::matches_code(UPDATED, &HEAD)
        || !crate::pool::matches_code(AT, &MOVED)
        || !crate::pool::matches_code(AT + MOVED.len(), &TAIL)
    {
        m.log("money_changed: the game's money code is not what this build has; no event");
        return Attempt::Never;
    }
    // Process-lifetime memory, like the stub that writes it; the same for
    // every try.
    static FRESH: OnceLock<&'static Slots> = OnceLock::new();
    let slots = *FRESH.get_or_init(|| Box::leak(Box::new([const { AtomicU64::new(0) }; 5])));
    let code = stub(base, slots.as_ptr() as usize);
    let status = crate::crashfix::install("money changed", base + AT, &MOVED, MOVED.len(), &code);
    if status == "the guard is in" {
        m.log(&format!("money_changed: {status}"));
        Attempt::In(slots)
    } else if status.ends_with("nothing published") {
        m.log(&format!("money_changed: {status}; tried again later"));
        Attempt::Later
    } else {
        m.log(&format!("money_changed: {status}; no event"));
        Attempt::Never
    }
}

/// Nobody listens, or the client is not connected: the next change told is
/// measured from what the game holds when telling starts again.
pub(crate) fn pause() {
    WATCH.lock().unwrap_or_else(PoisonError::into_inner).pause();
}

/// The game's money changed since the last call: now, and before (none for
/// the first change seen). Puts the copy in on the first call, and again
/// later while it was declined without being written.
pub(crate) fn take_change(m: &Mod) -> Option<(Money, Option<Money>)> {
    let now = m.seconds();
    let slots = SETUP
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(now, || install(m))?;
    let (seq, money) = read(slots)?;
    let mut watch = WATCH.lock().unwrap_or_else(PoisonError::into_inner);
    if watch.seq.is_none() {
        // Once each time telling starts: the copy is read, and how many
        // calls it had already.
        m.log(&format!("money_changed: watching, sequence {seq}"));
    }
    watch.see(seq, money)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stub_takes_copies_gives_and_goes_back() {
        let (base, slots) = (0x1_4000_0000, 0x2_0000_1000);
        let code = stub(base, slots);
        assert_eq!(&code[..2], &[0x49, 0xbb]);
        assert_eq!(&code[2..10], &slots.to_le_bytes());
        assert_eq!(&code[10..22], &TAKE);
        // The wait jumps back to the `lock bts`, the taken branch past the wait.
        assert_eq!(
            (8 + TAKE[7] as usize, 12 - (0x100 - TAKE[11] as usize)),
            (12, 0)
        );
        // RCX, RDX, R8, R9 to +8, +16, +24, +32 of R11.
        assert_eq!(
            &code[22..38],
            &[
                0x49, 0x89, 0x4b, 8, 0x49, 0x89, 0x53, 16, 0x4d, 0x89, 0x43, 24, 0x4d, 0x89, 0x4b,
                32
            ]
        );
        assert_eq!(&code[38..42], &GIVE);
        assert_eq!(&code[42..60], &MOVED);
        assert_eq!(&code[60..], &crate::crashfix::jump(base + 0xB7_CA60 + 27));
    }

    #[cfg_attr(windows, link(name = "kernel32"))]
    unsafe extern "win64" {
        fn VirtualAlloc(
            at: *const std::ffi::c_void,
            len: usize,
            kind: u32,
            protect: u32,
        ) -> *mut u8;
        fn VirtualFree(at: *mut u8, len: usize, kind: u32) -> i32;
    }

    #[test]
    fn callers_on_many_threads_never_mix_their_numbers() {
        // The stub's own copy, run as a function (R11 is a scratch register
        // there too) by four threads at once while another reads.
        let slots: &'static Slots = Box::leak(Box::new([const { AtomicU64::new(0) }; 5]));
        let mut code = publish(slots.as_ptr() as usize);
        code.push(0xc3); // ret
        // SAFETY: new memory of our own, freed once every thread is done.
        let page = unsafe { VirtualAlloc(std::ptr::null(), 4096, 0x3000, 0x40) };
        assert!(!page.is_null());
        // SAFETY: the page is ours, writable and large enough.
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), page, code.len()) };
        // SAFETY: the code just written, which takes four numbers and returns.
        let call =
            unsafe { std::mem::transmute::<*mut u8, extern "win64" fn(u64, u64, u64, u64)>(page) };
        const WRITERS: u64 = 4;
        const CALLS: u64 = 1_000_000;
        let done = std::sync::atomic::AtomicBool::new(false);
        let (reads, mixed) = std::thread::scope(|s| {
            let reader = s.spawn(|| {
                let (mut reads, mut mixed) = (0u64, 0u64);
                while !done.load(Ordering::Relaxed) {
                    if let Some((_, m)) = read(slots) {
                        reads += 1;
                        if m.cash != m.stash || m.cash != m.bank {
                            mixed += 1;
                        }
                    }
                }
                (reads, mixed)
            });
            let writers: Vec<_> = (0..WRITERS)
                .map(|w| {
                    s.spawn(move || {
                        for i in 0..CALLS {
                            let v = (w << 32) | i;
                            call(v, v, v, v);
                        }
                    })
                })
                .collect();
            for w in writers {
                w.join().unwrap();
            }
            done.store(true, Ordering::Relaxed);
            reader.join().unwrap()
        });
        // SAFETY: the page allocated above; no thread runs it any more.
        assert_ne!(unsafe { VirtualFree(page, 0, 0x8000) }, 0);
        assert!(reads > 0);
        assert_eq!(mixed, 0, "a read mixed two calls' numbers");
        assert_eq!(
            slots[0].load(Ordering::Relaxed),
            2 * WRITERS * CALLS,
            "two counts a call"
        );
    }

    #[test]
    fn the_moved_instructions_end_where_the_tail_begins() {
        assert_eq!(AT + MOVED.len(), UPDATED + 0x1b);
        // At least the jump that goes over them.
        assert!(MOVED.len() >= 14);
        // The whole function, as read from the title: 0x3B bytes.
        assert_eq!(HEAD.len() + MOVED.len() + TAIL.len(), 0x3b);
    }

    #[test]
    fn a_copy_being_written_is_not_read() {
        let slots: Slots = [const { AtomicU64::new(0) }; 5];
        for (i, v) in [7u64, 100, 40, 10, 50].into_iter().enumerate() {
            slots[i].store(v, Ordering::Relaxed);
        }
        assert_eq!(read(&slots), None, "odd: being written");
        slots[0].store(8, Ordering::Relaxed);
        assert_eq!(
            read(&slots),
            Some((
                8,
                Money {
                    cash: 40,
                    bank: 50,
                    stash: 10
                }
            ))
        );
    }

    #[test]
    fn only_a_new_and_different_sum_is_told() {
        let mut w = Watch::default();
        let a = Money {
            cash: 100,
            bank: 5000,
            stash: 0,
        };
        let b = Money { cash: 80, ..a };
        assert_eq!(w.see(0, a), None, "nothing written yet");
        assert_eq!(w.see(2, a), Some((a, None)), "the first: no before");
        let mut again = Watch::default();
        assert_eq!(again.see(6, a), None, "an earlier load's copy: no change");
        assert_eq!(again.see(8, b), Some((b, Some(a))));
        assert_eq!(w.see(2, b), None, "the same sequence");
        assert_eq!(w.see(4, a), None, "told again, unchanged");
        assert_eq!(w.see(6, b), Some((b, Some(a))));
        assert_eq!(w.see(8, a), Some((a, Some(b))));
    }

    #[test]
    fn what_changed_while_nobody_listened_is_not_told() {
        let mut w = Watch::default();
        let a = Money {
            cash: 100,
            bank: 5000,
            stash: 0,
        };
        let b = Money { cash: 900, ..a };
        let c = Money { cash: 850, ..a };
        assert_eq!(w.see(2, a), None);
        w.pause();
        // Changed meanwhile (offline, another server): the new start.
        assert_eq!(w.see(10, b), None);
        assert_eq!(w.see(12, c), Some((c, Some(b))));
    }

    fn some_slots() -> &'static Slots {
        Box::leak(Box::new([const { AtomicU64::new(0) }; 5]))
    }

    #[test]
    fn a_declined_try_is_tried_again_later() {
        let slots = some_slots();
        let mut setup = Setup::NEW;
        let mut tries = 0;
        assert!(
            setup
                .get(10.0, || {
                    tries += 1;
                    Attempt::Later
                })
                .is_none()
        );
        assert!(setup.get(10.5, || unreachable!("not due yet")).is_none());
        assert!(
            setup
                .get(11.0, || {
                    tries += 1;
                    Attempt::Later
                })
                .is_none()
        );
        // Waits twice as long after the second refusal.
        assert!(setup.get(12.5, || unreachable!("not due yet")).is_none());
        let got = setup.get(13.0, || {
            tries += 1;
            Attempt::In(slots)
        });
        assert!(got.is_some_and(|s| std::ptr::eq(s, slots)));
        assert_eq!(tries, 3);
        assert!(setup.get(13.1, || unreachable!("in already")).is_some());
    }

    #[test]
    fn code_that_is_not_this_builds_is_never_tried_again() {
        let mut setup = Setup::NEW;
        assert!(setup.get(0.0, || Attempt::Never).is_none());
        assert!(setup.get(1e9, || unreachable!("never again")).is_none());
    }

    #[test]
    fn the_wait_between_tries_stops_growing() {
        let mut setup = Setup::NEW;
        let mut tries = 0;
        for i in 0..20 {
            setup.get(f64::from(i) * LONGEST_WAIT, || {
                tries += 1;
                Attempt::Later
            });
        }
        assert_eq!(tries, 20, "a try at least every {LONGEST_WAIT} s");
    }

    #[test]
    fn money_goes_to_scripts_by_name() {
        let v = Money {
            cash: 12,
            bank: 34,
            stash: 0,
        }
        .json();
        assert_eq!(v, json!({ "cash": 12, "bank": 34, "stash": 0 }));
    }
}
