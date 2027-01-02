//! Network rendering (`raytrace::farm`): render clients on this machine's
//! own ports, a farm over them, and the picture against the one a single
//! renderer makes.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use threers::lights::{DirectionalLight, Light};
use threers::prelude::*;
use threers::raytrace::farm::{Farm, FarmServer, Job, JobState, Loaders, RenderClient, Shot};
use threers::raytrace::{RaytraceRenderer, RaytraceSettings};

const N: u32 = 24;

fn settings(spp: u32) -> RaytraceSettings {
    RaytraceSettings {
        samples_per_pixel: spp,
        max_bounces: 4,
        adaptive_threshold: 0.0,
        denoise: false,
        ..Default::default()
    }
}

/// The asset is three bytes of colour; the ball rises with time.
fn shot(asset: &[u8], time: f64) -> Result<Shot, String> {
    let [r, g, b] = asset else {
        return Err("the asset is three bytes".into());
    };
    let mut s = Scene::new();
    let mut ball = Object3D::mesh(Mesh::new(
        SphereGeometry::new(0.8, 24, 12),
        StandardMaterial::new(Color::new(
            *r as f32 / 255.0,
            *g as f32 / 255.0,
            *b as f32 / 255.0,
        ))
        .with_roughness(0.4)
        .into(),
    ));
    ball.position = Vector3::new(0.0, 0.8 + time as f32, 0.0);
    s.add(ball);
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(10.0, 10.0),
        StandardMaterial::new(Color::new(0.7, 0.7, 0.7)).into(),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    s.add(floor);
    let mut sun = DirectionalLight::new(Color::WHITE, 2.5);
    sun.direction = Vector3::new(-0.4, -1.0, -0.3).normalize();
    s.add(Object3D::light(Light::Directional(sun)));
    let mut c = PerspectiveCamera::new(45.0, 1.0, 0.1, 100.0);
    c.position = Vector3::new(0.0, 2.0, 4.0);
    c.look_at(Vector3::new(0.0, 0.6, 0.0));
    Ok(Shot {
        scene: s,
        camera: Box::new(c),
        settings: settings(1),
    })
}

fn loaders() -> Loaders {
    Loaders::new().with("ball", shot)
}

fn job(samples: u32) -> Job {
    Job::new("ball", vec![192, 80, 48], N, N, samples)
}

/// What one renderer on one machine makes.
fn alone(samples: u32, time: f64) -> Vec<f32> {
    let mut shot = shot(&[192, 80, 48], time).unwrap();
    let mut r = RaytraceRenderer::new(N, N);
    r.set_settings(settings(samples));
    r.render_to_hdr(&mut shot.scene, &*shot.camera)
}

fn worst(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    (a.iter().zip(b))
        .map(|(a, b)| (a - b).abs() / a.abs().max(0.05))
        .fold(0.0f32, f32::max)
}

fn lines() -> (
    Arc<Mutex<Vec<String>>>,
    impl Fn(&str) + Send + Sync + 'static,
) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let into = log.clone();
    (log, move |l: &str| into.lock().unwrap().push(l.to_string()))
}

