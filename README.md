# Alias Calc

A tiny, instant calculator for aliasOS. It starts faster, uses less memory and wakes the CPU less than omacalc and GNOME Calculator, does exact decimal math, and follows the live aliasOS theme.

Linear project: Alias Calc (P-ALI-28).

## Use

The keypad works with the mouse or the keyboard: `0-9 . + - * x / ^ %`, Enter or `=`, Backspace (held, it repeats), `C` or Escape to clear, and `S` to change sign. The numpad works with NumLock on or off.

- Ctrl+C (or Super+C, or Ctrl+Insert) copies the result without separators.
- Ctrl+V (or Super+V, or Shift+Insert) pastes a number, with or without separators: `1,234.5`, `1 234,5` and `12,34` all work. Anything that isn't a number is ignored.

Tab and Shift+Tab move a focus ring through the keys, and the arrow keys move it around the grid; Space presses the focused key. Text follows the aliasOS text size (`aliasos-display-text-size`).

With Orca running when it starts, the calculator works with the screen reader: each key is a named button, and the result is read out when it changes. Power (`^`), Copy and Paste are buttons too, though the keypad doesn't draw them, and an error result has the description "Error". Copy works once the window has had keyboard focus, a key or a click: the compositor takes the clipboard only with an input event's serial. Starting Orca later means reopening the calculator: watching for it would wake every calculator, screen reader or not.

`ALIAS_CALC_A11Y=1 alias-calc` loads the same accessibility tree with no screen reader running, for a test driver that works through AT-SPI. `ALIAS_CALC_A11Y=0` keeps it off even with Orca. `a11y/tests/atspi/run` checks the library through real AT-SPI on a private bus, with no screen reader or Wayland: it needs `dbus-run-session`, `at-spi2-registryd` and PyGObject with libatspi, and skips (exit 77) without them. It runs inside `a11y/tests/atspi/isolate`, which keeps off the desktop's accessibility bus: a scratch `XDG_RUNTIME_DIR` and `HOME` from the start, the real `/run/user/$UID` hidden with bubblewrap when it's installed, and a failure, on any exit, if the live `at-spi/bus_0` changed. `a11y/tests/atspi/window` does the same with the real window: the release build on a headless weston with `ALIAS_CALC_A11Y=1`, its tree written as JSON (`--tree FILE`), 1 Plus 2 Equals read back as 3 and 1 Divided by 0 Equals as an error. It needs weston as well, and CI runs both on GitHub's hosted runners.

Colors follow the live aliasOS theme (`~/.local/state/aliasos/current/theme/colors.toml`), falling back to Omarchy's, and change as soon as the theme does.

### Command line

`--keys` and `--eval` run the same engine without a window, for scripts and agents. `--keys` takes the keypad's keys separated by spaces (`sign`, `backspace` and `clear` by name); `--eval` takes an expression of numbers and `+ - * x / ^`, checks it, then presses its keys and `=`. A leading minus is a minus (`-3^2` is -9); a minus after an operator is a negative sign (`2*-3` is -6), but not before `^` (`2*-3^2` is refused). Input the keypad would quietly change (two operators in a row, a second point, more than 16 digits, `=` before the end) is refused rather than corrected. So is `%`, which on the keypad is a percent of the running total (`50 + 10 %` is 55): press it with `--keys`. `--json` prints what the calculator would show:

```
$ alias-calc --keys "12 + 3 =" --json
{"expression":"12 + 3","result":"15","display":"15","status":"ok"}
$ alias-calc --eval "1/0"
Error
```

`status` is `ok`, `error` or `incomplete` (no `=` yet), and `result` is `null` unless it's `ok`. The exit status is 1 for an error and 2 for a bad argument or an unknown key. `alias-calc --help` lists the key names.

`--render FILE.png` draws the window those keys leave (or a new calculator, with no keys) to a PNG, without Wayland, and prints the same output. It uses the built-in theme and text size and reads nothing from the desktop, so the same keys always draw the same picture. `--size WxH` sets the window's size (320x480 by default; the window itself is never smaller than 260x400, so a smaller size draws a layout no one sees), and `--theme colors.toml` uses that file's `background`, `foreground` and `accent`. It exits 3 when it can't read the theme or write the file.

```
$ alias-calc --render result.png --keys "1234 * 5.5 =" --json
{"expression":"1,234 × 5.5","result":"6787","display":"6,787","status":"ok"}
```

`tests/render/` holds the expected pictures of a new calculator, a result and an error. After a deliberate change to the look, `ALIAS_CALC_BLESS=1 cargo test render_matches` saves new ones: look at them before committing. A failing comparison writes what it drew beside the saved picture, as `NAME.actual.png`.

## Build

```sh
cargo build --workspace --release
```

The binary is `target/release/alias-calc`. The aim is to link nothing beyond libc and `libxkbcommon` (for keyboard layouts), with a pure-Rust Wayland client.

Screen reader support is a separate library, `target/release/libalias_calc_a11y.so` (the `a11y/` crate, with AccessKit). The calculator loads it only when Orca is running (or `ALIAS_CALC_A11Y=1` asks for it), from beside its binary, from `lib/alias-calc/` beside the binary's `bin/` (where `install.sh` puts it), or from `/usr/lib/alias-calc/`, so without a screen reader it costs nothing. A package installs it to `/usr/lib/alias-calc/`, built with its own size-first profile (`cargo build --profile release-a11y -p alias-calc-a11y`, into `target/release-a11y/`): 1.9 MB instead of 2.7 MB.

