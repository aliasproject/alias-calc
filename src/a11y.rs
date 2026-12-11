//! Screen reader support. AccessKit, which speaks AT-SPI to Orca, lives in
//! a separate library (`a11y/`, `libalias_calc_a11y.so`) that's loaded with
//! dlopen only when a screen reader is running, checked once after the
//! first frame, or when `ALIAS_CALC_A11Y=1` asks for it (a test driver
//! working through AT-SPI, with no screen reader). Without either,
//! alias-calc stays one thread, 1 MB and 2.4 MiB; with one, the library adds
//! three threads and about 2 MiB. Starting Orca later means relaunching the
//! calculator: watching for it would cost a wakeup or a D-Bus connection
//! for everyone else.
//!
//! The library's thread queues requests and writes to an eventfd that the
//! event loop polls, so the calculator's state is only ever touched on the
//! main thread.

use std::ffi::{CStr, CString, c_char, c_void};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use rustix::event::{EventfdFlags, eventfd};

use crate::engine::{Key, Op};
use crate::ui::{self, KEYS};

/// Whether to load the library: `ALIAS_CALC_A11Y=1` asks for it, `0` turns
/// it off, and otherwise it's whether a screen reader is running.
pub fn wanted() -> bool {
    asked(std::env::var_os("ALIAS_CALC_A11Y").as_deref()).unwrap_or_else(screen_reader_running)
}

/// What `ALIAS_CALC_A11Y` asks for: `Some(true)` for 1, `Some(false)` for 0,
/// and `None` (look for a screen reader) when unset or anything else.
fn asked(value: Option<&std::ffi::OsStr>) -> Option<bool> {
    match value?.as_encoded_bytes() {
        b"1" => Some(true),
        b"0" => Some(false),
        _ => None,
    }
}

/// Whether a screen reader is running: a process named `orca`. Reads only
/// each process's 16-byte `comm`.
pub fn screen_reader_running() -> bool {
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return false;
    };
    procs.flatten().any(|entry| {
        let name = entry.file_name();
        name.as_encoded_bytes().iter().all(u8::is_ascii_digit)
            && std::fs::read(entry.path().join("comm")).is_ok_and(|comm| is_screen_reader(&comm))
    })
}

fn is_screen_reader(comm: &[u8]) -> bool {
    comm.strip_suffix(b"\n").unwrap_or(comm) == b"orca"
}

/// What the screen reader asked for.
#[derive(Debug, PartialEq)]
pub enum Request {
    /// It wants the whole tree.
    Tree,
    /// Press the button.
    Press(Target),
    /// Move keyboard focus to the key.
    Focus((usize, usize)),
}

/// A button in the tree: a key on the keypad, or an action the keypad
/// doesn't draw, which otherwise only the keyboard has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Key((usize, usize)),
    /// `^`.
    Power,
    /// Ctrl+C.
    Copy,
    /// Ctrl+V.
    Paste,
}

/// The buttons after the keypad's, in this order, with no bounds: they
/// aren't drawn. Names a screen reader says, as for the keys.
const EXTRAS: [(Target, &str); 3] = [
    (Target::Power, "Power"),
    (Target::Copy, "Copy"),
    (Target::Paste, "Paste"),
];

/// What the screen reader is told.
pub struct State<'a> {
    pub expression: &'a str,
    pub display: &'a str,
    /// A status shown under the result ("Copied"), announced with it.
    pub notice: Option<&'a str>,
    /// Whether the result is an error.
    pub error: bool,
    /// The focused key, if any; otherwise the window has focus.
    pub focus: Option<(usize, usize)>,
    /// Each key's rectangle (x, y, width, height) in logical pixels.
    pub keys: [[(f32, f32, f32, f32); 4]; 5],
    pub size: (f32, f32),
}

/// The library's interface version (`ABI` in a11y/src/lib.rs).
const ABI: u32 = 3;
const LIBRARY: &str = "libalias_calc_a11y.so";
const REQUEST_TREE: u32 = 1;
const REQUEST_PRESS: u32 = 2;
const REQUEST_FOCUS: u32 = 3;
const COLUMNS: usize = 4;