#[test]
fn clients_render_what_one_machine_would() {
    let a = RenderClient::new(loaders())
        .name("a")
        .secret("s")
        .serve_in_background("127.0.0.1:0")
        .unwrap();
    let b = RenderClient::new(loaders())
        .name("b")
        .secret("s")
        .serve_in_background("127.0.0.1:0")
        .unwrap();
    let (log, hear) = lines();
    let farm = Farm::new(loaders())
        .secret("s")
        .local(false)
        .client(a.addr.to_string())
        .client(b.addr.to_string())
        .log(hear);
    let still = farm.render(&job(48).share(6), 0.0).unwrap();
    assert_eq!(
        (still.width, still.height, still.hdr.len()),
        (N, N, (N * N * 4) as usize)
    );
    let err = worst(&alone(48, 0.0), &still.hdr);
    eprintln!("8 shares from two clients against one machine: worst {err:.2e}");
    assert!(err < 1e-4, "{err}");
    // All of it traced by the clients, none here.
    assert_eq!(still.traced.values().sum::<u32>(), 48);
    assert!(
        still
            .traced
            .keys()
            .all(|k| k.starts_with("a@") || k.starts_with("b@")),
        "{:?}",
        still.traced
    );
    assert_eq!(still.film.samples(), 48);

    // The same picture whoever traces what: the head alone, bit for bit.
    let here = Farm::new(loaders()).render(&job(48).share(6), 0.0).unwrap();
    assert_eq!(here.traced.get("local"), Some(&48));
    assert!(
        here.hdr == still.hdr,
        "worst {}",
        worst(&here.hdr, &still.hdr)
    );

    // Each client was sent the asset once, however many shares it traced.
    let sent = |who: &str| {
        (log.lock().unwrap().iter())
            .filter(|l| l.starts_with(who) && l.contains("sending the asset"))
            .count()
    };
    assert!(sent("a@") <= 1 && sent("b@") <= 1 && sent("a@") + sent("b@") >= 1);
    // And not again for a second render: a client keeps what it was sent.
    log.lock().unwrap().clear();
    farm.render(&job(12).share(6), 0.5).unwrap();
    assert_eq!(sent("a@") + sent("b@"), 0, "{:?}", log.lock().unwrap());
    a.stop();
    b.stop();
}

#[test]
fn frames_are_shared_out_and_each_is_its_own() {
    let a = RenderClient::new(loaders())
        .serve_in_background("127.0.0.1:0")
        .unwrap();
    let farm = Farm::new(loaders()).client(a.addr.to_string());
    let times = [0.0, 0.25, 0.5, 0.75];
    let mut frames = Vec::new();
    farm.render_frames(&job(8).share(0), &times, |f| frames.push(f))
        .unwrap();
    assert_eq!(frames.len(), 4);
    frames.sort_by_key(|f| f.frame);
    for (k, f) in frames.iter().enumerate() {
        assert_eq!((f.frame, f.time), (k, times[k]));
        // A whole frame to one machine.
        assert_eq!(f.traced.len(), 1);
        let err = worst(&alone(8, times[k]), &f.hdr);
        assert!(err < 1e-4, "frame {k}: {err}");
    }
    // The ball moved between them.
    assert!(worst(&frames[0].hdr, &frames[3].hdr) > 0.5);
}

/// Something at an address that welcomes a farm and then hangs up on its
/// first share.
fn quitter() -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut head = [0u8; 9];
            if stream.read_exact(&mut head).is_err() {
                continue;
            }
            let mut body = vec![0u8; u64::from_le_bytes(head[1..].try_into().unwrap()) as usize];
            stream.read_exact(&mut body).unwrap();
            // WELCOME, a name and a thread count.
            let mut reply = vec![2u8];
            let name = b"quitter";
            reply.extend((8 + name.len() as u64 + 4).to_le_bytes());
            reply.extend((name.len() as u64).to_le_bytes());
            reply.extend(name);
            reply.extend(64u32.to_le_bytes());
            stream.write_all(&reply).unwrap();
            // Its first share arrives, and it goes.
            let _ = stream.read_exact(&mut head);
        }
    });
    addr
}

#[test]
fn a_lost_client_loses_its_share_to_the_others() {
    let good = RenderClient::new(loaders())
        .name("good")
        .serve_in_background("127.0.0.1:0")
        .unwrap();
    let (log, hear) = lines();
    let farm = Farm::new(loaders())
        .local(false)
        .client(quitter().to_string())
        .client("127.0.0.1:1") // nobody there
        .client(good.addr.to_string())
        .log(hear);
    let still = farm.render(&job(24).share(4), 0.0).unwrap();
    assert!(worst(&alone(24, 0.0), &still.hdr) < 1e-4);
    assert_eq!(still.traced.len(), 1);
    assert_eq!(still.traced.values().sum::<u32>(), 24);
    let log = log.lock().unwrap();
    assert!(
        log.iter()
            .any(|l| l.contains("quitter") && l.contains("joined")),
        "{log:?}"
    );
    assert!(
        log.iter().any(|l| l.contains("its share goes back")),
        "{log:?}"
    );
    assert!(log.iter().any(|l| l.starts_with("127.0.0.1:1:")), "{log:?}");

    // With nobody left, the render fails and says so.
    let nobody = Farm::new(loaders())
        .local(false)
        .client(quitter().to_string());
    let e = nobody.render(&job(8), 0.0).err().unwrap();
    assert!(e.0.contains("every machine"), "{e}");
    assert!(Farm::new(loaders())
        .local(false)
        .render(&job(8), 0.0)
        .is_err());
}

