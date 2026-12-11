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

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::time::{Duration, Instant};

/// The longest the first check waits, in all, before reading "off".
pub const TIMEOUT: Duration = Duration::from_millis(50);

const NO_AUTO_START: u8 = 0x2;
const CALL: u8 = 1;
const RETURN: u8 = 2;
const SIGNAL: u8 = 4;

/// The status changing.
const MATCH: &str = "type='signal',sender='org.a11y.Bus',path='/org/a11y/bus',\
interface='org.freedesktop.DBus.Properties',member='PropertiesChanged',arg0='org.a11y.Status'";
/// org.a11y.Bus starting or stopping: a launcher that starts with the
/// status already on sends no PropertiesChanged.
const OWNER: &str = "type='signal',sender='org.freedesktop.DBus',path='/org/freedesktop/DBus',\
interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.a11y.Bus'";

/// A connection watching org.a11y.Status.
pub struct Status {
    stream: UnixStream,
    serial: u32,
    buf: Vec<u8>,
    /// Until the first answer, every read shares one deadline; then reads
    /// don't block.
    deadline: Option<Instant>,
    /// The Gets in flight: the serial of the second, and whether a reply
    /// so far said "on".
    pending: Option<(u32, bool)>,
    /// A change signal came while Gets were in flight: their answers may
    /// be from before it, so ask again once they're in.
    again: bool,
}

struct Message {
    kind: u8,
    reply_serial: Option<u32>,
    member: Option<Vec<u8>>,
    body: Vec<u8>,
}

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "unexpected D-Bus data")
}

impl Status {
    /// Connects, asks, and waits up to `TIMEOUT` for the answer: the
    /// connection (to keep watching) and whether accessibility is on. A
    /// bus that hasn't answered by then reads as off for now, and its
    /// answer comes through `changed`. None when there's no session bus.
    pub fn connect() -> Option<(Status, bool)> {
        Status::connect_any(addresses())
    }

    /// The first address that answers, all within one `TIMEOUT`.
    fn connect_any(addresses: Vec<SocketAddr>) -> Option<(Status, bool)> {
        let deadline = Instant::now() + TIMEOUT;
        addresses
            .into_iter()
            .find_map(|addr| Status::connect_to(&addr, deadline).ok())
    }

