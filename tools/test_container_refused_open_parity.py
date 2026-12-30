#!/usr/bin/env python3
"""A window that is open when the player uses another block, in vanilla and in Sunrise.

`ServerPlayer.openMenu` closes the open window before it asks the block for its menu. So a locked container, or a chest that a
spectator may not roll, closes it and opens nothing, while a covered chest, which has no menu to ask for, leaves it open.
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

LOCK = '{lock:{items:"minecraft:stick"}}'
LOOT = 'LootTable:"minecraft:chests/igloo_chest",LootTableSeed:5L'
LOCKED = [
    'chest', 'trapped_chest', 'barrel', 'dispenser', 'dropper', 'hopper', 'crafter', 'furnace', 'smoker', 'blast_furnace',
    'brewing_stand', 'beacon', 'shulker_box',
]
# What is used: a name, the block, the one beside it and the one above it.
USED = [(f'{block} locked', block + LOCK, '', '') for block in LOCKED] + [
    ('double left', 'chest[type=left,facing=north]' + LOCK, 'chest[type=right,facing=north]', ''),
    ('double right', 'chest[type=left,facing=north]', 'chest[type=right,facing=north]' + LOCK, ''),
    ('chest covered', 'chest', '', 'stone'), ('chest locked covered', 'chest' + LOCK, '', 'stone'),
    ('ender chest covered', 'ender_chest', '', 'stone'), ('ender chest', 'ender_chest', '', ''),
    ('shulker box covered', 'shulker_box[facing=up]', '', 'stone'),
    ('shulker box locked covered', 'shulker_box[facing=up]' + LOCK, '', 'stone'),
    ('beacon', 'beacon', '', ''), ('chest', 'chest', '', ''), ('barrel', 'barrel', '', ''), ('stone', 'stone', '', ''), ('lectern', 'lectern', '', ''),
    ('loot', f'chest{{{LOOT}}}', '', ''), ('loot locked', f'chest{{{LOOT},{LOCK[1:-1]}}}', '', ''),
]
OPEN = {'barrel': 27, 'hopper': 5, 'ender_chest': 27, 'crafting_table': 10}


def groups():
    def cmd(line, label):
        return {'op': 'cmd', 'cmd': line, 'label': label}

    def use(x, label):
        return {'op': 'use_block', 'pos': [x, 200, 2], 'face': 1, 'sequence': 1, 'label': label}
    ops = [cmd(line, 'setup') for line in ('/forceload add 0 0', '/fill 0 199 0 15 199 15 stone', '/tp @s 4.5 200 4.5')]
    ops += [{'op': 'wait_chunks', 'chunks': [[0, 0]]}, {'op': 'settle'}, {'op': 'tick', 'n': 40}, {'op': 'settle'}]
    for mode in ('survival', 'creative', 'spectator'):
        ops.append(cmd(f'/gamemode {mode} @s', mode))
        for name, block, beside, above in USED:
            for first, slots in OPEN.items():
                if mode == 'spectator' and (name == 'beacon' or first in ('ender_chest', 'crafting_table') or name in ('beacon locked', 'crafter locked')):
                    continue
                label = f'{mode} {first} then {name}'
                ops += [cmd('/fill 2 200 2 7 201 2 air', label), cmd(f'/setblock 2 200 2 {first}', label), cmd(f'/setblock 5 200 2 {block}', label)]
                if beside:
                    ops.append(cmd(f'/setblock 6 200 2 {beside}', label))
                if above:
                    ops.append(cmd(f'/setblock 5 201 2 {above}', label))
                ops += [use(2, label), {'op': 'menu_state', 'label': label + ', first', 'expect_observation': {'own_slots': slots}}]
                ops += [use(5, label), {'op': 'menu_state', 'label': label + ', then'}]
                if first == 'barrel':
                    ops.append(cmd('/execute if block 2 200 2 barrel[open=true]', label))
                ops += [cmd('/data get block 5 200 2', label), {'op': 'close_menu'}, {'op': 'menu_state', 'label': label + ', closed'}]
    # The key in hand opens it.
    ops += [cmd('/gamemode survival @s', 'key'), cmd('/item replace entity @s weapon.mainhand with stick', 'key')]
    # An open crafter counts its result slot in vanilla and not here, whatever its lock.
    for block in LOCKED:
        if block == 'crafter':
            continue
        ops += [cmd('/fill 2 200 2 7 201 2 air', block + ' key'), cmd('/setblock 5 200 2 ' + block + LOCK, block + ' key')]
        ops += [use(5, block + ' key'), {'op': 'menu_state', 'label': block + ' key'}, {'op': 'close_menu'}]
    return [('container refused open', ops)]


driver.corpus_module.groups = groups
if __name__ == '__main__':
    driver.main()
