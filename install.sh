#!/bin/sh
# Installs Alias Calc from this checkout: the release binary, the screen
# reader library (loaded only while Orca runs), the window-frame helper
# (run only where the compositor won't draw frames, as on GNOME), the
# desktop entry and the icons.
#
#   ./install.sh               build, then install into ~/.local
#   ./install.sh uninstall     remove what install put there
#
#   PREFIX=/usr DESTDIR=pkg ./install.sh       (packaging: aliasos-pkgs' PKGBUILD)
#   BIN=path/to/alias-calc LIB=path/to/libalias_calc_a11y.so \
#     FRAME=path/to/alias-calc-libdecor ./install.sh
#                                              (install those, no build;
#                                              FRAME is optional)
#
# PREFIX defaults to ~/.local; DESTDIR, if set, is put in front of every
# path (for staging), and then no caches are refreshed. The library goes in
# PREFIX/lib/alias-calc, one of the places src/a11y.rs looks for it, and so
# does the helper (src/handoff.rs). The helper needs libdecor at run time;
# without it, it opens the same frameless window.
set -eu

here=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
prefix=${PREFIX:-$HOME/.local}
destdir=${DESTDIR:-}
app=com.aliasproject.calc
library=libalias_calc_a11y.so
helper=alias-calc-libdecor

# The prefix goes into the desktop entry's Exec line, quoted, and must
# start the app from any directory: refuse a relative one, and characters
# that line (or sed) would read as something else.
case $prefix in
/*) ;;
*)
    printf 'install.sh: PREFIX must be an absolute path: %s\n' "$prefix" >&2
    exit 1
    ;;
esac
case $prefix in
*[\"\`\$\\%\&\|]* | *[[:cntrl:]]*)
    printf 'install.sh: PREFIX can'"'"'t hold any of " ` $ \\ %% & | or a control character: %s\n' "$prefix" >&2
    exit 1
    ;;
esac

bindir=$destdir$prefix/bin
libdir=$destdir$prefix/lib/alias-calc
appdir=$destdir$prefix/share/applications
icondir=$destdir$prefix/share/icons/hicolor

say() { printf '%s\n' "$*"; }

# Launchers read these caches; a user's ~/.local may have none. The icon
# cache is only refreshed if there is one already: a cache made here would
# hide icons that later installs add without refreshing it.
refresh() {
    [ -z "$destdir" ] || return 0
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database -q "$appdir" || true
    fi
    if [ -f "$icondir/icon-theme.cache" ] && command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -q -f -t "$icondir" || true
    fi
}

# Copies $1 to $2 through a temporary name in the same folder, then renames
# it: a running alias-calc keeps the files it has open, and nothing ever
# sees half a file.
put() {
    mkdir -p "$(dirname "$2")"
    tmp=$(mktemp "$(dirname "$2")/.alias-calc.tmp.XXXXXX")
    trap 'rm -f "$tmp"' EXIT
    trap 'exit 130' INT TERM HUP
    if ! { cp "$1" "$tmp" && chmod "$3" "$tmp" && mv -f "$tmp" "$2"; }; then
        say "install.sh: couldn't put $2" >&2
        exit 1
    fi
    trap - EXIT INT TERM HUP
}

uninstall() {
    rm -f "$bindir/alias-calc" "$libdir/$library" "$libdir/$helper" "$appdir/$app.desktop" \
        "$icondir/scalable/apps/$app.svg" "$icondir/16x16/apps/$app.png" \
        "$icondir/24x24/apps/$app.png" \
        "$icondir/16x16/apps/$app.svg" "$icondir/24x24/apps/$app.svg"   # 0.1.0's
    rmdir "$libdir" 2>/dev/null || true
    # And any temporary file an install that was killed left.
    for left in "$bindir"/.alias-calc.tmp.?????? "$libdir"/.alias-calc.tmp.?????? \
        "$appdir"/.alias-calc.tmp.?????? "$icondir"/*/apps/.alias-calc.tmp.??????; do
        if [ -f "$left" ]; then rm -f "$left"; fi
    done
    refresh
    say "Removed Alias Calc from $destdir$prefix."
}

