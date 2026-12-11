//! Shared by the option binaries: what each reports, and the hand-rolled
//! D-Bus client (option 2) that `dbus` and `procget` use.

pub mod dbus;

use std::time::Duration;

/// The longest any option waits, in all, before saying "no": half the
/// 100 ms pass mark, leaving room for starting the process.
pub const TIMEOUT: Duration = Duration::from_millis(50);

/// One JSON line: the option, its answer, and its peak memory.
pub fn report(option: &str, enabled: bool) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(name))
            .map(|v| v.trim().trim_end_matches(" kB").to_string())
            .unwrap_or_default()
    };
    println!(
        "{{\"option\":\"{option}\",\"enabled\":{enabled},\"vmhwm_kb\":{},\"threads\":{},\"children_maxrss_kb\":{}}}",
        field("VmHWM:"),
        field("Threads:"),
        children_maxrss_kb()
    );
}

/// Peak RSS of the largest child process (busctl), from getrusage.
fn children_maxrss_kb() -> i64 {
    #[repr(C)]
    struct Rusage {
        times: [i64; 4],
        maxrss: i64,
        rest: [i64; 13],
    }
    unsafe extern "C" {
        fn getrusage(who: i32, usage: *mut Rusage) -> i32;
    }
    let mut r = Rusage { times: [0; 4], maxrss: 0, rest: [0; 13] };
    // SAFETY: getrusage fills a struct rusage, which Rusage lays out (x86_64 and aarch64 Linux).
    if unsafe { getrusage(-1, &mut r) } == 0 { r.maxrss } else { -1 }
}

/// Watch mode prints each change as it's seen.
pub fn changed(enabled: bool) {
    println!("{{\"event\":\"changed\",\"enabled\":{enabled}}}");
}

/// `check` (default) or `watch`.
pub fn watching() -> bool {
    std::env::args().nth(1).as_deref() == Some("watch")
}
