//! Read-only host diagnostics. No startup helpers, name resolution or resource VM.
use super::{Args, World, config, reach, set_time, split_public, weather_hash};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const LIMIT: u64 = 128 * 1024;

fn bounded(input: impl Read) -> io::Result<String> {
    let mut text = String::new();
    input.take(LIMIT + 1).read_to_string(&mut text)?;
    if text.len() as u64 > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(text)
}

// Trusted local working directory. Don't follow configured absolute paths,
// parent references, symlinks, junctions or non-regular files.
fn local(path: &Path) -> io::Result<String> {
    let mut here = PathBuf::new();
    let mut parts = path.components().peekable();
    while let Some(part) = parts.next() {
        if part == Component::CurDir {
            continue;
        }
        let Component::Normal(name) = part else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        if name.to_string_lossy().contains(':') {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        #[cfg(windows)]
        {
            let upper = name.to_string_lossy().to_ascii_uppercase();
            let stem = upper.split('.').next().unwrap_or_default().trim_end();
            if matches!(stem, "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
                || stem.starts_with("COM") && stem.chars().count() == 4
                || stem.starts_with("LPT") && stem.chars().count() == 4
            {
                return Err(io::ErrorKind::InvalidInput.into());
            }
        }
        here.push(name);
        let meta = std::fs::symlink_metadata(&here)?;
        #[cfg(windows)]
        if std::os::windows::fs::MetadataExt::file_attributes(&meta) & 0x400 != 0 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let regular = if parts.peek().is_some() { meta.is_dir() } else { meta.is_file() };
        if !regular {
            return Err(io::ErrorKind::InvalidInput.into());
        }
    }
    bounded(std::fs::File::open(here)?)
}

fn parse(text: &str) -> Result<config::Config, String> {
    toml::from_str(text).map_err(|e| {
        let at = e.span().map(|span| {
            let line = 1 + text.bytes().take(span.start).filter(|b| *b == b'\n').count();
            format!(" near line {line}")
        }).unwrap_or_default();
        format!("broken: settings{at}; check spelling, types and quotes")
    })
}

fn settings(path: &Path, explicit: bool) -> Result<Option<config::Config>, String> {
    match local(path) {
        Ok(text) => parse(&text).map(Some),
        Err(e) if !explicit && e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err("broken: requested settings missing; check --config".into()),
        Err(_) => Err("look at this: settings unreadable here; check a local relative UTF-8 file up to 128 KiB".into()),
    }
}

// Mirror config::init without calling it (it writes). Compare only known files.
macro_rules! bundled {
    ($($name:literal),* $(,)?) => { &[$(($name, include_str!(concat!("../resources/", $name)))),*] };
}
const FILES: &[(&str, &str)] = bundled![
    "bug/resource.toml", "bug/server.luau",
    "car/resource.toml", "car/server.luau",
    "car-tools/resource.toml", "car-tools/server.luau", "car-tools/client.luau",
    "chat/resource.toml", "chat/server.luau", "chat/client.luau", "chat/ui/index.html", "chat/ui/fonts.css", "chat/ui/OFL-BarlowCondensed.txt", "chat/ui/OFL-Inter.txt", "chat/ui/menu.css", "chat/ui/chat.css", "chat/ui/chat.js", "chat/locales/en.json", "chat/locales/fr.json",
    "crash/resource.toml", "crash/server.luau",
    "flight/resource.toml", "flight/server.luau",
    "god/resource.toml", "god/server.luau", "god/client.luau",
    "moderation/resource.toml", "moderation/client.luau", "moderation/server.luau",
    "peds/resource.toml", "peds/server.luau", "peds/menu.luau", "peds/client.luau", "peds/peds.txt", "peds/vehicles.txt", "peds/ui/index.html", "peds/ui/fonts.css", "peds/ui/OFL-BarlowCondensed.txt", "peds/ui/OFL-Inter.txt", "peds/ui/menu.css", "peds/ui/menu.js",
    "playerblips/resource.toml", "playerblips/client.luau",
    "README.md",
    "roster/resource.toml", "roster/client.luau", "roster/server.luau", "roster/ui/index.html", "roster/ui/fonts.css", "roster/ui/OFL-BarlowCondensed.txt", "roster/ui/OFL-Inter.txt", "roster/ui/roster.css", "roster/ui/roster.js",
    "save/resource.toml", "save/server.luau", "save/client.luau",
    "stats/resource.toml", "stats/server.luau",
    "traffic/resource.toml", "traffic/server.luau",
    "voice/resource.toml", "voice/server.luau", "voice/client.luau",
    "waypoint/resource.toml", "waypoint/server.luau", "waypoint/client.luau",
    "weapons/resource.toml", "weapons/server.luau", "weapons/client.luau", "weapons/weapons.txt",
];

/// How many of the bundled files are missing, different and unchecked in `dir`, each looked for
/// where its resource is: the host may have moved it into a category folder.
fn compared(dir: &Path) -> (u32, u32, u32) {
    let (mut missing, mut changed, mut skipped) = (0, 0, 0);
    for &(file, default) in FILES {
        let (name, rest) = file.split_once('/').unwrap_or((file, ""));
        match local(&crate::resources::folders::place(dir, name).join(rest)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => missing += 1,
            Err(_) => skipped += 1,
            Ok(text) if text.lines().ne(default.lines()) => changed += 1,
            Ok(_) => {}
        }
    }
    (missing, changed, skipped)
}

fn resources(dir: &Path) {
    let (missing, changed, skipped) = compared(dir);
    if (missing, changed, skipped) == (0, 0, 0) {
        println!("fine: bundled files match; use resources to check what started");
    } else {
        println!("look at this: bundled files missing {missing}, different {changed}, unchecked {skipped}; compare with init in an empty folder, keep your edits");
    }
}

fn port(bind: &str, probe: impl FnOnce(std::net::SocketAddr) -> io::Result<()>) -> String {
    let default = larp_net::proto::DEFAULT_PORT;
    let Ok(addr) = bind.parse::<std::net::SocketAddr>().or_else(|_| format!("{bind}:{default}").parse()) else {
        return "look at this: use a numeric bind for the UDP check; no name lookup performed".into();
    };
    let n = addr.port();
    if n == 0 {
        return "look at this: automatic port; type check after start for the chosen UDP port".into();
    }
    let result = match probe(addr) {
        Ok(()) => format!("fine: UDP {n} bound and released; not reserved or tested from outside"),
        Err(e) if e.kind() == io::ErrorKind::AddrInUse =>
            format!("look at this: UDP {n} in use; choose another port or verify the actual one after start"),
        Err(_) => format!("look at this: cannot bind UDP {n}; check the local interface, port and permissions"),
    };
    if addr.ip().is_loopback() {
        format!("{result}\nlook at this: bind is local to this PC; check bind for friends")
    } else { result }
}

#[cfg(windows)]
fn policy() -> Option<i32> {
    use std::{os::windows::process::CommandExt, process::{Command, Stdio}, time::{Duration, Instant}};
    // INetFwPolicy2, read only. Pass the path as data, never as script text.
    const QUERY: &str = r#"
$ErrorActionPreference = 'Stop'
$fw = New-Object -ComObject HNetCfg.FwPolicy2
$profiles = $fw.CurrentProfileTypes -band 7
if (!$profiles) { exit 1 }
$on = 0
foreach ($p in 1,2,4) {
    if ($profiles -band $p) {
        $enabled = $fw.FirewallEnabled($p)
        if ($null -eq $enabled) { exit 1 }
        if ($enabled) { $on += $p }
    }
}
$code = if (!$on) { 40 } elseif ($on -eq $profiles) { 42 } else { 44 }
foreach ($rule in $fw.Rules) {
    if ($rule.ApplicationName -and [Environment]::ExpandEnvironmentVariables($rule.ApplicationName) -eq $env:SIXM_CHECK_EXE) {
        exit ($code + 1)
    }
}
exit $code
"#;
    let path = PathBuf::from(std::env::var_os("SystemRoot")?).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    if !path.is_absolute() { return None; }
    let mut child = Command::new(path).args(["-NoProfile", "-NonInteractive", "-Command", QUERY])
        .env("SIXM_CHECK_EXE", std::env::current_exe().ok()?).creation_flags(0x08000000)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.code(),
            Ok(None) if started.elapsed() < Duration::from_secs(6) => std::thread::sleep(Duration::from_millis(50)),
            _ => { if child.kill().is_ok() { let _ = child.wait(); } return None; }
        }
    }
}

