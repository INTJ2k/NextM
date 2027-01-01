//! Tests the Linux helper's real WebKitGTK browser over its wire, without the
//! game: a page loads from memory, messages go both ways, a callback is
//! answered, a click and typed text reach it, and its captured image changes.
//! Run with a display (`xvfb-run -a cargo test -p sixm-nui-host --test
//! webkit_smoke -- --ignored`) on a machine with WebKitGTK 4.1 or 4.0.
#![cfg(target_os = "linux")]

#[path = "../src/wire.rs"]
#[allow(dead_code)]
mod wire;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

struct Helper(Child);
impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// An image the helper sent: its size and straight RGBA pixels.
struct Image {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
}

impl Image {
    fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let i = (y * self.w + x) * 4;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }
}

fn decode(png_b64: &str) -> Image {
    let bytes = STANDARD.decode(png_b64).unwrap();
    // The last image, to look at when a check fails.
    let _ = std::fs::write(
        concat!(env!("CARGO_TARGET_TMPDIR"), "/webkit_smoke_last.png"),
        &bytes,
    );
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    buf.truncate(info.buffer_size());
    Image {
        w: info.width as usize,
        h: info.height as usize,
        rgba: buf,
    }
}

struct Wire {
    input: std::process::ChildStdin,
    events: mpsc::Receiver<Value>,
    /// Every event seen, for the failure message.
    seen: Vec<String>,
    backlog: std::collections::VecDeque<Value>,
    last_image: Option<Image>,
}

impl Wire {
    fn send(&mut self, v: Value) {
        wire::write_frame(&mut self.input, &v, wire::MAX_FRAME).unwrap();
        self.input.flush().unwrap();
    }

    /// Waits for an event `want` takes; images seen meanwhile are kept.
    fn wait(&mut self, what: &str, secs: u64, want: impl FnMut(&Value) -> bool) -> Value {
        match self.try_wait(secs, want) {
            Some(v) => v,
            None => panic!("no {what} within {secs} s; seen: {:#?}", self.seen),
        }
    }

    fn try_wait(&mut self, secs: u64, mut want: impl FnMut(&Value) -> bool) -> Option<Value> {
        // Events come in any order: one seen while waiting for another waits its turn.
        if let Some(i) = self.backlog.iter().position(&mut want) {
            return self.backlog.remove(i);
        }
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            let Ok(v) = self.events.recv_timeout(Duration::from_millis(100)) else {
                continue;
            };
            let mut line = v.to_string();
            if let Some(png) = v["png"].as_str() {
                let image = decode(png);
                line = format!("frame {}x{}", image.w, image.h);
                self.last_image = Some(image);
            }
            self.seen.push(line.chars().take(200).collect());
            if v["op"] == "fatal" {
                panic!("the helper stopped: {}", v["message"]);
            }
            if want(&v) {
                return Some(v);
            }
            if v["op"] != "frame" {
                self.backlog.push_back(v);
            }
        }
        None
    }

    fn call(&mut self, route: &str) -> Value {
        let route = route.to_owned();
        self.wait(&format!("call {route}"), 20, |v| {
            v["op"] == "call" && v["route"] == route.as_str()
        })
    }

    /// Waits for an image `ok` accepts.
    fn image(&mut self, what: &str, mut ok: impl FnMut(&Image) -> bool) {
        if self.last_image.as_ref().is_some_and(&mut ok) {
            return;
        }
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            let left = end
                .saturating_duration_since(Instant::now())
                .as_secs()
                .max(1);
            if self
                .try_wait(left, |v| v["op"] == "frame" && v.get("png").is_some())
                .is_none()
            {
                break;
            }
            if self.last_image.as_ref().is_some_and(&mut ok) {
                return;
            }
        }
        let looks = self.last_image.as_ref().map(|i| {
            let drawn = i
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] != 0)
                .count();
            format!(
                "{}x{}, pixel (100, 60) {:?}, {drawn} pixels drawn",
                i.w,
                i.h,
                i.pixel(100, 60)
            )
        });
        panic!(
            "no image with {what} (last: {looks:?}); seen: {:#?}",
            self.seen
        );
    }
}

