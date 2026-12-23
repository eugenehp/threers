//! Media and content: Markdown with links that work, animated images and
//! Lottie that hold still for reduced motion, a video player's controls,
//! and images that load in the background.

use std::cell::RefCell;
use std::rc::Rc;

use threers_ui::animated::AnimatedImage;
use threers_ui::image::{Image, ImageCache};
use threers_ui::input::{Event, Input};
use threers_ui::markdown::markdown;
use threers_ui::media::{async_image, clock, video_player, Playback};
use threers_ui::{binding, style, FixedWidthText, Role, Ui};

fn layout(ui: &mut Ui) {
    ui.layout(500.0, 600.0, &mut FixedWidthText(7.0));
}

#[test]
fn markdown_links_open_by_click_and_by_assistive_technology() {
    let mut ui = Ui::new();
    let mut input: Input<Vec<String>> = Input::new();
    let mut opened = vec![];
    let root = ui.root();
    let md = markdown(
        &mut ui,
        &mut input,
        root,
        "Read the [guide](https://example.com/guide) or [faq](/faq).\n\n| Key | Does |\n|---|---|\n| `k` | play |\n",
        |o: &mut Vec<String>, _, url| o.push(url.to_owned()),
    );
    layout(&mut ui);
    // "Read the " is 9 characters at 7 pixels: the link starts at 63.
    let r = ui.rect(md.texts[0]);
    input.click(&mut ui, &mut opened, r.x + 63.0 + 3.0, r.y + 5.0);
    assert_eq!(opened, ["https://example.com/guide"]);
    input.click(&mut ui, &mut opened, r.x + 20.0, r.y + 5.0);
    assert_eq!(opened.len(), 1, "not on a link");
    let para = ui.parent(md.texts[0]).unwrap();
    assert!(input.accessibility_action(&mut ui, &mut opened, para, "Open faq"));
    assert_eq!(opened[1], "/faq");
    let tree = ui.accessibility_tree();
    assert!(tree
        .iter()
        .any(|a| a.role == Role::Table && a.col_index == Some((0, 2))));
    assert_eq!(
        tree.iter().filter(|a| a.role == Role::ColumnHeader).count(),
        2
    );
    // A link still found after its text scrolls.
    let at = ui.link_under(r.x + 66.0, r.y + 5.0).map(|l| l.1);
    assert_eq!(at.as_deref(), Some("https://example.com/guide"));
}

#[test]
fn animated_images_play_their_times_and_hold_for_reduced_motion() {
    let frame = |v: u8| Image::new(1, 1, vec![v; 4]).unwrap();
    let mut ui = Ui::new();
    let root = ui.root();
    let twice =
        AnimatedImage::new(vec![(frame(1), 0.1), (frame(2), 0.1), (frame(3), 0.1)], 2).unwrap();
    let n = ui.add_animated_image(root, style! { width: 10px; height: 10px; }, twice);
    // (it plays while it shows: laid out on the screen)
    layout(&mut ui);
    assert!(ui.needs_frame());
    ui.step(0.25);
    assert_eq!(ui.animation_frame(n), Some(2));
    ui.step(0.4);
    assert_eq!(
        ui.animation_frame(n),
        Some(2),
        "played twice: on its last frame"
    );
    assert!(!ui.animation_playing(n));
    // Reduced motion: the first frame, held.
    let forever = AnimatedImage::new(vec![(frame(1), 0.1), (frame(2), 0.1)], 0).unwrap();
    let m = ui.add_animated_image(root, style! { width: 10px; height: 10px; }, forever);
    layout(&mut ui);
    ui.set_reduce_motion(true);
    ui.step(0.15);
    assert_eq!(ui.animation_frame(m), Some(0));
    ui.set_reduce_motion(false);
    ui.step(0.0);
    ui.step(0.15);
    assert_eq!(ui.animation_frame(m), Some(1));
    ui.set_animation_playing(m, false);
    ui.step(0.1);
    assert_eq!(ui.animation_frame(m), Some(1), "paused");
    assert!(AnimatedImage::new(vec![], 0).is_err());
}

#[cfg(feature = "json")]
#[test]
fn lottie_plays_and_holds_for_reduced_motion() {
    let json = r#"{"fr":10,"ip":0,"op":10,"w":100,"h":100,"layers":[
      {"ty":4,"ind":1,"ip":0,"op":10,"ks":{"o":{"a":1,"k":[{"t":0,"s":[0]},{"t":10,"s":[100]}]}},
       "shapes":[{"ty":"rc","p":{"a":0,"k":[50,50]},"s":{"a":0,"k":[20,20]},"r":{"a":0,"k":0}},
                 {"ty":"fl","c":{"a":0,"k":[1,0,0,1]},"o":{"a":0,"k":100}}]}]}"#;
    let anim = threers_ui::lottie::Lottie::parse(json).unwrap();
    let mut ui = Ui::new();
    let root = ui.root();
    let n = ui.add_lottie(root, style! { width: 200px; }, anim);
    layout(&mut ui);
    assert_eq!(ui.rect(n).height, 200.0, "its shape");
    let path = ui.children(n)[0];
    ui.step(0.5);
    assert_eq!(ui.lottie_frame(n), Some(5.0));
    assert!(
        (ui.style(path).color[3] - 0.5).abs() < 1e-3,
        "half faded in"
    );
    ui.set_reduce_motion(true);
    ui.step(0.2);
    assert_eq!(ui.lottie_frame(n), Some(0.0));
    assert!(threers_ui::lottie::Lottie::parse("{}").is_err());
}

