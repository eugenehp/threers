//! GPU timing is opt-in, so many renderers fit on one device.
//!
//! Each timer is a timestamp query set, and Metal gives a device about 32 of
//! them. With a main-pass and a shadow timer made by every `Renderer`, the
//! 17th live renderer on a device lost it (issue #4), and every buffer made
//! after that panicked. On other backends the device checks pass whatever the
//! fix; what turns timing on and off is checked everywhere.
//!
//! Skipped when no GPU adapter is available, or it has no `TIMESTAMP_QUERY`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use threers::renderer::{AdaptiveScale, Renderer, RendererOptions, ViewId, ViewProducer};
use threers::{Color, HeadlessRenderer, PerspectiveCamera, Scene};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Past the ~16 renderers that used to fit.
const MANY: usize = 24;

/// A device with timestamp queries, and a flag its loss sets.
fn device() -> Option<(HeadlessRenderer, Arc<AtomicBool>)> {
    let h = HeadlessRenderer::new(Default::default()).ok()?;
    if !h
        .device()
        .features()
        .contains(wgpu::Features::TIMESTAMP_QUERY)
    {
        eprintln!("skipping: no TIMESTAMP_QUERY");
        return None;
    }
    let lost = Arc::new(AtomicBool::new(false));
    let flag = lost.clone();
    h.device().set_device_lost_callback(move |_, msg| {
        eprintln!("device lost: {msg}");
        flag.store(true, Ordering::SeqCst);
    });
    Some((h, lost))
}

fn settle(h: &HeadlessRenderer) {
    h.queue().submit([]);
    let _ = h.device().poll(wgpu::PollType::wait_indefinitely());
}

#[test]
fn many_live_renderers_keep_the_device() {
    let Some((h, lost)) = device() else { return };
    let mut live = Vec::new();
    for n in 0..MANY {
        live.push(Renderer::new_lazy(
            h.device().clone(),
            h.queue().clone(),
            FORMAT,
            64,
            64,
        ));
        settle(&h);
        assert!(
            !lost.load(Ordering::SeqCst),
            "device lost at renderer {}",
            n + 1
        );
    }
    assert!(live.iter().all(|r| !r.gpu_timing()));
}

/// Turning timing off gives the query sets back: one renderer at a time timed
/// never holds more than two.
#[test]
fn timing_off_frees_the_query_sets() {
    let Some((h, lost)) = device() else { return };
    let mut live: Vec<Renderer> = (0..MANY)
        .map(|_| Renderer::new_lazy(h.device().clone(), h.queue().clone(), FORMAT, 64, 64))
        .collect();
    for (n, r) in live.iter_mut().enumerate() {
        r.set_gpu_timing(true);
        assert!(r.gpu_timing());
        r.set_gpu_timing(false);
        settle(&h);
        assert!(
            !lost.load(Ordering::SeqCst),
            "device lost at renderer {}",
            n + 1
        );
    }
}

#[test]
fn many_views_keep_the_device() {
    let Some((h, lost)) = device() else { return };
    let (mut producer, first) = ViewProducer::new(
        h.device().clone(),
        h.queue().clone(),
        FORMAT,
        RendererOptions::default(),
        None,
    );
    let mut frames = vec![first];
    for n in 0..MANY {
        frames.push(producer.add_view().1);
        settle(&h);
        assert!(
            !lost.load(Ordering::SeqCst),
            "device lost at view {}",
            n + 2
        );
    }
    assert!(!producer.gpu_timing());
}

/// Renders `scene` until `ms` reports, or 60 frames go by.
fn until_timed(r: &mut HeadlessRenderer, scene: &mut Scene, cam: &PerspectiveCamera) -> f32 {
    for _ in 0..60 {
        let _ = r.render_to_rgba(scene, cam);
        let ms = r.renderer().gpu_frame_ms();
        if ms > 0.0 {
            return ms;
        }
    }
    0.0
}

#[test]
fn a_renderer_reports_gpu_time_only_while_timing() {
    let Some((mut h, _)) = device() else { return };
    let mut scene = Scene::new();
    scene.background = Color::from_hex(0x203040);
    let cam = PerspectiveCamera::new(45.0, 1.0, 0.1, 100.0);

    assert!(!h.renderer().gpu_timing());
    assert_eq!(
        until_timed(&mut h, &mut scene, &cam),
        0.0,
        "timed while off"
    );

    h.renderer().set_gpu_timing(true);
    assert!(h.renderer().gpu_timing());
    let ms = until_timed(&mut h, &mut scene, &cam);
    assert!(ms > 0.0 && ms < 1000.0, "main pass reported {ms} ms");

    h.renderer().set_gpu_timing(false);
    assert_eq!(h.renderer().gpu_frame_ms(), 0.0);
    assert_eq!(h.renderer().gpu_shadow_ms(), 0.0);
}

#[test]
fn views_are_timed_when_the_producer_or_their_adaptive_scale_asks() {
    let Some((h, _)) = device() else { return };
    let (mut producer, _first) = ViewProducer::new(
        h.device().clone(),
        h.queue().clone(),
        FORMAT,
        RendererOptions::default(),
        None,
    );
    let (second, _second_frames) = producer.add_view();
    let timed = |p: &mut ViewProducer| {
        let ids: Vec<ViewId> = p.view_ids().collect();
        ids.into_iter()
            .map(|id| p.view(id).is_gpu_timed())
            .collect::<Vec<_>>()
    };
    assert_eq!(timed(&mut producer), [false, false]);

    // An adaptive scale needs GPU time to judge the frame by, and gets it for
    // its own view only.
    producer
        .view(second)
        .set_adaptive_scale(Some(AdaptiveScale::new(8.0)));
    assert_eq!(timed(&mut producer), [false, true]);
    producer.view(second).set_adaptive_scale(None);
    assert_eq!(timed(&mut producer), [false, false]);

    // The producer's switch covers every view, later ones included.
    producer.set_gpu_timing(true);
    let (_third, _third_frames) = producer.add_view();
    assert_eq!(timed(&mut producer), [true, true, true]);
    // Dropping an adaptive scale leaves a view the producer still times.
    producer
        .view(second)
        .set_adaptive_scale(Some(AdaptiveScale::new(8.0)));
    producer.view(second).set_adaptive_scale(None);
    assert_eq!(timed(&mut producer), [true, true, true]);
    producer.set_gpu_timing(false);
    assert_eq!(timed(&mut producer), [false, false, false]);
}