/// The library's `Str`, `Button` and `State` (a11y/src/lib.rs).
#[repr(C)]
#[derive(Clone, Copy)]
struct Str {
    ptr: *const u8,
    len: usize,
}

impl From<&str> for Str {
    fn from(text: &str) -> Self {
        Self {
            ptr: text.as_ptr(),
            len: text.len(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Button {
    name: Str,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

#[repr(C)]
struct CState {
    title: Str,
    expression: Str,
    result: Str,
    status: Str,
    error: bool,
    buttons: *const Button,
    button_count: usize,
    focus: i32,
    width: f32,
    height: f32,
}

enum Bridge {}

type Start = unsafe extern "C" fn(i32) -> *mut Bridge;
type Next = unsafe extern "C" fn(*mut Bridge, *mut u32) -> u32;
type Update = unsafe extern "C" fn(*mut Bridge, *const CState);
type WindowFocused = unsafe extern "C" fn(*mut Bridge, bool);
type Abi = unsafe extern "C" fn() -> u32;

struct Library {
    start: Start,
    next: Next,
    update: Update,
    window_focused: WindowFocused,
}

const RTLD_NOW: i32 = 2;

unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
}

/// Where the library may be, in order: beside the binary (a build tree),
/// in `lib/alias-calc` beside the binary's `bin` (install.sh: `/usr` for the
/// package, `~/.local` for a user install), then the package's path.
fn library_paths() -> Vec<PathBuf> {
    let exe = std::env::current_exe().ok();
    candidates(exe.as_deref())
}

fn candidates(exe: Option<&std::path::Path>) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(dir) = exe.and_then(|e| e.parent()) {
        paths.push(dir.join(LIBRARY));
        if let Some(prefix) = dir.parent() {
            paths.push(prefix.join("lib/alias-calc").join(LIBRARY));
        }
    }
    let package = PathBuf::from("/usr/lib/alias-calc").join(LIBRARY);
    if !paths.contains(&package) {
        paths.push(package);
    }
    paths
}

impl Library {
    /// Loads the first library that loads and speaks this ABI, so a stale
    /// copy beside the binary doesn't hide the installed one. It's never
    /// unloaded: its thread runs until the process ends.
    fn load() -> Result<Self, String> {
        let mut errors = Vec::new();
        for path in library_paths().into_iter().filter(|p| p.exists()) {
            match Self::load_from(&path) {
                Ok(library) => return Ok(library),
                Err(err) => errors.push(err),
            }
        }
        if errors.is_empty() {
            errors.push(format!("{LIBRARY} not found"));
        }
        Err(errors.join("; "))
    }

    fn load_from(path: &std::path::Path) -> Result<Self, String> {
        let name = CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        // SAFETY: a NUL-terminated path; the library has no constructors
        // beyond Rust's own.
        let handle = unsafe { dlopen(name.as_ptr(), RTLD_NOW) };
        if handle.is_null() {
            return Err(last_error());
        }
        let symbol = |name: &CStr| {
            // SAFETY: a live handle and a NUL-terminated name.
            let found = unsafe { dlsym(handle, name.as_ptr()) };
            if found.is_null() {
                Err(format!(
                    "{} has no {}",
                    path.display(),
                    name.to_string_lossy()
                ))
            } else {
                Ok(found)
            }
        };
        // SAFETY: each symbol is the function a11y/src/lib.rs exports under
        // that name, with that signature, at the ABI checked first.
        unsafe {
            let abi = std::mem::transmute::<*mut c_void, Abi>(symbol(c"alias_calc_a11y_abi")?);
            let found = abi();
            if found != ABI {
                return Err(format!(
                    "{} speaks version {found}, not {ABI}",
                    path.display()
                ));
            }
            Ok(Self {
                start: std::mem::transmute::<*mut c_void, Start>(symbol(c"alias_calc_a11y_start")?),
                next: std::mem::transmute::<*mut c_void, Next>(symbol(c"alias_calc_a11y_next")?),
                update: std::mem::transmute::<*mut c_void, Update>(symbol(
                    c"alias_calc_a11y_update",
                )?),
                window_focused: std::mem::transmute::<*mut c_void, WindowFocused>(symbol(
                    c"alias_calc_a11y_window_focused",
                )?),
            })
        }
    }
}

fn last_error() -> String {
    // SAFETY: dlerror returns null or a NUL-terminated message.
    let message = unsafe { dlerror() };
    if message.is_null() {
        "dlopen failed".into()
    } else {
        // SAFETY: as above.
        unsafe { CStr::from_ptr(message) }
            .to_string_lossy()
            .into_owned()
    }
}

pub struct Access {
    library: Library,
    bridge: *mut Bridge,
    wake: OwnedFd,
}

impl Access {
    /// Loads the library and starts the bridge. `None`, with the reason on
    /// stderr, when it can't.
    pub fn start() -> Option<Self> {
        let started = (|| {
            let library = Library::load()?;
            let wake = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)
                .map_err(|e| e.to_string())?;
            // SAFETY: an open fd, which the library duplicates.
            let bridge = unsafe { (library.start)(wake.as_raw_fd()) };
            if bridge.is_null() {
                return Err("the bridge didn't start".to_string());
            }
            Ok(Self {
                library,
                bridge,
                wake,
            })
        })();
        started
            .map_err(|err| eprintln!("alias-calc: no screen reader support: {err}"))
            .ok()
    }

    /// Readable when there are requests.
    pub fn fd(&self) -> impl AsFd + '_ {
        self.wake.as_fd()
    }

    /// The requests waiting, oldest first. Call when the fd is readable.
    pub fn requests(&mut self) -> Vec<Request> {
        let mut count = [0u8; 8];
        let _ = rustix::io::read(&self.wake, &mut count);
        let mut requests = Vec::new();
        loop {
            let mut button = 0u32;
            // SAFETY: a live bridge and a writable u32.
            let kind = unsafe { (self.library.next)(self.bridge, &mut button) };
            let target = target_of_button(button as usize);
            requests.push(match (kind, target) {
                (REQUEST_TREE, _) => Request::Tree,
                (REQUEST_PRESS, Some(target)) => Request::Press(target),
                (REQUEST_FOCUS, Some(Target::Key(cell))) => Request::Focus(cell),
                // The extras aren't drawn, so there's no focus to move.
                (REQUEST_PRESS | REQUEST_FOCUS, _) => continue,
                _ => return requests,
            });
        }
    }

    /// Sends what's on screen, if a screen reader has asked for the tree.
    pub fn update(&mut self, state: &State) {
        let mut buttons = [Button {
            name: "".into(),
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        }; BUTTONS];
        for (index, button) in buttons.iter_mut().enumerate() {
            match target_of_button(index) {
                Some(Target::Key((row, col))) => {
                    let (x, y, width, height) = state.keys[row][col];
                    *button = Button {
                        name: spoken_name(ui::action((row, col))).into(),
                        x,
                        y,
                        width,
                        height,
                    };
                }
                Some(extra) => {
                    button.name = EXTRAS
                        .iter()
                        .find(|(t, _)| *t == extra)
                        .map_or("", |(_, name)| name)
                        .into();
                }
                None => {}
            }
        }
        let expression = spoken(state.expression);
        let result = spoken(state.display);
        let c = CState {
            title: crate::window::TITLE.into(),
            expression: expression.as_str().into(),
            result: result.as_str().into(),
            status: state.notice.unwrap_or("").into(),
            error: state.error,
            buttons: buttons.as_ptr(),
            button_count: buttons.len(),
            focus: state
                .focus
                .map_or(-1, |(row, col)| (row * COLUMNS + col) as i32),
            width: state.size.0,
            height: state.size.1,
        };
        // SAFETY: a live bridge; `c` and what it points to live for the call.
        unsafe { (self.library.update)(self.bridge, &c) };
    }

    pub fn window_focused(&mut self, focused: bool) {
        // SAFETY: a live bridge.
        unsafe { (self.library.window_focused)(self.bridge, focused) };
    }
}

/// Text as a screen reader should say it: symbols that Orca skips at its
/// default punctuation level become words ("7 − 2 =" is "7 minus 2
/// equals", "−5" is "minus 5"). Digits and separators pass through.
pub fn spoken(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    let words: Vec<String> = text.split(' ').map(exponent_in_words).collect();
    for c in words.join(" ").chars() {
        let word = match c {
            '+' => "plus",
            '−' | '-' => "minus",
            '×' | '*' => "times",
            '÷' | '/' => "divided by",
            '^' => "to the power of",
            '%' => "percent",
            '=' => "equals",
            _ => {
                out.push(c);
                continue;
            }
        };
        out.push(' ');
        out.push_str(word);
        out.push(' ');
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The engine's exponent form as words: `1.5e+20` is "1.5 times 10 to the
/// power of 20", `1e-05` is "1 times 10 to the power of minus 5". Anything
/// else is returned as it is.
fn exponent_in_words(word: &str) -> String {
    let Some((mantissa, exponent)) = word.split_once('e') else {
        return word.to_string();
    };
    let (sign, digits) = match exponent.as_bytes().first() {
        Some(b'-') => ("minus ", &exponent[1..]),
        Some(b'+') => ("", &exponent[1..]),
        _ => ("", exponent),
    };
    let number = |t: &str| {
        !t.is_empty()
            && t.bytes()
                .all(|b| b.is_ascii_digit() || b == b'.' || b == b',')
    };
    let mantissa_digits = mantissa.trim_start_matches(['-', '−']);
    if !number(mantissa_digits) || digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return word.to_string();
    }
    let digits = digits.trim_start_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    format!("{mantissa} times 10 to the power of {sign}{digits}")
}

/// Every button: the keypad's, then [`EXTRAS`].
const BUTTONS: usize = KEYS.len() * COLUMNS + EXTRAS.len();

/// What a button index is: the keypad in reading order, then the extras.
fn target_of_button(index: usize) -> Option<Target> {
    let keys = KEYS.len() * COLUMNS;
    if index < keys {
        return Some(Target::Key((index / COLUMNS, index % COLUMNS)));
    }
    EXTRAS.get(index - keys).map(|(target, _)| *target)
}

/// What a screen reader says for a key.
pub fn spoken_name(key: Key) -> &'static str {
    match key {
        Key::Digit(d) => ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"]
            .get(d as usize)
            .copied()
            .unwrap_or(""),
        Key::Point => "Point",
        Key::Op(Op::Add) => "Plus",
        Key::Op(Op::Sub) => "Minus",
        Key::Op(Op::Mul) => "Times",
        Key::Op(Op::Div) => "Divided by",
        Key::Op(Op::Pow) => "Power",
        Key::Equals => "Equals",
        Key::Percent => "Percent",
        Key::Sign => "Change sign",
        Key::Backspace => "Backspace",
        Key::Clear => "Clear",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_has_a_spoken_name() {
        let mut names = Vec::new();
        for (row, keys) in KEYS.iter().enumerate() {
            for col in 0..keys.len() {
                let name = spoken_name(ui::action((row, col)));
                // Words, not symbols: Orca reads "÷" unevenly.
                assert!(!name.is_empty());
                assert!(
                    name.chars().all(|c| c.is_ascii_alphanumeric() || c == ' '),
                    "{name}"
                );
                names.push(name);
            }
        }
        for name in [
            "Divided by",
            "Minus",
            "Plus",
            "Times",
            "Backspace",
            "Change sign",
            "Clear",
            "Equals",
            "Point",
        ] {
            assert!(names.contains(&name), "no {name}");
        }
        let mut unique = names.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), names.len(), "names repeat");
    }