### Window frames on GNOME

GNOME's compositor doesn't draw window frames, so there a plain Wayland window has no title bar to move or close it by. For that case there's a helper, `alias-calc-libdecor`: the same app built with feature `libdecor` (`cargo build --release --features libdecor --target-dir target/libdecor`). It uses libwayland and [libdecor](https://gitlab.freedesktop.org/libdecor/libdecor) to draw the frame. `alias-calc` runs it only when the compositor offers no server-side frames (no `zxdg_decoration_manager_v1`), looking for it where it looks for the screen reader library, under the name `alias-calc-libdecor`. Everywhere else nothing changes, and `alias-calc` itself still links no Wayland or libdecor library.

- **Optional:** libdecor is loaded only when the helper runs. Without libdecor, or without the helper, the window opens with no frame, as before.
- **Turn it off:** set `ALIAS_CALC_LIBDECOR=0`.
- **Which frame:** the helper points libdecor at its cairo plugin, which starts about four times faster than its GTK plugin and uses half the memory. To use libdecor's own choice (GTK, where it's installed) instead, set `LIBDECOR_PLUGIN_DIR` to libdecor's plugin directory, for example `/usr/lib/libdecor/plugins-1`.
- **Cost:** see the ALI-2346 PR. In short, startup and memory are unchanged where the compositor draws frames. Where it doesn't, the frame adds libdecor's start-up.
- **Accessibility:** libdecor's title bar buttons aren't in the AT-SPI tree, have no keyboard access, and are 32 × 24 px. The PR has the details.
- **Check it:** `tests/frame/run DIR` checks it on headless weston, mutter (GNOME's compositor) and sway, in throwaway containers. `DIR` holds `alias-calc`, `alias-calc-libdecor` and `libalias_calc_a11y.so`. It also checks the AT-SPI tree, and the helper's resize and close on sway. Add `--bench BASELINE` to time it.

## Install

```sh
./install.sh              # build, then install into ~/.local
./install.sh uninstall
```

It installs `bin/alias-calc`, the screen reader library and the frame helper in `lib/alias-calc/`, the desktop entry (`packaging/com.aliasproject.calc.desktop`, "Calculator" in the launcher) and the icons (`packaging/icons`). aliasOS packages it from the `alias-calc` PKGBUILD in aliasos-pkgs, which builds both first and then runs `PREFIX=/usr DESTDIR="$pkgdir" BIN=target/release/alias-calc LIB=target/release-a11y/libalias_calc_a11y.so ./install.sh`: with `BIN` and `LIB` set, nothing is built. To install the frame helper too, also set `FRAME=target/libdecor/release/alias-calc` and add libdecor to the package's optional dependencies.

## Benchmark

Alias Calc must beat omacalc and GNOME Calculator on startup, memory and idle wakeups. In a Hyprland session, run:

```sh
OMACALC=/path/to/omacalc bench/run          # 10 runs each
bench/run --runs 3                           # quicker
bench/run --bin /usr/bin/alias-calc          # the installed package, not this checkout
bench/run --cold                             # drop the page cache before each launch (sudo)
```

`--cold` writes 3 to `/proc/sys/vm/drop_caches`, which empties the page, dentry and inode caches. A library another running app has mapped stays in memory, so a cold start is as cold as the machine allows, not a first boot.

For each app it times exec until Hyprland reports the window open, reads PSS, RSS and threads 2 s later, and counts wakeups over the next 5 idle seconds. It prints the medians as one table. The windows open on the current workspace, so leave the machine alone while it runs. omacalc builds from <https://github.com/omacom/omacalc> with `bin/build`.

Baselines (2026-11-25, RTX 4090, 4K at scale 1, median of 10):

| | Target | omacalc (e43fd0a) | GNOME Calculator 51.1 |
|---|---|---|---|
| Time to window mapped | < 20 ms | 148 ms | 241 ms |
| PSS | < 8 MB | 80 MB | 66 MB |
| Threads | 1 | 7 | 20 |
| Idle wakeups/s | 0.67 (Hyprland's ping only) | 3 | 348 |

Hyprland pings every window every 1.5 s to check that it still responds (`xdg_wm_base.ping`), so 0.67 wakeups/s is the floor for any window on Hyprland. Alias Calc wakes for nothing else while idle.

## Trace

`ALIAS_CALC_TRACE=1 alias-calc` prints startup timings and every wakeup to stderr:

```
[trace]   0.020 ms  connected
[trace]   0.105 ms  globals
[trace]   0.369 ms  configured
[trace]   0.608 ms  frame committed (320x480 px)
```

## Website

The website, https://aliasproject.github.io/alias-calc/, is the static files in `site/`, with no build step. `.github/workflows/pages.yml` publishes it when `site/` changes on main. To preview it, serve the folder (`python3 -m http.server -d site`) and open http://localhost:8000.

Its design values come from `site/tokens.css`, which `design/build` generates from `design/tokens.json` (`design/README.md`). Change a value there, never in `style.css`. The benchmark figures on the page come from one `bench/run --bin /usr/bin/alias-calc` table; when they change, replace all of them from a new run.

## Licence

MIT (`LICENSE`). The JetBrains Mono subsets compiled into the binary, and the full fonts the website serves (`site/fonts/`), are under the SIL Open Font License 1.1 (`fonts/OFL.txt`, `site/fonts/OFL.txt`).
