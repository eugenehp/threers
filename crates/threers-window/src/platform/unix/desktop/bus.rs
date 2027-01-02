//! D-Bus, as much of it as a program needs to ask the desktop for things and
//! be asked: one connection to a bus, read by a thread of its own.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

/// A value and its type.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum V {
    Byte(u8),
    Bool(bool),
    I16(i16),
    U16(u16),
    I32(i32),
    U32(u32),
    I64(i64),
    U64(u64),
    F64(f64),
    Str(String),
    Path(String),
    Sig(String),
    /// Of elements of the type said.
    Array(String, Vec<V>),
    Struct(Vec<V>),
    Entry(Box<V>, Box<V>),
    Variant(Box<V>),
}

impl From<&str> for V {
    fn from(s: &str) -> Self {
        V::Str(s.into())
    }
}
impl From<String> for V {
    fn from(s: String) -> Self {
        V::Str(s)
    }
}
impl From<bool> for V {
    fn from(b: bool) -> Self {
        V::Bool(b)
    }
}
impl From<i32> for V {
    fn from(n: i32) -> Self {
        V::I32(n)
    }
}
impl From<u32> for V {
    fn from(n: u32) -> Self {
        V::U32(n)
    }
}

pub(super) fn variant(v: impl Into<V>) -> V {
    V::Variant(Box::new(v.into()))
}

/// `a{sv}`, which most of a desktop's calls end with.
pub(super) fn dict<'a>(entries: impl IntoIterator<Item = (&'a str, V)>) -> V {
    let entry = |(k, v)| V::Entry(Box::new(V::from(k)), Box::new(variant(v)));
    V::Array("{sv}".into(), entries.into_iter().map(entry).collect())
}

pub(super) fn strings<S: Into<String>>(all: impl IntoIterator<Item = S>) -> V {
    let all = all.into_iter().map(|s| V::Str(s.into())).collect();
    V::Array("s".into(), all)
}

pub(super) fn bytes(all: &[u8]) -> V {
    V::Array("y".into(), all.iter().map(|b| V::Byte(*b)).collect())
}

impl V {
    fn signature(&self, out: &mut String) {
        match self {
            V::Byte(_) => out.push('y'),
            V::Bool(_) => out.push('b'),
            V::I16(_) => out.push('n'),
            V::U16(_) => out.push('q'),
            V::I32(_) => out.push('i'),
            V::U32(_) => out.push('u'),
            V::I64(_) => out.push('x'),
            V::U64(_) => out.push('t'),
            V::F64(_) => out.push('d'),
            V::Str(_) => out.push('s'),
            V::Path(_) => out.push('o'),
            V::Sig(_) => out.push('g'),
            V::Array(of, _) => {
                out.push('a');
                out.push_str(of);
            }
            V::Struct(all) => {
                out.push('(');
                all.iter().for_each(|v| v.signature(out));
                out.push(')');
            }
            V::Entry(k, v) => {
                out.push('{');
                k.signature(out);
                v.signature(out);
                out.push('}');
            }
            V::Variant(_) => out.push('v'),
        }
    }

    /// What is inside any variants.
    pub(super) fn plain(&self) -> &V {
        match self {
            V::Variant(v) => v.plain(),
            v => v,
        }
    }
    pub(super) fn str(&self) -> Option<&str> {
        match self.plain() {
            V::Str(s) | V::Path(s) | V::Sig(s) => Some(s),
            _ => None,
        }
    }
    pub(super) fn int(&self) -> Option<i64> {
        match *self.plain() {
            V::Byte(n) => Some(n.into()),
            V::Bool(n) => Some(n.into()),
            V::I16(n) => Some(n.into()),
            V::U16(n) => Some(n.into()),
            V::I32(n) => Some(n.into()),
            V::U32(n) => Some(n.into()),
            V::I64(n) => Some(n),
            V::U64(n) => i64::try_from(n).ok(),
            _ => None,
        }
    }
    pub(super) fn float(&self) -> Option<f64> {
        match *self.plain() {
            V::F64(n) => Some(n),
            _ => self.int().map(|n| n as f64),
        }
    }
    pub(super) fn bool(&self) -> Option<bool> {
        match *self.plain() {
            V::Bool(b) => Some(b),
            _ => None,
        }
    }
    /// An array's or a struct's.
    pub(super) fn list(&self) -> &[V] {
        match self.plain() {
            V::Array(_, all) | V::Struct(all) => all,
            _ => &[],
        }
    }
    pub(super) fn get(&self, key: &str) -> Option<&V> {
        self.list().iter().find_map(|e| match e {
            V::Entry(k, v) if k.str() == Some(key) => Some(v.plain()),
            _ => None,
        })
    }
}