    #[test]
    fn symbols_are_spoken_as_words() {
        assert_eq!(spoken("7 −"), "7 minus");
        assert_eq!(spoken("12 × 3 ÷ 4 ="), "12 times 3 divided by 4 equals");
        assert_eq!(spoken("−5"), "minus 5");
        assert_eq!(spoken("-1,234.5"), "minus 1,234.5");
        assert_eq!(spoken("2 ^ 8 + 50%"), "2 to the power of 8 plus 50 percent");
        assert_eq!(spoken("Error"), "Error");
        // The engine's exponent form, for very large and small results.
        assert_eq!(spoken("1e-05"), "1 times 10 to the power of minus 5");
        assert_eq!(spoken("1.5e+20"), "1.5 times 10 to the power of 20");
        assert_eq!(
            spoken("−2.5e+100"),
            "minus 2.5 times 10 to the power of 100"
        );
        assert_eq!(
            spoken("1e-05 × 3 ="),
            "1 times 10 to the power of minus 5 times 3 equals"
        );
        assert_eq!(spoken(""), "");
    }

    #[test]
    fn buttons_map_to_keys_in_reading_order_then_the_extras() {
        assert_eq!(target_of_button(0), Some(Target::Key((0, 0))));
        assert_eq!(target_of_button(7), Some(Target::Key((1, 3))));
        assert_eq!(target_of_button(19), Some(Target::Key((4, 3))));
        assert_eq!(target_of_button(20), Some(Target::Power));
        assert_eq!(target_of_button(21), Some(Target::Copy));
        assert_eq!(target_of_button(22), Some(Target::Paste));
        assert_eq!(target_of_button(23), None);
        assert_eq!(BUTTONS, 23);
        // Spoken names, unique across keys and extras.
        assert_eq!(EXTRAS[0].1, spoken_name(Key::Op(Op::Pow)));
        for (_, name) in EXTRAS {
            for (row, keys) in KEYS.iter().enumerate() {
                for col in 0..keys.len() {
                    assert_ne!(spoken_name(ui::action((row, col))), name);
                }
            }
        }
    }

