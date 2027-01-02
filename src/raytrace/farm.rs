//! Network rendering: one render shared between machines.
//!
//! A [`RenderClient`] waits on a port for work. A [`Farm`] knows the
//! clients' addresses; given a [`Job`] it cuts each frame's samples into
//! shares, hands a share to whichever client is free, and merges what comes
//! back into the film one machine tracing every sample would have made.
//! There is no server in the middle: the machine that wants the picture
//! talks to each client itself, and renders shares of its own meanwhile.
//! A still is shared sample by sample, so every client works on it; an
//! animation frame by frame (or both).
//!
//! The scene travels as *an asset*: bytes of some kind — a `.glb`, a file
//! of your own — that both ends turn into a [`Shot`] with a loader
//! registered under that kind ([`Loaders`]). A client is sent an asset
//! once and keeps it by its hash; every later share and frame of the job
//! names it.
//!
//! A client that fails or goes quiet loses its share to the others, and a
//! render finishes as long as anything is left to trace it. Which client
//! traced which share does not change the picture: share `k` is always the
//! same samples of the one sequence
//! ([`RaytraceSettings::sample_offset`]).
//!
//! [`FarmServer`] is the queue over that: jobs submitted, rendered in turn
//! to files, watched and cancelled — from code, or from a browser at the
//! address it serves.
//!
//! Clients trace without adaptive sampling and without denoising; the
//! merged film is denoised once, at the head, if the shot's settings say
//! so. The secret is a guard against a stray client on the network, not
//! against an attacker: run farms on networks you trust.

use super::{FilmCheckpoint, RaytraceRenderer, RaytraceSettings};
use crate::cameras::Camera;
use crate::scene::Scene;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const MAGIC: u32 = 0x4652_3352; // "R3RF"
const VERSION: u32 = 1;
/// The longest message either side will read: an asset, or a film.
const MAX_MESSAGE: u64 = 1 << 32;
/// Assets a client keeps.
const KEPT_ASSETS: usize = 8;

/// What went wrong with a network render.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FarmError(pub String);

impl std::fmt::Display for FarmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for FarmError {}

fn fail<T>(m: impl Into<String>) -> Result<T, FarmError> {
    Err(FarmError(m.into()))
}

fn io(e: std::io::Error) -> FarmError {
    FarmError(e.to_string())
}

/// A scene ready to trace: what a loader makes of an asset at a time.
pub struct Shot {
    pub scene: Scene,
    pub camera: Box<dyn Camera>,
    /// The render's settings. A job sets the samples; the farm turns
    /// adaptive sampling off, and denoises only the merged film.
    pub settings: RaytraceSettings,
}

type Loader = Arc<dyn Fn(&[u8], f64) -> Result<Shot, String> + Send + Sync>;

/// How assets become shots, by kind. Both ends of a farm need the same.
#[derive(Clone, Default)]
pub struct Loaders(HashMap<String, Loader>);

impl Loaders {
    pub fn new() -> Self {
        Self::default()
    }

    /// Assets of `kind` are read by `load`, which is given the bytes and
    /// the time of the frame in seconds.
    pub fn with(
        mut self,
        kind: &str,
        load: impl Fn(&[u8], f64) -> Result<Shot, String> + Send + Sync + 'static,
    ) -> Self {
        self.0.insert(kind.to_string(), Arc::new(load));
        self
    }

    fn load(&self, kind: &str, bytes: &[u8], time: f64) -> Result<Shot, String> {
        let load =
            (self.0.get(kind)).ok_or_else(|| format!("no loader for assets of kind {kind:?}"))?;
        load(bytes, time)
    }
}

/// A hash to know an asset by (FNV-1a).
pub fn asset_hash(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in bytes {
        h = (h ^ *b as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

// The wire: a tag, a length, and that many bytes.

#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn u32(mut self, v: u32) -> Self {
        self.0.extend(v.to_le_bytes());
        self
    }
    fn u64(mut self, v: u64) -> Self {
        self.0.extend(v.to_le_bytes());
        self
    }
    fn f64(self, v: f64) -> Self {
        self.u64(v.to_bits())
    }
    fn bytes(mut self, v: &[u8]) -> Self {
        self = self.u64(v.len() as u64);
        self.0.extend_from_slice(v);
        self
    }
    fn str(self, v: &str) -> Self {
        self.bytes(v.as_bytes())
    }
}

struct In<'a>(&'a [u8]);

impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], FarmError> {
        if self.0.len() < n {
            return fail("a message was cut short");
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u32(&mut self) -> Result<u32, FarmError> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().expect("four bytes"),
        ))
    }
    fn u64(&mut self) -> Result<u64, FarmError> {
        Ok(u64::from_le_bytes(
            self.take(8)?.try_into().expect("eight bytes"),
        ))
    }
    fn f64(&mut self) -> Result<f64, FarmError> {
        Ok(f64::from_bits(self.u64()?))
    }
    fn bytes(&mut self) -> Result<&'a [u8], FarmError> {
        let n = self.u64()?;
        if n > self.0.len() as u64 {
            return fail("a message was cut short");
        }
        self.take(n as usize)
    }
    fn str(&mut self) -> Result<String, FarmError> {
        String::from_utf8(self.bytes()?.to_vec())
            .map_err(|_| FarmError("a name is not text".into()))
    }
}

