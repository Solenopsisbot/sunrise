#!/usr/bin/env python3
"""`@e[x,y,z,dx,dy,dz]` on every entity kind: inside the box, across each side, exactly on it and just past it."""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

SIDES = [('low side', 0.0), ('low side +0.1', 0.1), ('low side -0.1', -0.1), ('low side -1', -1.0), ('high side', 3.0),
         ('high side -0.1', 2.9), ('high side +0.1', 3.1), ('high side +1', 4.0)]
KINDS = {
    'area_effect_cloud': 'Duration:600,Radius:1.5f', 'armor_stand': '', 'arrow': '', 'block_display': '',
    'end_crystal': '', 'ender_dragon': 'NoAI:1b', 'evoker_fangs': 'Warmup:100', 'experience_orb': '', 'eye_of_ender': '',
    'falling_block': 'Time:1,BlockState:{Name:"minecraft:sand"}', 'fireball': '', 'interaction': 'width:2f,height:3f',
    'item': 'Item:{id:"minecraft:stone"}', 'item_display': '', 'marker': '', 'minecart': '', 'oak_boat': '',
    'ominous_item_spawner': 'spawn_item_after_ticks:500L,item:{id:"minecraft:stone",count:1}', 'pig': 'NoAI:1b',
    'snowball': '', 'text_display': '', 'tnt': 'fuse:80s', 'trident': '',
}


def program():
    ops = []

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': '/' + text, 'label': label})

    cmd('gamerule spawn_mobs false', 'no spawns')
    cmd('forceload add 0 0', 'force')
    ops.append({'op': 'settle', 'required_chunks': [[0, 0]]})
    # x=4,dx=2 is the box 4..7 on each axis.
    base = {'x': 5.5, 'y': 201.5, 'z': 5.5}
    lo = {'x': 4.0, 'y': 200.0, 'z': 4.0}
    spots = [('middle', dict(base))]
    for a in 'xyz':
        for n, off in SIDES:
            spots.append((f'{a} {n}', {**base, a: lo[a] + off}))
    for kind, own in [*KINDS.items(), ('interaction', '')]:
        for name, p in spots:
            nbt = ','.join(x for x in ('NoGravity:1b', own) if x)
            cmd(f'summon {kind} {p["x"]} {p["y"]} {p["z"]} {{{nbt}}}', f'{kind}, {name}: summon')
            for box in ('x=4,y=200,z=4,dx=2,dy=2,dz=2', 'x=4,y=200,z=4,dx=2', 'x=4,y=201,z=5,dx=2', 'x=6,y=202,z=6,dx=-2,dy=-2,dz=-2'):
                cmd(f'execute if entity @e[type={kind},{box}]', f'{kind}, {name}: {box}')
            cmd(f'kill @e[type={kind},x=5.5,y=201.5,z=5.5,distance=..8]', f'{kind}, {name}: kill')
            ops.append({'op': 'tick', 'n': 1})
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'selector-box')]
    driver.corpus_module.groups = lambda: [('box', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
