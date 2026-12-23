//! Media players: a video's picture (a GPU surface the host fills) under
//! controls, as a browser's `<video controls>` or a phone's player has them
//! — play and pause, a scrubber, the time, mute and volume, captions,
//! full screen — and the keys web players have: Space or K plays and
//! pauses, the arrows seek 5 seconds and set the volume, J and L seek 10,
//! M mutes, C turns captions on and off, F goes full screen, Home and End
//! go to the ends, the digits to a tenth of the way.
//!
//! The playing is the host's: it reads [`Playback`] from the state (and
//! starts, stops, seeks its decoder by it) and writes the position back as
//! the video plays. The controls show while the pointer is over the
//! player, while it is paused, and for a moment after anything is done to
//! it; while it plays untouched they fade away.
//!
//! ```
//! use threers_ui::input::Input;
//! use threers_ui::media::{video_player, Playback};
//! use threers_ui::{binding, FixedWidthText, Ui};
//!
//! struct S { video: Playback }
//! let mut ui = Ui::new();
//! let mut input: Input<S> = Input::new();
//! let mut s = S { video: Playback { duration: 90.0, ..Playback::default() } };
//! let root = ui.root();
//! let p = video_player(&mut ui, &mut input, &s, root, "Trailer", 7, (1920, 1080), binding!(|s: S| s.video));
//! ui.layout(640.0, 480.0, &mut FixedWidthText(7.0));
//! input.set_focus(&mut ui, &mut s, Some(p.root));
//! input.simulate_keystrokes(&mut ui, &mut s, "space right right").unwrap();
//! assert!(s.video.playing);
//! assert_eq!(s.video.position, 10.0);
//! ```

use std::cell::Cell;
use std::rc::Rc;

use crate::binding::Binding;
use crate::environment::Token;
use crate::input::{Event, Input, Phase};
use crate::tree::{NodeId, Ui};
use crate::{style, Display, Role, Semantics};

/// Where a player is, as the state keeps it: the host plays by it.
#[derive(Debug, Clone, PartialEq)]
pub struct Playback {
    pub playing: bool,
    /// Seconds in.
    pub position: f64,
    /// Seconds long (0 while not known: the scrubber waits).
    pub duration: f64,
    /// 0 to 1.
    pub volume: f32,
    pub muted: bool,
    pub captions: bool,
    pub fullscreen: bool,
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            playing: false,
            position: 0.0,
            duration: 0.0,
            volume: 1.0,
            muted: false,
            captions: false,
            fullscreen: false,
        }
    }
}

/// `seconds` as a player writes it: `1:05`, `1:02:05`.
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0).floor() as u64;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

// The bar's icons, on a 24 × 24 grid.
const PLAY: &str = r#"<path d="M8 5l11 7-11 7z"/>"#;
const PAUSE: &str = r#"<path d="M8 5v14M16 5v14"/>"#;
const SOUND: &str = r#"<path d="M4 9h4l5-4v14l-5-4H4zM16 9a4 4 0 0 1 0 6M19 6a8 8 0 0 1 0 12"/>"#;
const MUTED: &str = r#"<path d="M4 9h4l5-4v14l-5-4H4zM16 9l6 6M22 9l-6 6"/>"#;
const ENTER_FULL: &str = r#"<path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/>"#;
const EXIT_FULL: &str = r#"<path d="M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5"/>"#;

/// A player's nodes.
#[derive(Debug, Clone, Copy)]
pub struct VideoPlayer {
    /// The player: focus it for its keys.
    pub root: NodeId,
    /// The picture.
    pub surface: NodeId,
    /// The bar of controls.
    pub controls: NodeId,
    pub play: NodeId,
    pub scrubber: NodeId,
    pub time: NodeId,
    pub mute: NodeId,
    pub volume: NodeId,
    pub captions: NodeId,
    pub fullscreen: NodeId,
}

/// How long the controls stay after the pointer or a key last did
/// something, while it plays.
pub const CONTROLS_LINGER: f64 = 2.5;