install_() {
    bin=${BIN:-}
    lib=${LIB:-}
    frame=${FRAME:-}
    # Both or neither: a build would replace a LIB given on its own.
    if { [ -n "$lib" ] || [ -n "$frame" ]; } && [ -z "$bin" ]; then
        say "install.sh: set BIN with LIB and FRAME (or none, to build them)" >&2
        exit 1
    fi
    if [ -z "$bin" ]; then
        command -v cargo >/dev/null 2>&1 || {
            say "install.sh: cargo is needed to build (or set BIN and LIB to built files)" >&2
            exit 1
        }
        say "Building the release binary, the screen reader library and the frame helper..."
        # The paths cargo reports for what it built, wherever its target
        # dir puts them. (Kept, then read: a failed build stops here.) The
        # library has its own size-first profile (release-a11y, Cargo.toml).
        # The helper is alias-calc built with feature libdecor, in its own
        # target dir so the feature never reaches alias-calc.
        built=$(cd "$here" && cargo build --release --locked -p alias-calc \
            --message-format=json-render-diagnostics &&
            cargo build --profile release-a11y --locked -p alias-calc-a11y \
                --message-format=json-render-diagnostics)
        # Optional: if it doesn't build, install the rest without it.
        helper_built=$(cd "$here" && cargo build --release --locked -p alias-calc \
            --features libdecor --target-dir "${CARGO_TARGET_DIR:-$here/target}/libdecor" \
            --message-format=json-render-diagnostics) || helper_built=
        bin=$(printf '%s\n' "$built" | sed -n 's/.*"executable":"\([^"]*\/alias-calc\)".*/\1/p' | tail -n 1)
        frame=$(printf '%s\n' "$helper_built" | sed -n 's/.*"executable":"\([^"]*\/alias-calc\)".*/\1/p' | tail -n 1)
        [ -n "$frame" ] || say "install.sh: the frame helper didn't build; installing without it" >&2
        lib=$(printf '%s\n' "$built" | grep -o "\"[^\"]*/$library\"" | tr -d '"' | tail -n 1)
        [ -n "$bin" ] || { say "install.sh: cargo didn't report a built alias-calc" >&2; exit 1; }
    fi
    [ -x "$bin" ] || { say "install.sh: no binary at $bin" >&2; exit 1; }
    [ -n "$lib" ] && [ -f "$lib" ] || { say "install.sh: no $library (set LIB)" >&2; exit 1; }

    put "$bin" "$bindir/alias-calc" 755
    put "$lib" "$libdir/$library" 755
    if [ -n "$frame" ]; then
        [ -x "$frame" ] || { say "install.sh: no helper at $frame" >&2; exit 1; }
        put "$frame" "$libdir/$helper" 755
    fi

    # The full path (quoted, for a PREFIX with spaces), so launchers find it
    # whether or not PREFIX/bin is on their PATH. Written beside the source
    # first, then put in place like the rest.
    # (Named like put()'s temporary files, so an interrupted install leaves
    # nothing that uninstall won't remove.)
    mkdir -p "$appdir"
    entry=$(mktemp "$appdir/.alias-calc.tmp.XXXXXX")
    sed "s|^Exec=alias-calc\$|Exec=\"$prefix/bin/alias-calc\"|" \
        "$here/packaging/$app.desktop" >"$entry"
    put "$entry" "$appdir/$app.desktop" 644
    rm -f "$entry"

    # The mark at any size, and the pixel-grid files where it's drawn small.
    # Those two are PNGs: launchers that index icons by name alone (aliasOS's
    # shell keeps the first SVG it finds) would otherwise stretch the 16 px
    # file to fill a 48 px tile. An install over 0.1.0 drops its SVGs.
    put "$here/packaging/icons/$app.svg" "$icondir/scalable/apps/$app.svg" 644
    for size in 16 24; do
        put "$here/packaging/icons/$app-$size.png" "$icondir/${size}x$size/apps/$app.png" 644
        rm -f "$icondir/${size}x$size/apps/$app.svg"
    done

    refresh
    say "Installed Alias Calc in $destdir$prefix:"
    say "  $bindir/alias-calc"
    say "  $libdir/$library (screen readers)"
    [ -z "$frame" ] || say "  $libdir/$helper (window frames where the compositor draws none)"
    say "  $appdir/$app.desktop (\"Calculator\" in the launcher)"
    say "  $icondir/scalable/apps/$app.svg, {16x16,24x24}/apps/$app.png"
}

case "${1:-install}" in
install) install_ ;;
uninstall) uninstall ;;
*)
    say "usage: ./install.sh [install|uninstall]" >&2
    exit 2
    ;;
esac
