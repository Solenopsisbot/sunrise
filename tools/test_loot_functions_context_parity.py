#!/usr/bin/env python3
"""Loot functions that read the entity a command runs as, and two that chose or wrote otherwise, in vanilla and in Sunrise.

`/loot loot`, `/loot fish`, `/loot kill`, `/item modify` and `/item replace ... from` run tables and modifiers as a villager,
a named pig, an item, the player and nobody: names and lore with selectors, scores and nbt, `copy_name`, conditions on `this`
and on a tool, and its slots. `enchant_with_levels` without options and `set_attributes` go by seed.
"""
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver


def f(kind, **more):
    return {'type': 'minecraft:' + kind, **more}


SELF = {'selector': '@s'}
LINES = {
    'plain': 'plain',
    'self': SELF,
    'nested': {'text': 'a', 'color': 'red', 'extra': [SELF, {'text': 'b', 'bold': True}]},
    'in a translation': {'translate': 'chat.type.text', 'with': [SELF, 'x']},
    'hover': {'text': 'h', 'hover_event': {'action': 'show_text', 'value': SELF}},
    'click': {'text': 'c', 'click_event': {'action': 'suggest_command', 'command': '/x'}, 'extra': [SELF]},
    'all pigs': {'selector': '@e[type=pig,sort=nearest]', 'separator': {'text': '; ', 'color': 'blue'}},
    'all pigs plainly': {'selector': '@e[type=pig,sort=nearest]'},
    'none found': {'selector': '@e[type=ghast]'},
    'the nearest': {'selector': '@e[type=!player,distance=0.1..,sort=nearest,limit=1]'},
    'wildcard score': {'score': {'name': '*', 'objective': 'o'}},
    'own score': {'score': {'name': '@s', 'objective': 'o'}},
    'no score': {'score': {'name': '@s', 'objective': 'none'}},
    'named score': {'score': {'name': 'someone', 'objective': 'o'}},
    'two scored': {'score': {'name': '@e[type=pig]', 'objective': 'o'}},
    'two scored inside': {'text': 'q', 'extra': [{'score': {'name': '@e[type=pig]', 'objective': 'o'}}, SELF]},
    'own data': {'nbt': 'Tags', 'entity': '@s'},
    'own data plainly': {'nbt': 'Tags[0]', 'entity': '@s', 'plain': True},
    'storage': {'nbt': 'a', 'storage': 't:s'},
    'storage read as text': {'nbt': 'b', 'storage': 't:s', 'interpret': True},
    'block here': {'nbt': 'id', 'block': '~ ~-1 ~'},
    # Only as lore: the client shows a key by its own name in a message.
    'key': {'keybind': 'key.jump', 'extra': [SELF]},
}
ATTRIBUTE = {'attribute': 'minecraft:armor', 'id': 'fixture:a', 'amount': f('uniform', min=1, max=4), 'operation': 'add_value',
             'slot': 'hand'}
SECOND = {'attribute': 'minecraft:luck', 'id': 'fixture:b', 'amount': 2, 'operation': 'add_multiplied_base', 'slot': ['head', 'feet']}
MADE = {
    'levels': [f('enchant_with_levels', levels=30)],
    'low levels': [f('enchant_with_levels', levels=f('uniform', min=5, max=19))],
    'table levels': [f('enchant_with_levels', levels=30, options='#minecraft:in_enchanting_table')],
    'one attribute': [f('set_attributes', modifiers=[ATTRIBUTE])],
    'two attributes': [f('set_attributes', modifiers=[ATTRIBUTE, SECOND], replace=False)],
    'changed attribute': [f('set_attributes', modifiers=[{**ATTRIBUTE, 'attribute': 'attack_damage', 'id': 'base_attack_damage'}], replace=False)],
    'same id, other attribute': [f('set_attributes', modifiers=[{**ATTRIBUTE, 'attribute': 'armor', 'id': 'base_attack_damage'}], replace=False)],
    'same attribute twice': [f('set_attributes', modifiers=[ATTRIBUTE, SECOND, {**ATTRIBUTE, 'amount': 7}], replace=False)],
    'added attributes': [f('set_components', components={'minecraft:attribute_modifiers': [{
        'type': 'minecraft:armor', 'id': 'fixture:z', 'amount': 1.0, 'operation': 'add_value'}]}),
        f('set_attributes', modifiers=[SECOND], replace=False)],
}
PIG = f('entity_properties', entity='this', predicate={'minecraft:entity_type': 'minecraft:pig'})
DATA = f('entity_properties', entity='this', predicate={'nbt': '{Tags:["p"]}'})
TOOL = f('match_tool', predicate={'items': 'minecraft:stick'})
READ = {f'name, {name}': f('set_name', name=line, entity='this') for name, line in LINES.items() if name != 'key'}
READ.update({f'lore, {name}': f('set_lore', lore=['first', line], mode='append', entity='this') for name, line in LINES.items()
             if name in ('self', 'nested', 'wildcard score', 'two scored', 'own data', 'key')})