fn signature(all: &[V]) -> String {
    let mut s = String::new();
    all.iter().for_each(|v| v.signature(&mut s));
    s
}

#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn align(&mut self, n: usize) {
        self.0.resize(self.0.len().next_multiple_of(n), 0);
    }
    fn put<const N: usize>(&mut self, bytes: [u8; N]) {
        self.align(N);
        self.0.extend(bytes);
    }
    fn value(&mut self, v: &V) {
        match v {
            V::Byte(n) => self.0.push(*n),
            V::Bool(b) => self.put(u32::from(*b).to_le_bytes()),
            V::I16(n) => self.put(n.to_le_bytes()),
            V::U16(n) => self.put(n.to_le_bytes()),
            V::I32(n) => self.put(n.to_le_bytes()),
            V::U32(n) => self.put(n.to_le_bytes()),
            V::I64(n) => self.put(n.to_le_bytes()),
            V::U64(n) => self.put(n.to_le_bytes()),
            V::F64(n) => self.put(n.to_le_bytes()),
            V::Str(s) | V::Path(s) => {
                // A string ends at a nul, and the bus hangs up on one inside.
                let s = s.split('\0').next().unwrap_or_default();
                self.put((s.len() as u32).to_le_bytes());
                self.0.extend(s.as_bytes());
                self.0.push(0);
            }
            V::Sig(s) => {
                self.0.push(s.len() as u8);
                self.0.extend(s.as_bytes());
                self.0.push(0);
            }
            V::Array(of, all) => {
                self.put(0u32.to_le_bytes());
                let size = self.0.len() - 4;
                self.align(alignment(of.as_bytes()[0]));
                let start = self.0.len();
                all.iter().for_each(|v| self.value(v));
                let n = (self.0.len() - start) as u32;
                self.0[size..size + 4].copy_from_slice(&n.to_le_bytes());
            }
            V::Struct(all) => {
                self.align(8);
                all.iter().for_each(|v| self.value(v));
            }
            V::Entry(k, v) => {
                self.align(8);
                self.value(k);
                self.value(v);
            }
            V::Variant(v) => {
                let mut s = String::new();
                v.signature(&mut s);
                self.value(&V::Sig(s));
                self.value(v);
            }
        }
    }
}

fn alignment(kind: u8) -> usize {
    match kind {
        b'y' | b'g' | b'v' => 1,
        b'n' | b'q' => 2,
        b'x' | b't' | b'd' | b'(' | b'{' => 8,
        _ => 4,
    }
}

/// What is read comes from another program: nothing in it is trusted.
struct Reader<'a> {
    from: &'a [u8],
    at: usize,
    big: bool,
}

