//! Where a frame's time goes, on the CPU and the GPU, as a timeline.
//!
//! Off until [`set_enabled`]. Then code marks what it does with [`scope`] (or
//! [`profile_scope!`](crate::profile_scope)), on any thread, the GPU's times
//! come in through [`gpu`], and [`frame`] closes each frame. The last few
//! hundred frames are kept, to read with [`frames`] and [`summary`], or to
//! save with [`chrome_trace`] and open in Perfetto (ui.perfetto.dev) or
//! `chrome://tracing`.
//!
//! ```
//! use threers::profiler;
//!
//! profiler::set_enabled(true);
//! for _ in 0..3 {
//!     profiler::frame();
//!     let _update = profiler::scope("update");
//!     {
//!         threers::profile_scope!("physics");
//!     }
//! }
//! profiler::frame();
//! let stats = profiler::summary();
//! assert_eq!(stats.iter().find(|s| s.name == "physics").unwrap().calls, 3);
//! let trace = profiler::chrome_trace(); // save as a .json file
//! # assert!(trace.contains("physics"));
//! # profiler::set_enabled(false);
//! ```
//!
//! What is instrumented already: [`Renderer::render`](crate::Renderer::render)
//! and its kind, the main pass and shadow pass on the GPU when
//! [`set_gpu_timing`](crate::Renderer::set_gpu_timing) is on, a render graph's
//! passes (`renderer::graph::record_times`), and, in `threers-ecs`, every
//! system and the frame itself.
//!
//! # What the GPU track means
//!
//! GPU times arrive a few frames late and without a common clock with the
//! CPU, so a frame's GPU spans are laid end to end from the frame's start.
//! Their lengths are measured; where they sit is not.
//!
//! Disabled, a scope costs one atomic load. Enabled, it takes a lock to record
//! its end: fine for passes and systems, not for the inside of a loop.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use web_time::Instant;

/// Frames kept.
pub const HISTORY: usize = 300;

/// One timed thing.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    /// What it was.
    pub name: Cow<'static, str>,
    /// Which thread, numbered in the order threads first record; 0 for the GPU.
    pub thread: u32,
    /// How many scopes it was inside.
    pub depth: u32,
    /// Microseconds from when profiling started.
    pub start_us: f64,
    /// How long, in microseconds.
    pub duration_us: f64,
}

/// One frame's spans.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frame {
    /// Counting from 0 at the first [`frame`] call.
    pub index: u64,
    /// Microseconds from when profiling started.
    pub start_us: f64,
    /// How long, in microseconds.
    pub duration_us: f64,
    /// CPU scopes, in the order they ended.
    pub cpu: Vec<Span>,
    /// GPU spans, laid end to end from the frame's start.
    pub gpu: Vec<Span>,
}

/// One name's cost over the kept frames.
#[derive(Debug, Clone, PartialEq)]
pub struct Stat {
    /// The scope's name.
    pub name: String,
    /// Whether it was measured on the GPU.
    pub gpu: bool,
    /// Times it ran.
    pub calls: u64,
    /// Milliseconds a frame, over frames it ran in.
    pub mean_ms: f64,
    /// The most in one frame.
    pub max_ms: f64,
}

static ENABLED: AtomicBool = AtomicBool::new(false);
static THREADS: AtomicU32 = AtomicU32::new(1);
static STATE: Mutex<State> = Mutex::new(State {
    current: None,
    history: VecDeque::new(),
    frames: 0,
});

struct State {
    current: Option<Frame>,
    history: VecDeque<Frame>,
    frames: u64,
}