READ.update({
    'name, nobody asked': f('set_name', name=SELF),
    'name, the attacker': f('set_name', name=SELF, entity='attacker'),
    'item name': f('set_name', name=SELF, entity='this', target='item_name'),
    'name that reads itself': f('set_name', name={'nbt': 'one', 'storage': 't:s', 'interpret': True}, entity='this'),
    'copied name': f('copy_name', source='this'),
    'copied over a name': f('sequence', functions=[f('set_name', name='old'), f('copy_name', source='this')]),
    'attacker name': f('copy_name', source='attacker'),
    'if a pig': f('set_count', count=2, condition=PIG),
    'if tagged': f('set_count', count=2, condition=DATA),
    'if the tool': f('set_count', count=2, condition=TOOL),
})
WHO = {
    'a villager': 'execute as @e[tag=v,limit=1] at @s run ',
    'a named pig': 'execute as @e[tag=p,limit=1] at @s run ',
    'an item': 'execute as @e[tag=i,limit=1] at @s run ',
    'the player': '',
    'a pig from elsewhere': 'execute as @e[tag=p,limit=1] positioned 9 200 9 run ',
}


def tables():
    out = {}
    for name, functions in MADE.items():
        key = 't:' + name.replace(' ', '_')
        out[key] = {'type': 'minecraft:generic', 'random_sequence': key, 'pools': [{'rolls': 1, 'entries': [
            {'type': 'minecraft:item', 'name': 'minecraft:iron_sword', 'modifier': f('sequence', functions=functions)}]}]}
    out['t:named'] = {'pools': [{'rolls': 1, 'entries': [{'type': 'minecraft:item', 'name': 'minecraft:stick',
                                                          'modifier': READ['name, self']}]}]}
    out['t:nested'] = {'pools': [{'rolls': 1, 'entries': [{'type': 'minecraft:loot_table', 'value': 't:named'}]}]}
    return out


