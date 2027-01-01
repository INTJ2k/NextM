//! One known fault of the title that is survived instead of ending the game.
//!
//! The title resets a target-scan buffer of the player ped's component in
//! `sub_1409B2AA0` (title RVA 0x9B2AA0). The buffer's list pointer (`buf+0x18`)
//! is sometimes a pool slot that was reserved and never committed, and the
//! reset's first use of it, the virtual call's `mov rax, [rcx]` at
//! title+0x9B2AEA, faults on the read. The bytes around it:
//!
//! ```text
//! 9B2AE1  48 8B 4E 18     mov  rcx, [rsi+18h]   ; L = buf->list (rsi = buf)
//! 9B2AE5  48 85 C9        test rcx, rcx
//! 9B2AE8  74 25           jz   9B2B0F
//! 9B2AEA  48 8B 01        mov  rax, [rcx]       ; the fault
//! 9B2AED  FF 50 30        call [rax+30h]
//! ...                                           ; b37 = 0, deleting dtor, buf->list = 0
//! 9B2B0F  48 B8 01..01    mov  rax, 101010101010101h   ; the tail, where L == 0 goes
//! ```
//!
//! A vectored handler, added last so larp's own handlers see their faults
//! first, takes that exact fault: it clears `buf->list` (the slot is leaked)
//! and `buf->b37` as the skipped block would, and resumes at 0x9B2B0F, the
//! place the `jz` takes when there is no list. The tail reads only rsi (buf)
//! and rsp (the frame after `sub rsp, 20h`), both the same as on that path;
//! rax and rcx it sets itself. Any other fault goes on untouched.
//!
//! The same bad list can also be readable: its first word is then a "vtable"
//! whose slot +0x30 is 0, and `call [rax+30h]` jumps to address 0 (seen in the
//! M4 dense-strip glide, 2026-12-20: execute at 0x0, return address
//! title+0x9B2AF0). That fault is taken the same way: the return address is
//! popped, so rsp is the frame again, and the reset resumes at 0x9B2B0F.
//! It is matched only when rax is still the list's first word and that word's
//! slot +0x30 really is 0.
//!
//! Its first word can also be 0 or point at nothing: then `call [rax+30h]`
//! itself (title+0x9B2AED) faults reading rax+0x30 (seen in the M4 glide,
//! 2026-12-20: read of 0x30). Nothing was pushed yet, so it is taken like the
//! first case. It is matched only when rax is the list's first word and the
//! address read is exactly rax+0x30.
//!
//! The handler sees every fault in the process, so it never touches memory
//! directly: every read and write goes through `ReadProcessMemory` /
//! `WriteProcessMemory` on this process, which fail instead of faulting, even
//! when the title frees the memory meanwhile. A fault that doesn't match in
//! every detail, or whose buffer can't be written, goes on to the next handler
//! untouched.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering};

use windows_sys::Win32::System::Diagnostics::Debug::CONTEXT;

/// The faulting `mov rax, [rcx]`.
pub(crate) const FAULT_RVA: u64 = 0x9B_2AEA;
/// The return address of `call [rax+30h]`, the instruction after it.
pub(crate) const CALL_RETURN_RVA: u64 = 0x9B_2AF0;
/// The `call [rax+30h]` itself.
pub(crate) const CALL_RVA: u64 = 0x9B_2AED;
/// Where the `jz` goes when there is no list.
pub(crate) const RESUME_RVA: u64 = 0x9B_2B0F;
/// `mov rax, [rcx]; call [rax+30h]`, little-endian in the low six bytes.
const FAULT_BYTES: u64 = 0x30_50FF_018B_48;
/// `mov rax, imm64`.
const RESUME_BYTES: u64 = 0xB8_48;
/// The second virtual call on the same object, its destructor: `call [rax]` (edx = 1), after
/// `mov rcx, [rsi+18h]; mov rax, [rcx]`.
pub(crate) const DTOR_CALL_RVA: u64 = 0x9B_2B05;
/// Its return address: `mov qword [rsi+18h], 0`, where the title drops the object itself.
pub(crate) const DTOR_RETURN_RVA: u64 = 0x9B_2B07;
/// `call [rax]; mov qword [rsi+18h], ...`, little-endian in the low six bytes.
const DTOR_BYTES: u64 = 0x18_46C7_4810_FF;
const LIST: u64 = 0x18;
/// The dispatch slot of `call [rax+30h]`.
const SLOT: u64 = 0x30;
const ACTIVE: u64 = 0x37;

const ACCESS_VIOLATION: i32 = 0xC000_0005_u32 as i32;

static BASE: AtomicUsize = AtomicUsize::new(0);
static CAUGHT: AtomicU64 = AtomicU64::new(0);

/// How many times the fault was survived this run.
pub fn caught() -> u64 {
    CAUGHT.load(Ordering::Relaxed)
}

/// The fault as the handler sees it: the record's code and parameters, and
/// the faulting thread's registers.
pub(crate) struct Fault<'a> {
    pub code: i32,
    /// `ExceptionInformation[..NumberParameters]`: for an access violation,
    /// [0] is 0 for a read and [1] the address.
    pub params: &'a [usize],
    pub context: &'a CONTEXT,
}

/// The buffer (rsi) when this is exactly the title's bad target-scan list:
/// a read fault at title+[`FAULT_RVA`] on the expected bytes, at the address
/// in rcx, with rcx still the buffer's list. `read` reads 8 bytes (`None`
/// when it can't).
pub(crate) fn target_scan_buffer(base: u64, f: &Fault, read: impl Fn(u64) -> Option<u64>) -> Option<u64> {
    buffer_check(base, f, read).ok()
}

/// [`target_scan_buffer`] with the first condition that failed.
fn buffer_check(base: u64, f: &Fault, read: impl Fn(u64) -> Option<u64>) -> Result<u64, &'static str> {
    let c = f.context;
    av_read(base, f)?;
    if c.Rip != base + FAULT_RVA {
        return Err("rip not 9B2AEA");
    }
    if f.params[1] as u64 != c.Rcx {
        return Err("address not rcx");
    }
    if c.Rcx == 0 {
        return Err("rcx 0");
    }
    title_bytes(base, c.Rip, &read)?;
    buffer_holds_rcx(c, &read)
}

/// The buffer (rsi) when the bad list was readable and its slot +0x30 was 0:
/// an execute fault at address 0 whose return address (at rsp) is
/// title+[`CALL_RETURN_RVA`], on the expected bytes, with rcx still the
/// buffer's list.
pub(crate) fn target_scan_null_call(base: u64, f: &Fault, read: impl Fn(u64) -> Option<u64>) -> Option<u64> {
    null_call_check(base, f, read).ok()
}

/// [`target_scan_null_call`] with the first condition that failed.
fn null_call_check(base: u64, f: &Fault, read: impl Fn(u64) -> Option<u64>) -> Result<u64, &'static str> {
    let c = f.context;
    if base == 0 {
        return Err("no base");
    }
    if f.code != ACCESS_VIOLATION {
        return Err("not an access violation");
    }
    if f.params.len() < 2 {
        return Err("no address");
    }
    if !matches!(f.params[0], 0 | 8) {
        return Err("not a read or execute");
    }
    if c.Rip != 0 {
        return Err("rip not 0");
    }
    if f.params[1] != 0 {
        return Err("address not 0");
    }
    if c.Rcx == 0 {
        return Err("rcx 0");
    }
    if c.Rax == 0 {
        return Err("rax 0");
    }
    if read(c.Rsp).ok_or("[rsp] unreadable")? != base + CALL_RETURN_RVA {
        return Err("[rsp] not 9B2AF0");
    }
    // rax is the list's first word and its slot +0x30 is the null target.
    if read(c.Rcx).ok_or("[rcx] unreadable")? != c.Rax {
        return Err("[rcx] not rax");
    }
    if read(c.Rax + SLOT).ok_or("[rax+30] unreadable")? != 0 {
        return Err("[rax+30] not 0");
    }
    title_bytes(base, base + FAULT_RVA, &read)?;
    buffer_holds_rcx(c, &read)
}

