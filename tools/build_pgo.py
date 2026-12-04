#!/usr/bin/env python3
"""Profile-guided (PGO) builds of one Sunrise binary: instrument, train on a real workload, rebuild with the profile.

    python3 tools/build_pgo.py run -p PACKAGE --bin BIN --train-cmd 'COMMAND RUNNING {bin}' -o OUTPUT

Stages: `build-gen` (-C profile-generate), `train` (run the workload, merge with llvm-profdata), `build-use`
(-C profile-use); `run` does all three. The recipes for the game and the dedicated server: docs/pgo.md.
"""

from __future__ import annotations

import argparse
import dataclasses
import hashlib
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Sequence

ROOT = Path(__file__).resolve().parents[1]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from tools import lab, process_tree  # noqa: E402

DEFAULT_WORK_DIR = ROOT / ".local" / "pgo"
DEFAULT_PROFILE = "ship"
DEFAULT_TRAIN_TIMEOUT = 1800.0
# The resource-free example trains itself when no --train-cmd is given (crates/sunrise-level/examples/pgo_workload.rs).
WORKLOAD_PACKAGE, WORKLOAD_EXAMPLE = "sunrise-level", "pgo_workload"
WORKLOAD_TRAIN_CMD = "{bin} --mode train"
PLACEHOLDERS = ("bin", "bin_dir", "work_dir", "resources")
# Inherited settings that would change the flags or the profile Cargo builds with, behind the driver's back.
REFUSED_ENV = re.compile(r"^(RUSTFLAGS|CARGO_ENCODED_RUSTFLAGS|CARGO_BUILD_RUSTFLAGS|CARGO_TARGET_\w+_RUSTFLAGS"
                         r"|CARGO_PROFILE_\w+|CARGO_BUILD_TARGET)$")
# The display the training must never inherit: --xvfb gives it its own.
DISPLAY_ENV = ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "XAUTHORITY")
# Codegen options the driver owns: --rustflag may not set them.
OWNED_OPTIONS = ("profile-generate", "profile-use", "panic", "target-cpu")


class PgoError(Exception):
    """A refused combination or a failed stage, reported as one line."""


@dataclasses.dataclass(frozen=True)
class Toolchain:
    """The rustc Cargo builds with, and the llvm-profdata of the same LLVM (rustup's llvm-tools component)."""

    rustc_version: str  # `rustc -vV` first line, commit included
    llvm_version: str
    host: str
    profdata: Path
    objdump: Path | None


@dataclasses.dataclass(frozen=True)
class Target:
    """One Cargo binary or example, its profile, features and target triple (always passed as --target, so the
    PGO flags reach only that triple's artifacts, never build scripts or proc macros, which Cargo builds for the
    host without RUSTFLAGS when --target is given)."""

    package: str
    bin_name: str | None
    example_name: str | None
    profile: str
    triple: str
    features: str | None = None
    no_default_features: bool = False

    @property
    def artifact(self) -> str:
        return self.example_name or self.bin_name or self.package

    def provenance(self, toolchain: Toolchain) -> dict:
        """What a profile must match to be used: a profile of another rustc, profile or target is refused."""
        return {"rustc": toolchain.rustc_version, "llvm": toolchain.llvm_version, "profile": self.profile,
                "target": self.triple, "package": self.package, "bin": self.bin_name, "example": self.example_name,
                "features": self.features, "no_default_features": self.no_default_features}


