//! The browser helper on Linux (PengVIn): the same wire as on Windows, with
//! WebKitGTK in place of WebView2.
//!
//! Every page is a WebKitGTK view in a GTK offscreen window of the game's
//! size (or its rect's), never on screen. As on Windows under Wine
//! (`capture.rs`) its pixels are captured, as often as `pace.rs` says, and
//! sent to the mod as PNG `frame` events, which it draws with its own menus;
//! the player's input comes back as `input` events and is handed to the view
//! as GDK events (`translate.rs`). The page's files are served from memory
//! under its own `sixmnui://` origin; a page has no network (a proxy that
//! isn't there and the same content security policy as on Windows), and
//! talks to the mod only through the bridge (`bridge.js`, unchanged), whose
//! `window.ipc` is a WebKit script message handler here.
//!
//! The libraries are opened at run time (`ffi.rs`): without WebKitGTK the
//! helper says which package to install and ends.

mod ffi;
pub mod translate;

use crate::{input::InputEvent, pace::Pace, wire};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ffi::{Api, Ptr, cstr, text};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    ffi::{c_char, c_int},
    fs::File,
    hash::{DefaultHasher, Hash, Hasher},
    io::Write,
    os::fd::FromRawFd,
    ptr::{null, null_mut},
    rc::Rc,
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};
use translate::{Gdk, Translator};

const SCHEME: &str = "sixmnui";
/// The frame size until the mod says the game's.
const DEFAULT_FRAME: (u32, u32) = (1920, 1080);
/// Images queued for the mod and not yet written: as on Windows, a queue
/// full of images must not hold up a page's "close".
static FRAMES_QUEUED: AtomicUsize = AtomicUsize::new(0);
const FRAMES_AHEAD: usize = 2;
static API: OnceLock<&'static Api> = OnceLock::new();

fn api() -> &'static Api {
    API.get().expect("WebKitGTK is open")
}

/// What a page's files are served with: the Windows helper's policy, with
/// the page's own origin named where it says `'self'` (WebKit does not take
/// a custom scheme's page for `'self'`).
fn page_csp(host: &str) -> String {
    "default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; media-src 'self'; connect-src 'self'; object-src 'none'; frame-src 'none'; worker-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; sandbox allow-scripts allow-same-origin allow-forms"
        .replace("'self'", &format!("'self' {SCHEME}://{host}"))
}

fn mime(path: &str) -> &'static str {
    match path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "application/javascript",
        "css" => "text/css",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "txt" => "text/plain; charset=utf-8",
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

/// One page's files, served at `sixmnui://<host>/`.
struct Site {
    files: BTreeMap<String, Vec<u8>>,
}

/// What GTK's callbacks saw, handled by the loop (never inside a callback).
enum Signal {
    Loaded(Tag),
    Failed(Tag, String),
    Crashed(Tag),
    Call(Tag, String),
    Shot(Tag, Option<(usize, usize, Vec<u8>)>),
}

/// Which load of which page a callback is about.
#[derive(Clone)]
struct Tag {
    name: String,
    generation: u64,
    url: String,
}

thread_local! {
    static SIGNALS: RefCell<VecDeque<Signal>> = const { RefCell::new(VecDeque::new()) };
    static SITES: RefCell<BTreeMap<String, Rc<Site>>> = const { RefCell::new(BTreeMap::new()) };
}

fn signal(s: Signal) {
    SIGNALS.with(|q| {
        let mut q = q.borrow_mut();
        if q.len() < 1024 {
            q.push_back(s);
        }
    });
}

/// The helper's own clock, for GDK's event times.
fn now_ms() -> u32 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u32
}

// ---- GTK callbacks ----------------------------------------------------

unsafe fn tag<'a>(p: Ptr) -> &'a Tag {
    unsafe { &*(p as *const Tag) }
}

unsafe extern "C" fn free_tag(data: Ptr, _: Ptr) {
    drop(unsafe { Box::from_raw(data as *mut Tag) });
}

unsafe extern "C" fn on_load_changed(_: Ptr, event: c_int, data: Ptr) {
    // WEBKIT_LOAD_FINISHED
    if event == 3 {
        signal(Signal::Loaded(unsafe { tag(data) }.clone()));
    }
}

unsafe extern "C" fn on_load_failed(
    _: Ptr,
    _: c_int,
    uri: *const c_char,
    error: Ptr,
    data: Ptr,
) -> c_int {
    let t = unsafe { tag(data) };
    if unsafe { text(uri) } == Some(t.url.as_str()) {
        // GError: domain, code, then the message.
        let message = (!error.is_null())
            .then(|| unsafe { text(*(error as *const *const c_char).byte_add(8)) })
            .flatten()
            .unwrap_or("load failed");
        signal(Signal::Failed(
            t.clone(),
            message.chars().take(200).collect(),
        ));
    }
    0
}

unsafe extern "C" fn on_crashed(_: Ptr, _: c_int, data: Ptr) {
    signal(Signal::Crashed(unsafe { tag(data) }.clone()));
}

