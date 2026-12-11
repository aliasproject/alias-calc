//! The window frame from libdecor, in the `alias-calc-libdecor` helper only
//! (feature `libdecor`; src/handoff.rs says when it runs). libdecor draws the
//! desktop's own title bar and buttons (GTK's on GNOME) around our surface,
//! and creates the xdg toplevel itself.
//!
//! libdecor is loaded with dlopen, so it stays optional: without it, the
//! helper opens the same frameless window as `alias-calc`.
//!
//! libdecor's objects live on libwayland's default event queue, which the
//! Rust backend doesn't dispatch; `dispatch` runs them after each read. Its
//! callbacks only record what happened, for the event loop to act on.

use std::cell::Cell;
use std::ffi::{CStr, c_char, c_int, c_void};

use smithay_client_toolkit::reexports::client::protocol::wl_surface::WlSurface;
use smithay_client_toolkit::reexports::client::{Connection, Proxy};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::xdg::window::Window;

const LIBRARY: &CStr = c"libdecor-0.so.0";
const RTLD_NOW: c_int = 2;

unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

type Ptr = *mut c_void;

#[repr(C)]
struct Interface {
    error: unsafe extern "C" fn(Ptr, c_int, *const c_char),
    reserved: [usize; 10],
}

#[repr(C)]
struct FrameInterface {
    configure: unsafe extern "C" fn(Ptr, Ptr, Ptr),
    close: unsafe extern "C" fn(Ptr, Ptr),
    commit: unsafe extern "C" fn(Ptr, Ptr),
    dismiss_popup: unsafe extern "C" fn(Ptr, *const c_char, Ptr),
    reserved: [usize; 10],
}

// libdecor keeps these pointers and only reads through them.
static INTERFACE: Interface = Interface {
    error: on_error,
    reserved: [0; 10],
};
static FRAME_INTERFACE: FrameInterface = FrameInterface {
    configure: on_configure,
    close: on_close,
    commit: on_commit,
    dismiss_popup: on_dismiss_popup,
    reserved: [0; 10],
};

/// The libdecor functions used, from dlsym.
struct Api {
    new: unsafe extern "C" fn(Ptr, *const Interface) -> Ptr,
    unref: unsafe extern "C" fn(Ptr),
    dispatch: unsafe extern "C" fn(Ptr, c_int) -> c_int,
    decorate: unsafe extern "C" fn(Ptr, Ptr, *const FrameInterface, Ptr) -> Ptr,
    frame_unref: unsafe extern "C" fn(Ptr),
    set_title: unsafe extern "C" fn(Ptr, *const c_char),
    set_app_id: unsafe extern "C" fn(Ptr, *const c_char),
    set_min_content_size: unsafe extern "C" fn(Ptr, c_int, c_int),
    map: unsafe extern "C" fn(Ptr),
    commit: unsafe extern "C" fn(Ptr, Ptr, Ptr),
    state_new: unsafe extern "C" fn(c_int, c_int) -> Ptr,
    state_free: unsafe extern "C" fn(Ptr),
    content_size: unsafe extern "C" fn(Ptr, Ptr, *mut c_int, *mut c_int) -> bool,
}

impl Api {
    fn load() -> Option<Api> {
        // SAFETY: the names and signatures are libdecor-0's (libdecor.h),
        // and the library stays loaded for the life of the process.
        unsafe {
            let handle = dlopen(LIBRARY.as_ptr(), RTLD_NOW);
            if handle.is_null() {
                return None;
            }
            macro_rules! sym {
                ($name:literal, $ty:ty) => {{
                    let found = dlsym(handle, $name.as_ptr());
                    if found.is_null() {
                        return None;
                    }
                    std::mem::transmute::<*mut c_void, $ty>(found)
                }};
            }
            Some(Api {
                new: sym!(
                    c"libdecor_new",
                    unsafe extern "C" fn(Ptr, *const Interface) -> Ptr
                ),
                unref: sym!(c"libdecor_unref", unsafe extern "C" fn(Ptr)),
                dispatch: sym!(
                    c"libdecor_dispatch",
                    unsafe extern "C" fn(Ptr, c_int) -> c_int
                ),
                decorate: sym!(
                    c"libdecor_decorate",
                    unsafe extern "C" fn(Ptr, Ptr, *const FrameInterface, Ptr) -> Ptr
                ),
                frame_unref: sym!(c"libdecor_frame_unref", unsafe extern "C" fn(Ptr)),
                set_title: sym!(
                    c"libdecor_frame_set_title",
                    unsafe extern "C" fn(Ptr, *const c_char)
                ),
                set_app_id: sym!(
                    c"libdecor_frame_set_app_id",
                    unsafe extern "C" fn(Ptr, *const c_char)
                ),
                set_min_content_size: sym!(
                    c"libdecor_frame_set_min_content_size",
                    unsafe extern "C" fn(Ptr, c_int, c_int)
                ),
                map: sym!(c"libdecor_frame_map", unsafe extern "C" fn(Ptr)),
                commit: sym!(
                    c"libdecor_frame_commit",
                    unsafe extern "C" fn(Ptr, Ptr, Ptr)
                ),
                state_new: sym!(
                    c"libdecor_state_new",
                    unsafe extern "C" fn(c_int, c_int) -> Ptr
                ),
                state_free: sym!(c"libdecor_state_free", unsafe extern "C" fn(Ptr)),
                content_size: sym!(
                    c"libdecor_configuration_get_content_size",
                    unsafe extern "C" fn(Ptr, Ptr, *mut c_int, *mut c_int) -> bool
                ),
            })
        }
    }
}

