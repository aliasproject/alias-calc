//! The desktop's own settings, for a desktop with no aliasOS or Omarchy
//! setting to follow (GNOME, KDE, COSMIC): its light or dark preference and
//! its text size, from the settings portal (org.freedesktop.portal.Settings)
//! on the session bus.
//!
//! - `org.freedesktop.appearance` `color-scheme`: 1 prefers dark, 2 prefers
//!   light, 0 no preference (dark, as before).
//! - `org.gnome.desktop.interface` `text-scaling-factor`: GNOME's Large
//!   Text and its scaling slider (1.0 is the default).
//! - On KDE Plasma (`XDG_CURRENT_DESKTOP` names KDE), the general font's
//!   point size in `kdeglobals` (`[General] font`) over Plasma's default of
//!   10 pt (ALI-3123): `~/.config/kdeglobals`, else the system's in
//!   `XDG_CONFIG_DIRS` (`/etc/xdg` by default), as KConfig layers them. The portal offers that font too, but as
//!   it was when the portal started: it never follows a change. So the file
//!   is read once at start, and again when Plasma announces a change on the
//!   same connection: `ConfigChanged` on `/kdeglobals` (kwriteconfig6
//!   --notify, and settings saved with KConfig's Notify flag), and
//!   `refreshFonts` on `/KDEPlatformTheme`, which System Settings' Fonts
//!   page sends on saving. Like the other settings, it's read from `$HOME`,
//!   not `XDG_CONFIG_HOME`.
//!
//! Read once before the window opens, only when an aliasOS or Omarchy
//! setting doesn't already decide, then watched: the connection stays open
//! with matches for SettingChanged and for the portal starting, as one more
//! fd in the event loop's poll, and costs no wakeups until something
//! changes. Calls are sent with NO_AUTO_START: a portal that isn't running
//! yet is never started by asking, and is heard when it starts.

use std::io;
use std::os::fd::BorrowedFd;
use std::os::unix::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use crate::dbus::{self, Bus, Message, RETURN, SIGNAL, Value};

/// The longest the first read waits, in all, before the window opens with
/// the defaults. A running portal answers in a few milliseconds.
pub const TIMEOUT: Duration = Duration::from_millis(25);

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SETTINGS: &str = "org.freedesktop.portal.Settings";

/// The settings read, as (namespace, key).
const READS: [(&str, &str); 2] = [
    ("org.freedesktop.appearance", "color-scheme"),
    ("org.gnome.desktop.interface", "text-scaling-factor"),
];

const MATCHES: [&str; 3] = [
    "type='signal',sender='org.freedesktop.portal.Desktop',path='/org/freedesktop/portal/desktop',\
interface='org.freedesktop.portal.Settings',member='SettingChanged',arg0='org.freedesktop.appearance'",
    "type='signal',sender='org.freedesktop.portal.Desktop',path='/org/freedesktop/portal/desktop',\
interface='org.freedesktop.portal.Settings',member='SettingChanged',arg0='org.gnome.desktop.interface'",
    // The portal starting or stopping.
    "type='signal',sender='org.freedesktop.DBus',path='/org/freedesktop/DBus',\
interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.freedesktop.portal.Desktop'",
];

/// Plasma's change announcements, matched only on KDE: any sender, as
/// Plasma's own apps listen for them.
const KDE_MATCHES: [&str; 2] = [
    "type='signal',path='/kdeglobals',interface='org.kde.kconfig.notify',member='ConfigChanged'",
    "type='signal',path='/KDEPlatformTheme',interface='org.kde.KDEPlatformTheme',member='refreshFonts'",
];

/// Plasma's default general font size, in points: Noto Sans 10
/// (plasma-integration's kfontsettingsdata.cpp, and the Fonts page's
/// fontssettings.kcfg).
const KDE_DEFAULT_PT: f32 = 10.0;

/// The kdeglobals files when the session is KDE Plasma's, in the order
/// KConfig layers them: the system's (`XDG_CONFIG_DIRS`, `/etc/xdg` by
/// default, the first the most important) then the user's. A later file's
/// font wins.
fn kdeglobals() -> Option<Vec<PathBuf>> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok()?;
    if !desktop.split(':').any(|d| d.eq_ignore_ascii_case("KDE")) {
        return None;
    }
    let dirs = std::env::var("XDG_CONFIG_DIRS")
        .ok()
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/etc/xdg".into());
    let mut paths: Vec<PathBuf> = dirs
        .split(':')
        .rev()
        .filter(|d| d.starts_with('/'))
        .map(|d| PathBuf::from(d).join("kdeglobals"))
        .collect();
    if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
        paths.push(PathBuf::from(home).join(".config/kdeglobals"));
    }
    Some(paths)
}

