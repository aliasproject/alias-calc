//! Option 2: the hand-rolled D-Bus client (src/dbus.rs).
use screen_reader_bench::{TIMEOUT, changed, dbus, report, watching};

fn main() {
    if watching() {
        let mut first = true;
        let r = dbus::watch(TIMEOUT, |on| {
            if first {
                report("dbus", on);
                first = false;
            } else {
                changed(on);
            }
        });
        if first {
            report("dbus", false);
        }
        eprintln!("watch ended: {r:?}");
    } else {
        report("dbus", dbus::screen_reader_enabled(TIMEOUT));
    }
}