const HTML: &str = r#"<!doctype html><meta charset="utf-8">
<link rel="stylesheet" href="ui/style.css">
<script src="nui://game/ui/jquery.js"></script>
<body><button id="go">Go</button><input id="name"><div id="note"></div>
<script src="ui/main.js"></script>"#;

const CSS: &str = "html,body{margin:0;background:transparent}
#go{position:absolute;left:20px;top:20px;width:200px;height:100px;border:0;background:rgb(0,0,255)}
#go.hit{background:rgb(255,0,0)}
#name{position:absolute;left:20px;top:200px;width:200px}";

const JS: &str = r#"
window.addEventListener('error', (e) => post('error', {message: String(e.message)}));
const post = (route, data) => fetch(`https://${GetParentResourceName()}/${route}`, {method: 'POST', body: JSON.stringify(data)}).then(r => r.json());
window.addEventListener('message', async (e) => {
  if (e.data?.type !== 'hello') return;
  const answer = await post('echo', {got: e.data.n, jquery: typeof $ === 'function'});
  document.getElementById('note').textContent = 'replied ' + answer.ok;
  // No network: a fetch elsewhere fails.
  let net = 'open';
  try { await fetch('http://example.com/'); } catch { net = 'blocked'; }
  post('net', {net});
});
// What reached the page, for the failure message.
for (const kind of ['mousemove', 'mousedown', 'mouseup', 'keydown', 'focus']) {
  let told = false;
  window.addEventListener(kind, (e) => { if (!told) { told = true; post('saw', {kind, x: e.clientX, y: e.clientY}); } }, true);
}
document.getElementById('go').addEventListener('click', (e) => {
  e.target.classList.add('hit');
  post('clicked', {x: e.clientX, y: e.clientY});
});
$('#name').on('input', function () { post('typed', {value: this.value}); });
post('boot', {jquery: typeof $ === 'function', button: getComputedStyle(document.getElementById('go')).backgroundColor, origin: location.origin});
"#;

