//! Several people on one design over a network.

use super::kept::Design;
use super::save::{get, object};
use super::sealed::{self, Cipher, Keys};
use super::versions::{Change, Seen, Shared};
use super::CadError;
use crate::loaders::json::{self, Value};
use crate::params::Params;
use std::collections::hash_map::RandomState;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

/// The longest line from somebody who is not known yet, and from others.
const GREETING: u64 = 1 << 20;
const LINE: u64 = 1 << 28;
const PATIENCE: Duration = Duration::from_secs(10);

fn fail<T>(m: impl Into<String>) -> Result<T, CadError> {
    Err(CadError(m.into()))
}

fn io(e: std::io::Error) -> CadError {
    CadError(e.to_string())
}

/// The end of a line that is read from. With a cipher, what comes is sealed.
struct Ear {
    from: BufReader<TcpStream>,
    seal: Option<Arc<Cipher>>,
    n: u64,
}

/// The end that is written to.
struct Mouth {
    out: TcpStream,
    seal: Option<Arc<Cipher>>,
    n: u64,
}

impl Ear {
    /// One line, or `None` at the end.
    fn line(&mut self, most: u64) -> Result<Option<Value>, CadError> {
        let out = match &self.seal {
            Some(cipher) => match sealed::read(&mut self.from, cipher, &mut self.n, most)? {
                Some(out) => out,
                None => return Ok(None),
            },
            None => {
                let mut out = Vec::new();
                (self.from.by_ref().take(most))
                    .read_until(b'\n', &mut out)
                    .map_err(io)?;
                match out.pop() {
                    None => return Ok(None),
                    Some(b'\n') => {}
                    Some(_) if out.len() as u64 + 1 == most => {
                        return fail("a message is too long");
                    }
                    // Cut off: it is as if it had not come.
                    Some(_) => return Ok(None),
                }
                out
            }
        };
        let text = String::from_utf8(out).map_err(|_| CadError("a message is no text".into()))?;
        json::parse(&text).map(Some).map_err(|e| CadError(e.into()))
    }
}

impl Mouth {
    /// Sends a line, which ends in a new line.
    fn say(&mut self, line: &str) -> std::io::Result<()> {
        match &self.seal {
            Some(cipher) => {
                let text = line.strip_suffix('\n').unwrap_or(line).as_bytes();
                sealed::write(&mut self.out, cipher, &mut self.n, text)
            }
            None => self.out.write_all(line.as_bytes()),
        }
    }
}

fn text(v: &Value, name: &str) -> Result<String, CadError> {
    let t = get(v, name).map_err(CadError)?.as_str();
    t.map(String::from)
        .ok_or_else(|| CadError(format!("{name} is no text")))
}

fn whole(v: &Value) -> Option<u64> {
    let n = v.as_number()?;
    (n >= 0.0 && n.fract() == 0.0 && n < 9e15).then_some(n as u64)
}

fn seen_value(s: &Seen) -> Value {
    let all = s
        .iter()
        .map(|(k, n)| (k.to_string(), Value::Number(*n as f64)));
    Value::Object(all.collect())
}

fn read_seen(v: &Value) -> Seen {
    let all = v.as_object().into_iter().flatten();
    all.filter_map(|(k, n)| Some((k.parse().ok()?, whole(n)?)))
        .collect()
}

fn read_changes(v: &Value) -> Result<Vec<Change>, CadError> {
    let all = get(v, "changes").map_err(CadError)?.as_array();
    let all = all.ok_or_else(|| CadError("no list of changes".into()))?;
    all.iter().map(Change::read).collect()
}

fn changes_value<'a>(all: impl Iterator<Item = &'a Change>) -> Value {
    Value::Array(all.map(Change::value).collect())
}

struct Guest {
    site: u32,
    /// What only that one knows, to come back with.
    key: String,
    /// `None` while away.
    to: Option<Sender<Arc<str>>>,
    line: Option<TcpStream>,
    /// Whose key it is, on a sealed line.
    who: Option<[u8; 32]>,
}

