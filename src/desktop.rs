//! The desktop's own settings, for a desktop with no aliasOS or Omarchy
//! setting to follow (GNOME, KDE, COSMIC): its light or dark preference and
//! its text size, from the settings portal (org.freedesktop.portal.Settings)
//! on the session bus.
//!
//! - `org.freedesktop.appearance` `color-scheme`: 1 prefers dark, 2 prefers
//!   light, 0 no preference (dark, as before).
//! - `org.gnome.desktop.interface` `text-scaling-factor`: GNOME's Large
//!   Text and its scaling slider (1.0 is the default).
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

/// What the desktop says. None where it says nothing (no portal, no such
/// setting, or no preference).
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Some(true) prefers light, Some(false) prefers dark.
    pub light: Option<bool>,
    /// GNOME's text-scaling-factor.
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
}

impl Desktop {
    /// Connects, reads both settings, and waits up to `TIMEOUT` for the
    /// answers: the connection (to keep watching) and the settings. A
    /// portal that hasn't answered by then reads as no settings for now,
    /// and its answer comes through `changed`. None when there's no
    /// session bus.
    pub fn connect() -> Option<(Desktop, Settings)> {
        Desktop::connect_at(dbus::addresses())
    }

    fn connect_at(addresses: Vec<SocketAddr>) -> Option<(Desktop, Settings)> {
        let run = || -> io::Result<(Desktop, Settings)> {
            let mut desktop = Desktop {
                bus: Bus::open_at(addresses, TIMEOUT)?,
                pending: None,
                answered: 0,
                again: false,
                known: Settings::default(),
            };
            let mut out = Vec::new();
            desktop.bus.hello(&mut out);
            for rule in MATCHES {
                desktop.bus.add_match(&mut out, rule);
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
                    Err(e) if dbus::not_yet(&e) => break Settings::default(),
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

    /// A reply to a Read, or a signal from any match (answered with fresh
    /// Reads, so its body needn't be read). Some(settings) once every
    /// reply is in.
    fn handle(&mut self, msg: Message) -> io::Result<Option<Settings>> {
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
                    return Ok(Some(settings));
                }
                self.pending = Some((first, settings));
            }
            _ => {}
        }
        Ok(None)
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
        let (desktop, now) = Desktop::connect_at(vec![addr]).expect("connected");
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
        let (mut desktop, now) = Desktop::connect_at(vec![addr]).expect("connected");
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
        let (mut desktop, settings) = Desktop::connect().expect("a session bus");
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
        let (_, settings) = Desktop::connect().expect("a session bus");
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

    #[test]
    fn an_error_or_odd_value_says_nothing() {
        let (a, _b) = UnixStream::pair().unwrap();
        let mut d = Desktop {
            bus: Bus::over(a),
            pending: Some((3, Settings::default())),
            answered: 0,
            again: false,
            known: Settings::default(),
        };
        // A text scale that isn't a positive number, and a wrong type.
        assert_eq!(d.handle(scale(3, 2.0)).unwrap(), None);
        let s = d.handle(scale(4, -1.0)).unwrap().unwrap();
        assert_eq!(s, Settings::default());
    }
}