const HELLO: u8 = 1;
const WELCOME: u8 = 2;
const REFUSE: u8 = 3;
const TASK: u8 = 4;
const NEED: u8 = 5;
const ASSET: u8 = 6;
const DONE: u8 = 7;
const FAILED: u8 = 8;

fn send(to: &mut TcpStream, tag: u8, body: Out) -> Result<(), FarmError> {
    let mut head = vec![tag];
    head.extend((body.0.len() as u64).to_le_bytes());
    to.write_all(&head).map_err(io)?;
    to.write_all(&body.0).map_err(io)?;
    to.flush().map_err(io)
}

fn receive(from: &mut TcpStream) -> Result<(u8, Vec<u8>), FarmError> {
    let mut head = [0u8; 9];
    from.read_exact(&mut head).map_err(io)?;
    let n = u64::from_le_bytes(head[1..].try_into().expect("eight bytes"));
    if n > MAX_MESSAGE {
        return fail("a message is longer than any should be");
    }
    // Read as it comes, so that a length that lies allocates nothing.
    let mut body = Vec::new();
    from.take(n).read_to_end(&mut body).map_err(io)?;
    if body.len() as u64 != n {
        return fail("the connection closed in the middle of a message");
    }
    Ok((head[0], body))
}

/// One share of one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Share {
    frame: usize,
    time: f64,
    offset: u32,
    samples: u32,
}

/// Traces a share of a shot: the film as checkpoint bytes.
fn trace(shot: &mut Shot, width: u32, height: u32, share: Share) -> Result<Vec<u8>, String> {
    let mut renderer = RaytraceRenderer::new(width, height);
    renderer.set_settings(RaytraceSettings {
        samples_per_pixel: share.samples,
        sample_offset: share.offset,
        adaptive_threshold: 0.0,
        denoise: false,
        ..shot.settings.clone()
    });
    renderer
        .render(&mut shot.scene, &*shot.camera)
        .map_err(|e| e.to_string())?;
    Ok(renderer.film_checkpoint().to_bytes())
}

/// A shot kept between shares of the same frame.
#[derive(Default)]
struct Loaded {
    key: Option<(u64, u64)>,
    shot: Option<Shot>,
}

impl Loaded {
    fn get(
        &mut self,
        loaders: &Loaders,
        kind: &str,
        hash: u64,
        bytes: &[u8],
        time: f64,
    ) -> Result<&mut Shot, String> {
        let key = (hash, time.to_bits());
        if self.key != Some(key) {
            self.shot = None;
            self.shot = Some(loaders.load(kind, bytes, time)?);
            self.key = Some(key);
        }
        Ok(self.shot.as_mut().expect("just loaded"))
    }
}

/// A machine that renders for farms: the command-line render client.
///
/// ```no_run
/// use threers::raytrace::farm::{Loaders, RenderClient};
/// # let loaders = Loaders::new();
/// RenderClient::new(loaders).secret("studio").serve("0.0.0.0:7333")?;
/// # Ok::<(), threers::raytrace::farm::FarmError>(())
/// ```
#[derive(Clone)]
pub struct RenderClient {
    loaders: Loaders,
    secret: u64,
    name: String,
}

