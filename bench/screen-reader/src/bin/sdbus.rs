//! Option 4: dlopen libsystemd.so.0 and use sd-bus.
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

use screen_reader_bench::{changed, report, watching};

type P = *mut c_void;

#[repr(C)]
struct Error {
    name: *const c_char,
    message: *const c_char,
    need_free: c_int,
}

unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> P;
    fn dlsym(handle: P, name: *const c_char) -> P;
}

struct Sd {
    open_user: unsafe extern "C" fn(*mut P) -> c_int,
    new_call: unsafe extern "C" fn(P, *mut P, *const c_char, *const c_char, *const c_char, *const c_char) -> c_int,
    auto_start: unsafe extern "C" fn(P, c_int) -> c_int,
    append: unsafe extern "C" fn(P, *const c_char, ...) -> c_int,
    call: unsafe extern "C" fn(P, P, u64, *mut Error, *mut P) -> c_int,
    read: unsafe extern "C" fn(P, *const c_char, ...) -> c_int,
    unref: unsafe extern "C" fn(P) -> P,
    error_free: unsafe extern "C" fn(*mut Error),
    add_match: unsafe extern "C" fn(P, *mut P, *const c_char, unsafe extern "C" fn(P, P, *mut Error) -> c_int, P) -> c_int,
    process: unsafe extern "C" fn(P, *mut P) -> c_int,
    wait: unsafe extern "C" fn(P, u64) -> c_int,
}

fn load() -> Option<Sd> {
    // SAFETY: dlopen/dlsym with NUL-terminated names; each symbol is cast to
    // its sd-bus prototype (systemd's sd-bus.h).
    unsafe {
        let h = dlopen(c"libsystemd.so.0".as_ptr(), 2 /* RTLD_NOW */);
        if h.is_null() {
            return None;
        }
        macro_rules! sym {
            ($n:literal) => {{
                let p = dlsym(h, $n.as_ptr());
                if p.is_null() { return None; }
                std::mem::transmute(p)
            }};
        }
        Some(Sd {
            open_user: sym!(c"sd_bus_open_user"),
            new_call: sym!(c"sd_bus_message_new_method_call"),
            auto_start: sym!(c"sd_bus_message_set_auto_start"),
            append: sym!(c"sd_bus_message_append"),
            call: sym!(c"sd_bus_call"),
            read: sym!(c"sd_bus_message_read"),
            unref: sym!(c"sd_bus_message_unref"),
            error_free: sym!(c"sd_bus_error_free"),
            add_match: sym!(c"sd_bus_add_match"),
            process: sym!(c"sd_bus_process"),
            wait: sym!(c"sd_bus_wait"),
        })
    }
}

/// Either property on. Each is a blocking call, as sd-bus's simple API
/// makes them.
fn get(sd: &Sd, bus: P) -> bool {
    get_one(sd, bus, c"IsEnabled") || get_one(sd, bus, c"ScreenReaderEnabled")
}

fn get_one(sd: &Sd, bus: P, property: &std::ffi::CStr) -> bool {
    // SAFETY: sd-bus calls on a live bus, per sd-bus.h.
    unsafe {
        let mut m = null_mut();
        if (sd.new_call)(bus, &mut m, c"org.a11y.Bus".as_ptr(), c"/org/a11y/bus".as_ptr(),
            c"org.freedesktop.DBus.Properties".as_ptr(), c"Get".as_ptr()) < 0 {
            return false;
        }
        (sd.auto_start)(m, 0);
        (sd.append)(m, c"ss".as_ptr(), c"org.a11y.Status".as_ptr(), property.as_ptr());
        let mut err = Error { name: std::ptr::null(), message: std::ptr::null(), need_free: 0 };
        let mut reply = null_mut();
        let r = (sd.call)(bus, m, 100_000, &mut err, &mut reply);
        (sd.unref)(m);
        (sd.error_free)(&mut err);
        if r < 0 {
            return false;
        }
        let mut on: c_int = 0;
        let ok = (sd.read)(reply, c"v".as_ptr(), c"b".as_ptr(), &mut on as *mut c_int) >= 0;
        (sd.unref)(reply);
        ok && on != 0
    }
}

static mut SIGNALLED: bool = false;

unsafe extern "C" fn on_signal(_m: P, _u: P, _e: *mut Error) -> c_int {
    // SAFETY: one thread.
    unsafe { SIGNALLED = true };
    0
}

fn main() {
    let Some(sd) = load() else {
        report("sdbus", false);
        return;
    };
    let mut bus = null_mut();
    // SAFETY: as above.
    if unsafe { (sd.open_user)(&mut bus) } < 0 {
        report("sdbus", false);
        return;
    }
    if !watching() {
        report("sdbus", get(&sd, bus));
        return;
    }
    for rule in [screen_reader_bench::dbus::MATCH, screen_reader_bench::dbus::OWNER] {
        let rule = std::ffi::CString::new(rule).unwrap();
        // SAFETY: as above.
        unsafe { (sd.add_match)(bus, null_mut(), rule.as_ptr(), on_signal, null_mut()) };
    }
    report("sdbus", get(&sd, bus));
    loop {
        // SAFETY: as above; SIGNALLED is only touched on this thread.
        unsafe {
            let r = (sd.process)(bus, null_mut());
            if r < 0 {
                return;
            }
            if SIGNALLED {
                SIGNALLED = false;
                changed(get(&sd, bus));
            }
            if r == 0 {
                (sd.wait)(bus, u64::MAX);
            }
        }
    }
}
