//! The command line: `--keys` and `--eval` run the real engine without a
//! window and print what the calculator would show, as text or JSON, and
//! `--render` draws the window it would show to a PNG. It's for scripts and
//! agents, which can then check a calculation the way a person sees it.

use std::path::PathBuf;
use std::process::ExitCode;

use crate::engine::{Calc, EXACT_DIGITS, Key, Op, key_named, significant_digits};
use crate::render::Fonts;
use crate::ui::{Palette, View};
use crate::{png, theme, titlebar};

pub const USAGE: &str = "\
Usage: alias-calc
       alias-calc --keys KEYS [--json]
       alias-calc --eval EXPRESSION [--json]
       alias-calc --render FILE.png [--keys KEYS | --eval EXPRESSION]
                  [--size WxH] [--theme colors.toml] [--frame] [--json]

  --keys KEYS        Press keys separated by spaces, as the keypad does:
                     digits (or whole numbers like 12.5), + - * x / ^ = % .,
                     sign, backspace and clear. Example: \"12 + 3 =\"
  --eval EXPRESSION  Numbers and + - * x / ^, then =. A leading minus is a
                     minus (\"-3^2\" is -9); a minus after an operator is a
                     negative sign (\"2*-3\" is -6), but not before ^. What
                     the keypad would change (two operators in a row, a
                     second point, 17+ digits) is refused, and so is %:
                     use --keys for the keypad's percent. Example: \"2+3*4\"
  --json             Print {\"expression\",\"result\",\"display\",\"status\"}.
                     status is ok, error or incomplete; result is null
                     unless status is ok.
  --render FILE.png  Draw the window after the keys (none: a new
                     calculator) to a PNG, without Wayland, and print as
                     above. The built-in theme and text size, nothing from
                     the desktop, so the same keys always draw the same.
  --size WxH         The window's size for --render (default 320x480).
                     The window itself is never smaller than 260x400.
  --theme FILE       A colors.toml (background, foreground, accent) for
                     --render instead of the built-in theme.
  --frame            Draw the title bar the window has where the
                     compositor draws no frame (GNOME), on top. The
                     default size grows by the bar, to 320x524.

Exit status: 0 ok or incomplete, 1 when the calculation has no answer
(the display shows Error), 2 for a bad argument or an unknown key, 3
when --render can't read the theme or write the file.

Set ALIAS_CALC_TRACE=1 to print the window's startup timings, and
ALIAS_CALC_A11Y=1 to load the accessibility tree without a screen reader.";

#[derive(Debug, PartialEq)]
enum Input {
    Keys(String),
    Eval(String),
}

/// The window's size when `--size` isn't given: the window's own default.
pub const RENDER_SIZE: (u32, u32) = (320, 480);
/// The largest side `--size` takes, and the most pixels: 4096x4096 holds
/// about 220 MB while it's drawn and encoded, so a typo can't ask for
/// gigabytes.
const MAX_SIDE: u32 = 8192;
const MAX_PIXELS: u64 = 4096 * 4096;

/// What the arguments ask for.
#[derive(Debug, PartialEq)]
struct Options {
    /// None only with `--render`: a new calculator.
    input: Option<Input>,
    json: bool,
    render: Option<Render>,
}

#[derive(Debug, PartialEq)]
struct Render {
    path: PathBuf,
    size: (u32, u32),
    theme: Option<PathBuf>,
    /// `--frame`: the title bar on top.
    frame: bool,
}

/// What the calculator shows after the keys.
#[derive(Debug, PartialEq)]
struct Outcome {
    expression: String,
    display: String,
    /// The result without separators, only after `=` gave an answer.
    result: Option<String>,
    status: &'static str,
}

/// Runs `--keys`/`--eval` from the arguments after the program name.
pub fn run(args: impl IntoIterator<Item = String>) -> ExitCode {
    let options = match parse(args) {
        Ok(Some(parsed)) => parsed,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(err) => {
            eprintln!("alias-calc: {err} (try --help)");
            return ExitCode::from(2);
        }
    };
    // A picture of a new calculator is a fine thing to ask for, even as
    // `--keys ""` from a script.
    let rendering = options.render.is_some();
    let keys = match options
        .input
        .as_ref()
        .map(|input| keys_of(input, rendering))
        .transpose()
    {
        Ok(keys) => keys.unwrap_or_default(),
        Err(err) => {
            eprintln!("alias-calc: {err}");
            return ExitCode::from(2);
        }
    };
    let calc = press_all(&keys);
    if let Some(render) = &options.render
        && let Err(err) = render_to_file(&calc, render)
    {
        eprintln!("alias-calc: {err}");
        return ExitCode::from(3);
    }
    let outcome = outcome_of(&calc);
    if options.json {
        println!("{}", to_json(&outcome));
    } else {
        println!("{}", outcome.display);
    }
    if outcome.status == "error" {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// What the arguments ask for, or `None` for `--help`.
fn parse(args: impl IntoIterator<Item = String>) -> Result<Option<Options>, String> {
    let mut input = None;
    let mut json = false;
    let (mut path, mut size, mut theme) = (None, None, None);
    let mut frame = false;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--json" {
            json = true;
            continue;
        }
        if arg == "--frame" {
            frame = true;
            continue;
        }
        if arg == "--help" || arg == "-h" {
            return Ok(None);
        }
        if !matches!(
            arg.as_str(),
            "--keys" | "--eval" | "--render" | "--size" | "--theme"
        ) {
            return Err(format!("unknown argument {arg:?}"));
        }
        let Some(value) = args.next() else {
            return Err(format!("{arg} needs a value"));
        };
        let once = |taken: bool| {
            if taken {
                Err(format!("{arg} is given twice"))
            } else {
                Ok(())
            }
        };
        match arg.as_str() {
            "--keys" | "--eval" => {
                if input.is_some() {
                    return Err("give one of --keys or --eval, once".into());
                }
                input = Some(if arg == "--keys" {
                    Input::Keys(value)
                } else {
                    Input::Eval(value)
                });
            }
            "--render" => {
                once(path.is_some())?;
                path = Some(PathBuf::from(value));
            }
            "--size" => {
                once(size.is_some())?;
                size = Some(parse_size(&value)?);
            }
            _ => {
                once(theme.is_some())?;
                theme = Some(PathBuf::from(value));
            }
        }
    }
    let render = match path {
        Some(path) => Some(Render {
            path,
            size: size.unwrap_or(if frame {
                (
                    RENDER_SIZE.0,
                    RENDER_SIZE.1 + crate::titlebar::height(1.0) as u32,
                )
            } else {
                RENDER_SIZE
            }),
            theme,
            frame,
        }),
        None if size.is_some() || theme.is_some() || frame => {
            return Err("--size, --theme and --frame need --render".into());
        }
        None => None,
    };
    if input.is_none() && render.is_none() {
        return Err("--json needs --keys, --eval or --render".into());
    }
    Ok(Some(Options {
        input,
        json,
        render,
    }))
}

/// `WxH`, each side 1 to MAX_SIDE, and MAX_PIXELS at most.
fn parse_size(text: &str) -> Result<(u32, u32), String> {
    let bad = || {
        format!(
            "--size {text:?}: give WxH, like 320x480, each side 1 to {MAX_SIDE}, \
             {MAX_PIXELS} pixels at most"
        )
    };
    let (w, h) = text.split_once(['x', 'X']).ok_or_else(bad)?;
    let side = |v: &str| {
        v.parse::<u32>()
            .ok()
            .filter(|n| (1..=MAX_SIDE).contains(n))
            .ok_or_else(bad)
    };
    let (w, h) = (side(w)?, side(h)?);
    if w as u64 * h as u64 > MAX_PIXELS {
        return Err(bad());
    }
    Ok((w, h))
}

/// The keys an input presses, refusing input that presses none unless
/// `allow_empty`.
fn keys_of(input: &Input, allow_empty: bool) -> Result<Vec<Key>, String> {
    let keys = match input {
        Input::Keys(text) => press_words(text)?,
        Input::Eval(text) => press_expression(text)?,
    };
    if keys.is_empty() && !allow_empty {
        return Err("nothing to press".into());
    }
    Ok(keys)
}

fn press_all(keys: &[Key]) -> Calc {
    let mut calc = Calc::new();
    for &key in keys {
        calc.press(key);
    }
    calc
}

#[cfg(test)]
fn evaluate(input: &Input) -> Result<Outcome, String> {
    Ok(outcome_of(&press_all(&keys_of(input, false)?)))
}

fn outcome_of(calc: &Calc) -> Outcome {
    let status = if calc.is_error() {
        "error"
    } else if calc.has_result() {
        "ok"
    } else {
        "incomplete"
    };
    Outcome {
        expression: calc.expression(),
        display: calc.display(),
        result: calc.has_result().then(|| calc.copy_text()),
        status,
    }
}

/// `--render`: draws the window and writes the PNG.
fn render_to_file(calc: &Calc, render: &Render) -> Result<(), String> {
    let palette = match &render.theme {
        Some(path) => theme::load_file(path)?,
        None => Palette::default(),
    };
    let png = render_png(calc, render.size, &palette, render.frame);
    std::fs::write(&render.path, png)
        .map_err(|err| format!("can't write {}: {err}", render.path.display()))
}

/// The window as it would look for `calc`, at scale 1 with the default
/// text size: nothing pressed, no focus ring and no "Copied". With
/// `frame`, the title bar of an active window is on top.
fn render_png(calc: &Calc, (width, height): (u32, u32), palette: &Palette, frame: bool) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let mut argb = vec![0u8; w * h * 4];
    let mut fonts = Fonts::load();
    let expression = calc.expression();
    let display = calc.display();
    let view = View {
        expression: &expression,
        display: &display,
        pressed: None,
        notice: None,
        focus: None,
        text_scale: 1.0,
    };
    let bar = titlebar::Bar::default();
    titlebar::draw_window(
        &mut argb,
        (w, h),
        &mut fonts,
        palette,
        &view,
        (width as f32, height as f32),
        1.0,
        frame.then_some((&bar, titlebar::Looks::default())),
    );
    // ARGB8888 is B, G, R, A in memory.
    let rgb: Vec<u8> = argb
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|px| [px[2], px[1], px[0]])
        .collect();
    png::encode(&rgb, width, height)
}

/// `--keys`: key names separated by spaces, or whole numbers like 12.5.
fn press_words(text: &str) -> Result<Vec<Key>, String> {
    let mut keys = Vec::new();
    for word in text.split_whitespace() {
        if let Some(key) = key_named(word) {
            keys.push(key);
        } else if word.chars().all(|c| c.is_ascii_digit() || c == '.')
            && word.matches('.').count() <= 1
        {
            // A whole number is its digits pressed in turn.
            keys.extend(word.chars().filter_map(char_key));
        } else {
            return Err(format!("unknown key {word:?}"));
        }
    }
    Ok(keys)
}

/// A piece of an `--eval` expression.
#[derive(Debug, PartialEq)]
enum Token {
    Number(String),
    Key(Key),
}

/// `--eval`: an expression, checked as a whole before any key is pressed.
///
/// The keypad quietly corrects some input: an operator after an operator
/// replaces it, a second point is ignored, a digit after `%` starts a new
/// entry, and digits past 16 are dropped. Pressing an expression's
/// characters in turn would hide those changes behind an `ok`, so only this
/// shape is taken, and anything else exits 2:
///
/// `[-] number (operator [-] number)* [=]`
///
/// A leading minus is pressed as the keypad's minus (`-3^2` is `0 − 3 ^ 2`,
/// -9). A minus after an operator is a negative sign (`2*-3` is -6), but not
/// before `^`, where it would square the sign too (`2*-3^2` would be 18).
/// `%` is refused: on the keypad it means a percent of the running total
/// after `+` or `-` (`50+10%` is 55), which no written expression means.
/// `--keys` presses it as the keypad does.
fn press_expression(text: &str) -> Result<Vec<Key>, String> {
    let refuse = |why: &str| Err(format!("--eval {text:?}: {why}"));

    let mut tokens = Vec::new();
    let mut number = String::new();
    for c in text.chars() {
        if c.is_ascii_digit() || c == '.' {
            number.push(c);
            continue;
        }
        if !number.is_empty() {
            tokens.push(Token::Number(std::mem::take(&mut number)));
        }
        if c.is_whitespace() {
            continue;
        }
        match char_key(c) {
            Some(key) => tokens.push(Token::Key(key)),
            None => return refuse(&format!("unknown key {c:?}")),
        }
    }
    if !number.is_empty() {
        tokens.push(Token::Number(number));
    }
    if tokens.is_empty() {
        return Ok(Vec::new());
    }

    let minus = Token::Key(Key::Op(Op::Sub));
    let mut keys = Vec::new();
    let mut i = 0;
    loop {
        // An operand: an optional minus and a number.
        // A minus here is a negative sign, unless it starts the expression.
        let signed = i > 0 && tokens.get(i) == Some(&minus);
        if tokens.get(i) == Some(&minus) {
            keys.push(if signed { Key::Sign } else { Key::Op(Op::Sub) });
            i += 1;
        }
        let Some(Token::Number(digits)) = tokens.get(i) else {
            return refuse("expected a number");
        };
        if let Err(why) = press_number(digits, &mut keys) {
            return refuse(&why);
        }
        i += 1;
        if signed && tokens.get(i) == Some(&Token::Key(Key::Op(Op::Pow))) {
            return refuse("a negative number before ^ is ambiguous; use --keys");
        }
        // Then the end, a final =, or an operator and another operand.
        match tokens.get(i) {
            None => break,
            Some(Token::Key(Key::Equals)) if i + 1 == tokens.len() => break,
            Some(Token::Key(Key::Equals)) => return refuse("= can only come last"),
            Some(Token::Key(Key::Op(op))) => {
                keys.push(Key::Op(*op));
                i += 1;
            }
            Some(Token::Number(_)) => return refuse("a space inside a number"),
            Some(Token::Key(Key::Percent)) => {
                return refuse("% is the keypad's percent; use --keys for it");
            }
            Some(Token::Key(_)) => return refuse("expected an operator"),
        }
    }
    keys.push(Key::Equals);
    Ok(keys)
}

/// Presses a number's digits, refusing one the keypad would change.
fn press_number(digits: &str, keys: &mut Vec<Key>) -> Result<(), String> {
    if digits.matches('.').count() > 1 {
        return Err(format!("{digits:?} has two points"));
    }
    if !digits.bytes().any(|b| b.is_ascii_digit()) {
        return Err("a point without digits".into());
    }
    // As the keypad holds it: leading zeros dropped, ".5" as "0.5".
    let trimmed = digits.trim_start_matches('0');
    let entry = if trimmed.starts_with('.') {
        format!("0{trimmed}")
    } else {
        trimmed.to_string()
    };
    if significant_digits(&entry) > EXACT_DIGITS as usize {
        return Err(format!(
            "{digits:?} has more than {EXACT_DIGITS} significant digits"
        ));
    }
    keys.extend(digits.chars().filter_map(char_key));
    Ok(())
}

fn char_key(c: char) -> Option<Key> {
    key_named(c.encode_utf8(&mut [0; 4]))
}

fn to_json(outcome: &Outcome) -> String {
    let result = match &outcome.result {
        Some(text) => json_string(text),
        None => "null".into(),
    };
    format!(
        "{{\"expression\":{},\"result\":{},\"display\":{},\"status\":{}}}",
        json_string(&outcome.expression),
        result,
        json_string(&outcome.display),
        json_string(outcome.status),
    )
}

/// A JSON string literal. The crate has no serde, to stay small.
fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn keys(text: &str) -> Outcome {
        evaluate(&Input::Keys(text.into())).unwrap()
    }

    fn eval(text: &str) -> Outcome {
        evaluate(&Input::Eval(text.into())).unwrap()
    }

    #[test]
    fn keys_give_the_result() {
        let out = keys("12 + 3 =");
        assert_eq!(out.status, "ok");
        assert_eq!(out.result.as_deref(), Some("15"));
        assert_eq!(out.display, "15");
        assert_eq!(out.expression, "12 + 3");
    }

    #[test]
    fn eval_presses_equals_and_follows_precedence() {
        let out = eval("2+3*4");
        assert_eq!(out.status, "ok");
        assert_eq!(out.result.as_deref(), Some("14"));
        // An expression that already ends in = isn't evaluated twice.
        assert_eq!(eval("2+3*4=").result.as_deref(), Some("14"));
        // x is times, as on the keyboard.
        assert_eq!(eval("2x3").result.as_deref(), Some("6"));
    }

    #[test]
    fn display_has_separators_and_result_does_not() {
        let out = eval("1234567");
        assert_eq!(out.display, "1,234,567");
        assert_eq!(out.result.as_deref(), Some("1234567"));
    }

    #[test]
    fn exact_decimals() {
        assert_eq!(eval("0.1+0.2").result.as_deref(), Some("0.3"));
    }

    #[test]
    fn no_answer_is_an_error() {
        let out = eval("1/0");
        assert_eq!(out.status, "error");
        assert_eq!(out.result, None);
        assert_eq!(out.display, "Error");
    }

    #[test]
    fn without_equals_is_incomplete() {
        let out = keys("1 + 2");
        assert_eq!(out.status, "incomplete");
        assert_eq!(out.result, None);
        assert_eq!(out.display, "2");
    }

    #[test]
    fn named_keys_work() {
        assert_eq!(keys("5 sign =").result.as_deref(), Some("-5"));
        assert_eq!(keys("12 backspace =").result.as_deref(), Some("1"));
        assert_eq!(keys("9 clear 4 =").result.as_deref(), Some("4"));
    }

    #[test]
    fn unknown_keys_are_refused() {
        assert!(evaluate(&Input::Keys("1 + two".into())).is_err());
        assert!(evaluate(&Input::Keys("1.2.3 =".into())).is_err());
        assert!(evaluate(&Input::Eval("(1+2)".into())).is_err());
    }

    #[test]
    fn eval_minus_after_an_operator_is_a_negative_sign() {
        assert_eq!(eval("2*-3").result.as_deref(), Some("-6"));
        assert_eq!(eval("2^-1").result.as_deref(), Some("0.5"));
        assert_eq!(eval("10 / -2").result.as_deref(), Some("-5"));
        assert_eq!(eval("2--3").result.as_deref(), Some("5"));
    }

    #[test]
    fn eval_refuses_what_the_keypad_would_change() {
        for text in [
            "2*/3",
            "2+*3",
            "2*--3",
            "1 2",
            "1. 5",
            "1.5.2",
            "1.2.3+1",
            "2*-",
            "2*-=",
            "2-",
            "2+",
            "*3",
            "2+3=4",
            "2==3",
            "5%2",
            "%",
            ".",
            "2*-3^2",
            "2^-3^2",
            "-",
            "12345678901234567890+1",
            "-5%",
            "2*-3%^2",
            "50+10%",
            "5%",
        ] {
            assert!(
                evaluate(&Input::Eval(text.into())).is_err(),
                "{text} should be refused"
            );
        }
        // Sixteen digits are kept; leading zeros don't count.
        assert_eq!(
            eval("0001234567890123456").result.as_deref(),
            Some("1234567890123456")
        );
        assert_eq!(eval("-3^2").result.as_deref(), Some("-9"));
        assert_eq!(eval("2*-.5").result.as_deref(), Some("-1"));
        // Spaces between a number and an operator are fine.
        assert_eq!(eval(" 12 + 3 ").result.as_deref(), Some("15"));
    }

    #[test]
    fn empty_input_is_refused() {
        assert!(evaluate(&Input::Keys("  ".into())).is_err());
        assert!(evaluate(&Input::Eval("".into())).is_err());
    }

    #[test]
    fn keys_stay_as_the_keypad_has_them() {
        // --keys presses exactly what it's given, so an operator after an
        // operator replaces it, as on the keypad.
        assert_eq!(keys("2 * - 3 =").result.as_deref(), Some("-1"));
    }

    #[test]
    fn parses_arguments() {
        assert_eq!(
            parse(args(&["--keys", "1 =", "--json"])),
            Ok(Some(Options {
                input: Some(Input::Keys("1 =".into())),
                json: true,
                render: None
            }))
        );
        assert_eq!(parse(args(&["--keys", "1 =", "--help"])), Ok(None));
        assert_eq!(
            parse(args(&["--eval", "1"])),
            Ok(Some(Options {
                input: Some(Input::Eval("1".into())),
                json: false,
                render: None
            }))
        );
        assert!(parse(args(&["--json"])).is_err());
        assert!(parse(args(&["--keys"])).is_err());
        assert!(parse(args(&["--keys", "1", "--eval", "2"])).is_err());
        assert!(parse(args(&["--keys", "1", "--what"])).is_err());
    }

    #[test]
    fn parses_render_options() {
        let render = |list: &[&str]| parse(args(list)).map(|o| o.and_then(|o| o.render));
        assert_eq!(
            render(&["--render", "a.png"]),
            Ok(Some(Render {
                path: "a.png".into(),
                size: RENDER_SIZE,
                theme: None,
                frame: false,
            }))
        );
        // The frame's bar is added to the default size, never to a given one.
        assert_eq!(
            render(&["--render", "a.png", "--frame"]),
            Ok(Some(Render {
                path: "a.png".into(),
                size: (320, 524),
                theme: None,
                frame: true,
            }))
        );
        assert_eq!(
            render(&["--render", "a.png", "--frame", "--size", "400x600"])
                .map(|r| r.map(|r| r.size)),
            Ok(Some((400, 600)))
        );
        assert!(parse(args(&["--keys", "1", "--frame"])).is_err());
        assert_eq!(
            render(&[
                "--keys", "1", "--render", "a.png", "--size", "640x900", "--theme", "c.toml"
            ]),
            Ok(Some(Render {
                path: "a.png".into(),
                size: (640, 900),
                theme: Some("c.toml".into()),
                frame: false,
            }))
        );
        // A new calculator needs no keys.
        assert!(
            parse(args(&["--render", "a.png"]))
                .unwrap()
                .unwrap()
                .input
                .is_none()
        );
        assert_eq!(parse_size("4096x4096"), Ok((4096, 4096)));
        assert_eq!(parse_size("8192x2048"), Ok((8192, 2048)));
        // Empty keys draw a new calculator, but print nothing without --render.
        assert_eq!(keys_of(&Input::Keys(" ".into()), true), Ok(Vec::new()));
        assert!(keys_of(&Input::Keys(" ".into()), false).is_err());
        for bad in [
            &["--size", "320x480"][..],
            &["--theme", "c.toml"],
            &["--keys", "1", "--size", "320x480"],
            &["--render", "a.png", "--size", "320"],
            &["--render", "a.png", "--size", "0x480"],
            &["--render", "a.png", "--size", "320x99999"],
            &["--render", "a.png", "--size", "-1x480"],
            &["--render", "a.png", "--size", "8192x8192"],
            &["--render", "a.png", "--render", "b.png"],
            &["--render"],
        ] {
            assert!(parse(args(bad)).is_err(), "{bad:?}");
        }
    }

    /// The window for each state, compared with the PNGs in tests/render.
    /// `ALIAS_CALC_BLESS=1 cargo test render_matches` saves new ones after a
    /// deliberate change; look at them before committing.
    #[test]
    fn render_matches_the_saved_images() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/render");
        let bless = std::env::var_os("ALIAS_CALC_BLESS").is_some();
        let mut failures = Vec::new();
        for (name, keys) in [
            ("empty", ""),
            ("result", "1234 * 5.5 ="),
            ("error", "1 / 0 ="),
        ] {
            let calc = press_all(&press_words(keys).unwrap());
            let png = render_png(&calc, RENDER_SIZE, &Palette::default(), false);
            let path = dir.join(format!("{name}.png"));
            if bless {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(&path, &png).unwrap();
                continue;
            }
            let (_, _, got) = png::decode(&png).unwrap();
            let saved = std::fs::read(&path).unwrap_or_else(|e| {
                panic!("{}: {e} (ALIAS_CALC_BLESS=1 makes it)", path.display())
            });
            let (w, h, want) = png::decode(&saved).unwrap();
            assert_eq!((w, h), RENDER_SIZE, "{name}");
            // Glyph edges may round a step differently on another CPU, so a
            // channel may be off by 2; more than 16 such pixels is a change
            // (one changed key label is about a hundred).
            let off = got
                .as_chunks::<3>()
                .0
                .iter()
                .zip(want.as_chunks::<3>().0)
                .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 2))
                .count();
            if off > 16 {
                // Beside the saved one (ignored by git), to compare.
                let actual = dir.join(format!("{name}.actual.png"));
                std::fs::write(&actual, &png).unwrap();
                failures.push(format!(
                    "{name}: {off} pixels differ; drawn now: {}",
                    actual.display()
                ));
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn json_shape() {
        assert_eq!(
            to_json(&eval("1/0")),
            r#"{"expression":"1 ÷ 0","result":null,"display":"Error","status":"error"}"#
        );
        assert_eq!(json_string("a\"b\\c\n\u{1}"), r#""a\"b\\c\n\u0001""#);
    }
}
