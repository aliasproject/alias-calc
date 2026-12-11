//! Whether accessibility is on, from the session bus: org.a11y.Status's
//! IsEnabled (which Orca sets as it starts, and toolkits build their
//! accessibility trees on) or ScreenReaderEnabled (which GNOME's settings
//! set). Any screen reader that uses AT-SPI turns one of them on.
//!
//! A minimal D-Bus client in the binary (ALI-2345 measured it against
//! busctl, sd-bus and the old /proc scan: bench/screen-reader/): one
//! connection, EXTERNAL authentication, and Gets sent with NO_AUTO_START so
//! asking never starts at-spi-bus-launcher. When accessibility is off the
//! connection stays open with matches for PropertiesChanged and for
//! org.a11y.Bus changing owner (a launcher started later, already on,
//! sends only the latter), as one more fd
//! in the event loop's poll: no wakeups until something changes.
//! Little-endian messages only; anything unexpected reads as "off".

use std::io;
use std::os::fd::BorrowedFd;
use std::time::Duration;

use crate::dbus::{Bus, Message, RETURN, SIGNAL, Value};

/// The longest the first check waits, in all, before reading "off".
pub const TIMEOUT: Duration = Duration::from_millis(50);

/// The status changing.
const MATCH: &str = "type='signal',sender='org.a11y.Bus',path='/org/a11y/bus',\
interface='org.freedesktop.DBus.Properties',member='PropertiesChanged',arg0='org.a11y.Status'";
/// org.a11y.Bus starting or stopping: a launcher that starts with the
/// status already on sends no PropertiesChanged.
const OWNER: &str = "type='signal',sender='org.freedesktop.DBus',path='/org/freedesktop/DBus',\
interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.a11y.Bus'";

/// A connection watching org.a11y.Status.
pub struct Status {
    bus: Bus,
    /// The Gets in flight: the serial of the second, and whether a reply
    /// so far said "on".
    pending: Option<(u32, bool)>,
}

impl Status {
    /// Connects, asks, and waits up to `TIMEOUT` for the answer: the
    /// connection (to keep watching) and whether accessibility is on. None
    /// when there's no session bus or it doesn't answer.
    pub fn connect() -> Option<(Status, bool)> {
        let run = || -> io::Result<(Status, bool)> {
            let mut status = Status {
                bus: Bus::open(TIMEOUT)?,
                pending: None,
            };
            let mut out = Vec::new();
            status.bus.hello(&mut out);
            status.bus.add_match(&mut out, MATCH);
            status.bus.add_match(&mut out, OWNER);
            status.ask(&mut out);
            status.bus.send(&out)?;
            let on = loop {
                let msg = status.bus.next()?;
                if let Some(on) = status.handle(msg)? {
                    break on;
                }
            };
            status.bus.watch()?;
            Ok((status, on))
        };
        run().ok()
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.bus.fd()
    }