/// A video player named `label` (see the [module docs](self)) showing
/// GPU surface `surface` (`size` its pixels, for its shape), bound to
/// `playback`.
#[allow(clippy::too_many_arguments)]
pub fn video_player<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    surface: u64,
    size: (u32, u32),
    playback: Binding<S, Playback>,
) -> VideoPlayer {
    let root = ui.add_box(parent, style! { position: relative; display: flex; overflow: hidden; border-radius: 10px; background: #000; align-self: stretch; });
    ui.update_style(root, |s| {
        s.aspect_ratio = size.0 as f32 / size.1.max(1) as f32
    });
    ui.set_semantics(
        root,
        Semantics::new(Role::Group)
            .label(format!("Video: {label}"))
            .description("Space plays and pauses; arrows seek and set the volume")
            .tab_index(0),
    );
    ui.focus_visible_style(root, "box-shadow: 0 0 0 3px var(--focus)");
    let picture = ui.add_surface(
        root,
        style! { width: 100%; height: 100%; object-fit: contain; },
        surface,
        size,
    );
    ui.set_semantics(picture, Semantics::new(Role::Image).label(label));
    // A big play button in the middle while paused.
    let big = ui.add_box(root, style! { position: absolute; left: 0; top: 0; right: 0; bottom: 0; display: flex; align-items: center; justify-content: center; cursor: pointer; });
    let disc = ui.add_box(big, style! { width: 64px; height: 64px; border-radius: 32px; display: flex; align-items: center; justify-content: center; font-size: 26px; background: rgba(0,0,0,0.55); color: #fff; });
    ui.add_text(disc, "▶");
    ui.set_semantics(big, Semantics::new(Role::None));
    // The bar.
    let bar = ui.add_box(root, style! { position: absolute; left: 0; right: 0; bottom: 0; display: flex; align-items: center; gap: 8px; padding: 18px 12px 8px; color: #fff; font-size: 12px; background: linear-gradient(to bottom, rgba(0,0,0,0), rgba(0,0,0,0.7)); transition: opacity 0.25s; });
    ui.set_semantics(
        bar,
        Semantics::new(Role::Toolbar)
            .label("Playback")
            .orientation(crate::a11y::Orientation::Horizontal),
    );
    // A button of the bar, with an icon for each of its two states (drawn,
    // not a font's glyph: a painter's own font may not have ⏸ or 🔇).
    let button = |ui: &mut Ui, icons: [&str; 2], name: &str| {
        let b = ui.add_box(bar, style! { padding: 4px 6px; border-radius: 6px; cursor: pointer; flex-shrink: 0; min-width: 28px; min-height: 28px; box-sizing: border-box; display: flex; align-items: center; justify-content: center; });
        ui.hover_style(b, "background: rgba(255,255,255,0.2)");
        ui.focus_visible_style(b, "box-shadow: 0 0 0 2px var(--focus)");
        for (k, icon) in icons.iter().enumerate() {
            let i = crate::svg::add_icon(ui, b, style! { width: 18px; height: 18px; }, icon, 2.0);
            if k == 1 {
                ui.update_style(i, |s| s.display = Display::None);
            }
        }
        ui.set_semantics(b, Semantics::new(Role::Button).label(name));
        b
    };
    // Which of a button's two icons shows.
    let show_icon = |ui: &mut Ui, b: NodeId, second: bool| {
        for (k, &i) in ui.children(b).to_vec().iter().enumerate() {
            let on = (k == 1) == second;
            ui.update_style(i, |s| {
                s.display = if on { Display::Block } else { Display::None }
            });
        }
    };
    let play = button(ui, [PLAY, PAUSE], "Play");
    let time = ui.add_box(
        bar,
        style! { flex-shrink: 0; font-variant-numeric: tabular-nums; },
    );
    let time_text = ui.add_text(time, "0:00 / 0:00");
    let scrub_box = ui.add_box(
        bar,
        style! { flex-grow: 1; min-width: 60px; display: flex; flex-direction: column; },
    );
    // The scrubber's fraction of the way; seeking keeps everything else.
    let seek = {
        let (read, pb) = (playback.clone(), playback.clone());
        Binding::new(
            move |s: &S| {
                let p = read.get(s);
                if p.duration > 0.0 {
                    (p.position / p.duration) as f32
                } else {
                    0.0
                }
            },
            move |s: &mut S, f: f32| {
                let mut p = pb.get(s);
                p.position = (f as f64 * p.duration).clamp(0.0, p.duration.max(0.0));
                pb.set(s, p);
            },
        )
    };
    let scrubber = crate::pickers::slider(
        ui,
        input,
        state,
        scrub_box,
        "Position",
        seek,
        0.0..=1.0,
        0.001,
    );
    let mute = button(ui, [SOUND, MUTED], "Mute");
    let vol_box = ui.add_box(
        bar,
        style! { width: 70px; flex-shrink: 0; display: flex; flex-direction: column; },
    );
    let vol = {
        let pb = playback.clone();
        Binding::new(
            {
                let pb = pb.clone();
                move |s: &S| pb.get(s).volume
            },
            move |s: &mut S, v: f32| {
                let mut p = pb.get(s);
                p.volume = v.clamp(0.0, 1.0);
                p.muted = false;
                pb.set(s, p);
            },
        )
    };
    let volume = crate::pickers::slider(ui, input, state, vol_box, "Volume", vol, 0.0..=1.0, 0.05);
    let captions = ui.add_box(bar, style! { padding: 4px 6px; border-radius: 6px; cursor: pointer; flex-shrink: 0; font-size: 13px; font-weight: bold; min-width: 28px; min-height: 28px; box-sizing: border-box; display: flex; align-items: center; justify-content: center; });
    ui.hover_style(captions, "background: rgba(255,255,255,0.2)");
    ui.focus_visible_style(captions, "box-shadow: 0 0 0 2px var(--focus)");
    ui.add_text(captions, "CC");
    ui.set_semantics(captions, Semantics::new(Role::Button).label("Captions"));
    let fullscreen = button(ui, [ENTER_FULL, EXIT_FULL], "Full screen");
    // What each does.
    let toggle = |f: fn(&mut Playback)| {
        let pb = playback.clone();
        move |s: &mut S, _: &mut Ui, _: &mut crate::input::EventCx| {
            let mut p = pb.get(s);
            f(&mut p);
            pb.set(s, p);
        }
    };
    input.on_click(
        play,
        toggle(|p| {
            if !p.playing && p.duration > 0.0 && p.position >= p.duration {
                p.position = 0.0;
            }
            p.playing = !p.playing;
        }),
    );
    input.on_click(big, toggle(|p| p.playing = !p.playing));
    input.on_click(mute, toggle(|p| p.muted = !p.muted));
    input.on_click(captions, toggle(|p| p.captions = !p.captions));
    input.on_click(fullscreen, toggle(|p| p.fullscreen = !p.fullscreen));
    // The keys, anywhere in the player but in its sliders' own.
    {
        let pb = playback.clone();
        input.on_key(root, move |s, _, key, m, _| {
            if m.meta || m.control || m.alt {
                return false;
            }
            let mut p = pb.get(s);
            let seek = |p: &mut Playback, by: f64| {
                p.position = (p.position + by).clamp(0.0, p.duration.max(p.position + by.max(0.0)));
                if p.duration > 0.0 {
                    p.position = p.position.min(p.duration);
                }
            };
            match key {
                " " | "k" | "K" => p.playing = !p.playing,
                "ArrowLeft" => seek(&mut p, -5.0),
                "ArrowRight" => seek(&mut p, 5.0),
                "j" | "J" => seek(&mut p, -10.0),
                "l" | "L" => seek(&mut p, 10.0),
                "ArrowUp" => {
                    p.volume = (p.volume + 0.1).min(1.0);
                    p.muted = false;
                }
                "ArrowDown" => p.volume = (p.volume - 0.1).max(0.0),
                "m" | "M" => p.muted = !p.muted,
                "c" | "C" => p.captions = !p.captions,
                "f" | "F" => p.fullscreen = !p.fullscreen,
                "Escape" if p.fullscreen => p.fullscreen = false,
                "Home" => p.position = 0.0,
                "End" => p.position = p.duration,
                d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() => {
                    p.position = p.duration * (d.as_bytes()[0] - b'0') as f64 / 10.0;
                }
                _ => return false,
            }
            pb.set(s, p);
            true
        });
    }
    // Anything done to it: the controls show for a while.
    let touched = Rc::new(Cell::new(f64::NEG_INFINITY));
    {
        let t = touched.clone();
        input.on(root, Phase::Capture, move |_, _, e, _| {
            if matches!(
                e,
                Event::PointerMove { .. }
                    | Event::PointerDown { .. }
                    | Event::Key { .. }
                    | Event::Touch { .. }
            ) {
                t.set(f64::NAN);
            }
        });
    }
    let mut shown: Option<(Playback, bool)> = None;
    input.on_after_dispatch(move |input, ui, s| {
        if !ui.contains(root) {
            return false;
        }
        let now = input.now();
        // (marked by a listener, which has no clock: the time it is now)
        if touched.get().is_nan() {
            touched.set(now);
        }
        let p = playback.get(s);
        let near = input.is_hovered(root)
            || input
                .focused()
                .is_some_and(|f| ui.contains(f) && ui.ancestors(f).any(|a| a == bar));
        let visible = !p.playing || near || now - touched.get() < CONTROLS_LINGER;
        if shown.as_ref() == Some(&(p.clone(), visible)) {
            return true;
        }
        ui.update_style(bar, |st| st.opacity = if visible { 1.0 } else { 0.0 });
        ui.update_style(big, |st| {
            st.display = if p.playing {
                Display::None
            } else {
                Display::Flex
            }
        });
        show_icon(ui, play, p.playing);
        let name = if p.playing { "Pause" } else { "Play" };
        ui.semantics_mut(play).label = Some(name.into());
        let silent = p.muted || p.volume == 0.0;
        show_icon(ui, mute, silent);
        ui.semantics_mut(mute).label = Some(if silent { "Unmute" } else { "Mute" }.into());
        ui.semantics_mut(captions).checked = Some(p.captions);
        ui.semantics_mut(captions).role = Role::Switch;
        show_icon(ui, fullscreen, p.fullscreen);
        let name = if p.fullscreen {
            "Exit full screen"
        } else {
            "Full screen"
        };
        ui.semantics_mut(fullscreen).label = Some(name.into());
        let said = format!("{} / {}", clock(p.position), clock(p.duration));
        ui.set_text(time_text, said);
        ui.semantics_mut(scrubber).value =
            Some(format!("{} of {}", clock(p.position), clock(p.duration)));
        // On the dark bar: white, or the accent while captions are on.
        if p.captions {
            ui.token_style(captions, &[("color", Token::Accent)]);
        } else {
            ui.clear_token_style(captions, "color");
            ui.update_style(captions, |st| st.color = [1.0; 4]);
        }
        shown = Some((p, visible));
        true
    });
    VideoPlayer {
        root,
        surface: picture,
        controls: bar,
        play,
        scrubber,
        time,
        mute,
        volume,
        captions,
        fullscreen,
    }
}

/// An image's nodes while it loads (see [`async_image`]).
#[derive(Debug, Clone, Copy)]
pub struct AsyncImage {
    /// The box: a placeholder until the image is there, then the image's.
    pub frame: NodeId,
}

/// An image under `parent`, `key` in `cache`, that `load` makes off the
/// main thread (see [`ImageCache::get_or_load`](crate::image::ImageCache::get_or_load)):
/// a placeholder the box's size while it loads (busy, to assistive
/// technology), the picture fading in once it is there, and `alt` with a
/// mark where it fails (its reason the description). `css` styles the box;
/// give it a size, or the placeholder has none. The cache is polled with
/// each frame here.
#[allow(clippy::too_many_arguments)]
pub fn async_image<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    parent: NodeId,
    css: &str,
    alt: &str,
    cache: Rc<std::cell::RefCell<crate::image::ImageCache>>,
    key: &str,
    load: impl FnOnce() -> Result<crate::image::ImageRef, String> + Send + 'static,
) -> AsyncImage {
    use crate::image::ImageState;
    let frame = ui.add_box(parent, style! { display: flex; align-items: center; justify-content: center; overflow: hidden; border-radius: 8px; });
    for (name, value) in crate::states::declarations(css) {
        ui.update_style(frame, |s| crate::css::apply(s, &name, &value));
    }
    ui.token_style(frame, &[("background", Token::Separator)]);
    let mut sem = Semantics::new(Role::Image).label(alt);
    sem.busy = true;
    ui.set_semantics(frame, sem);
    cache.borrow_mut().get_or_load(key, load);
    let (key, alt) = (key.to_owned(), alt.to_owned());
    let mut done = false;
    input.on_after_dispatch(move |_, ui, _| {
        if !ui.contains(frame) {
            return false;
        }
        if done {
            return true;
        }
        let mut c = cache.borrow_mut();
        c.poll();
        match c.get(&key).cloned() {
            Some(ImageState::Ready(img)) => {
                ui.clear_token_style(frame, "background");
                let pic = ui.add_image(frame, style! { width: 100%; height: 100%; object-fit: cover; opacity: 0; transition: opacity 0.2s; }, img);
                ui.update_style(pic, |s| s.opacity = 1.0);
                ui.semantics_mut(frame).busy = false;
                done = true;
            }
            Some(ImageState::Failed(why)) => {
                let t = ui.add_box(frame, style! { display: flex; gap: 6px; align-items: center; padding: 8px; font-size: 12px; });
                ui.token_style(t, &[("color", Token::SecondaryText)]);
                ui.add_text(t, "⚠︎");
                ui.add_text(t, alt.clone());
                let s = ui.semantics_mut(frame);
                s.busy = false;
                s.description = Some(why);
                done = true;
            }
            _ => {}
        }
        true
    });
    AsyncImage { frame }
}
