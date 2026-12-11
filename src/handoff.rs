//! A window frame on a compositor that won't draw one (GNOME).
//!
//! Alias Calc asks the compositor to draw its frame through xdg-decoration.
//! A compositor without that protocol leaves the window with no title bar to
//! drag and no close button. There, `alias-calc` runs `alias-calc-libdecor`
//! in its place: the same app built with libwayland and libdecor (feature
//! `libdecor`, src/frame.rs), which draws the desktop's own frame. Everywhere
//! else nothing changes: one look through the globals it already has.
//!
//! The helper is optional. Without it, or with `ALIAS_CALC_LIBDECOR=0`, the
//! window opens with no frame, as before.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use smithay_client_toolkit::reexports::client::globals::GlobalList;

/// The helper's file name, looked for where the screen reader library is.
pub const HELPER: &str = "alias-calc-libdecor";

/// Whether the compositor offers to draw window frames.
pub fn compositor_draws_frames(globals: &GlobalList) -> bool {
    globals.contents().with_list(|list| {
        list.iter()
            .any(|global| global.interface == "zxdg_decoration_manager_v1")
    })
}

/// Set on the helper's environment, so a hand-off never happens twice: if
/// what's installed as the helper is a plain alias-calc (a stale copy, a
/// wrong FRAME=), it opens frameless instead of exec'ing itself forever.
const HANDED_OFF: &str = "ALIAS_CALC_HANDED_OFF";

/// Why the helper can't take over, if it can't: `ALIAS_CALC_LIBDECOR=0`,
/// an earlier hand-off, or a compositor-given socket (`WAYLAND_SOCKET`,
/// which this process's connection has already taken, so the helper would
/// have none).
fn refused(libdecor: Option<&OsStr>, handed_off: bool, given_socket: bool) -> Option<&'static str> {
    if libdecor.is_some_and(|v| v == "0") {
        Some("no frame: ALIAS_CALC_LIBDECOR=0")
    } else if handed_off {
        Some("no frame: already handed off once")
    } else if given_socket {
        Some("no frame: started with WAYLAND_SOCKET")
    } else {
        None
    }
}

/// Where the helper may be, in order: beside the binary (a build tree), in
/// `lib/alias-calc` beside the binary's `bin` (install.sh), then the
/// package's path. The same places src/a11y.rs looks for its library.
fn candidates(exe: Option<&Path>) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(dir) = exe.and_then(|e| e.parent()) {
        paths.push(dir.join(HELPER));
        if let Some(prefix) = dir.parent() {
            paths.push(prefix.join("lib/alias-calc").join(HELPER));
        }
    }
    let package = PathBuf::from("/usr/lib/alias-calc").join(HELPER);
    if !paths.contains(&package) {
        paths.push(package);
    }
    paths
}

/// Replaces this process with the helper, with the same arguments and
/// environment. Returns only when it can't (see `refused`, no helper, or
/// the exec failed); the caller then carries on with no frame.
/// `given_socket`: whether WAYLAND_SOCKET was set before connecting.
pub fn run_helper(given_socket: bool) {
    use std::os::unix::process::CommandExt;

    if let Some(why) = refused(
        std::env::var_os("ALIAS_CALC_LIBDECOR").as_deref(),
        std::env::var_os(HANDED_OFF).is_some(),
        given_socket,
    ) {
        crate::trace::mark(why);
        return;
    }
    let exe = std::env::current_exe().ok();
    let Some(helper) = candidates(exe.as_deref())
        .into_iter()
        .find(|path| path.is_file())
    else {
        crate::trace::mark("no frame: alias-calc-libdecor isn't installed");
        return;
    };
    crate::trace::mark("no server-side frames: running alias-calc-libdecor");
    let err = std::process::Command::new(&helper)
        .arg0("alias-calc")
        .env(HANDED_OFF, "1")
        .args(std::env::args_os().skip(1))
        .exec();
    eprintln!("alias-calc: couldn't run {}: {err}", helper.display());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_beside_the_binary_then_under_its_prefix() {
        let home = candidates(Some(Path::new("/home/m/.local/bin/alias-calc")));
        assert_eq!(
            home,
            [
                PathBuf::from("/home/m/.local/bin").join(HELPER),
                PathBuf::from("/home/m/.local/lib/alias-calc").join(HELPER),
                PathBuf::from("/usr/lib/alias-calc").join(HELPER),
            ]
        );
        let package = candidates(Some(Path::new("/usr/bin/alias-calc")));
        assert_eq!(package.len(), 2);
    }

    #[test]
    fn only_zero_turns_the_helper_off() {
        assert_eq!(refused(None, false, false), None);
        assert_eq!(refused(Some(OsStr::new("1")), false, false), None);
        assert_eq!(refused(Some(OsStr::new("")), false, false), None);
        assert!(refused(Some(OsStr::new("0")), false, false).is_some());
    }

    #[test]
    fn hands_off_once_and_never_without_its_socket() {
        assert!(refused(None, true, false).is_some());
        assert!(refused(None, false, true).is_some());
    }
}