fn firewall_line(code: Option<i32>) -> String {
    let state = match code {
        Some(40 | 41) => "off on active profiles",
        Some(42 | 43) => "enabled on active profiles",
        Some(44 | 45) => "mixed across active profiles",
        _ => return "look at this: cannot read Windows Firewall here; check inbound UDP for this program on the active network".into(),
    };
    let rule = if matches!(code, Some(41 | 43 | 45)) { "a rule names" } else { "no exact rule found for" };
    format!("look at this: Windows Firewall {state}; {rule} this program; verify inbound UDP on the active network")
}

fn firewall() {
    #[cfg(windows)]
    println!("{}", firewall_line(policy()));
    #[cfg(not(windows))]
    println!("{}", firewall_line(None));
}

fn common() {

    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    if (1_767_225_600..4_102_444_800).contains(&seconds) {
        println!("fine: clock within 2026-2099 only; check automatic time sync if joins fail");
    } else {
        println!("look at this: clock outside 2026-2099; check date and time sync");
    }
}

// ------------------------------------------------------------ the outside test

/// How the check's own socket on the game port went.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bound {
    Yes,
    /// Bound to this PC only (`bind = "127.0.0.1:..."`).
    ThisPcOnly,
    /// Something has the port: most likely the server itself.
    InUse,
    Failed,
}

