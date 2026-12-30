#!/usr/bin/env python3
"""A number typed in an inline loot table, modifier, predicate, slot source or number provider.

It is a number where a number is read and a flag where a flag is read, and it keeps its type where the game keeps NBT."""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

BYTES = ['0b', '1b', '2b', '5b', '-1b', 'true', 'false']
TYPES = ['5b', '5s', '5', '5L', '5f', '5d', '[B;5b]', '[I;5]', '[L;5L]', '[5b]', '[5]', '{b:5s}', '"5"']
FLAGS = ['0b', '1b', '2b', '256', '0.5f', '0.0d', '-1b', '0L', 'true']


def flags_and_counts():
    ops = []

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': text, 'label': label})

    cmd('/forceload add 0 0', 'load')
    ops.append({'op': 'tick', 'n': 40})
    cmd('/setblock 0 200 0 barrel', 'barrel')
    cmd('/scoreboard objectives add t dummy', 'objective')
    for b in BYTES:
        entry = '{type:"item",name:"stick"%s}'
        tables = {
            'rolls': '{pools:[{rolls:%s,entries:[%s]}]}' % (b, entry % ''),
            'bonus rolls': '{pools:[{rolls:1,bonus_rolls:%s,entries:[%s]}]}' % (b, entry % ''),
            'uniform': '{pools:[{rolls:{type:"uniform",min:%s,max:%s},entries:[%s]}]}' % (b, b, entry % ''),
            'weight': '{pools:[{rolls:1,entries:[%s]}]}' % (entry % f',weight:{b}'),
            'count': '{pools:[{rolls:1,entries:[%s]}]}' % (entry % (',modifier:{type:"set_count",count:%s}' % b)),
            'count add': '{pools:[{rolls:1,entries:[%s]}]}' % (entry % (',modifier:{type:"set_count",count:3,add:%s}' % b)),
            'limit': '{pools:[{rolls:1,entries:[%s]}]}' % (entry % (',modifier:[{type:"set_count",count:9},{type:"limit_count",limit:{max:%s}}]' % b)),
            'chance': '{pools:[{rolls:1,predicate:{type:"random_chance",chance:%s},entries:[%s]}]}' % (b, entry % ''),
            # A repair cost is never negative, so this one goes without its sign.
            'component': '{pools:[{rolls:1,entries:[%s]}]}' % (entry % (',modifier:{type:"set_components",components:{repair_cost:%s}}' % b.replace('-', ''))),
            'flag component': '{pools:[{rolls:1,entries:[%s]}]}' % (entry % (',modifier:{type:"set_components",components:{enchantment_glint_override:%s}}' % b)),
            'custom data': '{pools:[{rolls:1,entries:[%s]}]}' % (entry % (',modifier:{type:"set_components",components:{custom_data:{a:%s}}}' % b)),
        }
        for name, table in tables.items():
            cmd('/data merge block 0 200 0 {Items:[]}', f'{name} {b}: empty')
            cmd('/loot replace block 0 200 0 container.0 loot ' + table, f'{name} {b}: set')
            cmd('/data get block 0 200 0 Items', f'{name} {b}: read')
        cmd('/data merge block 0 200 0 {Items:[{Slot:0b,id:"stick",count:9}]}', f'modify {b}: stick')
        cmd('/item modify block 0 200 0 container.0 {type:"set_count",count:%s}' % b, f'modify {b}: set')
        cmd('/data get block 0 200 0 Items', f'modify {b}: read')
        cmd('/execute if predicate {type:"random_chance",chance:%s}' % b, f'predicate {b}: chance')
        cmd('/execute if predicate {type:"weather_check",raining:%s}' % b, f'predicate {b}: raining')
        cmd('/execute if predicate {type:"value_check",value:%s,range:%s}' % (b, b), f'predicate {b}: value')
        for value in (b, '{type:"constant",value:%s}' % b, '{type:"add",inputs:[%s,3]}' % b):
            cmd(f'/compute default integer {value}', f'compute {b}: {value}')
            cmd(f'/compute default float {value}', f'compute float {b}: {value}')
    return ops


