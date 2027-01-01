//! The Microsoft Edge WebView2 Runtime that the Windows browser helper
//! (`sixm-nui-host`) draws pages with. Checked once a game session, before the
//! first page: when it is missing or too old, Microsoft's Evergreen
//! bootstrapper is fetched, its Microsoft signature checked and run silently
//! for the player (per user, no admin), on a thread of its own. The player is
//! told once on screen what happens. Off with `no-webview2-install.txt` in the
//! mod's data folder or `SIXM_NO_WEBVIEW2_INSTALL=1`.
//!
//! The version compare and the decision are pure and tested everywhere; the
//! Windows parts (registry, download, signature, install) stay thin.

/// The oldest runtime the helper works with: `ICoreWebView2_22`
/// (request filters for every source, which keep a page's out-of-process
/// subframes inside its sandbox) came with WebView2 1.0.2210.55.
pub const MINIMUM: [u32; 4] = [120, 0, 2210, 55];
/// Microsoft's page for installing it by hand.
pub const MANUAL_PAGE: &str = "https://developer.microsoft.com/microsoft-edge/webview2/";
/// Microsoft's documented link to the Evergreen bootstrapper.
#[cfg_attr(not(windows), allow(dead_code))]
pub const BOOTSTRAPPER: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

/// `"120.0.2210.55"` → `[120, 0, 2210, 55]`. Missing parts count as 0;
/// anything that isn't a version (or `0.0.0.0`, what an uninstall leaves) is none.
pub fn parse(text: &str) -> Option<[u32; 4]> {
    let text = text.trim();
    // The loader may add a channel: "120.0.2210.55 beta".
    let text = text.split_whitespace().next()?;
    let mut out = [0u32; 4];
    let mut parts = text.split('.');
    for slot in &mut out {
        match parts.next() {
            Some(p) => *slot = p.parse().ok()?,
            None => break,
        }
    }
    if parts.next().is_some() || out == [0; 4] {
        return None;
    }
    Some(out)
}

/// Whether a found version is new enough for the helper.
pub fn usable(found: Option<[u32; 4]>) -> bool {
    found.is_some_and(|v| v >= MINIMUM)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// New enough: nothing to do.
    Fine,
    /// Missing or old, and allowed: install it.
    Install,
    /// Missing or old, but the player turned automatic installs off.
    Tell,
    /// Missing or old, and already tried this session.
    Leave,
}

/// What to do about the runtime found.
pub fn plan(found: Option<[u32; 4]>, opted_out: bool, tried: bool) -> Plan {
    if usable(found) {
        Plan::Fine
    } else if tried {
        Plan::Leave
    } else if opted_out {
        Plan::Tell
    } else {
        Plan::Install
    }
}

/// Shown for a version, for the log.
pub fn shown(found: Option<[u32; 4]>) -> String {
    match found {
        Some([a, b, c, d]) => format!("{a}.{b}.{c}.{d}"),
        None => "none".into(),
    }
}

/// Whether the player turned automatic installs off.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn opted_out(data_dir: &std::path::Path, env: Option<&str>) -> bool {
    matches!(env.map(str::trim), Some("1" | "true" | "yes" | "on")) || data_dir.join("no-webview2-install.txt").exists()
}

#[cfg(windows)]
pub use platform::{busy, check, pop_notice};

#[cfg(windows)]
mod platform {
    use super::{BOOTSTRAPPER, MANUAL_PAGE, Plan, parse, plan, shown, usable};
    use std::{
        collections::VecDeque,
        path::Path,
        sync::{
            Mutex,
            atomic::{AtomicBool, Ordering},
        },
        time::{Duration, Instant},
    };

    static TRIED: AtomicBool = AtomicBool::new(false);
    static BUSY: AtomicBool = AtomicBool::new(false);
    /// (log line, shown on screen too)
    static NOTICES: Mutex<VecDeque<(String, bool)>> = Mutex::new(VecDeque::new());
    /// The installer is given this long before it is left alone.
    const INSTALL_TIMEOUT: Duration = Duration::from_secs(10 * 60);
    /// A bootstrapper is about 2 MB.
    const MAX_DOWNLOAD: u64 = 16 * 1024 * 1024;

    fn say(line: String, screen: bool) {
        NOTICES.lock().unwrap_or_else(|e| e.into_inner()).push_back((line, screen));
    }

    /// The next line to log, and whether to show it on screen.
    pub fn pop_notice() -> Option<(String, bool)> {
        NOTICES.lock().unwrap_or_else(|e| e.into_inner()).pop_front()
    }

    /// Whether an install runs now (the helper isn't started meanwhile).
    pub fn busy() -> bool {
        BUSY.load(Ordering::Acquire)
    }