/// The page itself loads, and nothing else: no other address, no new window,
/// and nothing WebKit can't show (it would save that as a download).
unsafe extern "C" fn on_decide(_: Ptr, decision: Ptr, kind: c_int, data: Ptr) -> c_int {
    let a = api();
    // WEBKIT_POLICY_DECISION_TYPE_RESPONSE
    if kind == 2 {
        unsafe {
            if (a.webkit_response_policy_decision_is_mime_type_supported)(decision) == 0 {
                (a.webkit_policy_decision_ignore)(decision);
                return 1;
            }
        }
        return 0;
    }
    let t = unsafe { tag(data) };
    let uri = unsafe {
        let action = (a.webkit_navigation_policy_decision_get_navigation_action)(decision);
        let request = (a.webkit_navigation_action_get_request)(action);
        text((a.webkit_uri_request_get_uri)(request)).unwrap_or("")
    };
    unsafe {
        if kind == 0 && uri == t.url {
            (a.webkit_policy_decision_use)(decision)
        } else {
            (a.webkit_policy_decision_ignore)(decision)
        }
    }
    1
}

/// Server pages never save files on the player's disk (the Windows helper
/// turns every download away too): a download is cancelled the moment it
/// starts, before WebKit picks where it would go.
unsafe extern "C" fn on_download(_: Ptr, download: Ptr, _: Ptr) {
    let a = api();
    unsafe {
        // And if WebKit still asks where to put it: nowhere. Answering TRUE
        // without a destination stops its default (the Downloads folder).
        (a.g_signal_connect_data)(
            download,
            c"decide-destination".as_ptr(),
            on_download_destination as Ptr,
            null_mut(),
            null_mut(),
            0,
        );
        (a.webkit_download_cancel)(download);
    }
    eprintln!("sixm-nui-host: a page tried to download a file; refused");
}

unsafe extern "C" fn on_download_destination(download: Ptr, _: *const c_char, _: Ptr) -> c_int {
    unsafe { (api().webkit_download_cancel)(download) };
    1
}

unsafe extern "C" fn on_permission(_: Ptr, request: Ptr, _: Ptr) -> c_int {
    unsafe { (api().webkit_permission_request_deny)(request) };
    1
}

unsafe extern "C" fn on_context_menu(_: Ptr, _: Ptr, _: Ptr, _: Ptr, _: Ptr) -> c_int {
    1
}

unsafe extern "C" fn on_message(_: Ptr, result: Ptr, data: Ptr) {
    let a = api();
    unsafe {
        let value = (a.webkit_javascript_result_get_js_value)(result);
        if value.is_null() || (a.jsc_value_is_string)(value) == 0 {
            return;
        }
        let s = (a.jsc_value_to_string)(value);
        if let Some(body) = text(s)
            && body.len() <= 36 * 1024
        {
            signal(Signal::Call(tag(data).clone(), body.to_owned()));
        }
        (a.g_free)(s.cast());
    }
}

unsafe extern "C" fn on_snapshot(view: Ptr, result: Ptr, data: Ptr) {
    let t = unsafe { Box::from_raw(data as *mut Tag) };
    let a = api();
    let mut error = null_mut();
    let surface = unsafe { (a.webkit_web_view_get_snapshot_finish)(view, result, &mut error) };
    if !error.is_null() {
        unsafe { (a.g_error_free)(error) };
    }
    let image = (!surface.is_null()).then(|| unsafe {
        (a.cairo_surface_flush)(surface);
        // An image surface (0) in ARGB32 (0).
        let image = if (a.cairo_surface_get_type)(surface) == 0
            && (a.cairo_image_surface_get_format)(surface) == 0
        {
            let (w, h, stride) = (
                (a.cairo_image_surface_get_width)(surface).max(0) as usize,
                (a.cairo_image_surface_get_height)(surface).max(0) as usize,
                (a.cairo_image_surface_get_stride)(surface).max(0) as usize,
            );
            let bytes = (a.cairo_image_surface_get_data)(surface);
            (!bytes.is_null() && w > 0 && h > 0)
                .then(|| std::slice::from_raw_parts(bytes, stride * h))
                .and_then(|src| translate::straight_rgba(src, w, h, stride))
                .map(|rgba| (w, h, rgba))
        } else {
            None
        };
        (a.cairo_surface_destroy)(surface);
        image
    });
    signal(Signal::Shot(*t, image.flatten()));
}

/// A page's files, from memory; anything else is not found.
unsafe extern "C" fn on_scheme(request: Ptr, _: Ptr) {
    let a = api();
    let uri = unsafe { text((a.webkit_uri_scheme_request_get_uri)(request)) }.unwrap_or("");
    let rest = uri.strip_prefix("sixmnui://").unwrap_or("");
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let site = SITES.with(|s| s.borrow().get(host).cloned());
    let body: Option<&[u8]> = match &site {
        Some(_) if !wire::path_ok(path) => None,
        Some(_) if path == wire::JQUERY => Some(include_bytes!("../jquery-3.6.0.min.js")),
        Some(s) => s.files.get(path).map(Vec::as_slice),
        None => None,
    };
    unsafe { respond(request, body, mime(path), &page_csp(host)) };
}

