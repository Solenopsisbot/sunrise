#!/usr/bin/env python3
"""The item test of a loot table, in vanilla and in Sunrise: a function's `item_filter` and the condition `match_tool`.

Every component test, with and without its namespace, on an item that has the component and on one without it; exact
components beside them; `items` as an id, a list and a tag. A value the reader refuses isn't here: both refuse the
command, but not in the same words.
"""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

ITEMS = {
    'dyed_color': 'leather_boots[dyed_color=255]',
    'map_id': 'filled_map[map_id=3]',
    'max_stack_size': 'apple',
    'unbreakable': 'iron_sword[unbreakable={}]',
    'custom_data': 'stick[custom_data={a:1}]',
    'damage': 'iron_sword[damage=5]',
    'enchantments': 'iron_sword[enchantments={sharpness:3}]',
    'stored_enchantments': 'enchanted_book[stored_enchantments={sharpness:3}]',
    'potion_contents': 'potion[potion_contents=swiftness]',
    'container': 'barrel[container=[{slot:0,item:{id:"stone",count:3}}]]',
    'bundle_contents': 'bundle[bundle_contents=[{id:"stone",count:3}]]',
    'firework_explosion': 'firework_star[firework_explosion={shape:"star"}]',
    'fireworks': 'firework_rocket[fireworks={flight_duration:2b}]',
    'writable_book_content': 'writable_book[writable_book_content={pages:["a"]}]',
    'written_book_content': 'written_book[written_book_content={title:"t",author:"b",pages:["a"]}]',
    'attribute_modifiers': 'stick[attribute_modifiers=[{type:"armor",id:"x",amount:2,operation:"add_value"}]]',
    'trim': 'iron_helmet[trim={material:"gold",pattern:"coast"}]',
    'jukebox_playable': 'music_disc_cat',
    'villager/variant': 'villager_spawn_egg[villager/variant="desert"]',
}
TESTS = {
    'dyed_color': ['{}', '{rgb:1}'],
    'map_id': ['{}'],
    'max_stack_size': ['{}'],
    'unbreakable': ['{}'],
    'custom_data': ['{a:1}', '{a:2}'],
    'damage': ['{damage:5}', '{damage:{min:6}}', '{durability:{min:1}}', '{durability:{max:1}}'],
    'enchantments': [
        '[{enchantments:"sharpness",levels:3}]',
        '[{enchantments:"minecraft:sharpness",levels:{min:4}}]',
        '[{enchantments:"smite"}]',
        '[{levels:{min:1}}]',
    ],
    'stored_enchantments': ['[{enchantments:"minecraft:sharpness",levels:3}]', '[{enchantments:"minecraft:smite"}]'],
    'potion_contents': [
        '{potions:"swiftness"}',
        '{potions:["minecraft:strength"]}',
        '{effects:{size:1}}',
        '{effects:{contains:[{speed:{duration:3600}}]}}',
        '{effects:{contains:[{speed:{amplifier:1}}]}}',
        '{effects:{contains:[{"minecraft:poison":{}}]}}',
    ],
    'container': ['{items:{size:1}}', '{items:{size:2}}', '{items:{contains:[{items:"stone"}]}}', '{items:{contains:[{items:"dirt"}]}}'],
    'bundle_contents': ['{items:{size:1}}', '{items:{size:2}}', '{items:{contains:[{items:"minecraft:dirt"}]}}'],
    'firework_explosion': ['{shape:"star"}', '{shape:"burst"}', '{has_trail:true}', '{has_trail:false}', '{has_twinkle:false}'],
    'fireworks': ['{flight_duration:2}', '{flight_duration:{min:3}}'],
    'writable_book_content': ['{pages:{size:1}}', '{pages:{size:2}}'],
    'written_book_content': ['{title:"t"}', '{title:"u"}', '{resolved:false}', '{resolved:true}'],
    'attribute_modifiers': ['{modifiers:{size:1}}', '{modifiers:{size:2}}', '{modifiers:{contains:[{slot:"any"}]}}', '{modifiers:{contains:[{slot:"head"}]}}'],
    'trim': ['{material:"gold"}', '{material:"iron"}'],
    'jukebox_playable': ['{song:"cat"}', '{song:"blocks"}', '{}'],
    'villager/variant': ['"desert"', '"snow"'],
}