struct Room {
    /// As [`Shared::to_json`] has it, without the changes.
    start: HashMap<String, Value>,
    log: Vec<Change>,
    known: HashSet<(u32, u64)>,
    guests: BTreeMap<u32, Guest>,
    next: u32,
}

impl Room {
    fn whole(&self) -> Value {
        let mut all = self.start.clone();
        all.insert("changes".into(), changes_value(self.log.iter()));
        Value::Object(all)
    }

    fn seen(&self) -> Seen {
        let mut out = Seen::new();
        for (site, nth) in &self.known {
            let n = out.entry(*site).or_insert(0);
            *n = (*n).max(nth + 1);
        }
        // Without a gap: what came is in order, but for one who came back.
        for (site, n) in &mut out {
            *n = (0..*n)
                .find(|k| !self.known.contains(&(*site, *k)))
                .unwrap_or(*n);
        }
        out
    }
}

struct Inner {
    word: String,
    /// `None` where lines are not sealed.
    #[cfg_attr(not(feature = "sealed"), allow(dead_code))]
    keys: Option<Keys>,
    rooms: Mutex<HashMap<String, Room>>,
    over: AtomicBool,
}

impl Inner {
    fn rooms(&self) -> MutexGuard<'_, HashMap<String, Room>> {
        self.rooms.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Where those who work on designs together meet: it passes each one's changes
/// on to the others, and has all of them for who joins later.
///
/// Whoever knows the word may read and change what is shared. Opened with
/// [`open`](Self::open), neither that word nor what is sent is hidden from
/// who listens in on the network: that is for a network that is trusted.
/// Opened with `open_sealed` (feature `sealed`), all of it is encrypted, the
/// host and each guest have a key they are known by, and the host may let in
/// only the keys it names.
///
/// ```
/// use threers::cad::{Assembly, Host, Meeting};
/// use threers::Params;
/// use std::time::Duration;
///
/// // On port 0 the system picks a free one.
/// let host = Host::open("127.0.0.1:0", "open sesame")?;
/// let mut table = Assembly::new();
/// table.add_bare("top");
/// host.share("table", &table, &Params::new())?;
///
/// let mut ann = Meeting::<Assembly>::join(host.address(), "open sesame", "table")?;
/// let mut ben = Meeting::<Assembly>::join(host.address(), "open sesame", "table")?;
/// ann.shared.design.add_bare("leg");
/// ann.sync()?;
/// // A program does this with each frame, and without waiting: `sync`.
/// ben.wait(Duration::from_secs(5))?;
/// assert_eq!(ben.shared.design.components().count(), 2);
/// # Ok::<(), threers::cad::CadError>(())
/// ```
pub struct Host {
    address: SocketAddr,
    inner: Arc<Inner>,
}

impl Host {
    /// Starts to listen. `word` is what those who join must know.
    pub fn open(address: impl ToSocketAddrs, word: &str) -> Result<Host, CadError> {
        Host::listen(address, word, None)
    }