/// A client serving on a thread of its own.
pub struct RunningClient {
    pub addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl RunningClient {
    /// Stops taking work. A share being traced is finished first.
    pub fn stop(mut self) {
        self.halt();
    }

    fn halt(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the accept.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_secs(1));
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for RunningClient {
    fn drop(&mut self) {
        self.halt();
    }
}

impl RenderClient {
    pub fn new(loaders: Loaders) -> Self {
        RenderClient {
            loaders,
            secret: asset_hash(b""),
            name: "client".into(),
        }
    }

    /// Only farms that give the same secret are served.
    pub fn secret(mut self, secret: &str) -> Self {
        self.secret = asset_hash(secret.as_bytes());
        self
    }

    /// What the client calls itself in a farm's log.
    pub fn name(mut self, name: &str) -> Self {
        self.name = name.into();
        self
    }

    /// Serves farms at `addr`, one at a time, for good.
    pub fn serve(self, addr: impl ToSocketAddrs) -> Result<(), FarmError> {
        let listener = TcpListener::bind(addr).map_err(io)?;
        self.accept(listener, &AtomicBool::new(false));
        Ok(())
    }

    /// Serves on a thread. Port 0 takes any free port: the address is in
    /// what comes back.
    pub fn serve_in_background(self, addr: impl ToSocketAddrs) -> Result<RunningClient, FarmError> {
        let listener = TcpListener::bind(addr).map_err(io)?;
        let addr = listener.local_addr().map_err(io)?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::Builder::new()
            .name("render-client".into())
            .spawn(move || self.accept(listener, &flag))
            .map_err(io)?;
        Ok(RunningClient {
            addr,
            stop,
            thread: Some(thread),
        })
    }

    fn accept(&self, listener: TcpListener, stop: &AtomicBool) {
        let mut assets: VecDeque<(u64, Arc<Vec<u8>>)> = VecDeque::new();
        for stream in listener.incoming() {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            if let Ok(mut stream) = stream {
                // A farm that leaves, or says something odd, ends its own
                // connection and nothing else.
                let _ = self.session(&mut stream, &mut assets, stop);
            }
        }
    }

    fn session(
        &self,
        stream: &mut TcpStream,
        assets: &mut VecDeque<(u64, Arc<Vec<u8>>)>,
        stop: &AtomicBool,
    ) -> Result<(), FarmError> {
        stream.set_nodelay(true).ok();
        stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
        let (tag, body) = receive(stream)?;
        let mut hello = In(&body);
        if tag != HELLO || hello.u32()? != MAGIC {
            return fail("not a farm");
        }
        if hello.u32()? != VERSION {
            send(
                stream,
                REFUSE,
                Out::default().str("another version of the farm protocol"),
            )?;
            return fail("another version");
        }
        if hello.u64()? != self.secret {
            send(
                stream,
                REFUSE,
                Out::default().str("the secret is not this client's"),
            )?;
            return fail("wrong secret");
        }
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()) as u32;
        send(stream, WELCOME, Out::default().str(&self.name).u32(threads))?;
        // A farm may think as long as it likes between shares.
        stream.set_read_timeout(None).ok();
        let mut loaded = Loaded::default();
        loop {
            let (tag, body) = match receive(stream) {
                Ok(m) => m,
                // It hung up: done.
                Err(_) => return Ok(()),
            };
            if stop.load(Ordering::SeqCst) {
                return Ok(());
            }
            if tag != TASK {
                return fail("expected a share to trace");
            }
            let mut t = In(&body);
            let (id, hash, kind) = (t.u64()?, t.u64()?, t.str()?);
            let (time, width, height) = (t.f64()?, t.u32()?, t.u32()?);
            let share = Share {
                frame: 0,
                time,
                offset: t.u32()?,
                samples: t.u32()?,
            };
            let bytes = match assets.iter().find(|(h, _)| *h == hash) {
                Some((_, b)) => b.clone(),
                None => {
                    send(stream, NEED, Out::default().u64(hash))?;
                    let (tag, body) = receive(stream)?;
                    let mut a = In(&body);
                    if tag != ASSET || a.u64()? != hash {
                        return fail("expected the asset asked for");
                    }
                    let bytes = a.bytes()?.to_vec();
                    if asset_hash(&bytes) != hash {
                        return fail("the asset is not the one it was said to be");
                    }
                    if assets.len() == KEPT_ASSETS {
                        assets.pop_front();
                    }
                    let bytes = Arc::new(bytes);
                    assets.push_back((hash, bytes.clone()));
                    bytes
                }
            };
            let started = Instant::now();
            // A loader or a scene that panics loses this share, not the
            // client.
            let film = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let shot = loaded.get(&self.loaders, &kind, hash, &bytes, time)?;
                trace(shot, width, height, share)
            }))
            .unwrap_or_else(|_| {
                loaded = Loaded::default();
                Err("the render panicked".into())
            });
            match film {
                Ok(film) => send(
                    stream,
                    DONE,
                    Out::default()
                        .u64(id)
                        .f64(started.elapsed().as_secs_f64())
                        .bytes(&film),
                )?,
                Err(m) => send(stream, FAILED, Out::default().u64(id).str(&m))?,
            }
        }
    }
}

/// What to render.
#[derive(Clone)]
pub struct Job {
    /// The kind of asset: which loader reads it.
    pub kind: String,
    pub asset: Arc<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    /// Samples per pixel, in all.
    pub samples: u32,
    /// Samples in one share. A still wants several shares a client, so
    /// that fast clients take more and a lost share costs little; an
    /// animation can give a whole frame at once (0: all of a frame's).
    pub share: u32,
}

impl Job {
    pub fn new(kind: &str, asset: Vec<u8>, width: u32, height: u32, samples: u32) -> Job {
        Job {
            kind: kind.into(),
            asset: Arc::new(asset),
            width,
            height,
            samples,
            share: samples.div_ceil(16).max(1),
        }
    }

    pub fn share(mut self, samples: u32) -> Job {
        self.share = samples;
        self
    }

    fn shares(&self, frame: usize, time: f64) -> Vec<Share> {
        let step = if self.share == 0 {
            self.samples
        } else {
            self.share
        }
        .max(1);
        (0..self.samples)
            .step_by(step as usize)
            .map(|offset| Share {
                frame,
                time,
                offset,
                samples: step.min(self.samples - offset),
            })
            .collect()
    }
}

/// A frame as the farm made it.
pub struct Rendered {
    /// Which of the job's frames.
    pub frame: usize,
    pub time: f64,
    pub width: u32,
    pub height: u32,
    /// Linear RGBA, `width × height × 4`, denoised if the shot says so.
    pub hdr: Vec<f32>,
    /// The merged film, to merge further or save.
    pub film: FilmCheckpoint,
    /// Samples traced by each machine, by name; the head is `local`.
    pub traced: BTreeMap<String, u32>,
}

/// Where a farm's work stands.
struct Board {
    waiting: VecDeque<Share>,
    in_flight: usize,
    /// Set when nothing more should start.
    stopped: bool,
}

struct Shared<'a> {
    job: &'a Job,
    hash: u64,
    board: Mutex<Board>,
    moved: Condvar,
}

impl Shared<'_> {
    /// The next share, waiting while others might yet come back.
    fn next(&self) -> Option<Share> {
        let mut b = self.board.lock().expect("the board");
        loop {
            if b.stopped {
                return None;
            }
            if let Some(s) = b.waiting.pop_front() {
                b.in_flight += 1;
                return Some(s);
            }
            if b.in_flight == 0 {
                return None;
            }
            b = self.moved.wait(b).expect("the board");
        }
    }

    fn finished(&self, back: Option<Share>) {
        let mut b = self.board.lock().expect("the board");
        b.in_flight -= 1;
        if let Some(s) = back {
            b.waiting.push_front(s);
        }
        self.moved.notify_all();
    }

    fn stop(&self) {
        self.board.lock().expect("the board").stopped = true;
        self.moved.notify_all();
    }
}

