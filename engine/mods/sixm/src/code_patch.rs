//! Install title guards while peer threads are stopped. Never overwrite an
//! instruction a suspended thread is about to resume within.
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_INVALID_PARAMETER, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
        WAIT_OBJECT_0,
    },
    System::{
        Diagnostics::{
            Debug::{CONTEXT, FlushInstructionCache, GetThreadContext},
            ToolHelp::{
                CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First,
                Thread32Next,
            },
        },
        Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect},
        Threading::{
            GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, OpenThread,
            ResumeThread, SuspendThread, THREAD_GET_CONTEXT, THREAD_SUSPEND_RESUME,
            THREAD_SYNCHRONIZE, WaitForSingleObject,
        },
    },
};

struct Thread {
    handle: HANDLE,
    held: bool,
}
struct Threads(Vec<Thread>);
// windows-sys represents CONTEXT with C alignment (8), whereas the Windows
// x64 GetThreadContext contract requires a 16-byte-aligned buffer. Rust's
// incidental stack placement must not determine whether installation works.
#[repr(C, align(16))]
struct AlignedContext(CONTEXT);
impl Drop for Threads {
    fn drop(&mut self) {
        for t in self.0.iter().rev() {
            unsafe {
                if t.held {
                    ResumeThread(t.handle);
                }
                CloseHandle(t.handle);
            }
        }
    }
}

/// Whether a peer that refuses is over, so runs no more code. One that is just
/// ending refuses already, and is over well under 1 ms later: it gets that
/// long, and more. The kernel is ending it, so it waits for no stopped peer.
unsafe fn over(t: &Thread) -> bool {
    unsafe { WaitForSingleObject(t.handle, 50) == WAIT_OBJECT_0 }
}

/// Stops one peer. One that is over needs no stopping.
unsafe fn stop(t: &mut Thread) -> Result<(), Fault> {
    unsafe {
        t.held = SuspendThread(t.handle) != u32::MAX;
        if !t.held && !over(t) {
            return Err(Fault { reason: "peer thread could not be stopped", written: false });
        }
    }
    Ok(())
}

/// The caller provides mapped executable bytes and the exact expected image.
/// All allocation, thread discovery and logging happen before/after suspension.
/// Why [`replace`] failed, and whether the new bytes were written all the same (then the code
/// now jumps where they say, whatever the error).
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Fault {
    pub reason: &'static str,
    pub written: bool,
}