    /// Starts to listen on lines that are sealed: what is sent is encrypted,
    /// and nobody can change it on the way or pass for another.
    ///
    /// `me` is who this host is; give its [`Identity::public`] to those who
    /// join, so that they speak to nobody else. `only` are the keys of those
    /// who may come in, and `None` lets in whoever knows the word.
    ///
    /// The word is a second lock, not the first: one who is let try may
    /// work through short words at leisure afterwards. Name the keys, or
    /// choose a long word.
    ///
    /// ```
    /// use threers::cad::{Assembly, Host, Identity, Meeting};
    /// use threers::Params;
    /// use std::time::Duration;
    ///
    /// let (host, ann, ben) = (Identity::new()?, Identity::new()?, Identity::new()?);
    /// let only = [ann.public(), ben.public()];
    /// let table = Host::open_sealed("127.0.0.1:0", "a long word", &host, Some(&only))?;
    /// table.share("table", &Assembly::new(), &Params::new())?;
    ///
    /// let at = table.address();
    /// let mut a = Meeting::<Assembly>::join_sealed(at, "a long word", "table", &ann, Some(host.public()))?;
    /// let mut b = Meeting::<Assembly>::join_sealed(at, "a long word", "table", &ben, Some(host.public()))?;
    /// a.shared.design.add_bare("leg");
    /// a.sync()?;
    /// b.wait(Duration::from_secs(5))?;
    /// assert_eq!(b.shared.design.components().count(), 1);
    /// // Who is there, by number and by key.
    /// assert_eq!(table.who("table"), [(a.site(), ann.public()), (b.site(), ben.public())]);
    ///
    /// // A stranger is not let in, even with the word.
    /// let eve = Identity::new()?;
    /// assert!(Meeting::<Assembly>::join_sealed(at, "a long word", "table", &eve, None).is_err());
    /// # Ok::<(), threers::cad::CadError>(())
    /// ```
    #[cfg(feature = "sealed")]
    pub fn open_sealed(
        address: impl ToSocketAddrs,
        word: &str,
        me: &sealed::Identity,
        only: Option<&[[u8; 32]]>,
    ) -> Result<Host, CadError> {
        let keys = Keys {
            me: me.clone(),
            only: only.map(<[_]>::to_vec),
        };
        Host::listen(address, word, Some(keys))
    }

