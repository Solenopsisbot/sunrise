#!/usr/bin/env python3
"""The components a container keeps of the item that placed it, in vanilla and in Sunrise.

The player places each container from an item with components it has no field for. They are read back, cloned, moved, cloned
over a container with others and taken through a structure template.
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver


def commands(label, *lines):
    return [{'op': 'cmd', 'cmd': line, 'label': label} for line in lines]


KEPT = [
    '', '[custom_data={a:1}]', '[custom_data={a:1,b:{c:[1,2]}},lore=["x","y"]]', '[max_stack_size=7]', '[!max_stack_size]',
    '[custom_data={},rarity=epic]', '[custom_data={a:1},custom_name="n",lock={items:"minecraft:stick"}]', '[item_name="i",enchantment_glint_override=true]',
    '[custom_data={a:1},block_entity_data={id:"minecraft:KIND",CustomName:"b"}]',
]
KINDS = {'copper_chest': 'chest'}
BLOCKS = ['chest', 'copper_chest', 'barrel', 'dispenser', 'hopper', 'crafter', 'furnace', 'brewing_stand', 'beacon', 'shulker_box',
          'jukebox', 'lectern', 'ender_chest', 'enchanting_table', 'daylight_detector']


def cases():
    ops = []
    for block in BLOCKS:
        for data in KEPT:
            item = block + data.replace('KIND', KINDS.get(block, block))
            ops += commands(item, '/setblock 2 200 2 air', '/item replace entity @s weapon.mainhand with ' + item)
            ops += [{'op': 'use_block', 'pos': [2, 199, 2], 'face': 1, 'sequence': 1}]
            ops += commands(
                item, '/data get block 2 200 2', '/clone 2 200 2 2 200 2 4 200 2', '/data get block 4 200 2',
                '/clone 4 200 2 4 200 2 6 200 2 replace move', '/data get block 6 200 2',
                '/data merge block 2 200 2 {CustomName:"m"}', '/data get block 2 200 2',
                # Over a container that keeps others, and with one that keeps none.
                f'/setblock 4 200 2 {block}', '/clone 4 200 2 4 200 2 6 200 2', '/data get block 6 200 2',
                '/clone 2 200 2 2 200 2 6 200 2', '/data get block 6 200 2',
                '/setblock 2 199 2 structure_block[mode=save]{mode:"SAVE",name:"sunrise:kept",sizeX:1,sizeY:1,sizeZ:1,posX:0,posY:1,posZ:0}',
                '/setblock 2 199 3 redstone_block', '/place template sunrise:kept 8 200 2', '/data get block 8 200 2',
                '/setblock 2 199 3 stone', '/setblock 2 199 2 stone',
                '/setblock 4 200 2 air', '/setblock 6 200 2 air', '/setblock 8 200 2 air', '/item replace entity @s weapon.mainhand with air')
    return ops


GIVEN = ['{"minecraft:custom_data":{a:1}}', '{"minecraft:custom_data":{b:2},"minecraft:rarity":"epic"}', '{}', '{custom_data:{a:1}}', '{"!minecraft:rarity":{}}',
         '{"minecraft:max_stack_size":7b}', '{"minecraft:nothing":1}', '{"minecraft:custom_data":{a:1},"minecraft:rarity":"none"}', '5', '[]']


def written():
    """The commands that write a block's data replace the components it keeps, or empty them."""
    ops = []
    at = 'block 2 200 2'
    for block in BLOCKS:
        item = block + '[custom_data={kept:1},rarity=epic]'
        for given in GIVEN:
            label = f'{block} given {given}'
            for line in (f'/setblock 2 200 2 {block}{{components:{given}}}', f'/setblock 2 200 2 {block}{{}}',
                         f'/setblock 2 200 2 {block}{{components:{given}}} replace', f'/fill 2 200 2 2 200 2 {block}{{components:{given}}}',
                         f'/data merge {at} {{components:{given}}}', f'/data modify {at} components set value {given}'):
                ops += commands(label, '/setblock 2 200 2 air', '/item replace entity @s weapon.mainhand with ' + item)
                ops += [{'op': 'use_block', 'pos': [2, 199, 2], 'face': 1, 'sequence': 1}]
                ops += commands(label, line, f'/data get {at}', line, f'/data get {at}')
        label = f'{block} removed'
        for path in ('components', 'components."minecraft:custom_data"', 'components."minecraft:custom_data".kept', 'components."minecraft:nothing"'):
            ops += commands(label, '/setblock 2 200 2 air', '/item replace entity @s weapon.mainhand with ' + item)
            ops += [{'op': 'use_block', 'pos': [2, 199, 2], 'face': 1, 'sequence': 1}]
            ops += commands(label, f'/data remove {at} {path}', f'/data get {at}', f'/data remove {at} {path}', f'/data get {at}')
    return ops + commands('end', '/setblock 2 200 2 air', '/item replace entity @s weapon.mainhand with air')


def groups():
    setup = commands('setup', '/forceload add 0 0', '/gamemode creative @s', '/fill 0 199 0 15 199 15 stone', '/tp @s 2.5 200 5.5')
    setup += [{'op': 'wait_chunks', 'chunks': [[0, 0]]}, {'op': 'settle'}, {'op': 'tick', 'n': 40}, {'op': 'settle'}]
    return [('container components setup', setup), ('container components', cases()), ('container components written', written())]


driver.corpus_module.groups = groups
if __name__ == '__main__':
    driver.main()