type Log = Arc<dyn Fn(&str) + Send + Sync>;

/// The machines a render is shared between.
///
/// ```no_run
/// use threers::raytrace::farm::{Farm, Job, Loaders};
/// # let (loaders, glb) = (Loaders::new(), Vec::new());
/// let farm = Farm::new(loaders).secret("studio").client("10.0.0.12:7333").client("10.0.0.13:7333");
/// let still = farm.render(&Job::new("glb", glb, 1920, 1080, 512), 0.0)?;
/// assert_eq!(still.hdr.len(), 1920 * 1080 * 4);
/// # Ok::<(), threers::raytrace::farm::FarmError>(())
/// ```
#[derive(Clone)]
pub struct Farm {
    loaders: Loaders,
    clients: Vec<String>,
    secret: u64,
    local: bool,
    patience: Duration,
    log: Option<Log>,
    cancel: Arc<AtomicBool>,
}

impl Farm {
    /// A farm of this machine alone, until clients are added.
    pub fn new(loaders: Loaders) -> Farm {
        Farm {
            loaders,
            clients: Vec::new(),
            secret: asset_hash(b""),
            local: true,
            patience: Duration::from_secs(3600),
            log: None,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    /// A render client, by its address.
    pub fn client(mut self, addr: impl Into<String>) -> Farm {
        self.clients.push(addr.into());
        self
    }

    pub fn secret(mut self, secret: &str) -> Farm {
        self.secret = asset_hash(secret.as_bytes());
        self
    }

    /// Whether this machine traces shares too (it does unless told not
    /// to). It always merges.
    pub fn local(mut self, on: bool) -> Farm {
        self.local = on;
        self
    }

    /// How long a client may take over one share before it is given up
    /// on: an hour unless set.
    pub fn patience(mut self, patience: Duration) -> Farm {
        self.patience = patience;
        self
    }

    /// Hears what happens: clients joining, shares done, clients lost.
    pub fn log(mut self, log: impl Fn(&str) + Send + Sync + 'static) -> Farm {
        self.log = Some(Arc::new(log));
        self
    }

    /// A flag that stops a render under way when set: shares being traced
    /// finish, none start, and the render returns an error.
    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        self.cancel.clone()
    }

    fn say(&self, line: impl AsRef<str>) {
        if let Some(log) = &self.log {
            log(line.as_ref());
        }
    }

    /// One frame, at `time` seconds.
    pub fn render(&self, job: &Job, time: f64) -> Result<Rendered, FarmError> {
        let mut out = None;
        self.render_frames(job, &[time], |frame| out = Some(frame))?;
        out.ok_or_else(|| FarmError("the frame was not rendered".into()))
    }

    /// Several frames, each at its time. `done` is given each as soon as
    /// its last share is in — not always in order.
    pub fn render_frames(
        &self,
        job: &Job,
        times: &[f64],
        mut done: impl FnMut(Rendered),
    ) -> Result<(), FarmError> {
        if job.width == 0 || job.height == 0 || job.samples == 0 {
            return fail("a job needs a size and samples");
        }
        if !self.local && self.clients.is_empty() {
            return fail("the farm has no clients and does not render itself");
        }
        self.cancel.store(false, Ordering::SeqCst);
        let waiting: VecDeque<Share> = (times.iter().enumerate())
            .flat_map(|(frame, time)| job.shares(frame, *time))
            .collect();
        let mut left: Vec<usize> = times.iter().map(|_| job.shares(0, 0.0).len()).collect();
        let shared = Shared {
            job,
            hash: asset_hash(&job.asset),
            board: Mutex::new(Board {
                waiting,
                in_flight: 0,
                stopped: false,
            }),
            moved: Condvar::new(),
        };
        let mut films: Vec<Vec<(u32, Vec<u8>)>> = times.iter().map(|_| Vec::new()).collect();
        let mut traced: Vec<BTreeMap<String, u32>> =
            times.iter().map(|_| BTreeMap::new()).collect();
        let mut failure = None;
        std::thread::scope(|scope| {
            let (results, inbox) = mpsc::channel::<(Share, String, Vec<u8>)>();
            for addr in &self.clients {
                let (results, shared) = (results.clone(), &shared);
                scope.spawn(move || {
                    if let Err(e) = self.drive(addr, shared, &results) {
                        self.say(format!("{addr}: {e}"));
                    }
                });
            }
            if self.local {
                let (results, shared) = (results.clone(), &shared);
                scope.spawn(move || self.work(shared, &results));
            }
            drop(results);
            // Ends when every thread has: all done, or nobody left.
            for (share, who, film) in inbox {
                films[share.frame].push((share.offset, film));
                *traced[share.frame].entry(who).or_default() += share.samples;
                left[share.frame] -= 1;
                if left[share.frame] != 0 {
                    continue;
                }
                let merged = self.merge(
                    job,
                    share.frame,
                    share.time,
                    std::mem::take(&mut films[share.frame]),
                    std::mem::take(&mut traced[share.frame]),
                );
                match merged {
                    Ok(frame) => done(frame),
                    Err(e) => {
                        failure = Some(e);
                        shared.stop();
                    }
                }
            }
        });
        if let Some(e) = failure {
            return Err(e);
        }
        if self.cancel.load(Ordering::SeqCst) {
            return fail("the render was cancelled");
        }
        if left.iter().any(|n| *n != 0) {
            return fail("every machine of the farm failed before the render was done");
        }
        Ok(())
    }

    /// The head's own shares.
    fn work(&self, shared: &Shared, results: &mpsc::Sender<(Share, String, Vec<u8>)>) {
        let mut loaded = Loaded::default();
        while let Some(share) = self.next(shared) {
            let job = shared.job;
            let film = loaded
                .get(
                    &self.loaders,
                    &job.kind,
                    shared.hash,
                    &job.asset,
                    share.time,
                )
                .and_then(|shot| trace(shot, job.width, job.height, share));
            match film {
                Ok(film) => {
                    shared.finished(None);
                    let _ = results.send((share, "local".into(), film));
                }
                Err(m) => {
                    // What fails here would fail on every machine.
                    self.say(format!("local: {m}"));
                    shared.finished(Some(share));
                    shared.stop();
                    return;
                }
            }
        }
    }

    fn next(&self, shared: &Shared) -> Option<Share> {
        if self.cancel.load(Ordering::SeqCst) {
            shared.stop();
        }
        shared.next()
    }

    /// One client's shares, for as long as it answers.
    fn drive(
        &self,
        addr: &str,
        shared: &Shared,
        results: &mpsc::Sender<(Share, String, Vec<u8>)>,
    ) -> Result<(), FarmError> {
        let to = (addr.to_socket_addrs().map_err(io)?.next())
            .ok_or_else(|| FarmError("no such address".into()))?;
        let mut stream = TcpStream::connect_timeout(&to, Duration::from_secs(5)).map_err(io)?;
        stream.set_nodelay(true).ok();
        stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
        send(
            &mut stream,
            HELLO,
            Out::default().u32(MAGIC).u32(VERSION).u64(self.secret),
        )?;
        let (tag, body) = receive(&mut stream)?;
        let mut reply = In(&body);
        let name = match tag {
            WELCOME => reply.str()?,
            REFUSE => return fail(format!("refused: {}", reply.str()?)),
            _ => return fail("it is not a render client"),
        };
        let who = format!("{name}@{addr}");
        self.say(format!("{who}: joined with {} threads", reply.u32()?));
        stream.set_read_timeout(Some(self.patience)).ok();
        let job = shared.job;
        let mut id = 0u64;
        while let Some(share) = self.next(shared) {
            id += 1;
            let traced = (|| {
                let task = Out::default()
                    .u64(id)
                    .u64(shared.hash)
                    .str(&job.kind)
                    .f64(share.time)
                    .u32(job.width)
                    .u32(job.height)
                    .u32(share.offset)
                    .u32(share.samples);
                send(&mut stream, TASK, task)?;
                let (mut tag, mut body) = receive(&mut stream)?;
                if tag == NEED {
                    self.say(format!(
                        "{who}: sending the asset, {} bytes",
                        job.asset.len()
                    ));
                    send(
                        &mut stream,
                        ASSET,
                        Out::default().u64(shared.hash).bytes(&job.asset),
                    )?;
                    (tag, body) = receive(&mut stream)?;
                }
                let mut r = In(&body);
                match tag {
                    DONE if r.u64()? == id => {
                        let seconds = r.f64()?;
                        let film = r.bytes()?.to_vec();
                        // What cannot be read is not merged.
                        let cp = FilmCheckpoint::from_bytes(&film).map_err(FarmError)?;
                        if (cp.width(), cp.height()) != (job.width, job.height) {
                            return fail("it sent a film of another size");
                        }
                        Ok((seconds, film))
                    }
                    FAILED => fail(format!("it could not render: {}", r.str()?)),
                    _ => fail("it answered something else"),
                }
            })();
            match traced {
                Ok((seconds, film)) => {
                    shared.finished(None);
                    self.say(format!(
                        "{who}: frame {} samples {}..{} in {seconds:.2} s",
                        share.frame,
                        share.offset,
                        share.offset + share.samples
                    ));
                    let _ = results.send((share, who.clone(), film));
                }
                Err(e) => {
                    // Its share goes to somebody else.
                    shared.finished(Some(share));
                    return fail(format!("lost ({e}); its share goes back"));
                }
            }
        }
        Ok(())
    }

    /// A frame's shares as one film, resolved.
    fn merge(
        &self,
        job: &Job,
        frame: usize,
        time: f64,
        mut films: Vec<(u32, Vec<u8>)>,
        traced: BTreeMap<String, u32>,
    ) -> Result<Rendered, FarmError> {
        let mut shot = (self.loaders)
            .load(&job.kind, &job.asset, time)
            .map_err(FarmError)?;
        let mut head = RaytraceRenderer::new(job.width, job.height);
        head.set_settings(RaytraceSettings {
            samples_per_pixel: 0,
            adaptive_threshold: 0.0,
            ..shot.settings.clone()
        });
        head.prepare(&mut shot.scene, &*shot.camera);
        // In the order of the samples, whoever came back first: sums of
        // floats depend on it.
        films.sort_by_key(|(offset, _)| *offset);
        for (_, film) in &films {
            let cp = FilmCheckpoint::from_bytes(film).map_err(FarmError)?;
            head.merge_film_checkpoint(&cp).map_err(FarmError)?;
        }
        let hdr = head.resolve_hdr_denoised(shot.settings.denoise);
        Ok(Rendered {
            frame,
            time,
            width: job.width,
            height: job.height,
            hdr,
            film: head.film_checkpoint(),
            traced,
        })
    }
}

/// Where a queued job stands.
#[derive(Debug, Clone, PartialEq)]
pub enum JobState {
    Queued,
    Rendering,
    Done,
    Failed(String),
    Cancelled,
}

/// A job in a [`FarmServer`]'s queue, as [`FarmServer::jobs`] reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct JobStatus {
    pub id: u64,
    pub name: String,
    pub state: JobState,
    pub frames: usize,
    pub frames_done: usize,
    /// The files written so far.
    pub files: Vec<String>,
}