/// What the router said when asked (UPnP) to open the port.
#[derive(Clone, Debug, PartialEq)]
pub enum Router {
    /// `open_port = false`.
    NotAsked,
    /// No router answered: UPnP is off, or there is none.
    NoAnswer,
    Refused,
    /// It opened (or already had) UDP `port`; `wan`: its own internet address, when it said.
    Opened { port: u16, wan: Option<std::net::Ipv4Addr> },
}

/// Whether the introducer's knock got in.
#[derive(Clone, Debug, PartialEq)]
pub enum Outside {
    Reached,
    NotReached,
    /// The test couldn't run, and why (fixed words, no addresses).
    Unknown(String),
}

/// Everything the verdict is made from, as measured.
#[derive(Clone, Debug)]
pub struct Facts {
    pub port: u16,
    pub bound: Bound,
    /// This PC's address in its home network.
    pub lan: Option<std::net::Ipv4Addr>,
    /// Its internet address (STUN), never shown.
    pub public: Option<std::net::Ipv4Addr>,
    /// The STUN servers saw different ports: a strict (symmetric) router.
    pub strict: bool,
    /// The internet address is this machine's own: no router in between (a VPS).
    pub direct: bool,
    pub router: Router,
    pub outside: Outside,
    /// [`policy`]'s answer.
    pub firewall: Option<i32>,
    pub windows: bool,
}

/// The last word of the check: one line, and whether players outside can join.
#[derive(Debug, PartialEq)]
pub struct Verdict {
    pub reachable: bool,
    pub text: String,
}

fn ours(ip: std::net::Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || a == 100 && (64..128).contains(&b))
}

fn firewall_fix(port: u16, windows: bool) -> String {
    if windows {
        format!("allow it in Windows Firewall: in a terminal run as administrator, type\n    netsh advfirewall firewall add rule name=\"NextM server\" dir=in action=allow protocol=UDP localport={port}")
    } else {
        format!("allow inbound UDP {port} in this machine's firewall (for example `sudo ufw allow {port}/udp`) and in your host's firewall panel, if it has one")
    }
}

