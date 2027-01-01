//! Browser helper isolated from the hot-reloadable FasterMP DLL.
#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod host;
#[cfg(any(windows, test))]
#[cfg_attr(not(windows), allow(dead_code))]
mod netproxy;
#[cfg(any(windows, target_os = "linux", test))]
mod pace;
#[cfg(any(windows, test))]
#[cfg_attr(not(windows), allow(dead_code))]
mod refocus;
#[cfg(any(windows, test))]
mod scale;
// Shared with the mod, which uses the other half of it.
#[allow(dead_code)]
mod input;
#[cfg_attr(target_os = "linux", allow(dead_code))]
mod wire;
// The Linux helper (WebKitGTK, for PengVIn): `linux/mod.rs`.
#[cfg(target_os = "linux")]
mod linux;
// Its input and pixel translation is tested everywhere.
#[cfg(all(test, not(target_os = "linux")))]
#[path = "linux/translate.rs"]
mod translate;
#[cfg(windows)]
fn main() {
    if let Err(e) = host::run() {
        let event = serde_json::json!({ "op": "fatal", "message": e });
        let _ = wire::write_frame(&mut std::io::stdout().lock(), &event, wire::MAX_EVENT);
        std::process::exit(1)
    }
}
#[cfg(target_os = "linux")]
fn main() {
    linux::main()
}
#[cfg(not(any(windows, target_os = "linux")))]
fn main() {
    eprintln!("The NextM NUI browser host requires Windows or Linux.");
}
