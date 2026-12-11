//! Option 3: ask busctl (both properties in one call), and for watching
//! keep `busctl monitor` running and ask again on each signal it prints.
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

use screen_reader_bench::{changed, report, watching};

fn get() -> bool {
    Command::new("busctl")
        .args(["--user", "--auto-start=no", "--timeout=0.1", "get-property", "org.a11y.Bus",
               "/org/a11y/bus", "org.a11y.Status", "IsEnabled", "ScreenReaderEnabled"])
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success() && o.stdout.split(|&b| b == b'\n').any(|l| l == b"b true"))
}

fn main() {
    if !watching() {
        report("busctl", get());
        return;
    }
    let mut child = Command::new("busctl")
        .args(["--user", "monitor", "--match", screen_reader_bench::dbus::MATCH,
               "--match", screen_reader_bench::dbus::OWNER])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("busctl");
    report("busctl", get());
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        if line.contains("Member=PropertiesChanged") || line.contains("Member=NameOwnerChanged") {
            changed(get());
        }
    }
}