#[test]
fn a_client_serves_only_farms_with_its_secret_and_survives_bad_work() {
    let c = RenderClient::new(loaders())
        .secret("ours")
        .serve_in_background("127.0.0.1:0")
        .unwrap();
    let (log, hear) = lines();
    let wrong = Farm::new(loaders())
        .secret("theirs")
        .local(false)
        .client(c.addr.to_string())
        .log(hear);
    assert!(wrong.render(&job(4), 0.0).is_err());
    assert!(
        log.lock().unwrap().iter().any(|l| l.contains("refused")),
        "{:?}",
        log.lock().unwrap()
    );

    let right = Farm::new(loaders())
        .secret("ours")
        .local(false)
        .client(c.addr.to_string());
    // An asset its loader cannot read: the client says so and is still
    // there for the next.
    let bad = Job::new("ball", vec![1, 2], N, N, 4);
    assert!(right.render(&bad, 0.0).is_err());
    let unknown = Job::new("teapot", vec![1, 2, 3], N, N, 4);
    assert!(right.render(&unknown, 0.0).is_err());
    assert!(right.render(&job(4), 0.0).is_ok());
    // Noise on its port does not stop it either.
    let mut junk = TcpStream::connect(c.addr).unwrap();
    junk.write_all(&[0xff; 64]).unwrap();
    drop(junk);
    let mut huge = TcpStream::connect(c.addr).unwrap();
    huge.write_all(&[1, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f])
        .unwrap();
    drop(huge);
    assert!(right.render(&job(4), 0.0).is_ok());
    // A job with nothing to render is refused before anything is sent.
    assert!(right
        .render(&Job::new("ball", vec![1, 2, 3], 0, N, 4), 0.0)
        .is_err());
    assert!(right.render(&job(0), 0.0).is_err());
}

fn request(addr: std::net::SocketAddr, text: &str, body: &[u8]) -> String {
    let mut s = TcpStream::connect(addr).unwrap();
    s.write_all(text.as_bytes()).unwrap();
    s.write_all(body).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    out
}

