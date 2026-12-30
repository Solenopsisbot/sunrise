#!/usr/bin/env python3
"""A component value keeps the number type its codec writes, whichever way it reached the stack.

A component is decoded where it is set and encoded again where it is read, so `max_stack_size:16b` is `16` in `/data get`. Each
value here is written with bytes, shorts, ints, longs, floats and doubles in the `set_components` of an inline loot table, in the
item argument of a command and in the data of a summoned item, in vanilla and in Sunrise, and read back.
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

# item, component, value with # for each number, numbers
VALUES = [
    ('stick', 'max_stack_size', '#', (16,)), ('stick', 'repair_cost', '#', (5,)),
    ('iron_sword', 'max_damage', '#', (300,)), ('iron_sword', 'damage', '#', (7,)), ('iron_sword', 'repair_cost', '#', (0,)),
    ('stick', 'enchantment_glint_override', '#', (1,)), ('stick', 'enchantable', '{value:#}', (3,)),
    ('stick', 'food', '{nutrition:#,saturation:#,can_always_eat:#}', (2, 3, 1)),
    ('stick', 'consumable', '{consume_seconds:#,has_consume_particles:#}', (2, 0)),
    ('stick', 'use_cooldown', '{seconds:#}', (2,)), ('stick', 'dyed_color', '#', (77,)), ('stick', 'map_id', '#', (9,)),
    ('stick', 'minimum_attack_charge', '#', (1,)), ('stick', 'ominous_bottle_amplifier', '#', (2,)),
    ('stick', 'weapon', '{item_damage_per_attack:#,disable_blocking_for_seconds:#}', (2, 3)),
    ('stick', 'tool', '{default_mining_speed:#,damage_per_block:#,rules:[{blocks:"minecraft:stone",speed:#}]}', (2, 3, 4)),
    ('stick', 'custom_model_data', '{floats:[#],colors:[#]}', (2, 3)),
    ('stick', 'potion_contents', '{custom_color:#,custom_effects:[{id:"speed",duration:#,amplifier:#}]}', (2, 90, 1)),
    ('stick', 'fireworks', '{flight_duration:#,explosions:[{shape:"star",colors:[I;5],has_trail:#}]}', (2, 1)),
    ('stick', 'enchantments', '{sharpness:#}', (3,)), ('stick', 'stored_enchantments', '{sharpness:#}', (3,)),
    ('stick', 'attribute_modifiers', '[{type:"armor",id:"a:b",amount:#,operation:"add_value"}]', (3,)),
    ('stick', 'use_effects', '{speed_multiplier:#,can_sprint:#}', (1, 1)),
    ('stick', 'attack_range', '{min_reach:#,max_reach:#}', (1, 3)), ('stick', 'suspicious_stew_effects', '[{id:"speed",duration:#}]', (9,)),
    ('stick', 'container', '[{slot:#,item:{id:"stone",count:#}}]', (3, 5)), ('stick', 'bundle_contents', '[{id:"stone",count:#}]', (5,)),
    ('stick', 'custom_data', '{a:#}', (5,)), ('stick', 'equippable', '{slot:"head",dispensable:#}', (1,)),
]
KINDS = ['b', 's', '', 'L', 'f', 'd']
# Values that round, and values equal to the codec's default or to the item's own.
ROUNDED = [
    ('stick', 'repair_cost', '5.9f'), ('stick', 'repair_cost', '-5.9f'), ('stick', 'max_stack_size', '16.9d'),
    ('stick', 'max_stack_size', '-1.5f'), ('stick', 'max_stack_size', '64'), ('stick', 'max_stack_size', '64b'),
    ('stick', 'max_stack_size', '99.9f'), ('stick', 'max_stack_size', '0.9f'), ('iron_sword', 'max_damage', '250s'),
    ('iron_sword', 'damage', '0b'), ('iron_sword', 'damage', '3.7d'), ('stick', 'repair_cost', '0.5f'),
    ('stick', 'rarity', '"common"'), ('stick', 'item_model', '"stick"'), ('stick', 'enchantments', '{}'),
    ('stick', 'food', '{nutrition:2.9f,saturation:1.5d}'), ('stick', 'consumable', '{}'),
    ('stick', 'consumable', '{animation:"drink",on_consume_effects:[{type:"apply_effects",effects:[{id:"speed",duration:5b}],probability:1}]}'),
    ('apple', 'food', '{nutrition:4b,saturation:2.4d}'), ('stick', 'tooltip_display', '{hide_tooltip:1}'),
    ('stick', 'lore', '[{text:"a"}]'), ('stick', 'item_name', '{text:"a",bold:1}'), ('stick', 'lodestone_tracker', '{tracked:1}'),
    ('stick', 'use_remainder', '{id:"stone",count:2b,components:{max_stack_size:9b}}'), ('stick', 'use_remainder', '{id:"stone",count:1b}'),
    ('stick', 'death_protection', '{death_effects:[{type:"clear_all_effects"}]}'), ('stick', 'profile', '{name:"a"}'),
    ('stick', 'bundle_contents', '[{id:"stone",count:5.9f,components:{max_stack_size:64.9f}}]'),
    ('stick', 'lock', '{count:3b}'), ('stick', 'block_entity_data', '{id:"barrel",a:3b}'), ('stick', 'can_break', '{blocks:"stone"}'),
    *(('stick', 'fireworks', '{flight_duration:%s}' % n) for n in ('200', '-56b', '255s', '256', '-1L', '300.9f')),
    ('stick', 'villager_food', '{nutrition:7b}'), ('stick', 'cooking_fuel', '{burn_time:7b,speed_multiplier:1b}'), ('stick', 'dye', '"red"'),
]
# Vanilla refuses these. Only the item argument does so here too: a loot table and block data still take them.
REFUSED = {('repair_cost', '-5.9f'), ('max_stack_size', '-1.5f'), ('max_stack_size', '0.9f')}


def ways(item, component, value):
    every = {
        'loot': '/loot replace block 0 200 0 container.0 loot {pools:[{rolls:1,entries:[{type:"item",name:"%s",modifier:'
                '{type:"set_components",components:{"minecraft:%s":%s}}}]}]}' % (item, component, value),
        'argument': f'/item replace block 0 200 0 container.0 with {item}[{component}={value}]',
        'data': '/data merge block 0 200 0 {Items:[{Slot:0b,id:"%s",count:1,components:{"minecraft:%s":%s}}]}' % (item, component, value)}
    if (component, value) in REFUSED:
        return {'argument': every['argument']}
    return every


def program():
    ops = []

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': text, 'label': label})

    cmd('/gamerule spawn_mobs false', 'no spawns')
    cmd('/forceload add 0 0', 'load the barrel')
    ops.append({'op': 'tick', 'n': 40})
    cmd('/setblock 0 200 0 barrel', 'barrel')
    for item, component, shape, numbers in VALUES:
        for kind in KINDS if numbers else KINDS[:1]:
            value = shape
            if numbers:
                for n in numbers:
                    value = value.replace('#', f'{n}{kind}', 1)
            name = f'{item} {component} {kind or "i"}'
            for way, text in ways(item, component, value).items():
                cmd(text, f'{name} {way}: set')
                cmd('/data get block 0 200 0 Items[0]', f'{name} {way}: read')
                cmd('/item replace block 0 200 0 container.0 with air', f'{name} {way}: empty')
    for item, component, value in ROUNDED:
        name = f'{item} {component} {value}'
        for way, text in ways(item, component, value).items():
            cmd(text, f'{name} {way}: set')
            cmd('/data get block 0 200 0 Items[0]', f'{name} {way}: read')
            cmd('/item replace block 0 200 0 container.0 with air', f'{name} {way}: empty')
    # Two ways of writing one value are one item.
    cmd('/setblock 2 200 0 chest', 'chest')
    cmd('/setblock 2 201 0 hopper', 'hopper')
    for one, other in [('16b', '16'), ('16b', '16.9d'), ('16L', '16s'), ('16', '16b')]:
        a, b = (f'stick[max_stack_size={v}]' for v in (one, other))
        name = f'{one} and {other}'
        cmd(f'/item replace block 2 200 0 container.0 with {a} 3', name + ': first')
        cmd(f'/item replace block 2 200 0 container.5 with {b} 3', name + ': second')
        for test in (a, b):
            cmd(f'/execute if items block 2 200 0 container.* {test}', f'{name}: find {test}')
        cmd('/loot insert 2 200 0 loot {pools:[{rolls:1,entries:[{type:"item",name:"stick",modifier:{type:"set_components",'
            'components:{max_stack_size:%s}}}]}]}' % other, name + ': insert')
        cmd('/data get block 2 200 0 Items', name + ': inserted')
        cmd('/data merge block 2 200 0 {Items:[{Slot:0b,id:"stick",count:3,components:{max_stack_size:%s}}]}' % one, name + ': below')
        cmd('/data merge block 2 201 0 {TransferCooldown:0,Items:[{Slot:0b,id:"stick",count:4,components:{max_stack_size:%s}}]}' % other, name + ': above')
        ops.append({'op': 'tick', 'n': 60})
        cmd('/data get block 2 200 0 Items', name + ': through the hopper')
        cmd('/data merge block 2 200 0 {Items:[]}', name + ': empty')
        cmd('/data merge block 2 201 0 {Items:[]}', name + ': empty hopper')
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'component-number-types')]
    driver.corpus_module.groups = lambda: [('component number types', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
