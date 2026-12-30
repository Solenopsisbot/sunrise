#!/usr/bin/env python3
"""A donkey, mule or llama with a chest saves its `Items` list even when it is empty.

`AbstractChestedHorse.addAdditionalSaveData` opens the list whenever `hasChest()`, then adds the filled slots. Each
animal is summoned in vanilla and in Sunrise with an empty chest, with an item and without a chest, or gets a chest from
a dispenser, and `/data get entity` reads `Items` and `ChestedHorse` back. Horses and camels, which take no chest, save
neither.
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

ANIMALS = ['donkey', 'mule', 'llama', 'trader_llama']
WITHOUT = ['horse', 'zombie_horse', 'skeleton_horse', 'camel', 'camel_husk']
ITEM = '{Slot:0b,id:"minecraft:stone",count:3}'
CASES = [
    ('empty', 'ChestedHorse:1b'),
    ('empty list', 'ChestedHorse:1b,Items:[]'),
    ('filled', 'ChestedHorse:1b,Items:[' + ITEM + ']'),
    ('no chest', 'ChestedHorse:0b,Items:[' + ITEM + ']'),
    ('no chest tag', ''),
]


def program():
    ops = []

    def cmd(text, label, result=None):
        op = {'op': 'cmd', 'cmd': text, 'label': label}
        if result is not None:
            op['expect_result'] = result
        ops.append(op)

    cmd('/tick freeze', 'freeze')
    cmd('/gamerule spawn_mobs false', 'no spawns')
    cmd('/forceload add 0 0', 'force', 1)
    ops.append({'op': 'settle', 'required_chunks': [[0, 0]]})
    for animal in ANIMALS + WITHOUT:
        for name, fields in CASES:
            label = f'{animal} {name}'
            nbt = ','.join(filter(None, ['NoAI:1b', 'NoGravity:1b', 'Tame:1b', 'Strength:3', 'Tags:["c"]', fields]))
            cmd(f'/summon {animal} 4.5 200 4.5 {{{nbt}}}', label + ': summon', 1)
            cmd('/data get entity @n[tag=c] ChestedHorse', label + ': ChestedHorse')
            cmd('/data get entity @n[tag=c] Items', label + ': Items')
            cmd('/kill @e[tag=c]', label + ': kill')
            cmd('/kill @e[type=item]', label + ': drops')
    cmd('/tick unfreeze', 'unfreeze')
    for animal in ANIMALS:
        label = f'{animal}, chest from a dispenser'
        cmd(f'/summon {animal} 4.5 200 4.5 {{NoAI:1b,NoGravity:1b,Tame:1b,Strength:3,Tags:["c"]}}', label + ': summon', 1)
        cmd('/setblock 3 200 4 dispenser[facing=east]{Items:[{Slot:0b,id:"minecraft:chest",count:1}]}', label, 1)
        cmd('/setblock 3 201 4 redstone_block', label + ': power', 1)
        ops.append({'op': 'tick', 'n': 6})
        cmd('/data get entity @n[tag=c] ChestedHorse', label + ': ChestedHorse')
        cmd('/data get entity @n[tag=c] Items', label + ': Items')
        cmd('/kill @e[tag=c]', label + ': kill')
        cmd('/kill @e[type=item]', label + ': drops')
        cmd('/fill 3 200 4 3 201 4 air', label + ': clear', 2)
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'chested-horse-items-save')]
    driver.corpus_module.groups = lambda: [('chested horse items', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
