//! WebKitGTK, GTK 3, GLib and cairo, opened at run time. Nothing of them is
//! linked: the helper starts on a machine without WebKitGTK and says which
//! package to install, and builds anywhere (no development packages, no
//! pkg-config). Every library comes in through WebKitGTK's own handle, so
//! the GTK, GLib, soup and cairo found are the ones it was built against.

use std::ffi::{CStr, CString, c_char, c_int, c_void};

pub type Ptr = *mut c_void;
pub type GType = usize;

/// The WebKitGTK builds tried, newest API first: 4.1 (libsoup 3) is what
/// current distributions ship; 4.0 (libsoup 2) is on older ones.
pub const LIBRARIES: &[&str] = &["libwebkit2gtk-4.1.so.0", "libwebkit2gtk-4.0.so.37"];

/// What the player installs when none is found, by distribution.
pub const INSTALL: &str = "NextM's in-game browser on Linux needs WebKitGTK (GTK 3). Install it and restart the game: \
Ubuntu/Debian/Mint/Pop!_OS: sudo apt install libwebkit2gtk-4.1-0 | Fedora: sudo dnf install webkit2gtk4.1 | \
Arch/Manjaro/SteamOS: sudo pacman -S webkit2gtk-4.1 | openSUSE: sudo zypper install libwebkit2gtk-4_1-0";

/// The marker of [`INSTALL`]'s message in a `fatal` event: the mod shows it
/// once and stops trying.
pub const MISSING: &str = "missing-webkitgtk: ";

macro_rules! table {
    ($( $name:ident : fn($($arg:ty),*) $(-> $ret:ty)? ; )*) => {
        /// The functions the helper calls, all found or none.
        #[allow(non_snake_case)]
        pub struct Api {
            pub g_object_new: unsafe extern "C" fn(GType, *const c_char, ...) -> Ptr,
            $( pub $name: unsafe extern "C" fn($($arg),*) $(-> $ret)?, )*
            pub opt: Optional,
        }
        impl Api {
            unsafe fn load(handle: Ptr) -> Result<Self, String> {
                Ok(Self {
                    g_object_new: unsafe { std::mem::transmute::<Ptr, unsafe extern "C" fn(GType, *const c_char, ...) -> Ptr>(find(handle, "g_object_new")?) },
                    $( $name: unsafe { std::mem::transmute::<Ptr, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(find(handle, stringify!($name))?) }, )*
                    opt: unsafe { Optional::load(handle) },
                })
            }
        }
    };
}

macro_rules! optional {
    ($( $name:ident : fn($($arg:ty),*) $(-> $ret:ty)? ; )*) => {
        /// Functions of newer WebKitGTK builds, used where they are there.
        pub struct Optional {
            $( pub $name: Option<unsafe extern "C" fn($($arg),*) $(-> $ret)?>, )*
        }
        impl Optional {
            unsafe fn load(handle: Ptr) -> Self {
                Self {
                    $( $name: find(handle, stringify!($name)).ok().map(|p| unsafe { std::mem::transmute::<Ptr, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(p) }), )*
                }
            }
        }
    };
}