    /// After the fd polls readable: the new state, if a change was
    /// answered. Err when the bus went away (stop watching).
    pub fn changed(&mut self) -> io::Result<Option<bool>> {
        let mut seen = None;
        loop {
            match self.bus.next() {
                Ok(msg) => {
                    if let Some(on) = self.handle(msg)? {
                        seen = Some(on);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(seen),
                Err(e) => return Err(e),
            }
        }
    }

    /// A reply to the Gets, or a change signal (answered with fresh Gets,
    /// so its body needn't be parsed). Some(on) once both replies are in.
    fn handle(&mut self, msg: Message) -> io::Result<Option<bool>> {
        // Either match: the body needn't be read, as fresh Gets answer it.
        if msg.kind == SIGNAL {
            if self.pending.is_none() {
                let mut out = Vec::new();
                self.ask(&mut out);
                self.bus.send(&out)?;
            }
            return Ok(None);
        }
        let Some((last, on)) = self.pending else {
            return Ok(None);
        };
        match msg.reply_serial {
            Some(s) if s == last - 1 || s == last => {
                let on = on
                    || (msg.kind == RETURN
                        && crate::dbus::variant(&msg.body) == Some(Value::Bool(true)));
                if s == last {
                    self.pending = None;
                    return Ok(Some(on));
                }
                self.pending = Some((last, on));
            }
            _ => {}
        }
        Ok(None)
    }

    /// Both Gets, together.
    fn ask(&mut self, out: &mut Vec<u8>) {
        for property in ["IsEnabled", "ScreenReaderEnabled"] {
            let mut body = Vec::new();
            crate::dbus::string(&mut body, "org.a11y.Status");
            crate::dbus::string(&mut body, property);
            self.bus.call(
                out,
                "org.a11y.Bus",
                "/org/a11y/bus",
                "org.freedesktop.DBus.Properties",
                "Get",
                "ss",
                &body,
            );
        }
        self.pending = Some((self.bus.serial(), false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dbus::parse;
    use crate::dbus::tests::reply;
    use std::os::unix::net::UnixStream;
    use std::time::Instant;

    /// Through a real session bus, with a stand-in org.a11y.Bus whose
    /// properties start false: run by a11y/tests/atspi/status, inside
    /// `isolate`. Off at first, then on as each property turns on alone
    /// (IsEnabled as Orca sets it, ScreenReaderEnabled as GNOME's settings
    /// do), each seen within the 1 s pass mark.
    #[test]
    #[ignore = "needs a private bus: a11y/tests/atspi/status"]
    fn watches_the_session_bus() {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        let set = |property: &str, value: &str| {
            let ok = std::process::Command::new("busctl")
                .args([
                    "--user",
                    "set-property",
                    "org.a11y.Bus",
                    "/org/a11y/bus",
                    "org.a11y.Status",
                    property,
                    "b",
                    value,
                ])
                .status()
                .unwrap()
                .success();
            assert!(ok, "busctl set-property {property} {value}");
        };
        for property in ["IsEnabled", "ScreenReaderEnabled"] {
            set("IsEnabled", "false");
            set("ScreenReaderEnabled", "false");
            let (mut status, on) = Status::connect().expect("a session bus");
            assert!(!on, "off at first");
            let start = Instant::now();
            set(property, "true");
            let seen = loop {
                let left = Duration::from_secs(1).saturating_sub(start.elapsed());
                assert!(!left.is_zero(), "{property} on wasn't seen within 1 s");
                let wait = Timespec {
                    tv_sec: 0,
                    tv_nsec: left.subsec_nanos() as _,
                };
                let fd = status.fd();
                let mut fds = [PollFd::new(&fd, PollFlags::IN)];
                if poll(&mut fds, Some(&wait)).unwrap() == 0 {
                    continue;
                }
                if let Some(on) = status.changed().unwrap() {
                    break on;
                }
            };
            assert!(seen, "{property} on read as off");
            println!("{property} on seen in {:?}", start.elapsed());
        }

        // org.a11y.Bus appearing after the watch starts, already on, as
        // when Orca's start activates at-spi-bus-launcher: no
        // PropertiesChanged is sent, only the name's new owner.
        let busctl = |args: &[&str]| {
            let out = std::process::Command::new("busctl")
                .arg("--user")
                .args(args)
                .output()
                .unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        let pid = busctl(&[
            "call",
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetConnectionUnixProcessID",
            "s",
            "org.a11y.Bus",
        ]);
        let pid = pid.split_whitespace().nth(1).expect("bus.py's pid");
        assert!(
            std::process::Command::new("kill")
                .arg(pid)
                .status()
                .unwrap()
                .success()
        );
        let gone = Instant::now();
        // It stays activatable (the system's service file), so ask for an owner.
        while busctl(&[
            "call",
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameHasOwner",
            "s",
            "org.a11y.Bus",
        ])
        .trim()
            != "b false"
        {
            assert!(
                gone.elapsed() < Duration::from_secs(2),
                "bus.py didn't stop"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let (mut status, on) = Status::connect().expect("a session bus");
        assert!(!on, "no org.a11y.Bus reads as off");
        let start = Instant::now();
        let bus_py = std::env::var("ALIAS_CALC_TEST_BUS_PY").expect("ALIAS_CALC_TEST_BUS_PY");
        let mut stand_in = std::process::Command::new("python3")
            .args(["-I", &bus_py])
            .env("ISOLATE_A11Y_ENABLED", "1")
            .env("ISOLATE_SCREEN_READER", "0")
            .spawn()
            .unwrap();
        let seen = loop {
            let left = Duration::from_secs(2).saturating_sub(start.elapsed());
            if left.is_zero() {
                break false;
            }
            let wait = Timespec {
                tv_sec: 0,
                tv_nsec: left.subsec_nanos() as _,
            };
            let fd = status.fd();
            let mut fds = [PollFd::new(&fd, PollFlags::IN)];
            if poll(&mut fds, Some(&wait)).unwrap() == 0 {
                continue;
            }
            if status.changed().unwrap() == Some(true) {
                break true;
            }
        };
        let _ = stand_in.kill();
        let _ = stand_in.wait();
        assert!(
            seen,
            "org.a11y.Bus appearing, already on, wasn't seen within 2 s (bus.py's start included)"
        );
        println!("org.a11y.Bus appearing, on, seen in {:?}", start.elapsed());
    }

    /// Either property on is on; both replies are needed first.
    #[test]
    fn either_property_turns_it_on() {
        for (first, second, want) in [
            (false, false, false),
            (true, false, true),
            (false, true, true),
        ] {
            let (a, _b) = UnixStream::pair().unwrap();
            let mut s = Status {
                bus: Bus::over(a),
                pending: Some((4, false)),
            };
            let one = parse(&reply(3, first)).unwrap().unwrap().0;
            assert_eq!(s.handle(one).unwrap(), None);
            let two = parse(&reply(4, second)).unwrap().unwrap().0;
            assert_eq!(s.handle(two).unwrap(), Some(want));
        }
    }
}