#[test]
fn a_server_queues_jobs_writes_frames_and_serves_a_page() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("farm-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let c = RenderClient::new(loaders())
        .serve_in_background("127.0.0.1:0")
        .unwrap();
    let mut server =
        FarmServer::start(Farm::new(loaders()).client(c.addr.to_string()), &dir).unwrap();
    let page = server.serve_http("127.0.0.1:0").unwrap();

    let first = server.submit("spin", job(8).share(0), vec![0.0, 0.5]);
    let second = server.submit("still", job(8), vec![0.0]);
    let third = server.submit("never", job(8), vec![0.0]);
    // One still waiting can be cancelled outright.
    assert!(server.cancel(third));
    assert!(!server.cancel(999));
    server.wait();

    let jobs = server.jobs();
    assert_eq!(
        jobs.iter().map(|j| j.id).collect::<Vec<_>>(),
        [first, second, third]
    );
    assert_eq!(jobs[0].state, JobState::Done);
    assert_eq!(
        (jobs[0].frames, jobs[0].frames_done, jobs[0].files.len()),
        (2, 2, 2)
    );
    assert_eq!(jobs[1].state, JobState::Done);
    assert_eq!(jobs[2].state, JobState::Cancelled);
    for name in ["spin_0000.exr", "spin_0001.exr", "still_0000.exr"] {
        let bytes = std::fs::read(dir.join(name)).unwrap();
        // OpenEXR's magic number.
        assert_eq!(&bytes[..4], &[0x76, 0x2f, 0x31, 0x01], "{name}");
    }
    assert!(!dir.join("never_0000.exr").exists());
    assert!(server.log().iter().any(|l| l.contains("joined")));
    // Done, a job cannot be cancelled.
    assert!(!server.cancel(first));

    // The page, and the same as JSON.
    let html = request(page, "GET / HTTP/1.1\r\nHost: x\r\n\r\n", b"");
    assert!(
        html.starts_with("HTTP/1.1 200") && html.contains("spin") && html.contains("cancelled"),
        "{html}"
    );
    let json = request(page, "GET /status.json HTTP/1.1\r\n\r\n", b"");
    let body = json.split("\r\n\r\n").nth(1).unwrap();
    let v = threers::loaders::json::parse(body).unwrap();
    let list = v.get("jobs").and_then(|j| j.as_array()).unwrap();
    assert_eq!(list.len(), 3);
    assert_eq!(list[0].get("state").and_then(|s| s.as_str()), Some("done"));
    assert_eq!(
        list[0].get("framesDone").and_then(|s| s.as_number()),
        Some(2.0)
    );
    assert!(v
        .get("log")
        .and_then(|l| l.as_array())
        .is_some_and(|l| !l.is_empty()));

    // A job uploaded through the page's address.
    let asset = [48u8, 80, 192];
    let head = format!(
        "POST /submit?name=up%20load&kind=ball&width={N}&height={N}&samples=4&frames=2-3&fps=4 HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
        asset.len()
    );
    let answer = request(page, &head, &asset);
    assert!(answer.contains("\"id\":4"), "{answer}");
    server.wait();
    let up = server.job(4).unwrap();
    assert_eq!(
        (up.name.as_str(), up.state, up.frames_done),
        ("up_load", JobState::Done, 2)
    );
    assert!(dir.join("up_load_0001.exr").exists());
    // What the page cannot do, it says.
    assert!(
        request(page, "POST /submit?kind=ball HTTP/1.1\r\n\r\n", b"").starts_with("HTTP/1.1 400")
    );
    assert!(request(
        page,
        "POST /submit HTTP/1.1\r\nContent-Length: 3\r\n\r\n",
        &asset
    )
    .starts_with("HTTP/1.1 400"));
    assert!(request(page, "POST /cancel/4 HTTP/1.1\r\n\r\n", b"").starts_with("HTTP/1.1 404"));
    assert!(request(page, "GET /etc/passwd HTTP/1.1\r\n\r\n", b"").starts_with("HTTP/1.1 404"));
    // A job that fails is marked, and the queue goes on.
    let bad = server.submit("bad", Job::new("ball", vec![1], N, N, 4), vec![0.0]);
    let after = server.submit("after", job(4), vec![0.0]);
    server.wait();
    assert!(matches!(
        server.job(bad).unwrap().state,
        JobState::Failed(_)
    ));
    assert_eq!(server.job(after).unwrap().state, JobState::Done);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_render_under_way_can_be_cancelled() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("farm-cancel-{}", std::process::id()));
    let server = FarmServer::start(Farm::new(loaders()), &dir).unwrap();
    // Far more frames than it will get through.
    let id = server.submit(
        "long",
        job(64).share(0),
        (0..2000).map(|f| f as f64 * 1e-3).collect(),
    );
    while server.job(id).unwrap().frames_done < 2 {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(server.cancel(id));
    server.wait();
    let j = server.job(id).unwrap();
    assert_eq!(j.state, JobState::Cancelled);
    assert!(
        j.frames_done >= 2 && j.frames_done < 2000,
        "{}",
        j.frames_done
    );
    // The next job is not cancelled with it.
    let next = server.submit("next", job(4), vec![0.0]);
    server.wait();
    assert_eq!(server.job(next).unwrap().state, JobState::Done);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}
