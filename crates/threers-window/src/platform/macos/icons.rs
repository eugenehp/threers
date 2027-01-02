//! Pictures, and those that move.

use super::*;
use crate::desktop::{Effect, Icon, IconFrom};
use objc2::rc::Weak;
use std::time::{Duration, Instant};

/// What of an object shows the picture.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// The app's icon.
    Dock,
    /// A button's, a menu item's or a toolbar item's.
    Image,
    /// A minimised window's.
    Minimized,
}

struct Player {
    /// Gone with its menu, its toolbar or its window.
    on: Weak<AnyObject>,
    place: Place,
    icon: Icon,
    frames: Vec<(Retained<AnyObject>, Duration)>,
    at: usize,
    /// When the next one is to be seen.
    due: Instant,
    /// How often it has yet to come to its end.
    left: Option<u32>,
}

thread_local! {
    static PLAYERS: RefCell<Vec<Player>> = const { RefCell::new(Vec::new()) };
    static TIMER: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

unsafe fn set(on: Id, place: Place, image: Id) {
    // SAFETY: each place's object has its setter, on the main thread.
    unsafe {
        match place {
            Place::Dock => {
                let _: () = msg_send![on, setApplicationIconImage: image];
                // It takes the bar's place.
                app::show_progress(on);
            }
            Place::Image => {
                let _: () = msg_send![on, setImage: image];
            }
            Place::Minimized => {
                let _: () = msg_send![on, setMiniwindowImage: image];
            }
        }
    }
}

/// Shows `icon` there, moving if it does, in place of what was; whether there
/// is a picture in it. One already playing there goes on.
pub(super) unsafe fn show(
    on: Id,
    place: Place,
    icon: Option<&Icon>,
    description: &str,
    tall: Option<f64>,
) -> bool {
    if on.is_null() {
        return false;
    }
    let playing = PLAYERS.with(|p| {
        let mut p = p.borrow_mut();
        let there = p.iter().position(|p| {
            p.place == place
                && p.on
                    .load()
                    .is_some_and(|o| std::ptr::eq(Retained::as_ptr(&o), on))
        });
        let same = there.is_some_and(|i| Some(&p[i].icon) == icon);
        if let (Some(i), false) = (there, same) {
            p.swap_remove(i);
        }
        same
    });
    if playing {
        return true;
    }
    // SAFETY: AppKit calls on the main thread; `on` is alive, as the caller
    // has it.
    unsafe {
        let frames = icon.map_or(Vec::new(), |i| pictures(i, description, tall));
        let first = frames
            .first()
            .map_or(null_mut(), |f| Retained::as_ptr(&f.0).cast_mut());
        set(on, place, first);
        if place == Place::Image {
            effect(&*on, icon, first);
        }
        // Played no times, it stands still.
        let moves = |i: &&Icon| frames.len() > 1 && i.times != Some(0);
        if let Some(icon) = icon.filter(moves) {
            let player = Player {
                on: Weak::new(&*on),
                place,
                icon: icon.clone(),
                due: Instant::now() + frames[0].1,
                frames,
                at: 0,
                left: icon.times,
            };
            PLAYERS.with(|p| p.borrow_mut().push(player));
        }
        schedule();
        !first.is_null()
    }
}

/// What an effect is played in: a button has none of its own.
const MOVING: &str = "threers.effect";

/// Plays a symbol's effect over the picture `on` has, or takes off the one
/// there was.
unsafe fn effect(on: &AnyObject, icon: Option<&Icon>, image: Id) {
    // SAFETY: AppKit calls on the main thread, each message with the types its
    // header gives.
    unsafe {
        let item: bool = msg_send![on, isKindOfClass: class!(NSToolbarItem)];
        let button: bool = msg_send![on, isKindOfClass: class!(NSButton)];
        if button {
            let on = std::ptr::from_ref(on).cast_mut();
            if let Some(old) = super::controls::find(on, MOVING) {
                let _: () = msg_send![old, removeFromSuperview];
            }
        }
        let Some((icon, how)) = icon.and_then(|i| Some((i, i.effect?))) else {
            return;
        };
        let name = match how {
            Effect::Bounce => c"NSSymbolBounceEffect",
            Effect::Pulse => c"NSSymbolPulseEffect",
            Effect::VariableColor => c"NSSymbolVariableColorEffect",
            Effect::Breathe => c"NSSymbolBreatheEffect",
            Effect::Rotate => c"NSSymbolRotateEffect",
            Effect::Wiggle => c"NSSymbolWiggleEffect",
        };
        let (Some(class), false) = (AnyClass::get(name), image.is_null()) else {
            return;
        };
        if !item && !button {
            return;
        }
        let size: NSSize = msg_send![image, size];
        // As large and empty, so that the button keeps its size.
        let blank: Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
        let blank: Retained<AnyObject> = msg_send![blank, initWithSize: size];
        let holder = if item {
            let action: Option<Sel> = msg_send![on, action];
            let target: Id = msg_send![on, target];
            let b: Id = msg_send![class!(NSButton), buttonWithImage: &*blank,
                target: target, action: action];
            let id: Id = msg_send![on, itemIdentifier];
            let _: () = msg_send![b, setIdentifier: id];
            let _: () = msg_send![b, setBezelStyle: 11usize];
            let _: () = msg_send![on, setView: b];
            b
        } else {
            let on = std::ptr::from_ref(on).cast_mut();
            let _: () = msg_send![on, setImage: &*blank];
            on
        };
        let view: Id = msg_send![class!(NSImageView), imageViewWithImage: image];
        let _: () = msg_send![view, setIdentifier: &*NSString::from_str(MOVING)];
        let title: Id = msg_send![holder, title];
        let alone = string(title).is_empty();
        let _: () = msg_send![holder, addSubview: view];
        let _: () = msg_send![view, setTranslatesAutoresizingMaskIntoConstraints: false];
        // In the middle, or where the button has a picture before a title.
        let pairs = [
            (sel!(centerYAnchor), 0.0f64),
            (
                if alone {
                    sel!(centerXAnchor)
                } else {
                    sel!(leadingAnchor)
                },
                if alone { 0.0 } else { 6.0 },
            ),
        ];
        for (anchor, by) in pairs {
            let a: Id = msg_send![view, performSelector: anchor];
            let b: Id = msg_send![holder, performSelector: anchor];
            let c: Id = msg_send![a, constraintEqualToAnchor: b, constant: by];
            let _: () = msg_send![c, setActive: true];
        }
        let e: Id = msg_send![class, effect];
        let options = class!(NSSymbolEffectOptions);
        let o: Id = match icon.times {
            Some(n) => msg_send![options, optionsWithRepeatCount: n as isize],
            None => msg_send![options, optionsWithRepeating],
        };
        if icon.times != Some(0) {
            let _: () = msg_send![view, addSymbolEffect: e, options: o];
        }
    }
}

/// The timer has come: shows what is due.
pub(super) fn tick() {
    let now = Instant::now();
    let mut due = Vec::new();
    PLAYERS.with(|p| {
        p.borrow_mut().retain_mut(|p| {
            let Some(on) = p.on.load() else { return false };
            if p.due > now {
                return true;
            }
            let mut goes_on = true;
            // Late, it leaves some out; much too late, as after sleep, it
            // goes on from where it was.
            if now - p.due > Duration::from_secs(1) {
                p.due = now;
            }
            while p.due <= now {
                if p.at + 1 == p.frames.len() {
                    if let Some(left) = &mut p.left {
                        *left -= 1;
                        if *left == 0 {
                            goes_on = false;
                            break;
                        }
                    }
                    p.at = 0;
                } else {
                    p.at += 1;
                }
                p.due += p.frames[p.at].1;
            }
            due.push((on, p.place, p.frames[p.at].0.clone()));
            goes_on
        });
    });
    autoreleasepool(|_| {
        for (on, place, image) in due {
            // SAFETY: on the main thread, where the timer is.
            unsafe {
                set(
                    Retained::as_ptr(&on).cast_mut(),
                    place,
                    Retained::as_ptr(&image).cast_mut(),
                );
            }
        }
        schedule();
    });
}

/// Sets the timer for the next that is due, or none.
fn schedule() {
    let next = PLAYERS.with(|p| p.borrow().iter().map(|p| p.due).min());
    // SAFETY: Foundation calls on the main thread, each message with the
    // types its header gives.
    unsafe {
        if let Some(old) = TIMER.take() {
            let _: () = msg_send![&*old, invalidate];
        }
        let Some(next) = next else { return };
        let wait = next.saturating_duration_since(Instant::now());
        let timer: Id = msg_send![class!(NSTimer),
            timerWithTimeInterval: wait.as_secs_f64(), target: app::target(),
            selector: sel!(nextPictures:), userInfo: null_mut::<AnyObject>(), repeats: false];
        let run_loop: Id = msg_send![class!(NSRunLoop), mainRunLoop];
        // While a menu is open or a window is dragged too.
        let _: () = msg_send![run_loop, addTimer: timer,
            forMode: &*NSString::from_str("kCFRunLoopCommonModes")];
        TIMER.set(Retained::retain(timer));
    }
}

/// The least a frame is shown.
const SHORTEST: Duration = Duration::from_micros(16_667);

/// Each picture and how long it is seen.
unsafe fn pictures(
    icon: &Icon,
    description: &str,
    tall: Option<f64>,
) -> Vec<(Retained<AnyObject>, Duration)> {
    // SAFETY: AppKit calls on the main thread, each message with the types its
    // header gives.
    unsafe {
        if let IconFrom::Frames { frames, every } = &icon.from {
            let every = (*every).max(SHORTEST);
            return frames
                .iter()
                .filter_map(|f| {
                    let mut f = f.clone();
                    f.template |= icon.template;
                    Retained::retain(picture(&f, description, tall)).map(|p| (p, every))
                })
                .collect();
        }
        let Some(image) = Retained::retain(picture(icon, description, tall)) else {
            return Vec::new();
        };
        if matches!(icon.from, IconFrom::Bytes(_) | IconFrom::File(_)) {
            let gif = gif_frames(&image, icon.template);
            if gif.len() > 1 {
                return gif;
            }
        }
        vec![(image, SHORTEST)]
    }
}

/// An animated GIF's pictures, as large as `image`; none if it is not one.
unsafe fn gif_frames(image: &AnyObject, template: bool) -> Vec<(Retained<AnyObject>, Duration)> {
    // SAFETY: as above.
    unsafe {
        let reps: Id = msg_send![image, representations];
        let rep: Id = msg_send![reps, firstObject];
        if rep.is_null() || !msg_send![rep, isKindOfClass: class!(NSBitmapImageRep)] {
            return Vec::new();
        }
        let count: Id = msg_send![rep, valueForProperty: &*NSString::from_str("NSImageFrameCount")];
        if count.is_null() {
            return Vec::new();
        }
        let count: isize = msg_send![count, integerValue];
        let size: NSSize = msg_send![image, size];
        let mut frames = Vec::new();
        for i in 0..count {
            let n: Id = msg_send![class!(NSNumber), numberWithInteger: i];
            let _: () = msg_send![rep,
                setProperty: &*NSString::from_str("NSImageCurrentFrame"), withValue: n];
            let time: Id = msg_send![rep,
                valueForProperty: &*NSString::from_str("NSImageCurrentFrameDuration")];
            let time: f64 = if time.is_null() {
                0.0
            } else {
                msg_send![time, doubleValue]
            };
            let none: Id = msg_send![class!(NSDictionary), dictionary];
            let png: Id = msg_send![rep, representationUsingType: 4usize, properties: none];
            if png.is_null() {
                continue;
            }
            let frame: Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
            let frame: Option<Retained<AnyObject>> = msg_send![frame, initWithData: png];
            let Some(frame) = frame else { continue };
            let _: () = msg_send![&*frame, setSize: size];
            let _: () = msg_send![&*frame, setTemplate: template];
            // A tenth where the file says none, as browsers have it.
            let time = if time > 0.0 { time } else { 0.1 };
            frames.push((frame, Duration::from_secs_f64(time).max(SHORTEST)));
        }
        frames
    }
}

unsafe fn bitmap(width: u32, height: u32, pixels: &[u8]) -> Option<Retained<AnyObject>> {
    let (w, h) = (width as isize, height as isize);
    // SAFETY: AppKit makes a bitmap of the size asked for, four bytes a
    // pixel with no padding, which is `pixels`'s size.
    unsafe {
        let rep: Allocated<AnyObject> = msg_send![class!(NSBitmapImageRep), alloc];
        let rep: Option<Retained<AnyObject>> = msg_send![rep,
            initWithBitmapDataPlanes: null_mut::<*mut u8>(),
            pixelsWide: w, pixelsHigh: h, bitsPerSample: 8isize, samplesPerPixel: 4isize,
            hasAlpha: true, isPlanar: false,
            colorSpaceName: &*NSString::from_str("NSDeviceRGBColorSpace"),
            bitmapFormat: 2usize, // alpha not multiplied in
            bytesPerRow: w * 4, bitsPerPixel: 32isize];
        let rep = rep?;
        let to: *mut u8 = msg_send![&*rep, bitmapData];
        if to.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), to, pixels.len());
        let image: Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
        let image: Retained<AnyObject> =
            msg_send![image, initWithSize: NSSize::new(w as f64, h as f64)];
        let _: () = msg_send![&*image, addRepresentation: &*rep];
        Some(image)
    }
}