    fn listen(
        address: impl ToSocketAddrs,
        word: &str,
        keys: Option<Keys>,
    ) -> Result<Host, CadError> {
        if word.is_empty() {
            return fail("there is to be a word to join with");
        }
        let listener = TcpListener::bind(address).map_err(io)?;
        let address = listener.local_addr().map_err(io)?;
        let inner = Arc::new(Inner {
            word: word.into(),
            keys,
            rooms: Mutex::new(HashMap::new()),
            over: AtomicBool::new(false),
        });
        let own = inner.clone();
        thread::spawn(move || {
            for s in listener.incoming() {
                if own.over.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(s) = s else {
                    // Out of files, say: it may pass.
                    thread::sleep(Duration::from_millis(50));
                    continue;
                };
                let own = own.clone();
                thread::spawn(move || receive(&own, s));
            }
        });
        Ok(Host { address, inner })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Lets others join in on a design, by a name.
    pub fn share<T: Design>(
        &self,
        name: &str,
        design: &T,
        params: &Params,
    ) -> Result<(), CadError> {
        self.put::<T>(name, &Shared::new(1, design, params)?.to_json())
    }

    /// The same with what [`save`](Self::save) gave, and every change in it.
    pub fn resume<T: Design>(&self, name: &str, saved: &str) -> Result<(), CadError> {
        self.put::<T>(name, saved)
    }

    fn put<T: Design>(&self, name: &str, src: &str) -> Result<(), CadError> {
        // Read once whole, so that what is wrong with it is said here.
        Shared::<T>::join((1 << 20) - 1, src)?;
        let v = json::parse(src).map_err(|e| CadError(e.into()))?;
        let log = read_changes(&v)?;
        let mut start = v.as_object().cloned().unwrap_or_default();
        start.remove("changes");
        let room = Room {
            start,
            known: log.iter().map(Change::own).collect(),
            next: log.iter().map(Change::by).max().unwrap_or(0) + 1,
            log,
            guests: BTreeMap::new(),
        };
        let mut rooms = self.inner.rooms();
        if rooms.contains_key(name) {
            return fail(format!("{name} is shared already"));
        }
        rooms.insert(name.into(), room);
        Ok(())
    }

    /// A design with every change so far, to go on with another day.
    pub fn save(&self, name: &str) -> Option<String> {
        Some(self.inner.rooms().get(name)?.whole().to_json())
    }

    /// Who is there now on sealed lines: each one's number, as
    /// [`Change::by`] has it, and key.
    pub fn who(&self, name: &str) -> Vec<(u32, [u8; 32])> {
        let rooms = self.inner.rooms();
        let there = |g: &Guest| g.who.filter(|_| g.to.is_some()).map(|k| (g.site, k));
        let of = |r: &Room| r.guests.values().filter_map(there).collect();
        rooms.get(name).map_or(Vec::new(), of)
    }

    /// How many are there now.
    pub fn guests(&self, name: &str) -> usize {
        let rooms = self.inner.rooms();
        let of = |r: &Room| r.guests.values().filter(|g| g.to.is_some()).count();
        rooms.get(name).map_or(0, of)
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.inner.over.store(true, Ordering::SeqCst);
        for g in self.inner.rooms().values().flat_map(|r| r.guests.values()) {
            if let Some(l) = &g.line {
                let _ = l.shutdown(Shutdown::Both);
            }
        }
        // So that it looks up once more, from listening.
        let mut to = self.address;
        if to.ip().is_unspecified() {
            to.set_ip(match to.ip() {
                std::net::IpAddr::V4(_) => std::net::Ipv4Addr::LOCALHOST.into(),
                std::net::IpAddr::V6(_) => std::net::Ipv6Addr::LOCALHOST.into(),
            });
        }
        let _ = TcpStream::connect_timeout(&to, Duration::from_secs(1));
    }
}

/// As long for any two of a length.
fn equal(a: &str, b: &str) -> bool {
    let other = a.bytes().zip(b.bytes()).fold(0, |s, (a, b)| s | (a ^ b));
    a.len() == b.len() && other == 0
}

fn random() -> String {
    // The standard library's own hashes start from random numbers.
    let one = || RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", one(), one())
}

/// Serves one guest until they go.
fn receive(host: &Inner, stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(PATIENCE));
    let _ = stream.set_nodelay(true);
    let Ok(out) = stream.try_clone() else {
        return;
    };
    let mut from = Ear {
        from: BufReader::new(stream),
        seal: None,
        n: 0,
    };
    #[cfg_attr(not(feature = "sealed"), allow(unused_mut))]
    let (mut mouth, mut met) = (
        Mouth {
            out,
            seal: None,
            n: 0,
        },
        Ok(()),
    );
    #[cfg(feature = "sealed")]
    if let Some(keys) = &host.keys {
        let Ok(cipher) = sealed::answer(&mut from.from, &mut mouth.out, &host.word, &keys.me)
        else {
            return;
        };
        let cipher = Arc::new(cipher);
        (from.seal, mouth.seal) = (Some(cipher.clone()), Some(cipher.clone()));
        if keys
            .only
            .as_ref()
            .is_some_and(|o| !o.contains(&cipher.peer()))
        {
            met = fail("this key is not let in here");
        }
    }
    let who = from.seal.as_ref().map(|c| c.peer());
    let mut mouth = Some(mouth);
    let met = met
        .and_then(|()| from.line(GREETING))
        .and_then(|v| v.ok_or_else(|| CadError("nothing was said".into())))
        .and_then(|v| greet(host, &v, &mut mouth, who));
    let (room, site, key) = match met {
        Ok(m) => m,
        Err(e) => {
            let no = object([("no", Value::string(&e.0))]).to_json();
            if let Some(mouth) = &mut mouth {
                let _ = mouth.say(&format!("{no}\n"));
            }
            return;
        }
    };
    let mut from_line = from;
    let from = &mut from_line;
    let _ = from.from.get_ref().set_read_timeout(None);
    while let Ok(Some(v)) = from.line(LINE) {
        let Ok(all) = read_changes(&v) else { break };
        // Nobody speaks for another.
        if all.iter().any(|c| c.by() != site) {
            break;
        }
        let mut rooms = host.rooms();
        let Some(r) = rooms.get_mut(&room) else { break };
        let new = all.into_iter().filter(|c| r.known.insert(c.own()));
        let new: Vec<Change> = new.collect();
        if new.is_empty() {
            continue;
        }
        let said = object([("changes", changes_value(new.iter()))]).to_json();
        let said: Arc<str> = format!("{said}\n").into();
        r.log.extend(new);
        for g in r.guests.values().filter(|g| g.site != site) {
            if let Some(to) = &g.to {
                let _ = to.send(said.clone());
            }
        }
    }
    let _ = from.from.get_ref().shutdown(Shutdown::Both);
    let mut rooms = host.rooms();
    let guest = rooms.get_mut(&room).and_then(|r| r.guests.get_mut(&site));
    // Unless they are back already on another line.
    let own = |l: &TcpStream| l.peer_addr().ok() == from.from.get_ref().peer_addr().ok();
    if let Some(g) = guest
        && g.key == key
        && g.line.as_ref().is_none_or(own)
    {
        (g.to, g.line) = (None, None);
    }
}

/// Lets a guest in, and starts to send to them.
///
/// `who` is their key on a sealed line, where the word was asked for as the
/// line was sealed.
fn greet(
    host: &Inner,
    v: &Value,
    mouth: &mut Option<Mouth>,
    who: Option<[u8; 32]>,
) -> Result<(String, u32, String), CadError> {
    if who.is_none() && !equal(&text(v, "word")?, &host.word) {
        return fail("that is not the word");
    }
    let name = text(v, "room")?;
    let mut rooms = host.rooms();
    if host.over.load(Ordering::SeqCst) {
        return fail("it is over");
    }
    let r = rooms.get_mut(&name);
    let r = r.ok_or_else(|| CadError(format!("no {name} is shared here")))?;
    let back = v.get("site").and_then(whole);
    let (site, key, answer) = match back {
        Some(site) => {
            let key = text(v, "key")?;
            let site = site as u32;
            let known = r.guests.get(&site);
            // And nobody comes back as another: the key is the same too.
            let known = known.is_some_and(|g| equal(&g.key, &key) && g.who == who);
            if !known {
                return fail("nobody here had that number");
            }
            let seen = v.get("seen").map(read_seen).unwrap_or_default();
            let lacks = |c: &&Change| {
                let (site, nth) = c.own();
                nth >= seen.get(&site).copied().unwrap_or(0)
            };
            let answer = object([
                ("seen", seen_value(&r.seen())),
                ("changes", changes_value(r.log.iter().filter(lacks))),
            ]);
            (site, key, answer)
        }
        None => {
            let (site, key) = (r.next, random());
            // The last is for reading alone.
            if site >= (1 << 20) - 1 {
                return fail("there were too many here");
            }
            r.next += 1;
            let answer = object([
                ("site", Value::Number(site.into())),
                ("key", Value::string(&key)),
                ("all", r.whole()),
            ]);
            (site, key, answer)
        }
    };
    let Some(stream) = mouth.as_ref().map(|m| m.out.try_clone()) else {
        return fail("there is no line to answer on");
    };
    let stream = stream.map_err(io)?;
    let Some(mut out) = mouth.take() else {
        return fail("there is no line to answer on");
    };
    let (to, said) = channel::<Arc<str>>();
    let _ = to.send(format!("{}\n", answer.to_json()).into());
    if let Some(Guest { line: Some(l), .. }) = r.guests.get(&site) {
        let _ = l.shutdown(Shutdown::Both);
    }
    let guest = Guest {
        site,
        key: key.clone(),
        to: Some(to),
        line: Some(stream),
        who,
    };
    r.guests.insert(site, guest);
    thread::spawn(move || {
        for s in said {
            if out.say(&s).is_err() {
                break;
            }
        }
        let _ = out.out.shutdown(Shutdown::Both);
    });
    Ok((name, site, key))
}

/// A design that is shared at a [`Host`].
pub struct Meeting<T: Design> {
    /// To be edited: see [`Shared`].
    pub shared: Shared<T>,
    address: Vec<SocketAddr>,
    word: String,
    room: String,
    site: u32,
    key: String,
    line: Line,
    seal: Seal,
}

/// Who one is on sealed lines, and whom one asks for; nothing on others.
#[cfg(feature = "sealed")]
type Seal = Option<(sealed::Identity, Option<[u8; 32]>)>;
#[cfg(not(feature = "sealed"))]
type Seal = Option<std::convert::Infallible>;

struct Line {
    out: Mouth,
    come: Receiver<Result<Value, CadError>>,
}

impl Drop for Line {
    fn drop(&mut self) {
        let _ = self.out.out.shutdown(Shutdown::Both);
    }
}

fn dial(
    address: &[SocketAddr],
    hello: &Value,
    word: &str,
    seal: &Seal,
) -> Result<(Line, Value), CadError> {
    let mut last = CadError("there is no such address".into());
    for a in address {
        let out = match TcpStream::connect_timeout(a, PATIENCE) {
            Ok(s) => s,
            Err(e) => {
                last = io(e);
                continue;
            }
        };
        let _ = out.set_nodelay(true);
        out.set_read_timeout(Some(PATIENCE)).map_err(io)?;
        let mut from = Ear {
            from: BufReader::new(out.try_clone().map_err(io)?),
            seal: None,
            n: 0,
        };
        let mut out = Mouth {
            out,
            seal: None,
            n: 0,
        };
        #[cfg(feature = "sealed")]
        if let Some((me, host)) = seal {
            let cipher = sealed::call(&mut from.from, &mut out.out, word, me, *host)?;
            let cipher = Arc::new(cipher);
            (from.seal, out.seal) = (Some(cipher.clone()), Some(cipher));
        }
        let _ = (word, seal);
        let hello = format!("{}\n", hello.to_json());
        let answer = out.say(&hello).map_err(io).and_then(|()| from.line(LINE));
        let answer = match (answer, out.seal.is_some()) {
            (Ok(Some(answer)), _) => answer,
            // A host says nothing to who does not know its word: it closes
            // the line, which is seen here as its end or as an error.
            (Ok(None) | Err(_), true) => {
                return fail("the host closed the line: that is not the word");
            }
            (Ok(None), false) => return fail("there was no answer"),
            (Err(e), false) => return Err(e),
        };
        if let Some(no) = answer.get("no").and_then(Value::as_str) {
            return fail(no);
        }
        out.out.set_read_timeout(None).map_err(io)?;
        let (to, come) = channel();
        thread::spawn(move || loop {
            let v = match from.line(LINE) {
                Ok(None) => break,
                Ok(Some(v)) => Ok(v),
                Err(e) => Err(e),
            };
            let over = v.is_err();
            if to.send(v).is_err() || over {
                break;
            }
        });
        return Ok((Line { out, come }, answer));
    }
    Err(last)
}

impl<T: Design> Meeting<T> {
    /// Joins in on what is shared by a name.
    pub fn join(
        address: impl ToSocketAddrs,
        word: &str,
        name: &str,
    ) -> Result<Meeting<T>, CadError> {
        Meeting::come(address, word, name, None)
    }

