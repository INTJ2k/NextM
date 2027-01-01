//! Whether the host that loaded sixm may be asked to set or clear the
//! player's waypoint.
//!
//! `_SET_NEW_WAYPOINT_AT_COORD` and `SET_WAYPOINT_OFF` fire a script event
//! that runs its callbacks at once when a script run context is current.
//! `sixm_host.dll` puts its own context in place for every native it calls,
//! and that context has no frame stack, so the callback's push fails its
//! check: a breakpoint at title+0x3DE1FF3. The host's guard catches it, but
//! the event is left half dispatched and the game stops 30 s later.
//! Hosts from version 3 call these two natives with no context current,
//! as the pause map does (`OUTSIDE_A_RUN` in `sixm-host`). Versions 1 and 2
//! don't, and a game can keep an old host after sixm.dll alone was
//! replaced: with one of those, the waypoint is refused instead.

use std::sync::atomic::{AtomicU32, Ordering};

/// The first `SIXM_HELPER_VERSION` that calls the waypoint natives with no
/// run context current.
const FIRST_SAFE: u32 = 3;

/// The host's version, read once at start: 0 when it has no version
/// marker (another host, or none on this platform).
static HOST_VERSION: AtomicU32 = AtomicU32::new(0);

/// Reads the version of the host whose code is at `provider` (one of the
/// API's functions).
pub(crate) fn note_host(provider: *const ()) {
    HOST_VERSION.store(host_version(provider).unwrap_or(0), Ordering::Release);
}

fn host_version(provider: *const ()) -> Option<u32> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::LibraryLoader::{
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleHandleExW,
            GetProcAddress,
        };
        let mut module = std::ptr::null_mut();
        // SAFETY: `provider` is a function of the loaded host; FROM_ADDRESS
        // takes it as an address. The export, when there is one, is the
        // host's 24-byte static marker, which stays mapped while the host is.
        unsafe {
            if GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                provider.cast(),
                &mut module,
            ) == 0
            {
                return None;
            }
            let marker = GetProcAddress(module, c"SIXM_HELPER_VERSION".as_ptr().cast())?;
            marker_version(&*(marker as *const [u8; 24]))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = provider;
        None
    }
}

/// `SIXM-HOST-V1:nnnnnnnnnn;` → `nnnnnnnnnn`.
fn marker_version(marker: &[u8; 24]) -> Option<u32> {
    let digits = marker.strip_prefix(b"SIXM-HOST-V1:")?.strip_suffix(b";")?;
    if digits.len() != 10 || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

/// Whether a host of `version` (0: no marker) may call the waypoint
/// natives. A host without a marker is not `sixm_host`: it is let through.
fn safe(version: u32) -> bool {
    version == 0 || version >= FIRST_SAFE
}

/// Calls `call` (one of the waypoint natives) when the host may, else
/// logs why once and gives `None`, as a call the game refused.
pub(crate) fn call(m: &larp_mod_api::Mod, call: impl FnOnce() -> Option<()>) -> Option<()> {
    let version = HOST_VERSION.load(Ordering::Acquire);
    gate(version, call, || {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            m.log(&format!(
                "map: waypoint refused: sixm_host.dll is version {version}, and before {FIRST_SAFE} it ends the game when it sets or clears the waypoint; update sixm_host.dll"
            ))
        });
    })
}

fn gate(version: u32, call: impl FnOnce() -> Option<()>, refused: impl FnOnce()) -> Option<()> {
    if safe(version) {
        call()
    } else {
        refused();
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_hosts_marker() {
        assert_eq!(marker_version(b"SIXM-HOST-V1:0000000001;"), Some(1));
        assert_eq!(marker_version(b"SIXM-HOST-V1:0000000003;"), Some(3));
        assert_eq!(marker_version(b"SIXM-HOST-V1:1000000001;"), Some(1_000_000_001));
        assert_eq!(marker_version(b"SIXM-HOST-V2:0000000003;"), None);
        assert_eq!(marker_version(b"SIXM-HOST-V1:00000000x3;"), None);
        assert_eq!(marker_version(b"SIXM-HOST-V1:0000000003:"), None);
    }

    #[test]
    fn the_hosts_before_3_never_get_the_waypoint_natives() {
        // Versions 1 and 2 put a context with no frame stack in place for
        // these natives: the game asserts and stops (title+0x3DE1FF3).
        for old in [1, 2] {
            let mut called = false;
            let mut refused = false;
            assert_eq!(gate(old, || { called = true; Some(()) }, || refused = true), None);
            assert!(!called && refused, "host {old}");
        }
        for ok in [0, 3, 4, 1_000_000_001] {
            let mut called = false;
            assert_eq!(gate(ok, || { called = true; Some(()) }, || panic!("refused {ok}")), Some(()));
            assert!(called, "host {ok}");
        }
        // The native refused by the game stays refused.
        assert_eq!(gate(3, || None, || panic!()), None);
    }

    #[test]
    fn the_host_source_is_at_least_the_first_safe_version() {
        let lib = include_str!("../../sixm-host/src/lib.rs");
        let at = lib.find("SIXM-HOST-V1:").expect("the host's marker");
        let marker: &[u8; 24] = lib.as_bytes()[at..at + 24].try_into().unwrap();
        let version = marker_version(marker).expect("a well-formed marker");
        assert!(safe(version) && version != 0, "the host built from this tree is version {version}");
    }
}
