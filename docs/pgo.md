# PGO builds

`tools/build_pgo.py` builds one binary with profile-guided optimization: it builds an instrumented copy
(`-C profile-generate`), runs a workload on it, merges the profile with `llvm-profdata`, and builds again with
`-C profile-use`. It builds in `[profile.ship]` by default: `release` with fat LTO. Nothing else selects that
profile, so `dev`, `fast`, `release`, CI and parity builds don't change.

## Where things live

- `tools/build_pgo.py`: the driver (`run`, or the stages `build-gen`, `train`, `build-use`), tested by
  `tests/test_build_pgo.py`.
- `[profile.ship]` in `Cargo.toml`.
- `crates/sunrise-level/examples/pgo_workload.rs`: a workload that needs no prepared game files, the driver's
  default target. Its parts (`--list`): `noise` (worldgen noise, density, biome zoom, `jmath`), `paletted`
  (paletted containers, their wire form, chunk section writes), `light` (sky and block light over 3x3 chunks,
  then relighting), `nbt_region` (chunk NBT, zlib and LZ4, region file sectors), `protocol` (packet framing,
  compression, AES-CFB8) and `collision` (collider sweeps, step heights, voxel shapes). `--mode bench --json`
  times them and prints a checksum per part, the same on every build that computes the same results.

## Prerequisites

`rustup component add llvm-tools`. The driver uses the `llvm-profdata` of the rustc that builds, never a system
LLVM: profiles only read in the LLVM version that wrote them. Client training on a machine without a display
needs `Xvfb` and a Vulkan driver (Mesa's lavapipe on Linux).

## Training the real programs

A profile only helps the code its workload ran, and code it never ran is laid out as cold. Train each shipped
program on what players run, with the tools that already drive them. Build the uninstrumented helpers
(`sunrise-server`, `sunrise-bots`, `sunrise-prepare`) first with `cargo build --release`.

The dedicated server (the release's `sunrise-engine`), trained by `tools/server_bench.py` with bots walking and
exploring (`sunrise-server` prepares the server's game files with `sunrise-prepare`, and the bench asks for Java):

```sh
python3 tools/build_pgo.py run -p sunrise-game --bin sunrise-client --no-default-features \
  --install-as sunrise-engine \
  --companion target/release/sunrise-server --companion target/release/sunrise-bots \
  --companion target/release/sunrise-prepare \
  --train-cmd 'env SUNRISE_BENCH_BIN={bin_dir} python3 tools/server_bench.py --servers sunrise --bots 10 --behaviour walk,explore --warmup 30 --seconds 90 --out {work_dir}/train.json' \
  --profdata-out .local/pgo/out/sunrise-engine.profdata --check-cpu-baseline -o .local/pgo/out/sunrise-engine
```

The game (`sunrise-official`, which the release ships as `sunrise-client`), trained by `tools/perf_bench.py`
creating a world and flying through it, on its own Xvfb display. The first command puts the built-in mods'
packages beside the binary, as the release package does. The game is built in `release` here: an instrumented
fat-LTO link of the whole game needs more memory than a 12 GiB machine has. `perf_bench.py` keeps its report in
`benchmarks/perf/pgo-train-rd8.json`: a training run, not a result to commit.

```sh
python3 tools/build_pgo.py run -p sunrise-official --bin sunrise-official --profile release \
  --install-as sunrise-client --xvfb --resources .local/sunrise-client/26.3 \
  --train-cmd 'cargo run --locked -p xtask -- stage-builtins client {bin_dir}' \
  --train-cmd 'python3 tools/perf_bench.py --game sunrise --build {bin_dir} --resources {resources} --offscreen --distances 8 --repeats 1 --seconds 15 --label pgo-train' \
  --check-cpu-baseline -o .local/pgo/out/sunrise-official
```

`--train-cmd` placeholders: `{bin}` (the instrumented binary), `{bin_dir}` (its folder, with the `--install-as`
names and `--companion` programs beside it, for tools that find programs by name), `{work_dir}` (a scratch
folder; the commands run from the checkout's root) and `{resources}` (`--resources`). Every command must name `{bin}` or
`{bin_dir}`, and the run fails if the workload wrote no profile, so a workload that never started the binary is
caught. Each command runs as one process tree under `--train-timeout`, killed whole on timeout or Ctrl-C.

To compare the result with a stock build, put each build's programs in a folder of their own and use the same
tools: `tools/perf_bench.py --compare BEFORE AFTER` for the game, `tools/server_bench.py` with
`SUNRISE_BENCH_BIN` pointing at each folder in turn for the server.

## Stages on their own

`build-gen -o BIN`, `train --binary BIN --profdata P` and `build-use --profdata P -o OUT` split `run`, for
training on another machine of the same target. `build-gen` writes `BIN.json` beside the binary: the rustc, LLVM,
profile, target triple, package, binary and features it was built with. `train` takes the target from that record
and writes it again beside the profile, as `P.json`; `build-use` refuses a profile whose record differs from its
own settings, so the instrumented and the optimized build always agree. Train on each target triple: training
runs the binary, so `run` and `train` refuse a target other than the host's.

## What the driver guarantees

- **One flag set.** The driver passes every compiler flag in `CARGO_ENCODED_RUSTFLAGS`, which overrides
  `RUSTFLAGS` and the `rustflags` of every Cargo config, and refuses to start when `RUSTFLAGS`,
  `CARGO_ENCODED_RUSTFLAGS`, `CARGO_BUILD_RUSTFLAGS`, `CARGO_TARGET_<triple>_RUSTFLAGS`, `CARGO_BUILD_TARGET`
  or any `CARGO_PROFILE_*` is set. Extra flags go in `--rustflag`, one flag each (the Windows release's
  `--rustflag=-Ctarget-feature=+crt-static`); paths with spaces stay one flag.
- **Only the target is instrumented.** `--target` is always passed (the host's by default), so Cargo builds
  build scripts and proc macros without the PGO flags.
- **Unwinding.** `panic = "unwind"` is pinned with `--config`, which wins over every other setting: native mods
  unwind across the mod boundary.
- **No compiler cache.** `RUSTC_WRAPPER` is emptied: sccache keys on the flags, not on the profile file
  `-C profile-use` reads. For the same reason the profile is used from a path named after its content.
- **Bit-exact floats.** `--target-cpu` on x86 adds `-Ctarget-feature=-fma` unless `--allow-fma`: a fused
  multiply-add rounds once where Java rounds twice.
- **CPU baseline.** `--check-cpu-baseline` runs `tools/check_cpu_baseline.py` on the file published at `--output`.
- **Isolation.** Each invocation works in its own folder under `--work-dir/runs` (default `.local/pgo`), removed
  when it ends, however it ends. The training gets fresh game folders from `lab.game_env`, never the caller's
  display (`--xvfb` gives it one of its own through `tools/ci/with_xvfb.py`), and profiles land in that folder
  only. Outputs are published by renaming a finished copy, after the stage that makes them succeeded.
