#!/usr/bin/env python3
"""Compare the default light texture with the one vanilla 26.3 draws for the same inputs.

The player's own 26.3 client (tools/vanilla_client.py, unchanged, with VanillaLightmapCapture as its main class)
draws its light texture for each of CASES once its title screen shows and reads it back from the GPU. The witness
and meta.json go to .local/witness/<version>/lightmap/ (or --prepare-witness DIR), never into the tree. Then
sunrise-client-render's test draws the same inputs through `Renderer::update_lightmap` against it, via
SUNRISE_LIGHTMAP_WITNESS, on an adapter that must compare every texel. The client opens a window: on a machine with no display, run this under
tools/ci/with_xvfb.py."""
import argparse
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import lab, oracle_harness as harness, test_rust_parity as base, vanilla_client

MAIN = 'VanillaLightmapCapture'
SOURCE = lab.ROOT / f'mods/sunrise/src/test/java/dev/sunriselab/parity/{MAIN}.java'
TEST = 'gfx::core_lightmap::tests::the_default_light_texture_is_vanillas_captured_one'
FORMAT = 'RGBA8_UNORM'


def lit(sky, *, brightness=0.5, night_vision=0.0, darkness=0.0, boss=0.0, sky_colour=(1.0, 1.0, 1.0),
        ambient=(0.04, 0.04, 0.04)):
    """Made-up LightmapRenderState inputs, every field as raw float bits (float32, as the client reads them). The night
    vision colour is the one the renderer gives (`Renderer::update_lightmap`)."""
    bits = lambda value: struct.unpack('<I', struct.pack('<f', value))[0]
    return {'inputs': {
        'sky_factor': bits(sky), 'block_factor': bits(1.5), 'night_vision': bits(night_vision),
        'darkness': bits(darkness), 'boss_darkening': bits(boss), 'brightness': bits(brightness),
        'block_light_tint': [bits(v) for v in (1.0, 0.85, 0.7)],
        'sky_light_color': [bits(v) for v in sky_colour],
        'ambient_color': [bits(v) for v in ambient],
        'night_vision_color': [bits(0.6)] * 3,
    }}


# One case per shader term; every texel channel stays 0.005 of a byte off a rounding tie and above black.
CASES = {
    'day': lit(0.98),
    'night': lit(0.265, brightness=0.615),
    'nether': lit(0.0, brightness=0.87, sky_colour=(0.7, 0.6, 0.5), ambient=(0.27, 0.2, 0.15)),
    'night_vision': lit(0.22, brightness=0.37, night_vision=1.0),
    'darkness': lit(0.6, brightness=0.345, darkness=0.01),
    'boss': lit(1.0, brightness=0.2, boss=0.315),
}


def record(witness_dir):
    """The vanilla client's light textures for CASES, as witness.json and meta.json in witness_dir."""
    lock, jars, _ = base.verify_artifacts()
    witness_dir = Path(witness_dir).resolve()
    build = witness_dir / 'build'
    build.mkdir(parents=True, exist_ok=True)
    witness = witness_dir / 'witness.json'
    witness.unlink(missing_ok=True)
    classes = build / 'classes'
    classes.mkdir(exist_ok=True)
    jars_path = os.pathsep.join(map(str, vanilla_client.classpath()))
    harness.run_logged(harness.javac_test_command(lock['minecraft']['java_major'], jars_path, classes, SOURCE),
                       build, f'compile-java-{MAIN}')
    cases = build / 'cases.json'
    lab.write_json(cases, CASES)
    with tempfile.TemporaryDirectory(prefix='sunrise-lightmap-capture-') as tmp:
        game_dir = Path(tmp) / 'client'
        game_dir.mkdir()
        vanilla_client.write_options(game_dir, {})
        args = argparse.Namespace(name='Capture', join=None, world=None, game_dir=game_dir, assets=None, heap='2G',
                                  width=854, height=480, lan_port=None, backend=None)
        command = vanilla_client.command(args)
        cp = command.index('-cp') + 1
        command[cp] = os.pathsep.join([str(classes), command[cp]])
        main = command.index('net.minecraft.client.main.Main')
        command[main:main + 1] = [f'-Dsunrise.lightmap.cases={cases}', f'-Dsunrise.lightmap.out={witness}',
                                  f'dev.sunriselab.parity.{MAIN}']
        log = harness.run_logged(command, build, 'client', timeout=600, cwd=game_dir,
                                 env=vanilla_client.environment(), outputs=[witness])
    if f'[{MAIN}] done' not in log:
        raise SystemExit(f'the vanilla client stopped before it drew every case: see {build / "client.log"}')
    captured = json.loads(witness.read_text(encoding='utf-8'))
    if set(captured) != set(CASES) or any(c['format'] != FORMAT or len(c['texels']) != 16 * 16 * 4 * 2
                                          for c in captured.values()):
        raise SystemExit(f'the vanilla client wrote another witness than {len(CASES)} {FORMAT} light textures')
    java = subprocess.check_output(['java', '--version'], text=True).splitlines()[0].strip()
    lab.write_json(witness_dir / 'meta.json', dict(
        minecraft=lock['minecraft']['version'],
        client_jar_sha256=lab.digest(jars['client'], 'sha256'),
        java_version=java,
        command='python3 tools/test_lightmap_parity.py',
        main=str(SOURCE.relative_to(lab.ROOT)),
        inputs_sha256={'main': lab.digest(SOURCE, 'sha256'), 'cases': lab.digest(cases, 'sha256')},
    ))
    return witness


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--resources', type=Path, default=Path(os.environ.get('SUNRISE_TEST_RESOURCES', lab.RESOURCES)))
    parser.add_argument('--record-only', action='store_true', help='write the witness only')
    parser.add_argument('--prepare-witness', type=Path, help='write the witness only, into this directory')
    parser.add_argument('--env-file', type=Path, help='append SUNRISE_LIGHTMAP_WITNESS to an environment file')
    args = parser.parse_args()
    if args.env_file and not args.prepare_witness:
        parser.error('--env-file requires --prepare-witness')
    witness = record(args.prepare_witness or lab.LOCAL / 'witness' / lab.VERSION / 'lightmap')
    if args.prepare_witness or args.record_only:
        if args.env_file:
            with args.env_file.open('a', encoding='utf-8') as out:
                out.write(f'SUNRISE_LIGHTMAP_WITNESS={witness}\n')
        print(f'wrote {witness}')
        return
    build = witness.parent / 'build'
    # An adapter that doesn't store the nearest byte fails the test here instead of skipping its texel comparison.
    env = lab.game_env(SUNRISE_TEST_RESOURCES=args.resources.resolve(), SUNRISE_LIGHTMAP_WITNESS=witness,
                       SUNRISE_GPU_TESTS_REQUIRE_ADAPTER='1')
    binary = harness.lib_test_binary(build, 'sunrise-client-render', env=env)
    with tempfile.TemporaryDirectory(prefix='sunrise-lightmap-parity-') as scratch:
        harness.run_tests([binary, '--ignored', '--exact', TEST], build, 'render-test', cwd=scratch, env=env)
    print(f'Lightmap parity passed ({len(CASES)} light textures against {witness})')


if __name__ == '__main__':
    main()
