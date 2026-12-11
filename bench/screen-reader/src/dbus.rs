//! A minimal D-Bus client: just enough to read org.a11y.Status's IsEnabled
//! and ScreenReaderEnabled from the session bus, and to hear when either
//! changes. Orca (51) sets IsEnabled, the flag toolkits build their
//! accessibility trees on; GNOME's settings set ScreenReaderEnabled. Little-endian messages only (what dbus-daemon and
//! dbus-broker send on little-endian machines); anything unexpected is an
//! error, which callers read as "no screen reader".

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::time::{Duration, Instant};

const NO_AUTO_START: u8 = 0x2;
const CALL: u8 = 1;
const RETURN: u8 = 2;
const ERROR: u8 = 3;
const SIGNAL: u8 = 4;

/// org.a11y.Bus changing owner: a launcher started later, already on,
/// sends no PropertiesChanged. Every watcher option adds this match too.
pub const OWNER: &str = "type='signal',sender='org.freedesktop.DBus',path='/org/freedesktop/DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.a11y.Bus'";
pub const MATCH: &str = "type='signal',sender='org.a11y.Bus',path='/org/a11y/bus',\
interface='org.freedesktop.DBus.Properties',member='PropertiesChanged',arg0='org.a11y.Status'";

pub struct Bus {
    stream: UnixStream,
    serial: u32,
    buf: Vec<u8>,
    /// Until the first answer: every read shares one deadline.
    deadline: Option<Instant>,
}

pub struct Message {
    pub kind: u8,
    pub reply_serial: Option<u32>,
    pub member: Option<String>,
    pub body: Vec<u8>,
}

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "unexpected D-Bus data")
}

/// The session bus's sockets, in order: DBUS_SESSION_BUS_ADDRESS's unix
/// entries, then $XDG_RUNTIME_DIR/bus.
fn addresses() -> Vec<SocketAddr> {
    let mut out = Vec::new();
    if let Some(all) = std::env::var_os("DBUS_SESSION_BUS_ADDRESS") {
        for entry in all.as_bytes().split(|&b| b == b';') {
            let Some(params) = entry.strip_prefix(b"unix:") else { continue };
            for kv in params.split(|&b| b == b',') {
                let (key, value) = match kv.iter().position(|&b| b == b'=') {
                    Some(i) => (&kv[..i], unescape(&kv[i + 1..])),
                    None => continue,
                };
                let addr = match key {
                    b"path" => SocketAddr::from_pathname(OsStr::from_bytes(&value)).ok(),
                    b"abstract" => SocketAddr::from_abstract_name(&value).ok(),
                    _ => None,
                };
                out.extend(addr);
            }
        }
    }
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        out.extend(SocketAddr::from_pathname(std::path::Path::new(&dir).join("bus")).ok());
    }
    out
}

fn unescape(v: &[u8]) -> Vec<u8> {
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(v.len());
    let mut i = 0;
    while i < v.len() {
        if v[i] == b'%' && i + 2 < v.len() + 0 && i + 2 <= v.len() - 1 {
            if let (Some(a), Some(b)) = (hex(v[i + 1]), hex(v[i + 2])) {
                out.push(a << 4 | b);
                i += 3;
                continue;
            }
        }
        out.push(v[i]);
        i += 1;
    }
    out
}

fn pad(v: &mut Vec<u8>, to: usize) {
    while v.len() % to != 0 {
        v.push(0);
    }
}

fn put_str(v: &mut Vec<u8>, s: &str) {
    pad(v, 4);
    v.extend((s.len() as u32).to_le_bytes());
    v.extend(s.as_bytes());
    v.push(0);
}