/// The bad-vtable case: `call [rax+30h]` faults reading rax+0x30, where rax
/// is the list's first word. Returns the buffer (rsi) when every detail holds.
pub(crate) fn target_scan_bad_vtable(base: u64, f: &Fault, read: impl Fn(u64) -> Option<u64>) -> Option<u64> {
    bad_vtable_check(base, f, read).ok()
}

/// [`target_scan_bad_vtable`] with the first condition that failed.
fn bad_vtable_check(base: u64, f: &Fault, read: impl Fn(u64) -> Option<u64>) -> Result<u64, &'static str> {
    let c = f.context;
    av_read(base, f)?;
    if c.Rip != base + CALL_RVA {
        return Err("rip not 9B2AED");
    }
    if c.Rcx == 0 {
        return Err("rcx 0");
    }
    if !slot_address(f.params[1] as u64, c.Rax.wrapping_add(SLOT)) {
        return Err("address not rax+30");
    }
    title_bytes(base, base + FAULT_RVA, &read)?;
    if read(c.Rcx).ok_or("[rcx] unreadable")? != c.Rax {
        return Err("[rcx] not rax");
    }
    buffer_holds_rcx(c, &read)
}

/// Whether `reported` is the read of `slot`: the address itself, or, when `slot` isn't a canonical
/// x64 address (a garbage vtable word, seen live 12-21: rax 0xc5637af7c4858cd6), the all-ones
/// address Windows reports for the general-protection fault such a read raises.
fn slot_address(reported: u64, slot: u64) -> bool {
    reported == slot || (reported == u64::MAX && !canonical(slot))
}

/// Bits 63..47 all equal: an address the CPU can form.
fn canonical(a: u64) -> bool {
    let top = a >> 47;
    top == 0 || top == 0x1_FFFF
}

/// The destructor case: the object at [rsi+18h] survived `call [rax+30h]` but its vtable is bad
/// at `call [rax]` (title+0x9B2B05), live 12-21 on a 64 m baked strip: either the call jumped to
/// a target that can't run (rip = [rax], 0 or garbage; return address title+0x9B2B07 at rsp:
/// popped), or reading [rax] faulted at the call (rax unreadable, or not canonical and reported
/// at all ones). Returns the buffer (rsi) and whether a return address was pushed.
pub(crate) fn target_scan_bad_dtor(base: u64, f: &Fault, read: impl Fn(u64) -> Option<u64>) -> Option<(u64, bool)> {
    dtor_check(base, f, read).ok()
}

/// [`target_scan_bad_dtor`] with the first condition that failed.
fn dtor_check(base: u64, f: &Fault, read: impl Fn(u64) -> Option<u64>) -> Result<(u64, bool), &'static str> {
    let c = f.context;
    if base == 0 {
        return Err("no base");
    }
    if f.code != ACCESS_VIOLATION {
        return Err("not an access violation");
    }
    if f.params.len() < 2 {
        return Err("no address");
    }
    let (kind, addr) = (f.params[0], f.params[1] as u64);
    let popped = if c.Rip == base + DTOR_CALL_RVA {
        if kind != 0 {
            return Err("not a read");
        }
        if !slot_address(addr, c.Rax) {
            return Err("address not rax");
        }
        false
    } else if matches!(kind, 0 | 8) && addr == c.Rip {
        if read(c.Rsp).ok_or("[rsp] unreadable")? != base + DTOR_RETURN_RVA {
            return Err("[rsp] not 9B2B07");
        }
        if read(c.Rax).ok_or("[rax] unreadable")? != c.Rip {
            return Err("[rax] not rip");
        }
        true
    } else {
        return Err("rip not 9B2B05");
    };
    if c.Rcx == 0 {
        return Err("rcx 0");
    }
    if read(c.Rcx).ok_or("[rcx] unreadable")? != c.Rax {
        return Err("[rcx] not rax");
    }
    if read(base + DTOR_CALL_RVA).ok_or("dtor code unreadable")? & 0xFFFF_FFFF_FFFF != DTOR_BYTES {
        return Err("dtor bytes differ");
    }
    title_bytes(base, base + FAULT_RVA, &read)?;
    Ok((buffer_holds_rcx(c, &read)?, popped))
}

/// A read access violation with its address, with a title mapped.
fn av_read(base: u64, f: &Fault) -> Result<(), &'static str> {
    if base == 0 {
        return Err("no base");
    }
    if f.code != ACCESS_VIOLATION {
        return Err("not an access violation");
    }
    if f.params.len() < 2 {
        return Err("no address");
    }
    if f.params[0] != 0 {
        return Err("not a read");
    }
    Ok(())
}

/// The title's own bytes: the fault's six at `at` and the resume's two.
fn title_bytes(base: u64, at: u64, read: &impl Fn(u64) -> Option<u64>) -> Result<(), &'static str> {
    if read(at).ok_or("code unreadable")? & 0xFFFF_FFFF_FFFF != FAULT_BYTES {
        return Err("fault bytes differ");
    }
    if read(base + RESUME_RVA).ok_or("resume unreadable")? & 0xFFFF != RESUME_BYTES {
        return Err("resume bytes differ");
    }
    Ok(())
}

/// rsi, when the buffer it points at still holds rcx as its list.
fn buffer_holds_rcx(c: &CONTEXT, read: &impl Fn(u64) -> Option<u64>) -> Result<u64, &'static str> {
    if read(c.Rsi + LIST).ok_or("[rsi+18] unreadable")? != c.Rcx {
        return Err("[rsi+18] not rcx");
    }
    Ok(c.Rsi)
}

/// A fixed buffer to format one log line in without allocating; text past
/// its end is dropped.
struct Line {
    buf: [u8; 1024],
    len: usize,
}

impl Line {
    fn new() -> Self {
        Line { buf: [0; 1024], len: 0 }
    }
    fn as_str(&self) -> &str {
        // Only `write_str` fills it, and it cuts at a char boundary.
        std::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }
}

impl std::fmt::Write for Line {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let room = self.buf.len() - self.len;
        let mut n = s.len().min(room);
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        self.buf[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
        self.len += n;
        Ok(())
    }
}

/// An address as title+rva when it falls in the title's image
/// (`base..end`), else as it is; `-` when there is none.
struct Place {
    base: u64,
    end: u64,
    at: Option<u64>,
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.at {
            Some(a) if self.base != 0 && (self.base..self.end).contains(&a) => write!(f, "title+{:#x}", a - self.base),
            Some(a) => write!(f, "{a:#x}"),
            None => f.write_str("-"),
        }
    }
}