unsafe fn respond(request: Ptr, body: Option<&[u8]>, mime: &str, csp: &str) {
    let a = api();
    let bytes = body.unwrap_or_default();
    unsafe {
        let gbytes = (a.g_bytes_new)(bytes.as_ptr().cast(), bytes.len());
        let stream = (a.g_memory_input_stream_new_from_bytes)(gbytes);
        (a.g_bytes_unref)(gbytes);
        let mime_text = mime;
        let mime = cstr(mime);
        let o = &a.opt;
        if let (Some(new), Some(status), Some(kind), Some(headers), Some(finish)) = (
            o.webkit_uri_scheme_response_new,
            o.webkit_uri_scheme_response_set_status,
            o.webkit_uri_scheme_response_set_content_type,
            o.webkit_uri_scheme_response_set_http_headers,
            o.webkit_uri_scheme_request_finish_with_response,
        ) {
            let response = new(stream, bytes.len() as i64);
            status(response, if body.is_some() { 200 } else { 404 }, null());
            kind(response, mime.as_ptr());
            // SOUP_MESSAGE_HEADERS_RESPONSE
            // The headers replace the response's own: its type goes in them too,
            // or `nosniff` turns the page's scripts and style sheets away.
            let h = (a.soup_message_headers_new)(1);
            for (k, v) in [
                ("Content-Type", mime_text),
                ("Content-Security-Policy", csp),
                ("Cache-Control", "no-store"),
                ("X-Content-Type-Options", "nosniff"),
                ("Referrer-Policy", "no-referrer"),
                (
                    "Permissions-Policy",
                    "camera=(), microphone=(), geolocation=(), display-capture=(), clipboard-read=(), clipboard-write=(), usb=(), serial=()",
                ),
            ] {
                (a.soup_message_headers_append)(h, cstr(k).as_ptr(), cstr(v).as_ptr());
            }
            headers(response, h);
            finish(request, response);
            (a.g_object_unref)(response);
        } else {
            (a.webkit_uri_scheme_request_finish)(
                request,
                stream,
                bytes.len() as i64,
                mime.as_ptr(),
            );
        }
        (a.g_object_unref)(stream);
    }
}

fn connect(instance: Ptr, name: &str, handler: Ptr, t: &Tag) {
    let a = api();
    let data = Box::into_raw(Box::new(t.clone()));
    unsafe {
        (a.g_signal_connect_data)(
            instance,
            cstr(name).as_ptr(),
            handler,
            data.cast(),
            free_tag as Ptr,
            0,
        );
    }
}

// ---- Pages ------------------------------------------------------------

struct Page {
    window: Ptr,
    view: Ptr,
    host: String,
    tag: Tag,
    ready: bool,
    visible: bool,
    rect: Option<[f64; 4]>,
    keyboard: bool,
    cursor: bool,
    /// The view has GTK's focus (it takes the player's input).
    focused: bool,
    at: (i32, i32),
    size: (i32, i32),
    pace: Pace,
    busy: bool,
    sent: Option<u64>,
    hidden_sent: bool,
    input: Translator,
}

