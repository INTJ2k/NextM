//! One-shot receipt check for switch destinations that predate switch counts.
#![cfg_attr(windows, windows_subsystem = "windows")]
use std::io::Read;
fn main() {
    let mut data = Vec::new();
    if std::io::stdin().take(8192).read_to_end(&mut data).is_ok()
        && let Ok(receipt) =
            serde_json::from_slice::<larp_net::counts::switch_receipt::Receipt>(&data)
        && let Ok(dir) = std::env::current_dir()
    {
        receipt.watch(&dir);
    }
}
