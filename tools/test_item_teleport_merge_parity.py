#!/usr/bin/env python3
"""A teleported item joins the stacks where it lands at once.

`ItemEntity.teleport` calls `mergeWithNeighbours` after the teleport itself, so an item that `/tp` or an End gateway puts next
to another of its kind joins it there, not in the next of its own tries (every 2 ticks in a new block, else every 40).
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

COAL = 'id:"minecraft:coal"'
# name, the waiting item's and the travelling item's fields
PAIRS = [
    ('alike', f'Item:{{{COAL},count:1}}', f'Item:{{{COAL},count:1}}'),
    ('more waiting', f'Item:{{{COAL},count:5}},Age:40s', f'Item:{{{COAL},count:2}},Age:10s,PickupDelay:30s'),
    ('more travelling', f'Item:{{{COAL},count:2}},Age:10s,PickupDelay:30s', f'Item:{{{COAL},count:5}},Age:40s'),
    ('too many', f'Item:{{{COAL},count:40}}', f'Item:{{{COAL},count:40}}'),
    ('full', f'Item:{{{COAL},count:64}}', f'Item:{{{COAL},count:1}}'),
    ('other item', 'Item:{id:"minecraft:stone",count:1}', f'Item:{{{COAL},count:1}}'),
    ('never picked up', f'Item:{{{COAL},count:1}},PickupDelay:32767s', f'Item:{{{COAL},count:1}}'),
    ('never old', f'Item:{{{COAL},count:1}}', f'Item:{{{COAL},count:1}},Age:-32768s'),
    ('own target', f'Item:{{{COAL},count:1}},Owner:[I;1,2,3,4]', f'Item:{{{COAL},count:1}}'),
    ('named', f'Item:{{{COAL},count:5}}', f'Item:{{{COAL},count:1}},CustomName:"Lump"'),
    ('named waiting', f'Item:{{{COAL},count:1}},CustomName:"Lump"', f'Item:{{{COAL},count:5}}'),
]
# name, command that sends @e[tag=b] to 8.5 210 8.5 or near it
WAYS = [('to a place', '/tp @e[tag=b] 8.5 210 8.5'), ('to it', '/tp @e[tag=b,limit=1] @e[tag=a,limit=1]'),
        ('beside it', '/tp @e[tag=b] 9.2 210 8.5'), ('past its reach', '/tp @e[tag=b] 9.3 210 8.5'),
        ('above it', '/tp @e[tag=b] 8.5 210.3 8.5'), ('turned', '/tp @e[tag=b] 8.5 210 8.5 90 20'),
        ('as itself', '/execute as @e[tag=b] at @s run tp @s ~6 ~10 ~6'), ('both', '/tp @e[type=item] 12.5 210 8.5')]
GATEWAY = '/setblock 2 200 2 end_gateway{Age:200L,exit_portal:[I;8,209,8],ExactTeleport:1b}'


def program():
    ops = []

    def cmd(text, label, result=None):
        op = {'op': 'cmd', 'cmd': text, 'label': label}
        if result is not None:
            op['expect_result'] = result
        ops.append(op)

    def summon(tag, at, own, name):
        cmd(f'/summon item {at} {{Tags:["{tag}"],NoGravity:1b,Motion:[0d,0d,0d],{own}}}', f'{name}: {tag}', 1)

    def read(name):
        cmd('/execute if entity @e[type=item]', f'{name}: items')
        for tag in 'ab':
            for what in ('Item.count', 'Age', 'PickupDelay', 'Pos'):
                cmd(f'/data get entity @e[tag={tag},limit=1] {what}', f'{name}: {tag} {what}')

    cmd('/gamerule spawn_mobs false', 'no spawns')
    cmd('/gamerule show_advancement_messages false', 'no advancement messages')
    cmd('/execute in minecraft:the_end run tp @s 28.5 230 8.5', 'to the End, out of the way')
    ops.append({'op': 'settle'})
    for pair, waiting, travelling in PAIRS:
        for way, command in WAYS:
            name = f'{pair}, {way}'
            summon('a', '8.5 210 8.5', waiting, name)
            summon('b', '2.5 200 2.5', travelling, name)
            ops.append({'op': 'tick', 'n': 3})
            cmd(command, name + ': tp')
            read(name + ' at once')
            for tick in range(1, 4):
                ops.append({'op': 'tick', 'n': 1})
                read(f'{name} at {tick}')
            cmd('/kill @e[type=item]', name + ': kill')
            ops.append({'op': 'tick', 'n': 1})
        name = pair + ', through a gateway'
        cmd(GATEWAY, name + ': gateway', 1)
        summon('a', '8.5 210 8.5', waiting, name)
        summon('b', '2.5 200.2 2.5', travelling, name)
        for tick in range(1, 6):
            ops.append({'op': 'tick', 'n': 1})
            read(f'{name} at {tick}')
        cmd('/kill @e[type=item]', name + ': kill')
        cmd('/setblock 2 200 2 air', name + ': remove', 1)
        ops.append({'op': 'tick', 'n': 1})
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'item-teleport-merge')]
    driver.corpus_module.groups = lambda: [('item teleport merge', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
