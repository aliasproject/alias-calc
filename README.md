<p align="center">
  <img src="packaging/icons/com.aliasproject.calc.svg" width="112" height="112" alt="">
</p>

<h1 align="center">Alias Calc</h1>

<p align="center">
  <strong>A tiny, instant calculator for Linux.</strong><br>
  Exact decimal math, one thread, and a window on screen in 3 ms.<sup><a href="#fn1">1</a></sup>
</p>

<p align="center">
  <a href="https://github.com/aliasproject/alias-calc/releases/latest"><img src="https://img.shields.io/github/v/release/aliasproject/alias-calc?label=release" alt="Latest release"></a>
  <a href="https://github.com/aliasproject/alias-calc/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/aliasproject/alias-calc/ci.yml?branch=main&label=CI" alt="CI status"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-MIT-blue" alt="MIT licence"></a>
</p>

<p align="center">
  <a href="https://aliasproject.github.io/alias-calc/">Website</a> ·
  <a href="#install">Install</a> ·
  <a href="#command-line">Command line</a> ·
  <a href="#benchmark">Benchmark</a>
</p>

<p align="center">
  <img src="docs/dark.png" width="320" alt="Alias Calc in its dark palette, showing 1,234.5 × 2 + 246.9 with the result 2,715.9 above the keypad">
  &nbsp;&nbsp;
  <img src="docs/light-titlebar.png" width="320" alt="Alias Calc in a light theme with its own title bar, as on GNOME, showing 0.1 + 0.2 = 0.3">
</p>

## Highlights

- **Instant.** The window is on screen 2.9 ms after launch, using 2.5 MiB of memory.<sup><a href="#fn1">1</a></sup>
- **Quiet.** One thread, and nothing wakes it while it's idle except the compositor's ping.
- **Small.** A 1.14 MB binary. Besides the C runtime (libc, libm, libgcc_s) it links only libxkbcommon, with a pure-Rust Wayland client.
- **Exact.** Numbers are decimals, not floats, so 0.1 + 0.2 is 0.3 and 16-digit integers show exactly.
- **Follows your desktop.** It takes the live aliasOS or Omarchy theme, or the desktop's light or dark setting and GNOME's or KDE Plasma's text size. Its built-in palettes meet WCAG 2.2 AA, and with any theme a colour that would be hard to read is adjusted.
- **Keyboard and screen reader.** Every key has a shortcut, focus moves with Tab and the arrows, and each key is a named button for a screen reader.
- **Scriptable.** `--keys`, `--eval` and `--render` run the real engine without a window, with JSON output.