unsafe fn symbol(icon: &Icon, name: &str, description: &str) -> Option<Retained<AnyObject>> {
    let name = NSString::from_str(name);
    let about = NSString::from_str(description);
    // SAFETY: as in `picture`.
    unsafe {
        let c = class!(NSImage);
        let image: Id = match icon.level {
            Some(n) => msg_send![c, imageWithSystemSymbolName: &*name,
                variableValue: f64::from(n) / 1000.0, accessibilityDescription: &*about],
            None => msg_send![c, imageWithSystemSymbolName: &*name,
                accessibilityDescription: &*about],
        };
        if icon.colors.is_empty() || image.is_null() {
            return Retained::retain(image);
        }
        let colors: Id = msg_send![class!(NSMutableArray), array];
        for c in &icon.colors {
            let c = super::chrome::color(c.map(|v| f32::from(v) / 255.0));
            let _: () = msg_send![colors, addObject: c];
        }
        let config: Id = msg_send![class!(NSImageSymbolConfiguration),
            configurationWithPaletteColors: colors];
        Retained::retain(msg_send![image, imageWithSymbolConfiguration: config])
    }
}

/// The picture, no taller than `tall` points if that is given; nil, and why in
/// the log, if there is none.
pub(super) unsafe fn picture(icon: &Icon, description: &str, tall: Option<f64>) -> Id {
    // SAFETY: AppKit calls on the main thread, each message with the types its
    // header gives.
    unsafe {
        let path = |p: &str| -> Option<Retained<AnyObject>> {
            let image: Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
            msg_send![image, initWithContentsOfFile: &*NSString::from_str(p)]
        };
        let image: Option<Retained<AnyObject>> = match &icon.from {
            IconFrom::Rgba {
                width,
                height,
                pixels,
            } => bitmap(*width, *height, pixels),
            IconFrom::Bytes(bytes) => {
                let data: Id = msg_send![class!(NSData),
                    dataWithBytes: bytes.as_ptr().cast::<c_void>(), length: bytes.len()];
                let image: Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
                msg_send![image, initWithData: data]
            }
            IconFrom::File(p) => path(&p.to_string_lossy()),
            // AppKit hands out the one it keeps; ours is changed below.
            IconFrom::Named(name) => {
                let shared: Id = msg_send![class!(NSImage), imageNamed: &*NSString::from_str(name)];
                if shared.is_null() {
                    None
                } else {
                    Retained::from_raw(msg_send![shared, copy])
                }
            }
            IconFrom::Frames { frames, .. } => {
                let first = frames.first().map(|f| picture(f, description, tall));
                first.and_then(|f| Retained::retain(f))
            }
            IconFrom::Symbol(name) => symbol(icon, name, description),
        };
        let valid = image.filter(|i| msg_send![&**i, isValid]);
        let Some(image) = valid else {
            log::warn!("no picture in {icon:?}");
            return null_mut();
        };
        if icon.template {
            let _: () = msg_send![&*image, setTemplate: true];
        }
        // Symbols come as tall as the text beside them.
        if let Some(tall) = tall
            && !matches!(icon.from, IconFrom::Symbol(_))
        {
            let size: NSSize = msg_send![&*image, size];
            if size.height > tall {
                let fit = NSSize::new(size.width * tall / size.height, tall);
                let _: () = msg_send![&*image, setSize: fit];
            }
        }
        Retained::autorelease_ptr(image)
    }
}