pub(super) unsafe fn replace(
    at: *mut u8,
    expected: &[u8],
    bytes: &[u8],
) -> Result<(), Fault> {
    unsafe {
        let mut threads = Threads(Vec::new());
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap == INVALID_HANDLE_VALUE {
            return Err(Fault { reason: "thread snapshot failed", written: false });
        }
        let mut entry: THREADENTRY32 = std::mem::zeroed();
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        let mut more = Thread32First(snap, &mut entry);
        if more == 0 {
            CloseHandle(snap);
            return Err(Fault { reason: "thread enumeration failed", written: false });
        }
        let process = GetCurrentProcessId();
        let current = GetCurrentThreadId();
        while more != 0 {
            if entry.th32OwnerProcessID == process && entry.th32ThreadID != current {
                let handle = OpenThread(
                    THREAD_GET_CONTEXT | THREAD_SUSPEND_RESUME | THREAD_SYNCHRONIZE,
                    0,
                    entry.th32ThreadID,
                );
                if handle.is_null() {
                    // Snapshot entries can exit before OpenThread. An absent
                    // thread cannot execute the patched bytes; other failures
                    // (including denied access to a live peer) remain fatal.
                    if GetLastError() != ERROR_INVALID_PARAMETER {
                        CloseHandle(snap);
                        return Err(Fault { reason: "peer thread could not be opened", written: false });
                    }
                } else {
                    threads.0.push(Thread {
                        handle,
                        held: false,
                    });
                }
            }
            more = Thread32Next(snap, &mut entry);
        }
        CloseHandle(snap);
        // No allocations or locks until every peer is resumed by Drop.
        for t in &mut threads.0 {
            stop(t)?;
        }
        let mut context: AlignedContext = std::mem::zeroed();
        context.0.ContextFlags = 0x100001; // AMD64 CONTEXT_CONTROL
        for t in &threads.0 {
            if !t.held {
                continue;
            }
            if GetThreadContext(t.handle, &mut context.0) == 0 {
                if over(t) {
                    continue;
                }
                return Err(Fault { reason: "peer context could not be read", written: false });
            }
            if (at as usize..at as usize + bytes.len()).contains(&(context.0.Rip as usize)) {
                return Err(Fault { reason: "peer is inside the patch site; restart to retry", written: false });
            }
        }
        // Copied with a read that may fail: the image may have gone since the
        // caller looked. A buffer of its own: nothing allocates here.
        let mut there = [0; 64];
        for (i, part) in expected.chunks(there.len()).enumerate() {
            let there = &mut there[..part.len()];
            if !crate::pool::copy(at as usize + i * 64, there) {
                return Err(Fault { reason: "code can't be read any more", written: false });
            }
            if there != part {
                return Err(Fault { reason: "code changed during installation", written: false });
            }
        }
        let mut old = 0;
        if VirtualProtect(at.cast(), bytes.len(), PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            return Err(Fault { reason: "code protection could not be changed", written: false });
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), at, bytes.len());
        let mut unused = 0;
        let protected = VirtualProtect(at.cast(), bytes.len(), old, &mut unused);
        let flushed = FlushInstructionCache(GetCurrentProcess(), at.cast(), bytes.len());
        if protected == 0 || flushed == 0 {
            return Err(Fault { reason: "guard installed but code protection/cache restoration failed", written: true });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, VirtualAlloc, VirtualFree,
    };
    use windows_sys::Win32::System::Threading::CreateThread;

    /// A thread in the middle of ending can't be stopped any more and isn't
    /// over yet. That is no reason to give a patch up.
    #[test]
    fn a_thread_that_is_just_ending_is_not_in_the_way() {
        unsafe extern "system" fn nothing(_: *mut std::ffi::c_void) -> u32 {
            0
        }
        let mut refused = 0;
        for n in 0..4000u64 {
            unsafe {
                let handle = CreateThread(std::ptr::null(), 0, Some(nothing), std::ptr::null(), 0, std::ptr::null_mut());
                assert!(!handle.is_null());
                // Met before it runs, once it is over, and at every moment between.
                let at = std::time::Instant::now();
                while at.elapsed() < std::time::Duration::from_micros(n % 200) {
                    std::hint::spin_loop();
                }
                let mut one = Threads(vec![Thread { handle, held: false }]);
                refused += u32::from(stop(&mut one.0[0]).is_err());
            }
        }
        // A busy machine may keep one from ending for longer than the wait.
        assert!(refused < 20, "{refused} of 4000 threads");
    }

    #[test]
    fn executable_patch_rechecks_bytes_and_resumes_peers() {
        assert!(align_of::<AlignedContext>() >= 16);
        unsafe {
            let p = VirtualAlloc(
                std::ptr::null(),
                4096,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            )
            .cast::<u8>();
            assert!(!p.is_null());
            let first = [0xB8, 1, 0, 0, 0, 0xC3];
            let second = [0xB8, 2, 0, 0, 0, 0xC3];
            std::ptr::copy_nonoverlapping(first.as_ptr(), p, first.len());
            assert_ne!(
                FlushInstructionCache(GetCurrentProcess(), p.cast(), first.len()),
                0
            );
            let f: extern "win64" fn() -> u32 = std::mem::transmute(p);
            assert_eq!(f(), 1);
            replace(p, &first, &second).unwrap();
            assert_eq!(f(), 2);
            assert_eq!(
                replace(p, &first, &second),
                Err(Fault { reason: "code changed during installation", written: false })
            );
            assert_eq!(f(), 2);
            // Longer than the buffer it is read into, and wrong at the end only.
            let long = std::slice::from_raw_parts(p, 100).to_vec();
            let mut wrong = long.clone();
            wrong[99] ^= 1;
            assert_eq!(replace(p, &wrong, &first).map_err(|f| f.reason), Err("code changed during installation"));
            replace(p, &long, &first).unwrap();
            assert_eq!(f(), 1);
            // The image went between the caller's look and the patch.
            let mut old = 0;
            assert_ne!(VirtualProtect(p.cast(), 4096, PAGE_NOACCESS, &mut old), 0);
            assert_eq!(replace(p, &first, &second), Err(Fault { reason: "code can't be read any more", written: false }));
            assert_ne!(VirtualFree(p.cast(), 0, MEM_RELEASE), 0);
        }
    }
}