/// How long the first whole type of a signature is.
fn first(s: &[u8]) -> Option<usize> {
    match s.first()? {
        b'a' => Some(1 + first(&s[1..])?),
        b'(' | b'{' => {
            let mut depth = 0usize;
            for (i, c) in s.iter().enumerate() {
                match c {
                    b'(' | b'{' => depth += 1,
                    b')' | b'}' => depth = depth.checked_sub(1)?,
                    _ => {}
                }
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            None
        }
        _ => Some(1),
    }
}

impl Reader<'_> {
    fn align(&mut self, n: usize) {
        self.at = self.at.next_multiple_of(n);
    }
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let s = self.from.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }
    fn number<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.align(N);
        let big = self.big;
        let mut b: [u8; N] = self.take(N)?.try_into().ok()?;
        if big {
            b.reverse();
        }
        Some(b)
    }
    fn u32(&mut self) -> Option<u32> {
        self.number().map(u32::from_le_bytes)
    }
    fn text(&mut self, n: usize) -> Option<String> {
        let s = String::from_utf8(self.take(n)?.to_vec()).ok()?;
        self.take(1)?;
        Some(s)
    }
    /// `kind` is one whole type.
    fn value(&mut self, kind: &[u8], depth: u32) -> Option<V> {
        if depth > 32 {
            return None;
        }
        Some(match kind.first()? {
            b'y' => V::Byte(self.take(1)?[0]),
            b'b' => V::Bool(self.u32()? != 0),
            b'n' => V::I16(self.number().map(i16::from_le_bytes)?),
            b'q' => V::U16(self.number().map(u16::from_le_bytes)?),
            b'i' => V::I32(self.number().map(i32::from_le_bytes)?),
            // A descriptor is its place among those sent along; none is taken.
            b'u' | b'h' => V::U32(self.u32()?),
            b'x' => V::I64(self.number().map(i64::from_le_bytes)?),
            b't' => V::U64(self.number().map(u64::from_le_bytes)?),
            b'd' => V::F64(self.number().map(f64::from_le_bytes)?),
            c @ (b's' | b'o') => {
                let n = self.u32()? as usize;
                let s = self.text(n)?;
                if *c == b's' {
                    V::Str(s)
                } else {
                    V::Path(s)
                }
            }
            b'g' => {
                let n = self.take(1)?[0];
                V::Sig(self.text(n.into())?)
            }
            b'v' => {
                let n = self.take(1)?[0];
                let s = self.text(n.into())?;
                if first(s.as_bytes())? != s.len() {
                    return None;
                }
                V::Variant(Box::new(self.value(s.as_bytes(), depth + 1)?))
            }
            b'a' => {
                let of = &kind[1..];
                let n = self.u32()? as usize;
                self.align(alignment(*of.first()?));
                let end = self.at.checked_add(n).filter(|e| *e <= self.from.len())?;
                let mut all = Vec::new();
                while self.at < end {
                    let before = self.at;
                    all.push(self.value(of, depth + 1)?);
                    if self.at == before {
                        return None;
                    }
                }
                V::Array(String::from_utf8(of.to_vec()).ok()?, all)
            }
            b'(' => {
                self.align(8);
                V::Struct(self.values(kind.get(1..kind.len() - 1)?, depth + 1)?)
            }
            b'{' => {
                self.align(8);
                let mut kv = self
                    .values(kind.get(1..kind.len() - 1)?, depth + 1)?
                    .into_iter();
                V::Entry(Box::new(kv.next()?), Box::new(kv.next()?))
            }
            _ => return None,
        })
    }
    fn values(&mut self, mut kinds: &[u8], depth: u32) -> Option<Vec<V>> {
        let mut all = Vec::new();
        while !kinds.is_empty() {
            let (one, rest) = kinds.split_at(first(kinds)?);
            all.push(self.value(one, depth)?);
            kinds = rest;
        }
        Some(all)
    }
}

const CALL: u8 = 1;
const RETURN: u8 = 2;
const ERROR: u8 = 3;
const SIGNAL: u8 = 4;

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Message {
    kind: u8,
    quiet: bool,
    serial: u32,
    reply_to: u32,
    pub(super) path: String,
    pub(super) interface: String,
    pub(super) member: String,
    error: String,
    destination: String,
    sender: String,
    pub(super) body: Vec<V>,
}

impl Message {
    fn write(&self) -> Vec<u8> {
        let mut body = Writer::default();
        self.body.iter().for_each(|v| body.value(v));
        let mut w = Writer(vec![b'l', self.kind, u8::from(self.quiet), 1]);
        w.put((body.0.len() as u32).to_le_bytes());
        w.put(self.serial.to_le_bytes());
        let mut fields = Vec::new();
        let mut field = |code, v| fields.push(V::Struct(vec![V::Byte(code), variant(v)]));
        if !self.path.is_empty() {
            field(1, V::Path(self.path.clone()));
        }
        for (code, s) in [
            (2, &self.interface),
            (3, &self.member),
            (4, &self.error),
            (6, &self.destination),
        ] {
            if !s.is_empty() {
                field(code, V::Str(s.clone()));
            }
        }
        if self.reply_to != 0 {
            field(5, V::U32(self.reply_to));
        }
        if !self.body.is_empty() {
            field(8, V::Sig(signature(&self.body)));
        }
        w.value(&V::Array("(yv)".into(), fields));
        w.align(8);
        w.0.extend(body.0);
        w.0
    }

