"""Loot that fills a bundle, in vanilla 26.3 and in Sunrise."""
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import test_command_exec_parity as driver


def program():
    ops = []

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': text, 'label': label})
    cmd('/gamerule spawn_mobs false', 'no spawns')
    cmd('/gamerule show_advancement_messages false', 'no advancements')
    cmd('/forceload add 0 0', 'loaded')
    ops.append({'op': 'tick', 'n': 40})
    cmd('/setblock 5 200 5 barrel', 'a barrel')

    def item(name, count=1, components=''):
        return f'{{id:"{name}",count:{count}{",components:" + components if components else ""}}}'
    insides = {
        'one kind twice': (item('stick', 2), item('stick', 3)),
        'three kinds': (item('stick', 2), item('dirt', 3), item('ender_pearl', 4)),
        'a kind around another': (item('stick', 2), item('dirt', 3), item('stick', 4)),
        'apart by a component': (item('stick', 2), item('stick', 3, '{"minecraft:item_model":"minecraft:stone"}'), item('stick', 4)),
        'one sword': (item('iron_sword'),),
        'named and not': (item('stick', 2, '{"minecraft:custom_name":"a"}'), item('stick', 2)),
        'a bundle inside': (item('bundle', 1, '{"minecraft:bundle_contents":[{id:"minecraft:stick",count:9}]}'), item('stick', 5)),
        'full of dirt': (item('dirt', 60), item('stick', 4)),
        'pearls': (item('ender_pearl', 15), item('snowball', 1)),
        'nothing': (),
    }
    changes = {
        'as they are': '{type:"set_damage",damage:0}',
        'one more': '{type:"set_count",count:1,add:true}',
        'forty': '{type:"set_count",count:40}',
        'none': '{type:"set_count",count:0}',
        'dirt': '{type:"set_item",item:"dirt"}',
        'a shulker box': '{type:"set_item",item:"shulker_box"}',
        'a sword': '{type:"set_item",item:"iron_sword"}',
        'only sticks': '{type:"filtered",item_filter:{items:"minecraft:stick"},on_fail:{type:"discard"}}',
        'a name': '{type:"set_components",components:{"minecraft:custom_name":"b"}}',
    }
    for holder in ('bundle', 'red_bundle', 'stick', 'shulker_box'):
        for name, inside in insides.items():
            contents = ','.join(inside)
            for change, modifier in changes.items():
                label = f'{holder}, {name}, {change}'
                cmd(f'/item replace block 5 200 5 container.0 with {holder}[bundle_contents=[{contents}]]', label)
                cmd(f'/item modify block 5 200 5 container.0 {{type:"modify_contents",component:"bundle_contents",modifier:{modifier}}}', label)
                cmd('/data get block 5 200 5 Items', f'{label}: after')
    entries = {
        'one': ['{type:"item",name:"stick",modifier:{type:"set_count",count:3}}'],
        'the same twice': ['{type:"item",name:"stick",modifier:{type:"set_count",count:3}}', '{type:"item",name:"stick"}'],
        'four kinds': [f'{{type:"item",name:"{n}"}}' for n in ('stick', 'dirt', 'ender_pearl', 'stone')],
        'too much': [f'{{type:"item",name:"{n}",modifier:{{type:"set_count",count:30}}}}' for n in ('stick', 'dirt', 'stone')],
        'pearls and dirt': ['{type:"item",name:"ender_pearl",modifier:{type:"set_count",count:10}}', '{type:"item",name:"dirt",modifier:{type:"set_count",count:64}}'],
        'a sword, then sticks': ['{type:"item",name:"iron_sword"}', '{type:"item",name:"stick"}'],
        'sticks, then a sword': ['{type:"item",name:"stick"}', '{type:"item",name:"iron_sword"}'],
        'a box and a stick': ['{type:"item",name:"shulker_box"}', '{type:"item",name:"stick"}'],
        'bundles': ['{type:"item",name:"bundle"}', '{type:"item",name:"bundle"}', '{type:"item",name:"stick"}'],
        'more than a stack': ['{type:"item",name:"stick",modifier:{type:"set_count",count:150}}'],
        'none': ['{type:"empty"}'],
    }
    for component in ('bundle_contents', 'container', 'charged_projectiles'):
        for holder in ('bundle', 'bundle[bundle_contents=[{id:"minecraft:dirt",count:7}]]', 'stick', 'crossbow'):
            for name, list_ in entries.items():
                label = f'{holder}, {component}, {name}'
                cmd(f'/item replace block 5 200 5 container.0 with {holder}', label)
                cmd(f'/item modify block 5 200 5 container.0 {{type:"set_contents",component:"{component}",entries:[{",".join(list_)}]}}', label)
                cmd('/data get block 5 200 5 Items', f'{label}: after')
    # A selected stack, and a second fill.
    for n in range(3):
        cmd('/item replace block 5 200 5 container.0 with bundle', f'twice {n}')
        for k in range(n + 1):
            cmd('/item modify block 5 200 5 container.0 {type:"set_contents",component:"bundle_contents",entries:[{type:"item",name:"stick"},{type:"item",name:"dirt"}]}', f'twice {n} {k}')
            cmd('/data get block 5 200 5 Items', f'twice {n} {k}: after')
    return ops


driver.corpus_module.groups = lambda: [('loot fills a bundle', program())]


if __name__ == '__main__':
    raise SystemExit(driver.main())
