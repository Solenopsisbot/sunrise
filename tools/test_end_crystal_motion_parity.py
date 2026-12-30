#!/usr/bin/env python3
"""An end crystal keeps the `Motion` it was loaded with.

`Entity.load` reads `Motion` (a coordinate above 10 in size becomes 0) and `Entity.saveWithoutId` writes it.
`EndCrystal.tick` never moves the crystal, so the value stays. Crystals are summoned in vanilla and in Sunrise, and
`/data get entity` reads `Motion`, `Pos` and `Rotation` at once, after ticks and after a teleport.
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

CASES = [
    ('small', 'Motion:[0.02d,0.05d,0.01d]'),
    ('negative', 'Motion:[-1.5d,-0.25d,3.0d]'),
    ('limit', 'Motion:[10.0d,-10.0d,0.0d]'),
    ('above the limit', 'Motion:[10.5d,-0.5d,-11.0d]'),
    ('floats', 'Motion:[0.1f,0.2f,0.3f]'),
    ('two values', 'Motion:[0.1d,0.2d]'),
    ('no motion', ''),
    ('no gravity', 'NoGravity:1b,Motion:[0.02d,0.05d,0.01d]'),
    ('beam', 'beam_target:[I;4,210,4],ShowBottom:0b,Motion:[0.02d,0.05d,0.01d]'),
]


def program():
    ops = []

    def cmd(text, label, result=None):
        op = {'op': 'cmd', 'cmd': text, 'label': label}
        if result is not None:
            op['expect_result'] = result
        ops.append(op)

    def read(label):
        for field in ('Motion', 'Pos', 'Rotation', 'OnGround', 'fall_distance'):
            cmd(f'/data get entity @n[type=end_crystal] {field}', f'{label}: {field}')

    cmd('/gamerule spawn_mobs false', 'no spawns')
    cmd('/forceload add 0 0', 'force', 1)
    ops.append({'op': 'settle', 'required_chunks': [[0, 0]]})
    for name, fields in CASES:
        cmd(f'/summon end_crystal 4.5 200 4.5 {{{fields}}}', name + ': summon', 1)
        read(name + ' at once')
        ops.append({'op': 'tick', 'n': 5})
        read(name + ' after 5 ticks')
        cmd('/tp @n[type=end_crystal] 6.5 205 6.5', name + ': teleport', 1)
        read(name + ' teleported')
        cmd('/data get entity @n[type=end_crystal] Fire', name + ': Fire')
        cmd('/kill @e[type=end_crystal]', name + ': kill')
    motion = 'Motion:[0.02d,0.05d,0.01d]'
    for name, to in [('all relative', '~1 ~1 ~1'), ('x relative', '~1 205 6.5'), ('y relative', '6.5 ~1 6.5'),
                     ('z relative', '6.5 205 ~1'), ('no move', '~ ~ ~')]:
        cmd(f'/summon end_crystal 4.5 200 4.5 {{{motion}}}', name + ': summon', 1)
        cmd(f'/execute as @n[type=end_crystal] at @s run tp @s {to}', name + ': teleport', 1)
        read(name)
        cmd('/kill @e[type=end_crystal]', name + ': kill')
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'end-crystal-motion')]
    driver.corpus_module.groups = lambda: [('end crystal motion', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
