//! Option 5: today's /proc scan, then (if it finds no orca) one Get. No
//! watching.
use screen_reader_bench::{TIMEOUT, dbus, report};

fn orca() -> bool {
    let Ok(procs) = std::fs::read_dir("/proc") else { return false };
    procs.flatten().any(|entry| {
        let name = entry.file_name();
        name.as_encoded_bytes().iter().all(u8::is_ascii_digit)
            && std::fs::read(entry.path().join("comm"))
                .is_ok_and(|c| c.strip_suffix(b"\n").unwrap_or(&c) == b"orca")
    })
}

fn main() {
    report("procget", orca() || dbus::screen_reader_enabled(TIMEOUT));
}