/// The verdict, from what was measured. The one likeliest reason, and its fix.
pub fn verdict(f: &Facts) -> Verdict {
    let no = |text: String| Verdict { reachable: false, text };
    let p = f.port;
    let lan = f.lan.map_or("this PC".to_owned(), |a| format!("this PC ({a})"));
    let forward = format!("forward UDP (not TCP) port {p} to {lan} in your router's settings, or turn on UPnP there and keep open_port = true");
    match f.bound {
        Bound::Yes => {}
        Bound::ThisPcOnly => return no(format!("Not reachable: the server is bound to this PC only → set bind = \"0.0.0.0:{p}\" in server.toml")),
        Bound::InUse => return no(format!("Not tested: UDP {p} is in use, most likely by your running server → stop it and run check again, or type `check` in its window")),
        Bound::Failed => return no(format!("Not tested: this PC won't open UDP {p} → choose another port in bind")),
    }
    let opened = match &f.router {
        Router::Opened { port, .. } => Some(*port),
        _ => None,
    };
    if f.outside == Outside::Reached {
        let how = if opened.is_some() { " (your router opened it through UPnP: keep open_port = true)" } else { "" };
        return Verdict { reachable: true, text: format!("Reachable from outside: players can join on UDP {}{how}", opened.unwrap_or(p)) };
    }
    let Some(public) = f.public else {
        return no("Not reachable: this PC got no answer from the internet over UDP → let sixm-server out through your firewall or antivirus, or try another network".into());
    };
    if let Router::Opened { wan: Some(wan), .. } = f.router {
        let [a, b, ..] = wan.octets();
        if a == 100 && (64..128).contains(&b) || ours(wan) && wan != public {
            return no("Not reachable: your internet provider shares one address among many homes (CGNAT; or a VPN runs on this PC) → forwarding can't help: use a UDP tunnel such as playit.gg and put its address in `public` under [list], or ask your provider for a public IPv4 address".into());
        }
        if !ours(wan) {
            return no(format!("Not reachable: your router is behind another one (double NAT, often the provider's modem) → forward UDP port {p} on the outer one to your router, or put that modem in bridge mode"));
        }
    }
    let no_rule = matches!(f.firewall, Some(42 | 44));
    match &f.outside {
        Outside::Reached => unreachable!(),
        Outside::NotReached if opened.is_some() || f.direct => {
            no(format!("Not reachable: nothing from outside gets to this program on UDP {p} → {}", firewall_fix(p, f.windows)))
        }
        Outside::NotReached => {
            let strict = if f.strict { " (your router is a strict one)" } else { "" };
            let also = if no_rule { format!("\n  Done that already? Then {}", firewall_fix(p, f.windows)) } else { String::new() };
            no(format!("Not reachable: your router lets no one in on UDP {p}{strict} → {forward}{also}"))
        }
        Outside::Unknown(why) if opened.is_some() => {
            no(format!("Not confirmed: the outside test couldn't run ({why}), but your router opened UDP {} through UPnP → most likely fine; have a friend join to be sure", opened.unwrap_or(p)))
        }
        Outside::Unknown(why) => no(format!("Not confirmed: the outside test couldn't run ({why}) → if friends can't join, {forward}")),
    }
}

/// Words for an error from the introducer: our own refusals, else fixed ones.
fn why(e: &larp_net::Error) -> String {
    match e {
        larp_net::Error::Refused(m) => m.clone(),
        _ => "the public introducer didn't answer".into(),
    }
}

