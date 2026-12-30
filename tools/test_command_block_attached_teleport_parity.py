#!/usr/bin/env python3
"""`/tp` and `/rotate` on item frames, paintings, cushions and leash knots, in vanilla and in Sunrise.

A block attached entity keeps no position it is given: setting one picks the block it lies in, and the entity puts itself at
its own place on that block.
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

KINDS = [(f'{k} {f}', k, f',Facing:{f}b') for k in ('item_frame',) for f in range(6)] + [
    ('glow_item_frame 3', 'glow_item_frame', ',Facing:3b,Item:{id:"stone"}'), ('fixed frame', 'item_frame', ',Facing:3b,Fixed:1b')] + [
    (f'painting {v} {f}', 'painting', f',facing:{f}b,variant:"{v}"') for v in ('kebab', 'pointer', 'wanderer') for f in range(4)] + [
    ('cushion', 'cushion', ''), ('turned cushion', 'cushion', ',Rotation:[50f,20f]'), ('leash_knot', 'leash_knot', '')]
E = '@e[tag=a,limit=1]'
MOVES = [
    ('nothing', f'/tp {E} ~ ~ ~'), ('a little', f'/tp {E} ~0.3 ~0.2 ~-0.3'), ('one block', f'/tp {E} ~1 ~ ~'),
    ('a corner', f'/tp {E} 12.0 205.0 12.0'), ('inside a block', f'/tp {E} 12.9 205.9 12.1'), ('below zero', f'/tp {E} -3.2 205.5 -4.7'),
    ('with a rotation', f'/tp {E} 12.5 205.5 12.5 100 30'), ('turned where it is', f'/tp {E} ~ ~ ~ 200 -40'),
    ('relative rotation', f'/tp {E} ~ ~ ~ ~45 ~10'), ('facing', f'/tp {E} 12.5 205.5 12.5 facing 20 200 0'),
    ('to an entity', f'/tp {E} @e[tag=b,limit=1]'), ('an entity to it', f'/tp @e[tag=b,limit=1] {E}'),
    ('far', f'/tp {E} 40.5 210.5 40.5'), ('rotate', f'/rotate {E} 100 30'), ('rotate back', f'/rotate {E} -90 -90'),
    ('rotate relative', f'/rotate {E} ~90 ~5'), ('rotate facing', f'/rotate {E} facing 20 200 0'),
    ('merge a rotation', f'/data merge entity {E} {{Rotation:[70f,20f]}}'), ('nether', f'/execute in the_nether run tp {E} 8.3 100.6 8.3'),
]


def program():
    ops = []

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': text, 'label': label})

    cmd('/gamerule spawn_mobs false', 'no spawns')
    cmd('/difficulty peaceful', 'no monsters')
    cmd('/kill @e[type=!player]', 'nothing else')
    cmd('/forceload add -16 -16 47 47', 'load')
    cmd('/execute in the_nether run forceload add 0 0', 'load the Nether')
    ops.append({'op': 'tick', 'n': 60})
    cmd('/fill 0 199 0 16 199 16 stone', 'floor')
    for name, kind, own in KINDS:
        for move, text in MOVES:
            # `/data merge` takes no cushion yet.
            if (kind, move) == ('cushion', 'merge a rotation'):
                continue
            label = f'{name}, {move}'
            cmd('/summon armor_stand 10.3 202.4 6.7 {Tags:["b"],NoGravity:1b,Rotation:[33f,0f]}', label + ': other')
            cmd(f'/summon {kind} 5.5 204.5 5.5 {{Tags:["a"],block_pos:[I;5,204,5]{own}}}', label + ': summon')
            if '~' in text:
                text = f'/execute as {E} at @s run ' + text[1:].replace(E, '@s')
            cmd(text, label + ': do')
            for tick in range(2):
                for what in ('Pos', 'Rotation', 'OnGround', 'block_pos', 'Facing', 'facing'):
                    cmd(f'/data get entity {E} {what}', f'{label}: {what} at {tick}')
                if not tick:
                    if move == 'an entity to it':
                        cmd('/data get entity @e[tag=b,limit=1] Pos', label + ': where the other is')
                        cmd('/data get entity @e[tag=b,limit=1] Rotation', label + ': how the other is turned')
                    # `execute at` finds no entity that went to another level.
                    for at in () if move == 'nether' else ('', ' positioned ~ ~-0.6 ~', ' positioned ~0.6 ~ ~', ' positioned ~ ~ ~0.6'):
                        cmd(f'/execute at {E}{at} if entity @e[tag=a,dx=0]', f'{label}: its box{at}')
                    ops.append({'op': 'tick', 'n': 1})
            for tag in 'ab':
                cmd(f'/kill @e[tag={tag}]', f'{label}: kill {tag}')
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'block-attached-teleport')]
    driver.corpus_module.groups = lambda: [('block attached teleport', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