table! {
    // GLib and GObject
    g_main_context_iteration: fn(Ptr, c_int) -> c_int;
    g_signal_connect_data: fn(Ptr, *const c_char, Ptr, Ptr, Ptr, u32) -> u64;
    g_object_ref: fn(Ptr) -> Ptr;
    g_object_unref: fn(Ptr);
    g_free: fn(Ptr);
    g_error_free: fn(Ptr);
    g_strdup: fn(*const c_char) -> *mut c_char;
    g_bytes_new: fn(*const c_void, usize) -> Ptr;
    g_bytes_unref: fn(Ptr);
    g_memory_input_stream_new_from_bytes: fn(Ptr) -> Ptr;
    // GTK 3 and GDK
    gtk_init_check: fn(*mut c_int, *mut Ptr) -> c_int;
    gtk_offscreen_window_new: fn() -> Ptr;
    gtk_container_add: fn(Ptr, Ptr);
    gtk_window_resize: fn(Ptr, c_int, c_int);
    gtk_widget_set_size_request: fn(Ptr, c_int, c_int);
    gtk_widget_show_all: fn(Ptr);
    gtk_widget_destroy: fn(Ptr);
    gtk_widget_get_window: fn(Ptr) -> Ptr;
    gtk_widget_grab_focus: fn(Ptr);
    gtk_widget_send_focus_change: fn(Ptr, Ptr) -> c_int;
    gtk_main_do_event: fn(Ptr);
    gdk_display_get_default: fn() -> Ptr;
    gdk_display_get_default_seat: fn(Ptr) -> Ptr;
    gdk_seat_get_pointer: fn(Ptr) -> Ptr;
    gdk_seat_get_keyboard: fn(Ptr) -> Ptr;
    gdk_event_new: fn(c_int) -> Ptr;
    gdk_event_free: fn(Ptr);
    gdk_event_set_device: fn(Ptr, Ptr);
    // cairo
    cairo_surface_flush: fn(Ptr);
    cairo_surface_destroy: fn(Ptr);
    cairo_surface_get_type: fn(Ptr) -> c_int;
    cairo_image_surface_get_format: fn(Ptr) -> c_int;
    cairo_image_surface_get_data: fn(Ptr) -> *mut u8;
    cairo_image_surface_get_width: fn(Ptr) -> c_int;
    cairo_image_surface_get_height: fn(Ptr) -> c_int;
    cairo_image_surface_get_stride: fn(Ptr) -> c_int;
    // libsoup (2 or 3, the same calls)
    soup_message_headers_new: fn(c_int) -> Ptr;
    soup_message_headers_append: fn(Ptr, *const c_char, *const c_char);
    // WebKitGTK
    webkit_web_view_get_type: fn() -> GType;
    webkit_web_context_new_ephemeral: fn() -> Ptr;
    webkit_web_context_register_uri_scheme: fn(Ptr, *const c_char, Ptr, Ptr, Ptr);
    webkit_web_context_get_security_manager: fn(Ptr) -> Ptr;
    webkit_security_manager_register_uri_scheme_as_secure: fn(Ptr, *const c_char);
    webkit_security_manager_register_uri_scheme_as_cors_enabled: fn(Ptr, *const c_char);
    webkit_uri_scheme_request_get_uri: fn(Ptr) -> *const c_char;
    webkit_uri_scheme_request_finish: fn(Ptr, Ptr, i64, *const c_char);
    webkit_user_content_manager_new: fn() -> Ptr;
    webkit_user_content_manager_register_script_message_handler: fn(Ptr, *const c_char) -> c_int;
    webkit_user_content_manager_add_script: fn(Ptr, Ptr);
    webkit_user_script_new: fn(*const c_char, c_int, c_int, *const *const c_char, *const *const c_char) -> Ptr;
    webkit_user_script_unref: fn(Ptr);
    webkit_javascript_result_get_js_value: fn(Ptr) -> Ptr;
    jsc_value_is_string: fn(Ptr) -> c_int;
    jsc_value_to_string: fn(Ptr) -> *mut c_char;
    webkit_web_view_get_settings: fn(Ptr) -> Ptr;
    webkit_settings_set_enable_developer_extras: fn(Ptr, c_int);
    webkit_settings_set_javascript_can_open_windows_automatically: fn(Ptr, c_int);
    webkit_settings_set_enable_write_console_messages_to_stdout: fn(Ptr, c_int);
    webkit_web_view_set_background_color: fn(Ptr, *const [f64; 4]);
    webkit_web_view_set_zoom_level: fn(Ptr, f64);
    webkit_web_view_load_uri: fn(Ptr, *const c_char);
    webkit_web_view_run_javascript: fn(Ptr, *const c_char, Ptr, Ptr, Ptr);
    webkit_web_view_get_snapshot: fn(Ptr, c_int, c_int, Ptr, Ptr, Ptr);
    webkit_web_view_get_snapshot_finish: fn(Ptr, Ptr, *mut Ptr) -> Ptr;
    webkit_policy_decision_use: fn(Ptr);
    webkit_policy_decision_ignore: fn(Ptr);
    webkit_navigation_policy_decision_get_navigation_action: fn(Ptr) -> Ptr;
    webkit_response_policy_decision_is_mime_type_supported: fn(Ptr) -> c_int;
    webkit_download_cancel: fn(Ptr);
    webkit_navigation_action_get_request: fn(Ptr) -> Ptr;
    webkit_uri_request_get_uri: fn(Ptr) -> *const c_char;
    webkit_permission_request_deny: fn(Ptr);
}

