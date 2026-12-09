//! The command line: `--keys` and `--eval` run the real engine without a
//! window and print what the calculator would show, as text or JSON. It's
//! for scripts and agents, which can then check a calculation the way a
//! person sees it.

use std::process::ExitCode;

use crate::engine::{Calc, Key, key_named};

pub const USAGE: &str = "\
Usage: alias-calc
       alias-calc --keys KEYS [--json]
       alias-calc --eval EXPRESSION [--json]

  --keys KEYS        Press keys separated by spaces, as the keypad does:
                     digits (or whole numbers like 12.5), + - * x / ^ = % .,
                     sign, backspace and clear. Example: \"12 + 3 =\"
  --eval EXPRESSION  Press each character of EXPRESSION, then =.
                     Example: \"2+3*4\"
  --json             Print {\"expression\",\"result\",\"display\",\"status\"}.
                     status is ok, error or incomplete; result is null
                     unless status is ok.

Exit status: 0 ok or incomplete, 1 when the calculation has no answer
(the display shows Error), 2 for a bad argument or an unknown key.

Set ALIAS_CALC_TRACE=1 to print startup timings.";

#[derive(Debug, PartialEq)]
enum Input {
    Keys(String),
    Eval(String),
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
    let (input, json) = match parse(args) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("alias-calc: {err} (try --help)");
            return ExitCode::from(2);
        }
    };
    let outcome = match evaluate(&input) {
        Ok(outcome) => outcome,
        Err(err) => {
            eprintln!("alias-calc: {err}");
            return ExitCode::from(2);
        }
    };
    if json {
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

fn parse(args: impl IntoIterator<Item = String>) -> Result<(Input, bool), String> {
    let mut input = None;
    let mut json = false;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let make: fn(String) -> Input = match arg.as_str() {
            "--json" => {
                json = true;
                continue;
            }
            "--keys" => Input::Keys,
            "--eval" => Input::Eval,
            other => return Err(format!("unknown argument {other:?}")),
        };
        let Some(value) = args.next() else {
            return Err(format!("{arg} needs a value"));
        };
        if input.is_some() {
            return Err("give one of --keys or --eval, once".into());
        }
        input = Some(make(value));
    }
    match input {
        Some(input) => Ok((input, json)),
        None => Err("--json needs --keys or --eval".into()),
    }
}

fn evaluate(input: &Input) -> Result<Outcome, String> {
    let mut keys = Vec::new();
    match input {
        Input::Keys(text) => {
            for word in text.split_whitespace() {
                if let Some(key) = key_named(word) {
                    keys.push(key);
                } else if word.chars().all(|c| c.is_ascii_digit() || c == '.') {
                    // A whole number is its digits pressed in turn.
                    keys.extend(
                        word.chars()
                            .filter_map(|c| key_named(c.encode_utf8(&mut [0; 4]))),
                    );
                } else {
                    return Err(format!("unknown key {word:?}"));
                }
            }
        }
        Input::Eval(text) => {
            for c in text.chars().filter(|c| !c.is_whitespace()) {
                match key_named(c.encode_utf8(&mut [0; 4])) {
                    Some(key) => keys.push(key),
                    None => return Err(format!("unknown key {c:?} in --eval")),
                }
            }
            if keys.last() != Some(&Key::Equals) {
                keys.push(Key::Equals);
            }
        }
    }

    let mut calc = Calc::new();
    for key in keys {
        calc.press(key);
    }
    let status = if calc.is_error() {
        "error"
    } else if calc.has_result() {
        "ok"
    } else {
        "incomplete"
    };
    Ok(Outcome {
        expression: calc.expression(),
        display: calc.display(),
        result: calc.has_result().then(|| calc.copy_text()),
        status,
    })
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
        assert!(evaluate(&Input::Eval("(1+2)".into())).is_err());
    }

    #[test]
    fn parses_arguments() {
        assert_eq!(
            parse(args(&["--keys", "1 =", "--json"])),
            Ok((Input::Keys("1 =".into()), true))
        );
        assert_eq!(
            parse(args(&["--eval", "1"])),
            Ok((Input::Eval("1".into()), false))
        );
        assert!(parse(args(&["--json"])).is_err());
        assert!(parse(args(&["--keys"])).is_err());
        assert!(parse(args(&["--keys", "1", "--eval", "2"])).is_err());
        assert!(parse(args(&["--keys", "1", "--what"])).is_err());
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
