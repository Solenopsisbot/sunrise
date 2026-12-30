#!/usr/bin/env python3
"""The tags and other common fields an area effect cloud and an ominous item spawner are summoned with."""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

ENTITIES = [
    ('area_effect_cloud', 'Duration:600,Radius:1f'),
    ('ominous_item_spawner', 'spawn_item_after_ticks:500L,item:{id:"minecraft:stone",count:1}'),
    ('marker', ''),
]
FIELDS = {
    'Tags': 'Tags:["e","second"]', 'CustomName': 'CustomName:"Cloudy"', 'CustomNameVisible': 'CustomNameVisible:1b',
    'Air': 'Air:77s', 'Fire': 'Fire:90s', 'HasVisualFire': 'HasVisualFire:1b', 'Glowing': 'Glowing:1b',
    'Invulnerable': 'Invulnerable:1b', 'NoGravity': 'NoGravity:1b', 'OnGround': 'OnGround:1b',
    'Silent': 'Silent:1b', 'TicksFrozen': 'TicksFrozen:12',
    'Motion': 'Motion:[0.1d,0.2d,0.3d]', 'Rotation': 'Rotation:[30f,12f]', 'fall_distance': 'fall_distance:2.5d',
    'data': 'data:{a:1b}',
}
# Around the entity only: what else the two worlds hold is not this harness's.
SELECTORS = [
    f'{tag},type=!player,x=4,y=200,z=4,distance=..3' for tag in ('tag=e', 'tag=second', 'tag=!e', 'tag=', 'tag=!', 'nbt={Tags:["e"]}')
]


def program():
    ops = []

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': '/' + text, 'label': label})

    cmd('gamerule spawn_mobs false', 'no spawns')
    cmd('forceload add 0 0', 'force')
    ops.append({'op': 'settle', 'required_chunks': [[0, 0]]})
    for kind, own in ENTITIES:
        e = f'@e[type={kind},limit=1]'

        def look(when):
            for selector in SELECTORS:
                cmd(f'execute if entity @e[{selector}]', f'{kind}, {when}: @e[{selector}]')
            for field in FIELDS:
                cmd(f'data get entity {e} {field}', f'{kind}, {when}: {field}')
            cmd(f'tag {e} list', f'{kind}, {when}: tag list')

        for nbt in ('', *FIELDS.values(), ','.join(FIELDS.values())):
            what = nbt if len(nbt) < 60 else 'every field'
            cmd(f'summon {kind} 4.5 200 4.5 {{{",".join(p for p in (own, nbt) if p)}}}', f'{kind}: summon with {what}')
            look(f'{what}, same tick')
            ops.append({'op': 'tick', 'n': 1})
            look(f'{what}, a tick on')
            if nbt.startswith('Tags') or not nbt:
                for change in ('add third', 'remove e', 'add e', 'remove second'):
                    cmd(f'tag {e} {change}', f'{kind}, {what}: tag {change}')
                    look(f'{what}, after tag {change}')
            cmd(f'kill @e[type={kind}]', f'{kind}, {what}: kill')
            ops.append({'op': 'tick', 'n': 1})
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'summoned-base-fields')]
    driver.corpus_module.groups = lambda: [('summoned base fields', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