    /// Joins in at a host that was opened with [`Host::open_sealed`], as
    /// `me`. With `host`, the host has to have that key: without, it is
    /// whoever knows the word.
    #[cfg(feature = "sealed")]
    pub fn join_sealed(
        address: impl ToSocketAddrs,
        word: &str,
        name: &str,
        me: &sealed::Identity,
        host: Option<[u8; 32]>,
    ) -> Result<Meeting<T>, CadError> {
        Meeting::come(address, word, name, Some((me.clone(), host)))
    }

    /// The key of the host, on a sealed line.
    pub fn host(&self) -> Option<[u8; 32]> {
        self.line.out.seal.as_ref().map(|c| c.peer())
    }

    fn come(
        address: impl ToSocketAddrs,
        word: &str,
        name: &str,
        seal: Seal,
    ) -> Result<Meeting<T>, CadError> {
        let address: Vec<SocketAddr> = address.to_socket_addrs().map_err(io)?.collect();
        // On a sealed line the word was asked for already, and is not sent.
        let said = if seal.is_some() { "" } else { word };
        let hello = object([("word", Value::string(said)), ("room", Value::string(name))]);
        let (line, v) = dial(&address, &hello, word, &seal)?;
        let site = v.get("site").and_then(whole).unwrap_or(0) as u32;
        let all = get(&v, "all").map_err(CadError)?;
        Ok(Meeting {
            shared: Shared::join(site, &all.to_json())?,
            address,
            word: word.into(),
            room: name.into(),
            site,
            key: text(&v, "key")?,
            line,
            seal,
        })
    }