    /// The size of the message that starts with these 16 bytes.
    fn size(start: &[u8; 16]) -> Option<(usize, usize)> {
        let mut r = Reader {
            from: start,
            at: 4,
            big: start[0] == b'B',
        };
        let body = r.u32()? as usize;
        r.at = 12;
        let header = 16 + (r.u32()? as usize).next_multiple_of(8);
        // The bus's own limit.
        (body <= 1 << 27 && header <= 1 << 26).then_some((header, body))
    }

    fn read(all: &[u8]) -> Option<Self> {
        let (header, _) = Self::size(all.get(..16)?.try_into().ok()?)?;
        let big = all[0] == b'B';
        let mut r = Reader {
            from: all,
            at: 8,
            big,
        };
        let mut m = Self {
            kind: all[1],
            quiet: all[2] & 1 != 0,
            serial: r.u32()?,
            ..Self::default()
        };
        let mut kinds = String::new();
        for f in r.value(b"a(yv)", 0)?.list() {
            let [code, v] = f.list() else { continue };
            let text = || v.str().unwrap_or_default().to_owned();
            match code.int()? {
                1 => m.path = text(),
                2 => m.interface = text(),
                3 => m.member = text(),
                4 => m.error = text(),
                5 => m.reply_to = v.int()? as u32,
                6 => m.destination = text(),
                7 => m.sender = text(),
                8 => kinds = text(),
                _ => {}
            }
        }
        r.from = all.get(header..)?;
        r.at = 0;
        m.body = r.values(kinds.as_bytes(), 0)?;
        Some(m)
    }
}

type Answer = Result<Vec<V>, String>;
type Then = Box<dyn FnOnce(Answer) + Send>;
type Hear = Arc<dyn Fn(&Message) + Send + Sync>;
/// `None`: it has no such member.
type Serve = Arc<dyn Fn(&Message) -> Option<Vec<V>> + Send + Sync>;

struct Signal {
    path: String,
    interface: String,
    member: String,
    hear: Hear,
}

/// A connection. What it calls back with is called on its thread, which may
/// send but must not wait for an answer.
pub(super) struct Bus {
    stream: Mutex<UnixStream>,
    serial: AtomicU32,
    waiting: Mutex<HashMap<u32, Then>>,
    signals: Mutex<Vec<Signal>>,
    objects: Mutex<Vec<(String, Serve)>>,
    pub(super) name: OnceLock<String>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What is called, and where.
#[derive(Clone, Copy)]
pub(super) struct Target<'a> {
    pub(super) name: &'a str,
    pub(super) path: &'a str,
    pub(super) interface: &'a str,
}

fn connect(addresses: &str) -> std::io::Result<UnixStream> {
    let mut last = std::io::Error::other("no address of a bus");
    for a in addresses.split(';') {
        let Some(a) = a.strip_prefix("unix:") else {
            continue;
        };
        for part in a.split(',') {
            let Some((key, value)) = part.split_once('=') else {
                continue;
            };
            let value = super::super::super::uris::unescape(value.as_bytes());
            let tried = match key {
                "path" => {
                    use std::os::unix::ffi::OsStrExt;
                    UnixStream::connect(std::ffi::OsStr::from_bytes(&value))
                }
                #[cfg(target_os = "linux")]
                "abstract" => {
                    use std::os::linux::net::SocketAddrExt;
                    std::os::unix::net::SocketAddr::from_abstract_name(&value)
                        .and_then(|a| UnixStream::connect_addr(&a))
                }
                _ => continue,
            };
            match tried {
                Ok(s) => return Ok(s),
                Err(e) => last = e,
            }
        }
    }
    Err(last)
}

impl Bus {
    /// The user's.
    pub(super) fn session() -> Option<Arc<Self>> {
        static BUS: OnceLock<Option<Arc<Bus>>> = OnceLock::new();
        BUS.get_or_init(|| {
            // SAFETY: a number.
            let run = format!("unix:path=/run/user/{}/bus", unsafe { libc::getuid() });
            let at = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or(run);
            Self::open(&at)
        })
        .clone()
    }