#[test]
#[ignore = "requires WebKitGTK (4.1 or 4.0) and a display, e.g. xvfb-run"]
fn real_webkitgtk_shows_pages_and_takes_messages_clicks_and_keys() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_sixm-nui-host"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let input = child.stdin.take().unwrap();
    let mut output = child.stdout.take().unwrap();
    let _helper = Helper(child);
    let (tx, events) = mpsc::channel();
    thread::spawn(move || {
        while let Ok(v) = wire::read_event(&mut output) {
            if tx.send(v).is_err() {
                return;
            }
        }
        let _ = tx.send(
            json!({"op": "fatal", "message": "the helper's output ended (it crashed or quit)"}),
        );
    });
    let mut w = Wire {
        input,
        events,
        seen: Vec::new(),
        backlog: Default::default(),
        last_image: None,
    };
    let stage = w.wait("stage", 30, |v| v["op"] == "stage");
    assert_eq!(stage["capture"], true, "pages are captured on Linux");

    w.send(json!({"op":"size","w":640,"h":360}));
    let files = json!({
        "index.html": STANDARD.encode(HTML),
        "ui/style.css": STANDARD.encode(CSS),
        "ui/main.js": STANDARD.encode(JS),
    });
    w.send(json!({"op":"mount","name":"smoke","gen":7,"entry":"index.html","files":files,"hidden":false,"rect":null,"pinned":false}));
    let ready = w.wait("ready", 30, |v| v["op"] == "ready");
    assert_eq!(
        (ready["name"].as_str(), ready["gen"].as_u64()),
        (Some("smoke"), Some(7))
    );

    // Its script ran, with its style sheet and FasterMP's jQuery.
    let boot = w.call("boot");
    assert_eq!(boot["data"]["button"], "rgb(0, 0, 255)", "boot: {boot}");
    assert_eq!(boot["data"]["jquery"], true, "boot: {boot}");

    // The page is drawn: the blue button over a clear background, the size of the frame.
    w.image("the blue button", |i| i.pixel(100, 60) == [0, 0, 255, 255]);
    let image = w.last_image.as_ref().unwrap();
    assert_eq!((image.w, image.h), (640, 360));
    assert_eq!(image.pixel(500, 300)[3], 0, "nothing drawn is see-through");

    // A message in, a callback out (with jQuery from FasterMP), the reply back in.
    w.send(json!({"op":"msg","name":"smoke","data":{"type":"hello","n":41}}));
    let call = w.call("echo");
    assert_eq!(call["data"], json!({"got": 41, "jquery": true}));
    w.send(json!({"op":"reply","name":"smoke","gen":7,"id":call["id"],"data":{"ok":"yes"}}));
    let net = w.call("net");
    assert_eq!(net["data"]["net"], "blocked", "a page has no network");

    // The player clicks the button: the page sees it where it is, and redraws it red.
    w.send(json!({"op":"focus","name":"smoke","key":true,"cursor":true}));
    let click = |down: bool| json!({"t":"button","button":"left","down":down,"x":60,"y":50});
    w.send(json!({"op":"input","name":"smoke","gen":7,"events":[{"t":"move","x":60,"y":50},click(true),click(false)]}));
    let clicked = w.call("clicked");
    assert_eq!(clicked["data"], json!({"x": 60, "y": 50}));
    w.image("the red button", |i| i.pixel(100, 60) == [255, 0, 0, 255]);

    // It types in a field: a click into it, then keys with their characters.
    let field = |down: bool| json!({"t":"button","button":"left","down":down,"x":40,"y":210});
    let key = |vk: u16, down: bool| json!({"t":"key","vk":vk,"scan":0,"extended":false,"down":down,"repeat":false,"sys":false});
    w.send(json!({"op":"input","name":"smoke","gen":7,"events":[
        field(true), field(false),
        key(0x48, true), key(0x48, false), {"t":"char","text":"h"},
        key(0x49, true), {"t":"char","text":"i"}, key(0x49, false),
        {"t":"char","text":"é"}
    ]}));
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let typed = w.call("typed");
        if typed["data"]["value"] == "hié" {
            break;
        }
        assert!(Instant::now() < end, "typed: {typed}");
    }

    // An old load's input goes nowhere; a hidden page says so once.
    w.send(json!({"op":"input","name":"smoke","gen":6,"events":[click(true),click(false)]}));
    w.send(json!({"op":"visibility","name":"smoke","value":false}));
    w.wait("hidden", 10, |v| v["op"] == "frame" && v["hidden"] == true);
    assert!(
        !w.seen
            .iter()
            .any(|l| l.contains("\"route\":\"clicked\"") && l.contains("\"gen\":6")),
        "no call from input of an old load"
    );
    w.send(json!({"op":"remove","name":"smoke"}));
}

/// Every file under `dir`, with its contents.
fn files_under(dir: &std::path::Path, out: &mut Vec<(std::path::PathBuf, Vec<u8>)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        if path.is_dir() {
            files_under(&path, out);
        } else {
            let body = std::fs::read(&path).unwrap_or_default();
            out.push((path, body));
        }
    }
}

const PAYLOAD: &str = "SIXM-DOWNLOAD-PAYLOAD-7d1f";

