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
}

impl Desktop {
    /// Connects, reads both settings, and waits up to `TIMEOUT` for the
    /// answers: the connection (to keep watching) and the settings. None
    /// when there's no session bus or it doesn't answer in time.
    pub fn connect() -> Option<(Desktop, Settings)> {
        let run = || -> io::Result<(Desktop, Settings)> {
            let mut desktop = Desktop {
                bus: Bus::open(TIMEOUT)?,
                pending: None,
            };
            let mut out = Vec::new();
            desktop.bus.hello(&mut out);
            for rule in MATCHES {
                desktop.bus.add_match(&mut out, rule);
            }
            desktop.ask(&mut out);
            desktop.bus.send(&out)?;
            let settings = loop {
                let msg = desktop.bus.next()?;
                if let Some(settings) = desktop.handle(msg)? {
                    break settings;
                }
            };
            desktop.bus.watch()?;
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
            if self.pending.is_none() {
                let mut out = Vec::new();
                self.ask(&mut out);
                self.bus.send(&out)?;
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
                if s == last {
                    self.pending = None;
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
        self.pending = Some((first, Settings::default()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dbus::parse;
    use crate::dbus::tests::reply_with;
    use std::os::unix::net::UnixStream;

    /// A Read reply: v(v(u n)).
    fn scheme(serial: u32, n: u32) -> Message {
        let mut body = vec![1, b'v', 0, 1, b'u', 0, 0, 0];
        body.extend(n.to_le_bytes());
        parse(&reply_with(serial, b"v", &body)).unwrap().unwrap().0
    }

    /// A Read reply: v(v(d f)).
    fn scale(serial: u32, f: f64) -> Message {
        let mut body = vec![1, b'v', 0, 1, b'd', 0, 0, 0];
        body.extend(f.to_le_bytes());
        parse(&reply_with(serial, b"v", &body)).unwrap().unwrap().0
    }

    #[test]
    fn reads_the_scheme_and_text_scale() {
        for (n, light) in [(0, None), (1, Some(false)), (2, Some(true)), (7, None)] {
            let (a, _b) = UnixStream::pair().unwrap();
            let mut d = Desktop {
                bus: Bus::over(a),
                pending: Some((3, Settings::default())),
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
        };
        // A text scale that isn't a positive number, and a wrong type.
        assert_eq!(d.handle(scale(3, 2.0)).unwrap(), None);
        let s = d.handle(scale(4, -1.0)).unwrap().unwrap();
        assert_eq!(s, Settings::default());
    }
}
