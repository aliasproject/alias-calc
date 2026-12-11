//! Option 3: ask busctl, and for watching keep `busctl monitor` running and
//! ask again on each PropertiesChanged it prints.
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

use screen_reader_bench::{changed, report, watching};

fn get() -> bool {
    Command::new("busctl")
        .args(["--user", "--auto-start=no", "--timeout=0.1", "get-property", "org.a11y.Bus",
               "/org/a11y/bus", "org.a11y.Status", "ScreenReaderEnabled"])
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success() && o.stdout.trim_ascii() == b"b true")
}

fn main() {
    if !watching() {
        report("busctl", get());
        return;
    }
    let rule = "type='signal',sender='org.a11y.Bus',path='/org/a11y/bus',\
interface='org.freedesktop.DBus.Properties',member='PropertiesChanged',arg0='org.a11y.Status'";
    let mut child = Command::new("busctl")
        .args(["--user", "monitor", "--match", rule])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("busctl");
    report("busctl", get());
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        if line.contains("Member=PropertiesChanged") {
            changed(get());
        }
    }
}
