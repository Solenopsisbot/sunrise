"""Unit tests for tools/build_pgo.py."""

from __future__ import annotations

import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from tools import build_pgo as pgo

LINUX = "x86_64-unknown-linux-gnu"
TOOLCHAIN = pgo.Toolchain("rustc 1.0.0 (abc 2026-01-01)", "23.1.0", LINUX, Path("llvm-profdata"), None)


def target(**changes) -> pgo.Target:
    fields = dict(package="sunrise-game", bin_name="sunrise-client", example_name=None, profile="ship", triple=LINUX)
    fields.update(changes)
    return pgo.Target(**fields)


def flags(stage="use", target_cpu=None, extra=(), allow_fma=False, triple=LINUX, profdata=Path("/p/a b.profdata")):
    return pgo.rustflags(stage, target(triple=triple), profdata=profdata, extra=extra, target_cpu=target_cpu,
                         allow_fma=allow_fma, profraw_default=Path("/w/raw dir"))


class FlagTests(unittest.TestCase):
    def test_paths_with_spaces_stay_one_flag(self):
        self.assertEqual(flags("gen", profdata=None), ["-Cprofile-generate=/w/raw dir"])
        self.assertEqual(flags("use"), ["-Cprofile-use=/p/a b.profdata"])

    def test_target_cpu_turns_fma_off_on_x86_only(self):
        self.assertEqual(flags(target_cpu="x86-64-v3")[-2:], ["-Ctarget-cpu=x86-64-v3", "-Ctarget-feature=-fma"])
        self.assertNotIn("-Ctarget-feature=-fma", flags(target_cpu="x86-64-v3", allow_fma=True))
        self.assertNotIn("-Ctarget-feature=-fma", flags(target_cpu="apple-m1", triple="aarch64-apple-darwin"))

    def test_rustflag_cannot_set_what_the_driver_owns(self):
        for flag in ("-Cpanic=abort", "-C panic=abort", "-C", "--codegen=profile-use=/x", "-Ctarget-cpu=native"):
            with self.subTest(flag=flag), self.assertRaises(pgo.PgoError):
                flags(extra=[flag])
        self.assertEqual(flags(extra=["-Ctarget-feature=+crt-static"])[0], "-Ctarget-feature=+crt-static")


class CargoTests(unittest.TestCase):
    def test_inherited_flags_and_profile_overrides_are_refused(self):
        for key in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_RUSTFLAGS",
                    "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS", "CARGO_PROFILE_SHIP_PANIC", "CARGO_BUILD_TARGET"):
            with self.subTest(key=key), self.assertRaises(pgo.PgoError):
                pgo.cargo_env({"PATH": "/bin", key: "x"})

    def test_compiler_caches_are_switched_off(self):
        env = pgo.cargo_env({"RUSTC_WRAPPER": "sccache", "CARGO_INCREMENTAL": "1"})
        self.assertEqual((env["RUSTC_WRAPPER"], env["RUSTC_WORKSPACE_WRAPPER"], env["CARGO_INCREMENTAL"]),
                         ("", "", "0"))

    def test_build_always_names_the_target_and_pins_unwinding(self):
        command = pgo.cargo_command(target(no_default_features=True))
        self.assertEqual(command[command.index("--target") + 1], LINUX)
        self.assertEqual(command[command.index("--config") + 1], 'profile.ship.panic="unwind"')
        self.assertEqual(pgo.artifact_path(Path("/t"), target(triple="x86_64-pc-windows-msvc", profile="release")),
                         Path("/t/x86_64-pc-windows-msvc/release/sunrise-client.exe"))


class WorkloadContractTests(unittest.TestCase):
    def test_commands_must_run_the_binary_being_trained(self):
        with self.assertRaisesRegex(pgo.PgoError, "required"):
            pgo.check_train_commands([], None)
        with self.assertRaisesRegex(pgo.PgoError, "never runs"):
            pgo.check_train_commands(["python3 tools/perf_bench.py --build target/release"], None)
        with self.assertRaisesRegex(pgo.PgoError, "unknown placeholder"):
            pgo.check_train_commands(["{bin} --game-dir {game_dir}"], None)
        with self.assertRaisesRegex(pgo.PgoError, "--resources"):
            pgo.check_train_commands(["{bin} --resources {resources}"], None)
        pgo.check_train_commands(["env SUNRISE_BENCH_BIN={bin_dir} python3 tools/server_bench.py"], None)

    def test_a_workload_that_never_runs_the_binary_fails_and_leaves_no_profile(self):
        with tempfile.TemporaryDirectory() as tmp:
            run_dir, binary = Path(tmp) / "run", Path(tmp) / "game"
            binary.write_text("#!/bin/sh\n")
            run_dir.mkdir()
            with self.assertRaisesRegex(pgo.PgoError, "wrote no profile"):
                pgo.train(binary, templates=[f"{sys.executable} -c pass {{bin}}"], run_dir=run_dir,
                          toolchain=TOOLCHAIN, resources=None, install_as=[], companions=[], xvfb=False,
                          timeout=60, base_env=dict(os.environ), dry_run=False)
            self.assertFalse((run_dir / "merged.profdata").exists())

    def test_a_workload_past_its_timeout_fails(self):
        # Killing what it started is tools/process_tree.py's, tested there.
        with tempfile.TemporaryDirectory() as tmp, self.assertRaisesRegex(pgo.PgoError, "timed out"):
            pgo.run_bounded([sys.executable, "-c", "import time; time.sleep(60)"], env=dict(os.environ),
                            cwd=Path(tmp), timeout=1, label="train-1")


class ProfileTests(unittest.TestCase):
    def test_a_profile_of_other_settings_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            profdata = Path(tmp) / "game.profdata"
            profdata.write_bytes(b"profile")
            trained = target(profile="release").provenance(TOOLCHAIN)
            (Path(tmp) / "game.profdata.json").write_text(json.dumps(trained))
            pgo.check_provenance(profdata, trained)
            with self.assertRaisesRegex(pgo.PgoError, "profile 'release'"):
                pgo.check_provenance(profdata, target().provenance(TOOLCHAIN))

    def test_train_takes_the_target_from_what_build_gen_recorded(self):
        with tempfile.TemporaryDirectory() as tmp:
            binary = Path(tmp) / "sunrise-client"
            args = mock.Mock(command="train", binary=binary)
            with self.assertRaisesRegex(pgo.PgoError, "build-gen"):
                pgo.target_from(args, TOOLCHAIN)
            built = target(no_default_features=True)
            (Path(tmp) / "sunrise-client.json").write_text(json.dumps(built.provenance(TOOLCHAIN)))
            self.assertEqual(pgo.target_from(args, TOOLCHAIN), built)

    def test_a_new_profile_gets_a_new_path(self):
        with tempfile.TemporaryDirectory() as tmp:
            profdata = Path(tmp) / "in.profdata"
            profdata.write_bytes(b"one")
            first = pgo.keyed_profile(profdata, Path(tmp))
            profdata.write_bytes(b"two")
            self.assertNotEqual(first, pgo.keyed_profile(profdata, Path(tmp)))

    def test_publish_leaves_the_destination_untouched_when_the_copy_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            destination = Path(tmp) / "out" / "game"
            destination.parent.mkdir()
            destination.write_text("old")
            with mock.patch.object(pgo.shutil, "copy2", side_effect=OSError("disk full")), \
                    self.assertRaises(OSError):
                pgo.publish(Path(tmp) / "new", destination)
            self.assertEqual(destination.read_text(), "old")
            self.assertEqual(os.listdir(destination.parent), ["game"])


if __name__ == "__main__":
    unittest.main()