/// The text scale the kdeglobals files set: the general font's size over
/// Plasma's default, from the last file that sets the font. 1 when none
/// does, or the font it sets is sized in pixels: Plasma's default.
fn kde_scale(paths: &[PathBuf]) -> f32 {
    // The user's first: a system file is read only when the files above
    // it set no font.
    paths
        .iter()
        .rev()
        .find_map(|path| {
            std::fs::read_to_string(path)
                .ok()
                .and_then(|text| general_font(&text))
        })
        .flatten()
        .map_or(1.0, |pt| pt / KDE_DEFAULT_PT)
}

#[cfg(test)]
fn general_font_pt(text: &str) -> Option<f32> {
    general_font(text).flatten()
}

/// `[General] font`, as KConfig writes it: None when the file doesn't set
/// it, else its point size. The value is a QFont string, family first, then
/// the size in points (-1 when it's set in pixels, which isn't followed:
/// Some(None)). Flags such as `[$i]` on the group or key are allowed; a
/// translated value (`font[de]`) and subgroups (`[General][Sub]`) aren't
/// the key. The last one wins, as in KConfig.
fn general_font(text: &str) -> Option<Option<f32>> {
    let mut in_general = false;
    let mut pt = None;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_general = line == "[General]"
                || line
                    .strip_prefix("[General]")
                    .is_some_and(|rest| rest.starts_with("[$"));
            continue;
        }
        if !in_general {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let (name, flags) = key.split_once('[').unwrap_or((key, "$"));
        if name.trim() != "font" || !flags.starts_with('$') {
            continue;
        }
        pt = Some(
            value
                .split(',')
                .nth(1)
                .and_then(|v| v.trim().parse::<f32>().ok())
                .filter(|v| v.is_finite() && *v > 0.0),
        );
    }
    pt
}

/// What the desktop says. None where it says nothing (no portal, no such
/// setting, or no preference).
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Some(true) prefers light, Some(false) prefers dark.
    pub light: Option<bool>,
    /// GNOME's text-scaling-factor, or on KDE Plasma the general font's
    /// size over its default.
    pub text_scale: Option<f32>,
}

impl Settings {
    fn set(&mut self, read: usize, value: Option<Value>) {
        match (read, value) {
            (0, Some(Value::U32(0))) => self.light = None,
            (0, Some(Value::U32(1))) => self.light = Some(false),
            (0, Some(Value::U32(2))) => self.light = Some(true),
            (1, Some(Value::F64(f))) if f.is_finite() && f > 0.0 => {
                self.text_scale = Some(f as f32)
            }
            _ => {}
        }
    }
}

/// A connection watching the desktop's settings.
pub struct Desktop {
    bus: Bus,
    /// The Reads in flight: the serial of the first, and what's come back.
    pending: Option<(u32, Settings)>,
    /// Which Reads have answered, bit n for the nth: a bus may answer
    /// them in any order.
    answered: u8,
    /// A signal came while Reads were in flight: read again once they're in.
    again: bool,
    /// The settings last answered. A Read that fails (the portal stopping)
    /// or answers something odd keeps its value from here.
    known: Settings,
    /// On KDE Plasma, the kdeglobals files, and the text scale they set
    /// when last read.
    kde: Option<(Vec<PathBuf>, f32)>,
}

impl Desktop {
    /// Connects, reads both settings, and waits up to `TIMEOUT` for the
    /// answers: the connection (to keep watching) and the settings. A
    /// portal that hasn't answered by then reads as no settings for now,
    /// and its answer comes through `changed`. None when there's no
    /// session bus.
    pub fn connect() -> Option<(Desktop, Settings)> {
        Desktop::connect_at(dbus::addresses(), kdeglobals())
    }