def find_toolchain(env: dict[str, str], explicit_profdata: str | None = None) -> Toolchain:
    """The rustc `cargo` runs here and its own LLVM tools. llvm-profdata reads only the profile format of its LLVM
    major, so a system LLVM is never picked: rustup's llvm-tools first, an explicit path only if its major matches."""
    rustc = env.get("RUSTC", "rustc")
    try:
        verbose = subprocess.run([rustc, "-vV"], capture_output=True, text=True, check=True, cwd=ROOT, env=env).stdout
        sysroot = subprocess.run([rustc, "--print", "sysroot"], capture_output=True, text=True, check=True,
                                 cwd=ROOT, env=env).stdout.strip()
    except (OSError, subprocess.CalledProcessError) as error:
        raise PgoError(f"cannot run {rustc}: {error}") from error
    fields = dict(line.split(": ", 1) for line in verbose.splitlines()[1:] if ": " in line)
    host, llvm = fields.get("host"), fields.get("LLVM version")
    if not host or not llvm:
        raise PgoError(f"{rustc} -vV names no host or LLVM version")
    exe = ".exe" if os.name == "nt" else ""
    tools = Path(sysroot) / "lib" / "rustlib" / host / "bin"
    profdata = Path(explicit_profdata) if explicit_profdata else tools / f"llvm-profdata{exe}"
    if not profdata.is_file():
        raise PgoError(f"{profdata} not found: rustup component add llvm-tools")
    reported = subprocess.run([str(profdata), "--version"], capture_output=True, text=True).stdout
    found = re.search(r"LLVM version (\d+)", reported)
    if not found or found.group(1) != llvm.split(".", 1)[0]:
        raise PgoError(f"{profdata} is not LLVM {llvm.split('.', 1)[0]} (rustc's): {reported.strip()!r}")
    objdump = tools / f"llvm-objdump{exe}"
    return Toolchain(verbose.splitlines()[0], llvm, host, profdata, objdump if objdump.is_file() else None)


def check_target_installed(target: Target, env: dict[str, str]) -> None:
    """Fail before building when the target's standard library is missing."""
    rustc = env.get("RUSTC", "rustc")
    libdir = subprocess.run([rustc, "--print", "target-libdir", "--target", target.triple], capture_output=True,
                            text=True, cwd=ROOT, env=env)
    if libdir.returncode != 0 or not Path(libdir.stdout.strip()).is_dir():
        raise PgoError(f"no standard library for {target.triple}: rustup target add {target.triple}")


def cargo_env(base: dict[str, str]) -> dict[str, str]:
    """Cargo's environment, refusing what would override the driver's flags. Compiler caches are switched off:
    sccache keys on the flags, not on the .profdata file -C profile-use reads, so it would serve stale objects."""
    refused = sorted(key for key in base if REFUSED_ENV.match(key))
    if refused:
        raise PgoError(f"unset {', '.join(refused)}: the driver sets the flags and profile itself "
                       "(pass extra compiler flags with --rustflag)")
    env = dict(base)
    # Empty, not unset: an empty wrapper also overrides a build.rustc-wrapper in a Cargo config.
    env["RUSTC_WRAPPER"] = ""
    env["RUSTC_WORKSPACE_WRAPPER"] = ""
    env["CARGO_INCREMENTAL"] = "0"
    return env


def owned_flag(flag: str) -> bool:
    """Whether a --rustflag sets an option the driver owns. A bare -C is refused too: its value would be a separate
    flag the check can't see."""
    flag = flag.replace(" ", "")
    if flag in ("-C", "--codegen"):
        return True
    for prefix in ("-C", "--codegen="):
        if flag.startswith(prefix):
            return flag[len(prefix):].split("=", 1)[0] in OWNED_OPTIONS
    return False


def rustflags(stage: str, target: Target, *, profdata: Path | None, extra: Sequence[str], target_cpu: str | None,
              allow_fma: bool, profraw_default: Path) -> list[str]:
    """The one flag set the build gets, passed whole as CARGO_ENCODED_RUSTFLAGS (one flag per entry, so a path
    with spaces stays one flag). It overrides RUSTFLAGS and every rustflags of a Cargo config."""
    for flag in extra:
        if owned_flag(flag):
            raise PgoError(f"--rustflag {flag!r}: profile-generate/-use, panic and target-cpu are the driver's; "
                           "pass each flag whole, as -Cname=value")
    flags = list(extra)
    if stage == "gen":
        # The path built in is only a default: training always sets LLVM_PROFILE_FILE to its own folder.
        flags.append(f"-Cprofile-generate={profraw_default}")
    elif stage == "use":
        assert profdata is not None
        flags.append(f"-Cprofile-use={profdata}")
    if target_cpu:
        flags.append(f"-Ctarget-cpu={target_cpu}")
        # A newer CPU lets LLVM fuse a*b+c into one FMA, which rounds once and breaks bit-exact Java float maths.
        if target.triple.startswith(("x86_64", "i686", "i586")) and not allow_fma:
            flags.append("-Ctarget-feature=-fma")
    return flags