/// Measures, from the game port: the internet address, the router, and the
/// outside test. `None`: there is no port to test (a name or an automatic one).
fn measure(bind: &str, open_port: bool) -> Option<Facts> {
    use larp_net::{meet, nearby, portmap, socket};
    let addr = bind.parse::<std::net::SocketAddr>().ok().filter(|a| a.port() != 0)?;
    let port = addr.port();
    let mine = nearby::own_addresses();
    let mut f = Facts {
        port,
        bound: Bound::Yes,
        lan: mine.iter().copied().find(|a| a.is_private()),
        public: None,
        strict: false,
        direct: false,
        router: Router::NotAsked,
        outside: Outside::Unknown("not run".into()),
        firewall: None,
        windows: cfg!(windows),
    };
    if addr.ip().is_loopback() {
        f.bound = Bound::ThisPcOnly;
        return Some(f);
    }
    let rt = tokio::runtime::Runtime::new().ok()?;
    rt.block_on(async {
        let socket = match socket::bind(addr, false).await {
            Ok(s) => s,
            Err(e) => {
                f.bound = if e.kind() == io::ErrorKind::AddrInUse { Bound::InUse } else { Bound::Failed };
                return;
            }
        };
        // Its endpoint reads the socket, so that STUN answers and knocks are heard.
        let Ok(_endpoint) = socket.endpoint(None) else {
            f.bound = Bound::Failed;
            return;
        };
        let ways = meet::Ways::usual();
        let router = async {
            if !open_port {
                return None;
            }
            tokio::task::spawn_blocking(move || portmap::open(port)).await.ok()
        };
        let (seen, opened) = tokio::join!(meet::outside(&socket, &ways), router);
        f.public = seen.iter().find_map(|a| match a.ip() {
            std::net::IpAddr::V4(v) => Some(v),
            _ => None,
        });
        f.strict = seen.windows(2).any(|w| w[0] != w[1]);
        f.direct = f.public.is_some_and(|p| mine.contains(&p));
        let mapping = match opened {
            None => None,
            Some(Err(portmap::Problem::NoRouter)) => {
                f.router = Router::NoAnswer;
                None
            }
            Some(Err(portmap::Problem::Refused(_))) => {
                f.router = Router::Refused;
                None
            }
            Some(Ok(m)) => {
                f.router = Router::Opened { port: m.port, wan: m.outside };
                Some(m)
            }
        };
        let asked = mapping.as_ref().map_or(port, |m| m.port);
        let mut heard = socket.listen();
        f.outside = match meet::probe(&ways, asked).await {
            Err(e) => Outside::Unknown(why(&e)),
            Ok(from) => {
                let got = tokio::time::timeout(std::time::Duration::from_secs(4), async {
                    loop {
                        match heard.recv().await {
                            Ok(socket::Heard::Knock(by)) if by.ip().to_canonical() == from => return true,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => return false,
                            _ => {}
                        }
                    }
                })
                .await;
                if got == Ok(true) { Outside::Reached } else { Outside::NotReached }
            }
        };
        // Only for the test: the server opens it again when it starts.
        if let Some(m) = mapping {
            let _ = tokio::task::spawn_blocking(move || m.close()).await;
        }
    });
    Some(f)
}

/// The outside test's lines, and the verdict. No internet address is shown:
/// hosts stream their screens.
fn outside_test(args: &Args) -> bool {
    if args.public.is_some() {
        println!("look at this: a public address is set (a tunnel or VPS): the outside test covers this PC's own address, not that one; join through it to confirm");
        return true;
    }
    let Some(mut f) = measure(&args.bind, !args.no_open_port) else {
        println!("look at this: no fixed numeric UDP port in bind, so no outside test");
        return true;
    };
    #[cfg(windows)]
    {
        f.firewall = policy();
    }
    if f.bound == Bound::Yes {
        match f.lan {
            Some(a) => println!("fine: this PC's address at home is {a} (what a forwarding rule points at)"),
            None => println!("look at this: no home network address found on this PC"),
        }
        if f.public.is_some() {
            println!("fine: internet address found (not shown){}", if f.strict { "; the router is a strict one" } else { "" });
        } else {
            println!("look at this: no internet address learnt; STUN got no answer over UDP");
        }
        println!("{}", match &f.router {
            Router::NotAsked => "look at this: router not asked (open_port = false)".to_owned(),
            Router::NoAnswer => "look at this: no router answered UPnP (off, or none)".to_owned(),
            Router::Refused => "look at this: the router answered UPnP but would not open the port".to_owned(),
            Router::Opened { port, .. } => format!("fine: the router opened UDP {port} through UPnP for this test, and closed it again"),
        });
        println!("{}", match &f.outside {
            Outside::Reached => "fine: outside test: a knock from the public introducer got in".to_owned(),
            Outside::NotReached => "broken: outside test: a knock from the public introducer did not get in".to_owned(),
            Outside::Unknown(why) => format!("look at this: outside test unavailable: {why}"),
        });
    }
    let v = verdict(&f);
    println!("\n{}", v.text);
    v.reachable
}

