//! Ports listened on outside for the Fluxer sign-in, with the real program:
//! each is let go when the sign-in is cancelled and when the program ends.
#![cfg(unix)]

use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

/// A port free now.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// Waits up to 5 s for `port` to be free again outside.
fn freed(port: u16, why: &str) {
    let until = Instant::now() + Duration::from_secs(5);
    while TcpListener::bind(("127.0.0.1", port)).is_err() {
        assert!(Instant::now() < until, "port {port} stays taken {why}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_port_is_let_go_on_cancel_and_when_the_program_ends() {
    let (ours, theirs) = larp_net::link::pair().unwrap();
    let mut program = Command::new(env!("CARGO_BIN_EXE_fastermp-link"))
        .stdin(Stdio::from(theirs))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    assert!(larp_net::link::install(ours));
    let link = larp_net::link::get().unwrap();
    let go = AtomicBool::new(false);

    // Cancel: the sign-in drops its listener, and the program lets the port go.
    let port = free_port();
    let listener = link.listen(port, &go).unwrap();
    assert!(TcpStream::connect(("127.0.0.1", port)).is_ok(), "the program listens outside");
    let taken = link.listen(port, &go).unwrap_err();
    assert_eq!(taken.kind(), std::io::ErrorKind::AddrInUse, "{taken}");
    drop(listener);
    freed(port, "after the sign-in let go of it");

    // The program ends (it is started again later): the sign-in hears so,
    // and the port is not left taken.
    let port = free_port();
    let listener = link.listen(port, &go).unwrap();
    let _ = program.kill();
    let _ = program.wait();
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        match listener.accept() {
            Err(_) => break,
            Ok(_) => {
                assert!(Instant::now() < until, "the sign-in never heard the program end");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
    freed(port, "after the program ended");
}