def cargo_command(target: Target) -> list[str]:
    """`cargo build` for the target. panic is pinned on the command line, which wins over Cargo.toml, CARGO_PROFILE_*
    and every Cargo config: native mods unwind across the mod boundary, so panic=abort is never built."""
    command = ["cargo", "build", "--locked", "--profile", target.profile, "--target", target.triple,
               "--config", f'profile.{target.profile}.panic="unwind"', "-p", target.package]
    if target.no_default_features:
        command.append("--no-default-features")
    if target.features:
        command += ["--features", target.features]
    command += ["--example", target.example_name] if target.example_name else ["--bin", target.artifact]
    return command


def artifact_path(target_dir: Path, target: Target) -> Path:
    folder = "debug" if target.profile in ("dev", "test") else target.profile
    path = target_dir / target.triple / folder
    if target.example_name:
        path = path / "examples"
    return path / (target.artifact + (".exe" if "windows" in target.triple else ""))


def render(command: Sequence[str]) -> str:
    return " ".join(shlex.quote(str(part)) for part in command)


def build(stage: str, target: Target, *, target_dir: Path, flags: list[str], base_env: dict[str, str],
          stage_dir: Path, dry_run: bool) -> Path:
    """Build one stage and copy its binary into this run's own folder, so a concurrent build into the same
    target folder can't swap it before it is trained or published."""
    env = cargo_env(base_env)
    env["CARGO_TARGET_DIR"] = str(target_dir)
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    command = cargo_command(target)
    print(f"[pgo:build-{stage}] {render(command)}\n  CARGO_ENCODED_RUSTFLAGS={render(flags)}\n"
          f"  CARGO_TARGET_DIR={target_dir}", flush=True)
    copy = stage_dir / artifact_path(target_dir, target).name
    if dry_run:
        return copy
    started = time.monotonic()
    if subprocess.run(command, env=env, cwd=ROOT).returncode != 0:
        raise PgoError(f"build-{stage} failed")
    print(f"[pgo:build-{stage}] built in {time.monotonic() - started:.0f} s", flush=True)
    shutil.copy2(artifact_path(target_dir, target), copy)
    return copy


def check_train_commands(templates: Sequence[str], resources: Path | None) -> None:
    """The workload contract, checked before anything is built: every command runs the binary being trained
    ({bin}, or {bin_dir} where a tool finds it by name), uses only known placeholders, and has its resources."""
    if not templates:
        raise PgoError("--train-cmd is required: a workload that runs the binary being trained ({bin} or {bin_dir})")
    for template in templates:
        names = set(re.findall(r"\{(\w+)\}", template))
        if unknown := names - set(PLACEHOLDERS):
            raise PgoError(f"--train-cmd {template!r}: unknown placeholder {{{sorted(unknown)[0]}}}")
        if not names & {"bin", "bin_dir"}:
            raise PgoError(f"--train-cmd {template!r} never runs the binary being trained: name it with {{bin}} or "
                           "{bin_dir}")
        if "resources" in names and resources is None:
            raise PgoError(f"--train-cmd {template!r} uses {{resources}}: pass --resources")
    if resources is not None and not resources.is_dir():
        raise PgoError(f"--resources {resources}: not a folder")


def expand(template: str, values: dict[str, Path | None]) -> list[str]:
    argv = []
    for token in shlex.split(template):
        for name, value in values.items():
            if value is not None:
                token = token.replace("{" + name + "}", str(value))
        argv.append(token)
    return argv