    #[cfg(test)]
    pub(super) fn line_for_tests(&self) -> &TcpStream {
        &self.line.out.out
    }

    /// One's own number.
    pub fn site(&self) -> u32 {
        self.site
    }

    /// Sends what was edited here, and does what came from others: how many
    /// changes that were. It does not wait for any.
    ///
    /// An error may be that the connection is gone: nothing is lost by it, and
    /// [`rejoin`](Self::rejoin) goes on.
    pub fn sync(&mut self) -> Result<usize, CadError> {
        self.send()?;
        let mut all = Vec::new();
        let mut gone = None;
        loop {
            match self.line.come.try_recv() {
                Ok(Ok(v)) => all.extend(read_changes(&v)?),
                Ok(Err(e)) => gone = Some(e),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    gone.get_or_insert(CadError("the connection is gone".into()));
                    break;
                }
            }
        }
        let n = self.shared.receive(&all)?;
        // What did come is done first.
        match gone.filter(|_| n == 0) {
            Some(e) => Err(e),
            None => Ok(n),
        }
    }

    fn send(&mut self) -> Result<(), CadError> {
        let own = self.shared.changes()?;
        if own.is_empty() {
            return Ok(());
        }
        self.say(&own)
    }

    fn say(&mut self, own: &[Change]) -> Result<(), CadError> {
        let said = object([("changes", changes_value(own.iter()))]).to_json();
        let out = &mut self.line.out;
        out.say(&format!("{said}\n")).map_err(|e| match e.kind() {
            ErrorKind::BrokenPipe => CadError("the connection is gone".into()),
            _ => io(e),
        })
    }

