//! Encode sound as Opus (an Ogg `.opus` file), in-process.
//!
//! ```sh
//! cargo run --release -p threers-codec --example opus_encode -- in.wav out.opus [bits-per-second]
//! cargo run --release -p threers-codec --example opus_encode -- --tone out.opus
//! ```
//!
//! The input is anything `audio_file::read` reads (WAV, AIFF, FLAC, MP3,
//! Vorbis, AAC, Opus); `--tone` writes two seconds of a chord instead.

use threers_codec::opus::encoder::encode;
use threers_codec::pcm::Pcm;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (pcm, out) = match args.as_slice() {
        [flag, out, ..] if flag == "--tone" => {
            let n = 96_000;
            let note = |hz: f32, i: usize| (i as f32 * hz * std::f32::consts::TAU / 48_000.0).sin();
            let left = (0..n)
                .map(|i| 0.3 * note(261.63, i) + 0.2 * note(392.0, i))
                .collect();
            let right = (0..n)
                .map(|i| 0.3 * note(329.63, i) + 0.2 * note(523.25, i))
                .collect();
            (
                Pcm {
                    sample_rate: 48_000,
                    channels: vec![left, right],
                },
                out.clone(),
            )
        }
        [input, out, ..] => {
            let bytes = std::fs::read(input).unwrap_or_else(|e| panic!("{input}: {e}"));
            let pcm =
                threers_codec::audio_file::read(&bytes).unwrap_or_else(|e| panic!("{input}: {e}"));
            (pcm, out.clone())
        }
        _ => {
            eprintln!("usage: opus_encode (IN | --tone) OUT.opus [BITRATE]");
            std::process::exit(2);
        }
    };
    let bitrate = args.get(2).and_then(|b| b.parse().ok()).unwrap_or(128_000);
    let started = std::time::Instant::now();
    let encoded = encode(&pcm, bitrate).expect("encode");
    let file = encoded.to_ogg();
    std::fs::write(&out, &file).expect("write");
    println!(
        "{out}: {:.2} s, {} channel(s), {} packets, {} KB, in {:.1?}",
        encoded.samples as f64 / 48_000.0,
        encoded.channels,
        encoded.packets.len(),
        file.len() / 1024,
        started.elapsed()
    );
}
