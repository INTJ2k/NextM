//! The program as PengVIn starts it: its input the request socket.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};

#[test]
fn the_program_answers_on_its_input_and_ends_when_it_closes() {
    let (ours, theirs) = larp_net::link::pair().unwrap();
    let mut program = Command::new(env!("CARGO_BIN_EXE_fastermp-link"))
        .stdin(Stdio::from(theirs))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    assert!(larp_net::link::install(ours));
    assert!(larp_net::link::active());

    // A name, through the program.
    let local = larp_net::link::lookup("127.0.0.1:7").unwrap();
    assert_eq!(local, ["127.0.0.1:7".parse().unwrap()]);

    // HTTP, through the proxy and the program.
    let site = TcpListener::bind("127.0.0.1:0").unwrap();
    let site_at = site.local_addr().unwrap();
    std::thread::spawn(move || {
        for c in site.incoming().flatten() {
            let mut r = BufReader::new(&c);
            let mut line = String::new();
            while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            let _ = (&c).write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nup");
        }
    });
    let agent: ureq::Agent = ureq::Agent::config_builder().proxy(larp_net::link::proxy()).build().into();
    let mut response = agent.get(&format!("http://{site_at}/")).call().unwrap();
    assert_eq!(response.body_mut().read_to_string().unwrap(), "up");

    assert!(program.try_wait().unwrap().is_none(), "it runs while the game holds its end");
    let _ = program.kill();
    let _ = program.wait();
}
