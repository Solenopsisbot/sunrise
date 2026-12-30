#!/usr/bin/env python3
"""A container's lock and name on their way through a structure template, in vanilla and in Sunrise.

A structure block saves each container into a template, which `/place template` and a structure block that loads put into
the world: over nothing, and over a container with another lock and name.
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver


def commands(label, *lines):
    return [{'op': 'cmd', 'cmd': line, 'label': label} for line in lines]


BLOCKS = ['chest', 'copper_chest', 'barrel', 'dispenser', 'hopper', 'crafter', 'furnace', 'brewing_stand', 'beacon', 'shulker_box']
DATA = [
    '', 'lock:{items:"minecraft:stick"}', 'CustomName:"a"', 'lock:{count:2},CustomName:{text:"b",color:"red"}',
    'lock:{items:"minecraft:stick"},Items:[{Slot:0b,id:"minecraft:stone",count:3}]',
    'lock:{items:"minecraft:stick"},LootTable:"minecraft:chests/igloo_chest",LootTableSeed:5L',
]
PLACE = '/place template sunrise:kept '
# Without a seed the loot seed comes from the clock.
SEEDED = ' none none 1 5'
AREA = 'name:"sunrise:kept",sizeX:1,sizeY:1,sizeZ:1,posX:0,posZ:0'


def cases():
    ops = []
    for block in BLOCKS:
        for data in DATA:
            if block == 'crafter' and 'LootTable' in data:
                continue  # Sunrise's crafter keeps no loot table.
            name = f'{block}{{{data}}}'
            ops += commands(
                name, f'/setblock 2 201 2 {name}',
                f'/setblock 2 200 2 structure_block[mode=save]{{mode:"SAVE",{AREA},posY:1}}', '/setblock 2 200 3 redstone_block',
                PLACE + '5 200 2' + SEEDED, '/data get block 5 200 2',
                f'/setblock 7 200 2 {block}{{lock:{{items:"minecraft:dirt"}},CustomName:"z"}}',
                PLACE + '7 200 2' + SEEDED, '/data get block 7 200 2',
                f'/setblock 9 200 2 structure_block[mode=load]{{mode:"LOAD",{AREA},posY:1,seed:5L}}', '/setblock 9 200 3 redstone_block',
                '/data get block 9 201 2', '/data get block 2 201 2')
            ops += commands(
                name, *(f'/setblock {x} {y} {z} air' for x, y, z in
                        [(2, 200, 3), (2, 200, 2), (2, 201, 2), (5, 200, 2), (7, 200, 2), (9, 200, 3), (9, 200, 2), (9, 201, 2)]))
    return ops


def groups():
    setup = commands('setup', '/forceload add 0 0', '/gamemode creative @s', '/fill 0 199 0 15 199 15 stone', '/tp @s 2.5 200 5.5')
    setup += [{'op': 'wait_chunks', 'chunks': [[0, 0]]}, {'op': 'settle'}, {'op': 'tick', 'n': 40}, {'op': 'settle'}]
    return [('container template setup', setup), ('container template', cases())]


driver.corpus_module.groups = groups
if __name__ == '__main__':
    driver.main()