impl Page {
    fn run(&self, js: &str) {
        let a = api();
        unsafe {
            (a.webkit_web_view_run_javascript)(
                self.view,
                cstr(js).as_ptr(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        }
    }

    fn place(&mut self, frame: (u32, u32)) {
        let (at, size) = translate::place(self.rect, frame);
        self.at = at;
        if size != self.size {
            self.size = size;
            let a = api();
            unsafe {
                (a.gtk_widget_set_size_request)(self.view, size.0, size.1);
                (a.gtk_window_resize)(self.window, size.0, size.1);
                (a.webkit_web_view_set_zoom_level)(
                    self.view,
                    translate::menu_zoom(&self.tag.name, frame.1),
                );
            }
            self.pace.input(Instant::now());
        }
    }
}

/// A mount's checked name, generation, entry and files (FiveM addresses made local).
fn bundle(v: &Value) -> Result<(String, u64, String, BTreeMap<String, Vec<u8>>), String> {
    let name = v["name"].as_str().ok_or("name")?.to_owned();
    let generation = v["gen"].as_u64().ok_or("gen")?;
    let entry = v["entry"].as_str().ok_or("entry")?;
    let map = v["files"].as_object().ok_or("missing files")?;
    if !wire::name_ok(&name) || !wire::path_ok(entry) || !map.contains_key(entry) || map.len() > 512
    {
        return Err("invalid or missing NUI page".into());
    }
    let mut size = 0;
    let mut files = BTreeMap::new();
    for (k, b) in map {
        if !wire::path_ok(k) {
            return Err("invalid asset path".into());
        }
        let bytes = STANDARD
            .decode(b.as_str().ok_or("invalid file")?)
            .map_err(|_| "invalid base64")?;
        size += bytes.len();
        if size > 8 * 1024 * 1024 {
            return Err("assets too large".into());
        }
        files.insert(k.clone(), wire::local_addresses(&name, k, bytes));
    }
    Ok((name, generation, entry.to_owned(), files))
}

/// The bridge with its `window.ipc` (WebView2's) made WebKit's script
/// message handler, and the page's origin its own (`location.origin`).
fn bootstrap(name: &str) -> String {
    let ipc = "Object.defineProperty(window,'ipc',{value:Object.freeze({postMessage:(s)=>window.webkit.messageHandlers.sixm.postMessage(String(s))})});\n";
    format!(
        "{ipc}{}",
        include_str!("../bridge.js")
            .replace("__RESOURCE_NAME__", &json!(name).to_string())
            .replace("__RESOURCE_ORIGIN__", "location.origin")
    )
}

struct Helper {
    web: Ptr,
    pages: BTreeMap<String, Page>,
    frame: (u32, u32),
    focus: String,
    suspended: bool,
    epoch: u64,
    ev: SyncSender<Value>,
    pointer: Ptr,
    keyboard: Ptr,
}

impl Helper {
    fn send(&self, v: Value) {
        let _ = self.ev.try_send(v);
    }

    fn mount(&mut self, v: &Value) -> Result<(), String> {
        let (name, generation, entry, files) = bundle(v)?;
        self.remove(&name);
        self.epoch += 1;
        let host = format!("r{}-{}", std::process::id(), self.epoch);
        let url = format!("{SCHEME}://{host}/{entry}");
        SITES.with(|s| s.borrow_mut().insert(host.clone(), Rc::new(Site { files })));
        let t = Tag {
            name: name.clone(),
            generation,
            url: url.clone(),
        };
        let a = api();
        let (window, view) = unsafe {
            let ucm = (a.webkit_user_content_manager_new)();
            (a.webkit_user_content_manager_register_script_message_handler)(ucm, c"sixm".as_ptr());
            connect(ucm, "script-message-received::sixm", on_message as Ptr, &t);
            let script = cstr(&bootstrap(&name));
            // Top frame only, at document start: before the page's own scripts.
            let user = (a.webkit_user_script_new)(script.as_ptr(), 1, 0, null(), null());
            (a.webkit_user_content_manager_add_script)(ucm, user);
            (a.webkit_user_script_unref)(user);
            let view = (a.g_object_new)(
                (a.webkit_web_view_get_type)(),
                c"web-context".as_ptr(),
                self.web,
                c"user-content-manager".as_ptr(),
                ucm,
                null::<c_char>(),
            );
            (a.g_object_unref)(ucm);
            if view.is_null() {
                return Err("WebKitGTK could not make a view".into());
            }
            let settings = (a.webkit_web_view_get_settings)(view);
            (a.webkit_settings_set_enable_developer_extras)(settings, 0);
            (a.webkit_settings_set_javascript_can_open_windows_automatically)(settings, 0);
            // SIXM_NUI_DEBUG=1: the pages' console in the helper's errors (the log).
            let console = std::env::var_os("SIXM_NUI_DEBUG").is_some_and(|v| v == "1");
            (a.webkit_settings_set_enable_write_console_messages_to_stdout)(
                settings,
                c_int::from(console),
            );
            if let Some(policy) = a.opt.webkit_settings_set_hardware_acceleration_policy {
                // WEBKIT_HARDWARE_ACCELERATION_POLICY_NEVER
                policy(settings, 2);
            }
            (a.webkit_web_view_set_background_color)(view, &[0.0, 0.0, 0.0, 0.0]);
            connect(view, "load-changed", on_load_changed as Ptr, &t);
            connect(view, "load-failed", on_load_failed as Ptr, &t);
            connect(view, "web-process-terminated", on_crashed as Ptr, &t);
            connect(view, "decide-policy", on_decide as Ptr, &t);
            connect(view, "permission-request", on_permission as Ptr, &t);
            connect(view, "context-menu", on_context_menu as Ptr, &t);
            let window = (a.gtk_offscreen_window_new)();
            (a.gtk_container_add)(window, view);
            (window, view)
        };
        let mut page = Page {
            window,
            view,
            host,
            tag: t,
            ready: false,
            visible: v["hidden"] != true,
            rect: rect_of(&v["rect"]),
            keyboard: false,
            cursor: false,
            focused: false,
            at: (0, 0),
            size: (0, 0),
            pace: Pace::default(),
            busy: false,
            sent: None,
            hidden_sent: false,
            input: Translator::default(),
        };
        page.place(self.frame);
        unsafe {
            (a.gtk_widget_show_all)(window);
            (a.webkit_web_view_load_uri)(view, cstr(&url).as_ptr());
        }
        self.pages.insert(name, page);
        Ok(())
    }

    fn remove(&mut self, name: &str) {
        if let Some(mut page) = self.pages.remove(name) {
            if self.focus == name {
                self.focus.clear();
            }
            let release = page.input.release_all();
            self.dispatch(&page, &release);
            SITES.with(|s| s.borrow_mut().remove(&page.host));
            unsafe { (api().gtk_widget_destroy)(page.window) };
        }
    }

    /// GDK events for a page's view, as if the player worked it.
    fn dispatch(&self, page: &Page, events: &[Gdk]) {
        let a = api();
        let window = unsafe { (a.gtk_widget_get_window)(page.view) };
        if window.is_null() {
            return;
        }
        for g in events {
            unsafe {
                let (kind, device) = match g {
                    Gdk::Motion { .. } => (3, self.pointer),
                    Gdk::Button { press: true, .. } => (4, self.pointer),
                    Gdk::Button { press: false, .. } => (7, self.pointer),
                    Gdk::Key { press: true, .. } => (8, self.keyboard),
                    Gdk::Key { press: false, .. } => (9, self.keyboard),
                    Gdk::Scroll { .. } => (31, self.pointer),
                };
                let e = (a.gdk_event_new)(kind);
                if e.is_null() {
                    continue;
                }
                let at = |offset: usize| (e as *mut u8).add(offset);
                at(8).cast::<Ptr>().write((a.g_object_ref)(window));
                at(20).cast::<u32>().write(now_ms());
                match g {
                    Gdk::Motion { x, y, state } => {
                        at(24).cast::<f64>().write(*x);
                        at(32).cast::<f64>().write(*y);
                        at(48).cast::<u32>().write(*state);
                        at(56).cast::<Ptr>().write(device);
                        at(64).cast::<f64>().write(*x);
                        at(72).cast::<f64>().write(*y);
                    }
                    Gdk::Button {
                        button,
                        x,
                        y,
                        state,
                        ..
                    } => {
                        // A release with no place of its own goes where the pointer is.
                        at(24).cast::<f64>().write(x.max(0.0));
                        at(32).cast::<f64>().write(y.max(0.0));
                        at(48).cast::<u32>().write(*state);
                        at(52).cast::<u32>().write(*button);
                        at(56).cast::<Ptr>().write(device);
                        at(64).cast::<f64>().write(x.max(0.0));
                        at(72).cast::<f64>().write(y.max(0.0));
                    }
                    Gdk::Scroll {
                        direction,
                        x,
                        y,
                        state,
                    } => {
                        at(24).cast::<f64>().write(*x);
                        at(32).cast::<f64>().write(*y);
                        at(40).cast::<u32>().write(*state);
                        at(44).cast::<i32>().write(*direction);
                        at(48).cast::<Ptr>().write(device);
                        at(56).cast::<f64>().write(*x);
                        at(64).cast::<f64>().write(*y);
                    }
                    Gdk::Key {
                        keyval,
                        keycode,
                        state,
                        text: typed,
                        modifier,
                        ..
                    } => {
                        let s = cstr(typed.as_deref().unwrap_or(""));
                        at(24).cast::<u32>().write(*state);
                        at(28).cast::<u32>().write(*keyval);
                        at(32).cast::<i32>().write(s.as_bytes().len() as i32);
                        at(40).cast::<*mut c_char>().write((a.g_strdup)(s.as_ptr()));
                        at(48).cast::<u16>().write(*keycode);
                        at(52).cast::<u32>().write(u32::from(*modifier));
                    }
                }
                if !device.is_null() {
                    (a.gdk_event_set_device)(e, device);
                    if let Some(source) = a.opt.gdk_event_set_source_device {
                        source(e, device);
                    }
                }
                (a.gtk_main_do_event)(e);
                (a.gdk_event_free)(e);
            }
        }
    }

    /// GTK's focus for the view of the page that has the input, so it shows
    /// a caret and `document.hasFocus()`; the others let go of what they hold.
    fn apply_focus(&mut self) {
        let names: Vec<String> = self.pages.keys().cloned().collect();
        for name in names {
            let page = &self.pages[&name];
            let want = name == self.focus
                && page.visible
                && !self.suspended
                && page.ready
                && (page.keyboard || page.cursor);
            if want == page.focused {
                continue;
            }
            let release = if want {
                Vec::new()
            } else {
                self.pages.get_mut(&name).unwrap().input.release_all()
            };
            let page = &self.pages[&name];
            self.dispatch(page, &release);
            let a = api();
            unsafe {
                if want {
                    (a.gtk_widget_grab_focus)(page.view);
                }
                let gdk = (a.gtk_widget_get_window)(page.window);
                let e = (a.gdk_event_new)(12);
                if !gdk.is_null() && !e.is_null() {
                    (e as *mut u8)
                        .add(8)
                        .cast::<Ptr>()
                        .write((a.g_object_ref)(gdk));
                    (e as *mut u8).add(16).cast::<i8>().write(1);
                    (e as *mut u8).add(18).cast::<i16>().write(i16::from(want));
                    (a.gtk_widget_send_focus_change)(page.window, e);
                }
                if !e.is_null() {
                    (a.gdk_event_free)(e);
                }
            }
            self.pages.get_mut(&name).unwrap().focused = want;
        }
    }

    fn command(&mut self, v: Value) {
        let n = v["name"].as_str().unwrap_or("").to_owned();
        match v["op"].as_str().unwrap_or("") {
            "mount" => {
                if let Err(e) = self.mount(&v) {
                    self.send(json!({"op":"error","name":n,"gen":v["gen"],"message":e}));
                }
            }
            "remove" => self.remove(&n),
            "msg" => {
                if let Some(p) = self.pages.get(&n) {
                    p.run(&format!(
                        "window.dispatchEvent(new MessageEvent('message',{{data:{}}}));",
                        v["data"]
                    ));
                }
            }
            "reply" => {
                if let (Some(generation), Some(id)) = (v["gen"].as_u64(), v["id"].as_u64())
                    && let Some(p) = self
                        .pages
                        .get(&n)
                        .filter(|p| p.tag.generation == generation)
                {
                    p.run(&format!("window.__sixmReply?.({id},{});", v["data"]));
                }
            }
            "focus" => {
                if let Some(p) = self.pages.get_mut(&n) {
                    (p.keyboard, p.cursor) = (v["key"] == true, v["cursor"] == true);
                    if p.keyboard || p.cursor {
                        self.focus = n;
                    } else if self.focus == n {
                        self.focus.clear();
                    }
                }
            }
            "visibility" => {
                if let Some(p) = self.pages.get_mut(&n) {
                    p.visible = v["value"] == true;
                    p.pace.input(Instant::now());
                }
            }
            "rect" => {
                let frame = self.frame;
                if let Some(p) = self.pages.get_mut(&n) {
                    p.rect = rect_of(&v["value"]);
                    p.place(frame);
                }
            }
            "suspend" => self.suspended = v["value"] == true,
            // Linux only: the game's frame, which the pages fill.
            "size" => {
                let (Some(w), Some(h)) = (v["w"].as_u64(), v["h"].as_u64()) else {
                    return;
                };
                let frame = ((w as u32).clamp(1, 8192), (h as u32).clamp(1, 8192));
                if frame != self.frame {
                    self.frame = frame;
                    for p in self.pages.values_mut() {
                        p.place(frame);
                    }
                }
            }
            "input" => {
                let generation = v["gen"].as_u64().unwrap_or(0);
                self.apply_focus();
                let Some(p) = self.pages.get_mut(&n) else {
                    return;
                };
                if n != self.focus || p.tag.generation != generation || !p.focused {
                    return;
                }
                let events: Vec<InputEvent> = v["events"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(InputEvent::from_value)
                    .filter(|e| match e {
                        InputEvent::Key { .. }
                        | InputEvent::Char { .. }
                        | InputEvent::SysChar { .. } => p.keyboard,
                        InputEvent::Move { .. }
                        | InputEvent::Button { .. }
                        | InputEvent::Wheel { .. } => p.cursor,
                        InputEvent::Reset => true,
                    })
                    .collect();
                p.pace.input(Instant::now());
                let gdk = p.input.translate(&events, p.at);
                let page = &self.pages[&n];
                self.dispatch(page, &gdk);
            }
            "stage_state" => self.send(json!({"op":"stage_state","state":null})),
            _ => {}
        }
    }

    fn signal(&mut self, s: Signal) {
        let live = |pages: &BTreeMap<String, Page>, t: &Tag| {
            pages
                .get(&t.name)
                .is_some_and(|p| p.tag.generation == t.generation)
        };
        match s {
            Signal::Loaded(t) if live(&self.pages, &t) => {
                let p = self.pages.get_mut(&t.name).unwrap();
                if !p.ready {
                    p.ready = true;
                    p.pace.input(Instant::now());
                    self.send(
                        json!({"op":"ready","name":t.name,"gen":t.generation,"capture":true}),
                    );
                }
            }
            Signal::Failed(t, message) if live(&self.pages, &t) => {
                self.send(json!({"op":"error","name":t.name,"gen":t.generation,"message":format!("the page did not load: {message}")}));
            }
            Signal::Crashed(t) if live(&self.pages, &t) => {
                let p = self.pages.get_mut(&t.name).unwrap();
                p.ready = false;
                p.input = Translator::default();
                if self.focus == t.name {
                    self.focus.clear();
                }
                self.send(json!({"op":"error","name":t.name,"gen":t.generation,"message":"NUI renderer failed; input released"}));
            }
            Signal::Call(t, body) if live(&self.pages, &t) => {
                let Ok(v) = serde_json::from_str::<Value>(&body) else {
                    return;
                };
                let (Some(id), Some(route)) = (v["id"].as_u64(), v["route"].as_str()) else {
                    return;
                };
                if id == 0
                    || id > 9_007_199_254_740_991
                    || !wire::route_ok(route)
                    || v["data"].to_string().len() > 32768
                {
                    return;
                }
                self.send(json!({"op":"call","name":t.name,"gen":t.generation,"id":id,"route":route,"data":v["data"]}));
            }
            Signal::Shot(t, image) => {
                let Some(p) = self
                    .pages
                    .get_mut(&t.name)
                    .filter(|p| p.tag.generation == t.generation)
                else {
                    return;
                };
                p.busy = false;
                let Some((w, h, rgba)) = image else { return };
                let mut hasher = DefaultHasher::new();
                (w, h).hash(&mut hasher);
                rgba.hash(&mut hasher);
                let hash = hasher.finish();
                let changed = p.sent != Some(hash) || p.hidden_sent;
                p.pace.captured(changed, Instant::now());
                if !changed {
                    return;
                }
                let Some(png) = encode_png(w as u32, h as u32, &rgba) else {
                    return;
                };
                let message = json!({"op":"frame","name":t.name,"gen":t.generation,"at":[p.at.0,p.at.1],"png":STANDARD.encode(png)});
                FRAMES_QUEUED.fetch_add(1, Ordering::AcqRel);
                if self.ev.try_send(message).is_ok() {
                    p.sent = Some(hash);
                    p.hidden_sent = false;
                } else {
                    FRAMES_QUEUED.fetch_sub(1, Ordering::AcqRel);
                }
            }
            _ => {}
        }
    }

    /// Captures each shown page when its pace says, and tells the mod once
    /// when one is hidden.
    fn capture(&mut self) {
        let now = Instant::now();
        let suspended = self.suspended;
        let mut due = Vec::new();
        for (name, p) in &mut self.pages {
            if !p.ready {
                continue;
            }
            if !p.visible || suspended {
                if !p.hidden_sent
                    && self
                        .ev
                        .try_send(
                            json!({"op":"frame","name":name,"gen":p.tag.generation,"hidden":true}),
                        )
                        .is_ok()
                {
                    p.hidden_sent = true;
                    p.sent = None;
                }
                continue;
            }
            if p.busy || !p.pace.due(now) || FRAMES_QUEUED.load(Ordering::Acquire) >= FRAMES_AHEAD {
                continue;
            }
            p.busy = true;
            p.pace.started(now);
            due.push((p.view, p.tag.clone()));
        }
        let a = api();
        for (view, t) in due {
            let data = Box::into_raw(Box::new(t));
            // The visible region, its background left clear.
            unsafe {
                (a.webkit_web_view_get_snapshot)(
                    view,
                    0,
                    2,
                    null_mut(),
                    on_snapshot as Ptr,
                    data.cast(),
                )
            };
        }
    }
}

/// A rect op's value: four fractions of the frame, or none (all of it).
fn rect_of(v: &Value) -> Option<[f64; 4]> {
    v.as_array().and_then(|a| {
        let f: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
        (f.len() == 4 && f.iter().all(|x| x.is_finite() && (0.0..=1.0).contains(x)))
            .then(|| [f[0], f[1], f[2], f[3]])
    })
}

fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(rgba).ok()?;
    writer.finish().ok()?;
    Some(out)
}

/// The protocol's own descriptor (stdout at start, closed in WebKit's
/// processes), with stdout itself sent to stderr: what GLib or WebKit print
/// can never break a frame of the pipe.
fn protocol_out() -> File {
    unsafe {
        let fd = libc::fcntl(1, libc::F_DUPFD_CLOEXEC, 3);
        if fd < 0 {
            eprintln!("sixm-nui-host: cannot keep the pipe apart; output stays on stdout");
            return File::from_raw_fd(libc::dup(1));
        }
        libc::dup2(2, 1);
        File::from_raw_fd(fd)
    }
}

fn write_loop(mut out: File, events: Receiver<Value>) {
    while let Ok(v) = events.recv() {
        let frame = v["op"] == "frame" && v.get("png").is_some();
        let result = wire::write_frame(&mut out, &v, wire::event_limit(&v));
        if frame {
            FRAMES_QUEUED.fetch_sub(1, Ordering::AcqRel);
        }
        match result {
            Ok(()) => {}
            // One too large (a huge page's image): dropped, the pipe goes on.
            Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {}
            Err(_) => break,
        }
    }
    let _ = out.flush();
}

fn read_loop(commands: SyncSender<Value>) {
    let mut input = std::io::stdin().lock();
    while let Ok(v) = wire::read_frame(&mut input, wire::MAX_FRAME) {
        if commands.send(v).is_err() {
            break;
        }
    }
}

/// X's own error handler before ours (GDK's): it ends the program on an
/// error nobody trapped.
static X_ERRORS: OnceLock<usize> = OnceLock::new();

/// Xlib's `XErrorEvent`, as far as it is read.
#[repr(C)]
struct XErrorEvent {
    kind: c_int,
    display: Ptr,
    resource: usize,
    serial: std::ffi::c_ulong,
    error_code: u8,
    request_code: u8,
    minor_code: u8,
}

/// Lets a `BadWindow` go by and hands every other X error to GDK. Views in
/// offscreen windows have no X window of their own: GTK and WebKit asking
/// where the pointer is over one (XInput's `QueryPointer`) gets `BadWindow`,
/// which GDK takes for a bug and ends the program on.
unsafe extern "C" fn on_x_error(display: Ptr, e: *mut XErrorEvent) -> c_int {
    // BadWindow
    if unsafe { (*e).error_code } == 3 {
        return 0;
    }
    match X_ERRORS.get() {
        Some(&previous) if previous != 0 => {
            let previous: unsafe extern "C" fn(Ptr, *mut XErrorEvent) -> c_int =
                unsafe { std::mem::transmute(previous) };
            unsafe { previous(display, e) }
        }
        _ => 0,
    }
}

/// Puts [`on_x_error`] in front of GDK's handler, on X11 only (Xlib is
/// already loaded then: GTK took it).
fn guard_x_errors() {
    // SAFETY: a NUL-terminated name; RTLD_NOLOAD only finds a library already loaded.
    let x = unsafe { libc::dlopen(c"libX11.so.6".as_ptr(), libc::RTLD_NOW | libc::RTLD_NOLOAD) };
    if x.is_null() {
        return;
    }
    // SAFETY: a live handle and a NUL-terminated name.
    let set = unsafe { libc::dlsym(x, c"XSetErrorHandler".as_ptr()) };
    if !set.is_null() {
        type Handler = unsafe extern "C" fn(Ptr, *mut XErrorEvent) -> c_int;
        // SAFETY: Xlib's `XErrorHandler XSetErrorHandler(XErrorHandler)`.
        let set: unsafe extern "C" fn(Option<Handler>) -> Option<Handler> =
            unsafe { std::mem::transmute(set) };
        let previous = unsafe { set(Some(on_x_error)) };
        let _ = X_ERRORS.set(previous.map_or(0, |f| f as usize));
    }
}

fn run(ev: &SyncSender<Value>) -> Result<(), String> {
    let (a, lib) = ffi::open()?;
    let _ = API.set(a);
    unsafe {
        if (a.gtk_init_check)(null_mut(), null_mut()) == 0 {
            return Err("the browser found no display to start on (neither DISPLAY nor WAYLAND_DISPLAY works)".into());
        }
    }
    guard_x_errors();
    let web = unsafe { (a.webkit_web_context_new_ephemeral)() };
    if web.is_null() {
        return Err("WebKitGTK could not start".into());
    }
    unsafe {
        let o = &a.opt;
        if let (Some(new), Some(free)) = (
            o.webkit_network_proxy_settings_new,
            o.webkit_network_proxy_settings_free,
        ) {
            let settings = new(c"http://127.0.0.1:1".as_ptr(), null());
            // WEBKIT_NETWORK_PROXY_MODE_CUSTOM
            if let (Some(manager), Some(set)) = (
                o.webkit_web_context_get_website_data_manager,
                o.webkit_website_data_manager_set_network_proxy_settings,
            ) {
                set(manager(web), 2, settings);
            } else if let Some(set) = o.webkit_web_context_set_network_proxy_settings {
                set(web, 2, settings);
            }
            free(settings);
        }
        let security = (a.webkit_web_context_get_security_manager)(web);
        let scheme = cstr(SCHEME);
        (a.webkit_security_manager_register_uri_scheme_as_secure)(security, scheme.as_ptr());
        (a.webkit_security_manager_register_uri_scheme_as_cors_enabled)(security, scheme.as_ptr());
        (a.webkit_web_context_register_uri_scheme)(
            web,
            scheme.as_ptr(),
            on_scheme as Ptr,
            null_mut(),
            null_mut(),
        );
        // Every download of every page (WebKitGTK 4.0 and 4.1 both emit it
        // on the web context).
        (a.g_signal_connect_data)(
            web,
            c"download-started".as_ptr(),
            on_download as Ptr,
            null_mut(),
            null_mut(),
            0,
        );
    }
    let (pointer, keyboard) = unsafe {
        let display = (a.gdk_display_get_default)();
        let seat = if display.is_null() {
            null_mut()
        } else {
            (a.gdk_display_get_default_seat)(display)
        };
        if seat.is_null() {
            (null_mut(), null_mut())
        } else {
            (
                (a.gdk_seat_get_pointer)(seat),
                (a.gdk_seat_get_keyboard)(seat),
            )
        }
    };
    eprintln!("sixm-nui-host: WebKitGTK from {lib}");
    let (tx, commands) = mpsc::sync_channel::<Value>(64);
    thread::Builder::new()
        .name("nui-commands".into())
        .spawn(move || read_loop(tx))
        .map_err(|e| e.to_string())?;
    let mut helper = Helper {
        web,
        pages: BTreeMap::new(),
        frame: DEFAULT_FRAME,
        focus: String::new(),
        suspended: false,
        epoch: 0,
        ev: ev.clone(),
        pointer,
        keyboard,
    };
    // No shared view here: each page has a view of its own, and is captured.
    helper.send(json!({"op":"stage","ok":false,"capture":true,
        "message":"the Linux browser gives each page a view of its own"}));
    loop {
        let mut busy = false;
        for _ in 0..64 {
            if unsafe { (a.g_main_context_iteration)(null_mut(), 0) } == 0 {
                break;
            }
            busy = true;
        }
        while let Some(s) = SIGNALS.with(|q| q.borrow_mut().pop_front()) {
            helper.signal(s);
            busy = true;
        }
        for _ in 0..16 {
            match commands.try_recv() {
                Ok(v) => {
                    helper.command(v);
                    busy = true;
                }
                Err(TryRecvError::Empty) => break,
                // The mod closed the pipe (it unloaded, or the game ended).
                Err(TryRecvError::Disconnected) => {
                    for name in helper.pages.keys().cloned().collect::<Vec<_>>() {
                        helper.remove(&name);
                    }
                    return Ok(());
                }
            }
        }
        helper.apply_focus();
        helper.capture();
        if !busy {
            thread::sleep(Duration::from_millis(4));
        }
    }
}

pub fn main() {
    let out = protocol_out();
    let (ev, events) = mpsc::sync_channel::<Value>(128);
    let writer = thread::spawn(move || write_loop(out, events));
    let result = run(&ev);
    if let Err(message) = &result {
        eprintln!("sixm-nui-host: {message}");
        let _ = ev.send(json!({"op":"fatal","message":message}));
    }
    drop(ev);
    let _ = writer.join();
    std::process::exit(i32::from(result.is_err()));
}