#[test]
fn a_video_players_controls_act_say_and_fade() {
    struct S {
        v: Playback,
    }
    let mut ui = Ui::new();
    let mut input: Input<S> = Input::new();
    let mut s = S {
        v: Playback {
            duration: 3725.0,
            ..Playback::default()
        },
    };
    let root = ui.root();
    let p = video_player(
        &mut ui,
        &mut input,
        &s,
        root,
        "Talk",
        1,
        (1280, 720),
        binding!(|s: S| s.v),
    );
    layout(&mut ui);
    input.tick(&mut ui, &mut s, 0.0);
    assert_eq!(ui.rect(p.root).height, 500.0 * 720.0 / 1280.0);
    assert_eq!(ui.text_content(p.time), "0:00 / 1:02:05");
    let name = |ui: &Ui, n| {
        ui.accessibility_tree()
            .into_iter()
            .find(|a| a.id == n)
            .unwrap()
            .name
    };
    assert_eq!(name(&ui, p.play), "Play");
    let r = ui.rect(p.play);
    input.click(&mut ui, &mut s, r.x + 4.0, r.y + 4.0);
    assert!(s.v.playing);
    assert_eq!(name(&ui, p.play), "Pause");
    // Keys: volume, mute, a tenth of the way, captions, full screen.
    input.set_focus(&mut ui, &mut s, Some(p.root));
    input
        .simulate_keystrokes(&mut ui, &mut s, "down down m 5 c f")
        .unwrap();
    assert!((s.v.volume - 0.8).abs() < 1e-5);
    assert!(s.v.muted && s.v.captions && s.v.fullscreen);
    assert_eq!(s.v.position, 3725.0 / 2.0);
    assert_eq!(name(&ui, p.mute), "Unmute");
    // Playing, untouched for a while, the pointer away: the controls fade.
    input.dispatch(&mut ui, &mut s, Event::PointerMove { x: 499.0, y: 599.0 });
    input.set_focus(&mut ui, &mut s, None);
    input.tick(&mut ui, &mut s, 1.0);
    assert_eq!(ui.style(p.controls).opacity, 1.0);
    input.tick(&mut ui, &mut s, 10.0);
    // (over their transition)
    input.tick(&mut ui, &mut s, 10.5);
    assert_eq!(ui.style(p.controls).opacity, 0.0);
    // Paused, they show.
    s.v.playing = false;
    input.tick(&mut ui, &mut s, 11.0);
    input.tick(&mut ui, &mut s, 11.5);
    assert_eq!(ui.style(p.controls).opacity, 1.0);
    assert_eq!(clock(59.9), "0:59");
}

#[test]
fn an_image_loads_with_a_placeholder_and_says_when_it_fails() {
    let mut ui = Ui::new();
    let mut input: Input<()> = Input::new();
    let root = ui.root();
    let cache = Rc::new(RefCell::new(ImageCache::new()));
    let ok = async_image(
        &mut ui,
        &mut input,
        root,
        "width: 80px; height: 60px",
        "A cat",
        cache.clone(),
        "cat",
        || {
            std::thread::sleep(std::time::Duration::from_millis(30));
            Image::new(2, 2, vec![255; 16])
        },
    );
    let bad = async_image(
        &mut ui,
        &mut input,
        root,
        "width: 80px; height: 60px",
        "A dog",
        cache.clone(),
        "dog",
        || Err("404".into()),
    );
    layout(&mut ui);
    let busy = |ui: &Ui, n| {
        ui.accessibility_tree()
            .into_iter()
            .find(|a| a.id == n)
            .unwrap()
    };
    assert!(busy(&ui, ok.frame).busy, "loading");
    assert_eq!(ui.rect(ok.frame).width, 80.0);
    let mut t = 0.0;
    for _ in 0..200 {
        t += 0.01;
        input.tick(&mut ui, &mut (), t);
        if !cache.borrow().loading() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    input.tick(&mut ui, &mut (), t + 0.1);
    layout(&mut ui);
    let cat = busy(&ui, ok.frame);
    assert!(!cat.busy);
    assert!(matches!(
        ui.kind(ui.children(ok.frame)[0]),
        threers_ui::NodeKind::Image { .. }
    ));
    let dog = busy(&ui, bad.frame);
    assert_eq!(dog.description.as_deref(), Some("404"));
    assert!(ui.text_content(bad.frame).contains("A dog"));
}