    fn connect_to(addr: &SocketAddr, deadline: Instant) -> io::Result<(Status, bool)> {
        let stream = UnixStream::connect_addr(addr)?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        let mut status = Status {
            stream,
            serial: 0,
            buf: Vec::new(),
            deadline: Some(deadline),
            pending: None,
            again: false,
        };
        status.auth()?;
        let mut out = Vec::new();
        status.call(
            &mut out,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "Hello",
            "",
            &[],
        );
        for rule in [MATCH, OWNER] {
            let mut body = Vec::new();
            put_str(&mut body, rule);
            status.call(
                &mut out,
                "org.freedesktop.DBus",
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "AddMatch",
                "s",
                &body,
            );
        }
        status.ask(&mut out);
        status.stream.write_all(&out)?;
        let mut on = loop {
            match status.next() {
                Ok(msg) => {
                    if let Some(on) = status.handle(msg)? {
                        break on;
                    }
                }
                // Slow: off for now, and keep watching for the answer.
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) =>
                {
                    break false;
                }
                Err(e) => return Err(e),
            }
        };
        status.deadline = None;
        status.stream.set_read_timeout(None)?;
        status.stream.set_nonblocking(true)?;
        // A change may already be read in with the replies: the fd won't
        // poll readable for it again.
        if !on && let Some(now) = status.changed()? {
            on = now;
        }
        Ok((status, on))
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.stream.as_fd()
    }

    /// After the fd polls readable: the new state, if a change was
    /// answered. Err when the bus went away (stop watching).
    pub fn changed(&mut self) -> io::Result<Option<bool>> {
        let mut seen = None;
        loop {
            match self.next() {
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
        let Some((last, on)) = self.pending else {
            return Ok(None);
        };
        match msg.reply_serial {
            Some(s) if s == last - 1 || s == last => {
                let on = on || (msg.kind == RETURN && variant_bool(&msg.body) == Some(true));
                if s == last {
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
                self.pending = Some((last, on));
            }
            _ => {}
        }
        Ok(None)
    }

    fn send_ask(&mut self) -> io::Result<()> {
        let mut out = Vec::new();
        self.ask(&mut out);
        self.stream.write_all(&out)
    }

    /// Both Gets, together.
    fn ask(&mut self, out: &mut Vec<u8>) {
        for property in ["IsEnabled", "ScreenReaderEnabled"] {
            let mut body = Vec::new();
            put_str(&mut body, "org.a11y.Status");
            put_str(&mut body, property);
            self.call(
                out,
                "org.a11y.Bus",
                "/org/a11y/bus",
                "org.freedesktop.DBus.Properties",
                "Get",
                "ss",
                &body,
            );
        }
        self.pending = Some((self.serial, false));
    }

    fn auth(&mut self) -> io::Result<()> {
        let uid = std::fs::metadata("/proc/self")?.uid().to_string();
        let hex: String = uid.bytes().map(|b| format!("{b:02x}")).collect();
        self.stream
            .write_all(format!("\0AUTH EXTERNAL {hex}\r\n").as_bytes())?;
        let mut line = Vec::new();
        let mut byte = [0u8];
        while !line.ends_with(b"\r\n") {
            if self.read(&mut byte)? == 0 || line.len() > 256 {
                return Err(bad());
            }
            line.push(byte[0]);
        }
        if !line.starts_with(b"OK ") {
            return Err(bad());
        }
        self.stream.write_all(b"BEGIN\r\n")
    }

    /// A read that gives up at the deadline, while there is one.
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if let Some(deadline) = self.deadline {
            let left = deadline
                .checked_duration_since(Instant::now())
                .filter(|l| !l.is_zero())
                .ok_or(io::ErrorKind::TimedOut)?;
            self.stream.set_read_timeout(Some(left))?;
        }
        self.stream.read(into)
    }

    /// The next whole message, reading as needed.
    fn next(&mut self) -> io::Result<Message> {
        loop {
            if let Some((msg, used)) = parse(&self.buf)? {
                self.buf.drain(..used);
                return Ok(msg);
            }
            let mut chunk = [0u8; 1024];
            match self.read(&mut chunk)? {
                0 => return Err(io::ErrorKind::UnexpectedEof.into()),
                n => self.buf.extend(&chunk[..n]),
            }
        }
    }

    /// Appends a method call (NO_AUTO_START) to `out`.
    #[allow(clippy::too_many_arguments)]
    fn call(
        &mut self,
        out: &mut Vec<u8>,
        dest: &str,
        path: &str,
        iface: &str,
        member: &str,
        sig: &str,
        body: &[u8],
    ) {
        self.serial += 1;
        let mut m = vec![b'l', CALL, NO_AUTO_START, 1];
        m.extend((body.len() as u32).to_le_bytes());
        m.extend(self.serial.to_le_bytes());
        m.extend([0; 4]); // the header fields' length, below
        for (code, kind, value) in [
            (1, b'o', path),
            (2, b's', iface),
            (3, b's', member),
            (6, b's', dest),
            (8, b'g', sig),
        ] {
            if kind == b'g' && value.is_empty() {
                continue;
            }
            pad(&mut m, 8);
            m.extend([code, 1, kind, 0]);
            if kind == b'g' {
                m.push(value.len() as u8);
                m.extend(value.as_bytes());
                m.push(0);
            } else {
                put_str(&mut m, value);
            }
        }
        let len = (m.len() - 16) as u32;
        m[12..16].copy_from_slice(&len.to_le_bytes());
        pad(&mut m, 8);
        m.extend(body);
        out.extend(m);
    }
}

/// The session bus's sockets, in order: DBUS_SESSION_BUS_ADDRESS's unix
/// entries, then $XDG_RUNTIME_DIR/bus.
fn addresses() -> Vec<SocketAddr> {
    let mut out = Vec::new();
    if let Some(all) = std::env::var_os("DBUS_SESSION_BUS_ADDRESS") {
        for entry in all.as_bytes().split(|&b| b == b';') {
            let Some(params) = entry.strip_prefix(b"unix:") else {
                continue;
            };
            for kv in params.split(|&b| b == b',') {
                let Some(i) = kv.iter().position(|&b| b == b'=') else {
                    continue;
                };
                let value = unescape(&kv[i + 1..]);
                out.extend(match &kv[..i] {
                    b"path" => SocketAddr::from_pathname(OsStr::from_bytes(&value)).ok(),
                    b"abstract" => SocketAddr::from_abstract_name(&value).ok(),
                    _ => None,
                });
            }
        }
    }
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        out.extend(SocketAddr::from_pathname(std::path::Path::new(&dir).join("bus")).ok());
    }
    out
}

