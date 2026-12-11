//! A minimal D-Bus client for the session bus: one connection, EXTERNAL
//! authentication, method calls sent with NO_AUTO_START (asking never
//! starts a service), and signals through match rules. Little-endian
//! messages only; anything unexpected is an error, which callers read as
//! "no answer". Used for accessibility's status (crate::status) and the
//! desktop's settings (crate::desktop). ALI-2345 measured it against
//! busctl, sd-bus and a /proc scan (bench/screen-reader/).

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::time::{Duration, Instant};

const NO_AUTO_START: u8 = 0x2;
const CALL: u8 = 1;
pub const RETURN: u8 = 2;
pub const SIGNAL: u8 = 4;

pub struct Bus {
    stream: UnixStream,
    serial: u32,
    buf: Vec<u8>,
    /// Until `watch`, every read shares one deadline; then reads don't
    /// block.
    deadline: Option<Instant>,
}

pub struct Message {
    pub kind: u8,
    pub reply_serial: Option<u32>,
    pub member: Option<Vec<u8>>,
    pub body: Vec<u8>,
}

/// A read that ran out of time (before `watch`) or found nothing waiting
/// (after): no answer yet, rather than a broken connection.
pub fn not_yet(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    )
}

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "unexpected D-Bus data")
}

impl Bus {
    /// Connects to the first of `addresses` (usually `addresses()`) that
    /// connects and authenticates, all within `timeout`, which also bounds
    /// every read until `watch`.
    pub fn open_at(addresses: Vec<SocketAddr>, timeout: Duration) -> io::Result<Bus> {
        let deadline = Instant::now() + timeout;
        let mut last = io::Error::from(io::ErrorKind::NotFound);
        for addr in addresses {
            let stream = match UnixStream::connect_addr(&addr) {
                Ok(s) => s,
                Err(e) => {
                    last = e;
                    continue;
                }
            };
            stream.set_write_timeout(Some(timeout))?;
            let mut bus = Bus {
                stream,
                serial: 0,
                buf: Vec::new(),
                deadline: Some(deadline),
            };
            match bus.auth() {
                Ok(()) => return Ok(bus),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Appends Hello, which must come first.
    pub fn hello(&mut self, out: &mut Vec<u8>) {
        self.call(
            out,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "Hello",
            "",
            &[],
        );
    }

    /// Appends an AddMatch for `rule`.
    pub fn add_match(&mut self, out: &mut Vec<u8>, rule: &str) {
        let mut body = Vec::new();
        put_str(&mut body, rule);
        self.call(
            out,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "AddMatch",
            "s",
            &body,
        );
    }

    /// The serial of the last call appended.
    pub fn serial(&self) -> u32 {
        self.serial
    }

    pub fn send(&mut self, out: &[u8]) -> io::Result<()> {
        self.stream.write_all(out)
    }

    /// From now on, reads don't block: `next` gives WouldBlock when no
    /// whole message is waiting. For use with `fd` in a poll loop.
    pub fn watch(&mut self) -> io::Result<()> {
        self.deadline = None;
        self.stream.set_read_timeout(None)?;
        self.stream.set_nonblocking(true)
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.stream.as_fd()
    }

    /// A Bus over any stream, for tests that feed it messages.
    #[cfg(test)]
    pub fn over(stream: UnixStream) -> Bus {
        Bus {
            stream,
            serial: 0,
            buf: Vec::new(),
            deadline: None,
        }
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
    pub fn next(&mut self) -> io::Result<Message> {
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
    pub fn call(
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
pub fn addresses() -> Vec<SocketAddr> {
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
pub fn parse(b: &[u8]) -> io::Result<Option<(Message, usize)>> {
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

/// A `v` (variant) body's value: a boolean, unsigned integer or double,
/// through any number of nested variants (the portal's Read wraps its
/// value in one more).
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Value {
    Bool(bool),
    U32(u32),
    F64(f64),
}

pub fn variant(body: &[u8]) -> Option<Value> {
    let mut i = 0;
    loop {
        // A signature of one type: its length (1), the type, a nul.
        if *body.get(i)? != 1 || *body.get(i + 2)? != 0 {
            return None;
        }
        let kind = *body.get(i + 1)?;
        i += 3;
        match kind {
            b'v' => continue,
            b'b' => return Some(Value::Bool(u32_at(body, align(i, 4))? != 0)),
            b'u' => return Some(Value::U32(u32_at(body, align(i, 4))?)),
            b'd' => {
                let at = align(i, 8);
                return Some(Value::F64(f64::from_le_bytes(
                    body.get(at..at + 8)?.try_into().ok()?,
                )));
            }
            _ => return None,
        }
    }
}

/// Appends a string, aligned, for a call's body.
pub fn string(body: &mut Vec<u8>, s: &str) {
    put_str(body, s);
}

#[cfg(test)]
pub mod tests {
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

    /// A METHOD_RETURN to `serial` whose body is `body`, signature `sig`.
    pub fn reply_with(serial: u32, sig: &[u8], body: &[u8]) -> Vec<u8> {
        let mut m = vec![b'l', RETURN, 1, 1];
        m.extend((body.len() as u32).to_le_bytes());
        m.extend(9u32.to_le_bytes());
        let mut f = vec![5, 1, b'u', 0];
        f.extend(serial.to_le_bytes());
        f.extend([8, 1, b'g', 0, sig.len() as u8]);
        f.extend(sig);
        f.push(0);
        m.extend((f.len() as u32).to_le_bytes());
        m.extend(&f);
        pad(&mut m, 8);
        m.extend(body);
        m
    }

    /// An ERROR in answer to `serial`.
    pub fn error(serial: u32) -> Vec<u8> {
        let mut m = reply_with(serial, b"", &[]);
        m[1] = 3;
        m
    }

    /// A signal named `member`, with no body.
    pub fn signal(member: &str) -> Vec<u8> {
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

    /// A stand-in bus on a fresh socket: it authenticates, then sends
    /// each part of `script` after its delay, then hangs up if `close`,
    /// or holds the connection open as a bus does. With `hang_up` it
    /// closes at once instead.
    pub fn fake_bus(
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

    /// Waits up to 1 s for `fd` to poll readable and `changed` to answer.
    pub fn wait_for<T>(
        fd: std::os::fd::RawFd,
        mut changed: impl FnMut() -> io::Result<Option<T>>,
    ) -> Option<T> {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(1) {
            // SAFETY: the caller's connection stays open throughout.
            let fd = unsafe { BorrowedFd::borrow_raw(fd) };
            let mut fds = [PollFd::from_borrowed_fd(fd, PollFlags::IN)];
            let wait = Timespec {
                tv_sec: 0,
                tv_nsec: 100_000_000,
            };
            poll(&mut fds, Some(&wait)).unwrap();
            if let Some(v) = changed().unwrap() {
                return Some(v);
            }
        }
        None
    }

    /// A METHOD_RETURN to `serial` whose body is v(b on).
    pub fn reply(serial: u32, on: bool) -> Vec<u8> {
        reply_with(serial, b"v", &[1, b'b', 0, 0, on as u8, 0, 0, 0])
    }

    #[test]
    fn reads_a_get_reply_whole_or_in_parts() {
        let m = reply(2, true);
        let (msg, used) = parse(&m).unwrap().unwrap();
        assert_eq!(
            (used, msg.reply_serial, variant(&msg.body)),
            (m.len(), Some(2), Some(Value::Bool(true)))
        );
        assert!(parse(&m[..m.len() - 1]).unwrap().is_none());
        assert!(parse(b"Bxxxxxxxxxxxxxxxx").is_err());
    }

    #[test]
    fn reads_values_through_nested_variants() {
        // The portal's Read: v(v(u 2)).
        assert_eq!(
            variant(&[1, b'v', 0, 1, b'u', 0, 0, 0, 2, 0, 0, 0]),
            Some(Value::U32(2))
        );
        // v(v(d 1.25)): the double aligned to 8.
        let mut b = vec![1, b'v', 0, 1, b'd', 0, 0, 0];
        b.extend(1.25f64.to_le_bytes());
        assert_eq!(variant(&b), Some(Value::F64(1.25)));
        assert_eq!(variant(&[1, b's', 0, 0, 1, 0, 0, 0]), None);
        assert_eq!(variant(&[1, b'v', 0]), None);
    }

    #[test]
    fn unescapes_addresses() {
        assert_eq!(unescape(b"/tmp/a%2cb"), b"/tmp/a,b");
        assert_eq!(unescape(b"/x%"), b"/x%");
        assert_eq!(unescape(b"/x%4"), b"/x%4");
    }
}