def stored_nbt():
    ops = []

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': text, 'label': label})

    cmd('/forceload add 0 0', 'load')
    ops.append({'op': 'tick', 'n': 40})
    cmd('/setblock 0 200 0 barrel', 'barrel')
    cmd('/summon marker 0 201 0 {Tags:["m"]}', 'marker')
    cmd('/summon sheep 3 200 0 {Tags:["sheep"],NoAI:1b,NoGravity:1b,Sheared:1b,Age:-9000}', 'sheep')
    cmd('/summon pig 5 200 0 {Tags:["pig"],NoAI:1b,NoGravity:1b,active_effects:[{id:"speed",duration:-1,amplifier:1b,ambient:1b}]}', 'pig')

    def put(name, modifier):
        cmd('/data merge block 0 200 0 {Items:[]}', f'{name}: empty')
        cmd('/loot replace block 0 200 0 container.0 loot {pools:[{rolls:1,entries:[{type:"item",name:"stick",modifier:%s}]}]}' % modifier, f'{name}: set')
        cmd('/data get block 0 200 0 Items', f'{name}: read')

    for t in TYPES:
        data = '{a:%s}' % t
        put(f'component {t}', '{type:"set_components",components:{custom_data:%s}}' % data)
        put(f'custom data {t}', '{type:"set_custom_data",tag:%s}' % data)
        put(f'inner stack {t}', '{type:"set_components",components:{container:[{slot:0,item:{id:"stone",components:{custom_data:%s}}}]}}' % data)
        put(f'entity data {t}', '{type:"set_components",components:{entity_data:{id:"pig",a:%s}}}' % t)
        cmd('/item modify block 0 200 0 container.0 {type:"set_custom_data",tag:{c:%s}}' % t, f'modify {t}: set')
        cmd('/data get block 0 200 0 Items', f'modify {t}: read')
        cmd('/data merge entity @e[tag=m,limit=1] {data:{a:%s}}' % t, f'marker {t}: set')
        cmd('/data merge block 0 200 0 {Items:[{Slot:0b,id:"stick",components:{custom_data:%s}}]}' % data, f'held {t}: set')
        cmd('/setblock 2 200 0 barrel{Items:[{Slot:0b,id:"stick",count:1,components:{custom_data:%s,entity_data:{id:"pig",a:%s}}}]}' % (data, t), f'other {t}: set')
        for u in TYPES:
            pattern = '{a:%s}' % u
            where = f'{t} against {u}'
            cmd('/execute if predicate {type:"entity_properties",entity:"this",predicate:{nbt:{data:%s}}}' % pattern, f'nbt {where}: no entity')
            cmd('/execute as @e[tag=m] if predicate {type:"entity_properties",entity:"this",predicate:{nbt:{data:%s}}}' % pattern, f'nbt {where}: test')
            if u in ('5b', '5s', '5', '[I;5]', '{b:5s}', t):
                cmd('/item modify block 0 200 0 container.0 {type:"filtered",item_filter:{predicates:{"minecraft:custom_data":%s}},on_pass:{type:"set_count",count:2},on_fail:{type:"set_count",count:3}}' % pattern, f'filter {where}: set')
                cmd('/data get block 0 200 0 Items[0].count', f'filter {where}: read')
                cmd('/item modify block 0 200 0 container.0 {type:"filtered",item_filter:{components:{custom_data:%s}},on_pass:{type:"set_count",count:4},on_fail:{type:"set_count",count:5}}' % pattern, f'exact {where}: set')
                cmd('/data get block 0 200 0 Items[0].count', f'exact {where}: read')
                cmd('/execute if predicate {type:"location_check",offsetX:0,predicate:{position:{y:{min:-999}}}}', f'place {where}: control')
                cmd('/execute positioned 2 200 0 if predicate {type:"location_check",predicate:{block:{nbt:{Items:[{components:{"minecraft:custom_data":%s}}]}}}}' % pattern, f'block {where}: nbt')
                cmd('/execute if slots block 2 200 0 {type:"filtered",slot_source:{type:"slot_range",slots:"container.0"},item_filter:{predicates:{custom_data:%s}}}' % pattern, f'slots {where}: filter')
                cmd('/execute if slots block 2 200 0 {type:"filtered",slot_source:{type:"slot_range",slots:"container.0"},item_filter:{components:{entity_data:{id:"pig",a:%s}}}}' % u, f'slots {where}: entity data')
    for name, value in {'entity data': '"{id:pig,a:5s}"', 'bucket entity data': '"{a:5s}"', 'block entity data': '"{id:chest,a:5s}"', 'custom data': '"{a:5s}"'}.items():
        put(f'text {name}', '{type:"set_components",components:{%s:%s}}' % (name.replace(' ', '_'), value))
        cmd('/data merge block 0 200 0 {Items:[{Slot:0b,id:"stick",components:{%s:%s}}]}' % (name.replace(' ', '_'), value), f'text {name}: held')
        cmd('/data get block 0 200 0 Items', f'text {name}: held read')
    for f in FLAGS:
        for name, modifier in {
            'add': '{type:"set_count",count:3,add:%s}' % f,
            'glint': '{type:"set_components",components:{enchantment_glint_override:%s}}' % f,
            'trail': '{type:"set_firework_explosion",trail:%s}' % f,
            'lore byte': '{type:"set_lore",mode:"append",lore:[{translate:"a",with:["b"],bold:%s}]}' % f,
        }.items():
            put(f'flag {name} {f}', modifier)
        cmd('/execute if predicate {type:"weather_check",raining:%s}' % f, f'flag raining {f}: test')
        for how in ('/compute default integer', '/compute default float', '/data modify storage t v set compute default integer'):
            cmd(how + ' {type:"conditional",condition:{type:"weather_check",raining:%s},on_true:3,on_false:4}' % f, f'flag {how} {f}')
        for who in ('sheep', 'pig'):
            for name, test in {
                'baby': 'flags:{is_baby:%s}', 'fire': 'flags:{is_on_fire:%s}', 'sheared': '"type_specific/sheep":{sheared:%s}',
                'ambient': 'effects:{speed:{ambient:%s}}', 'visible': 'effects:{speed:{visible:%s}}', 'sky': 'location:{can_see_sky:%s}',
                'amplifier': 'effects:{speed:{amplifier:{min:%s}}}', 'far': 'distance:{absolute:{max:%s}}', 'height': 'location:{position:{x:{min:%s}}}',
            }.items():
                cmd('/execute as @e[tag=%s] at @s if predicate {type:"entity_properties",entity:"this",predicate:{%s}}' % (who, test % f), f'flag {who} {name} {f}')
        cmd('/execute positioned 3 200 0 if predicate {type:"location_check",predicate:{can_see_sky:%s}}' % f, f'flag sky {f}: test')
        cmd('/execute if slots block 2 200 0 {type:"limit_slots",limit:%s,slot_source:{type:"slot_range",slots:"container.*"}}' % f, f'flag limit {f}: test')
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'loot-typed-numbers')]
    driver.corpus_module.groups = lambda: [('flags and counts', flags_and_counts()), ('stored nbt', stored_nbt())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