struct Queued {
    status: JobStatus,
    job: Job,
    times: Vec<f64>,
    cancelled: bool,
}

#[derive(Default)]
struct Queue {
    jobs: Vec<Queued>,
    log: VecDeque<String>,
    next_id: u64,
    closing: bool,
}

/// A render queue over a farm: jobs submitted, rendered in turn, each
/// frame written as `<name>_<frame>.exr` in the output directory — and a
/// page to watch and control it from.
///
/// ```no_run
/// use threers::raytrace::farm::{Farm, FarmServer, Job, Loaders};
/// # let (loaders, glb) = (Loaders::new(), Vec::new());
/// let server = FarmServer::start(Farm::new(loaders).client("10.0.0.12:7333"), "renders")?;
/// let id = server.submit("turntable", Job::new("glb", glb, 1280, 720, 256).share(0), (0..48).map(|f| f as f64 / 24.0).collect());
/// let page = server.serve_http("0.0.0.0:8080")?; // open it in a browser
/// # Ok::<(), threers::raytrace::farm::FarmError>(())
/// ```
pub struct FarmServer {
    queue: Arc<(Mutex<Queue>, Condvar)>,
    cancel: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
    http: Option<SocketAddr>,
}

const LOG_LINES: usize = 500;

impl FarmServer {
    /// Starts the queue. Files go to `out`, which is made if it is not
    /// there.
    pub fn start(farm: Farm, out: impl Into<std::path::PathBuf>) -> Result<FarmServer, FarmError> {
        let out = out.into();
        std::fs::create_dir_all(&out).map_err(io)?;
        let queue: Arc<(Mutex<Queue>, Condvar)> = Arc::default();
        let lines = queue.clone();
        let farm = farm.log(move |line| {
            let mut q = lines.0.lock().expect("the queue");
            if q.log.len() == LOG_LINES {
                q.log.pop_front();
            }
            q.log.push_back(line.to_string());
        });
        let cancel = farm.cancel_flag();
        let q = queue.clone();
        let runner = std::thread::Builder::new()
            .name("render-queue".into())
            .spawn(move || run_queue(&farm, &q, &out))
            .map_err(io)?;
        Ok(FarmServer {
            queue,
            cancel,
            threads: vec![runner],
            http: None,
        })
    }