/// `sixm-server check`. `local`: no outside test. False: players outside
/// can't join, or that couldn't be confirmed (the exit code says so).
pub fn before(mut args: Args, given: &clap::ArgMatches, local: bool) -> bool {
    let explicit = given.value_source("config") == Some(clap::parser::ValueSource::CommandLine);
    common();
    firewall();
    match settings(Path::new(&args.config), explicit) {
        Err(message) => {
            println!("{message}");
            return false;
        }
        Ok(None) => println!("fine: no default settings file; checking flags and defaults"),
        Ok(Some(c)) => {
            config::apply(&mut args, given, c);
            println!("fine: settings parsed; flags override file values");
        }
    }
    args.settle();
    if set_time(&mut World::default(), &args.time).is_err() {
        println!("broken: set time to HH:MM, for example 12:00");
    }
    if args.weather.as_deref().is_some_and(|w| weather_hash(w).is_err()) {
        println!("broken: check weather; try cycle");
    }
    if args.public.as_deref().is_some_and(|p| split_public(p).is_err()) {
        println!("broken: check the public address and port");
    }
    println!("{}", port(&args.bind, |a| std::net::UdpSocket::bind(a).map(drop)));
    if args.who == Some(reach::Who::Home) || args.who.is_none() {
        println!("look at this: outside introductions off; choose who friends if intended");
    } else if args.public.is_some() {
        println!("look at this: public override; verify its route separately");
    } else if args.no_open_port {
        println!("look at this: automatic router opening disabled; check introductions after start");
    } else {
        println!("look at this: router and introductions pending; type check after start");
    }
    resources(Path::new(&args.resources));
    local || outside_test(&args)
}

// Reach has no public standing accessor. Recognise only its fixed sentences;
// don't print arbitrary router replies or mistake a mapping for an outside test.
fn outside(about: &str) -> &'static str {
    if about.starts_with("who can join:") && about.contains(". Players are led to you directly;") {
        "fine: introducer reports a direct route; confirm with a friend"
    } else if about.starts_with("PEOPLE OUTSIDE YOUR HOME MAY NOT BE ABLE TO JOIN: your network is a strict one") {
        "look at this: strict network; check forwarding for the active UDP port"
    } else {
        "look at this: outside access unconfirmed; check who and any public override, then retry"
    }
}

pub fn running(reach: &reach::Reach, bound: std::net::SocketAddr, requested: u16) {
    if bound.ip().is_loopback() {
        println!("look at this: UDP {} on this PC only; check bind", bound.port());
    } else if requested != 0 && requested != bound.port() {
        println!("look at this: UDP {requested} unavailable; check forwarding for active UDP {}", bound.port());
    } else {
        println!("fine: listening on UDP {}; use this port for local rules", bound.port());
    }
    if let Some(port) = reach.outside_port() {
        println!("fine: router reported a mapping on UDP {port}; confirm outside access separately");
    } else if reach.waiting() {
        println!("look at this: awaiting router reply; retry shortly");
    } else {
        println!("look at this: no automatic mapping recorded; check who, open_port and manual forwarding");
    }
    println!("{}", outside(&reach.about()));
    common();
}