fn reason<T>(r: Result<T, &'static str>) -> &'static str {
    r.err().unwrap_or("matched")
}

/// The target-scan window: rip in title+0x9B2AEA..=0x9B2B0F, or an execute
/// fault (or one at rip 0) whose return address is title+0x9B2AF0, the
/// null-call form. [rsp] is read only for execute faults.
fn in_window(base: u64, f: &Fault, read: &impl Fn(u64) -> Option<u64>) -> bool {
    let rip = f.context.Rip;
    if base == 0 {
        return false;
    }
    if (base + FAULT_RVA..=base + RESUME_RVA).contains(&rip) {
        return true;
    }
    let execute = f.params.first() == Some(&8) || rip == 0;
    execute && matches!(read(f.context.Rsp), Some(r) if r == base + CALL_RETURN_RVA || r == base + DTOR_RETURN_RVA)
}

/// One line on a target-scan fault no matcher took (or whose recovery
/// declined, `declined`): where (rip and the fault address title-relative
/// inside the title's image `base..end`), the code, the access, the registers
/// and, per matcher, the first condition that failed. No memory is shown: a
/// matcher's reason says what it found. False, with nothing written, outside
/// the window or when a matcher took it and recovery didn't decline. Only
/// reads, through `read`, and only what the matchers read.
fn diagnose(
    base: u64, end: u64, f: &Fault, read: impl Fn(u64) -> Option<u64>, declined: bool, out: &mut impl std::fmt::Write,
) -> bool {
    if !in_window(base, f, &read) {
        return false;
    }
    let (b, n, v) = (buffer_check(base, f, &read), null_call_check(base, f, &read), bad_vtable_check(base, f, &read));
    let d = dtor_check(base, f, &read);
    if !declined && (b.is_ok() || n.is_ok() || v.is_ok() || d.is_ok()) {
        return false;
    }
    let c = f.context;
    let kind = match f.params.first() {
        Some(0) => "read",
        Some(1) => "write",
        Some(8) => "execute",
        Some(_) => "other",
        None => "-",
    };
    let rip = Place { base, end, at: Some(c.Rip) };
    let addr = Place { base, end, at: f.params.get(1).map(|&a| a as u64) };
    let _ = write!(
        out,
        "title fault not guarded: rip={rip} code={:#x} {kind} at {addr}{}; rax={:#x} rbx={:#x} rcx={:#x} rdx={:#x} \
         rsi={:#x} rdi={:#x} rbp={:#x} rsp={:#x} r8={:#x} r9={:#x} r10={:#x} r11={:#x} r12={:#x} r13={:#x} r14={:#x} \
         r15={:#x}; buffer: {}; null_call: {}; bad_vtable: {}; dtor: {}\r\n",
        f.code as u32,
        if declined { " (recovery declined)" } else { "" },
        c.Rax, c.Rbx, c.Rcx, c.Rdx, c.Rsi, c.Rdi, c.Rbp, c.Rsp,
        c.R8, c.R9, c.R10, c.R11, c.R12, c.R13, c.R14, c.R15,
        reason(b),
        reason(n),
        reason(v),
        reason(d),
    );
    true
}

/// The title's image end (base + SizeOfImage), read at install; 0 = unknown.
static END: AtomicU64 = AtomicU64::new(0);

/// Bytes kept of the one diagnostic line; text past it is dropped.
const RECORD_LEN: usize = 1024;

/// [`Record`] states. Only the handler that wins `FREE -> FILLING` writes the
/// bytes; only the worker that wins `READY -> TAKEN` reads them.
const FREE: u8 = 0;
const FILLING: u8 = 1;
const READY: u8 = 2;
const TAKEN: u8 = 3;

/// The one diagnostic line of this process, in storage fixed at load: the
/// handler fills it (no allocation, no lock, no I/O) and the worker writes it
/// out. Claimed once, whatever becomes of the write.
struct Record {
    state: AtomicU8,
    len: AtomicUsize,
    buf: UnsafeCell<[u8; RECORD_LEN]>,
}

// SAFETY: `buf` is written only by the one thread that moved `state` from FREE
// to FILLING, and read only after READY was published (Release/Acquire) and
// the reader moved it to TAKEN; nobody writes it after that.
unsafe impl Sync for Record {}

impl Record {
    const fn new() -> Self {
        Record { state: AtomicU8::new(FREE), len: AtomicUsize::new(0), buf: UnsafeCell::new([0; RECORD_LEN]) }
    }

    /// Whether a line was already taken this process.
    fn claimed(&self) -> bool {
        self.state.load(Ordering::Acquire) != FREE
    }

    /// Handler side: copies `line` in and publishes it, when this is the
    /// first claim. False, with nothing changed, once claimed.
    fn put(&self, line: &[u8]) -> bool {
        if self.state.compare_exchange(FREE, FILLING, Ordering::Acquire, Ordering::Relaxed).is_err() {
            return false;
        }
        let n = line.len().min(RECORD_LEN);
        // SAFETY: FILLING is ours alone (see `Sync`).
        unsafe { (&mut *self.buf.get())[..n].copy_from_slice(&line[..n]) };
        self.len.store(n, Ordering::Relaxed);
        self.state.store(READY, Ordering::Release);
        true
    }

    /// Worker side: the published line, once.
    fn take(&self) -> Option<&[u8]> {
        self.state.compare_exchange(READY, TAKEN, Ordering::Acquire, Ordering::Relaxed).ok()?;
        let n = self.len.load(Ordering::Relaxed);
        // SAFETY: published before READY, and never written after TAKEN.
        Some(unsafe { &(&*self.buf.get())[..n] })
    }
}

static RECORD: Record = Record::new();

/// Handler side: [`diagnose`]'s line, formatted on the stack and copied into
/// `record`, at most once per record. No I/O, no lock, no allocation: the
/// worker writes it out. Nothing is formatted once the record is claimed.
/// True when this call claimed it.
fn record(
    record: &Record, base: u64, end: u64, f: &Fault, read: impl Fn(u64) -> Option<u64>, declined: bool,
) -> bool {
    if record.claimed() {
        return false;
    }
    let mut line = Line::new();
    diagnose(base, end, f, read, declined, &mut line) && record.put(&line.buf[..line.len])
}

/// Wakes the worker when a line is ready (auto-reset event; 0 = none).
static WAKE: AtomicUsize = AtomicUsize::new(0);
/// Set by the worker once the line was handled, written or not (0 = none).
static HANDLED: AtomicUsize = AtomicUsize::new(0);
/// The most the handler waits for the worker before the fault goes on: an
/// unguarded fault likely ends the process, and the line should be out first,
/// but a stalled volume never holds the dispatch longer than this.
const HANDLER_WAIT_MS: u32 = 250;

fn log_unguarded(base: u64, f: &Fault, declined: bool) {
    use windows_sys::Win32::System::Threading::{SetEvent, WaitForSingleObject};
    if !record(&RECORD, base, END.load(Ordering::Relaxed), f, read_u64, declined) {
        return;
    }
    let (wake, handled) = (WAKE.load(Ordering::Relaxed), HANDLED.load(Ordering::Relaxed));
    if wake != 0 && handled != 0 {
        // SAFETY: events we created and never close.
        unsafe {
            SetEvent(wake as _);
            WaitForSingleObject(handled as _, HANDLER_WAIT_MS);
        }
    }
}

/// What became of the taken line.
#[derive(Debug, PartialEq)]
enum Outcome {
    /// Every byte was written.
    Written(usize),
    /// The write returned fewer bytes than the line.
    Short { wrote: usize, len: usize },
    /// The write failed.
    Failed(String),
    /// There was nowhere to write it (no path, or the file wouldn't open).
    NoWriter(String),
}

/// Worker side: takes the ready line from `record`, if any, and writes it
/// with one call of the writer `open` gives (`Err` = no writer). `None` when
/// no line is ready. A failed or short write is never reported as written,
/// and the record stays claimed either way.
fn flush<W: std::io::Write>(record: &Record, open: impl FnOnce() -> Result<W, String>) -> Option<Outcome> {
    let line = record.take()?;
    let mut w = match open() {
        Ok(w) => w,
        Err(e) => return Some(Outcome::NoWriter(e)),
    };
    Some(match w.write(line) {
        Ok(n) if n == line.len() => Outcome::Written(n),
        Ok(n) => Outcome::Short { wrote: n, len: line.len() },
        Err(e) => Outcome::Failed(e.to_string()),
    })
}

/// Opens `path` for append, created if missing.
fn open_append(path: Option<&std::path::Path>) -> Result<std::fs::File, String> {
    let path = path.ok_or("no path for it")?;
    std::fs::OpenOptions::new().append(true).create(true).open(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// `sixm-title-fault.log` beside the host log: the folder of
/// `SIXM_HOST_LOG` when set, else this DLL's folder, as host.rs does.
fn diag_path() -> Option<std::path::PathBuf> {
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW,
        GetModuleHandleExW,
    };
    if let Some(log) = std::env::var_os("SIXM_HOST_LOG") {
        return Some(std::path::Path::new(&log).parent()?.join("sixm-title-fault.log"));
    }
    let mut module = std::ptr::null_mut();
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    // SAFETY: an address in this module; the handle isn't kept.
    if unsafe { GetModuleHandleExW(flags, diag_path as fn() -> Option<std::path::PathBuf> as *const u16, &mut module) } == 0 {
        return None;
    }
    let mut name = [0u16; 1024];
    // SAFETY: our own module and a buffer of the length given.
    let len = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) } as usize;
    let here = std::path::PathBuf::from(String::from_utf16_lossy(&name[..len]));
    Some(here.parent()?.join("sixm-title-fault.log"))
}