    /// Adds a job: the frames at `times`. Its id.
    pub fn submit(&self, name: &str, job: Job, times: Vec<f64>) -> u64 {
        let mut q = self.queue.0.lock().expect("the queue");
        q.next_id += 1;
        let id = q.next_id;
        q.jobs.push(Queued {
            status: JobStatus {
                id,
                name: name.to_string(),
                state: JobState::Queued,
                frames: times.len(),
                frames_done: 0,
                files: Vec::new(),
            },
            job,
            times,
            cancelled: false,
        });
        self.queue.1.notify_all();
        id
    }

    /// Cancels a job: taken from the queue, or stopped if it is
    /// rendering (the frames already written stay). Whether there was one
    /// to cancel.
    pub fn cancel(&self, id: u64) -> bool {
        cancel(&self.queue, &self.cancel, id)
    }

    pub fn jobs(&self) -> Vec<JobStatus> {
        let q = self.queue.0.lock().expect("the queue");
        q.jobs.iter().map(|j| j.status.clone()).collect()
    }

    pub fn job(&self, id: u64) -> Option<JobStatus> {
        self.jobs().into_iter().find(|j| j.id == id)
    }

    /// What the farm and its clients have said lately.
    pub fn log(&self) -> Vec<String> {
        self.queue
            .0
            .lock()
            .expect("the queue")
            .log
            .iter()
            .cloned()
            .collect()
    }

    /// Waits until nothing is queued or rendering.
    pub fn wait(&self) {
        let mut q = self.queue.0.lock().expect("the queue");
        while (q.jobs.iter())
            .any(|j| matches!(j.status.state, JobState::Queued | JobState::Rendering))
        {
            q = self.queue.1.wait(q).expect("the queue");
        }
    }

    /// Serves the queue's page: `/` to look at, `/status.json`,
    /// `POST /cancel/<id>`, and `POST /submit?name=…&kind=…&width=…&height=…&samples=…&frames=0-47&fps=24`
    /// with the asset as its body. The address it is served at.
    pub fn serve_http(&mut self, addr: impl ToSocketAddrs) -> Result<SocketAddr, FarmError> {
        let listener = TcpListener::bind(addr).map_err(io)?;
        let at = listener.local_addr().map_err(io)?;
        let (queue, flag) = (self.queue.clone(), self.cancel.clone());
        let thread = std::thread::Builder::new()
            .name("render-queue-http".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if queue.0.lock().expect("the queue").closing {
                        break;
                    }
                    if let Ok(stream) = stream {
                        let _ = http(stream, &queue, &flag);
                    }
                }
            })
            .map_err(io)?;
        self.threads.push(thread);
        self.http = Some(at);
        Ok(at)
    }
}