def run_bounded(argv: Sequence[str], *, env: dict[str, str], cwd: Path, timeout: float, label: str) -> None:
    """Run a command and everything it starts as one process tree, killed whole on timeout or interrupt."""
    print(f"[pgo:{label}] {render(argv)}", flush=True)
    process = process_tree.popen(list(argv), env=env, cwd=cwd)
    try:
        code = process.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        process_tree.kill(process)
        process.wait()
        raise PgoError(f"{label} timed out after {timeout:.0f} s")
    except BaseException:
        process_tree.kill(process)
        process.wait()
        raise
    finally:
        process_tree.ended(process)
    if code != 0:
        raise PgoError(f"{label} exited with {code}")


def train(instrumented: Path, *, templates: Sequence[str], run_dir: Path, toolchain: Toolchain,
          resources: Path | None, install_as: Sequence[str], companions: Sequence[Path], xvfb: bool,
          timeout: float, base_env: dict[str, str], dry_run: bool) -> Path:
    """Run the training commands against the instrumented binary and merge what it wrote into run_dir/merged.profdata.
    Only the target binary is instrumented, so every .profraw comes from it; none means the workload never ran it."""
    bin_dir, work_dir, profraw = run_dir / "bin", run_dir / "work", run_dir / "profraw"
    for folder in (bin_dir, work_dir, profraw):
        folder.mkdir(parents=True, exist_ok=True)
    binary = bin_dir / instrumented.name
    if not dry_run:
        shutil.copy2(instrumented, binary)
    for name in install_as:
        alias = bin_dir / (name + binary.suffix)
        if not dry_run:
            shutil.copy2(instrumented, alias)
    for companion in companions:
        if not dry_run:
            shutil.copy2(companion, bin_dir / companion.name)

    env = {key: value for key, value in base_env.items()
           if key not in DISPLAY_ENV and key not in ("SUNRISE_HOME", "SUNRISE_LAUNCHER_HOME", "XDG_DATA_HOME",
                                                     "XDG_CONFIG_HOME")}
    # %p: one file per process, %m: per binary signature, so parallel processes never overwrite each other.
    env = lab.game_env(env, LLVM_PROFILE_FILE=profraw / "sunrise-%p-%m.profraw")
    values = {"bin": binary, "bin_dir": bin_dir, "work_dir": work_dir, "resources": resources}
    for index, template in enumerate(templates, 1):
        argv = expand(template, values)
        if xvfb:
            argv = [sys.executable, str(ROOT / "tools" / "ci" / "with_xvfb.py"), *argv]
        if dry_run:
            print(f"[pgo:train-{index}] {render(argv)}")
            continue
        # From the checkout, so a command can name the repository's tools/ by relative path.
        run_bounded(argv, env=env, cwd=ROOT, timeout=timeout, label=f"train-{index}")

    merged = run_dir / "merged.profdata"
    raw = sorted(p for p in profraw.glob("*.profraw") if p.stat().st_size > 0)
    if dry_run:
        print(f"[pgo:merge] {toolchain.profdata} merge -o {merged} {profraw}/*.profraw")
        return merged
    if not raw:
        raise PgoError(f"the training commands wrote no profile: none of them ran {binary.name}")
    command = [str(toolchain.profdata), "merge", "-o", str(merged), *map(str, raw)]
    if subprocess.run(command).returncode != 0:
        raise PgoError("llvm-profdata merge failed")
    print(f"[pgo:merge] {len(raw)} .profraw files", flush=True)
    return merged


def publish(source: Path, destination: Path) -> Path:
    """Copy next to the destination, then rename over it, so the destination only ever holds a finished file."""
    destination = destination.resolve()
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=destination.parent, prefix=f".{destination.name}.", delete=False) as staged:
        staged_path = Path(staged.name)
    try:
        shutil.copy2(source, staged_path)
        os.replace(staged_path, destination)
    except BaseException:
        staged_path.unlink(missing_ok=True)
        raise
    return destination