impl Bus {
    /// Connects and authenticates (EXTERNAL, as our uid). The messages that
    /// follow, Hello first, are sent with `send`.
    pub fn connect(timeout: Duration) -> io::Result<Bus> {
        let deadline = Instant::now() + timeout;
        let mut last = io::Error::new(io::ErrorKind::NotFound, "no session bus");
        for addr in addresses() {
            match UnixStream::connect_addr(&addr) {
                Ok(stream) => {
                    stream.set_write_timeout(Some(timeout))?;
                    let mut bus = Bus { stream, serial: 0, buf: Vec::new(), deadline: Some(deadline) };
                    bus.auth()?;
                    return Ok(bus);
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn auth(&mut self) -> io::Result<()> {
        let uid = std::fs::metadata("/proc/self")?.uid().to_string();
        let hex: String = uid.bytes().map(|b| format!("{b:02x}")).collect();
        self.stream.write_all(format!("\0AUTH EXTERNAL {hex}\r\n").as_bytes())?;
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

    /// A read that gives up at the deadline, if there is one.
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let left = match self.deadline {
            Some(d) => Some(d.checked_duration_since(Instant::now()).filter(|l| !l.is_zero())
                .ok_or(io::ErrorKind::TimedOut)?),
            None => None,
        };
        self.stream.set_read_timeout(left)?;
        self.stream.read(into)
    }

    /// A method call; returns its serial.
    fn call(&mut self, out: &mut Vec<u8>, dest: &str, path: &str, iface: &str, member: &str, sig: &str, body: &[u8]) -> u32 {
        self.serial += 1;
        let start = out.len();
        let mut m = vec![b'l', CALL, NO_AUTO_START, 1];
        m.extend((body.len() as u32).to_le_bytes());
        m.extend(self.serial.to_le_bytes());
        m.extend([0; 4]); // the fields' length, below
        let fields: [(u8, u8, &str); 5] = [(1, b'o', path), (2, b's', iface), (3, b's', member), (6, b's', dest), (8, b'g', sig)];
        for (code, kind, value) in fields {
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
        debug_assert!(out.len() > start);
        self.serial
    }

    fn hello(&mut self, out: &mut Vec<u8>) {
        self.call(out, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "Hello", "", &[]);
    }

    fn get(&mut self, out: &mut Vec<u8>, property: &str) -> u32 {
        let mut body = Vec::new();
        put_str(&mut body, "org.a11y.Status");
        put_str(&mut body, property);
        self.call(out, "org.a11y.Bus", "/org/a11y/bus", "org.freedesktop.DBus.Properties", "Get", "ss", &body)
    }

    fn add_match(&mut self, out: &mut Vec<u8>) {
        for rule in [MATCH, OWNER] {
            let mut body = Vec::new();
            put_str(&mut body, rule);
            self.call(out, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "AddMatch", "s", &body);
        }
    }

    /// The next whole message, reading as needed.
    pub fn next(&mut self) -> io::Result<Message> {
        loop {
            if let Some((msg, used)) = parse(&self.buf)? {
                self.buf.drain(..used);
                return Ok(msg);
            }
            let mut chunk = [0u8; 4096];
            let n = self.read(&mut chunk)?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            self.buf.extend(&chunk[..n]);
        }
    }

    /// Both Gets, sent together; returns the serial of the second.
    fn get_both(&mut self, out: &mut Vec<u8>) -> u32 {
        self.get(out, "IsEnabled");
        self.get(out, "ScreenReaderEnabled")
    }

    /// Reads messages until the reply to `last` (and the Get before it),
    /// and returns whether either property is true. An error reply, such
    /// as no org.a11y.Bus, counts as false.
    fn answer(&mut self, last: u32) -> io::Result<bool> {
        let mut on = false;
        loop {
            let msg = self.next()?;
            match msg.reply_serial {
                Some(s) if s == last - 1 || s == last => {
                    on |= msg.kind == RETURN && variant_bool(&msg.body) == Some(true);
                    if s == last {
                        return Ok(on);
                    }
                }
                _ => {}
            }
        }
    }
}

/// One-shot: is accessibility on? Two round trips: authenticate, then
/// Hello and both Gets together. (Replies arrive in order on one connection.)
pub fn screen_reader_enabled(timeout: Duration) -> bool {
    let run = || -> io::Result<bool> {
        let mut bus = Bus::connect(timeout)?;
        let mut out = Vec::new();
        bus.hello(&mut out);
        let get = bus.get_both(&mut out);
        bus.stream.write_all(&out)?;
        bus.answer(get)
    };
    run().unwrap_or(false)
}

/// Watching: the first answer, then every change, for as long as the bus
/// stays up. A change signal is answered with a fresh Get, so the signal's
/// body needn't be parsed.
pub fn watch(timeout: Duration, mut each: impl FnMut(bool)) -> io::Result<()> {
    let mut bus = Bus::connect(timeout)?;
    let mut out = Vec::new();
    bus.hello(&mut out);
    bus.add_match(&mut out);
    let get = bus.get_both(&mut out);
    bus.stream.write_all(&out)?;
    each(bus.answer(get)?);
    bus.deadline = None;
    loop {
        let msg = bus.next()?;
        if msg.kind == SIGNAL {
            let mut out = Vec::new();
            let get = bus.get_both(&mut out);
            bus.stream.write_all(&out)?;
            each(bus.answer(get)?);
        }
    }
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

fn align(i: usize, to: usize) -> usize {
    i.div_ceil(to) * to
}

/// A whole message at the start of `b`, and its length, or None if more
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
    let mut msg = Message { kind: b[1], reply_serial: None, member: None, body: b[body_at..total].to_vec() };
    let mut i = 16;
    let end = 16 + fields_len;
    while i < end {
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
                    msg.member = Some(String::from_utf8_lossy(s).into_owned());
                }
                i += 4 + n + 1;
            }
            b'g' => {
                let n = *b.get(i).ok_or_else(bad)? as usize;
                i += 1 + n + 1;
            }
            _ => return Err(bad()),
        }
    }
    let _ = ERROR;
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

    #[test]
    fn unescapes_addresses() {
        assert_eq!(unescape(b"/tmp/a%2cb"), b"/tmp/a,b");
        assert_eq!(unescape(b"/x%"), b"/x%");
    }

    #[test]
    fn reads_a_true_get_reply() {
        // METHOD_RETURN, reply serial 2, signature v, body v(b true).
        let mut m = vec![b'l', RETURN, 1, 1];
        let body = [1, b'b', 0, 0, 1, 0, 0, 0];
        m.extend((body.len() as u32).to_le_bytes());
        m.extend(7u32.to_le_bytes());
        let mut f = vec![5, 1, b'u', 0];
        f.extend(2u32.to_le_bytes());
        f.extend([0; 0]);
        pad(&mut f, 8);
        f.extend([8, 1, b'g', 0, 1, b'v', 0]);
        m.extend((f.len() as u32).to_le_bytes());
        m.extend(&f);
        pad(&mut m, 8);
        m.extend(body);
        let (msg, used) = parse(&m).unwrap().unwrap();
        assert_eq!(used, m.len());
        assert_eq!(msg.reply_serial, Some(2));
        assert_eq!(variant_bool(&msg.body), Some(true));
        assert!(parse(&m[..m.len() - 1]).unwrap().is_none());
    }
}
