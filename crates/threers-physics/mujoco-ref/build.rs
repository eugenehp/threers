//! Bindings to the MuJoCo build the parity image made, and the MJB layout
//! table's code from MuJoCo's own field lists.
//!
//! `MUJOCO_SRC`: the MuJoCo checkout (its `include/`); `MUJOCO_LIB`: the
//! directory holding `libmujoco`.

use std::collections::HashMap;
use std::env;
use std::fmt::Write;
use std::path::PathBuf;

fn main() {
    let src = PathBuf::from(env::var("MUJOCO_SRC").expect("MUJOCO_SRC: the MuJoCo checkout"));
    let lib = env::var("MUJOCO_LIB").expect("MUJOCO_LIB: the directory with libmujoco");
    let include = src.join("include");
    println!("cargo:rerun-if-env-changed=MUJOCO_SRC");
    println!("cargo:rerun-if-env-changed=MUJOCO_LIB");
    println!("cargo:rustc-link-search=native={lib}");
    println!("cargo:rustc-link-lib=dylib=mujoco");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{lib}");

    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    bindgen::Builder::default()
        .header_contents("wrapper.h", "#include <mujoco/mujoco.h>\n")
        .clang_arg(format!("-I{}", include.display()))
        .allowlist_function("mj.*")
        .allowlist_type("mj.*")
        .allowlist_var("mj.*")
        .prepend_enum_name(false)
        .derive_default(true)
        .layout_tests(false)
        .generate()
        .expect("bindgen over mujoco.h")
        .write_to_file(out.join("mujoco.rs"))
        .unwrap();

    let xmacro = std::fs::read_to_string(include.join("mujoco/mjxmacro.h")).unwrap();
    std::fs::write(out.join("layout.rs"), layout_code(&xmacro)).unwrap();
}

/// The macros of a header: name to body, continuation lines joined.
fn macros(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let joined = text.replace("\\\r\n", " ").replace("\\\n", " ");
    for line in joined.lines() {
        let Some(rest) = line.trim_start().strip_prefix("#define") else { continue };
        let rest = rest.trim_start();
        let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
        let (name, body) = rest.split_at(end);
        // (Function-like macros keep their parameter list in the body.)
        let body = body.split("//").next().unwrap();
        let body = strip_comments(body);
        out.insert(name.to_string(), body.trim().to_string());
    }
    out
}

fn strip_comments(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        rest = rest[i..].find("*/").map_or("", |j| &rest[i + j + 2..]);
    }
    out.push_str(rest);
    out
}

/// The `X(...)` entries of a list macro, nested lists expanded, each its
/// arguments as C stringifies them.
fn entries(name: &str, defs: &HashMap<String, String>, out: &mut Vec<(String, Vec<String>)>) {
    let body = &defs[name];
    let b = body.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_alphabetic() || b[i] == b'_' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let word = &body[s..i];
            let mut j = i;
            while j < b.len() && b[j] == b' ' {
                j += 1;
            }
            // (`X`, `XNV` and `XVEC` are entries, though `XNV` is defined
            // as an alias of `X`.)
            let entry = matches!(word, "X" | "XNV" | "XVEC") || !defs.contains_key(word);
            if j < b.len() && b[j] == b'(' && entry {
                // An entry: its arguments to the matching parenthesis.
                let (mut depth, mut k) = (0, j);
                let mut args = vec![String::new()];
                loop {
                    let c = b[k] as char;
                    match c {
                        '(' => {
                            depth += 1;
                            if depth > 1 {
                                args.last_mut().unwrap().push(c);
                            }
                        }
                        ')' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                            args.last_mut().unwrap().push(c);
                        }
                        ',' if depth == 1 => args.push(String::new()),
                        _ => args.last_mut().unwrap().push(c),
                    }
                    k += 1;
                }
                let args = args.iter().map(|a| a.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
                out.push((word.to_string(), args));
                i = k + 1;
            } else if defs.contains_key(word) && !defs[word].starts_with('(') {
                entries(word, defs, out);
            }
        } else {
            i += 1;
        }
    }
}

/// Code printing the layout: the options' offsets, the structs' sizes, the
/// model's sizes and pointers (`mjb-layout`, as `mj_saveModel` writes them).
fn layout_code(xmacro: &str) -> String {
    let defs = macros(xmacro);
    let mut c = String::from("pub fn print(out: &mut dyn std::io::Write) -> std::io::Result<()> {\n");
    c += "    writeln!(out, \"HEADER {} {} {}\", std::mem::size_of::<mjtNum>(), unsafe { mj_version() }, std::mem::size_of::<mjtSize>())?;\n";
    let mut opt = Vec::new();
    entries("MJOPTION_FIELDS", &defs, &mut opt);
    for (_, a) in &opt {
        let _ = writeln!(c, "    writeln!(out, \"OPT {0} {{}}\", std::mem::offset_of!(mjOption, {0}))?;", a[1]);
    }
    c += "    writeln!(out, \"OPTSIZE {}\\nVISSIZE {}\\nSTATSIZE {}\\nBOOLSIZE {}\", std::mem::size_of::<mjOption>(), std::mem::size_of::<mjVisual>(), std::mem::size_of::<mjStatistic>(), std::mem::size_of::<mjtBool>())?;\n";
    c += "    // mj_saveModel writes three flags after the structs: flg_gravcomp, flg_surfacevel, flg_adhesion.\n";
    c += "    writeln!(out, \"NBOOL 3\")?;\n";
    let mut sizes = Vec::new();
    entries("MJMODEL_SIZES", &defs, &mut sizes);
    for (_, a) in &sizes {
        let _ = writeln!(c, "    writeln!(out, \"SIZE {}\")?;", a[0]);
    }
    let mut ptrs = Vec::new();
    entries("MJMODEL_POINTERS", &defs, &mut ptrs);
    let vars = ["nuser_body", "nuser_jnt", "nuser_geom", "nuser_site", "nuser_cam", "nuser_tendon", "nuser_actuator", "nuser_sensor", "nq", "nv", "na", "nu", "nmocap", "nplastic"];
    for (_, a) in &ptrs {
        let (ty, name, nr, nc) = (&a[0], &a[1], &a[2], &a[3]);
        let rty = match ty.as_str() {
            "int" => "std::os::raw::c_int",
            "float" => "f32",
            "char" => "std::os::raw::c_char",
            t => t,
        };
        let symbolic = nc.split(|ch: char| !(ch.is_alphanumeric() || ch == '_')).any(|w| vars.contains(&w));
        if symbolic {
            let _ = writeln!(c, "    writeln!(out, \"PTR {name} {ty} {{}} {nr} @{nc}\", std::mem::size_of::<{rty}>())?;");
        } else {
            // A number, or MuJoCo's constants: as the compiler counts it.
            let expr: String = nc
                .split_inclusive(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                .map(|t| {
                    let (w, sep) = t.split_at(t.find(|ch: char| !(ch.is_alphanumeric() || ch == '_')).unwrap_or(t.len()));
                    let w = if w.starts_with(|ch: char| ch.is_ascii_alphabetic()) { format!("({w} as i64)") } else { w.to_string() };
                    w + sep
                })
                .collect();
            let _ = writeln!(c, "    writeln!(out, \"PTR {name} {ty} {{}} {nr} {{}}\", std::mem::size_of::<{rty}>(), {expr})?;");
        }
    }
    c += "    Ok(())\n}\n";
    c
}