    /// The machine's.
    pub(super) fn system() -> Option<Arc<Self>> {
        static BUS: OnceLock<Option<Arc<Bus>>> = OnceLock::new();
        BUS.get_or_init(|| {
            let usual =
                "unix:path=/run/dbus/system_bus_socket;unix:path=/var/run/dbus/system_bus_socket";
            let at = std::env::var("DBUS_SYSTEM_BUS_ADDRESS").unwrap_or(usual.into());
            Self::open(&at)
        })
        .clone()
    }

    pub(super) fn open(addresses: &str) -> Option<Arc<Self>> {
        Self::start(addresses)
            .inspect_err(|e| log::debug!("no D-Bus at {addresses:?}: {e}"))
            .ok()
    }

    fn start(addresses: &str) -> std::io::Result<Arc<Self>> {
        let mut stream = connect(addresses)?;
        // Who we are: the kernel tells the bus the same.
        // SAFETY: a number.
        let uid = unsafe { libc::getuid() }.to_string();
        let uid: String = uid.bytes().map(|b| format!("{b:02x}")).collect();
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.write_all(format!("\0AUTH EXTERNAL {uid}\r\n").as_bytes())?;
        let mut line = Vec::new();
        while !line.ends_with(b"\r\n") {
            let mut b = [0];
            stream.read_exact(&mut b)?;
            line.push(b[0]);
            if line.len() > 512 {
                break;
            }
        }
        if !line.starts_with(b"OK ") {
            return Err(std::io::Error::other("the bus does not let us in"));
        }
        stream.write_all(b"BEGIN\r\n")?;
        stream.set_read_timeout(None)?;
        let reading = stream.try_clone()?;
        let bus = Arc::new(Self {
            stream: Mutex::new(stream),
            serial: AtomicU32::new(1),
            waiting: Mutex::default(),
            signals: Mutex::default(),
            objects: Mutex::default(),
            name: OnceLock::new(),
        });
        let b = bus.clone();
        std::thread::Builder::new()
            .name("D-Bus".into())
            .spawn(move || {
                let why = b.listen(reading);
                log::debug!("D-Bus: {why}");
                // Nobody waits for ever.
                for (_, then) in std::mem::take(&mut *lock(&b.waiting)) {
                    then(Err("the bus has gone".into()));
                }
            })?;
        let hello = bus
            .ask(BUS, "Hello", vec![], Duration::from_secs(5))
            .map_err(std::io::Error::other)?;
        let name = hello.first().and_then(V::str).unwrap_or_default();
        let _ = bus.name.set(name.into());
        Ok(bus)
    }

    fn listen(&self, mut from: UnixStream) -> std::io::Error {
        loop {
            let mut all = vec![0; 16];
            if let Err(e) = from.read_exact(&mut all) {
                return e;
            }
            let start = all[..].try_into().unwrap_or([0; 16]);
            let Some((header, body)) = Message::size(&start) else {
                return std::io::Error::other("no message of ours");
            };
            all.resize(header + body, 0);
            if let Err(e) = from.read_exact(&mut all[16..]) {
                return e;
            }
            match Message::read(&all) {
                Some(m) => self.heard(m),
                None => log::debug!("D-Bus: a message that cannot be read"),
            }
        }
    }

    fn heard(&self, m: Message) {
        match m.kind {
            RETURN | ERROR => {
                let then = lock(&self.waiting).remove(&m.reply_to);
                if let Some(then) = then {
                    then(if m.kind == RETURN {
                        Ok(m.body)
                    } else {
                        let why = m.body.first().and_then(V::str).unwrap_or_default();
                        Err(format!("{}: {why}", m.error))
                    });
                }
            }
            SIGNAL => {
                let hear: Vec<Hear> = lock(&self.signals)
                    .iter()
                    .filter(|s| {
                        (s.path.is_empty() || s.path == m.path)
                            && s.interface == m.interface
                            && s.member == m.member
                    })
                    .map(|s| s.hear.clone())
                    .collect();
                hear.iter().for_each(|h| h(&m));
            }
            CALL => {
                let serve: Vec<Serve> = lock(&self.objects)
                    .iter()
                    .filter(|o| o.0 == m.path || (o.0.ends_with('/') && m.path.starts_with(&o.0)))
                    .map(|o| o.1.clone())
                    .collect();
                let answer = if (&*m.interface, &*m.member) == ("org.freedesktop.DBus.Peer", "Ping")
                {
                    Some(vec![])
                } else {
                    serve.iter().find_map(|s| s(&m))
                };
                if m.quiet {
                    return;
                }
                let mut reply = Message {
                    kind: RETURN,
                    quiet: true,
                    reply_to: m.serial,
                    destination: m.sender,
                    ..Message::default()
                };
                match answer {
                    Some(body) => reply.body = body,
                    None => {
                        reply.kind = ERROR;
                        reply.error = "org.freedesktop.DBus.Error.UnknownMethod".into();
                        reply.body = vec![format!("no {}.{}", m.interface, m.member).into()];
                    }
                }
                self.send(reply);
            }
            _ => {}
        }
    }