/// The end of the image mapped at `base`, from its PE header; 0 when unread.
fn image_end(base: u64) -> u64 {
    let Some(pe) = read_u64(base + 0x3C).map(|v| v & 0xFFFF_FFFF) else { return 0 };
    read_u64(base + pe + 0x50).map_or(0, |v| base + (v & 0xFFFF_FFFF))
}

/// Reads 8 bytes at `at` without faulting: `None` when they can't be read.
fn read_u64(at: u64) -> Option<u64> {
    use windows_sys::Win32::System::{Diagnostics::Debug::ReadProcessMemory, Threading::GetCurrentProcess};
    if at == 0 {
        return None;
    }
    let mut v = 0u64;
    let mut n = 0usize;
    // SAFETY: the system copies into `v` or fails; it never faults here.
    let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), at as _, (&mut v as *mut u64).cast(), 8, &mut n) };
    (ok != 0 && n == 8).then_some(v)
}

/// Writes `bytes` at `at` without faulting: false when they can't be written.
fn write_bytes(at: u64, bytes: &[u8]) -> bool {
    use windows_sys::Win32::System::{Diagnostics::Debug::WriteProcessMemory, Threading::GetCurrentProcess};
    if at == 0 {
        return false;
    }
    let mut n = 0usize;
    // SAFETY: the system copies from `bytes` or fails; it never faults here.
    let ok = unsafe { WriteProcessMemory(GetCurrentProcess(), at as _, bytes.as_ptr().cast(), bytes.len(), &mut n) };
    ok != 0 && n == bytes.len()
}

/// The skipped block's own two stores, `buf->list = 0` and `buf->b37 = 0`,
/// made by the reset's thread as the title makes them (no lock there either).
/// Declines, with nothing written, unless just before the write the buffer
/// still holds the list `seen` that faulted *and* that list's first word
/// still reads as the match saw it (`first`: `None` = still unreadable, the
/// first form; `Some(rax)` = the same bad vtable, the other two). A list that
/// was repaired or replaced meanwhile is left alone. The list goes first: if
/// it can't be written nothing changed. Nothing is ever written back.
fn recover(
    buf: u64, seen: u64, first: Option<u64>, read: impl Fn(u64) -> Option<u64>, write: impl Fn(u64, &[u8]) -> bool,
) -> bool {
    if seen == 0 || read(buf + LIST) != Some(seen) || read(seen) != first {
        return false;
    }
    if !write(buf + LIST, &0u64.to_le_bytes()) {
        return false;
    }
    let _ = write(buf + ACTIVE, &[0]);
    true
}