<a id="fn1"></a><sup>1</sup> Median of 10 runs of the 0.3.0 package with [`bench/run`](#benchmark), on Hyprland 0.57.2 with a 4K display at scale 1, as on the [website](https://aliasproject.github.io/alias-calc/#benchmarks). Memory is proportional set size. The binary size is the 0.3.0 release build.

## Install

Alias Calc runs on Wayland desktops. It's benchmarked on Hyprland, and checked in test containers on GNOME, KDE Plasma, Sway, COSMIC and weston.

Each option installs `bin/alias-calc`, the screen reader library in `lib/alias-calc/`, the desktop entry (`packaging/com.aliasproject.calc.desktop`, "Calculator" in the launcher) and the icons (`packaging/icons`).

**Download.** Take the build for your machine (x86_64 or aarch64) from the [latest release](https://github.com/aliasproject/alias-calc/releases/latest), unpack it and run `./install.sh` inside. It installs into `~/.local` and needs glibc 2.39 or newer and libxkbcommon.

**aliasOS.** It's in the aliasOS package repository:

```sh
sudo pacman -S alias-calc
```

**From source.** With a current stable Rust and a C linker:

```sh
git clone https://github.com/aliasproject/alias-calc
cd alias-calc
./install.sh              # build, then install into ~/.local
./install.sh uninstall
```

An AUR PKGBUILD is kept in `packaging/aur/`, ready for the AUR but not published there yet; it builds from the signed tag, as aliasOS's does.

## Use

The keypad works with the mouse or the keyboard:

| To | Press |
|---|---|
| Enter a number or operator | `0`–`9` `.` `+` `-` `*` or `x` `/` `^` `%` |
| Get the result | Enter or `=` |
| Delete the last digit | Backspace (held, it repeats) |
| Clear | `C` or Escape |
| Change sign | `S` |
| Copy the result | Ctrl+C, Super+C or Ctrl+Insert |
| Paste a number | Ctrl+V, Super+V or Shift+Insert |
| Move focus | Tab, Shift+Tab and the arrow keys |
| Press the focused key | Space |

The numpad works with NumLock on or off. Copy leaves out separators. Paste takes a number with or without them: `1,234.5`, `1 234,5` and `12,34` all work, and anything that isn't a number is ignored.

### Theme and text size

Colours follow the live aliasOS theme (`~/.local/state/aliasos/current/theme/colors.toml`), falling back to Omarchy's, and change as soon as the theme does. Text follows the aliasOS text size (`aliasos-display-text-size`).

On other desktops (GNOME, KDE, COSMIC), with neither theme, the calculator follows the desktop's light or dark setting with a built-in light or dark palette, and GNOME's text size, both from the settings portal (`org.freedesktop.portal.Settings`), and changes as soon as they do. On KDE Plasma, the text size is the general font's size in `~/.config/kdeglobals` (or the system's, in `XDG_CONFIG_DIRS`, when yours sets none) over Plasma's default of 10 pt, read again when Plasma announces a change (the portal never updates it). With no font set, or one sized in pixels, it's Plasma's default size. Both palettes meet WCAG 2.2 AA, checked by `design/build --check`.

### Title bar

Where the compositor draws no window frame (GNOME and weston, which offer no `xdg-decoration`), the calculator draws its own title bar, 44 px tall, on top of the same 320x480 window. Hyprland, Sway, KDE Plasma and COSMIC draw their own frames, so there the bar never appears and nothing changes.

- Drag the title to move the window, and right-click it for the compositor's window menu.
- Drag within 6 px of any edge to resize, except over the buttons, which keep the top-right corner.
- Minimise, Maximise (Restore when maximised) and Close are 44 px buttons in the theme's colours, muted while the window is inactive. Every colour pair meets WCAG 2.2 AA (`design/tokens.json`, checked by `design/build --check`).
- After the last key, Tab and Shift+Tab reach the bar's buttons with the same focus ring. Left and Right move along the bar, Down returns to the keypad, and Space or Enter presses the focused button. A screen reader finds them as named buttons after the keypad's.

### Screen reader

With a screen reader on (Orca, or any reader that turns on the session's accessibility status, `org.a11y.Status`), each key is a named button, and the result is read out when it changes. Power (`^`), Copy and Paste are buttons too, though the keypad doesn't draw them, and an error result has the description "Error".

- Copy works once the window has had keyboard focus, a key or a click: the compositor takes the clipboard only with an input event's serial.
- A screen reader started after the calculator is found too. While accessibility is off, the calculator keeps one quiet connection to the session bus that wakes only when the status changes, and never starts the accessibility bus itself.
- The screen reader support is a separate library, loaded only when accessibility is on, so without a screen reader it costs nothing (see [Build](#build)).
- `ALIAS_CALC_A11Y=1 alias-calc` loads the same accessibility tree with no screen reader running, for a test driver that works through AT-SPI. `ALIAS_CALC_A11Y=0` keeps it off even with a screen reader. The session's `IsEnabled` can stay on after a screen reader quits, or be on for other assistive tools: then the library loads with no screen reader running, and `ALIAS_CALC_A11Y=0` keeps it off.

## Command line

`--keys` and `--eval` run the same engine without a window, for scripts and agents. `--json` prints what the calculator would show:

```
$ alias-calc --keys "12 + 3 =" --json
{"expression":"12 + 3","result":"15","display":"15","status":"ok"}
$ alias-calc --eval "1/0"
Error
```

- **`--keys`** takes the keypad's keys separated by spaces (`sign`, `backspace` and `clear` by name). `alias-calc --help` lists the key names.
- **`--eval`** takes an expression of numbers and `+ - * x / ^`, checks it, then presses its keys and `=`. A leading minus is a minus (`-3^2` is -9); a minus after an operator is a negative sign (`2*-3` is -6), but not before `^` (`2*-3^2` is refused). Input the keypad would quietly change (two operators in a row, a second point, more than 16 digits, `=` before the end) is refused rather than corrected. So is `%`, which on the keypad is a percent of the running total (`50 + 10 %` is 55): press it with `--keys`.
- **`status`** is `ok`, `error` or `incomplete` (no `=` yet), and `result` is `null` unless it's `ok`.
- **Exit status** is 1 for an error and 2 for a bad argument or an unknown key.

### Render to a PNG

`--render FILE.png` draws the window those keys leave (or a new calculator, with no keys) to a PNG, without Wayland, and prints the same output. The screenshots above are made this way (`docs/README.md`).

```
$ alias-calc --render result.png --keys "1234 * 5.5 =" --json
{"expression":"1,234 × 5.5","result":"6787","display":"6,787","status":"ok"}
```

It uses the built-in theme and text size and reads nothing from the desktop, so the same keys always draw the same picture.

- `--size WxH` sets the window's size (320x480 by default). The window itself is never smaller than 260x400, so a smaller size draws a layout no one sees.
- `--theme colors.toml` uses that file's `background`, `foreground` and `accent`.
- `--frame` adds the title bar on top (the default size grows to 320x524).
- It exits 3 when it can't read the theme or write the file.

## Development

Linear project: Alias Calc (P-ALI-28). Notes for agents are in [`CLAUDE.md`](CLAUDE.md).

### Build

```sh
cargo build --workspace --release
```

The binary is `target/release/alias-calc`. Besides the C runtime (libc, libm, libgcc_s), it links only `libxkbcommon` (for keyboard layouts), with a pure-Rust Wayland client, and the aim is to keep it that way.

Screen reader support is a separate library, `target/release/libalias_calc_a11y.so` (the `a11y/` crate, with AccessKit). The calculator loads it only when accessibility is on (or `ALIAS_CALC_A11Y=1` asks for it), from beside its binary, from `lib/alias-calc/` beside the binary's `bin/` (where `install.sh` puts it), or from `/usr/lib/alias-calc/`. A package installs it to `/usr/lib/alias-calc/`, built with its own size-first profile (`cargo build --profile release-a11y -p alias-calc-a11y`, into `target/release-a11y/`): 1.9 MB instead of 2.7 MB.

### Packaging

A release tarball (`alias-calc-VERSION-ARCH-linux.tar.gz`, x86_64 or aarch64) comes from the release workflow when a version tag on main is pushed, as a draft release. The workflow doesn't check the tag's signature: check it with `git tag -v` before publishing the draft. It holds the built binary and library beside `install.sh`, which then installs those without building. `THIRD-PARTY-LICENSES` in it holds the licence notices of every crate built into the binary and the library, written by `packaging/tools/third-party-licenses`.

aliasOS packages it from the `alias-calc` PKGBUILD in aliasos-pkgs, which builds both first and then runs `PREFIX=/usr DESTDIR="$pkgdir" BIN=target/release/alias-calc LIB=target/release-a11y/libalias_calc_a11y.so ./install.sh`: with `BIN` and `LIB` set, nothing is built.

### Tests

`cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all --check` run in CI. The suites below need no desktop: each runs on a private bus or in throwaway containers.

<details>
<summary><strong>Screen reader (AT-SPI)</strong>: <code>a11y/tests/atspi/</code></summary>

- `a11y/tests/atspi/run` checks the library through real AT-SPI on a private bus, with no screen reader or Wayland. It needs `dbus-run-session`, `at-spi2-registryd` and PyGObject with libatspi, and skips (exit 77) without them.
- It runs inside `a11y/tests/atspi/isolate`, which keeps off the desktop's accessibility bus: a scratch `XDG_RUNTIME_DIR` and `HOME` from the start, the real `/run/user/$UID` hidden with bubblewrap when it's installed, and a failure, on any exit, if the live `at-spi/bus_0` changed.
- `a11y/tests/atspi/window` does the same with the real window: the release build on a headless weston with `ALIAS_CALC_A11Y=1`, its tree written as JSON (`--tree FILE`), 1 Plus 2 Equals read back as 3 and 1 Divided by 0 Equals as an error. It needs weston as well.
- With `--late` it starts the calculator with accessibility off instead: it must watch without loading the library, load it when `IsEnabled` turns on, then pass the same checks.
- `a11y/tests/atspi/status` checks the accessibility-status watch against a real session bus in the same private session.
- CI runs `run`, `window` and `window --late` on GitHub's hosted runners. `status` needs busctl, which the CI container lacks, so CI only checks that script's syntax.

</details>

<details>
<summary><strong>Desktop settings</strong>: <code>tests/desktop/</code></summary>

`tests/desktop/run` checks the light or dark setting and text size against a stand-in settings portal on a private bus, and KDE Plasma's text size through Plasma's own change signals. `tests/desktop/screenshots` shows it in headless sway, and `tests/desktop/kde BINARY [BEFORE]` shows the window following a Plasma font change there, with what it costs against an older build.

</details>

<details>
<summary><strong>Title bar</strong>: <code>tests/frame/</code></summary>

`tests/frame/run DIR` checks the title bar in throwaway containers on headless weston, mutter (GNOME's compositor) and sway: whether the bar is drawn and at what size, then through AT-SPI it moves focus to Close and presses Maximise, Restore and Close by name.

On mutter it also drives the bar with a real mouse and keyboard through mutter's remote desktop interface, with Orca running and saying each button's name:

- a drag that moves the window;
- the cursor and a resizing drag on each edge and corner (but the top right, which Close keeps);
- a press dragged off a button doing nothing;
- the right-click window menu;
- each button hovered, clicked and pressed by key, Tab from the last key into the bar included.

Add `--bench BASELINE` to time 10 launches of an older build against DIR's.

</details>

<details>
<summary><strong>Rendering</strong>: <code>tests/render/</code></summary>

`tests/render/` holds the expected pictures of a new calculator, a result and an error. After a deliberate change to the look, `ALIAS_CALC_BLESS=1 cargo test render_matches` saves new ones: look at them before committing. A failing comparison writes what it drew beside the saved picture, as `NAME.actual.png`.

</details>

## Benchmark

Alias Calc must beat omacalc and GNOME Calculator on startup, memory and idle wakeups. In a Hyprland session, run:

```sh
OMACALC=/path/to/omacalc bench/run          # 10 runs each
bench/run --runs 3                           # quicker
bench/run --bin /usr/bin/alias-calc          # the installed package, not this checkout
bench/run --cold                             # drop the page cache before each launch (sudo)
```

For each app it times exec until Hyprland reports the window open, reads PSS, RSS and threads 2 s later, and counts wakeups over the next 5 idle seconds. It prints the medians as one table. The windows open on the current workspace, so leave the machine alone while it runs. omacalc builds from <https://github.com/omacom/omacalc> with `bin/build`.

`--cold` writes 3 to `/proc/sys/vm/drop_caches`, which empties the page, dentry and inode caches. A library another running app has mapped stays in memory, so a cold start is as cold as the machine allows, not a first boot.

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

Its design values come from `site/tokens.css`, which `design/build` generates from `design/tokens.json` (`design/README.md`). Change a value there, never in `style.css`. The benchmark figures on the page come from one `bench/run --bin` table of the latest release's aliasOS package binary (`/usr/bin/alias-calc` if that release is installed, otherwise `usr/bin/alias-calc` extracted from the package); when they change, replace all of them from a new run.

## Licence

MIT (`LICENSE`). The JetBrains Mono subsets compiled into the binary, and the full fonts the website serves (`site/fonts/`), are under the SIL Open Font License 1.1 (`fonts/OFL.txt`, `site/fonts/OFL.txt`). A release tarball also carries `THIRD-PARTY-LICENSES`, the notices of the crates built into it.
