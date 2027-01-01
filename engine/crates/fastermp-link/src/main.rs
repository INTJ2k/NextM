//! `fastermp-link`: sixm's network on PengVIn. PengVIn starts it for sixm
//! with the network (the mod's `mod.toml` says `network = true`) and its
//! input is sixm's request socket; it answers until sixm lets go of it, then
//! ends. What it is asked, and how, is `larp_net::link`.

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    use std::os::fd::{AsFd, OwnedFd};
    // Its input is the request socket; a copy is ours to own.
    let control: OwnedFd = match std::io::stdin().as_fd().try_clone_to_owned() {
        Ok(fd) => fd,
        Err(e) => {
            eprintln!("fastermp-link: no request socket: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    match larp_net::link::serve(control) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fastermp-link: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(unix))]
fn main() {
    eprintln!("fastermp-link is for PengVIn on Linux");
}