/// What the callbacks saw, for the event loop.
struct Shared {
    api: &'static Api,
    /// The content size to give a configure that leaves it to us.
    size: Cell<(u32, u32)>,
    configured: Cell<Option<(u32, u32)>>,
    closed: Cell<bool>,
    redraw: Cell<bool>,
}

/// What happened in libdecor since the last `dispatch`.
#[derive(Default)]
pub struct Events {
    /// A configure, answered at this content size: draw at it.
    pub configured: Option<(u32, u32)>,
    pub close: bool,
    /// libdecor asked for the main surface to be committed.
    pub redraw: bool,
}

unsafe extern "C" fn on_error(_: Ptr, error: c_int, message: *const c_char) {
    let message = if message.is_null() {
        "".into()
    } else {
        // SAFETY: libdecor passes a NUL-terminated message.
        unsafe { CStr::from_ptr(message) }.to_string_lossy()
    };
    eprintln!("alias-calc: libdecor error {error}: {message}");
}

unsafe extern "C" fn on_configure(frame: Ptr, configuration: Ptr, data: Ptr) {
    // SAFETY: `data` is the Shared that Decor owns, alive while its frame is.
    let shared = unsafe { &*(data as *const Shared) };
    let api = shared.api;
    let (mut w, mut h) = (0, 0);
    // SAFETY: the pointers are the ones libdecor just passed.
    let given = unsafe { (api.content_size)(configuration, frame, &mut w, &mut h) };
    let (keep_w, keep_h) = shared.size.get();
    let w = if given && w > 0 { w as u32 } else { keep_w };
    let h = if given && h > 0 { h as u32 } else { keep_h };
    // SAFETY: as above; the state is freed after the commit copies it.
    unsafe {
        let state = (api.state_new)(w as c_int, h as c_int);
        (api.commit)(frame, state, configuration);
        (api.state_free)(state);
    }
    shared.size.set((w, h));
    shared.configured.set(Some((w, h)));
}

unsafe extern "C" fn on_close(_: Ptr, data: Ptr) {
    // SAFETY: as in on_configure.
    unsafe { &*(data as *const Shared) }.closed.set(true);
}

unsafe extern "C" fn on_commit(_: Ptr, data: Ptr) {
    // SAFETY: as in on_configure.
    unsafe { &*(data as *const Shared) }.redraw.set(true);
}

unsafe extern "C" fn on_dismiss_popup(_: Ptr, _: *const c_char, _: Ptr) {}

/// Where distributions put libdecor-0's plugins.
const PLUGIN_DIRS: &[&str] = &[
    "/usr/lib/libdecor/plugins-1",
    "/usr/lib64/libdecor/plugins-1",
    "/usr/lib/x86_64-linux-gnu/libdecor/plugins-1",
    "/usr/lib/aarch64-linux-gnu/libdecor/plugins-1",
];
const CAIRO: &str = "libdecor-cairo.so";

/// Points libdecor at its cairo plugin alone, unless LIBDECOR_PLUGIN_DIR
/// is already set. libdecor otherwise picks its GTK plugin wherever GTK is
/// installed (every GNOME system), which costs about four times the
/// cairo plugin's startup and twice its memory (ALI-2346, PR #30). It
/// reads one directory and loads every plugin in it, so a private one in
/// XDG_RUNTIME_DIR holds a link to the cairo plugin only. If anything is
/// missing, libdecor makes its usual choice.
fn prefer_cairo() {
    if std::env::var_os("LIBDECOR_PLUGIN_DIR").is_some() {
        return;
    }
    let Some(plugin) = PLUGIN_DIRS
        .iter()
        .map(|dir| std::path::Path::new(dir).join(CAIRO))
        .find(|path| path.exists())
    else {
        return;
    };
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return;
    };
    let dir = std::path::Path::new(&runtime).join("alias-calc-libdecor");
    let link = dir.join(CAIRO);
    let _ = std::fs::create_dir_all(&dir);
    if std::fs::read_link(&link).ok().as_deref() != Some(plugin.as_path()) {
        let _ = std::fs::remove_file(&link);
        if std::os::unix::fs::symlink(&plugin, &link).is_err() {
            return;
        }
    }
    // SAFETY: the helper is single-threaded until the window is up, and
    // nothing reads the environment concurrently here.
    unsafe { std::env::set_var("LIBDECOR_PLUGIN_DIR", &dir) };
}

