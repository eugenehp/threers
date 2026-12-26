//! Shaders recorded once and replayed without naga: Metal's MSL, and the
//! GLSL of WebGL2.
//!
//! Not part of wgpu: a local change carried in threers' `vendor/` copy.
//!
//! A build with `msl-record` runs as usual, and when `WGPU_MSL_RECORD` names
//! a file it appends to that file every shader module's entry points and the
//! MSL that naga writes for every pipeline stage, with what the Metal
//! backend needs alongside it (work group sizes, the bindings whose sizes a
//! shader reads). A build with `msl-replay` never parses or translates a
//! shader: wgpu-core hands the backend the hash of a WGSL source, and the
//! backend looks the stage up in a recording [`install`]ed at startup. A
//! stage that was not recorded fails to build, as a shader with an error
//! would.
//!
//! A stage's key hashes everything naga's MSL depends on: the WGSL source,
//! the entry point, the vertex buffer layouts (Metal pulls vertices in the
//! shader), the pipeline layout's binding slots, the primitive class, the
//! pipeline constants and the runtime checks. The MSL is recorded for
//! language version 3.1 (`WGPU_MSL_RECORD_VERSION=major.minor` changes it),
//! the newest that iOS 17 compiles, so one recording serves every device.
//!
//! The GL backend's counterpart is for WebGL2, where naga's WGSL parser is
//! most of the cost of making a pipeline. A build with `glsl-record` keeps
//! in memory every module's entry points and, for every GL pipeline stage,
//! the GLSL naga writes and what the backend reads from naga's reflection
//! (each uniform block's and texture's slot, which sampler goes with which
//! texture, attribute locations); [`take_recording`] hands them over. A
//! build with `glsl-replay` keeps naga: wgpu-core passes a WGSL module whose
//! hash the [`install`]ed recording holds on to the GL backend unparsed,
//! and the backend compiles each stage's recorded GLSL. A stage the
//! recording lacks (another pipeline layout, other constants, a browser
//! whose GL reports other capabilities) is parsed and translated then, as
//! without a recording. Its key hashes the WGSL source, the entry point and
//! stage, the GLSL version and writer flags, the layout's binding slots, the
//! pipeline constants, the multiview count and the bounds-check policy.
//! Stages with immediates are not recorded. A module that met an implicit
//! pipeline layout is dropped from the recording, as wgpu-core cannot derive
//! a layout from a module it did not parse.

use alloc::{string::String, vec::Vec};

/// 64-bit FNV-1a: the same on every machine and every run.
pub fn hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// A shader module's entry point.
#[derive(Clone, Debug)]
pub struct EntryPoint {
    pub name: String,
    /// 0 vertex, 1 fragment, 2 compute, 3 task, 4 mesh.
    pub stage: u8,
    pub workgroup_size: [u32; 3],
}

/// A pipeline stage, as the Metal backend builds it.
#[derive(Clone, Debug)]
pub struct Stage {
    /// The entry point's name in the MSL.
    pub function: String,
    pub workgroup_size: [u32; 3],
    pub workgroup_memory_sizes: Vec<u32>,
    /// (group, binding, array index) of each buffer whose size the shader
    /// reads.
    pub sized_bindings: Vec<(u32, u32, u32)>,
    pub immutable_buffer_mask: u64,
    pub msl: String,
}

/// The GL slot class of a binding (the GL backend's `BindingRegister`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlRegister {
    UniformBuffers = 0,
    StorageBuffers = 1,
    Textures = 2,
    Images = 3,
}

impl GlRegister {
    #[cfg(any(feature = "msl-replay", feature = "glsl-replay"))]
    fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            0 => Self::UniformBuffers,
            1 => Self::StorageBuffers,
            2 => Self::Textures,
            3 => Self::Images,
            _ => return None,
        })
    }
}

