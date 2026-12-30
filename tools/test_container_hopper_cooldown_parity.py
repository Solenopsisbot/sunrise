#!/usr/bin/env python3
"""The transfer cooldown of a hopper placed by an item or a structure template, in vanilla and in Sunrise.
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver


def commands(label, *lines):
    return [{'op': 'cmd', 'cmd': line, 'label': label} for line in lines]


COOLDOWNS = ['', 'TransferCooldown:7', 'TransferCooldown:40', 'TransferCooldown:0', 'TransferCooldown:-5', 'TransferCooldown:12b', 'TransferCooldown:9.7d',
             'TransferCooldown:20,Items:[{Slot:0b,id:"minecraft:stone",count:9}]', 'CustomName:"x"']


def watched(label, pos):
    ops = []
    for wait in (1, 1, 5, 14):
        ops += commands(label, f'/data get block {pos}') + [{'op': 'tick', 'n': wait}]
    return ops + commands(label, f'/data get block {pos}')


def cases():
    ops = []
    for data in COOLDOWNS:
        item = f'hopper[block_entity_data={{id:"minecraft:hopper",{data}}}]' if data else 'hopper'
        # The first hopper leaves a cooldown behind it.
        for before in ('air', 'hopper{TransferCooldown:30}'):
            label = f'{item} after {before}'
            ops += commands(label, '/setblock 2 200 2 air', f'/setblock 2 200 2 {before}', '/setblock 2 200 2 air',
                            '/item replace entity @s weapon.mainhand with ' + item)
            ops += [{'op': 'use_block', 'pos': [2, 199, 2], 'face': 1, 'sequence': 1}] + watched(label, '2 200 2')
            ops += commands(label, '/item replace entity @s weapon.mainhand with air')
        label = f'template of {{{data}}}'
        ops += commands(
            label, '/setblock 2 200 2 air', f'/setblock 2 200 2 hopper{{{data}}}',
            '/setblock 2 199 2 structure_block[mode=save]{mode:"SAVE",name:"sunrise:kept",sizeX:1,sizeY:1,sizeZ:1,posX:0,posY:1,posZ:0}',
            '/setblock 2 199 3 redstone_block', '/setblock 5 200 2 hopper{TransferCooldown:30}', '/place template sunrise:kept 5 200 2')
        ops += watched(label, '5 200 2')
        ops += commands(label, '/setblock 2 199 3 stone', '/setblock 2 199 2 stone', '/setblock 2 200 2 air', '/setblock 5 200 2 air')
    return ops


def order():
    """The order a template's block entities tick in: a hopper beside, above and below what it moves items with."""
    ops = []
    full = 'Items:[{Slot:0b,id:"minecraft:raw_iron",count:3},{Slot:1b,id:"minecraft:coal",count:2}]'
    columns = {
        'under a furnace': ('hopper', 'furnace{%s,cooking_time_spent:195s,cooking_total_time:200s,lit_time_remaining:900s,lit_total_time:1600s}' % full),
        'over a furnace': ('furnace{cooking_total_time:200s,lit_time_remaining:900s,lit_total_time:1600s}',
                           'hopper{Items:[{Slot:0b,id:"minecraft:raw_iron",count:3}],TransferCooldown:3}'),
        'under a hopper': ('hopper', 'hopper{Items:[{Slot:0b,id:"minecraft:stone",count:5}],TransferCooldown:2}'),
        'over a hopper': ('hopper{TransferCooldown:4}', 'hopper{Items:[{Slot:0b,id:"minecraft:stone",count:5}],TransferCooldown:4}'),
    }
    for name, (low, high) in columns.items():
        label = 'template with a hopper ' + name
        ops += commands(
            label, f'/setblock 2 201 2 {low}', f'/setblock 2 202 2 {high}',
            '/setblock 2 200 2 structure_block[mode=save]{mode:"SAVE",name:"sunrise:order",sizeX:1,sizeY:2,sizeZ:1,posX:0,posY:1,posZ:0}',
            '/setblock 2 200 3 redstone_block', '/place template sunrise:order 5 200 2')
        for wait in range(24):
            ops += [{'op': 'tick', 'n': 1}] + commands(f'{label} +{wait}', '/data get block 5 200 2', '/data get block 5 201 2')
        ops += commands(label, *(f'/setblock {at} air' for at in ('2 200 3', '2 200 2', '2 202 2', '2 201 2', '5 201 2', '5 200 2')))
    return ops


def groups():
    setup = commands('setup', '/forceload add 0 0', '/gamemode creative @s', '/fill 0 199 0 15 199 15 stone', '/tp @s 2.5 200 5.5')
    setup += [{'op': 'wait_chunks', 'chunks': [[0, 0]]}, {'op': 'settle'}, {'op': 'tick', 'n': 40}, {'op': 'settle'}]
    return [('container hopper cooldown setup', setup), ('container hopper cooldown', cases()), ('container hopper order', order())]


driver.corpus_module.groups = groups
if __name__ == '__main__':
    driver.main()
