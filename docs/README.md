# Screenshots

The README's pictures are drawn by the app itself with `--render`, so they show the real window. To redraw them after a change to the look:

```sh
cargo build --release -p alias-calc
target/release/alias-calc --render docs/dark.png --keys "1234.5 * 2 + 246.9 ="
target/release/alias-calc --render docs/light-titlebar.png --frame --theme docs/light.toml --keys "0.1 + 0.2 ="
```

`dark.png` uses the built-in palette. `light-titlebar.png` uses `light.toml`, the built-in light palette's background, foreground and accent (`design/tokens.json`), with the title bar drawn where the compositor draws no frame, as on GNOME.