def program():
    ops = []

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': text, 'label': label})

    def read(label):
        cmd('/data get block 0 200 0 Items', f'{label}: after')

    for text in ('/gamerule spawn_mobs false', '/gamerule show_advancement_messages false', '/gamemode survival @s',
                 '/tp @s 2.5 200 0.5', '/forceload add 0 0'):
        cmd(text, 'world')
    ops.append({'op': 'tick', 'n': 40})
    still = 'NoAI:1b,NoGravity:1b,Silent:1b'
    cmd('/summon villager 2 200 2 {Tags:["v"],' + still + ',UUID:[I;0,0,0,5],VillagerData:{profession:"mason",level:2,type:"plains"}}', 'v')
    cmd('/summon pig 4 200 2 {Tags:["p"],' + still + ',UUID:[I;0,0,0,6],CustomName:{text:"Ann",color:"gold"}}', 'p')
    cmd('/summon pig 6 200 2 {Tags:["q"],' + still + ',UUID:[I;0,0,0,7]}', 'q')
    cmd('/summon item 8 200 2 {Tags:["i"],NoGravity:1b,Age:-32768s,PickupDelay:32767s,UUID:[I;0,0,0,8],Item:{id:"minecraft:dirt",count:1}}', 'i')
    cmd('/scoreboard objectives add o dummy', 'scores')
    for who, score in (('@e[tag=v]', 5), ('@e[tag=p]', 6), ('@s', 9), ('someone', 11), ('*', 1)):
        cmd(f'/scoreboard players set {who} o {score}', 'scores')
    cmd('/data merge storage t:s {a:[1b,"two",{c:3}],b:{text:"told",color:"green"}}', 'storage')
    # Text that reads itself: by its value, its separator and its hover text, then twice, which only a count ends.
    own = '{nbt:"%s",storage:"t:s",interpret:true%s}'
    once = {'one': own % ('one', ''), 'sep': own % ('sep', ',separator:' + own % ('sep', '')),
            'hover': '{text:"h",hover_event:{action:"show_text",value:' + own % ('hover', '') + '}}',
            'below': '{text:"b",extra:[' + own % ('below', '') + ']}', 'args': '{translate:"%s!",with:[' + own % ('args', '') + ']}'}
    once['two'] = '{text:"",extra:[' + own % ('two', '') + ',' + own % ('two', '') + ']}'
    for name, value in once.items():
        cmd('/data merge storage t:s {' + name + ':' + value + '}', 'reads itself')
        cmd('/tellraw @s ' + own % (name, ''), f'reads itself, {name}')
    # Read as text, a value that does not resolve is left out and logged; the rest of the message stays.
    many = '{score:{name:"@e",objective:"o"}}'
    cmd('/data merge storage t:s {many:' + many + ',deep:{text:"d",extra:[' + many + ',"e"]},list:["x",' + many + ',"y"]}', 'not resolved')
    for path in ('many', 'deep', 'list[]'):
        value = '{nbt:"%s",storage:"t:s",interpret:true}' % path
        cmd('/tellraw @s {text:"<",extra:[' + value + ',">"]}', f'not resolved, {path}')
        cmd('/tellraw @s {text:"<",extra:[' + value.replace('}', ',separator:"|"}') + ',">"]}', f'not resolved, {path}, separated')
        for who, run in (('a player', ''), ('a pig', 'execute as @e[tag=p] run ')):
            cmd('/item replace entity @s hotbar.8 with stick', 'not resolved')
            cmd(f'/{run}item modify entity @p hotbar.8 {{type:"set_name",entity:"this",name:{value}}}', f'not resolved, {path}, name by {who}')
            cmd('/data get entity @s Inventory', f'not resolved, {path}, name by {who}: after')
    cmd('/tellraw @s ' + many, 'not resolved, itself')
    cmd('/tellraw @s {object:"atlas",sprite:"item/stick",fallback:{selector:"@s"}}', 'an object')
    cmd('/setblock 2 199 2 barrel', 'under the villager')
    cmd('/setblock 0 200 0 chest', 'chest')

    for name in MADE:
        key = 't:' + name.replace(' ', '_')
        for seed in range(12 if 'level' in name else 3):
            label = f'{name}, {seed}'
            cmd(f'/random reset {key} {seed} false false', label)
            cmd('/item replace block 0 200 0 container.* with air', label)
            cmd(f'/loot replace block 0 200 0 container.0 loot {key}', label)
            read(label)
            cmd(f'/random value 0..1000000000 {key}', f'{label}: next draw')

    for name, function in READ.items():
        text = json.dumps(function)
        table = json.dumps({'pools': [{'rolls': 1, 'entries': [{'type': 'item', 'name': 'stick', 'modifier': function}]}]})
        for who, run in WHO.items():
            label = f'{name}, {who}'
            cmd('/item replace block 0 200 0 container.* with air', label)
            cmd(f'/{run}loot replace block 0 200 0 container.0 loot {table}', f'{label}, loot')
            cmd(f'/{run}loot replace block 0 200 0 container.1 fish {table} 4 200 4 stick', f'{label}, fish')
            cmd('/item replace block 0 200 0 container.2 with stick', label)
            cmd('/item replace block 0 200 0 container.3 with stick[custom_name="was",lore=["zero"]]', label)
            cmd(f'/{run}item modify block 0 200 0 container.2 {text}', f'{label}, modify')
            cmd(f'/{run}item modify block 0 200 0 container.3 {text}', f'{label}, modify a named one')
            cmd(f'/{run}item replace block 0 200 0 container.4 from block 0 200 0 container.3 {text}', f'{label}, from')
            read(label)
    for key in ('t:named', 't:nested'):
        for who, run in WHO.items():
            label = f'{key}, {who}'
            cmd(f'/{run}loot replace block 0 200 0 container.0 loot {key}', label)
            read(label)

    # The slots of the entity that runs it, and a bundle it holds.
    cmd('/give @s stone 7', 'slots')
    cmd('/item replace entity @s hotbar.3 with bundle[bundle_contents=[{id:"stick",count:3},{id:"dirt",count:2}]]', 'slots')
    cmd('/item replace entity @e[tag=v] weapon.mainhand with apple 3', 'slots')
    for source in ('{type:"slot_range",source:"this",slots:"hotbar.0"}', '{type:"slot_range",source:"this",slots:"weapon.mainhand"}',
                   '{type:"contents",component:"bundle_contents",slot_source:{type:"slot_range",source:"this",slots:"hotbar.3"}}'):
        for who, run in WHO.items():
            if who == 'an item':
                continue
            label = f'{source}, {who}'
            cmd('/item replace block 0 200 0 container.* with air', label)
            cmd(f'/{run}loot insert 0 200 0 loot {{pools:[{{rolls:1,entries:[{{type:"slots",slot_source:{source}}}]}}]}}', label)
            read(label)
    # A name read while the same command changes what it reads: one stack, as a name of all of them doubles with each slot.
    cmd('/item replace entity @s hotbar.0 with stick', 'as it changes')
    cmd('/item replace entity @s hotbar.1 with stick', 'as it changes')
    seen = json.dumps(f('set_name', name={'nbt': 'Inventory[0].components', 'entity': '@s'}, entity='this'))
    cmd(f'/item modify entity @s hotbar.* {seen}', 'as it changes')
    cmd('/data get entity @s Inventory', 'as it changes: after')
    # Nobody runs it.
    cmd('/kill @e[tag=p]', 'gone')
    cmd(f'/execute as @e[tag=p] run item modify block 0 200 0 container.0 {json.dumps(READ["name, self"])}', 'gone')
    return ops


def main():
    driver.corpus_module.advancement_loot_fixtures = lambda names: ({}, tables())
    driver.corpus_module.groups = lambda: [('loot functions and the entity they run as', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