optional! {
    // 2.36: responses with a status and headers (the pages' security policy).
    webkit_uri_scheme_response_new: fn(Ptr, i64) -> Ptr;
    webkit_uri_scheme_response_set_status: fn(Ptr, u32, *const c_char);
    webkit_uri_scheme_response_set_content_type: fn(Ptr, *const c_char);
    webkit_uri_scheme_response_set_http_headers: fn(Ptr, Ptr);
    webkit_uri_scheme_request_finish_with_response: fn(Ptr, Ptr);
    // No hardware compositing: snapshots need no GPU, and the game keeps it.
    webkit_settings_set_hardware_acceleration_policy: fn(Ptr, c_int);
    // A proxy that isn't there: a page has no network.
    webkit_network_proxy_settings_new: fn(*const c_char, *const *const c_char) -> Ptr;
    webkit_network_proxy_settings_free: fn(Ptr);
    webkit_web_context_get_website_data_manager: fn(Ptr) -> Ptr;
    webkit_website_data_manager_set_network_proxy_settings: fn(Ptr, c_int, Ptr);
    webkit_web_context_set_network_proxy_settings: fn(Ptr, c_int, Ptr);
    gdk_event_set_source_device: fn(Ptr, Ptr);
}

fn find(handle: Ptr, name: &str) -> Result<Ptr, String> {
    let symbol = CString::new(name).map_err(|e| e.to_string())?;
    // SAFETY: a live handle from dlopen and a NUL-terminated name.
    let p = unsafe { libc::dlsym(handle, symbol.as_ptr()) };
    if p.is_null() {
        Err(format!("{name} is missing from WebKitGTK"))
    } else {
        Ok(p)
    }
}

/// The last dlerror, for the log.
fn dlerror() -> String {
    // SAFETY: dlerror's string is valid until the next dl call.
    let e = unsafe { libc::dlerror() };
    if e.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(e) }.to_string_lossy().into_owned()
    }
}

/// Opens the newest WebKitGTK found. Err starts with [`MISSING`] when there
/// is none at all.
pub fn open() -> Result<(&'static Api, &'static str), String> {
    let mut why = Vec::new();
    for lib in LIBRARIES {
        let name = CString::new(*lib).unwrap();
        // SAFETY: loads a system library into this helper process only.
        let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) };
        if handle.is_null() {
            why.push(dlerror());
            continue;
        }
        // SAFETY: every symbol is cast to its documented C signature.
        return match unsafe { Api::load(handle) } {
            Ok(api) => Ok((Box::leak(Box::new(api)), lib)),
            Err(e) => Err(format!(
                "{lib} is too old for NextM ({e}); update WebKitGTK"
            )),
        };
    }
    Err(format!("{MISSING}{INSTALL} ({})", why.join("; ")))
}

/// A C string for a call (interior NULs dropped: they cannot be passed).
pub fn cstr(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

/// A C string returned by a call, borrowed.
///
/// # Safety
/// `p` is null or a NUL-terminated string alive for the borrow.
pub unsafe fn text<'a>(p: *const c_char) -> Option<&'a str> {
    (!p.is_null())
        .then(|| unsafe { CStr::from_ptr(p) }.to_str().ok())
        .flatten()
}
