//! Mod endpoint: an owned helper process renders the UI; no WebView/COM callbacks survive mod unload.
//! On Windows it is `sixm-nui-host.exe` (WebView2); on Linux the same
//! program built for Linux (WebKitGTK), started through PengVIn.
#[cfg(windows)]
#[path = "nui_composition.rs"]
mod composition;
/// The F7 single-window composition is WebView2's: none on Linux.
#[cfg(not(windows))]
mod composition {
    use serde_json::Value;
    use std::collections::BTreeMap;
    pub struct Pane {
        pub generation: u64,
    }
    // As the Windows one, which ends its composition as it drops.
    impl Drop for Pane {
        fn drop(&mut self) {}
    }
    impl Pane {
        pub fn enabled() -> bool {
            false
        }
        pub fn start(_: u64, _: &BTreeMap<String, Vec<u8>>) -> Result<Self, String> {
            Err("no composition on Linux".into())
        }
        pub fn send(&self, _: &Value) -> Result<(), String> {
            Err("no composition on Linux".into())
        }
        pub fn poll(&mut self) -> Result<Option<Value>, String> {
            Ok(None)
        }
    }
}
#[path = "../../../crates/sixm-nui-host/src/wire.rs"]
mod wire;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
use std::process::{Child, Command, Stdio};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::Path,
    sync::mpsc::{self, Receiver, SyncSender, TrySendError},
    thread::{self, JoinHandle},
};
pub(crate) use wire::STAGE_VIEW;

/// The helper process.
#[cfg(windows)]
struct Process(Child);

#[cfg(windows)]
impl Process {
    fn spawn(exe: &Path, shared: bool) -> Result<(Self, impl Write + Send + 'static, impl Read + Send + 'static), String> {
        let mut command = Command::new(exe);
        command
            .arg("--game-pid")
            .arg(std::process::id().to_string());
        if !shared {
            command.arg("--no-stage");
        }
        let mut child = command
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let out = child.stdout.take().expect("stdout piped");
        let input = child.stdin.take().expect("stdin piped");
        Ok((Self(child), input, out))
    }

    fn exited(&mut self) -> bool {
        self.0.try_wait().map_or(true, |s| s.is_some())
    }

    /// Ends it at once.
    fn end(&mut self, _threads: &[JoinHandle<()>]) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The helper process, started by PengVIn: its input is a pipe of ours,
/// its output and errors pipes PengVIn hands back.
#[cfg(target_os = "linux")]
struct Process {
    pid: u32,
    /// Its output ended: it is gone.
    gone: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(target_os = "linux")]
impl Process {
    fn spawn(exe: &Path, _shared: bool) -> Result<(Self, impl Write + Send + 'static, impl Read + Send + 'static), String> {
        use std::os::fd::{AsFd, FromRawFd, OwnedFd};
        let mut fds = [0; 2];
        // SAFETY: two descriptors written, ours from here.
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
            return Err(format!("no pipe for the NUI helper: {}", std::io::Error::last_os_error()));
        }
        let (theirs, ours) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        let path = exe.to_str().ok_or("the NUI helper's path is not UTF-8")?;
        let started = crate::pengvin::start_program(&[path], theirs.as_fd())?;
        drop(theirs);
        let gone = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let errors = started.errors;
        // What it says goes to the log (a missing library, a crash); read
        // to the end, so it never waits on a full pipe.
        let _ = thread::Builder::new().name("nui-errors".into()).spawn(move || {
            use std::io::BufRead;
            let mut said = 0;
            for line in std::io::BufReader::new(errors).lines().map_while(Result::ok) {
                if said < 40 {
                    said += 1;
                    crate::pengvin::log(&format!("nui helper: {}", line.chars().take(400).collect::<String>()));
                }
            }
        });
        let input = std::fs::File::from(ours);
        let output = Watched {
            inner: started.output,
            gone: gone.clone(),
        };
        Ok((Self { pid: started.pid, gone }, input, output))
    }