# Exact components, beside a test and alone.
EXACT = (
    ('stick[custom_data={a:1}]', 'components:{custom_data:{a:1}}'),
    ('stick[custom_data={a:1,b:2}]', 'components:{custom_data:{a:1}}'),
    ('stick[custom_data={a:1}]', 'predicates:{custom_data:"{a:1}"}'),
    ('stick', 'predicates:{custom_data:"{}"}'),
    ('apple', 'components:{max_stack_size:64}'),
    ('apple', 'components:{"minecraft:max_stack_size":16}'),
    ('iron_sword[damage=5]', 'components:{damage:5},predicates:{damage:{damage:{min:2}}}'),
    ('apple', 'count:1,components:{max_stack_size:64}'),
    ('stick', 'items:"stick"'),
    ('stick', 'items:["stick"]'),
    ('stick', 'items:["minecraft:stone","minecraft:stick"]'),
    ('stick', 'items:"#planks"'),
    ('oak_planks', 'items:"#minecraft:planks"'),
    ('stick', 'items:"stone"'),
)


def cases():
    """An item and the test it is put to."""
    for name, item in ITEMS.items():
        for own in item, 'stick':
            for test in TESTS[name]:
                for key in name, 'minecraft:' + name:
                    yield own, '{predicates:{"%s":%s}}' % (key, test)
    for own, test in EXACT:
        yield own, '{%s}' % test


def as_json(snbt):
    # Quotes every bare key; what is in quotes already stays.
    return json.loads(re.sub(r'"[^"]*"|[a-z_]+(?=:)', lambda m: m[0] if m[0][0] == '"' else f'"{m[0]}"', snbt))


# The block's table drops one stick for each test its tool passes, named after it.
TOOL_TESTS = list(dict.fromkeys(test for _, test in cases()))
SPONGE = {
    'type': 'minecraft:block',
    'pools': [
        {
            'rolls': 1,
            'condition': {'type': 'minecraft:match_tool', 'predicate': as_json(test)},
            'entries': [{'type': 'minecraft:item', 'name': 'minecraft:stick', 'modifier': {'type': 'minecraft:set_name', 'name': str(i)}}],
        }
        for i, test in enumerate(TOOL_TESTS)
    ],
}


def program():
    ops = []

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': text, 'label': label})

    cmd('/gamerule spawn_mobs false', 'no spawns')
    cmd('/forceload add 0 0', 'load')
    ops.append({'op': 'tick', 'n': 40})
    cmd('/setblock 0 200 0 barrel', 'barrel')
    for own, test in cases():
        n = f'{test} on {own}'
        cmd(f'/item replace block 0 200 0 container.0 with {own}', n + ': item')
        modifier = '{type:"filtered",item_filter:%s,on_pass:{type:"set_name",name:"pass"},on_fail:{type:"set_name",name:"fail"}}' % test
        cmd(f'/item modify block 0 200 0 container.0 {modifier}', n + ': filter')
        cmd('/data get block 0 200 0 Items[0].components."minecraft:custom_name"', n + ': read')
    cmd('/setblock 0 205 0 sponge', 'sponge')
    for tool in dict.fromkeys(own for own, _ in cases()):
        cmd('/data merge block 0 200 0 {Items:[]}', f'mined with {tool}: empty')
        cmd(f'/loot replace block 0 200 0 container.0 27 mine 0 205 0 {tool}', f'mined with {tool}')
        cmd('/data get block 0 200 0 Items', f'mined with {tool}: read')
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'loot-item-filter')]
    install = driver.install_datapack_fixtures

    def with_table(world, *args, **kwargs):
        install(world, *args, **kwargs)
        path = Path(world) / 'datapacks/command-selector-fixture/data/minecraft/loot_table/blocks/sponge.json'
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(SPONGE), encoding='utf-8')

    driver.install_datapack_fixtures = with_table
    # The pack is written only when there is something in it.
    driver.corpus_module.advancement_loot_fixtures = lambda names: ({}, {'fixture:none': {'type': 'minecraft:generic', 'pools': []}})
    driver.corpus_module.groups = lambda: [('loot item filter', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
