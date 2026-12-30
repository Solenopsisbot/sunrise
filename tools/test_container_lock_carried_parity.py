#!/usr/bin/env python3
"""A container's lock on its way through an item, a clone and a drop, in vanilla and in Sunrise.

Each lockable block is placed by the player from an item with a lock, in its own component and in its block entity data, then
cloned, moved and cloned over another. A clone takes the lock and the hopper cooldown of its source, also when it has none.
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

STICK = 'lock:{items:"minecraft:stick"}'
DIRT = 'lock:{items:"minecraft:dirt"}'
# The type of the block entity of each block that is not its own.
KINDS = {'red_shulker_box': 'shulker_box', 'copper_chest': 'chest'}
LOCKED = [
    'chest', 'trapped_chest', 'copper_chest', 'barrel', 'dispenser', 'dropper', 'hopper', 'crafter', 'furnace', 'smoker',
    'blast_furnace', 'brewing_stand', 'beacon', 'shulker_box', 'red_shulker_box',
]
ITEMS = [
    '', '[lock={items:"minecraft:stick"}]', '[lock={}]', '[lock={count:2},custom_name="a"]',
    '[block_entity_data={id:"minecraft:KIND",lock:{items:"minecraft:stick"}}]',
    '[block_entity_data={id:"minecraft:KIND",lock:{items:"minecraft:stick"},CustomName:"b"},lock={items:"minecraft:dirt"},custom_name="c"]',
]


def commands(label, *lines):
    return [{'op': 'cmd', 'cmd': line, 'label': label} for line in lines]


def placed():
    ops = []
    for block in LOCKED:
        for data in ITEMS:
            item = block + data.replace('KIND', KINDS.get(block, block))
            ops += commands(item, '/setblock 2 200 2 air', '/item replace entity @s weapon.mainhand with ' + item)
            ops += [{'op': 'use_block', 'pos': [2, 199, 2], 'face': 1, 'sequence': 1}]
            ops += commands(
                item, '/data get block 2 200 2',
                '/clone 2 200 2 2 200 2 4 200 2', '/data get block 4 200 2',
                '/clone 4 200 2 4 200 2 6 200 2 replace move', '/data get block 6 200 2', '/data get block 4 200 2',
                '/clone 2 200 2 2 200 2 6 200 2', '/data get block 6 200 2',
                '/setblock 4 200 2 air', '/setblock 6 200 2 air', '/item replace entity @s weapon.mainhand with air')
    return ops


def cloned():
    ops = []
    for block in ['chest', 'hopper', 'barrel', 'furnace', 'beacon']:
        ops += commands(
            block, '/setblock 2 200 2 air', f'/setblock 2 200 2 {block}{{{STICK},CustomName:"x"}}',
            f'/setblock 4 200 2 {block}{{{DIRT}}}', '/clone 4 200 2 4 200 2 2 200 2', '/data get block 2 200 2',
            '/setblock 4 200 2 air', f'/setblock 4 200 2 {block}', '/clone 4 200 2 4 200 2 2 200 2', '/data get block 2 200 2',
            '/setblock 4 200 2 air', '/setblock 2 200 2 air')
    ops += commands(
        'loot table', f'/setblock 2 200 2 chest{{{STICK},LootTable:"minecraft:chests/igloo_chest",LootTableSeed:5L}}',
        '/clone 2 200 2 2 200 2 4 200 2', '/data get block 4 200 2', '/data get block 2 200 2',
        '/setblock 4 200 2 air', '/setblock 2 200 2 air')
    ops += commands(
        'cooldown', f'/setblock 2 200 2 hopper{{TransferCooldown:7,{STICK}}}', '/clone 2 200 2 2 200 2 4 200 2', '/data get block 4 200 2',
        '/setblock 2 200 2 air', '/setblock 2 200 2 hopper', '/clone 2 200 2 2 200 2 4 200 2', '/data get block 4 200 2',
        '/setblock 4 200 2 air', '/setblock 2 200 2 air')
    return ops


def dropped():
    ops = []
    for block in ['chest', 'shulker_box', 'barrel', 'furnace', 'hopper', 'beacon']:
        ops += commands(
            block, f'/setblock 2 200 2 {block}{{{STICK},CustomName:"x"}}', '/item replace entity @s weapon.mainhand with air',
            '/loot replace entity @s weapon.mainhand mine 2 200 2 diamond_pickaxe', '/data get entity @s SelectedItem', '/setblock 2 200 2 air')
    return ops


def groups():
    setup = commands('setup', '/forceload add 0 0', '/gamemode creative @s', '/fill 0 199 0 15 199 15 stone', '/tp @s 2.5 200 5.5')
    setup += [{'op': 'wait_chunks', 'chunks': [[0, 0]]}, {'op': 'settle'}, {'op': 'tick', 'n': 40}, {'op': 'settle'}]
    return [('container lock setup', setup), ('container lock placed', placed()), ('container lock cloned', cloned()), ('container lock dropped', dropped())]


driver.corpus_module.groups = groups
if __name__ == '__main__':
    driver.main()