    fn connect_at(
        addresses: Vec<SocketAddr>,
        kdeglobals: Option<Vec<PathBuf>>,
    ) -> Option<(Desktop, Settings)> {
        let run = || -> io::Result<(Desktop, Settings)> {
            let mut desktop = Desktop {
                bus: Bus::open_at(addresses, TIMEOUT)?,
                pending: None,
                answered: 0,
                again: false,
                known: Settings::default(),
                kde: None,
            };
            let mut out = Vec::new();
            desktop.bus.hello(&mut out);
            for rule in MATCHES {
                desktop.bus.add_match(&mut out, rule);
            }
            if let Some(paths) = kdeglobals {
                // Matched before the files are read, so a change made
                // while they're read is still heard.
                for rule in KDE_MATCHES {
                    desktop.bus.add_match(&mut out, rule);
                }
                desktop.bus.send(&out)?;
                out.clear();
                let scale = kde_scale(&paths);
                desktop.kde = Some((paths, scale));
            }
            desktop.ask(&mut out);
            desktop.bus.send(&out)?;
            let mut settings = loop {
                match desktop.bus.next() {
                    Ok(msg) => {
                        if let Some(settings) = desktop.handle(msg)? {
                            break settings;
                        }
                    }
                    // Slow: the defaults for now, and keep watching.
                    Err(e) if dbus::not_yet(&e) => break desktop.with_kde(Settings::default()),
                    Err(e) => return Err(e),
                }
            };
            desktop.bus.watch()?;
            // An answer or change may already be read in: the fd won't
            // poll readable for it again.
            if let Some(now) = desktop.changed()? {
                settings = now;
            }
            Ok((desktop, settings))
        };
        run().ok()
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.bus.fd()
    }

