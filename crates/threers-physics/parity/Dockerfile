# The parity harness's reference side: MuJoCo built on Linux with GCC, as
# the goldens were made (the port follows libstdc++'s hash order and
# glibc's libm), with `-ffp-contract=off` so no multiply-add is fused.
#
#   docker build -t threers-parity -f crates/threers-physics/parity/Dockerfile crates/threers-physics
#   docker run --rm -v "$PWD":/threers threers-parity reference   # rewrite goldens
#   docker run --rm -v "$PWD":/threers threers-parity test        # the parity tests
#
# The image holds MuJoCo (at MUJOCO_COMMIT) and the reference tool
# (`crates/threers-physics/mujoco-ref`), which links it through bindgen;
# the build context is `crates/threers-physics`.
FROM ubuntu:24.04

RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      build-essential cmake ninja-build git curl ca-certificates pkg-config python3 libclang-dev clang \
      libgl1-mesa-dev libx11-dev libxrandr-dev libxinerama-dev libxcursor-dev libxi-dev \
    && rm -rf /var/lib/apt/lists/*
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
ENV PATH=/root/.cargo/bin:$PATH

# MuJoCo's upstream `main`, pinned.
ARG MUJOCO_COMMIT=ee15d981329115844caa310f4b0d531ea2b63f5c
RUN git clone https://github.com/google-deepmind/mujoco /mujoco \
    && git -C /mujoco checkout "$MUJOCO_COMMIT"
RUN cmake -G Ninja -S /mujoco -B /mujoco/build -DCMAKE_BUILD_TYPE=Release \
      -DCMAKE_C_FLAGS=-ffp-contract=off -DCMAKE_CXX_FLAGS=-ffp-contract=off \
      -DMUJOCO_BUILD_EXAMPLES=OFF -DMUJOCO_BUILD_SIMULATE=OFF -DMUJOCO_BUILD_STUDIO=OFF \
      -DMUJOCO_BUILD_TESTS=OFF -DMUJOCO_TEST_PYTHON_UTIL=OFF \
    && ninja -C /mujoco/build mujoco \
    && for p in elasticity actuator sensor sdf_plugin; do ninja -C /mujoco/build "$p" || true; done

ENV MUJOCO_SRC=/mujoco \
    MUJOCO_LIB=/mujoco/build/lib \
    MUJOCO_PLUGIN_DIR=/mujoco/build/lib/mujoco_plugin \
    CARGO_TARGET_DIR=/target

# The reference tool, built against that MuJoCo.
COPY mujoco-ref /tools/mujoco-ref
RUN cargo build --release --manifest-path /tools/mujoco-ref/Cargo.toml \
    && cp /target/release/mjref /target/release/mjb-layout /usr/local/bin/

COPY parity/entrypoint.sh /usr/local/bin/parity
WORKDIR /threers
ENTRYPOINT ["parity"]
CMD ["test"]