/// A GL pipeline stage: the GLSL, and what the backend took from naga's
/// reflection of it, with the pipeline layout's slots already applied.
#[derive(Clone, Debug, Default)]
pub struct GlStage {
    pub glsl: String,
    /// GLSL name, slot class and slot of each uniform block and texture.
    pub bindings: Vec<(String, GlRegister, u8)>,
    /// (texture slot, sampler slot) pairs.
    pub samplers: Vec<(u8, u8)>,
    /// GLSL name and location of each vertex input or fragment output.
    pub varyings: Vec<(String, u32)>,
    pub clip_distance_count: u32,
}

const MODULE: u8 = b'M';
const STAGE: u8 = b'S';
// unused by a build with only the MSL features
#[allow(dead_code)]
const GL_STAGE: u8 = b'G';
#[allow(dead_code)]
const IMPLICIT: u8 = b'U';

#[cfg(any(feature = "msl-record", feature = "glsl-record"))]
mod record {
    use super::*;
    #[cfg(feature = "msl-record")]
    use std::io::Write as _;

    fn put_u32(out: &mut Vec<u8>, v: u32) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    fn put_str(out: &mut Vec<u8>, s: &str) {
        put_u32(out, s.len() as u32);
        out.extend_from_slice(s.as_bytes());
    }

    #[cfg(feature = "msl-record")]
    fn append_file(bytes: &[u8]) {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let Some(path) = std::env::var_os("WGPU_MSL_RECORD") else {
            return;
        };
        let _held = LOCK.lock();
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path);
        match file.and_then(|mut f| f.write_all(bytes)) {
            Ok(()) => {}
            Err(e) => log::error!("WGPU_MSL_RECORD: {e}"),
        }
    }

    /// The GLSL recording, in memory (a browser has no file to append to),
    /// and the records already in it, by tag and key, so a module made by
    /// every renderer is kept once.
    #[cfg(feature = "glsl-record")]
    struct Memory {
        bytes: Vec<u8>,
        seen: std::collections::HashSet<(u8, u64)>,
    }
    #[cfg(feature = "glsl-record")]
    static MEMORY: std::sync::Mutex<Option<Memory>> = std::sync::Mutex::new(None);

    #[cfg(feature = "glsl-record")]
    fn append_memory(tag: u8, key: u64, bytes: &[u8]) {
        let mut held = MEMORY.lock().unwrap_or_else(|e| e.into_inner());
        let memory = held.get_or_insert_with(|| Memory {
            bytes: Vec::new(),
            seen: Default::default(),
        });
        if memory.seen.insert((tag, key)) {
            memory.bytes.extend_from_slice(bytes);
        }
    }

    /// The GLSL recorded since the last call (module entry points, GL
    /// stages, modules met with implicit layouts), ready for [`install`] or
    /// to be appended to an earlier recording. Each record is kept once per
    /// process, so a second call returns only what is new.
    ///
    /// [`install`]: super::install
    #[cfg(feature = "glsl-record")]
    pub fn take_recording() -> Vec<u8> {
        let mut held = MEMORY.lock().unwrap_or_else(|e| e.into_inner());
        held.as_mut()
            .map(|m| core::mem::take(&mut m.bytes))
            .unwrap_or_default()
    }

    #[cfg_attr(not(feature = "glsl-record"), allow(unused_variables))]
    fn append(tag: u8, key: u64, bytes: &[u8]) {
        #[cfg(feature = "msl-record")]
        append_file(bytes);
        #[cfg(feature = "glsl-record")]
        if tag != STAGE {
            append_memory(tag, key, bytes);
        }
    }

    /// The MSL language version recordings are written for.
    #[cfg(feature = "msl-record")]
    pub fn version() -> (u8, u8) {
        std::env::var("WGPU_MSL_RECORD_VERSION")
            .ok()
            .and_then(|v| {
                let (a, b) = v.split_once('.')?;
                Some((a.parse().ok()?, b.parse().ok()?))
            })
            .unwrap_or((3, 1))
    }

    pub fn module(source_hash: u64, entry_points: &[EntryPoint]) {
        let mut out = vec![MODULE];
        out.extend_from_slice(&source_hash.to_le_bytes());
        put_u32(&mut out, entry_points.len() as u32);
        for ep in entry_points {
            put_str(&mut out, &ep.name);
            out.push(ep.stage);
            for v in ep.workgroup_size {
                put_u32(&mut out, v);
            }
        }
        append(MODULE, source_hash, &out);
    }

    #[cfg(feature = "msl-record")]
    pub fn stage(key: u64, stage: &Stage) {
        let mut out = vec![STAGE];
        out.extend_from_slice(&key.to_le_bytes());
        put_str(&mut out, &stage.function);
        for v in stage.workgroup_size {
            put_u32(&mut out, v);
        }
        put_u32(&mut out, stage.workgroup_memory_sizes.len() as u32);
        for &v in &stage.workgroup_memory_sizes {
            put_u32(&mut out, v);
        }
        put_u32(&mut out, stage.sized_bindings.len() as u32);
        for &(g, b, i) in &stage.sized_bindings {
            put_u32(&mut out, g);
            put_u32(&mut out, b);
            put_u32(&mut out, i);
        }
        out.extend_from_slice(&stage.immutable_buffer_mask.to_le_bytes());
        put_str(&mut out, &stage.msl);
        append(STAGE, key, &out);
    }

    #[cfg(feature = "glsl-record")]
    pub fn gl_stage(key: u64, stage: &GlStage) {
        let mut out = vec![GL_STAGE];
        out.extend_from_slice(&key.to_le_bytes());
        put_str(&mut out, &stage.glsl);
        put_u32(&mut out, stage.bindings.len() as u32);
        for (name, register, slot) in &stage.bindings {
            put_str(&mut out, name);
            out.push(*register as u8);
            out.push(*slot);
        }
        put_u32(&mut out, stage.samplers.len() as u32);
        for &(texture, sampler) in &stage.samplers {
            out.push(texture);
            out.push(sampler);
        }
        put_u32(&mut out, stage.varyings.len() as u32);
        for (name, location) in &stage.varyings {
            put_str(&mut out, name);
            put_u32(&mut out, *location);
        }
        put_u32(&mut out, stage.clip_distance_count);
        append(GL_STAGE, key, &out);
    }

    /// The module with this source hash went into a pipeline with an
    /// implicit layout, which needs the parsed module: a replay parses it.
    #[cfg(feature = "glsl-record")]
    pub fn implicit(source_hash: u64) {
        let mut out = vec![IMPLICIT];
        out.extend_from_slice(&source_hash.to_le_bytes());
        append(IMPLICIT, source_hash, &out);
    }
}
#[cfg(any(feature = "msl-record", feature = "glsl-record"))]
pub use record::module as record_module;
#[cfg(feature = "glsl-record")]
pub use record::{gl_stage as record_gl_stage, implicit as record_implicit, take_recording};
#[cfg(feature = "msl-record")]
pub use record::{stage as record_stage, version as record_version};

