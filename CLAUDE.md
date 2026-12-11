# Alias Calc: notes for agents

A one-thread Wayland calculator that draws on the CPU. Speed and efficiency come first: an idle window never wakes (Hyprland's 1.5 s ping is the only wakeup), its first frame is committed in under a millisecond (README, "Trace"), and it is a 1 MB binary using about 2.4 MiB of memory (`src/a11y.rs`). Keep it that way. A change that adds a thread, a timer, a dependency or measurable startup time needs numbers in its PR (see "Benchmark" in the README).

## Every user action stays agent-operable

- **Every new key has a CLI name** in `engine::key_named` (`src/engine.rs`), so `--keys` can press it, and a test in `src/cli.rs` that presses it.
- **Every new key or action has an accessibility node** with a spoken name (`src/a11y.rs` and the library in `a11y/`), including actions the keypad doesn't draw. A change to the library's C interface bumps `ABI` in both places.
- **A change to how it looks** updates the saved pictures in `tests/render/` on purpose: `ALIAS_CALC_BLESS=1 cargo test render_matches`, then look at the new PNGs before committing.

## Checking your work without a desktop

- `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all --check`, as CI runs them.
- `alias-calc --keys "12 + 3 =" --json` or `--eval "2+3*4" --json` runs the real engine and prints what the window would show.
- `alias-calc --render out.png --keys "…" [--size WxH] [--theme colors.toml]` draws the real window to a PNG. Read the PNG to see it.

## Never

- **Never open the window on the live desktop**, send it synthetic input (`wtype`, `ydotool`), or run `bench/run` without Mike's go-ahead: it opens windows on his session.
- **Never probe the live accessibility bus.** An AT-SPI check runs on a private session bus and AT-SPI bus, with a scratch `XDG_RUNTIME_DIR`.
- **Tests use a scratch `HOME`.** The theme (`~/.local/state/aliasos/current`, then Omarchy's) and the text size are read from `$HOME` paths on purpose, not XDG ones. Point `HOME` at a scratch directory, never at the real one.
- **CI stays on GitHub-hosted runners.** The repo is public, and the org's self-hosted runners take private repos only.
- **Build output goes in `~/.cache`**, not `/tmp` (a small tmpfs): set `CARGO_TARGET_DIR` there for a worktree.