    fn send(&self, mut m: Message) -> u32 {
        if m.serial == 0 {
            m.serial = self.next();
        }
        let all = m.write();
        if let Err(e) = lock(&self.stream).write_all(&all) {
            log::debug!("D-Bus: {e}");
            if let Some(then) = lock(&self.waiting).remove(&m.serial) {
                then(Err(e.to_string()));
            }
        }
        m.serial
    }

    fn next(&self) -> u32 {
        // Never 0, which is no serial.
        self.serial.fetch_add(1, Ordering::Relaxed).max(1)
    }

    /// Calls a method, and `then` with what it answers.
    pub(super) fn call(
        &self,
        to: Target<'_>,
        member: &str,
        body: Vec<V>,
        then: impl FnOnce(Answer) + Send + 'static,
    ) {
        let serial = self.next();
        lock(&self.waiting).insert(serial, Box::new(then));
        self.send(Message {
            kind: CALL,
            serial,
            path: to.path.into(),
            interface: to.interface.into(),
            member: member.into(),
            destination: to.name.into(),
            body,
            ..Message::default()
        });
    }

    /// The same, waiting for it. Not on the bus's own thread.
    pub(super) fn ask(
        &self,
        to: Target<'_>,
        member: &str,
        body: Vec<V>,
        at_most: Duration,
    ) -> Answer {
        let (send, answer) = mpsc::channel();
        self.call(to, member, body, move |a| {
            let _ = send.send(a);
        });
        answer
            .recv_timeout(at_most)
            .unwrap_or_else(|_| Err("no answer".into()))
    }

    /// Calls `hear` whenever something is told: on any path, if it is empty,
    /// and by anyone, if the name is. GNOME tells of a notification from two
    /// programs, and only one has the name.
    pub(super) fn on(
        &self,
        from: Target,
        member: &str,
        hear: impl Fn(&Message) + Send + Sync + 'static,
    ) {
        let Target {
            name,
            path,
            interface,
        } = from;
        lock(&self.signals).push(Signal {
            path: path.into(),
            interface: interface.into(),
            member: member.into(),
            hear: Arc::new(hear),
        });
        let mut rule = format!("type='signal',interface='{interface}',member='{member}'");
        for (key, v) in [("path", path), ("sender", name)] {
            if !v.is_empty() {
                rule += &format!(",{key}='{v}'");
            }
        }
        self.call(BUS, "AddMatch", vec![rule.into()], |_| {});
    }

    pub(super) fn off(&self, path: &str) {
        lock(&self.signals).retain(|s| s.path != path);
    }

    /// Answers what is asked of an object, or of all below a path that ends
    /// with a slash.
    pub(super) fn serve(
        &self,
        path: &str,
        answer: impl Fn(&Message) -> Option<Vec<V>> + Send + Sync + 'static,
    ) {
        let mut all = lock(&self.objects);
        all.retain(|o| o.0 != path);
        all.push((path.into(), Arc::new(answer)));
    }

    pub(super) fn unserve(&self, path: &str) {
        lock(&self.objects).retain(|o| o.0 != path);
    }

    pub(super) fn tell(&self, path: &str, interface: &str, member: &str, body: Vec<V>) {
        self.send(Message {
            kind: SIGNAL,
            quiet: true,
            path: path.into(),
            interface: interface.into(),
            member: member.into(),
            body,
            ..Message::default()
        });
    }