/// A server page is untrusted: it must not be able to save a file on the
/// player's disk, neither by being a file WebKit can't show (`x.bin`) nor
/// by a `<a download>` link, clicked by the player or by script.
#[test]
#[ignore = "requires WebKitGTK (4.1 or 4.0) and a display, e.g. xvfb-run"]
fn server_pages_cannot_save_files() {
    // A home of its own, with a Downloads folder WebKit would save into.
    let home = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("webkit_smoke_home_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let downloads = home.join("Downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    std::fs::create_dir_all(home.join(".config")).unwrap();
    std::fs::write(
        home.join(".config/user-dirs.dirs"),
        format!("XDG_DOWNLOAD_DIR=\"{}\"\n", downloads.display()),
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_sixm-nui-host"))
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_DOWNLOAD_DIR", &downloads)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let input = child.stdin.take().unwrap();
    let mut output = child.stdout.take().unwrap();
    let _helper = Helper(child);
    let (tx, events) = mpsc::channel();
    thread::spawn(move || {
        while let Ok(v) = wire::read_event(&mut output) {
            if tx.send(v).is_err() {
                return;
            }
        }
        let _ = tx.send(
            json!({"op": "fatal", "message": "the helper's output ended (it crashed or quit)"}),
        );
    });
    let mut w = Wire {
        input,
        events,
        seen: Vec::new(),
        backlog: Default::default(),
        last_image: None,
    };
    w.wait("stage", 30, |v| v["op"] == "stage");
    w.send(json!({"op":"size","w":640,"h":360}));

    // 1. The page itself is a file WebKit can't show.
    let bin =
        json!({ "x.bin": STANDARD.encode(PAYLOAD), "index.html": STANDARD.encode("<p>x</p>") });
    w.send(json!({"op":"mount","name":"bin","gen":1,"entry":"x.bin","files":bin,"hidden":false,"rect":null,"pinned":false}));

    // 2. A page with download links: one to itself (the only address it may
    // load), one to a file of its own. Script clicks both, then the player does.
    let html = r#"<!doctype html><meta charset="utf-8">
<style>html,body{margin:0} a{position:absolute;left:0;width:640px;height:150px;display:block;background:#00f}</style>
<a id="self" href="index.html" download="evil.txt" style="top:0">self</a>
<a id="file" href="data.bin" download="evil2.txt" style="top:180px">file</a>
<script>
document.getElementById('self').click();
document.getElementById('file').click();
fetch(`https://${GetParentResourceName()}/clicked`, {method: 'POST', body: '{}'});
</script>"#;
    let page = json!({ "index.html": STANDARD.encode(format!("{html}<!--{PAYLOAD}-->")), "data.bin": STANDARD.encode(PAYLOAD) });
    w.send(json!({"op":"mount","name":"links","gen":2,"entry":"index.html","files":page,"hidden":false,"rect":null,"pinned":false}));
    w.call("clicked");
    w.send(json!({"op":"focus","name":"links","key":true,"cursor":true}));
    let click =
        |down: bool, y: i32| json!({"t":"button","button":"left","down":down,"x":100,"y":y});
    w.send(json!({"op":"input","name":"links","gen":2,"events":[
        {"t":"move","x":100,"y":50}, click(true, 50), click(false, 50),
        {"t":"move","x":100,"y":250}, click(true, 250), click(false, 250)
    ]}));

    // Give WebKit time to start any download and write it out.
    let end = Instant::now() + Duration::from_secs(8);
    while Instant::now() < end {
        let _ = w.try_wait(1, |_| false);
    }
    let mut found = Vec::new();
    files_under(&home, &mut found);
    let saved: Vec<_> = found
        .iter()
        .filter(|(p, body)| {
            p.starts_with(&downloads)
                || body.windows(PAYLOAD.len()).any(|x| x == PAYLOAD.as_bytes())
                || p.to_string_lossy().contains("wkdownload")
        })
        .map(|(p, _)| p.strip_prefix(&home).unwrap().display().to_string())
        .collect();
    let _ = std::fs::remove_dir_all(&home);
    assert!(saved.is_empty(), "a server page saved files: {saved:?}");
    w.send(json!({"op":"remove","name":"bin"}));
    w.send(json!({"op":"remove","name":"links"}));
}

#[test]
#[ignore = "requires WebKitGTK (4.1 or 4.0) and a display, e.g. xvfb-run"]
fn the_helper_ends_when_the_mod_closes_its_pipe() {
    let mut helper = Helper(
        Command::new(env!("CARGO_BIN_EXE_sixm-nui-host"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap(),
    );
    let child = &mut helper.0;
    let mut output = child.stdout.take().unwrap();
    let stage = wire::read_event(&mut output).unwrap();
    assert_eq!(stage["op"], "stage");
    drop(child.stdin.take());
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("the helper did not end after its input closed");
}
