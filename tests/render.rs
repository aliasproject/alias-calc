//! Runs the real binary the way an agent would: `--render` with `--json`,
//! then checks the output and the PNG it wrote.

use std::process::Command;

fn alias_calc(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_alias-calc"))
        .args(args)
        // Nothing from the desktop: no theme or text size to read.
        .env("HOME", env!("CARGO_TARGET_TMPDIR"))
        .output()
        .expect("alias-calc runs")
}

/// The width and height in a PNG's header.
fn png_size(bytes: &[u8]) -> (u32, u32) {
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "a PNG");
    assert_eq!(&bytes[12..16], b"IHDR");
    let side = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    (side(16), side(20))
}

#[test]
fn renders_a_result_and_prints_it() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let out = dir.join("render-result.png");
    let run = alias_calc(&[
        "--render",
        out.to_str().unwrap(),
        "--keys",
        "12 + 3 =",
        "--size",
        "400x600",
        "--json",
    ]);
    assert!(run.status.success(), "{run:?}");
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        r#"{"expression":"12 + 3","result":"15","display":"15","status":"ok"}"#
    );
    assert_eq!(png_size(&std::fs::read(&out).unwrap()), (400, 600));
}

#[test]
fn renders_with_a_theme_file() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let theme = dir.join("colors.toml");
    std::fs::write(
        &theme,
        "background = \"#ffffff\"\nforeground = \"#202020\"\naccent = \"#0060c0\"\n",
    )
    .unwrap();
    let out = dir.join("render-theme.png");
    let run = alias_calc(&[
        "--render",
        out.to_str().unwrap(),
        "--theme",
        theme.to_str().unwrap(),
    ]);
    assert!(run.status.success(), "{run:?}");
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "0");
    assert_eq!(png_size(&std::fs::read(&out).unwrap()), (320, 480));
}

#[test]
fn an_error_still_renders_and_exits_1() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let out = dir.join("render-error.png");
    let run = alias_calc(&["--render", out.to_str().unwrap(), "--eval", "1/0"]);
    assert_eq!(run.status.code(), Some(1), "{run:?}");
    assert!(out.exists());
}

#[test]
fn a_bad_theme_or_path_exits_3() {
    let run = alias_calc(&["--render", "/nonexistent/dir/x.png"]);
    assert_eq!(run.status.code(), Some(3), "{run:?}");
    let run = alias_calc(&["--render", "x.png", "--theme", "/nonexistent.toml"]);
    assert_eq!(run.status.code(), Some(3), "{run:?}");
}

#[test]
fn renders_the_title_bar_on_top() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let out = dir.join("render-frame.png");
    let run = alias_calc(&["--render", out.to_str().unwrap(), "--frame"]);
    assert!(run.status.success(), "{run:?}");
    // The calculator keeps its default 320x480 below the 44 px bar.
    assert_eq!(png_size(&std::fs::read(&out).unwrap()), (320, 524));
    // --frame belongs to --render.
    let run = alias_calc(&["--keys", "1", "--frame"]);
    assert_eq!(run.status.code(), Some(2), "{run:?}");
}