/// D-Bus address values escape bytes as %XX.
fn unescape(v: &[u8]) -> Vec<u8> {
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(v.len());
    let mut i = 0;
    while i < v.len() {
        if v[i] == b'%'
            && let (Some(a), Some(b)) = (
                v.get(i + 1).and_then(|&c| hex(c)),
                v.get(i + 2).and_then(|&c| hex(c)),
            )
        {
            out.push(a << 4 | b);
            i += 3;
            continue;
        }
        out.push(v[i]);
        i += 1;
    }
    out
}

fn pad(v: &mut Vec<u8>, to: usize) {
    while !v.len().is_multiple_of(to) {
        v.push(0);
    }
}

fn put_str(v: &mut Vec<u8>, s: &str) {
    pad(v, 4);
    v.extend((s.len() as u32).to_le_bytes());
    v.extend(s.as_bytes());
    v.push(0);
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

fn align(i: usize, to: usize) -> usize {
    i.div_ceil(to) * to
}

/// A whole message at the start of `b` and its length, or None if more
/// bytes are needed.
fn parse(b: &[u8]) -> io::Result<Option<(Message, usize)>> {
    if b.len() < 16 {
        return Ok(None);
    }
    if b[0] != b'l' || b[3] != 1 {
        return Err(bad());
    }
    let body_len = u32_at(b, 4).ok_or_else(bad)? as usize;
    let fields_len = u32_at(b, 12).ok_or_else(bad)? as usize;
    if body_len > 1 << 20 || fields_len > 1 << 16 {
        return Err(bad());
    }
    let body_at = align(16 + fields_len, 8);
    let total = body_at + body_len;
    if b.len() < total {
        return Ok(None);
    }
    let mut msg = Message {
        kind: b[1],
        reply_serial: None,
        member: None,
        body: b[body_at..total].to_vec(),
    };
    let mut i = 16;
    while i < 16 + fields_len {
        i = align(i, 8);
        let code = *b.get(i).ok_or_else(bad)?;
        let sig_len = *b.get(i + 1).ok_or_else(bad)? as usize;
        let kind = *b.get(i + 2).ok_or_else(bad)?;
        i += 3 + sig_len;
        match kind {
            b'u' => {
                i = align(i, 4);
                let v = u32_at(b, i).ok_or_else(bad)?;
                i += 4;
                if code == 5 {
                    msg.reply_serial = Some(v);
                }
            }
            b's' | b'o' => {
                i = align(i, 4);
                let n = u32_at(b, i).ok_or_else(bad)? as usize;
                let s = b.get(i + 4..i + 4 + n).ok_or_else(bad)?;
                if code == 3 {
                    msg.member = Some(s.to_vec());
                }
                i += 4 + n + 1;
            }
            b'g' => i += 1 + *b.get(i).ok_or_else(bad)? as usize + 1,
            _ => return Err(bad()),
        }
    }
    Ok(Some((msg, total)))
}

/// A `v` body holding a boolean.
fn variant_bool(body: &[u8]) -> Option<bool> {
    if body.get(..3)? != [1, b'b', 0] {
        return None;
    }
    Some(u32_at(body, 4)? != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether this is a11y/tests/atspi/isolate's private session: its
    /// scratch XDG_RUNTIME_DIR (/tmp/alias-calc-atspi.*), holding the file
    /// its stand-in org.a11y.Bus makes once it's up. A desktop session has
    /// neither, so no exported variable can pass for one.
    pub fn isolated() -> bool {
        let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else {
            return false;
        };
        let Ok(dir) = std::fs::canonicalize(dir) else {
            return false;
        };
        dir.to_string_lossy().starts_with("/tmp/alias-calc-atspi.")
            && dir.join("a11y-bus-ready").exists()
    }

    /// A METHOD_RETURN to `serial` whose body is v(b on).
    fn reply(serial: u32, on: bool) -> Vec<u8> {
        let body = [1, b'b', 0, 0, on as u8, 0, 0, 0];
        let mut m = vec![b'l', RETURN, 1, 1];
        m.extend((body.len() as u32).to_le_bytes());
        m.extend(9u32.to_le_bytes());
        let mut f = vec![5, 1, b'u', 0];
        f.extend(serial.to_le_bytes());
        f.extend([8, 1, b'g', 0, 1, b'v', 0]);
        m.extend((f.len() as u32).to_le_bytes());
        m.extend(&f);
        pad(&mut m, 8);
        m.extend(body);
        m
    }

    #[test]
    fn reads_a_get_reply_whole_or_in_parts() {
        let m = reply(2, true);
        let (msg, used) = parse(&m).unwrap().unwrap();
        assert_eq!(
            (used, msg.reply_serial, variant_bool(&msg.body)),
            (m.len(), Some(2), Some(true))
        );
        assert!(parse(&m[..m.len() - 1]).unwrap().is_none());
        assert!(parse(b"Bxxxxxxxxxxxxxxxx").is_err());
    }

    #[test]
    fn unescapes_addresses() {
        assert_eq!(unescape(b"/tmp/a%2cb"), b"/tmp/a,b");
        assert_eq!(unescape(b"/x%"), b"/x%");
        assert_eq!(unescape(b"/x%4"), b"/x%4");
    }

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
            isolated(),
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
                let mut fds = [PollFd::new(&status.stream, PollFlags::IN)];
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
            let mut fds = [PollFd::new(&status.stream, PollFlags::IN)];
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

    /// A signal with no body, as the change matches send.
    fn signal(member: &str) -> Vec<u8> {
        let mut f = vec![3, 1, b's', 0];
        f.extend((member.len() as u32).to_le_bytes());
        f.extend(member.as_bytes());
        f.push(0);
        let mut m = vec![b'l', SIGNAL, 1, 1];
        m.extend(0u32.to_le_bytes());
        m.extend(7u32.to_le_bytes());
        m.extend((f.len() as u32).to_le_bytes());
        m.extend(f);
        pad(&mut m, 8);
        m
    }

    /// A change while the Gets are out asks again once they're in: their
    /// answers may be from before it.
    #[test]
    fn a_change_while_asking_asks_again() {
        let (a, mut b) = UnixStream::pair().unwrap();
        b.set_nonblocking(true).unwrap();
        let mut s = Status {
            stream: a,
            serial: 5,
            buf: Vec::new(),
            deadline: None,
            pending: Some((5, false)),
            again: false,
        };
        let sent = |b: &mut UnixStream| {
            let mut got = [0u8; 4096];
            b.read(&mut got).unwrap_or(0)
        };
        assert_eq!(
            s.handle(parse(&signal("PropertiesChanged")).unwrap().unwrap().0)
                .unwrap(),
            None
        );
        assert_eq!(sent(&mut b), 0, "nothing sent while the Gets are out");
        s.handle(parse(&reply(4, false)).unwrap().unwrap().0)
            .unwrap();
        let stale = s
            .handle(parse(&reply(5, false)).unwrap().unwrap().0)
            .unwrap();
        assert_eq!(
            stale, None,
            "an off from before the change isn't the answer"
        );
        assert!(sent(&mut b) > 0, "asked again");
        assert_eq!(s.pending, Some((7, false)));
    }

    /// A stand-in bus on a fresh socket: it authenticates, then sends
    /// each part of `script` after its delay, then hangs up if `close`,
    /// or holds the connection open as a bus does. With `hang_up` it
    /// closes at once instead.
    fn fake_bus(
        name: &str,
        script: Vec<(Duration, Vec<u8>)>,
        close: bool,
        hang_up: bool,
    ) -> SocketAddr {
        use std::os::unix::net::UnixListener;
        let path = std::env::temp_dir().join(format!(
            "alias-calc-test-{}-{name}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let addr = SocketAddr::from_pathname(&path).unwrap();
        std::thread::spawn(move || {
            let (mut c, _) = listener.accept().unwrap();
            let _ = std::fs::remove_file(&path);
            if hang_up {
                return;
            }
            let mut seen = Vec::new();
            let mut byte = [0u8];
            while !seen.ends_with(b"\r\n") {
                c.read_exact(&mut byte).unwrap();
                seen.push(byte[0]);
            }
            c.write_all(b"OK 0123456789abcdef0123456789abcdef\r\n")
                .unwrap();
            for (delay, bytes) in script {
                std::thread::sleep(delay);
                c.write_all(&bytes).unwrap();
            }
            if !close {
                std::thread::sleep(Duration::from_secs(2));
            }
        });
        addr
    }

    /// The Gets' answers, serials 4 and 5 (after Hello and two AddMatches).
    fn answers(first: bool, second: bool) -> Vec<u8> {
        [reply(4, first), reply(5, second)].concat()
    }

    fn wait_for_change(status: &mut Status) -> Option<bool> {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(1) {
            let mut fds = [PollFd::new(&status.stream, PollFlags::IN)];
            let wait = Timespec {
                tv_sec: 0,
                tv_nsec: 100_000_000,
            };
            poll(&mut fds, Some(&wait)).unwrap();
            if let Some(on) = status.changed().unwrap() {
                return Some(on);
            }
        }
        None
    }

    /// A bus that answers after `TIMEOUT` reads as off at first, holds
    /// up startup no longer than that, and is still heard.
    #[test]
    fn a_slow_bus_is_off_for_now_then_heard() {
        let addr = fake_bus(
            "slow",
            vec![(TIMEOUT * 3, answers(false, true))],
            false,
            false,
        );
        let start = Instant::now();
        let (mut status, on) = Status::connect_any(vec![addr]).expect("connected");
        let took = start.elapsed();
        assert!(!on);
        assert!(took < TIMEOUT + Duration::from_millis(30), "{took:?}");
        assert_eq!(wait_for_change(&mut status), Some(true));
    }

    /// A bus that fails on one address doesn't stop the next being tried.
    #[test]
    fn a_failing_address_moves_on_to_the_next() {
        let dead = fake_bus("dead", vec![], false, true);
        let live = fake_bus(
            "live",
            vec![(Duration::ZERO, answers(false, true))],
            false,
            false,
        );
        let (_, on) = Status::connect_any(vec![dead, live]).expect("the second address");
        assert!(on);
    }

    /// The bus's NameAcquired, sent to every new connection before the
    /// answers, isn't a change: no second round of Gets.
    #[test]
    fn name_acquired_isnt_a_change() {
        let first = [signal("NameAcquired"), answers(false, false)].concat();
        let addr = fake_bus("acquired", vec![(Duration::ZERO, first)], false, false);
        let (status, on) = Status::connect_any(vec![addr]).expect("connected");
        assert!(!on);
        assert_eq!(status.pending, None, "asked again for NameAcquired");
    }

    /// A change that arrives with the first answers is handled before
    /// connect returns: the fd won't poll readable for it again. Here the
    /// bus has the fresh answers (serials 6 and 7) ready too.
    #[test]
    fn a_change_read_in_with_the_answers_is_handled() {
        let all = [
            answers(false, false),
            signal("PropertiesChanged"),
            reply(6, true),
            reply(7, false),
        ]
        .concat();
        let addr = fake_bus("drain", vec![(Duration::ZERO, all)], false, false);
        let (_, on) = Status::connect_any(vec![addr]).expect("connected");
        assert!(on);
    }

    /// An "on" read just before the bus hangs up still counts: here a
    /// slow bus answers after connect gave up waiting, then goes away.
    #[test]
    fn an_on_then_a_hang_up_still_counts() {
        let script = vec![(TIMEOUT * 3, answers(false, true))];
        let addr = fake_bus("hangup", script, true, false);
        let (mut status, on) = Status::connect_any(vec![addr]).expect("connected");
        assert!(!on);
        assert_eq!(wait_for_change(&mut status), Some(true));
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
                stream: a,
                serial: 4,
                buf: Vec::new(),
                deadline: None,
                pending: Some((4, false)),
                again: false,
            };
            let one = parse(&reply(3, first)).unwrap().unwrap().0;
            assert_eq!(s.handle(one).unwrap(), None);
            let two = parse(&reply(4, second)).unwrap().unwrap().0;
            assert_eq!(s.handle(two).unwrap(), Some(want));
        }
    }
}
