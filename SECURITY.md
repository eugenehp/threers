# Security policy

## Supported versions

threers is before 1.0. Only the latest release of each crate and package gets
security fixes, along with `main`. A fix goes into a new patch release, not a
backport.

| Version | Supported |
|---|---|
| latest 0.1.x | yes |
| anything older | no |

## Reporting a vulnerability

Don't report a security bug in a public issue, pull request or discussion.

Report it privately through
[GitHub's security advisories](https://github.com/eugenehp/threers/security/advisories/new).
Include:

- the crate or package and its version, or the commit you tested;
- the target: native, wasm in a browser, Node, or Python;
- a reproducer, preferably the smallest input file or program that triggers
  the bug;
- what happens, such as a panic, an abort, an out-of-bounds read, unbounded
  memory or a hang, and what an attacker could gain from it;
- a fix, if you have one. You can attach it to the advisory.

You'll get an acknowledgement, and we'll work with you on a fix and a
disclosure date. Once the fix is released, we'll publish the advisory. If you
want credit, you'll be named in a `Reported-by:` trailer and in the advisory.
Please keep the details private until then. If a fix is taking longer than 90
days, we'll agree a new date with you rather than leave the issue open
indefinitely.

## What counts

threers reads a lot of files that its users didn't write. A bug that lets such
input do any of the following is a security bug:

- **Memory safety.** Any undefined behaviour reachable from safe code,
  including through `unsafe` blocks, the C libraries (`threers-fluid2d`,
  `threers-fluid-ios`) and the Python and Node bindings.
- **Crashes from untrusted input.** These include panics, aborts and failed
  allocations in:
  - the video and image decoders (`threers-codec`, EXR, HDR, KTX2);
  - the model and scene loaders (glTF, USD, FBX, Collada, Alembic, Draco, OBJ,
    PLY, STL, DXF, VDB, splats);
  - fonts, PDF and SVG;
  - the robot and physics formats (MJCF, URDF, MuJoCo's binary model);
  - the OpenSCAD front end.

  In wasm, a panic or a failed allocation takes down the whole page, so it's
  in scope even where a native build would recover.
- **Resource exhaustion.** A small input that makes the code allocate or loop
  far beyond its size, such as a decompression bomb in `deflate` or `lz4`, or
  a header declaring a huge image.
- **File access outside the asset's directory.** Loaders that resolve other
  files (MJCF `<include>`, URDF `package://` paths, USD references, texture
  and mesh paths) must not read files the caller didn't intend.
- **The network and scripting layers.** This covers packets that crash or
  desync `threers-net`, and Rhai scripts in `threers-ecs` (`script` feature)
  that escape what the host registered for them.

Out of scope:

- bugs in upstream crates. Report those upstream. If our patched copy in
  `vendor/` adds the bug, report it here;
- a shader, script or plugin the application chose to run doing what it was
  written to do, such as a custom WGSL shader that hangs the GPU;
- the examples and demo apps, unless the bug is in library code they call.

## For contributors

A decoder or parser of untrusted input should be fuzzed before it's merged.
Include spliced and truncated streams, and run it inside real wasm, where a
panic aborts the page. Fixes for security bugs follow
[CONTRIBUTING.md](CONTRIBUTING.md) like any other change, but the reproducer
and the commit message wait for the advisory to be published.