def record_path(path: Path) -> Path:
    """The provenance record beside an instrumented binary or a profile."""
    return path.with_name(path.name + ".json")


def publish_with_record(source: Path, destination: Path, provenance: dict) -> None:
    """Publish a file and its provenance record: the record first, so a file is never there without its own."""
    staged = source.with_name(source.name + ".provenance.json")
    staged.write_text(json.dumps(provenance, indent=2) + "\n", encoding="utf-8")
    publish(staged, record_path(destination))
    publish(source, destination)


def keyed_profile(profdata: Path, work_dir: Path) -> Path:
    """The profile under a name of its own content. Cargo doesn't track the file -C profile-use reads, so a new
    profile at an old path would reuse the old objects; a new content is a new path, and so a new flag."""
    digest = hashlib.sha256(profdata.read_bytes()).hexdigest()[:16]
    keyed = work_dir / "profiles" / f"{digest}.profdata"
    if not keyed.exists():
        publish(profdata, keyed)
    return keyed


def read_record(path: Path, writer: str) -> dict:
    record = record_path(path)
    if not record.is_file():
        raise PgoError(f"{record} is missing: use a file written by build_pgo.py {writer}")
    return json.loads(record.read_text(encoding="utf-8"))


def check_provenance(profdata: Path, expected: dict) -> None:
    recorded = read_record(profdata, "train or run --profdata-out")
    for key in ("rustc", "llvm", "profile", "target", "package", "bin", "example", "features", "no_default_features"):
        if recorded.get(key) != expected[key]:
            raise PgoError(f"{profdata} was trained with {key} {recorded.get(key)!r}, this build uses "
                           f"{expected[key]!r}: train again with the same settings")


def check_cpu_baseline(binary: Path, toolchain: Toolchain) -> None:
    env = dict(os.environ)
    if toolchain.objdump:
        env["LLVM_OBJDUMP"] = str(toolchain.objdump)
    command = [sys.executable, str(ROOT / "tools" / "check_cpu_baseline.py"), str(binary)]
    if subprocess.run(command, env=env).returncode != 0:
        raise PgoError(f"{binary.name} uses instructions the baseline x86-64 CPU lacks")


def target_from(args: argparse.Namespace, toolchain: Toolchain) -> Target:
    if args.command == "train":
        # What was instrumented, as build-gen recorded it, not what the command line says.
        recorded = read_record(args.binary, "build-gen")
        if recorded["rustc"] != toolchain.rustc_version:
            raise PgoError(f"{args.binary} was built by {recorded['rustc']}, this is {toolchain.rustc_version}")
        return Target(recorded["package"], recorded["bin"], recorded["example"], recorded["profile"],
                      recorded["target"], recorded["features"], recorded["no_default_features"])
    example = args.example_name
    if args.bin_name is None and example is None:
        if args.package != WORKLOAD_PACKAGE:
            raise PgoError(f"-p {args.package}: name the binary with --bin or --example")
        example = WORKLOAD_EXAMPLE
    return Target(args.package, args.bin_name, example, args.profile, args.target or toolchain.host,
                  args.features, args.no_default_features)


def preflight(args: argparse.Namespace, target: Target, toolchain: Toolchain, env: dict[str, str]) -> list[str]:
    """Every refusal that needs no build, made before the first one: inherited flags, a missing standard library,
    training for another machine, a workload that wouldn't run the binary, a profile of other settings, and
    a CPU check that can't apply. Returns the training commands."""
    cargo_env(env)
    if args.command != "train":
        check_target_installed(target, env)
    templates: list[str] = []
    if args.command in ("run", "train"):
        if target.triple != toolchain.host:
            raise PgoError(f"training runs the binary here ({toolchain.host}), so it can't train {target.triple}")
        templates = list(args.train_cmd)
        if not templates and (target.package, target.example_name) == (WORKLOAD_PACKAGE, WORKLOAD_EXAMPLE):
            templates = [WORKLOAD_TRAIN_CMD]
        check_train_commands(templates, args.resources)
        for companion in args.companion:
            if not companion.is_file():
                raise PgoError(f"--companion {companion}: not a file")
        if args.xvfb and shutil.which("Xvfb") is None:
            raise PgoError("--xvfb needs Xvfb on the PATH")
    if args.command == "build-use":
        check_provenance(args.profdata, target.provenance(toolchain))
    if getattr(args, "check_cpu_baseline", False):
        if args.target_cpu:
            raise PgoError("--check-cpu-baseline checks for the baseline x86-64 CPU: drop --target-cpu")
        if not target.triple.startswith("x86_64"):
            raise PgoError(f"--check-cpu-baseline checks x86_64 binaries, not {target.triple}")
    return templates


