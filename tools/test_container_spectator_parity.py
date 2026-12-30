#!/usr/bin/env python3
"""What a spectator's click opens, in vanilla and in Sunrise: blocks, boats and minecarts, and the window id it takes.

`ServerPlayerGameMode.useItemOn` and `Player.interactOn` open a spectator the menu of whatever provides one and do nothing else.
A container that still waits for its loot refuses, and the refused menu has used up its window id.
"""
import sys
import uuid
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

LOOT = 'LootTable:"minecraft:chests/igloo_chest",LootTableSeed:5L'
BOOK = '{Book:{id:"minecraft:writable_book",components:{"minecraft:writable_book_content":{pages:["a","b"]}}}}'
COPPER = [f'{wax}{age}copper_chest' for wax in ('', 'waxed_') for age in ('', 'exposed_', 'weathered_', 'oxidized_')]
BLOCKS = [
    'anvil', 'chipped_anvil', 'damaged_anvil', 'beacon', 'cartography_table', 'crafting_table', 'enchanting_table', 'grindstone', 'loom',
    'smithing_table', 'stonecutter', *COPPER, 'chest', 'trapped_chest', 'barrel', 'hopper', 'dispenser', 'dropper', 'furnace',
    'blast_furnace', 'smoker', 'brewing_stand', 'shulker_box', 'lime_shulker_box', 'lectern[has_book=true]' + BOOK, 'lectern', 'ender_chest',
    'jukebox', 'chiseled_bookshelf', 'decorated_pot', 'oak_shelf', 'composter', 'fletching_table', 'command_block', 'oak_sign', 'cake', 'stone',
    f'chest{{{LOOT}}}', f'barrel{{{LOOT}}}', f'dispenser{{{LOOT}}}', f'copper_chest{{{LOOT}}}', f'shulker_box{{{LOOT}}}',
    'chest{lock:{items:"minecraft:stick"}}', 'beacon{lock:{items:"minecraft:stick"}}', 'barrel{lock:{items:"minecraft:stick"},%s}' % LOOT,
]
HALVES = [(a, b) for a in ('', f'{{{LOOT}}}') for b in ('', f'{{{LOOT}}}')]
WOODS = ['oak', 'spruce', 'birch', 'jungle', 'acacia', 'cherry', 'dark_oak', 'pale_oak', 'mangrove']
ENTITIES = [f'{wood}_chest_boat' for wood in WOODS] + [
    'bamboo_chest_raft', 'oak_boat', 'bamboo_raft', 'chest_minecart', 'hopper_minecart', 'minecart', 'furnace_minecart', 'tnt_minecart',
    'command_block_minecart', 'item_frame', 'armor_stand', 'villager', 'wandering_trader', 'donkey', 'horse', 'pig', 'allay',
]
ROLLS = ('oak_chest_boat', 'bamboo_chest_raft', 'chest_minecart', 'hopper_minecart')


def groups():
    def cmd(line, label):
        return {'op': 'cmd', 'cmd': line, 'label': label}

    def look(label):
        return [{'op': 'menu_state', 'label': label}, {'op': 'window_state', 'label': label}]

    def use(x, label):
        return [{'op': 'use_block', 'pos': [x, 200, 2], 'face': 1, 'sequence': 1, 'label': label}]

    def after(label, close=True):
        """The window, then the id that the next one takes."""
        out = look(label) + ([{'op': 'close_menu'}] if close else [])
        return out + use(2, label) + look(label + ', next') + [{'op': 'close_menu'}]
    ops = [cmd(line, 'setup') for line in (
        '/forceload add 0 0', '/gamerule spawn_mobs false', '/fill 0 199 0 15 199 15 stone', '/setblock 2 200 2 barrel', '/tp @s 4.5 200 4.5')]
    ops += [{'op': 'wait_chunks', 'chunks': [[0, 0]]}, {'op': 'settle'}, {'op': 'tick', 'n': 40}, {'op': 'settle'}]
    for mode in ('spectator', 'creative'):
        ops.append(cmd(f'/gamemode {mode} @s', mode))
        for block in BLOCKS:
            # The oracle counts no slots of a lectern's menu, which has no inventory.
            label = f'{mode} {block}'
            ops += [cmd('/fill 4 200 2 7 201 2 air', label), cmd(f'/setblock 5 200 2 {block}', label)]
            ops += use(5, label) + (after(label) if '[has_book' not in block else [
                {'op': 'window_state', 'label': label}, {'op': 'close_menu'}] + use(2, label) + look(label + ', next') + [{'op': 'close_menu'}])
            ops.append(cmd('/data get block 5 200 2', label))
        for kind in ('chest', 'copper_chest'):
            for left, right in HALVES:
                for x in (5, 6):
                    label = f'{mode} double {kind} {left}|{right} at {x}'
                    ops += [cmd('/fill 4 200 2 7 201 2 air', label), cmd(f'/setblock 5 200 2 {kind}[type=left,facing=north]{left}', label),
                            cmd(f'/setblock 6 200 2 {kind}[type=right,facing=north]{right}', label)]
                    ops += use(x, label) + after(label)
                    ops += [cmd(f'/data get block {at} 200 2 LootTable', label) for at in (5, 6)]
        # A menu that is open when the refused one is asked for closes.
        for block in (f'chest{{{LOOT}}}', 'crafting_table', 'stone'):
            label = f'{mode} barrel, then {block}'
            ops += [cmd('/fill 4 200 2 7 201 2 air', label), cmd(f'/setblock 5 200 2 {block}', label)]
            ops += use(2, label) + look(label + ', first') + use(5, label) + after(label, close=False)
    ops.append(cmd('/fill 4 200 2 7 201 2 air', 'entities'))
    number = 0
    for mode in ('spectator', 'survival'):
        ops.append(cmd(f'/gamemode {mode} @s', mode))
        for kind, nbt in [(kind, '') for kind in ENTITIES] + [(kind, LOOT + ',') for kind in ROLLS]:
            if mode == 'survival' and kind not in ROLLS:
                continue
            number += 1
            who = uuid.UUID(int=(5231 << 96) | number)
            ints = [int.from_bytes(who.bytes[at:at + 4], 'big', signed=True) for at in range(0, 16, 4)]
            label = f'{mode} {kind} {nbt}'
            ops += [cmd(f'/summon {kind} 5.5 200 2.5 {{{nbt}UUID:[I;{",".join(map(str, ints))}],NoAI:1b,NoGravity:1b,Tags:[seen]}}', label)]
            # Out of spectator mode a boat with a free seat is boarded instead.
            if mode == 'survival' and 'minecart' not in kind:
                ops.append(cmd('/kill @e[tag=seen]', label))
                continue
            click = {'op': 'entity_interact', 'uuid': str(who)}
            ops += [click] + after(label)
            # A spectator's client sends one click for each hand, and the second window replaces the first.
            both = label + ', both hands'
            ops += [click] + look(both + ', first') + [dict(click, off_hand=True)] + look(both)
            ops += [{'op': 'tick', 'n': 2}] + after(both + ', two ticks later')
            ops += [cmd('/data get entity @e[tag=seen,limit=1] LootTable', label), cmd('/execute on vehicle run say riding', label),
                    cmd('/kill @e[tag=seen]', label), {'op': 'tick', 'n': 1}]
    return [('container spectator', ops)]


driver.corpus_module.groups = groups
if __name__ == '__main__':
    driver.main()