/// Registers the handler for the title mapped at `base`, once; nothing with
/// `SIXM_TARGET_SCAN_GUARD=0`.
pub fn install(base: usize) {
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn on_fault(info: *mut EXCEPTION_POINTERS) -> i32 {
        let base = BASE.load(Ordering::Relaxed) as u64;
        // SAFETY: the system passes the exception being dispatched and the
        // faulting thread's context; this is that thread.
        unsafe {
            let record = &*(*info).ExceptionRecord;
            let context = &mut *(*info).ContextRecord;
            let n = (record.NumberParameters as usize).min(record.ExceptionInformation.len());
            let fault = Fault { code: record.ExceptionCode, params: &record.ExceptionInformation[..n], context };
            // Only reached past the RIP and bytes checks: the code is the
            // title's own and buf+0x18 was read by the instruction before.
            let read = read_u64;
            // The null call: rsp is a live stack slot and the other reads are
            // the title's own code and the buffer rsi pointed at.
            // The list's first word as each form saw it: unreadable for the
            // first, rax (the bad vtable) for the other two.
            let rax = fault.context.Rax;
            let (buf, popped, first) = match target_scan_buffer(base, &fault, read) {
                Some(buf) => (buf, false, None),
                None => match target_scan_null_call(base, &fault, read) {
                    Some(buf) => (buf, true, Some(rax)),
                    None => match target_scan_bad_vtable(base, &fault, read) {
                        Some(buf) => (buf, false, Some(rax)),
                        None => match target_scan_bad_dtor(base, &fault, read) {
                            Some((buf, popped)) => (buf, popped, Some(rax)),
                            None => {
                                log_unguarded(base, &fault, false);
                                return EXCEPTION_CONTINUE_SEARCH;
                            }
                        },
                    },
                },
            };
            // The list the faulting instruction used is rcx (the null call
            // checked [rsi+18h] == rcx too).
            if !recover(buf, fault.context.Rcx, first, read_u64, write_bytes) {
                log_unguarded(base, &fault, true);
                return EXCEPTION_CONTINUE_SEARCH;
            }
            if popped {
                context.Rsp += 8;
            }
            context.Rip = base + RESUME_RVA;
            CAUGHT.fetch_add(1, Ordering::Relaxed);
            EXCEPTION_CONTINUE_EXECUTION
        }
    }
    if std::env::var("SIXM_TARGET_SCAN_GUARD").as_deref() == Ok("0") {
        tracing::info!("host: target-scan guard off (SIXM_TARGET_SCAN_GUARD=0)");
        return;
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
        BASE.store(base, Ordering::Relaxed);
        END.store(image_end(base as u64), Ordering::Relaxed);
        // SAFETY: unnamed auto-reset events, never closed.
        let (wake, handled) = unsafe {
            (
                CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) as usize,
                CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) as usize,
            )
        };
        WAKE.store(wake, Ordering::Relaxed);
        HANDLED.store(handled, Ordering::Relaxed);
        // SAFETY: the handler acts only on the one fault it matches exactly.
        unsafe { AddVectoredExceptionHandler(0, Some(on_fault)) };
        // The handler runs on the title's threads mid-fault: it only fills
        // RECORD, and this thread opens and writes the file and logs.
        std::thread::spawn(move || {
            let path = diag_path();
            let mut said = 0;
            let mut last = std::time::Instant::now();
            loop {
                if wake != 0 {
                    // SAFETY: our event, never closed.
                    unsafe { WaitForSingleObject(wake as _, 60_000) };
                } else {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
                if let Some(outcome) = flush(&RECORD, || open_append(path.as_deref())) {
                    if handled != 0 {
                        // SAFETY: our event, never closed.
                        unsafe { SetEvent(handled as _) };
                    }
                    match outcome {
                        Outcome::Written(n) => {
                            let shown = path.as_deref().map(|p| p.display().to_string()).unwrap_or_default();
                            tracing::warn!("title fault not guarded: diagnostic written to {shown} ({n} bytes)")
                        }
                        Outcome::Short { wrote, len } => {
                            tracing::warn!("title fault not guarded: diagnostic write short ({wrote} of {len} bytes)")
                        }
                        Outcome::Failed(e) => tracing::warn!("title fault not guarded: diagnostic write failed: {e}"),
                        Outcome::NoWriter(e) => {
                            tracing::warn!("title fault not guarded: diagnostic file can't be opened ({e}); not recorded")
                        }
                    }
                }
                if last.elapsed() >= std::time::Duration::from_secs(60) {
                    last = std::time::Instant::now();
                    let n = caught();
                    if n != said {
                        said = n;
                        tracing::warn!("title fault guarded: target-scan list at title+{FAULT_RVA:#x} ({n} so far)");
                    }
                }
            }
        });
        tracing::info!("host: target-scan guard on at title+{FAULT_RVA:#x}");
        if wake == 0 || handled == 0 {
            tracing::warn!("host: target-scan diagnostic events can't be made; an unguarded fault's line is written within 1 s");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u64 = 0x1_4000_0000;
    const BUF: u64 = 0x2_5F0B_1F70;
    const LIST_AT: u64 = 0x2_D09C_0000;

    fn context(rip: u64, rcx: u64, rsi: u64) -> CONTEXT {
        // SAFETY: CONTEXT is plain data; all zero is a valid value.
        let mut c: CONTEXT = unsafe { std::mem::zeroed() };
        c.Rip = rip;
        c.Rcx = rcx;
        c.Rsi = rsi;
        c
    }

    const RSP: u64 = 0xB6_38CF_DFE8;
    const VTABLE: u64 = 0x1_17C3_A7A0;

    /// The title's memory as the crash had it.
    fn memory(list: u64) -> impl Fn(u64) -> Option<u64> {
        move |a| match a {
            a if a == RSP => Some(BASE + CALL_RETURN_RVA),
            a if a == list => Some(VTABLE),
            a if a == VTABLE + SLOT => Some(0),
            a if a == BASE + FAULT_RVA => Some(0x46C6_3050_FF01_8B48),
            a if a == BASE + RESUME_RVA => Some(0x0101_0101_0101_B848),
            a if a == BUF + LIST => Some(list),
            _ => None,
        }
    }

    #[test]
    fn the_exact_crash_is_matched() {
        let c = context(BASE + FAULT_RVA, LIST_AT, BUF);
        let f = Fault { code: ACCESS_VIOLATION, params: &[0, LIST_AT as usize], context: &c };
        assert_eq!(target_scan_buffer(BASE, &f, memory(LIST_AT)), Some(BUF));
    }

    #[test]
    fn another_rip_a_write_or_another_list_goes_on() {
        let ok = context(BASE + FAULT_RVA, LIST_AT, BUF);
        let read = [0, LIST_AT as usize];
        // Another instruction.
        let c = context(BASE + FAULT_RVA + 3, LIST_AT, BUF);
        assert_eq!(target_scan_buffer(BASE, &Fault { code: ACCESS_VIOLATION, params: &read, context: &c }, memory(LIST_AT)), None);
        // A write fault.
        let f = Fault { code: ACCESS_VIOLATION, params: &[1, LIST_AT as usize], context: &ok };
        assert_eq!(target_scan_buffer(BASE, &f, memory(LIST_AT)), None);
        // rcx no longer the buffer's list.
        let f = Fault { code: ACCESS_VIOLATION, params: &read, context: &ok };
        assert_eq!(target_scan_buffer(BASE, &f, memory(LIST_AT + 0x1000)), None);
        // The fault at another address than rcx.
        let f = Fault { code: ACCESS_VIOLATION, params: &[0, (LIST_AT + 8) as usize], context: &ok };
        assert_eq!(target_scan_buffer(BASE, &f, memory(LIST_AT)), None);
        // Another exception, or no base yet.
        let f = Fault { code: 0xC000_001D_u32 as i32, params: &read, context: &ok };
        assert_eq!(target_scan_buffer(BASE, &f, memory(LIST_AT)), None);
        let f = Fault { code: ACCESS_VIOLATION, params: &read, context: &ok };
        assert_eq!(target_scan_buffer(0, &f, memory(LIST_AT)), None);
        // Another build: the bytes differ.
        let other = |a| if a == BASE + FAULT_RVA { Some(0x9090_9090_9090_9090) } else { memory(LIST_AT)(a) };
        assert_eq!(target_scan_buffer(BASE, &f, other), None);
    }

    fn null_call(rsp: u64, rcx: u64) -> CONTEXT {
        let mut c = context(0, rcx, BUF);
        c.Rsp = rsp;
        c.Rax = VTABLE;
        c
    }

    #[test]
    fn the_null_call_crash_is_matched() {
        // The 12-20 glide: execute at 0x0, return address title+0x9B2AF0.
        let c = null_call(RSP, LIST_AT);
        let f = Fault { code: ACCESS_VIOLATION, params: &[8, 0], context: &c };
        assert_eq!(target_scan_null_call(BASE, &f, memory(LIST_AT)), Some(BUF));
        // Not the read fault's matcher.
        assert_eq!(target_scan_buffer(BASE, &f, memory(LIST_AT)), None);
    }

    #[test]
    fn another_null_call_goes_on() {
        let exec = [8, 0];
        // Another caller: the return address is elsewhere.
        let c = null_call(RSP + 8, LIST_AT);
        assert_eq!(target_scan_null_call(BASE, &Fault { code: ACCESS_VIOLATION, params: &exec, context: &c }, memory(LIST_AT)), None);
        // rcx no longer the buffer's list.
        let c = null_call(RSP, LIST_AT);
        let f = Fault { code: ACCESS_VIOLATION, params: &exec, context: &c };
        assert_eq!(target_scan_null_call(BASE, &f, memory(LIST_AT + 0x1000)), None);
        // Not at address 0, or a write.
        let mut c2 = null_call(RSP, LIST_AT);
        c2.Rip = 0x10;
        let f = Fault { code: ACCESS_VIOLATION, params: &[8, 0x10], context: &c2 };
        assert_eq!(target_scan_null_call(BASE, &f, memory(LIST_AT)), None);
        let f = Fault { code: ACCESS_VIOLATION, params: &[1, 0], context: &c };
        assert_eq!(target_scan_null_call(BASE, &f, memory(LIST_AT)), None);
        // No base, or another build.
        assert_eq!(target_scan_null_call(0, &Fault { code: ACCESS_VIOLATION, params: &exec, context: &c }, memory(LIST_AT)), None);
        let other = |a| if a == BASE + FAULT_RVA { Some(0x9090_9090_9090_9090) } else { memory(LIST_AT)(a) };
        assert_eq!(target_scan_null_call(BASE, &Fault { code: ACCESS_VIOLATION, params: &exec, context: &c }, other), None);
    }

    #[test]
    fn a_null_call_with_unreadable_or_non_null_data_goes_on() {
        let exec = [8, 0];
        let c = null_call(RSP, LIST_AT);
        let f = Fault { code: ACCESS_VIOLATION, params: &exec, context: &c };
        // The stack slot can't be read.
        let no_stack = |a| if a == RSP { None } else { memory(LIST_AT)(a) };
        assert_eq!(target_scan_null_call(BASE, &f, no_stack), None);
        // The dispatch slot can't be read.
        let no_slot = |a| if a == VTABLE + SLOT { None } else { memory(LIST_AT)(a) };
        assert_eq!(target_scan_null_call(BASE, &f, no_slot), None);
        // The slot is readable but not null: this wasn't our null call.
        let real = |a| if a == VTABLE + SLOT { Some(BASE + 0x1234) } else { memory(LIST_AT)(a) };
        assert_eq!(target_scan_null_call(BASE, &f, real), None);
        // rax is not the list's first word.
        let mut other = null_call(RSP, LIST_AT);
        other.Rax = VTABLE + 0x100;
        let f2 = Fault { code: ACCESS_VIOLATION, params: &exec, context: &other };
        assert_eq!(target_scan_null_call(BASE, &f2, memory(LIST_AT)), None);
    }

    #[test]
    fn safe_reads_and_writes_fail_instead_of_faulting() {
        assert_eq!(read_u64(0), None);
        assert_eq!(read_u64(8), None); // the null page
        assert!(!write_bytes(8, &[0]));
        let mut x = 0x1122_3344_5566_7788u64;
        let at = &mut x as *mut u64 as u64;
        assert_eq!(read_u64(at), Some(0x1122_3344_5566_7788));
        assert!(write_bytes(at, &0u64.to_le_bytes()));
        assert_eq!(x, 0);
        // A freed page: reads and writes fail, not fault.
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        let p = unsafe { VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) } as u64;
        assert!(p != 0 && read_u64(p).is_some());
        unsafe { VirtualFree(p as _, 0, MEM_RELEASE) };
        assert_eq!(read_u64(p), None);
        assert!(!write_bytes(p, &[0]));
    }

    #[test]
    fn recovery_declines_when_the_list_changed_or_cant_be_written() {
        use std::cell::RefCell;
        const BUF: u64 = 0x5000;
        const SEEN: u64 = 0xAA00;
        // Reads see the buffer's list `list` and that list's first word `word`;
        // every write is recorded in order.
        let run = |list: u64, word: Option<u64>, first: Option<u64>, list_ok: bool| {
            let writes = RefCell::new(Vec::new());
            let ok = recover(
                BUF,
                SEEN,
                first,
                |a| if a == BUF + LIST { Some(list) } else if a == SEEN { word } else { None },
                |a, b: &[u8]| {
                    if a == BUF + LIST && !list_ok {
                        return false;
                    }
                    writes.borrow_mut().push((a, b.to_vec()));
                    true
                },
            );
            (ok, writes.into_inner())
        };
        let cleared = vec![(BUF + LIST, vec![0; 8]), (BUF + ACTIVE, vec![0])];
        // First form: the list is still unreadable.
        assert_eq!(run(SEEN, None, None, true), (true, cleared.clone()));
        // Other forms: the same bad vtable (0, or a pointer to nothing).
        assert_eq!(run(SEEN, Some(0), Some(0), true), (true, cleared.clone()));
        assert_eq!(run(SEEN, Some(0xDEAD_0000), Some(0xDEAD_0000), true), (true, cleared));
        // The list was repaired after the match: left alone.
        assert_eq!(run(SEEN, Some(0x1_17C3_A7A0), None, true), (false, vec![]));
        assert_eq!(run(SEEN, Some(0x1_17C3_A7A0), Some(0), true), (false, vec![]));
        // Another list was published: nothing is written.
        assert_eq!(run(0xBB00, None, None, true), (false, vec![]));
        // The list can't be written: nothing else is written either.
        assert_eq!(run(SEEN, None, None, false), (false, vec![]));
        // Nothing read: declined.
        assert!(!recover(BUF, SEEN, Some(0), |_| None, |_, _| true));
    }

    /// The list's first word is 0: `call [rax+30h]` reads 0x30.
    fn bad_vtable(rax: u64) -> (CONTEXT, impl Fn(u64) -> Option<u64>) {
        let mut c = context(BASE + CALL_RVA, LIST_AT, BUF);
        c.Rax = rax;
        let mem = move |a| if a == LIST_AT { Some(rax) } else { memory(LIST_AT)(a) };
        (c, mem)
    }

    #[test]
    fn the_null_vtable_crash_is_matched() {
        for rax in [0, 0xDEAD_0000] {
            let (c, mem) = bad_vtable(rax);
            let addr = [0, (rax + SLOT) as usize];
            let f = Fault { code: ACCESS_VIOLATION, params: &addr, context: &c };
            assert_eq!(target_scan_bad_vtable(BASE, &f, &mem), Some(BUF));
            assert_eq!(target_scan_buffer(BASE, &f, &mem), None);
            assert_eq!(target_scan_null_call(BASE, &f, &mem), None);
        }
    }

    /// The destructor call's memory: the list at LIST_AT, its vtable word `rax`, [rax] = `target`.
    fn dtor(rax: u64, target: u64) -> impl Fn(u64) -> Option<u64> {
        move |a| match a {
            a if a == RSP => Some(BASE + DTOR_RETURN_RVA),
            a if a == LIST_AT => Some(rax),
            a if a == rax => Some(target),
            a if a == BASE + DTOR_CALL_RVA => Some(0x0000_1846_C748_10FF),
            a if a == BASE + FAULT_RVA => Some(0x46C6_3050_FF01_8B48),
            a if a == BASE + RESUME_RVA => Some(0x0101_0101_0101_B848),
            a if a == BUF + LIST => Some(LIST_AT),
            _ => None,
        }
    }

    #[test]
    fn a_bad_destructor_call_is_matched() {
        // Live 12-21: rip 0, return address title+0x9B2B07: [rax] (the destructor) was 0.
        let mut c = context(0, LIST_AT, BUF);
        c.Rax = VTABLE;
        c.Rsp = RSP;
        let f = Fault { code: ACCESS_VIOLATION, params: &[8, 0], context: &c };
        assert_eq!(target_scan_bad_dtor(BASE, &f, dtor(VTABLE, 0)), Some((BUF, true)));
        assert_eq!(target_scan_null_call(BASE, &f, dtor(VTABLE, 0)), None);
        // A garbage target: the fetch faults at rip = [rax].
        c.Rip = 0x4141_0000;
        let f = Fault { code: ACCESS_VIOLATION, params: &[8, 0x4141_0000], context: &c };
        assert_eq!(target_scan_bad_dtor(BASE, &f, dtor(VTABLE, 0x4141_0000)), Some((BUF, true)));
        // Reading [rax] at the call faults: unreadable, or not canonical (all ones).
        let mut c = context(BASE + DTOR_CALL_RVA, LIST_AT, BUF);
        c.Rax = 0xDEAD_0000;
        let f = Fault { code: ACCESS_VIOLATION, params: &[0, 0xDEAD_0000], context: &c };
        assert_eq!(target_scan_bad_dtor(BASE, &f, dtor(0xDEAD_0000, 0)), Some((BUF, false)));
        c.Rax = 0xc563_7af7_c485_8cd6;
        let f = Fault { code: ACCESS_VIOLATION, params: &[0, usize::MAX], context: &c };
        assert_eq!(target_scan_bad_dtor(BASE, &f, dtor(c.Rax, 0)), Some((BUF, false)));
    }

    #[test]
    fn another_destructor_fault_goes_on() {
        let mut c = context(0, LIST_AT, BUF);
        c.Rax = VTABLE;
        c.Rsp = RSP;
        let ok = [8, 0];
        let f = Fault { code: ACCESS_VIOLATION, params: &ok, context: &c };
        // Another return address.
        let other_ret = |a| if a == RSP { Some(BASE + 0x1234) } else { dtor(VTABLE, 0)(a) };
        assert_eq!(target_scan_bad_dtor(BASE, &f, other_ret), None);
        // [rax] isn't where it jumped.
        assert_eq!(target_scan_bad_dtor(BASE, &f, dtor(VTABLE, 0x99)), None);
        // rax isn't the list's first word.
        let moved = |a| if a == LIST_AT { Some(0x5555) } else { dtor(VTABLE, 0)(a) };
        assert_eq!(target_scan_bad_dtor(BASE, &f, moved), None);
        // The buffer holds another list.
        let gone = |a| if a == BUF + LIST { Some(0) } else { dtor(VTABLE, 0)(a) };
        assert_eq!(target_scan_bad_dtor(BASE, &f, gone), None);
        // The title's bytes differ.
        let code = |a| if a == BASE + DTOR_CALL_RVA { Some(0x9090) } else { dtor(VTABLE, 0)(a) };
        assert_eq!(target_scan_bad_dtor(BASE, &f, code), None);
        // At the call, a read of another address; all ones for a canonical rax.
        let mut c = context(BASE + DTOR_CALL_RVA, LIST_AT, BUF);
        c.Rax = 0xDEAD_0000;
        let f = Fault { code: ACCESS_VIOLATION, params: &[0, 0xDEAD_0008], context: &c };
        assert_eq!(target_scan_bad_dtor(BASE, &f, dtor(0xDEAD_0000, 0)), None);
        let f = Fault { code: ACCESS_VIOLATION, params: &[0, usize::MAX], context: &c };
        assert_eq!(target_scan_bad_dtor(BASE, &f, dtor(0xDEAD_0000, 0)), None);
        // No title.
        let f = Fault { code: ACCESS_VIOLATION, params: &[0, 0xDEAD_0000], context: &c };
        assert_eq!(target_scan_bad_dtor(0, &f, dtor(0xDEAD_0000, 0)), None);
    }

    #[test]
    fn a_garbage_vtable_word_is_matched_by_its_all_ones_report() {
        // Live 12-21: [rcx] held a non-canonical word; the CPU raised a general-protection fault
        // and Windows reported the read at all ones.
        let rax = 0xc563_7af7_c485_8cd6;
        let (c, mem) = bad_vtable(rax);
        let f = Fault { code: ACCESS_VIOLATION, params: &[0, usize::MAX], context: &c };
        assert_eq!(target_scan_bad_vtable(BASE, &f, &mem), Some(BUF));
        // All ones for a canonical slot is another fault.
        let (c, mem) = bad_vtable(0xDEAD_0000);
        let f = Fault { code: ACCESS_VIOLATION, params: &[0, usize::MAX], context: &c };
        assert_eq!(target_scan_bad_vtable(BASE, &f, &mem), None);
        assert!(canonical(0x7FFF_FFFF_FFFF) && canonical(0xFFFF_8000_0000_0000));
        assert!(!canonical(0x8000_0000_0000) && !canonical(0xc563_7af7_c485_8d06));
    }

    #[test]
    fn another_bad_vtable_goes_on() {
        let (c, mem) = bad_vtable(0);
        let ok = [0, 0x30];
        // Another address read.
        assert_eq!(target_scan_bad_vtable(BASE, &Fault { code: ACCESS_VIOLATION, params: &[0, 0x38], context: &c }, &mem), None);
        // A write, not a read.
        assert_eq!(target_scan_bad_vtable(BASE, &Fault { code: ACCESS_VIOLATION, params: &[1, 0x30], context: &c }, &mem), None);
        // Another rip.
        let mut c2 = c;
        c2.Rip += 1;
        assert_eq!(target_scan_bad_vtable(BASE, &Fault { code: ACCESS_VIOLATION, params: &ok, context: &c2 }, &mem), None);
        // rax isn't the list's first word.
        let other = |a| if a == LIST_AT { Some(0x1234) } else { mem(a) };
        assert_eq!(target_scan_bad_vtable(BASE, &Fault { code: ACCESS_VIOLATION, params: &ok, context: &c }, other), None);
        // The buffer holds another list.
        let moved = |a| if a == BUF + LIST { Some(LIST_AT + 0x1000) } else { mem(a) };
        assert_eq!(target_scan_bad_vtable(BASE, &Fault { code: ACCESS_VIOLATION, params: &ok, context: &c }, moved), None);
        // The title's bytes differ.
        let code = |a| if a == BASE + FAULT_RVA { Some(0x9090_9090_9090_9090) } else { mem(a) };
        assert_eq!(target_scan_bad_vtable(BASE, &Fault { code: ACCESS_VIOLATION, params: &ok, context: &c }, code), None);
        // No title.
        assert_eq!(target_scan_bad_vtable(0, &Fault { code: ACCESS_VIOLATION, params: &ok, context: &c }, &mem), None);
    }

    const END: u64 = BASE + 0x400_0000;

    fn diag(f: &Fault, read: impl Fn(u64) -> Option<u64>, declined: bool) -> Option<String> {
        let mut line = Line::new();
        diagnose(BASE, END, f, read, declined, &mut line).then(|| line.as_str().to_owned())
    }

    #[test]
    fn an_unmatched_fault_in_the_window_is_described() {
        // The 12-21 crash: title+0x9B2AED reading a wild address.
        let mut c = context(BASE + CALL_RVA, LIST_AT, BUF);
        c.Rax = 0x4141_4141_4141;
        c.Rsp = RSP;
        let f = Fault { code: ACCESS_VIOLATION, params: &[0, 0x7FFF_0000_1234], context: &c };
        let line = diag(&f, memory(LIST_AT), false).expect("in the window and unmatched");
        assert!(
            line.starts_with("title fault not guarded: rip=title+0x9b2aed code=0xc0000005 read at 0x7fff00001234; rax=0x414141414141 "),
            "{line}"
        );
        assert!(line.contains(" rcx=0x2d09c0000 ") && line.contains(" rsp=0xb638cfdfe8 ") && line.contains(" r15=0x0;"), "{line}");
        assert!(
            line.ends_with("; buffer: rip not 9B2AEA; null_call: rip not 0; bad_vtable: address not rax+30; dtor: rip not 9B2B05\r\n"),
            "{line}"
        );
        // No memory: neither the words at rcx (the vtable) or rsp, nor bytes.
        assert!(!line.contains("117c3a7a0") && !line.contains("1409b2af0") && !line.contains('['), "{line}");
        // A fault address inside the title is title-relative.
        let line = diag(&Fault { code: ACCESS_VIOLATION, params: &[0, (BASE + 0x10) as usize], context: &c }, memory(LIST_AT), false).unwrap();
        assert!(line.contains(" read at title+0x10;"), "{line}");
    }

    #[test]
    fn a_matched_fault_or_one_outside_the_window_is_not_described() {
        let c = context(BASE + FAULT_RVA, LIST_AT, BUF);
        let f = Fault { code: ACCESS_VIOLATION, params: &[0, LIST_AT as usize], context: &c };
        assert_eq!(diag(&f, memory(LIST_AT), false), None);
        let c = null_call(RSP, LIST_AT);
        assert_eq!(diag(&Fault { code: ACCESS_VIOLATION, params: &[8, 0], context: &c }, memory(LIST_AT), false), None);
        let (c, mem) = bad_vtable(0);
        assert_eq!(diag(&Fault { code: ACCESS_VIOLATION, params: &[0, 0x30], context: &c }, &mem, false), None);
        // Matched, but recovery declined: described.
        let line = diag(&Fault { code: ACCESS_VIOLATION, params: &[0, 0x30], context: &c }, &mem, true).unwrap();
        assert!(line.contains("(recovery declined)") && line.ends_with("bad_vtable: matched; dtor: rip not 9B2B05\r\n"), "{line}");
        // Outside the window: another rip, or a null call from elsewhere.
        let c = context(BASE + RESUME_RVA + 1, LIST_AT, BUF);
        assert_eq!(diag(&Fault { code: ACCESS_VIOLATION, params: &[0, 0], context: &c }, memory(LIST_AT), false), None);
        let c = null_call(RSP + 8, LIST_AT);
        assert_eq!(diag(&Fault { code: ACCESS_VIOLATION, params: &[8, 0], context: &c }, memory(LIST_AT), false), None);
        // An unmatched null call (rcx no longer the list) is in the window.
        let c = null_call(RSP, LIST_AT);
        let line = diag(&Fault { code: ACCESS_VIOLATION, params: &[8, 0], context: &c }, memory(LIST_AT + 0x1000), false).unwrap();
        assert!(
            line.starts_with("title fault not guarded: rip=0x0 code=0xc0000005 execute at 0x0;") && line.contains("null_call: [rcx] unreadable"),
            "{line}"
        );
    }

    /// The crash's context, unmatched and in the window.
    fn unmatched() -> CONTEXT {
        let mut c = context(BASE + CALL_RVA, LIST_AT, BUF);
        c.Rax = 0x4141_4141_4141;
        c
    }

    #[test]
    fn the_handler_side_only_fills_the_record_once() {
        let c = unmatched();
        let f = Fault { code: ACCESS_VIOLATION, params: &[0, 0x7FFF_0000_1234], context: &c };
        let rec = Record::new();
        // A matched fault isn't recorded and doesn't use up the claim.
        let m = context(BASE + FAULT_RVA, LIST_AT, BUF);
        assert!(!record(&rec, BASE, END, &Fault { code: ACCESS_VIOLATION, params: &[0, LIST_AT as usize], context: &m }, memory(LIST_AT), false));
        assert!(!rec.claimed());
        // The unmatched one lands in the record: no file, no writer involved.
        assert!(record(&rec, BASE, END, &f, memory(LIST_AT), false));
        assert!(rec.claimed());
        let want = diag(&f, memory(LIST_AT), false).unwrap();
        // Once claimed, nothing more is formatted or read.
        let read_none = |_| -> Option<u64> { panic!("nothing is read once claimed") };
        assert!(!record(&rec, BASE, END, &f, read_none, false));
        assert_eq!(rec.take().map(|b| String::from_utf8_lossy(b).into_owned()), Some(want));
        // Taken once.
        assert_eq!(rec.take(), None);
    }

    /// A writer that takes `take` bytes per call, or fails.
    struct Fake {
        take: Option<usize>,
        got: Vec<u8>,
    }

    impl std::io::Write for Fake {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            let n = self.take.ok_or_else(|| std::io::Error::other("disk gone"))?.min(b.len());
            self.got.extend_from_slice(&b[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn ready(line: &str) -> Record {
        let rec = Record::new();
        assert!(rec.put(line.as_bytes()));
        rec
    }

    #[test]
    fn only_a_full_write_is_reported_as_written() {
        // Nothing ready: nothing opened.
        let rec = Record::new();
        assert_eq!(flush(&rec, || -> Result<&mut Fake, String> { panic!("not opened without a line") }), None);
        // Full.
        let rec = ready("line\r\n");
        let mut w = Fake { take: Some(usize::MAX), got: vec![] };
        assert_eq!(flush(&rec, || Ok(&mut w)), Some(Outcome::Written(6)));
        assert_eq!(w.got, b"line\r\n");
        // Short.
        let rec = ready("line\r\n");
        let mut w = Fake { take: Some(2), got: vec![] };
        assert_eq!(flush(&rec, || Ok(&mut w)), Some(Outcome::Short { wrote: 2, len: 6 }));
        // Failed.
        let rec = ready("line\r\n");
        let mut w = Fake { take: None, got: vec![] };
        assert_eq!(flush(&rec, || Ok(&mut w)), Some(Outcome::Failed("disk gone".into())));
        // No writer.
        let rec = ready("line\r\n");
        assert_eq!(flush(&rec, || -> Result<&mut Fake, String> { Err("no path for it".into()) }), Some(Outcome::NoWriter("no path for it".into())));
        assert!(matches!(open_append(None), Err(e) if e == "no path for it"));
    }

    #[test]
    fn the_claim_holds_when_the_write_fails() {
        let c = unmatched();
        let f = Fault { code: ACCESS_VIOLATION, params: &[0, 0x7FFF_0000_1234], context: &c };
        let rec = Record::new();
        assert!(record(&rec, BASE, END, &f, memory(LIST_AT), false));
        let mut w = Fake { take: None, got: vec![] };
        assert!(matches!(flush(&rec, || Ok(&mut w)), Some(Outcome::Failed(_))));
        // Still claimed: a later fault records nothing and nothing is written again.
        assert!(rec.claimed());
        assert!(!record(&rec, BASE, END, &f, memory(LIST_AT), false));
        assert_eq!(flush(&rec, || -> Result<&mut Fake, String> { panic!("nothing left to write") }), None);
    }

    #[test]
    fn the_worker_appends_the_line_to_the_file() {
        let path = std::env::temp_dir().join(format!("sixm-title-fault-test-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&path);
        std::fs::write(&path, "earlier\r\n").unwrap();
        let c = unmatched();
        let f = Fault { code: ACCESS_VIOLATION, params: &[0, 0x7FFF_0000_1234], context: &c };
        let rec = Record::new();
        assert!(record(&rec, BASE, END, &f, memory(LIST_AT), false));
        let out = flush(&rec, || open_append(Some(&path)));
        let text = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(matches!(out, Some(Outcome::Written(n)) if n == text.len() - "earlier\r\n".len()), "{out:?}");
        assert_eq!(text.lines().count(), 2, "{text}");
        assert!(text.starts_with("earlier\r\ntitle fault not guarded: rip=title+0x9b2aed ") && text.ends_with("\r\n"), "{text}");
        // A folder that doesn't exist: no writer.
        let rec = ready("line\r\n");
        let gone = std::env::temp_dir().join("sixm-no-such-folder-x9").join("f.log");
        assert!(matches!(flush(&rec, || open_append(Some(&gone))), Some(Outcome::NoWriter(_))));
    }

    #[test]
    fn a_long_line_is_cut_to_the_record() {
        let rec = Record::new();
        assert!(rec.put(&[b'x'; RECORD_LEN + 50]));
        assert_eq!(rec.take().map(<[u8]>::len), Some(RECORD_LEN));
    }
}
