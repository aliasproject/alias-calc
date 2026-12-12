//! Whether accessibility is on, from the session bus: org.a11y.Status's
//! IsEnabled (which Orca sets as it starts, and toolkits build their
//! accessibility trees on) or ScreenReaderEnabled (which GNOME's settings
//! set, before at-spi2-core 2.62 dropped it: there the Get answers with an
//! error, sometimes before IsEnabled's answer). Any screen reader that
//! uses AT-SPI turns one of them on.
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
use std::os::unix::net::SocketAddr;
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
    /// The Gets in flight: the serial of the second, which of the two
    /// have answered (bit 0 the first, bit 1 the second: a bus may answer
    /// them in either order), and whether an answer so far said "on".
    pending: Option<(u32, u8, bool)>,
    /// A change signal came while Gets were in flight: their answers may
    /// be from before it, so ask again once they're in.
    again: bool,
}

impl Status {
    /// Connects, asks, and waits up to `TIMEOUT` for the answer: the
    /// connection (to keep watching) and whether accessibility is on. A
    /// bus that hasn't answered by then reads as off for now, and its
    /// answer comes through `changed`. None when there's no session bus.
    pub fn connect() -> Option<(Status, bool)> {
        Status::connect_at(crate::dbus::addresses())
    }

    fn connect_at(addresses: Vec<SocketAddr>) -> Option<(Status, bool)> {
        let run = || -> io::Result<(Status, bool)> {
            let mut status = Status {
                bus: Bus::open_at(addresses, TIMEOUT)?,
                pending: None,
                again: false,
            };
            let mut out = Vec::new();
            status.bus.hello(&mut out);
            status.bus.add_match(&mut out, MATCH);
            status.bus.add_match(&mut out, OWNER);
            status.ask(&mut out);
            status.bus.send(&out)?;
            let mut on = loop {
                match status.bus.next() {
                    Ok(msg) => {
                        if let Some(on) = status.handle(msg)? {
                            break on;
                        }
                    }
                    // Slow: off for now, and keep watching for the answer.
                    Err(e) if crate::dbus::not_yet(&e) => break false,
                    Err(e) => return Err(e),
                }
            };
            status.bus.watch()?;
            // A change may already be read in with the replies: the fd
            // won't poll readable for it again.
            if !on && let Some(now) = status.changed()? {
                on = now;
            }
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
                // An "on" already read still counts: the bridge starts and
                // the watch ends anyway.
                Err(_) if seen == Some(true) => return Ok(seen),
                Err(e) => return Err(e),
            }
        }
    }

    /// A reply to the Gets, or a change signal (answered with fresh Gets,
    /// so its body needn't be parsed). Some(on) once both replies are in.
    fn handle(&mut self, msg: Message) -> io::Result<Option<bool>> {
        // Either match: the body needn't be read, as fresh Gets answer it.
        if msg.kind == SIGNAL {
            // Only the matched changes: the bus also sends every new
            // connection NameAcquired, which isn't one.
            if !matches!(
                msg.member.as_deref(),
                Some(b"PropertiesChanged" | b"NameOwnerChanged")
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
        let Some((last, seen, on)) = self.pending else {
            return Ok(None);
        };
        match msg.reply_serial {
            Some(s) if s == last - 1 || s == last => {
                let on = on
                    || (msg.kind == RETURN
                        && crate::dbus::variant(&msg.body) == Some(Value::Bool(true)));
                // at-spi2-core 2.62 has no ScreenReaderEnabled: its error
                // for the second Get can come before the first's answer.
                let seen = seen | if s == last { 2 } else { 1 };
                if seen == 3 {
                    self.pending = None;
                    if self.again {
                        // These answers may be from before the change: an
                        // "on" holds, but an "off" waits for fresh ones.
                        self.again = false;
                        self.send_ask()?;
                        return Ok(on.then_some(true));
                    }
                    return Ok(Some(on));
                }
                self.pending = Some((last, seen, on));
            }
            _ => {}
        }
        Ok(None)
    }

    /// Both Gets, together.
    fn send_ask(&mut self) -> io::Result<()> {
        let mut out = Vec::new();
        self.ask(&mut out);
        self.bus.send(&out)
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
        self.pending = Some((self.bus.serial(), 0, false));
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
        // It changes the session bus's services: only ever inside its
        // script's isolated session, never the desktop's.
        assert!(
            crate::dbus::tests::isolated(),
            "run this through its script (isolated), never on the desktop's session"
        );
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

    /// A change while the Gets are out asks again once they're in: their
    /// answers may be from before it.
    #[test]
    fn a_change_while_asking_asks_again() {
        use crate::dbus::tests::signal;
        use std::io::Read;
        let (a, mut b) = UnixStream::pair().unwrap();
        b.set_nonblocking(true).unwrap();
        let mut s = Status {
            bus: Bus::over(a),
            pending: Some((5, 0, false)),
            again: false,
        };
        let mut sent = || b.read(&mut [0u8; 4096]).unwrap_or(0);
        assert_eq!(
            s.handle(parse(&signal("PropertiesChanged")).unwrap().unwrap().0)
                .unwrap(),
            None
        );
        assert_eq!(sent(), 0, "nothing sent while the Gets are out");
        s.handle(parse(&reply(4, false)).unwrap().unwrap().0)
            .unwrap();
        let stale = s
            .handle(parse(&reply(5, false)).unwrap().unwrap().0)
            .unwrap();
        assert_eq!(
            stale, None,
            "an off from before the change isn't the answer"
        );
        assert!(sent() > 0, "asked again");
        assert_eq!(s.pending, Some((s.bus.serial(), 0, false)));
    }

    /// A bus that answers after `TIMEOUT` reads as off at first, holds
    /// up startup no longer than that, and is still heard. Its Gets are
    /// serials 4 and 5, after Hello and two AddMatches.
    #[test]
    fn a_slow_bus_is_off_for_now_then_heard() {
        use crate::dbus::tests::{fake_bus, wait_for};
        use std::os::fd::AsRawFd;
        let addr = fake_bus(
            "status-slow",
            vec![(TIMEOUT * 3, answers(false, true))],
            false,
            false,
        );
        let start = Instant::now();
        let (mut status, on) = Status::connect_at(vec![addr]).expect("connected");
        let took = start.elapsed();
        assert!(!on);
        assert!(took < TIMEOUT + Duration::from_millis(30), "{took:?}");
        let fd = status.fd().as_raw_fd();
        assert_eq!(wait_for(fd, || status.changed()), Some(true));
    }

    /// A bus that fails on one address doesn't stop the next being tried.
    #[test]
    fn a_failing_address_moves_on_to_the_next() {
        use crate::dbus::tests::fake_bus;
        let dead = fake_bus("status-dead", vec![], false, true);
        let live = fake_bus(
            "status-live",
            vec![(Duration::ZERO, answers(false, true))],
            false,
            false,
        );
        let (_, on) = Status::connect_at(vec![dead, live]).expect("the second address");
        assert!(on);
    }

    /// The Gets' answers, serials 4 and 5 (after Hello and two AddMatches).
    fn answers(first: bool, second: bool) -> Vec<u8> {
        [reply(4, first), reply(5, second)].concat()
    }

    /// The bus's NameAcquired, sent to every new connection before the
    /// answers, isn't a change: no second round of Gets.
    #[test]
    fn name_acquired_isnt_a_change() {
        use crate::dbus::tests::{fake_bus, signal};
        let first = [signal("NameAcquired"), answers(false, false)].concat();
        let addr = fake_bus(
            "status-acquired",
            vec![(Duration::ZERO, first)],
            false,
            false,
        );
        let (status, on) = Status::connect_at(vec![addr]).expect("connected");
        assert!(!on);
        assert_eq!(status.pending, None, "asked again for NameAcquired");
    }

    /// A change that arrives with the first answers is handled before
    /// connect returns: the fd won't poll readable for it again. Here the
    /// bus has the fresh answers (serials 6 and 7) ready too.
    #[test]
    fn a_change_read_in_with_the_answers_is_handled() {
        use crate::dbus::tests::{fake_bus, signal};
        let all = [
            answers(false, false),
            signal("PropertiesChanged"),
            reply(6, true),
            reply(7, false),
        ]
        .concat();
        let addr = fake_bus("status-drain", vec![(Duration::ZERO, all)], false, false);
        let (_, on) = Status::connect_at(vec![addr]).expect("connected");
        assert!(on);
    }

    /// An "on" read just before the bus hangs up still counts: here a
    /// slow bus answers after connect gave up waiting, then goes away.
    #[test]
    fn an_on_then_a_hang_up_still_counts() {
        use crate::dbus::tests::{fake_bus, wait_for};
        use std::os::fd::AsRawFd;
        let addr = fake_bus(
            "status-hangup",
            vec![(TIMEOUT * 3, answers(false, true))],
            true,
            false,
        );
        let (mut status, on) = Status::connect_at(vec![addr]).expect("connected");
        assert!(!on);
        let fd = status.fd().as_raw_fd();
        assert_eq!(wait_for(fd, || status.changed()), Some(true));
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
                pending: Some((4, 0, false)),
                again: false,
            };
            let one = parse(&reply(3, first)).unwrap().unwrap().0;
            assert_eq!(s.handle(one).unwrap(), None);
            let two = parse(&reply(4, second)).unwrap().unwrap().0;
            assert_eq!(s.handle(two).unwrap(), Some(want));
        }
    }

    /// The answers in either order, as at-spi2-core 2.62 sends them when
    /// Orca is running: its error for ScreenReaderEnabled (which it no
    /// longer has) before IsEnabled's true. Both are needed first.
    #[test]
    fn answers_in_either_order() {
        use crate::dbus::tests::error;
        for second_first in [error(4), reply(4, false)] {
            let (a, _b) = UnixStream::pair().unwrap();
            let mut s = Status {
                bus: Bus::over(a),
                pending: Some((4, 0, false)),
                again: false,
            };
            let early = parse(&second_first).unwrap().unwrap().0;
            assert_eq!(s.handle(early).unwrap(), None, "the first Get is still out");
            let late = parse(&reply(3, true)).unwrap().unwrap().0;
            assert_eq!(s.handle(late).unwrap(), Some(true));
        }
    }
}