    /// Takes a name for the program. `false`: another has it.
    pub(super) fn take_name(&self, name: &str) -> bool {
        // Not to wait for it: 4.
        let asked = vec![name.into(), V::U32(4)];
        let got = self.ask(BUS, "RequestName", asked, Duration::from_secs(2));
        matches!(got.as_deref(), Ok([V::U32(1 | 4)]))
    }
}

pub(super) const BUS: Target<'static> = Target {
    name: "org.freedesktop.DBus",
    path: "/org/freedesktop/DBus",
    interface: "org.freedesktop.DBus",
};

/// What an object with these answers `org.freedesktop.DBus.Properties` with.
pub(super) fn properties(
    m: &Message,
    interface: &str,
    all: impl FnOnce() -> Vec<(&'static str, V)>,
) -> Option<Vec<V>> {
    if m.interface != "org.freedesktop.DBus.Properties"
        || m.body.first().and_then(V::str) != Some(interface)
    {
        return None;
    }
    match &*m.member {
        "GetAll" => Some(vec![dict(all())]),
        "Get" => {
            let name = m.body.get(1)?.str()?;
            let (_, v) = all().into_iter().find(|p| p.0 == name)?;
            Some(vec![variant(v)])
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message() -> Message {
        Message {
            kind: CALL,
            serial: 7,
            path: "/a/b".into(),
            interface: "x.y".into(),
            member: "Do".into(),
            destination: "x.y".into(),
            body: vec![
                "日本".into(),
                V::Byte(3),
                dict([
                    ("on", true.into()),
                    (
                        "icons",
                        V::Array(
                            "(iiay)".into(),
                            vec![V::Struct(vec![1.into(), 2.into(), bytes(&[1, 2, 3])])],
                        ),
                    ),
                ]),
                V::F64(0.5),
                V::Array("x".into(), vec![]),
                V::Path("/c".into()),
            ],
            ..Message::default()
        }
    }

    #[test]
    fn a_message_is_read_as_it_was_written() {
        let m = message();
        let bytes = m.write();
        let (header, body) = Message::size(bytes[..16].try_into().unwrap()).unwrap();
        assert_eq!(header + body, bytes.len());
        let back = Message::read(&bytes).unwrap();
        assert_eq!(back, m);
        assert_eq!(back.body[2].get("on").and_then(V::bool), Some(true));
    }

    #[test]
    fn nothing_that_comes_makes_it_panic() {
        let whole = message().write();
        for i in 0..whole.len() {
            let _ = Message::read(&whole[..i]);
            for with in [0, 1, 0x7f, 0xff, b'a', b'('] {
                let mut broken = whole.clone();
                broken[i] = with;
                let _ = Message::read(&broken);
            }
        }
    }

    /// The program and itself over a real bus, where there is one.
    #[test]
    fn a_call_goes_there_and_back() {
        let Some(bus) = Bus::session() else {
            eprintln!("skipped: no session bus");
            return;
        };
        bus.serve("/dev/threers/Test", |m| match &*m.member {
            "Double" => Some(vec![V::I64(m.body.first()?.int()? * 2)]),
            _ => None,
        });
        let me = bus.name.get().unwrap().clone();
        let to = Target {
            name: &me,
            path: "/dev/threers/Test",
            interface: "dev.threers.Test",
        };
        let soon = Duration::from_secs(5);
        assert_eq!(
            bus.ask(to, "Double", vec![21.into()], soon),
            Ok(vec![V::I64(42)])
        );
        assert!(bus.ask(to, "Nothing", vec![], soon).is_err());
        let (send, heard) = mpsc::channel();
        let from = Target {
            name: "",
            path: "/dev/threers/Test",
            interface: "dev.threers.Test",
        };
        bus.on(from, "Rang", move |m| {
            let _ = send.send(m.body.clone());
        });
        // After the bus has the rule.
        bus.ask(BUS, "GetId", vec![], soon).unwrap();
        bus.tell(
            "/dev/threers/Test",
            "dev.threers.Test",
            "Rang",
            vec!["!".into()],
        );
        assert_eq!(heard.recv_timeout(soon), Ok(vec!["!".into()]));
    }
}