    /// After the fd polls readable: the settings, if a change was answered.
    /// Err when the bus went away (stop watching).
    pub fn changed(&mut self) -> io::Result<Option<Settings>> {
        let mut seen = None;
        loop {
            match self.bus.next() {
                Ok(msg) => {
                    if let Some(settings) = self.handle(msg)? {
                        seen = Some(settings);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(seen),
                Err(e) => return Err(e),
            }
        }
    }

    /// A reply to a Read, or a signal from any match: the portal's are
    /// answered with fresh Reads, and Plasma's by reading kdeglobals again,
    /// so no signal's body needs reading. Some(settings) once every reply
    /// is in, or when Plasma's font changed with no Reads out.
    fn handle(&mut self, msg: Message) -> io::Result<Option<Settings>> {
        if msg.kind == SIGNAL
            && matches!(
                msg.member.as_deref(),
                Some(b"ConfigChanged" | b"refreshFonts")
            )
        {
            // Plasma's: read kdeglobals again. Only a new size is a
            // change; Reads in flight pick it up when they're answered.
            let Some((paths, scale)) = &mut self.kde else {
                return Ok(None);
            };
            let now = kde_scale(paths);
            if now == *scale {
                return Ok(None);
            }
            *scale = now;
            return Ok(self.pending.is_none().then(|| self.with_kde(self.known)));
        }
        if msg.kind == SIGNAL {
            // Only the matched changes: the bus also sends every new
            // connection NameAcquired, which isn't one.
            if !matches!(
                msg.member.as_deref(),
                Some(b"SettingChanged" | b"NameOwnerChanged")
            ) {
                return Ok(None);
            }
            if self.pending.is_none() {
                self.send_ask()?;
            } else {
                self.again = true;
            }
            return Ok(None);
        }
        let Some((first, mut settings)) = self.pending else {
            return Ok(None);
        };
        let last = first + READS.len() as u32 - 1;
        match msg.reply_serial {
            Some(s) if (first..=last).contains(&s) => {
                if msg.kind == RETURN {
                    settings.set((s - first) as usize, dbus::variant(&msg.body));
                }
                self.answered |= 1 << (s - first);
                if self.answered == (1 << READS.len()) - 1 {
                    self.pending = None;
                    self.known = settings;
                    if self.again {
                        // These answers may be from before the change.
                        self.again = false;
                        self.send_ask()?;
                        return Ok(None);
                    }
                    return Ok(Some(self.with_kde(settings)));
                }
                self.pending = Some((first, settings));
            }
            _ => {}
        }
        Ok(None)
    }

    /// The portal's answers, with Plasma's text size in place of GNOME's on
    /// KDE: Plasma's default, 1, when kdeglobals sets none.
    fn with_kde(&self, mut settings: Settings) -> Settings {
        if let Some((_, scale)) = self.kde {
            settings.text_scale = Some(scale);
        }
        settings
    }

    /// Every Read, together. Read, not ReadOne, which older portals lack:
    /// its value comes wrapped in one more variant.
    fn ask(&mut self, out: &mut Vec<u8>) {
        let first = self.bus.serial() + 1;
        for (namespace, key) in READS {
            let mut body = Vec::new();
            dbus::string(&mut body, namespace);
            dbus::string(&mut body, key);
            self.bus
                .call(out, PORTAL, PATH, SETTINGS, "Read", "ss", &body);
        }
        self.pending = Some((first, self.known));
        self.answered = 0;
    }

    fn send_ask(&mut self) -> io::Result<()> {
        let mut out = Vec::new();
        self.ask(&mut out);
        self.bus.send(&out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dbus::parse;
    use crate::dbus::tests::reply_with;
    use std::os::unix::net::UnixStream;

    /// A Read reply: v(v(u n)).
    fn scheme_bytes(serial: u32, n: u32) -> Vec<u8> {
        let mut body = vec![1, b'v', 0, 1, b'u', 0, 0, 0];
        body.extend(n.to_le_bytes());
        reply_with(serial, b"v", &body)
    }

    /// A Read reply: v(v(d f)).
    fn scale_bytes(serial: u32, f: f64) -> Vec<u8> {
        let mut body = vec![1, b'v', 0, 1, b'd', 0, 0, 0];
        body.extend(f.to_le_bytes());
        reply_with(serial, b"v", &body)
    }

    fn scheme(serial: u32, n: u32) -> Message {
        message(&scheme_bytes(serial, n))
    }

    fn scale(serial: u32, f: f64) -> Message {
        message(&scale_bytes(serial, f))
    }

    fn message(bytes: &[u8]) -> Message {
        parse(bytes).unwrap().unwrap().0
    }

    fn watching(known: Settings) -> Desktop {
        let (a, b) = UnixStream::pair().unwrap();
        // The other end stays open, so asking doesn't fail.
        std::mem::forget(b);
        Desktop {
            bus: Bus::over(a),
            pending: None,
            answered: 0,
            again: false,
            known,
            kde: None,
        }
    }

    const LIGHT_LARGE: Settings = Settings {
        light: Some(true),
        text_scale: Some(1.5),
    };

    /// The portal stopping answers every Read with an error: what it said
    /// before still holds, so a light, large-text window doesn't flip.
    #[test]
    fn a_failed_read_keeps_what_was_said() {
        use crate::dbus::tests::error;
        let mut d = watching(LIGHT_LARGE);
        d.send_ask().unwrap();
        let (first, _) = d.pending.unwrap();
        assert_eq!(d.handle(message(&error(first))).unwrap(), None);
        let s = d.handle(message(&error(first + 1))).unwrap();
        assert_eq!(s, Some(LIGHT_LARGE));
    }

    /// The answers in any order: the second Read's before the first's.
    #[test]
    fn answers_in_either_order() {
        let mut d = watching(Settings::default());
        d.send_ask().unwrap();
        let (first, _) = d.pending.unwrap();
        assert_eq!(d.handle(scale(first + 1, 1.5)).unwrap(), None);
        let s = d.handle(scheme(first, 2)).unwrap();
        assert_eq!(s, Some(LIGHT_LARGE));
    }

    /// "No preference" is an answer: back to the dark default.
    #[test]
    fn no_preference_clears_light() {
        let mut d = watching(LIGHT_LARGE);
        d.send_ask().unwrap();
        let (first, _) = d.pending.unwrap();
        d.handle(scheme(first, 0)).unwrap();
        let s = d.handle(scale(first + 1, 1.5)).unwrap().unwrap();
        assert_eq!(s.light, None);
    }

    /// A change while the Reads are out reads again once they're in.
    #[test]
    fn a_change_while_reading_reads_again() {
        use crate::dbus::tests::signal;
        let mut d = watching(Settings::default());
        d.send_ask().unwrap();
        let (first, _) = d.pending.unwrap();
        assert_eq!(d.handle(message(&signal("SettingChanged"))).unwrap(), None);
        d.handle(scheme(first, 1)).unwrap();
        assert_eq!(d.handle(scale(first + 1, 1.0)).unwrap(), None, "stale");
        let (again, _) = d.pending.expect("read again");
        assert_eq!(again, first + 2);
    }

    /// The bus's NameAcquired, sent to every new connection before the
    /// answers, isn't a change: the first answers are used.
    #[test]
    fn name_acquired_isnt_a_change() {
        use crate::dbus::tests::{fake_bus, signal};
        let first = [
            signal("NameAcquired"),
            scheme_bytes(5, 2),
            scale_bytes(6, 1.5),
        ]
        .concat();
        let addr = fake_bus(
            "desktop-acquired",
            vec![(Duration::ZERO, first)],
            false,
            false,
        );
        let (desktop, now) = Desktop::connect_at(vec![addr], None).expect("connected");
        assert_eq!(now, LIGHT_LARGE);
        assert_eq!(desktop.pending, None, "read again for NameAcquired");
    }

    /// A portal slower than `TIMEOUT` holds up the window no longer than
    /// that, and is still followed. Its Reads are serials 5 and 6, after
    /// Hello and three AddMatches.
    #[test]
    fn a_slow_portal_is_followed_when_it_answers() {
        use crate::dbus::tests::{fake_bus, wait_for};
        use std::os::fd::AsRawFd;
        use std::time::Instant;
        let answers = [scheme_bytes(5, 2), scale_bytes(6, 1.5)].concat();
        let addr = fake_bus("desktop-slow", vec![(TIMEOUT * 3, answers)], false, false);
        let start = Instant::now();
        let (mut desktop, now) = Desktop::connect_at(vec![addr], None).expect("connected");
        let took = start.elapsed();
        assert_eq!(now, Settings::default());
        assert!(took < TIMEOUT + Duration::from_millis(30), "{took:?}");
        let fd = desktop.fd().as_raw_fd();
        assert_eq!(wait_for(fd, || desktop.changed()), Some(LIGHT_LARGE));
    }

    #[test]
    fn reads_the_scheme_and_text_scale() {
        for (n, light) in [(0, None), (1, Some(false)), (2, Some(true)), (7, None)] {
            let (a, _b) = UnixStream::pair().unwrap();
            let mut d = Desktop {
                bus: Bus::over(a),
                pending: Some((3, Settings::default())),
                answered: 0,
                again: false,
                known: Settings::default(),
                kde: None,
            };
            assert_eq!(d.handle(scheme(3, n)).unwrap(), None);
            let s = d.handle(scale(4, 1.25)).unwrap().unwrap();
            assert_eq!(
                s,
                Settings {
                    light,
                    text_scale: Some(1.25)
                },
                "color-scheme {n}"
            );
        }
    }

    /// Through a real session bus with tests/desktop/portal.py: run by
    /// tests/desktop/run, inside a11y/tests/atspi/isolate.
    #[test]
    #[ignore = "needs a private bus: tests/desktop/run"]
    fn follows_the_desktop() {
        // It changes the session bus's services: only ever inside its
        // script's isolated session, never the desktop's.
        assert!(
            crate::dbus::tests::isolated(),
            "run this through its script (isolated), never on the desktop's session"
        );
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        use std::process::{Child, Command, Stdio};
        use std::time::Instant;
        let busctl = |args: &[&str]| {
            let out = Command::new("busctl")
                .arg("--user")
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "busctl {args:?}");
            String::from_utf8(out.stdout).unwrap()
        };
        let owned = || {
            busctl(&[
                "call",
                "org.freedesktop.DBus",
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "NameHasOwner",
                "s",
                PORTAL,
            ])
            .trim()
                == "b true"
        };
        let portal = |scheme: &str| -> Child {
            let script =
                std::env::var("ALIAS_CALC_TEST_PORTAL_PY").expect("ALIAS_CALC_TEST_PORTAL_PY");
            Command::new("python3")
                .args(["-I", &script])
                .env("PORTAL_COLOR_SCHEME", scheme)
                .env("PORTAL_TEXT_SCALE", "1.0")
                .stdout(Stdio::null())
                .spawn()
                .unwrap()
        };
        let wait_until = |what: &str, done: &dyn Fn() -> bool| {
            let start = Instant::now();
            while !done() {
                assert!(start.elapsed() < Duration::from_secs(3), "{what}");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        // Within 1 s (2 s when a portal has to start first), the watch
        // answers with `want`.
        let expect = |desktop: &mut Desktop, want: Settings, limit: Duration, what: &str| {
            let start = Instant::now();
            loop {
                let left = limit.saturating_sub(start.elapsed());
                assert!(!left.is_zero(), "{what}: not seen within {limit:?}");
                let wait = Timespec {
                    tv_sec: left.as_secs() as _,
                    tv_nsec: left.subsec_nanos() as _,
                };
                let fd = desktop.fd();
                let mut fds = [PollFd::new(&fd, PollFlags::IN)];
                if poll(&mut fds, Some(&wait)).unwrap() == 0 {
                    continue;
                }
                if desktop.changed().unwrap() == Some(want) {
                    println!("{what}: seen in {:?}", start.elapsed());
                    return;
                }
            }
        };

        // No portal: nothing said, and asking doesn't start one (the
        // system's portal is activatable on this bus too).
        // Not KDE's: this checks the portal, whatever desktop runs it.
        let (mut desktop, settings) =
            Desktop::connect_at(dbus::addresses(), None).expect("a session bus");
        assert_eq!(settings, Settings::default(), "no portal");
        std::thread::sleep(Duration::from_millis(300));
        assert!(!owned(), "asking started a portal");

        // A portal starting, set to dark.
        let mut first = portal("1");
        let dark = Settings {
            light: Some(false),
            text_scale: Some(1.0),
        };
        expect(
            &mut desktop,
            dark,
            Duration::from_secs(2),
            "the portal starting (dark)",
        );
        let (_, settings) = Desktop::connect_at(dbus::addresses(), None).expect("a session bus");
        assert_eq!(settings, dark, "read at start");

        // The desktop switching to light, then larger text.
        busctl(&[
            "call",
            PORTAL,
            PATH,
            "com.aliasproject.calc.TestPortal",
            "Set",
            "ssv",
            "org.freedesktop.appearance",
            "color-scheme",
            "u",
            "2",
        ]);
        let light = Settings {
            light: Some(true),
            text_scale: Some(1.0),
        };
        expect(
            &mut desktop,
            light,
            Duration::from_secs(1),
            "switching to light",
        );
        busctl(&[
            "call",
            PORTAL,
            PATH,
            "com.aliasproject.calc.TestPortal",
            "Set",
            "ssv",
            "org.gnome.desktop.interface",
            "text-scaling-factor",
            "d",
            "1.5",
        ]);
        let larger = Settings {
            light: Some(true),
            text_scale: Some(1.5),
        };
        expect(&mut desktop, larger, Duration::from_secs(1), "larger text");

        // The portal restarting, set to dark: heard through its new owner.
        first.kill().unwrap();
        first.wait().unwrap();
        wait_until("the portal stopping", &|| !owned());
        let mut second = portal("1");
        expect(
            &mut desktop,
            dark,
            Duration::from_secs(2),
            "the portal restarting (dark)",
        );
        second.kill().unwrap();
        second.wait().unwrap();
    }

    /// A scratch kdeglobals for one test.
    fn kdeglobals_file(name: &str, text: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "alias-calc-kdeglobals-{name}-{}",
            std::process::id()
        ));
        std::fs::write(&path, text).unwrap();
        path
    }

    fn font(pt: &str) -> String {
        format!("[General]\nfont=Noto Sans,{pt},-1,5,400,0,0,0,0,0,0,0,0,0,0,1\n")
    }

    #[test]
    fn reads_the_general_font_size() {
        assert_eq!(general_font_pt(&font("15")), Some(15.0));
        assert_eq!(general_font_pt(&font("10.5")), Some(10.5));
        // Set in pixels, or not a size.
        assert_eq!(general_font_pt(&font("-1")), None);
        assert_eq!(general_font_pt("[General]\nfont=Noto Sans\n"), None);
        // Other groups and keys, a subgroup, a translation, a comment.
        assert_eq!(general_font_pt("[WM]\nfont=Noto Sans,20\n"), None);
        assert_eq!(general_font_pt("[General]\nfixed=Hack,20\n"), None);
        assert_eq!(general_font_pt("[General][Sub]\nfont=Noto Sans,20\n"), None);
        assert_eq!(general_font_pt("[General]\nfont[de]=Noto Sans,20\n"), None);
        assert_eq!(general_font_pt("[General]\n# font=Noto Sans,20\n"), None);
        // Flags on the group or the key are still the key.
        assert_eq!(
            general_font_pt("[General][$i]\nfont[$e]=Noto Sans,12,-1\n"),
            Some(12.0)
        );
        // Among other keys and groups, and the last one wins.
        assert_eq!(
            general_font_pt(
                "[Colors:View]\nfont=x,30\n[General]\nColorScheme=Breeze\nfont=Noto Sans,12\nfont=Noto Sans,14\n[KDE]\nfont=x,30\n"
            ),
            Some(14.0)
        );
    }

    /// On KDE, Plasma's signals read kdeglobals again, and a new size is a
    /// change; the same size isn't.
    #[test]
    fn follows_plasma_s_font() {
        use crate::dbus::tests::signal;
        let path = kdeglobals_file("signal", &font("10"));
        // GNOME's factor, if the portal had one, never shows on KDE.
        let mut d = watching(LIGHT_LARGE);
        let paths = vec![path.clone()];
        d.kde = Some((paths.clone(), kde_scale(&paths)));
        assert_eq!(d.handle(message(&signal("refreshFonts"))).unwrap(), None);
        std::fs::write(&path, font("15")).unwrap();
        let s = d.handle(message(&signal("refreshFonts"))).unwrap();
        assert_eq!(s.and_then(|s| s.text_scale), Some(1.5));
        std::fs::write(&path, font("20")).unwrap();
        let s = d.handle(message(&signal("ConfigChanged"))).unwrap();
        assert_eq!(s.and_then(|s| s.text_scale), Some(2.0));
        // The font key removed: Plasma's default, 1.
        std::fs::write(&path, "[General]\n").unwrap();
        let s = d.handle(message(&signal("ConfigChanged"))).unwrap();
        assert_eq!(s.and_then(|s| s.text_scale), Some(1.0));
        assert!(d.pending.is_none(), "no Reads for a font change");
        std::fs::remove_file(path).unwrap();
    }

    /// A font change while Reads are out comes with their answers.
    #[test]
    fn a_font_change_while_reading_comes_with_the_answers() {
        use crate::dbus::tests::signal;
        let path = kdeglobals_file("pending", &font("10"));
        let mut d = watching(Settings::default());
        let paths = vec![path.clone()];
        d.kde = Some((paths.clone(), kde_scale(&paths)));
        d.send_ask().unwrap();
        let (first, _) = d.pending.unwrap();
        std::fs::write(&path, font("15")).unwrap();
        assert_eq!(d.handle(message(&signal("refreshFonts"))).unwrap(), None);
        d.handle(scheme(first, 2)).unwrap();
        // GNOME's factor, if the portal had one, gives way to Plasma's.
        let s = d.handle(scale(first + 1, 1.25)).unwrap();
        assert_eq!(s, Some(LIGHT_LARGE));
        std::fs::remove_file(path).unwrap();
    }

    /// The user's font over the system's, and the system's without one.
    #[test]
    fn the_user_s_font_over_the_system_s() {
        let system = kdeglobals_file("system", &font("12"));
        let user = kdeglobals_file("user", &font("15"));
        let none = kdeglobals_file("user-none", "[General]\nColorScheme=Breeze\n");
        let missing = std::env::temp_dir().join("alias-calc-kdeglobals-missing");
        assert_eq!(kde_scale(&[system.clone(), user.clone()]), 1.5);
        assert_eq!(kde_scale(&[system.clone(), none.clone()]), 1.2);
        assert_eq!(kde_scale(&[system.clone(), missing.clone()]), 1.2);
        assert_eq!(kde_scale(&[missing, none.clone()]), 1.0);
        // A font sized in pixels is still the user's: Plasma's default, not
        // the system's size.
        let pixels = kdeglobals_file("user-px", &font("-1"));
        assert_eq!(kde_scale(&[system.clone(), pixels.clone()]), 1.0);
        std::fs::remove_file(pixels).unwrap();
        for path in [system, user, none] {
            std::fs::remove_file(path).unwrap();
        }
    }

    /// Not on KDE, Plasma's signals are nothing.
    #[test]
    fn plasma_s_signals_off_kde_are_nothing() {
        use crate::dbus::tests::signal;
        let mut d = watching(LIGHT_LARGE);
        assert_eq!(d.handle(message(&signal("refreshFonts"))).unwrap(), None);
        assert_eq!(d.handle(message(&signal("ConfigChanged"))).unwrap(), None);
        assert!(d.pending.is_none());
    }

    /// On KDE, the size is read before the window opens, with the
    /// portal's answers.
    #[test]
    fn reads_plasma_s_font_at_start() {
        use crate::dbus::tests::fake_bus;
        let path = kdeglobals_file("start", &font("15"));
        // Hello, five AddMatches, then the Reads as serials 7 and 8.
        let answers = [scheme_bytes(7, 2), scale_bytes(8, 1.0)].concat();
        let addr = fake_bus("desktop-kde", vec![(Duration::ZERO, answers)], false, false);
        let (_, now) =
            Desktop::connect_at(vec![addr], Some(vec![path.clone()])).expect("connected");
        assert_eq!(now, LIGHT_LARGE);
        std::fs::remove_file(path).unwrap();
    }

    /// What reading kdeglobals costs at start, on KDE only: a file the size
    /// of a Plasma 6 one (about 3 KB: the colour groups, General, KDE and
    /// WM), read and parsed 1000 times. Prints the median and range.
    ///
    ///   cargo test --release kdeglobals_read_cost -- --ignored --nocapture
    #[test]
    #[ignore = "a timing, not a check"]
    fn kdeglobals_read_cost() {
        use std::time::Instant;
        let mut text = String::from("[ColorEffects:Disabled]\nColor=56,56,56\nColorAmount=0\n");
        for group in [
            "Button",
            "Complementary",
            "Header",
            "Selection",
            "Tooltip",
            "View",
            "Window",
        ] {
            text += &format!("\n[Colors:{group}]\n");
            for key in [
                "BackgroundAlternate",
                "BackgroundNormal",
                "DecorationFocus",
                "DecorationHover",
                "ForegroundActive",
                "ForegroundInactive",
                "ForegroundLink",
                "ForegroundNegative",
                "ForegroundNeutral",
                "ForegroundNormal",
                "ForegroundPositive",
                "ForegroundVisited",
            ] {
                text += &format!("{key}=239,240,241\n");
            }
        }
        text +=
            "\n[General]\nColorScheme=BreezeDark\nfixed=Hack,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1\n";
        text += &font("15")[10..];
        text += "\n[Icons]\nTheme=breeze-dark\n\n[KDE]\nLookAndFeelPackage=org.kde.breezedark.desktop\nwidgetStyle=Breeze\n\n[WM]\nactiveBackground=49,54,59\nactiveFont=Noto Sans,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1\n";
        let path = kdeglobals_file("cost", &text);
        let mut times: Vec<f64> = (0..1000)
            .map(|_| {
                let start = Instant::now();
                assert_eq!(kde_scale(std::slice::from_ref(&path)), 1.5);
                start.elapsed().as_secs_f64() * 1e6
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!(
            "kdeglobals ({} bytes): median {:.1} µs, range {:.1}–{:.1} µs",
            text.len(),
            times[500],
            times[0],
            times[999]
        );
        std::fs::remove_file(path).unwrap();
    }

    /// Plasma's signals through a real session bus, sent as Plasma sends
    /// them: run by tests/desktop/run, inside a11y/tests/atspi/isolate.
    #[test]
    #[ignore = "needs a private bus: tests/desktop/run"]
    fn follows_plasma_s_font_on_a_real_bus() {
        assert!(
            crate::dbus::tests::isolated(),
            "run this through its script (isolated), never on the desktop's session"
        );
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        use std::process::Command;
        use std::time::Instant;
        let emit = |args: &[&str]| {
            let ok = Command::new("busctl")
                .args(["--user", "emit"])
                .args(args)
                .status()
                .unwrap()
                .success();
            assert!(ok, "busctl emit {args:?}");
        };
        let expect = |desktop: &mut Desktop, want: f32, what: &str| {
            let start = Instant::now();
            let limit = Duration::from_secs(1);
            loop {
                let left = limit.saturating_sub(start.elapsed());
                assert!(!left.is_zero(), "{what}: not seen within {limit:?}");
                let wait = Timespec {
                    tv_sec: 0,
                    tv_nsec: left.subsec_nanos() as _,
                };
                let fd = desktop.fd();
                let mut fds = [PollFd::new(&fd, PollFlags::IN)];
                if poll(&mut fds, Some(&wait)).unwrap() == 0 {
                    continue;
                }
                if let Some(s) = desktop.changed().unwrap() {
                    assert_eq!(s.text_scale, Some(want), "{what}");
                    println!("{what}: seen in {:?}", start.elapsed());
                    return;
                }
            }
        };
        let dir = std::path::Path::new(&std::env::var_os("HOME").unwrap()).join(".config");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("kdeglobals");
        std::fs::write(&path, font("12")).unwrap();
        let start = Instant::now();
        let (mut desktop, now) = Desktop::connect_at(dbus::addresses(), Some(vec![path.clone()]))
            .expect("a session bus");
        println!("connected and read in {:?}", start.elapsed());
        assert_eq!(now.text_scale, Some(1.2), "read at start");

        // kwriteconfig6 --notify, and KConfig's Notify flag: ConfigChanged
        // with the changed groups and keys.
        std::fs::write(&path, font("15")).unwrap();
        emit(&[
            "/kdeglobals",
            "org.kde.kconfig.notify",
            "ConfigChanged",
            "a{saay}",
            "1",
            "General",
            "1",
            "4",
            "102",
            "111",
            "110",
            "116",
        ]);
        expect(&mut desktop, 1.5, "ConfigChanged");

        // System Settings' Fonts page on saving.
        std::fs::write(&path, font("20")).unwrap();
        emit(&[
            "/KDEPlatformTheme",
            "org.kde.KDEPlatformTheme",
            "refreshFonts",
        ]);
        expect(&mut desktop, 2.0, "refreshFonts");
    }

    #[test]
    fn an_error_or_odd_value_says_nothing() {
        let (a, _b) = UnixStream::pair().unwrap();
        let mut d = Desktop {
            bus: Bus::over(a),
            pending: Some((3, Settings::default())),
            answered: 0,
            again: false,
            known: Settings::default(),
            kde: None,
        };
        // A text scale that isn't a positive number, and a wrong type.
        assert_eq!(d.handle(scale(3, 2.0)).unwrap(), None);
        let s = d.handle(scale(4, -1.0)).unwrap().unwrap();
        assert_eq!(s, Settings::default());
    }
}