    /// Checks the runtime and, when needed and allowed, installs it on a
    /// thread of its own. Returns whether the runtime is usable now.
    pub fn check(data_dir: &Path) -> bool {
        let found = installed();
        let env = std::env::var("SIXM_NO_WEBVIEW2_INSTALL").ok();
        let opted_out = super::opted_out(data_dir, env.as_deref());
        match plan(found, opted_out, TRIED.load(Ordering::Acquire)) {
            Plan::Fine => {
                say(format!("webview2: runtime {} found", shown(found)), false);
                true
            }
            Plan::Leave => false,
            Plan::Tell => {
                TRIED.store(true, Ordering::Release);
                say(format!("webview2: runtime {} found, automatic install is off", shown(found)), false);
                say(format!("Menus need Microsoft WebView2. Get it from {MANUAL_PAGE}"), true);
                false
            }
            Plan::Install => {
                TRIED.store(true, Ordering::Release);
                BUSY.store(true, Ordering::Release);
                say(format!("webview2: runtime {} found, installing it", shown(found)), false);
                say("Menus need Microsoft WebView2: installing it now...".into(), true);
                let spawned = std::thread::Builder::new().name("sixm-webview2".into()).spawn(|| {
                    let result = install();
                    let after = installed();
                    match result {
                        Ok(()) if usable(after) => {
                            say(format!("webview2: runtime {} installed", shown(after)), false);
                            say("Microsoft WebView2 is installed: menus are ready.".into(), true);
                        }
                        Ok(()) => {
                            say(format!("webview2: installer ended but runtime is {}", shown(after)), false);
                            say(format!("Couldn't install Microsoft WebView2: get it from {MANUAL_PAGE}"), true);
                        }
                        Err(e) => {
                            say(format!("webview2: install failed: {e}"), false);
                            say(format!("Couldn't install Microsoft WebView2: get it from {MANUAL_PAGE}"), true);
                        }
                    }
                    BUSY.store(false, Ordering::Release);
                });
                if let Err(e) = spawned {
                    BUSY.store(false, Ordering::Release);
                    say(format!("webview2: could not start the install: {e}"), false);
                }
                false
            }
        }
    }

    /// The installed runtime's version, where Microsoft documents it: the
    /// EdgeUpdate client's `pv`, machine-wide or for this user.
    fn installed() -> Option<[u32; 4]> {
        use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY};
        const KEY: &str = r"Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
        [
            (HKEY_LOCAL_MACHINE, RRF_SUBKEY_WOW6432KEY),
            (HKEY_LOCAL_MACHINE, 0),
            (HKEY_CURRENT_USER, 0),
        ]
        .into_iter()
        .filter_map(|(root, view)| read_string(root, KEY, "pv", RRF_RT_REG_SZ | view).as_deref().and_then(parse))
        .max()
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn read_string(root: windows_sys::Win32::System::Registry::HKEY, key: &str, value: &str, flags: u32) -> Option<String> {
        use windows_sys::Win32::System::Registry::RegGetValueW;
        let (key, value) = (wide(key), wide(value));
        let mut buf = [0u16; 128];
        let mut bytes = std::mem::size_of_val(&buf) as u32;
        // SAFETY: valid NUL-terminated strings and a buffer of the size given.
        let status = unsafe {
            RegGetValueW(root, key.as_ptr(), value.as_ptr(), flags, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut bytes)
        };
        if status != 0 {
            return None;
        }
        let len = (bytes as usize / 2).min(buf.len());
        let text = String::from_utf16_lossy(&buf[..len]);
        Some(text.trim_end_matches('\0').to_owned())
    }