    /// As [`sync`](Self::sync), but waits for something to come, at most this
    /// long.
    pub fn wait(&mut self, most: Duration) -> Result<usize, CadError> {
        self.send()?;
        match self.line.come.recv_timeout(most) {
            Ok(v) => {
                let n = self.shared.receive(&read_changes(&v?)?)?;
                Ok(n + self.sync()?)
            }
            Err(RecvTimeoutError::Timeout) => Ok(0),
            Err(RecvTimeoutError::Disconnected) => fail("the connection is gone"),
        }
    }

    /// Connects again, with what was edited here meanwhile.
    pub fn rejoin(&mut self) -> Result<(), CadError> {
        self.shared.changes()?;
        let said = if self.seal.is_some() { "" } else { &self.word };
        let hello = object([
            ("word", Value::string(said)),
            ("room", Value::string(&self.room)),
            ("site", Value::Number(self.site.into())),
            ("key", Value::string(&self.key)),
            ("seen", seen_value(&self.shared.seen())),
        ]);
        let (line, v) = dial(&self.address, &hello, &self.word, &self.seal)?;
        self.line = line;
        self.shared.receive(&read_changes(&v)?)?;
        let there = v.get("seen").map(read_seen).unwrap_or_default();
        let mut own = self.shared.since(&there);
        own.retain(|c| c.by() == self.site);
        if own.is_empty() {
            return Ok(());
        }
        self.say(&own)
    }
}