thread_local! {
    static THREAD: Cell<u32> = const { Cell::new(0) };
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

fn now_us() -> f64 {
    epoch().elapsed().as_secs_f64() * 1e6
}

fn state() -> std::sync::MutexGuard<'static, State> {
    // A panic while recording leaves nothing half-written that matters.
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Starts or stops recording. Stopping keeps what was recorded.
pub fn set_enabled(on: bool) {
    epoch();
    ENABLED.store(on, Ordering::Relaxed);
}

/// Whether scopes are being recorded.
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Forgets every frame.
pub fn clear() {
    let mut s = state();
    s.current = None;
    s.history.clear();
}

/// Ends the frame under way, if any, and starts the next. Call once a frame,
/// at the same point each time.
pub fn frame() {
    if !enabled() {
        return;
    }
    let now = now_us();
    let mut s = state();
    if let Some(mut done) = s.current.take() {
        done.duration_us = now - done.start_us;
        if s.history.len() == HISTORY {
            s.history.pop_front();
        }
        s.history.push_back(done);
    }
    let index = s.frames;
    s.frames += 1;
    s.current = Some(Frame {
        index,
        start_us: now,
        ..Frame::default()
    });
}

/// A scope being timed: it ends when this is dropped.
#[must_use = "a scope is timed until this is dropped"]
pub struct Scope {
    name: Option<Cow<'static, str>>,
    start_us: f64,
    depth: u32,
}

impl Drop for Scope {
    fn drop(&mut self) {
        let Some(name) = self.name.take() else { return };
        let end = now_us();
        DEPTH.with(|d| d.set(self.depth));
        let thread = THREAD.with(|t| {
            if t.get() == 0 {
                t.set(THREADS.fetch_add(1, Ordering::Relaxed));
            }
            t.get()
        });
        if let Some(frame) = state().current.as_mut() {
            frame.cpu.push(Span {
                name,
                thread,
                depth: self.depth,
                start_us: self.start_us,
                duration_us: end - self.start_us,
            });
        }
    }
}

/// Times from now until the returned value is dropped.
pub fn scope(name: &'static str) -> Scope {
    named(Cow::Borrowed(name))
}

/// [`scope`] for a name made at run time.
pub fn scope_owned(name: String) -> Scope {
    named(Cow::Owned(name))
}

fn named(name: Cow<'static, str>) -> Scope {
    if !enabled() {
        return Scope {
            name: None,
            start_us: 0.0,
            depth: 0,
        };
    }
    let depth = DEPTH.with(|d| {
        let depth = d.get();
        d.set(depth + 1);
        depth
    });
    Scope {
        name: Some(name),
        start_us: now_us(),
        depth,
    }
}

/// Times the rest of the enclosing block: `profile_scope!("shadows");`.
#[macro_export]
macro_rules! profile_scope {
    ($name:expr) => {
        let _threers_profile_scope = $crate::profiler::scope($name);
    };
}

/// Adds a time measured on the GPU to the frame under way.
pub fn gpu(name: impl Into<Cow<'static, str>>, ms: f64) {
    if !enabled() || !ms.is_finite() || ms < 0.0 {
        return;
    }
    let mut s = state();
    if let Some(frame) = s.current.as_mut() {
        let start_us = frame
            .gpu
            .last()
            .map_or(frame.start_us, |s| s.start_us + s.duration_us);
        frame.gpu.push(Span {
            name: name.into(),
            thread: 0,
            depth: 0,
            start_us,
            duration_us: ms * 1000.0,
        });
    }
}

/// The finished frames, oldest first.
pub fn frames() -> Vec<Frame> {
    state().history.iter().cloned().collect()
}

/// Each name's cost over the finished frames, the most expensive first.
pub fn summary() -> Vec<Stat> {
    summarise(&frames())
}

/// [`summary`] of any frames.
pub fn summarise(frames: &[Frame]) -> Vec<Stat> {
    use std::collections::HashMap;
    // Per name: calls, total, frames it ran in, and its most in one frame.
    let mut by: HashMap<(String, bool), (u64, f64, u64, f64)> = HashMap::new();
    for frame in frames {
        let mut this: HashMap<(String, bool), (u64, f64)> = HashMap::new();
        for (span, gpu) in frame
            .cpu
            .iter()
            .map(|s| (s, false))
            .chain(frame.gpu.iter().map(|s| (s, true)))
        {
            let e = this.entry((span.name.to_string(), gpu)).or_default();
            e.0 += 1;
            e.1 += span.duration_us / 1000.0;
        }
        for (key, (calls, ms)) in this {
            let e = by.entry(key).or_default();
            e.0 += calls;
            e.1 += ms;
            e.2 += 1;
            e.3 = e.3.max(ms);
        }
    }
    let mut out: Vec<Stat> = by
        .into_iter()
        .map(|((name, gpu), (calls, total, frames, max_ms))| Stat {
            name,
            gpu,
            calls,
            mean_ms: total / frames.max(1) as f64,
            max_ms,
        })
        .collect();
    out.sort_by(|a, b| b.mean_ms.total_cmp(&a.mean_ms).then(a.name.cmp(&b.name)));
    out
}

/// The finished frames as a Chrome trace (the JSON Trace Event Format), for
/// Perfetto or `chrome://tracing`: a track a thread, one for the GPU, and
/// each frame as a span on a track of its own.
pub fn chrome_trace() -> String {
    chrome_trace_of(&frames())
}

/// [`chrome_trace`] of any frames.
pub fn chrome_trace_of(frames: &[Frame]) -> String {
    use crate::loaders::json::Value;
    let event = |name: &str, tid: u32, start: f64, duration: f64| {
        Value::object([
            ("name", Value::string(name.to_owned())),
            ("ph", Value::string("X".to_owned())),
            ("pid", Value::number(1)),
            ("tid", Value::number(f64::from(tid))),
            ("ts", Value::Number(start)),
            ("dur", Value::Number(duration)),
        ])
    };
    let mut events = vec![thread_name(0, "GPU"), thread_name(FRAMES_TRACK, "frames")];
    let mut threads: Vec<u32> = frames
        .iter()
        .flat_map(|f| f.cpu.iter().map(|s| s.thread))
        .collect();
    threads.sort_unstable();
    threads.dedup();
    events.extend(
        threads
            .into_iter()
            .map(|t| thread_name(t, &format!("thread {t}"))),
    );
    for frame in frames {
        events.push(event(
            &format!("frame {}", frame.index),
            FRAMES_TRACK,
            frame.start_us,
            frame.duration_us,
        ));
        for span in frame.cpu.iter().chain(&frame.gpu) {
            events.push(event(
                &span.name,
                span.thread,
                span.start_us,
                span.duration_us,
            ));
        }
    }
    Value::object([
        ("traceEvents", Value::Array(events)),
        ("displayTimeUnit", Value::string("ms".to_owned())),
    ])
    .to_json()
}

/// The frames' own track, out of the way of thread numbers.
const FRAMES_TRACK: u32 = 1_000_000;

fn thread_name(tid: u32, name: &str) -> crate::loaders::json::Value {
    use crate::loaders::json::Value;
    Value::object([
        ("name", Value::string("thread_name".to_owned())),
        ("ph", Value::string("M".to_owned())),
        ("pid", Value::number(1)),
        ("tid", Value::number(f64::from(tid))),
        (
            "args",
            Value::object([("name", Value::string(name.to_owned()))]),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test, as the profiler is one per process.
    #[test]
    fn scopes_nest_frames_close_and_the_trace_reads_back() {
        set_enabled(true);
        clear();
        frame();
        for _ in 0..2 {
            let _outer = scope("outer");
            for _ in 0..3 {
                crate::profile_scope!("inner");
            }
        }
        std::thread::spawn(|| {
            let _s = scope_owned(format!("worker {}", 7));
        })
        .join()
        .unwrap();
        gpu("main pass", 1.5);
        gpu("post", 0.5);
        frame();
        {
            let _later = scope("next frame");
        }
        frame();
        set_enabled(false);
        {
            let _off = scope("not recorded");
        }
        frame();

        let all = frames();
        assert_eq!(all.len(), 2);
        let first = &all[0];
        let names = |f: &Frame| f.cpu.iter().map(|s| s.name.to_string()).collect::<Vec<_>>();
        assert_eq!(names(first).iter().filter(|n| *n == "inner").count(), 6);
        assert_eq!(names(&all[1]), ["next frame"]);
        for inner in first.cpu.iter().filter(|s| s.name == "inner") {
            assert_eq!(inner.depth, 1);
            // Inside an outer, in time.
            assert!(first.cpu.iter().any(|o| o.name == "outer"
                && o.depth == 0
                && o.start_us <= inner.start_us
                && inner.start_us + inner.duration_us <= o.start_us + o.duration_us));
        }
        let main = first.cpu.iter().find(|s| s.name == "outer").unwrap().thread;
        let worker = first.cpu.iter().find(|s| s.name == "worker 7").unwrap();
        assert_ne!(worker.thread, main);
        assert_eq!(worker.depth, 0);
        assert_eq!(first.gpu[1].start_us, first.gpu[0].start_us + 1500.0);
        assert!(first.cpu.iter().all(|s| s.start_us >= first.start_us
            && s.start_us + s.duration_us <= first.start_us + first.duration_us));

        let stats = summarise(&all);
        let inner = stats.iter().find(|s| s.name == "inner").unwrap();
        assert_eq!((inner.calls, inner.gpu), (6, false));
        let pass = stats.iter().find(|s| s.name == "main pass").unwrap();
        assert!(pass.gpu && (pass.mean_ms - 1.5).abs() < 1e-9 && pass.max_ms == pass.mean_ms);

        let trace = crate::loaders::json::parse(&chrome_trace_of(&all)).unwrap();
        let events = trace.get("traceEvents").and_then(|e| e.as_array()).unwrap();
        let spans = events
            .iter()
            .filter(|e| e.get("ph").and_then(|p| p.as_str()) == Some("X"))
            .count();
        // Two frames, then nine CPU and two GPU spans and one more.
        assert_eq!(spans, 2 + 9 + 2 + 1);
        clear();
        assert!(frames().is_empty());
    }
}