/// A frame drawn by libdecor around `surface`.
pub struct Decor {
    api: &'static Api,
    context: Ptr,
    frame: Ptr,
    surface: WlSurface,
    shared: Box<Shared>,
}

impl Drop for Decor {
    fn drop(&mut self) {
        // SAFETY: both were made by this libdecor and are released once.
        unsafe {
            (self.api.frame_unref)(self.frame);
            (self.api.unref)(self.context);
        }
    }
}

/// The app's toplevel: libdecor's frame when it loads, else a plain xdg
/// window asking for server-side frames, as `alias-calc` makes.
pub enum Toplevel {
    Xdg(Window),
    Decor(Decor),
}

impl Toplevel {
    /// libdecor's frame around `surface`, or `plain(surface)` (an xdg
    /// window) when libdecor doesn't load. Either way the window is
    /// titled, sized and committed, ready for its first configure.
    pub fn new(
        conn: &Connection,
        surface: WlSurface,
        plain: impl FnOnce(WlSurface) -> Window,
        title: &CStr,
        app_id: &CStr,
        min: (u32, u32),
        size: (u32, u32),
    ) -> Toplevel {
        if let Some(decor) = Decor::new(conn, &surface, title, app_id, min, size) {
            crate::trace::mark("frame: libdecor");
            return Toplevel::Decor(decor);
        }
        crate::trace::mark("no frame: libdecor didn't load or start");
        let window = plain(surface);
        window.set_title(title.to_string_lossy());
        window.set_app_id(app_id.to_string_lossy());
        window.set_min_size(Some(min));
        window.commit();
        Toplevel::Xdg(window)
    }

    pub fn wl_surface(&self) -> &WlSurface {
        match self {
            Toplevel::Xdg(window) => window.wl_surface(),
            Toplevel::Decor(decor) => &decor.surface,
        }
    }

    pub fn commit(&self) {
        self.wl_surface().commit();
    }

    pub fn set_min_size(&self, min: Option<(u32, u32)>) {
        match self {
            Toplevel::Xdg(window) => window.set_min_size(min),
            Toplevel::Decor(decor) => {
                let (w, h) = min.unwrap_or((0, 0));
                // SAFETY: the frame is alive while decor is.
                unsafe { (decor.api.set_min_content_size)(decor.frame, w as c_int, h as c_int) }
            }
        }
    }

    /// Runs libdecor's events (after each read of the socket), with `size`
    /// as the window's current content size. Nothing for a plain window.
    pub fn dispatch(&self, size: (u32, u32)) -> Events {
        let Toplevel::Decor(decor) = self else {
            return Events::default();
        };
        decor.shared.size.set(size);
        // SAFETY: the context is alive; timeout 0 never blocks.
        unsafe { (decor.api.dispatch)(decor.context, 0) };
        let shared = &decor.shared;
        Events {
            configured: shared.configured.take(),
            close: shared.closed.take(),
            redraw: shared.redraw.take(),
        }
    }
}

impl Decor {
    fn new(
        conn: &Connection,
        surface: &WlSurface,
        title: &CStr,
        app_id: &CStr,
        min: (u32, u32),
        size: (u32, u32),
    ) -> Option<Decor> {
        prefer_cairo();
        let api: &'static Api = Box::leak(Box::new(Api::load()?));
        let display = conn.backend().display_ptr() as Ptr;
        let surface_ptr = surface.id().as_ptr() as Ptr;
        let shared = Box::new(Shared {
            api,
            size: Cell::new(size),
            configured: Cell::new(None),
            closed: Cell::new(false),
            redraw: Cell::new(false),
        });
        // SAFETY: the display and surface are libwayland's (the
        // client_system backend) and outlive the frame; `shared` is boxed,
        // so its address is stable for as long as Decor holds it.
        unsafe {
            let context = (api.new)(display, &INTERFACE);
            if context.is_null() {
                return None;
            }
            let data = &*shared as *const Shared as Ptr;
            let frame = (api.decorate)(context, surface_ptr, &FRAME_INTERFACE, data);
            if frame.is_null() {
                (api.unref)(context);
                return None;
            }
            (api.set_title)(frame, title.as_ptr());
            (api.set_app_id)(frame, app_id.as_ptr());
            (api.set_min_content_size)(frame, min.0 as c_int, min.1 as c_int);
            (api.map)(frame);
            Some(Decor {
                api,
                context,
                frame,
                surface: surface.clone(),
                shared,
            })
        }
    }
}
