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

/// Whether `ALIAS_CALC_LIBDECOR` allows the helper: anything but `0`.
fn allowed(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_none_or(|v| v != "0")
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
/// environment. Returns only when it can't: no helper, `ALIAS_CALC_LIBDECOR=0`,
/// or the exec failed. The caller then carries on with no frame.
pub fn run_helper() {
    use std::os::unix::process::CommandExt;

    if !allowed(std::env::var_os("ALIAS_CALC_LIBDECOR").as_deref()) {
        crate::trace::mark("no frame: ALIAS_CALC_LIBDECOR=0");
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
        use std::ffi::OsStr;
        assert!(allowed(None));
        assert!(allowed(Some(OsStr::new("1"))));
        assert!(allowed(Some(OsStr::new(""))));
        assert!(!allowed(Some(OsStr::new("0"))));
    }
}