pub fn disk(path: PathBuf, explicit: bool, dir: PathBuf) {
    firewall();
    match settings(&path, explicit) {
        Ok(Some(_)) => println!("fine: settings on disk parse; restart to apply edits"),
        Ok(None) => println!("fine: optional settings absent; verify launch flags"),
        Err(message) => println!("{message}"),
    }
    resources(&dir);
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::{CommandFactory, FromArgMatches};

    #[test]
    fn bundled_files_are_compared_where_the_host_sorted_them() {
        let dir = PathBuf::from(format!("sixm-check-sorted-{}", std::process::id()));
        for (file, text) in FILES {
            let at = dir.join(file);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        let whole = compared(&dir);
        std::fs::create_dir(dir.join("[core]")).unwrap();
        std::fs::rename(dir.join("chat"), dir.join("[core]").join("chat")).unwrap();
        let sorted = compared(&dir);
        std::fs::write(dir.join("[core]/chat/server.luau"), "mine").unwrap();
        let edited = compared(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((whole, sorted, edited), ((0, 0, 0), (0, 0, 0), (0, 1, 0)));
    }

    #[test]
    fn firewall_and_bind_reports() {
        assert!(firewall_line(Some(42)).contains("no exact"));
        assert!(firewall_line(Some(41)).contains("a rule names"));
        assert!(firewall_line(Some(45)).contains("mixed"));
        assert!(firewall_line(Some(1)).contains("cannot read"));
        assert!(firewall_line(None).contains("cannot read"));
        let host = std::net::Ipv4Addr::LOCALHOST.to_string();
        assert!(port(&host, |a| { assert_eq!(a.port(), 30120); Ok(()) }).contains("released"));
        assert!(port(&format!("{host}:55"), |a| {
            assert_eq!(a.port(), 55);
            Err(io::ErrorKind::AddrInUse.into())
        }).contains("in use"));
        assert!(port(&host, |_| Err(io::ErrorKind::PermissionDenied.into())).contains("permissions"));
        assert!(port("name", |_| unreachable!()).contains("no name lookup"));
        assert!(port(&format!("{host}:0"), |_| unreachable!()).contains("automatic"));
    }


    fn facts() -> Facts {
        Facts {
            port: 30120,
            bound: Bound::Yes,
            lan: Some(std::net::Ipv4Addr::new(192, 168, 1, 20)),
            public: Some(std::net::Ipv4Addr::new(203, 0, 113, 5)),
            strict: false,
            direct: false,
            router: Router::NoAnswer,
            outside: Outside::NotReached,
            firewall: Some(42),
            windows: true,
        }
    }

    #[test]
    fn the_verdict_names_one_reason_and_its_fix() {
        let v = |change: &dyn Fn(&mut Facts)| {
            let mut f = facts();
            change(&mut f);
            verdict(&f)
        };
        let opened = |wan: [u8; 4]| Router::Opened { port: 30121, wan: Some(wan.into()) };

        let ok = v(&|f| f.outside = Outside::Reached);
        assert!(ok.reachable && ok.text.starts_with("Reachable from outside") && ok.text.contains("30120"), "{}", ok.text);
        let ok = v(&|f| (f.outside, f.router) = (Outside::Reached, opened([203, 0, 113, 5])));
        assert!(ok.reachable && ok.text.contains("UDP 30121") && ok.text.contains("open_port = true"), "{}", ok.text);

        // No UPnP, nothing got in: forward the port to this PC, then the firewall.
        let fwd = v(&|_| {});
        assert!(!fwd.reachable && fwd.text.starts_with("Not reachable"));
        assert!(fwd.text.contains("forward UDP (not TCP) port 30120 to this PC (192.168.1.20)"), "{}", fwd.text);
        assert!(fwd.text.contains("Done that already?") && fwd.text.contains("localport=30120"), "{}", fwd.text);
        assert!(!v(&|f| f.firewall = Some(43)).text.contains("Done that already?"), "a rule names it");
        assert!(v(&|f| f.strict = true).text.contains("strict"));
        assert!(v(&|f| f.lan = None).text.contains("to this PC in"));

        // The router opened it and still nothing: the firewall.
        let fw = v(&|f| f.router = opened([203, 0, 113, 5]));
        assert!(fw.text.contains("netsh advfirewall") && !fw.text.contains("forward UDP"), "{}", fw.text);
        assert!(v(&|f| (f.router, f.windows) = (opened([203, 0, 113, 5]), false)).text.contains("ufw allow 30120/udp"));
        assert!(v(&|f| (f.router, f.direct) = (Router::NotAsked, true)).text.contains("firewall"), "a VPS");

        // The router isn't the one facing the internet.
        for wan in [[100, 72, 1, 2], [198, 51, 100, 7]] {
            let t = v(&|f| f.router = opened(wan)).text;
            assert!(t.contains("CGNAT") && t.contains("playit.gg") && t.contains("public"), "{t}");
        }
        let t = v(&|f| f.router = opened([192, 168, 0, 2])).text;
        assert!(t.contains("double NAT") && t.contains("bridge mode"), "{t}");
        assert!(v(&|f| (f.router, f.outside) = (opened([100, 72, 1, 2]), Outside::Reached)).reachable, "a knock that got in wins");

        // What stops the test, and the test that couldn't run.
        assert!(v(&|f| f.public = None).text.contains("no answer from the internet over UDP"));
        assert!(v(&|f| f.bound = Bound::InUse).text.starts_with("Not tested") && !v(&|f| f.bound = Bound::InUse).reachable);
        assert!(v(&|f| f.bound = Bound::ThisPcOnly).text.contains("0.0.0.0:30120"));
        let unknown = |f: &mut Facts| f.outside = Outside::Unknown("the introducer doesn't offer the outside test yet".into());
        let u = v(&unknown);
        assert!(!u.reachable && u.text.starts_with("Not confirmed") && u.text.contains("doesn't offer") && u.text.contains("forward UDP"), "{}", u.text);
        let u = v(&|f| { unknown(f); f.router = opened([203, 0, 113, 5]); });
        assert!(!u.reachable && u.text.contains("most likely fine"), "{}", u.text);

        // The internet address is never in it.
        for t in [fwd.text, fw.text, u.text] {
            assert!(!t.contains("203.0.113.5"), "{t}");
        }
    }

    #[test]
    fn defaults_and_override() {
        let given = Args::command().try_get_matches_from(["server", "--time", "12:30", "check"]).unwrap();
        let mut args = Args::from_arg_matches(&given).unwrap();
        assert_eq!(args.bind.parse::<std::net::SocketAddr>().unwrap().port(), 30120);
        assert_eq!(args.resources, "resources");
        assert_eq!(args.config, "server.toml");
        config::apply(&mut args, &given, parse("time='09:00'\nwho='private'").unwrap());
        args.settle();
        assert_eq!(args.time, "12:30");
        assert_eq!(args.who, Some(reach::Who::Friends));
        assert!(args.list.is_none());
    }

    #[test]
    fn limited_and_redacted() {
        let data = vec![b'a'; LIMIT as usize + 2];
        let mut input = data.as_slice();
        assert!(bounded(&mut input).is_err());
        assert_eq!(input.len(), 1);
        assert!(bounded(&data[..LIMIT as usize]).is_ok());
        assert!(local(Path::new("../outside")).is_err());
        let error = parse("# header\nprivate_marker = 42").err().unwrap();
        assert!(error.contains("line 2"));
        assert!(!error.contains("private_marker"));
        assert!(!outside("private_marker").contains("private_marker"));
        assert!(outside("who can join: everyone. Players are led to you directly;").starts_with("fine:"));
    }
}
