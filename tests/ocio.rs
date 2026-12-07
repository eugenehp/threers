//! OpenColorIO configs (`threers::ocio`) against PyOpenColorIO 2.5 on
//! Blender 5.1's own config: every display and view, and every colour space,
//! from the scene-linear space, on 12 colours from deep shadow to HDR
//! (`tests/ocio_fixtures/generate.py`). Views that rest on the ACES output
//! transforms are refused by name; everything else must match.
//!
//! Needs Blender.app for the config and its LUTs; says so and passes without.

use threers::loaders::json::{self, Value};
use threers::ocio::{OcioConfig, OcioError};

const CONFIG: &str =
    "/Applications/Blender.app/Contents/Resources/5.1/datafiles/colormanagement/config.ocio";

fn rgb(v: &Value) -> [f32; 3] {
    let a = v.as_array().unwrap();
    [
        a[0].as_f32().unwrap(),
        a[1].as_f32().unwrap(),
        a[2].as_f32().unwrap(),
    ]
}

#[test]
fn blender_config_matches_opencolorio() {
    if !std::path::Path::new(CONFIG).exists() {
        eprintln!("no Blender 5.1 config at {CONFIG}: skipped");
        return;
    }
    let config = OcioConfig::load(CONFIG).unwrap();
    let truth = json::parse(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/ocio_fixtures/blender_5_1.json"
        ))
        .unwrap(),
    )
    .unwrap();
    let src = truth.get("src").and_then(Value::as_str).unwrap();
    let inputs: Vec<[f32; 3]> = truth
        .get("inputs")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(rgb)
        .collect();
    let (mut matched, mut refused, mut failed) = (0, Vec::new(), Vec::new());
    let mut check =
        |label: String, proc: Result<threers::ocio::Processor, OcioError>, want: &Value| {
            let p = match proc {
                Ok(p) => p,
                Err(OcioError::Unsupported(what)) => {
                    refused.push(format!("{label}: {what}"));
                    return;
                }
                Err(e) => {
                    failed.push(format!("{label}: {e}"));
                    return;
                }
            };
            let mut worst = 0.0f32;
            for (c, w) in inputs.iter().zip(want.as_array().unwrap()) {
                let mut got = *c;
                p.apply(&mut got);
                let w = rgb(w);
                for k in 0..3 {
                    let e = (got[k] - w[k]).abs() / w[k].abs().max(1.0);
                    if e > 2e-4 && std::env::var_os("OCIO_DEBUG").is_some() {
                        eprintln!("    {label}: {c:?} -> {got:?}, OCIO {w:?}");
                    }
                    worst = worst.max(e);
                }
            }
            // The False Color LUT steps from one colour to the next within one
            // entry (a slope near 2000): OpenColorIO's 32-bit arithmetic and this
            // 64-bit one, a millionth apart in luminance, land either side of a
            // step's ramp. Elsewhere it is smooth and held to 2e-4.
            let tolerance = if label.contains("False Color") {
                5e-3
            } else {
                2e-4
            };
            if worst < tolerance {
                matched += 1;
            } else {
                failed.push(format!("{label}: off by {worst:.2e}"));
            }
        };
    for v in truth.get("views").unwrap().as_array().unwrap() {
        let (d, view) = (
            v.get("display").and_then(Value::as_str).unwrap(),
            v.get("view").and_then(Value::as_str).unwrap(),
        );
        let Some(out) = v.get("outputs") else {
            continue;
        };
        check(
            format!("{d} / {view}"),
            config.display_view(src, d, view),
            out,
        );
    }
    for s in truth.get("spaces").unwrap().as_array().unwrap() {
        let dst = s.get("dst").and_then(Value::as_str).unwrap();
        let Some(out) = s.get("outputs") else {
            continue;
        };
        check(format!("→ {dst}"), config.processor(src, dst), out);
    }
    eprintln!("{matched} match OpenColorIO; {} refused:", refused.len());
    for r in &refused {
        eprintln!("  refused {r}");
    }
    for f in &failed {
        eprintln!("  FAILED {f}");
    }
    assert!(
        failed.is_empty(),
        "{} transforms differ from OpenColorIO",
        failed.len()
    );
    assert!(
        refused.iter().all(|r| r.contains("ACES-OUTPUT")),
        "refused something other than an ACES output transform"
    );
    assert!(refused.len() <= 18, "{} refused", refused.len());
    assert!(matched >= 56, "only {matched} matched");
    assert!(matched >= 40, "only {matched} matched");
}