def main(argv: Sequence[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    base_env = dict(os.environ)
    work_dir = args.work_dir.resolve()
    try:
        toolchain = find_toolchain(base_env, getattr(args, "llvm_profdata", None))
        target = target_from(args, toolchain)
        templates = preflight(args, target, toolchain, base_env)
        # This invocation's own folder: binaries, profraw, game folders. Removed however the run ends. A dry run
        # writes nothing under --work-dir.
        if not args.dry_run:
            (work_dir / "runs").mkdir(parents=True, exist_ok=True)
        run_dir = Path(tempfile.mkdtemp(prefix=f"pgo-{args.command}-", dir=None if args.dry_run else work_dir / "runs"))
        try:
            return dispatch(args, target, toolchain, templates, run_dir, work_dir, base_env)
        finally:
            if args.keep_run_dir:
                print(f"[pgo] kept {run_dir}")
            else:
                shutil.rmtree(run_dir, ignore_errors=True)
    except PgoError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        print("error: interrupted", file=sys.stderr)
        return 130


def dispatch(args: argparse.Namespace, target: Target, toolchain: Toolchain, templates: list[str], run_dir: Path,
             work_dir: Path, base_env: dict[str, str]) -> int:
    def build_stage(stage: str, profdata: Path | None, stage_dir: Path) -> Path:
        flags = rustflags(stage, target, profdata=profdata, extra=args.rustflag, target_cpu=args.target_cpu,
                          allow_fma=args.allow_fma, profraw_default=work_dir / "profraw-default")
        return build(stage, target, target_dir=work_dir / f"target-{stage}", flags=flags, base_env=base_env,
                     stage_dir=stage_dir, dry_run=args.dry_run)

    def train_stage(binary: Path) -> Path:
        return train(binary, templates=templates, run_dir=run_dir, toolchain=toolchain, resources=args.resources,
                     install_as=args.install_as, companions=args.companion, xvfb=args.xvfb,
                     timeout=args.train_timeout, base_env=base_env, dry_run=args.dry_run)

    if args.command == "train":
        merged = train_stage(args.binary.resolve())
        if not args.dry_run:
            publish_with_record(merged, args.profdata, target.provenance(toolchain))
        print(f"[pgo:train] profile: {args.profdata}")
        return 0
    if args.command == "build-gen":
        built = build_stage("gen", None, run_dir)
        if not args.dry_run:
            publish_with_record(built, args.output, target.provenance(toolchain))
        print(f"[pgo:build-gen] binary: {args.output}")
        return 0

    merged = train_stage(build_stage("gen", None, run_dir)) if args.command == "run" else args.profdata.resolve()
    keyed = merged if args.dry_run else keyed_profile(merged, work_dir)
    final_dir = run_dir / "final"
    final_dir.mkdir()
    built = build_stage("use", keyed, final_dir)
    if args.dry_run:
        return 0
    if args.check_cpu_baseline:
        # The staged copy is the file renamed to --output below: these are the published bytes.
        check_cpu_baseline(built, toolchain)
    if args.command == "run" and args.profdata_out:
        publish_with_record(merged, args.profdata_out, target.provenance(toolchain))
        print(f"[pgo:run] profile: {args.profdata_out}")
    publish(built, args.output)
    print(f"[pgo:{args.command}] binary: {args.output}")
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="build_pgo.py", description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)

    def run_args(p: argparse.ArgumentParser) -> None:
        p.add_argument("--work-dir", type=Path, default=DEFAULT_WORK_DIR, help="target folders and per-run "
                       "scratch (default: .local/pgo)")
        p.add_argument("--keep-run-dir", action="store_true", help="keep this run's scratch folder")
        p.add_argument("--dry-run", action="store_true", help="print the commands without building or running")

    def target_args(p: argparse.ArgumentParser) -> None:
        run_args(p)
        p.add_argument("-p", "--package", default=WORKLOAD_PACKAGE)
        which = p.add_mutually_exclusive_group()
        which.add_argument("--bin", dest="bin_name")
        which.add_argument("--example", dest="example_name")
        p.add_argument("--profile", default=DEFAULT_PROFILE, help="Cargo profile, the same for every stage "
                       "(default: ship, release with fat LTO)")
        p.add_argument("--target", help="target triple (default: this host's)")
        p.add_argument("--features")
        p.add_argument("--no-default-features", action="store_true")

    def build_args(p: argparse.ArgumentParser) -> None:
        p.add_argument("--target-cpu", help="adds -Ctarget-feature=-fma on x86 unless --allow-fma")
        p.add_argument("--allow-fma", action="store_true", help="allow FMA (breaks bit-exact Java float maths)")
        p.add_argument("--rustflag", action="append", default=[], help="one extra compiler flag (repeatable)")

    def train_args(p: argparse.ArgumentParser) -> None:
        p.add_argument("--train-cmd", action="append", default=[], help="a workload command (repeatable); "
                       "placeholders: {bin}, {bin_dir}, {work_dir}, {resources}")
        p.add_argument("--resources", type=Path, help="prepared game files, for {resources}")
        p.add_argument("--install-as", action="append", default=[], metavar="NAME",
                       help="also put the binary in {bin_dir} under this name (repeatable)")
        p.add_argument("--companion", action="append", type=Path, default=[], metavar="FILE",
                       help="copy this uninstrumented program into {bin_dir} (repeatable)")
        p.add_argument("--xvfb", action="store_true", help="run each command on its own Xvfb display "
                       "(tools/ci/with_xvfb.py)")
        p.add_argument("--train-timeout", type=float, default=DEFAULT_TRAIN_TIMEOUT, metavar="SECONDS",
                       help="per command (default %(default)s)")
        p.add_argument("--llvm-profdata", help="llvm-profdata of rustc's LLVM (default: rustup's llvm-tools)")

    p_gen = sub.add_parser("build-gen", help="build the instrumented binary")
    target_args(p_gen)
    build_args(p_gen)
    p_gen.add_argument("-o", "--output", type=Path, required=True)

    p_train = sub.add_parser("train", help="train an instrumented binary and write the merged profile")
    run_args(p_train)
    train_args(p_train)
    p_train.add_argument("--binary", type=Path, required=True, help="the instrumented binary, with the record "
                         "build-gen -o wrote beside it")
    p_train.add_argument("--profdata", type=Path, required=True, help="the profile to write")

    p_use = sub.add_parser("build-use", help="build with a profile from train")
    target_args(p_use)
    build_args(p_use)
    p_use.add_argument("--profdata", type=Path, required=True)
    p_use.add_argument("--check-cpu-baseline", action="store_true", help="tools/check_cpu_baseline.py on the output")
    p_use.add_argument("-o", "--output", type=Path, required=True)

    p_run = sub.add_parser("run", help="build-gen, train and build-use in one go")
    target_args(p_run)
    build_args(p_run)
    train_args(p_run)
    p_run.add_argument("--profdata-out", type=Path, help="also keep the merged profile here")
    p_run.add_argument("--check-cpu-baseline", action="store_true", help="tools/check_cpu_baseline.py on the output")
    p_run.add_argument("-o", "--output", type=Path, required=True)
    return parser


if __name__ == "__main__":
    sys.exit(main())