    /// Downloads the bootstrapper, checks Microsoft signed it, runs it silently.
    fn install() -> Result<(), String> {
        let folder = tempfile::Builder::new()
            .prefix("sixm-webview2-")
            .tempdir()
            .map_err(|e| format!("temp folder: {e}"))?;
        let path = folder.path().join("MicrosoftEdgeWebview2Setup.exe");
        download(&path)?;
        verify_microsoft(&path)?;
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut child = std::process::Command::new(&path)
            .args(["/silent", "/install"])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("start: {e}"))?;
        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(status)) => return Err(format!("installer exit {:#x}", status.code().unwrap_or(-1) as u32)),
                Ok(None) if started.elapsed() > INSTALL_TIMEOUT => {
                    // Left running: it may still finish; the folder stays for it.
                    std::mem::forget(folder);
                    return Err("installer still running after 10 minutes".into());
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(500)),
                Err(e) => return Err(format!("wait: {e}")),
            }
        }
    }

    fn download(path: &Path) -> Result<(), String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(120)))
            .https_only(true)
            .max_redirects(5)
            .build()
            .into();
        let mut r = agent.get(BOOTSTRAPPER).call().map_err(|e| format!("download: {e}"))?;
        let bytes = r
            .body_mut()
            .with_config()
            .limit(MAX_DOWNLOAD)
            .read_to_vec()
            .map_err(|e| format!("download: {e}"))?;
        // A Windows program starts with "MZ".
        if !bytes.starts_with(b"MZ") {
            return Err("download is not a program".into());
        }
        std::fs::write(path, bytes).map_err(|e| format!("save: {e}"))
    }

    /// Authenticode: a valid signature (WinVerifyTrust) whose signer is
    /// Microsoft Corporation.
    fn verify_microsoft(path: &Path) -> Result<(), String> {
        use windows_sys::Win32::Security::Cryptography::{CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW};
        use windows_sys::Win32::Security::WinTrust::{
            WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_FILE_INFO, WTD_CHOICE_FILE, WTD_REVOCATION_CHECK_CHAIN,
            WTD_REVOKE_WHOLECHAIN, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE, WTHelperGetProvSignerFromChain,
            WTHelperProvDataFromStateData, WinVerifyTrust,
        };
        let file = wide(&path.to_string_lossy());
        let mut info = WINTRUST_FILE_INFO {
            cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: file.as_ptr(),
            ..unsafe { std::mem::zeroed() } // windows-sys has no Default here; all-zero is the empty C struct.
        };
        let mut data = WINTRUST_DATA {
            cbStruct: size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
            dwUnionChoice: WTD_CHOICE_FILE,
            dwStateAction: WTD_STATEACTION_VERIFY,
            dwProvFlags: WTD_REVOCATION_CHECK_CHAIN,
            ..unsafe { std::mem::zeroed() } // the union and state handle start zeroed, as WinVerifyTrust expects.
        };
        data.Anonymous.pFile = &mut info;
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        // SAFETY: data and info outlive both calls; the state is closed below.
        let status = unsafe { WinVerifyTrust(std::ptr::null_mut(), &mut action, (&raw mut data).cast()) };
        let signer = if status == 0 {
            // SAFETY: the state is live until WTD_STATEACTION_CLOSE; every pointer is checked.
            unsafe {
                let prov = WTHelperProvDataFromStateData(data.hWVTStateData);
                let sgnr = if prov.is_null() { std::ptr::null_mut() } else { WTHelperGetProvSignerFromChain(prov, 0, 0, 0) };
                if sgnr.is_null() || (*sgnr).csCertChain == 0 || (*sgnr).pasCertChain.is_null() {
                    None
                } else {
                    let cert = (*(*sgnr).pasCertChain).pCert;
                    let mut name = [0u16; 256];
                    let n = CertGetNameStringW(cert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, std::ptr::null(), name.as_mut_ptr(), name.len() as u32);
                    (n > 1).then(|| String::from_utf16_lossy(&name[..n as usize - 1]))
                }
            }
        } else {
            None
        };
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        // SAFETY: closes the state opened above.
        unsafe { WinVerifyTrust(std::ptr::null_mut(), &mut action, (&raw mut data).cast()) };
        if status != 0 {
            return Err(format!("signature not valid ({:#x})", status as u32));
        }
        match signer.as_deref() {
            Some("Microsoft Corporation") => Ok(()),
            other => Err(format!("signed by {other:?}, not Microsoft")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions() {
        assert_eq!(parse("120.0.2210.55"), Some([120, 0, 2210, 55]));
        assert_eq!(parse(" 131.0.2903.70 \0".trim_end_matches('\0')), Some([131, 0, 2903, 70]));
        assert_eq!(parse("120.0.2210.55 beta"), Some([120, 0, 2210, 55]));
        assert_eq!(parse("120"), Some([120, 0, 0, 0]));
        assert_eq!(parse("0.0.0.0"), None, "what an uninstall leaves");
        assert_eq!(parse(""), None);
        assert_eq!(parse("abc"), None);
        assert_eq!(parse("1.2.3.4.5"), None);
        assert_eq!(parse("1..3.4"), None);
    }

    #[test]
    fn compares_to_the_minimum() {
        assert!(usable(Some(MINIMUM)));
        assert!(usable(parse("120.0.2210.56")));
        assert!(usable(parse("143.0.3650.0")));
        assert!(!usable(parse("120.0.2210.54")));
        assert!(!usable(parse("119.0.9999.99")));
        assert!(!usable(parse("86.0.616.0")));
        assert!(!usable(None));
    }

    #[test]
    fn plans() {
        let new = parse("140.0.0.0");
        let old = parse("100.0.1185.36");
        assert_eq!(plan(new, false, false), Plan::Fine);
        assert_eq!(plan(new, true, true), Plan::Fine);
        assert_eq!(plan(None, false, false), Plan::Install);
        assert_eq!(plan(old, false, false), Plan::Install);
        assert_eq!(plan(None, true, false), Plan::Tell);
        assert_eq!(plan(None, false, true), Plan::Leave, "once a session");
        assert_eq!(plan(old, true, true), Plan::Leave);
    }

    #[test]
    fn opt_out() {
        let dir = std::env::temp_dir().join("sixm-webview2-test-none");
        assert!(!opted_out(&dir, None));
        assert!(!opted_out(&dir, Some("0")));
        assert!(opted_out(&dir, Some("1")));
        assert!(opted_out(&dir, Some("true")));
    }

    #[test]
    fn shows() {
        assert_eq!(shown(None), "none");
        assert_eq!(shown(Some(MINIMUM)), "120.0.2210.55");
    }
}
