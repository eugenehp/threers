# vendor/

Local copies of upstream crates, used through the workspace's
`[patch.crates-io]`. Not published: a crate depending on threers from
crates.io builds against the released versions.

## wgpu-core, wgpu-hal (30.0.1)

As released, plus one change behind four features, none on by default:

- **`msl-record`**: when `WGPU_MSL_RECORD` names a file, every WGSL module's
  entry points and the MSL naga writes for every Metal pipeline stage are
  appended to it, with what the backend needs beside the MSL (work group
  sizes, the bindings whose sizes a shader reads). The MSL is written for
  language version 3.1 (`WGPU_MSL_RECORD_VERSION` changes it), the newest
  iOS 17 compiles.
- **`msl-replay`**: no shader is parsed, validated or translated. wgpu-core
  hashes a WGSL source and treats the module as a passthrough module with
  the recorded entry points; the Metal backend looks each pipeline stage up
  in a recording installed with `wgpu_hal::recorded::install` and compiles
  its MSL. naga's WGSL front end, validator and MSL back end drop out of the
  binary (about 0.67 MB of an iPhone app). A stage that was not recorded
  fails to build, logging its key. The device makes neither of wgpu's own
  compute passes (indirect-call validation and timestamp normalisation),
  whose shaders are WGSL.

A stage's key hashes everything its MSL depends on: the WGSL source, the
entry point and stage, the vertex buffer layouts (the Metal backend pulls
vertices in the shader), the pipeline layout's binding slots and array
lengths, the primitive class, the pipeline constants and the runtime checks.

The change is in `wgpu-hal/src/recorded.rs` (new), `wgpu-hal/src/lib.rs`
(`ShaderInput::Recorded`, `NagaShader::source_hash`),
`wgpu-hal/src/metal/{device,mod}.rs`, `wgpu-hal/src/gles/{device,mod}.rs`
(`Reflected`, `gl_stage_key`, `ShaderModuleSource::Recorded`, `DeferredLink`),
`wgpu-hal/src/gles/{command,queue}.rs` (`FirstInstance`), one match arm
in each other backend, `wgpu-core/src/pipeline.rs` (`ShaderModule::source_hash`)
and `wgpu-core/src/device/resource.rs` (`create_recorded_shader_module`,
`create_replayed_shader_module`), with the two internal passes switched off in
`msl-replay`.

threers-ios's `precompiled-shaders` and `record-shaders` features turn them
on, and pack recordings small (`threers_ios::shaders`).

The same for WebGL2's GLSL, behind two more features, neither on by default:

- **`glsl-record`**: every WGSL module's entry points and, for every GL
  pipeline stage, the GLSL naga writes and what the GL backend takes from
  naga's reflection (each uniform block's and texture's slot, sampler
  pairs, attribute locations) are kept in memory; `recorded::take_recording`
  hands them over (threers' `glslTakeRecording`). A module that goes into a
  pipeline with an implicit layout is marked, and a replay leaves it to
  naga.
- **`glsl-replay`**: naga stays. wgpu-core hashes each WGSL source a GL
  device is given; one the installed recording holds is made as a
  passthrough module, unparsed, and the GL backend compiles each stage's
  recorded GLSL. A stage the recording lacks has its WGSL parsed and
  translated then, as without a recording.
  A GL program made only of recorded stages is compiled and linked
  without waiting: its link status, uniform-block bindings and the
  `first_instance` uniform are looked up at its first use in the queue
  (`PipelineInner::finish_link`; draws carry the pipeline, `FirstInstance`,
  instead of a location), so the browser can compile programs in parallel.
  `gles::Device::finish_compiled_links` finishes those the browser has
  compiled (`KHR_parallel_shader_compile`) and counts the rest, without
  waiting, for a page to poll (threers' `glslPendingCompiles`).

A GL stage's key hashes the WGSL source, the entry point and stage, the GLSL
version and writer flags (which follow the context's capabilities), the
pipeline layout's binding slots, the pipeline constants, the multiview count,
workgroup zeroing and the bounds-check policy. Stages with immediates are not
recorded. threers' `glsl-record` and `glsl-replay` features, through
`web/build.sh` (GLSL_RECORD=1, GLSL=1), turn them on; docs/web.md.

To move to a newer wgpu: copy the new release's `wgpu-core` and `wgpu-hal`
from the registry here and carry the change over; `diff -r` against the
registry's 30.0.1 shows it.
