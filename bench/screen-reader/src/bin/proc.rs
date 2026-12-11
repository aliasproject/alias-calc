//! Option 1, today's check: a process named orca (src/a11y.rs). It can't
//! watch without polling, so watch mode only reports once.
fn running() -> bool {
    let Ok(procs) = std::fs::read_dir("/proc") else { return false };
    procs.flatten().any(|entry| {
        let name = entry.file_name();
        name.as_encoded_bytes().iter().all(u8::is_ascii_digit)
            && std::fs::read(entry.path().join("comm"))
                .is_ok_and(|c| c.strip_suffix(b"\n").unwrap_or(&c) == b"orca")
    })
}

fn main() {
    screen_reader_bench::report("proc", running());
}
