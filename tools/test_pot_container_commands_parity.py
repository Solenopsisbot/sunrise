#!/usr/bin/env python3
"""`/loot insert`, `/item` and `execute if items` reach a decorated pot's slot.

`DecoratedPotBlockEntity` is a `ContainerSingleItem`: `BlockItemAccessor.getContainer` asks only for a `Container`, so
a pot has the slot `container.0`. The commands run in vanilla and in Sunrise on an empty pot, one with an item, a full
one and one with a loot table, and `/loot insert` on hoppers full of one item; `/data get block` and a comparator read the result (`setTheItem` doesn't call
`setChanged`, `/loot insert` does).
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

POT = '4 200 4'
LOOT = 'LootTable:"minecraft:blocks/dirt"'
CONTENTS = [
    ('empty', ''),
    ('one', '{item:{id:"minecraft:stone",count:1}}'),
    ('full', '{item:{id:"minecraft:stone",count:64}}'),
    ('named', '{item:{id:"minecraft:stone",count:2,components:{"minecraft:custom_name":"a"}}}'),
    ('loot', '{' + LOOT + '}'),
]


def drop(item, count=1, limit=None):
    modifiers = [f'{{type:"minecraft:set_count",count:{count}}}'] if count != 1 else []
    if limit:
        modifiers.append(f'{{type:"minecraft:set_components",components:{{"minecraft:max_stack_size":{limit}}}}}')
    modifier = f',modifier:[{",".join(modifiers)}]' if modifiers else ''
    return f'loot {{pools:[{{rolls:1,entries:[{{type:"minecraft:item",name:"minecraft:{item}"{modifier}}}]}}]}}'


COMMANDS = [
    ('insert stone', [f'loot insert {POT} {drop("stone")}'] * 2),
    ('insert stacks', [f'loot insert {POT} {drop("stone", 40)}'] * 2),
    ('insert dirt', [f'loot insert {POT} {drop("dirt")}']),
    ('replace', [f'item replace block {POT} container.0 with stone 64']),
    ('replace air', [f'item replace block {POT} container.0 with air']),
    ('replace all', [f'item replace block {POT} container.* with dirt 3']),
    ('no such slot', [f'item replace block {POT} container.1 with dirt']),
    ('from pot', [f'item replace block 6 200 4 container.0 from block {POT} container.0']),
    ('modify', [f'item modify block {POT} container.0 {{type:"minecraft:set_count",count:7}}']),
    ('loot replace', [f'loot replace block {POT} container.0 {drop("dirt")}']),
    ('if items', [f'execute if items block {POT} container.0 stone', f'execute if items block {POT} container.* *',
                  f'execute if items block {POT} container.1 *']),
]


def program():
    ops = []

    def cmd(text, label, result=None):
        op = {'op': 'cmd', 'cmd': '/' + text, 'label': label}
        if result is not None:
            op['expect_result'] = result
        ops.append(op)

    cmd('gamerule spawn_mobs false', 'no spawns')
    cmd('forceload add 0 0', 'force', 1)
    ops.append({'op': 'settle', 'required_chunks': [[0, 0]]})
    cmd('fill 2 199 2 8 199 8 stone', 'floor')
    for content, nbt in CONTENTS:
        for name, commands in COMMANDS:
            label = f'{content}, {name}'
            cmd('setblock 6 200 4 chest', label + ': chest')
            cmd(f'setblock {POT} decorated_pot{nbt}', label + ': pot', 1)
            cmd('setblock 4 200 5 comparator[facing=north]', label + ': comparator')
            ops.append({'op': 'tick', 'n': 4})
            for text in commands:
                cmd(text, label)
                cmd(f'data get block {POT} item', label + ': item')
            cmd(f'data get block {POT} LootTable', label + ': table')
            cmd('data get block 6 200 4 Items', label + ': chest items')
            ops.append({'op': 'tick', 'n': 4})
            cmd('data get block 4 200 5 OutputSignal', label + ': comparator reads')
            cmd('fill 4 200 4 6 200 5 air', label + ': clear')
            cmd('kill @e[type=item]', label + ': drops')
    # `container.*` puts the stack in one slot only.
    for count, item, slots in [(count, item, slots) for slots in (('*',), range(5))
                               for count, item in ((64, 'stone'), (63, 'stone'), (64, 'dirt'))]:
        for each in (1, 40, 64):
            label = f'hopper with {len(slots)} slots of {count} {item}, insert {each}'
            cmd(f'setblock {POT} hopper[enabled=false]', label + ': hopper', 1)
            cmd('setblock 4 200 5 comparator[facing=north]', label + ': comparator')
            for slot in slots:
                cmd(f'item replace block {POT} container.{slot} with {item} {count}', label + ': fill', 1)
            for _ in range(2):
                cmd(f'loot insert {POT} {drop("stone", each)}', label)
                cmd(f'data get block {POT} Items', label + ': items')
            ops.append({'op': 'tick', 'n': 4})
            cmd('data get block 4 200 5 OutputSignal', label + ': comparator reads')
            cmd('fill 4 200 4 6 200 5 air', label + ': clear')
            cmd('kill @e[type=item]', label + ': drops')
    # A stack's own `max_stack_size` is the limit, not its kind's.
    for block in ('decorated_pot', 'hopper[enabled=false]', 'chest', 'furnace'):
        for limit in (16, 99):
            for held in (10, limit - 1, limit):
                for each in (10, limit):
                    label = f'{block}: {held} held of {limit}, insert {each}'
                    cmd(f'setblock {POT} {block}', label, 1)
                    cmd(f'item replace block {POT} container.0 with stone[max_stack_size={limit}] {held}', label, 1)
                    for loot_limit in (limit, None):
                        cmd(f'loot insert {POT} {drop("stone", each, loot_limit)}', f'{label}, loot limit {loot_limit}')
                        for path in ('item.count', *(f'Items[{n}].count' for n in range(4))):
                            cmd(f'data get block {POT} {path}', f'{label}, loot limit {loot_limit}: {path}')
                    cmd(f'setblock {POT} air', label + ': clear')
                    cmd('kill @e[type=item]', label + ': drops')
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'pot-container-commands')]
    driver.corpus_module.groups = lambda: [('pot container commands', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