impl Drop for FarmServer {
    fn drop(&mut self) {
        {
            let mut q = self.queue.0.lock().expect("the queue");
            q.closing = true;
            for j in &mut q.jobs {
                j.cancelled = true;
            }
        }
        self.cancel.store(true, Ordering::SeqCst);
        self.queue.1.notify_all();
        if let Some(at) = self.http {
            let _ = TcpStream::connect_timeout(&at, Duration::from_secs(1));
        }
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

fn cancel(queue: &(Mutex<Queue>, Condvar), flag: &AtomicBool, id: u64) -> bool {
    let mut q = queue.0.lock().expect("the queue");
    let Some(j) = q.jobs.iter_mut().find(|j| j.status.id == id) else {
        return false;
    };
    match j.status.state {
        JobState::Queued => j.status.state = JobState::Cancelled,
        JobState::Rendering => {
            j.cancelled = true;
            flag.store(true, Ordering::SeqCst);
        }
        _ => return false,
    }
    queue.1.notify_all();
    true
}

fn run_queue(farm: &Farm, queue: &(Mutex<Queue>, Condvar), out: &std::path::Path) {
    loop {
        let (at, id, name, job, times) = {
            let mut q = queue.0.lock().expect("the queue");
            loop {
                if q.closing {
                    return;
                }
                if let Some(at) = (q.jobs.iter()).position(|j| j.status.state == JobState::Queued) {
                    q.jobs[at].status.state = JobState::Rendering;
                    let j = &q.jobs[at];
                    break (
                        at,
                        j.status.id,
                        j.status.name.clone(),
                        j.job.clone(),
                        j.times.clone(),
                    );
                }
                q = queue.1.wait(q).expect("the queue");
            }
        };
        queue.1.notify_all();
        let _ = id;
        let mut write_error = None;
        let result = farm.render_frames(&job, &times, |frame| {
            let file = out.join(format!("{name}_{:04}.exr", frame.frame));
            let bytes = super::encode_exr_rgba(frame.width, frame.height, &frame.hdr);
            let written = bytes.and_then(|b| std::fs::write(&file, b).map_err(|e| e.to_string()));
            match written {
                Ok(()) => {
                    let mut q = queue.0.lock().expect("the queue");
                    let s = &mut q.jobs[at].status;
                    s.frames_done += 1;
                    s.files.push(file.to_string_lossy().into_owned());
                }
                Err(e) => {
                    write_error = Some(format!("{}: {e}", file.display()));
                    farm.cancel_flag().store(true, Ordering::SeqCst);
                }
            }
        });
        let mut q = queue.0.lock().expect("the queue");
        let j = &mut q.jobs[at];
        j.status.state = match (result, write_error) {
            (_, Some(e)) => JobState::Failed(e),
            (Ok(()), None) => JobState::Done,
            (Err(_), None) if j.cancelled => JobState::Cancelled,
            (Err(e), None) => JobState::Failed(e.0),
        };
        drop(q);
        queue.1.notify_all();
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn state_name(s: &JobState) -> (&'static str, &str) {
    match s {
        JobState::Queued => ("queued", ""),
        JobState::Rendering => ("rendering", ""),
        JobState::Done => ("done", ""),
        JobState::Failed(m) => ("failed", m),
        JobState::Cancelled => ("cancelled", ""),
    }
}

fn status_json(q: &Queue) -> String {
    let jobs: Vec<String> = (q.jobs.iter())
        .map(|j| {
            let s = &j.status;
            let (state, message) = state_name(&s.state);
            format!(
                "{{\"id\":{},\"name\":{},\"state\":\"{state}\",\"message\":{},\"frames\":{},\"framesDone\":{}}}",
                s.id,
                json_string(&s.name),
                json_string(message),
                s.frames,
                s.frames_done
            )
        })
        .collect();
    let log: Vec<String> = q.log.iter().map(|l| json_string(l)).collect();
    format!(
        "{{\"jobs\":[{}],\"log\":[{}]}}",
        jobs.join(","),
        log.join(",")
    )
}

fn status_page(q: &Queue) -> String {
    let mut rows = String::new();
    for j in &q.jobs {
        let s = &j.status;
        let (state, message) = state_name(&s.state);
        let stop = match s.state {
            JobState::Queued | JobState::Rendering => format!(
                "<form method=post action=\"/cancel/{}\"><button>Cancel</button></form>",
                s.id
            ),
            _ => String::new(),
        };
        rows.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>{state} {}</td><td>{} / {}</td><td>{stop}</td></tr>",
            s.id,
            escape(&s.name),
            escape(message),
            s.frames_done,
            s.frames
        ));
    }
    let log: String = q.log.iter().map(|l| escape(l) + "\n").collect();
    format!(
        "<!doctype html><meta charset=utf-8><meta http-equiv=refresh content=2><title>Render queue</title>\
         <style>body{{font:14px system-ui;margin:2em}}td,th{{padding:.3em .8em;text-align:left;border-bottom:1px solid #ccc}}pre{{background:#f4f4f4;padding:1em;overflow:auto}}</style>\
         <h1>Render queue</h1><table><tr><th>Job</th><th>Name</th><th>State</th><th>Frames</th><th></th></tr>{rows}</table>\
         <h2>Log</h2><pre>{log}</pre>"
    )
}

/// `a=1&b=two` as pairs, `%xx` and `+` undone.
fn query(s: &str) -> HashMap<String, String> {
    let decode = |s: &str| {
        let b = s.as_bytes();
        let (mut out, mut i) = (Vec::new(), 0);
        while i < b.len() {
            match b[i] {
                b'+' => out.push(b' '),
                b'%' => {
                    let byte = (b.get(i + 1..i + 3))
                        .and_then(|h| std::str::from_utf8(h).ok())
                        .and_then(|h| u8::from_str_radix(h, 16).ok());
                    match byte {
                        Some(v) => {
                            out.push(v);
                            i += 2;
                        }
                        None => out.push(b'%'),
                    }
                }
                c => out.push(c),
            }
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    };
    s.split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (decode(k), decode(v)))
        .collect()
}

/// One request, answered.
fn http(
    stream: TcpStream,
    queue: &Arc<(Mutex<Queue>, Condvar)>,
    flag: &AtomicBool,
) -> Result<(), FarmError> {
    stream.set_read_timeout(Some(Duration::from_secs(30))).ok();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    (&mut reader).take(8192).read_line(&mut line).map_err(io)?;
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let (method, target) = (method.to_string(), target.to_string());
    let mut length = 0u64;
    let mut headers = 0;
    loop {
        let mut h = String::new();
        (&mut reader).take(8192).read_line(&mut h).map_err(io)?;
        headers += 1;
        if h.trim().is_empty() || headers > 100 {
            break;
        }
        if let Some((k, v)) = h.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            length = v.trim().parse().unwrap_or(0);
        }
    }
    let (path, q) = target.split_once('?').unwrap_or((&target, ""));
    let answer = |status: &str, kind: &str, body: String| {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    };
    let text = |status: &str, body: &str| answer(status, "text/plain", body.to_string());
    // A body nobody is going to read is read all the same: closing on it
    // would reset the connection before the answer got there.
    let upload = method == "POST" && path == "/submit" && query(q).contains_key("kind");
    if !upload || length > MAX_MESSAGE {
        std::io::copy(
            &mut (&mut reader).take(length.min(MAX_MESSAGE)),
            &mut std::io::sink(),
        )
        .map_err(io)?;
        if upload {
            length = 0;
        }
    }
    let reply = match (method.as_str(), path) {
        ("GET", "/") => answer(
            "200 OK",
            "text/html",
            status_page(&queue.0.lock().expect("the queue")),
        ),
        ("GET", "/status.json") => answer(
            "200 OK",
            "application/json",
            status_json(&queue.0.lock().expect("the queue")),
        ),
        ("POST", p) if p.starts_with("/cancel/") => {
            match p["/cancel/".len()..].parse().ok().filter(|id| cancel(queue, flag, *id)) {
                Some(_) => "HTTP/1.1 303 See Other\r\nLocation: /\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                None => text("404 Not Found", "no such job to cancel\n"),
            }
        }
        ("POST", "/submit") => {
            let args = query(q);
            let number = |k: &str, default: f64| -> f64 {
                args.get(k).and_then(|v| v.parse().ok()).unwrap_or(default)
            };
            if length == 0 || length > MAX_MESSAGE {
                text("400 Bad Request", "the asset is the request's body\n")
            } else if !args.contains_key("kind") {
                text("400 Bad Request", "say what kind of asset it is: ?kind=\n")
            } else {
                let mut asset = Vec::new();
                (&mut reader)
                    .take(length)
                    .read_to_end(&mut asset)
                    .map_err(io)?;
                if asset.len() as u64 != length {
                    return fail("the upload was cut short");
                }
                let (first, last) = match args
                    .get("frames")
                    .map(|f| f.split_once('-').unwrap_or((f, f)))
                {
                    Some((a, b)) => (a.parse().unwrap_or(0u32), b.parse().unwrap_or(0u32)),
                    None => (0, 0),
                };
                let fps = number("fps", 24.0).max(1e-6);
                let samples = number("samples", 64.0).clamp(1.0, 1e6) as u32;
                let frames = last.saturating_sub(first).min(100_000);
                let times: Vec<f64> = (0..=frames).map(|f| (first + f) as f64 / fps).collect();
                let mut job = Job::new(
                    &args["kind"],
                    asset,
                    number("width", 1280.0).clamp(1.0, 65536.0) as u32,
                    number("height", 720.0).clamp(1.0, 65536.0) as u32,
                    samples,
                );
                if times.len() > 1 {
                    job = job.share(0);
                }
                let name: String = (args.get("name").map_or("job", |s| s.as_str()).chars())
                    .map(|c| {
                        if c.is_alphanumeric() || "-_.".contains(c) {
                            c
                        } else {
                            '_'
                        }
                    })
                    .collect();
                let mut guard = queue.0.lock().expect("the queue");
                guard.next_id += 1;
                let id = guard.next_id;
                guard.jobs.push(Queued {
                    status: JobStatus {
                        id,
                        name,
                        state: JobState::Queued,
                        frames: times.len(),
                        frames_done: 0,
                        files: Vec::new(),
                    },
                    job,
                    times,
                    cancelled: false,
                });
                drop(guard);
                queue.1.notify_all();
                answer("200 OK", "application/json", format!("{{\"id\":{id}}}"))
            }
        }
        _ => text("404 Not Found", "there is nothing here\n"),
    };
    let mut stream = reader.into_inner();
    stream.write_all(reply.as_bytes()).map_err(io)?;
    stream.flush().map_err(io)
}