    #[test]
    fn alias_calc_a11y_turns_the_library_on_or_off() {
        use std::ffi::OsStr;
        assert_eq!(asked(Some(OsStr::new("1"))), Some(true));
        assert_eq!(asked(Some(OsStr::new("0"))), Some(false));
        assert_eq!(asked(Some(OsStr::new("yes"))), None);
        assert_eq!(asked(Some(OsStr::new(""))), None);
        assert_eq!(asked(None), None);
    }

    #[test]
    fn finds_orca_by_its_process_name() {
        assert!(is_screen_reader(b"orca\n"));
        assert!(!is_screen_reader(b"orcax\n"));
        assert!(!is_screen_reader(b"alias-calc\n"));
    }

    #[test]
    fn looks_beside_the_binary_then_under_its_prefix() {
        let home = candidates(Some(std::path::Path::new("/home/m/.local/bin/alias-calc")));
        assert_eq!(
            home,
            [
                PathBuf::from("/home/m/.local/bin").join(LIBRARY),
                PathBuf::from("/home/m/.local/lib/alias-calc").join(LIBRARY),
                PathBuf::from("/usr/lib/alias-calc").join(LIBRARY),
            ]
        );
        // The package's own path isn't listed twice.
        let package = candidates(Some(std::path::Path::new("/usr/bin/alias-calc")));
        assert_eq!(package.len(), 2);
        let paths = library_paths();
        assert_eq!(
            paths.last().unwrap(),
            &PathBuf::from("/usr/lib/alias-calc").join(LIBRARY)
        );
        assert!(paths[0].ends_with(LIBRARY));
    }
}

#[cfg(test)]
mod budget {
    #[test]
    #[ignore = "a measurement: run with --release -- --ignored budget_"]
    fn budget_screen_reader_check() {
        let start = std::time::Instant::now();
        for _ in 0..20 {
            std::hint::black_box(super::screen_reader_running());
        }
        let each = start.elapsed() / 20;
        println!("screen reader check: {each:?}");
        // It runs after the first frame, before the first input is read.
        assert!(each.as_millis() < 5, "{each:?}");
    }
}
