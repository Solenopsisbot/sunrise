#!/usr/bin/env python3
"""`/data merge` and `/data remove` of the common fields and its own on an end crystal, ender dragon, cushion and ominous item spawner."""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

KINDS = {
    'end_crystal': ('', ['ShowBottom:0b', 'beam_target:[I;1,2,3]', 'beam_target:7']),
    'ender_dragon': ('NoAI:1b', ['Health:20f', 'DragonPhase:3', 'DragonDeathTime:5']),
    'cushion': ('', ['block_pos:[I;5,201,6]', 'block_pos:[I;40,200,4]', 'color:"red"']),
    'ominous_item_spawner': ('spawn_item_after_ticks:500L,item:{id:"minecraft:stone",count:1}',
                             ['spawn_item_after_ticks:300L', 'item:{id:"minecraft:dirt",count:2}', 'item:{}']),
}
# These count `Fire` or `Air` in their own tick, which this does not cover: read only in the tick that writes them.
TICKED = {'end_crystal': ('Fire',), 'ender_dragon': ('Fire', 'Air')}
FIELDS = {
    'Pos': 'Pos:[5.5d,201.0d,6.5d]', 'Motion': 'Motion:[0.1d,0.2d,0.3d]', 'Rotation': 'Rotation:[30f,12f]',
    'Tags': 'Tags:["e","second"]', 'CustomName': 'CustomName:"Named"', 'CustomNameVisible': 'CustomNameVisible:1b',
    'Air': 'Air:77s', 'Fire': 'Fire:90s', 'HasVisualFire': 'HasVisualFire:1b', 'Glowing': 'Glowing:1b',
    'Invulnerable': 'Invulnerable:1b', 'NoGravity': 'NoGravity:1b', 'OnGround': 'OnGround:1b',
    'PortalCooldown': 'PortalCooldown:44', 'Silent': 'Silent:1b', 'TicksFrozen': 'TicksFrozen:12',
    'fall_distance': 'fall_distance:2.5d', 'data': 'data:{a:1b}', 'UUID': 'UUID:[I;1,2,3,4]',
}


def program():
    ops = []

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': '/' + text, 'label': label})

    cmd('gamerule spawn_mobs false', 'no spawns')
    cmd('forceload add 0 0', 'force')
    ops.append({'op': 'settle', 'required_chunks': [[0, 0]]})
    for kind, (own, more) in KINDS.items():
        e = f'@e[type={kind},limit=1]'
        paths = [p for p in (*FIELDS, *(m.split(':')[0] for m in more)) if p != 'UUID']
        every = ','.join(FIELDS.values())
        cmd(f'summon {kind} 4.5 200 4.5 {{{",".join(p for p in (own, every) if p)}}}', f'{kind}: summon with every field')
        for step in ('data merge entity {e} {{Tags:["other"]}}', 'data remove entity {e} CustomName'):
            cmd(step.format(e=e), f'{kind}, {step}')
            for path in paths:
                cmd(f'data get entity {e} {path}', f'{kind}, {step}: {path}')
        cmd(f'kill @e[type={kind}]', f'{kind}: kill')
        ops.append({'op': 'tick', 'n': 1})
        ticked = TICKED.get(kind, ())
        for change in (*FIELDS.values(), *more, every, 'bogus:1b'):
            own_step = change.split(':')[0] in ticked
            what = f'{kind}, {change if len(change) < 60 else "every field"}'
            cmd(f'summon {kind} 4.5 200 4.5 {{{own}}}', f'{what}: summon')
            for step in ('merge',) if own_step else ('merge', 'again', 'undone'):
                if step == 'undone':
                    cmd(f'data remove entity {e} {change.split(":")[0]}', f'{what}: remove')
                else:
                    cmd(f'data merge entity {e} {{{change}}}', f'{what}: {step}')
                for path in dict.fromkeys(paths):
                    if step != 'merge' and path in ticked:
                        continue
                    cmd(f'data get entity {e} {path}', f'{what}, {step}: {path}')
                cmd(f'execute if entity @e[type={kind},x=5,y=201,z=6,distance=..1.5]', f'{what}, {step}: found there')
                cmd(f'execute if entity @e[type={kind},x=4,y=200,z=4,distance=..1.5]', f'{what}, {step}: found here')
                cmd(f'execute if entity @e[type={kind},x_rotation=11..13]', f'{what}, {step}: turned')
                cmd(f'execute if entity @e[type={kind},tag=second]', f'{what}, {step}: tagged')
                ops.append({'op': 'tick', 'n': 1})
            cmd(f'kill @e[type={kind}]', f'{what}: kill')
            ops.append({'op': 'tick', 'n': 1})
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'data-merge-resting')]
    driver.corpus_module.groups = lambda: [('data merge fields', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