#[cfg(any(feature = "msl-replay", feature = "glsl-replay"))]
mod replay {
    use super::*;
    use std::{collections::HashMap, sync::OnceLock};

    struct Tables {
        modules: HashMap<u64, Vec<EntryPoint>>,
        stages: HashMap<u64, Stage>,
        gl_stages: HashMap<u64, GlStage>,
    }
    static TABLES: OnceLock<Tables> = OnceLock::new();

    struct Reader<'a>(&'a [u8]);
    impl<'a> Reader<'a> {
        fn take(&mut self, n: usize) -> Option<&'a [u8]> {
            if self.0.len() < n {
                return None;
            }
            let (a, b) = self.0.split_at(n);
            self.0 = b;
            Some(a)
        }
        fn u8(&mut self) -> Option<u8> {
            Some(self.take(1)?[0])
        }
        fn u32(&mut self) -> Option<u32> {
            Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
        }
        fn u64(&mut self) -> Option<u64> {
            Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
        }
        fn string(&mut self) -> Option<String> {
            let n = self.u32()? as usize;
            String::from_utf8(self.take(n)?.to_vec()).ok()
        }
        fn u32s<const N: usize>(&mut self) -> Option<[u32; N]> {
            let mut a = [0; N];
            for v in &mut a {
                *v = self.u32()?;
            }
            Some(a)
        }
    }

    fn parse(bytes: &[u8]) -> Option<Tables> {
        let mut r = Reader(bytes);
        let mut t = Tables {
            modules: HashMap::new(),
            stages: HashMap::new(),
            gl_stages: HashMap::new(),
        };
        let mut implicit = std::collections::HashSet::new();
        while !r.0.is_empty() {
            match r.u8()? {
                MODULE => {
                    let hash = r.u64()?;
                    let n = r.u32()?;
                    let mut eps = Vec::new();
                    for _ in 0..n {
                        eps.push(EntryPoint {
                            name: r.string()?,
                            stage: r.u8()?,
                            workgroup_size: r.u32s()?,
                        });
                    }
                    t.modules.insert(hash, eps);
                }
                STAGE => {
                    let key = r.u64()?;
                    let function = r.string()?;
                    let workgroup_size = r.u32s()?;
                    let n = r.u32()?;
                    let workgroup_memory_sizes = (0..n).map(|_| r.u32()).collect::<Option<_>>()?;
                    let n = r.u32()?;
                    let sized_bindings = (0..n)
                        .map(|_| Some((r.u32()?, r.u32()?, r.u32()?)))
                        .collect::<Option<_>>()?;
                    let immutable_buffer_mask = r.u64()?;
                    let msl = r.string()?;
                    t.stages.insert(
                        key,
                        Stage {
                            function,
                            workgroup_size,
                            workgroup_memory_sizes,
                            sized_bindings,
                            immutable_buffer_mask,
                            msl,
                        },
                    );
                }
                GL_STAGE => {
                    let key = r.u64()?;
                    let glsl = r.string()?;
                    let n = r.u32()?;
                    let bindings = (0..n)
                        .map(|_| Some((r.string()?, GlRegister::from_u8(r.u8()?)?, r.u8()?)))
                        .collect::<Option<_>>()?;
                    let n = r.u32()?;
                    let samplers = (0..n)
                        .map(|_| Some((r.u8()?, r.u8()?)))
                        .collect::<Option<_>>()?;
                    let n = r.u32()?;
                    let varyings = (0..n)
                        .map(|_| Some((r.string()?, r.u32()?)))
                        .collect::<Option<_>>()?;
                    let clip_distance_count = r.u32()?;
                    t.gl_stages.insert(
                        key,
                        GlStage {
                            glsl,
                            bindings,
                            samplers,
                            varyings,
                            clip_distance_count,
                        },
                    );
                }
                IMPLICIT => {
                    implicit.insert(r.u64()?);
                }
                _ => return None,
            }
        }
        // recordings are concatenated, so a module may be marked in one
        // and recorded in another
        t.modules.retain(|hash, _| !implicit.contains(hash));
        Some(t)
    }

    /// Takes a recording (the `WGPU_MSL_RECORD` file's bytes, or GLSL
    /// recordings from [`take_recording`] concatenated) for every device
    /// made afterwards. Returns the number of pipeline stages in it. Once
    /// per process: a second call is an error.
    ///
    /// [`take_recording`]: super::take_recording
    pub fn install(bytes: &[u8]) -> Result<usize, &'static str> {
        let tables = parse(bytes).ok_or("not a shader recording")?;
        let n = tables.stages.len() + tables.gl_stages.len();
        TABLES
            .set(tables)
            .map_err(|_| "a recording is already installed")?;
        Ok(n)
    }

    pub fn module(source_hash: u64) -> Option<&'static [EntryPoint]> {
        TABLES.get()?.modules.get(&source_hash).map(Vec::as_slice)
    }

    pub fn stage(key: u64) -> Option<&'static Stage> {
        TABLES.get()?.stages.get(&key)
    }

    pub fn gl_stage(key: u64) -> Option<&'static GlStage> {
        TABLES.get()?.gl_stages.get(&key)
    }
}
#[cfg(any(feature = "msl-replay", feature = "glsl-replay"))]
pub use replay::{gl_stage, install, module, stage};