    fn exited(&mut self) -> bool {
        self.gone.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Its input closes as the writer ends, and it ends by itself; one that
    /// doesn't within a second is killed. A thread still waiting then is
    /// left: joining it could hold the game.
    fn end(&mut self, threads: &[JoinHandle<()>]) {
        let wait = |until: std::time::Instant| {
            while !threads.iter().all(JoinHandle::is_finished) && std::time::Instant::now() < until {
                thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        wait(std::time::Instant::now() + std::time::Duration::from_secs(1));
        if !threads.iter().all(JoinHandle::is_finished) && self.pid > 1 && !self.exited() {
            // SAFETY: a signal to the helper PengVIn started for us.
            unsafe { libc::kill(self.pid as i32, libc::SIGKILL) };
            wait(std::time::Instant::now() + std::time::Duration::from_secs(1));
        }
    }
}

/// The helper's output, which marks it gone at its end.
#[cfg(target_os = "linux")]
struct Watched {
    inner: std::fs::File,
    gone: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(target_os = "linux")]
impl Read for Watched {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let r = self.inner.read(buf);
        let interrupted = matches!(&r, Err(e) if e.kind() == std::io::ErrorKind::Interrupted);
        if !matches!(r, Ok(n) if n > 0) && !buf.is_empty() && !interrupted {
            self.gone.store(true, std::sync::atomic::Ordering::Release);
        }
        r
    }
}

/// Why the Linux helper cannot run here, once it said WebKitGTK is missing:
/// it is not started again.
#[cfg(target_os = "linux")]
static MISSING: std::sync::Mutex<Option<(String, bool)>> = std::sync::Mutex::new(None);
/// The marker the Linux helper puts before that message (`linux/ffi.rs`).
#[cfg(target_os = "linux")]
const MISSING_MARK: &str = "missing-webkitgtk: ";

#[cfg(target_os = "linux")]
pub fn engine_missing() -> Option<String> {
    MISSING.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|m| m.0.clone())
}

/// What to tell the player, the first time only.
#[cfg(target_os = "linux")]
pub fn missing_notice() -> Option<String> {
    let mut held = MISSING.lock().unwrap_or_else(|e| e.into_inner());
    let (message, told) = held.as_mut()?;
    (!std::mem::replace(told, true)).then(|| message.clone())
}

/// A `fatal` event's message, with the missing engine noted.
fn fatal_message(v: &Value) -> String {
    let message = v["message"].as_str().unwrap_or("Browser helper could not start");
    #[cfg(target_os = "linux")]
    if let Some(rest) = message.strip_prefix(MISSING_MARK) {
        let short = rest.split(" (").next().unwrap_or(rest).to_owned();
        let mut held = MISSING.lock().unwrap_or_else(|e| e.into_inner());
        if held.is_none() {
            *held = Some((short, false));
        }
        return rest.to_owned();
    }
    message.to_owned()
}

#[derive(Debug)]
pub enum Event {
    ReleaseFocus,
    /// The page holding the keys draws something, or nothing at all.
    Drawn {
        resource: String,
        generation: u64,
        drawn: bool,
    },
    Ready {
        resource: String,
        generation: u64,
        /// The helper captures the page and hands it input (see `nui_input`);
        /// `None` where the page is not the helper's.
        capture: Option<bool>,
    },
    Callback {
        resource: String,
        generation: u64,
        id: u64,
        route: String,
        data: Value,
    },
    Error {
        resource: String,
        generation: u64,
        message: String,
    },
    Exited {
        message: String,
    },
    /// The helper can take pages: in its shared view (`ok`), or else in a view each.
    Stage {
        ok: bool,
        message: String,
        capture: bool,
    },
}

pub struct Browser {
    child: Process,
    tx: Option<SyncSender<Value>>,
    rx: Receiver<Event>,
    threads: Vec<JoinHandle<()>>,
    exited: bool,
    comp: Option<composition::Pane>,
    try_comp: bool,
    comp_fallback: Option<Value>,
}
impl Browser {
    /// `shared`: resource pages in one shared view; else a view each, as before.
    pub fn start(exe: &Path, shared: bool) -> Result<Self, String> {
        if !exe.is_absolute() || !exe.is_file() {
            return Err("verified NUI helper missing".into());
        }
        let (child, mut input, mut out) = Process::spawn(exe, shared)?;
        let (tx, commands) = mpsc::sync_channel::<Value>(32);
        let (events, rx) = mpsc::sync_channel(128);
        let writer = thread::spawn(move || {
            while let Ok(v) = commands.recv() {
                if wire::write_frame(&mut input, &v, wire::MAX_FRAME).is_err() {
                    break;
                }
            }
        });
        let reader = thread::spawn(move || {
            while let Ok(v) = wire::read_event(&mut out) {
                let Some(kind) = v["op"].as_str() else {
                    continue;
                };
                let resource = v["name"].as_str().unwrap_or("").to_owned();
                let generation = v["gen"].as_u64().unwrap_or(0);
                let ev = match kind {
                    "fatal" => Event::Exited {
                        message: fatal_message(&v),
                    },
                    "release_focus" => Event::ReleaseFocus,
                    "stage" => {
                        crate::nui_frames::stage(v["ok"] == true, generation);
                        Event::Stage {
                            ok: v["ok"] == true,
                            message: v["message"]
                                .as_str()
                                .unwrap_or("")
                                .chars()
                                .take(200)
                                .collect(),
                            capture: v["capture"] == true,
                        }
                    }
                    "frame" => {
                        if v["hidden"] == true {
                            crate::nui_frames::hidden(&resource, generation);
                        } else if let Some(png) = v["png"].as_str()
                            && let Ok(bytes) = STANDARD.decode(png)
                        {
                            let at = |i: usize| v["at"][i].as_i64().unwrap_or(0) as i32;
                            crate::nui_frames::put(&resource, generation, (at(0), at(1)), &bytes);
                        }
                        continue;
                    }
                    "drawn" => Event::Drawn {
                        resource,
                        generation,
                        drawn: v["drawn"] != false,
                    },
                    "ready" => Event::Ready {
                        resource,
                        generation,
                        capture: capture_of(&v),
                    },
                    "call" => {
                        let (Some(id), Some(route)) = (v["id"].as_u64(), v["route"].as_str())
                        else {
                            continue;
                        };
                        if !wire::route_ok(route) {
                            continue;
                        }
                        Event::Callback {
                            resource,
                            generation,
                            id,
                            route: route.to_owned(),
                            data: v["data"].clone(),
                        }
                    }
                    "error" => Event::Error {
                        resource,
                        generation,
                        message: v["message"].as_str().unwrap_or("browser error").to_owned(),
                    },
                    _ => continue,
                };
                if events.send(ev).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            tx: Some(tx),
            rx,
            threads: vec![writer, reader],
            exited: false,
            comp: None,
            try_comp: composition::Pane::enabled(),
            comp_fallback: None,
        })
    }
    fn send(&self, v: Value) -> Result<(), String> {
        if let Some(comp) = self.comp.as_ref() {
            if v["name"] == crate::directory::OWNER {
                return comp.send(&v);
            }
            if v["op"] == "suspend" {
                comp.send(&v)?;
            }
        }
        self.send_helper(v)
    }
    fn send_helper(&self, v: Value) -> Result<(), String> {
        self.tx
            .as_ref()
            .ok_or("browser closed")?
            .try_send(v)
            .map_err(|e| match e {
                TrySendError::Full(_) => "browser queue full".into(),
                _ => "browser closed".into(),
            })
    }
    /// Loads a page: system panes in a view of their own, resource pages in the
    /// helper's shared view, shown or hidden and placed as last asked.
    #[allow(clippy::too_many_arguments)]
    pub fn mount(
        &mut self,
        name: &str,
        generation: u64,
        entry: &str,
        files: &BTreeMap<String, Vec<u8>>,
        visible: bool,
        rect: Option<[f64; 4]>,
        pinned: bool,
        net: Vec<String>,
    ) -> Result<(), String> {
        if !wire::name_ok(name)
            || !wire::path_ok(entry)
            || !files.contains_key(entry)
            || files.len() > 512
            || files.keys().any(|k| !wire::path_ok(k))
            || files.values().map(Vec::len).sum::<usize>() > 8 * 1024 * 1024
        {
            return Err("invalid or oversized NUI asset bundle".into());
        }
        crate::nui_frames::mounted(name, generation);
        if name == crate::directory::OWNER && self.try_comp {
            self.try_comp = false;
            if let Ok(pane) = composition::Pane::start(generation, files) {
                self.comp = Some(pane);
            }
        }
        let files = files
            .iter()
            .map(|(k, v)| (k.clone(), STANDARD.encode(v)))
            .collect::<BTreeMap<_, _>>();
        let hidden = !visible || matches!(name, crate::directory::OWNER | "sixm-system-console");
        let mut mount = json!({"op":"mount","name":name,"hidden":hidden,"gen":generation,"entry":entry,
            "files":files,"rect":rect,"pinned":pinned});
        // A page for the game's phone screen: a view of its own, off screen, captured.
        if let Some((w, h)) = crate::nui_frames::capture_of(name) {
            mount["capture"] = json!([w, h]);
        }
        // Only the player-owned approval module can populate this list. The
        // policy marker makes a new helper reject legacy server grants while
        // an older bundled helper safely receives only this approved subset.
        if !net.is_empty() {
            mount["net_policy"] = json!("local-v1");
            mount["net"] = json!(net);
        }
        if name == crate::directory::OWNER && self.comp.is_some() {
            self.comp_fallback = Some(mount);
            Ok(())
        } else {
            self.send_helper(mount)
        }
    }
    pub fn remove(&mut self, name: &str) -> Result<(), String> {
        if name == crate::directory::OWNER && self.comp.take().is_some() {
            self.comp_fallback = None;
            return Ok(());
        }
        crate::nui_frames::forget(name);
        self.send(json!({"op":"remove","name":name}))
    }
    pub fn message(&self, name: &str, data: &Value) -> Result<(), String> {
        if data.to_string().len() > 32768 {
            return Err("message too large".into());
        }
        self.send(json!({"op":"msg","name":name,"data":data}))
    }
    /// Input for a captured view (`name` is a page's or the stage's).
    pub fn input(
        &self,
        name: &str,
        generation: u64,
        events: &[crate::nui_input::InputEvent],
    ) -> Result<(), String> {
        let events: Vec<Value> = events.iter().map(|e| e.to_value()).collect();
        self.send(json!({"op":"input","name":name,"gen":generation,"events":events}))
    }
    pub fn focus(&self, name: &str, keyboard: bool, cursor: bool) -> Result<(), String> {
        self.send(json!({"op":"focus","name":name,"key":keyboard,"cursor":cursor}))
    }
    pub fn visibility(&self, name: &str, visible: bool) -> Result<(), String> {
        self.send(json!({"op":"visibility","name":name,"value":visible}))
    }
    pub fn rect(&self, name: &str, value: Option<[f64; 4]>, pinned: bool) -> Result<(), String> {
        self.send(json!({"op":"rect","name":name,"value":value,"pinned":pinned}))
    }
    /// Linux: the game's frame, which the helper's pages fill.
    #[cfg(target_os = "linux")]
    pub fn size(&self, (w, h): (u32, u32)) -> Result<(), String> {
        self.send(json!({"op":"size","w":w,"h":h}))
    }
    pub fn suspend(&self, value: bool) -> Result<(), String> {
        self.send(json!({"op":"suspend","value":value}))
    }
    /// sixm's own boxes take the typing (see `nui::set_typing`); older
    /// helpers ignore it.
    pub fn typing(&self, value: bool) -> Result<(), String> {
        self.send_helper(json!({"op":"typing","value":value}))
    }
    pub fn reply(&self, name: &str, generation: u64, id: u64, data: &Value) -> Result<(), String> {
        if data.to_string().len() > 32768 {
            return Err("reply too large".into());
        }
        self.send(json!({"op":"reply","name":name,"gen":generation,"id":id,"data":data}))
    }
    fn comp_error(&mut self, resource: String, generation: u64, message: String) -> Option<Event> {
        if let Some(mount) = self.comp_fallback.take() {
            drop(self.comp.take());
            if self.send_helper(mount).is_ok() {
                return None;
            }
        }
        Some(Event::Error {
            resource,
            generation,
            message,
        })
    }
    pub fn directory_is_composed(&self) -> bool {
        self.comp.is_some() && self.comp_fallback.is_none()
    }
    pub fn poll(&mut self) -> Option<Event> {
        if let Some(pane) = self.comp.as_mut() {
            let generation = pane.generation;
            let resource = crate::directory::OWNER.to_owned();
            match pane.poll() {
                Ok(Some(v)) => match v["op"].as_str() {
                    Some("ready") => {
                        self.comp_fallback = None;
                        return Some(Event::Ready {
                            resource,
                            generation,
                            capture: None,
                        });
                    }
                    Some("call") => {
                        if let (Some(id), Some(route)) = (v["id"].as_u64(), v["route"].as_str()) {
                            return Some(Event::Callback {
                                resource,
                                generation,
                                id,
                                route: route.to_owned(),
                                data: v["data"].clone(),
                            });
                        }
                    }
                    Some("error") => {
                        let message = v["message"]
                            .as_str()
                            .unwrap_or("Composition browser failed")
                            .to_owned();
                        return self.comp_error(resource, generation, message);
                    }
                    _ => {}
                },
                Err(message) => return self.comp_error(resource, generation, message),
                _ => {}
            }
        }
        if let Ok(ev) = self.rx.try_recv() {
            return Some(ev);
        }
        if !self.exited && self.child.exited() {
            self.exited = true;
            return Some(Event::Exited {
                message: "NUI browser host exited".into(),
            });
        }
        None
    }
}
impl Drop for Browser {
    fn drop(&mut self) {
        crate::nui_frames::clear();
        drop(self.comp.take());
        let _ = self.tx.take();
        let (_, discard) = mpsc::sync_channel(1);
        drop(std::mem::replace(&mut self.rx, discard));
        self.child.end(&self.threads);
        for th in self.threads.drain(..) {
            // On Linux a thread still stuck on a helper that would not end is left.
            if cfg!(windows) || th.is_finished() {
                let _ = th.join();
            }
        }
    }
}

/// Whether the helper captures, where an event says so: a page in the shared
/// view says nothing of it, the shared view itself does.
fn capture_of(v: &Value) -> Option<bool> {
    v["capture"].as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ready_page_says_nothing_of_capture_unless_it_does() {
        assert_eq!(capture_of(&json!({"op":"ready","name":"chat","gen":1})), None);
        assert_eq!(capture_of(&json!({"op":"ready","capture":true})), Some(true));
        assert_eq!(capture_of(&json!({"op":"ready","capture":false})), Some(false));
    }
}
