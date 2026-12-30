#!/usr/bin/env python3
"""The `~` tests of a command's item predicate, in vanilla and in Sunrise.

Stacks with each component a test can read lie in a barrel, some with trims and a song that only a data pack has. Every test, negated and joined with others too, is asked of each of
them by `/execute if items`, and a few by `/clear` and `/execute if items entity`. Values no codec reads must be refused.
"""
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

STACKS = [
    'stick', 'stick[enchantments={sharpness:3,"minecraft:unbreaking":1}] 5', 'diamond_sword[damage=100,enchantments={sharpness:5}]', 'diamond_sword',
    'enchanted_book[stored_enchantments={mending:1,sharpness:2}]', 'music_disc_13', 'stick[jukebox_playable="cat"]',
    'potion[potion_contents="swiftness"]', 'potion[potion_contents={potion:"long_swiftness",custom_effects:[{id:"speed",amplifier:2b,duration:50,ambient:1b}]}]',
    'splash_potion[potion_contents={custom_effects:[{id:"poison",duration:-1,show_particles:0b}]}]',
    'chest[container=[{slot:0,item:{id:"stick",count:3}}]]', 'shulker_box[container=[{slot:0,item:{id:"stick",count:3}},{slot:5,item:{id:"dirt"}},{slot:6,item:{id:"stick"}}]]',
    'bundle[bundle_contents=[{id:"stick",count:2},{id:"dirt",count:7}]]', 'bundle', 'barrel[container=[{slot:2,item:{id:"stick",components:{custom_data:{a:1}}}}]]', 'crossbow[charged_projectiles=[{id:"arrow"}]]',
    'iron_chestplate[trim={material:"iron",pattern:"coast"}]', 'iron_chestplate[trim={material:"gold",pattern:"vex"}]',
    'firework_star[firework_explosion={shape:"star",colors:[I;1,2],has_trail:1b}]', 'firework_star[firework_explosion={shape:"burst",has_twinkle:1b}]',
    'firework_rocket[fireworks={flight_duration:2b,explosions:[{shape:"star"},{shape:"creeper",has_trail:1b}]}]', 'firework_rocket',
    'writable_book[writable_book_content={pages:["one","two"]}]', 'written_book[written_book_content={title:"T",author:"A",generation:1,pages:["one",{text:"two",color:"red"}],resolved:1b}]', 'written_book[written_book_content={title:"T",author:"B",pages:["x"]}]',
    'stick[attribute_modifiers=[{type:"armor",id:"a:b",amount:2.5,operation:"add_value",slot:"head"},{type:"luck",id:"a:c",amount:1,operation:"add_multiplied_base"}]]',
    'diamond_helmet', 'villager_spawn_egg[villager/variant="desert"]', 'stick[custom_data={a:1,b:[1,2,3],c:{d:"x"}}]', 'stick[max_stack_size=1,max_damage=20,damage=5]',
    'iron_chestplate[trim={material:"pack:ruby",pattern:"pack:zigzag"}]', 'stick[jukebox_playable="pack:tune"]', 'potion[potion_contents="night_vision"]',
]
# What a data pack adds: entries, and tags over its own and the game's.
PACK = {
    'trim_material/ruby': {'palette_id': 'pack:trim/ruby', 'description': {'text': 'Ruby'}},
    'trim_pattern/zigzag': {'asset_id': 'pack:zigzag', 'description': {'text': 'Zigzag'}},
    'jukebox_song/tune': {'sound_event': 'minecraft:music_disc.13', 'description': {'text': 'Tune'}, 'length_in_seconds': 5.0, 'comparator_output': 3},
    'tags/trim_material/gems': {'values': ['pack:ruby', 'minecraft:diamond']},
    'tags/trim_pattern/shapes': {'values': ['pack:zigzag', 'minecraft:vex']},
    'tags/jukebox_song/tunes': {'values': ['pack:tune', 'minecraft:cat']},
    'tags/potion/eyes': {'values': ['minecraft:night_vision']},
    'tags/villager_type/dry': {'values': ['minecraft:desert']},
    'tags/attribute/guards': {'values': ['minecraft:armor']},
}
# A line that does not parse takes its whole function away.
FUNCTIONS = {
    'trims': 'execute if items block 0 201 0 container.* *[trim~{material:"pack:ruby"}]',
    'tags': 'execute if items block 0 201 0 container.* *[jukebox_playable~{song:"#pack:tunes"}]',
    'nope': 'execute if items block 0 201 0 container.* *[trim~{material:"pack:nope"}]',
}
B = '{min:1,max:3}'
TESTS = {
    'count': ['3', '{min:2}', B, '{}'],
    'damage': ['{}', '{damage:100}', '{damage:{min:1}}', '{durability:{max:20}}', '{durability:15,damage:5}'],
    'enchantments': ['[]', '[{}]', '[{enchantments:"sharpness"}]', '[{enchantments:["sharpness","unbreaking"],levels:{min:4}}]', '[{levels:1}]', '[{enchantments:"#in_enchanting_table"}]'],
    'stored_enchantments': ['[]', '[{}]', '[{enchantments:"mending"}]', '[{enchantments:"mending",levels:2}]'],
    'potion_contents': ['"swiftness"', '["swiftness","long_swiftness"]', '{}', '{potions:"long_swiftness"}', '{effects:{}}', '{effects:{size:1}}', '{effects:{contains:[{speed:{}}]}}',
                        '{effects:{contains:[{speed:{amplifier:2}}]}}', '{effects:{contains:[{poison:{duration:{max:0},visible:0b}}]}}', '{effects:{contains:[{"minecraft:speed":{ambient:1b}}]}}',
                        '{potions:"#minecraft:tradeable"}', '{potions:"#pack:eyes"}'],
    'custom_data': ['{}', '{a:1}', '{b:[3,1]}', '{c:{}}', '{a:1b}', '"{a:1}"', '{nope:1}', '{a:1.0d}', '"{a:1b}"', '{b:[]}'],
    'container': ['{}', '{items:{size:1}}', '{items:{size:{min:2}}}', '{items:{contains:[{items:"stick"}]}}', '{items:{contains:[{items:"stick",count:3},{items:"dirt"}]}}', '{items:{count:[{test:{items:"stick"},count:2}]}}', '{items:{contains:[{predicates:{damage:{}}}]}}',
                  '{items:{contains:[{predicates:{custom_data:{a:1}}}]}}', '{items:{contains:[{predicates:{custom_data:{a:1b}}}]}}', '{items:{contains:[{components:{custom_data:{a:1}}}]}}', '{items:{contains:[{components:{custom_data:{a:1b}}}]}}',
                  '{items:{contains:[{components:{max_stack_size:64}}]}}', '{items:{contains:[{components:{max_stack_size:64b}}]}}', '{items:{contains:[{predicates:{max_stack_size:{}}}]}}', '{items:{contains:[{predicates:{max_damage:{}}}]}}', '{junk:1,items:{size:1,junk:2}}'],
    'bundle_contents': ['{}', '{items:{size:2}}', '{items:{size:0}}', '{items:{contains:[{items:["dirt","stone"],count:{min:5}}]}}'],
    'firework_explosion': ['{}', '{shape:"star"}', '{has_trail:1b}', '{has_trail:0b}', '{has_trail:5}', '{has_trail:0.0d}', '{has_twinkle:0b}', '{has_twinkle:1b,shape:"burst"}'],
    'fireworks': ['{}', '{flight_duration:2}', '{flight_duration:{max:1}}', '{explosions:{size:2}}', '{explosions:{contains:[{shape:"creeper",has_trail:1b}]}}'],
    'writable_book_content': ['{}', '{pages:{size:2}}', '{pages:{contains:["one"]}}', '{pages:{contains:["three"]}}'],
    'written_book_content': ['{}', '{pages:{size:2}}', '{pages:{contains:["one"]}}', '{pages:{contains:[{text:"two",color:"red"}]}}', '{author:"A",title:"T"}', '{generation:1}', '{generation:{min:2}}', '{generation:1.9d}', '{generation:{min:0.5f,max:1L}}', '{resolved:1b}', '{resolved:0b}'],
    'attribute_modifiers': ['{}', '{modifiers:{size:2}}', '{modifiers:{contains:[{attribute:"armor"}]}}', '{modifiers:{contains:[{id:"a:b",amount:2.5}]}}', '{modifiers:{contains:[{amount:{min:1.5,max:3},operation:"add_value",slot:"head"}]}}',
                            '{modifiers:{count:[{test:{},count:{min:1}}]}}', '{modifiers:{contains:[{slot:"any"}]}}', '{modifiers:{contains:[{slot:"any",attribute:"armor"}]}}', '{modifiers:{contains:[{attribute:"#pack:guards"}]}}'],
    'trim': ['{}', '{material:"iron"}', '{material:["iron","gold"]}', '{pattern:"vex"}', '{material:"iron",pattern:"coast"}', '{material:"#nope"}',
             '{material:"pack:ruby"}', '{material:["pack:ruby","iron"],pattern:"pack:zigzag"}', '{material:"#pack:gems"}', '{pattern:"#pack:shapes"}'],
    'jukebox_playable': ['{}', '{song:"13"}', '{song:["cat","13"]}', '{song:"cat"}', '{song:"pack:tune"}', '{song:"#pack:tunes"}'],
    'villager/variant': ['"desert"', '["desert","plains"]', '"plains"', '[]', '"minecraft:desert"', '["desert"]', '"#pack:dry"'],
    # A component without a test of its own asks for its presence.
    'max_stack_size': ['{}', '3', '"x"'], 'dyed_color': ['{}'], 'unbreakable': ['{}'], 'charged_projectiles': ['{}'],
}
REFUSED = {
    'count': ['"a"', '{min:3,max:1}', '[]', '{min:"a"}', '{min:"a",max:"b"}'],
    'damage': ['3', '"a"', '{damage:"a"}', '{damage:{min:3,max:1}}', '{damage:{min:"a"}}', '{damage:"a",durability:"b"}', '{damage:{min:3,max:1},durability:{min:5,max:2}}'],
    'enchantments': ['3', '{}', '[{enchantments:"nope"}]', '[{enchantments:"#nope"}]', '[{levels:"a"}]', '[{levels:{min:3,max:1}}]', '[{levels:{min:"a"}}]',
                     '[{enchantments:["nope"]}]', '[{enchantments:["nope","nah"]}]', '[{enchantments:["sharpness",3]}]', '[{enchantments:3}]', '[{enchantments:"A b"}]', '[{enchantments:"#A b"}]', '[{enchantments:["A b"]}]',
                     '[3]', '[3,"a"]', '[{enchantments:"nope",levels:"a"}]', '[{levels:"a"},{enchantments:"#nope"}]', '[I;1]', '[I;]', '{enchantments:"sharpness"}'],
    'potion_contents': ['"nope"', '3', '{potions:"nope"}', '{effects:3}', '{effects:{contains:[{nope:{}}]}}', '{effects:{contains:[3]}}', '{effects:{contains:[{speed:3}]}}', '{effects:{contains:[{speed:{amplifier:"a"},poison:{}}]}}', '{effects:{contains:[{speed:{ambient:"a"}}]}}',
                        '{effects:{contains:[{nope:{amplifier:"a"},nah:{}}]}}', '{effects:{contains:[{"A b":{}}]}}', '{effects:{contains:3,size:"a"}}', '{potions:"nope",effects:3}', '{potions:3}', '{potions:["swiftness","nope"]}'],
    'custom_data': ['3', '"{"', '[]', '"[1]"', '"a"', '"{a:1} b"', '"{a:}"', '""'],
    'container': ['3', '{items:3}', '{items:{size:"a"}}', '{items:{contains:[{items:"nope"}]}}', '{items:{contains:[{count:"a"}]}}', '{items:{count:[{test:{}}]}}', '{items:{count:[{count:1}]}}', '{items:{count:[{}]}}', '{items:{count:[3]}}', '{items:{count:3}}', '{items:{count:[{test:3,count:"a"}]}}',
                  '{items:{contains:[{components:{nope:1}}]}}', '{items:{contains:[{components:{creative_slot_lock:{}}}]}}', '{items:{contains:[{components:{creative_slot_lock:3,damage:"a"}}]}}', '{items:{contains:[{components:3}]}}', '{items:{contains:[{components:{damage:"a"}}]}}', '{items:{contains:[{components:{damage:-1}}]}}', '{items:{contains:[{components:{"!damage":{}}}]}}',
                  '{items:{contains:[{predicates:{nope:{}}}]}}', '{items:{contains:[{predicates:3}]}}', '{items:{contains:[{predicates:{damage:3}}]}}', '{items:{contains:[{predicates:{max_stack_size:3}}]}}', '{items:{contains:[{predicates:{damage:3,trim:{material:"nope"}}}]}}',
                  '{items:{contains:[{items:"nope",count:"a"}]}}', '{items:{contains:[{items:"#nope"}]}}', '{items:{contains:[3]}}', '{items:{contains:3}}'],
    'bundle_contents': ['{items:[]}'],
    'firework_explosion': ['3', '{shape:"nope"}', '{has_trail:"a"}', '{shape:3}', '{shape:"nope",has_twinkle:"a",has_trail:"b"}'],
    'fireworks': ['{flight_duration:"a"}', '{explosions:{contains:[{shape:"nope"}]}}', '{explosions:3,flight_duration:"a"}', '3'],
    'writable_book_content': ['{pages:3}', '{pages:{contains:[3]}}', '{pages:{contains:["a",3,4]}}', '"a"'],
    'written_book_content': ['3', '{title:3,author:4}', '{pages:{contains:[{}]}}', '{pages:{contains:[{text:3}]}}', '{pages:{contains:[{text:"a",color:"nope"}]}}', '{pages:{contains:[[]]}}', '{author:3}', '{generation:"a"}', '{resolved:"a"}', '{pages:{contains:[3]}}'],
    'attribute_modifiers': ['{modifiers:{contains:[{attribute:"nope"}]}}', '{modifiers:{contains:[{operation:"nope"}]}}', '{modifiers:{contains:[{slot:"nope"}]}}', '{modifiers:{contains:[{amount:"a"}]}}',
                            '{modifiers:{contains:[{amount:{min:3,max:1}}]}}', '{modifiers:{contains:[{amount:{min:2.5,max:1.5}}]}}', '{modifiers:{contains:[{id:"A b"}]}}', '{modifiers:{contains:[{id:3}]}}', '{modifiers:{contains:[{operation:3,slot:4}]}}', '3'],
    'trim': ['{material:"nope"}', '{pattern:3}', '3', '{material:"pack:nope"}', '{pattern:"#pack:nope"}'],
    'jukebox_playable': ['{song:"nope"}', '3', '"13"', '{song:"#nope"}'],
    'villager/variant': ['"nope"', '3', '{}', '"#nope"', '["nope"]', '["desert","nope"]', '"#A b"'],
    'max_stack_size': ['3', '[]'],
}
JOINED = ['*[!jukebox_playable~{}]', '*[jukebox_playable~{song:"cat"}|trim~{material:"iron"}]', '*[trim~{material:"iron"},!trim~{pattern:"vex"}]', '*[ minecraft:container ~ {items:{size:1}} ]',
          '#minecraft:swords[damage~{damage:100}]', 'stick[custom_data~{a:1}|jukebox_playable~{song:"cat"},count~1]', '*[custom_data~{c:{d:"x"}},custom_data={a:1,b:[1,2,3],c:{d:"x"}}]',
          '*[!container~{items:{size:1}}|chest]', '*[nope~{}]', '*[container~]', '*[~{}]',
          '*[count]', '*[!count]', '*[count=5]', '*[count=5b]', '*[count~4.9d]', '*[count={min:2}|damage]', '*[!max_damage~{}]', '*[container={}]', '*[container=3]', '*[container=[]]', '*[bundle_contents={}]', '*[charged_projectiles={}]', 'chest[container~{}|!container]']


EQUAL = ['count="a"', 'count={min:3,max:1}', 'count=[]', 'damage="a"', 'nope=1', 'max_stack_size=100']


def program():
    ops = [{'op': 'cmd', 'cmd': '/forceload add 0 0', 'label': 'bench'}, {'op': 'tick', 'count': 40, 'label': 'bench'}]

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': text, 'label': label})
    cmd('/setblock 0 200 0 barrel', 'bench')
    cmd('/setblock 0 201 0 barrel', 'bench')
    cmd('/setblock 0 202 0 barrel', 'bench')
    where = []
    for i, stack in enumerate(STACKS):
        y, slot = 200 + i // 27, i % 27
        name, _, count = stack.rpartition(' ')
        if not count.isdigit():
            name, count = stack, '1'
        cmd(f'/item replace block 0 {y} 0 container.{slot} with {name} {count}', f'make {stack}')
        where.append((f'block 0 {y} 0 container.{slot}', stack.split('[')[0]))

    def ask(test, label):
        for place, name in where:
            cmd(f'/execute if items {place} {test}', f'{label} on {name}')
    for kind, values in TESTS.items():
        for value in values:
            ask(f'*[{kind}~{value}]', f'{kind}~{value}')
    for test in JOINED:
        ask(test, test)
    for kind, values in REFUSED.items():
        for value in values:
            for negated in ('', '!'):
                cmd(f'/execute if items block 0 200 0 container.* *[{negated}{kind}~{value}]', f'refused {kind}~{value}')
    for test in EQUAL:
        cmd(f'/execute if items block 0 200 0 container.* *[{test}]', f'refused {test}')
    for name in FUNCTIONS:
        cmd(f'/function pack:{name}', f'function {name}')
    # A loot table's filter reads the same tests.
    for (place, name), stack in zip(where, STACKS):
        for kind in 'trim', 'jukebox_playable', 'potion_contents', 'attribute_modifiers', 'villager/variant':
            for test in (test for test in TESTS[kind] if 'pack:' in test or 'tradeable' in test or '"any"' in test):
                named = '{type:"filtered",item_filter:{predicates:{"%s":%s}},on_pass:{type:"set_name",name:"pass"},on_fail:{type:"set_name",name:"fail"}}' % (kind, test)
                cmd(f'/item replace block 0 202 0 container.0 with {stack.split("] ")[0] + "]" if "] " in stack else stack}', f'filter {kind}~{test} on {name}')
                cmd(f'/item modify block 0 202 0 container.0 {named}', f'filter {kind}~{test} on {name}')
                cmd('/data get block 0 202 0 Items[0].components."minecraft:custom_name"', f'filter {kind}~{test} on {name}')
    for kind, values in TESTS.items():
        cmd('/clear @s', 'clear')
        for i, stack in enumerate(STACKS):
            y, slot = 200 + i // 27, i % 27
            cmd(f'/item replace entity @s {"hotbar" if i < 9 else "inventory"}.{i if i < 9 else i - 9} from block 0 {y} 0 container.{slot}', 'clear')
        for value in values:
            cmd(f'/execute if items entity @s container.* *[{kind}~{value}]', f'clear {kind}~{value}')
            cmd(f'/clear @s *[{kind}~{value}] 0', f'clear {kind}~{value}')
        cmd(f'/clear @s *[{kind}~{values[-1]}]', f'clear {kind}~{values[-1]}')
        cmd('/execute if items entity @s container.* *', f'clear {kind}~{values[-1]}')
    return ops


def main():
    install = driver.install_datapack_fixtures

    def with_pack(world, *args, **kwargs):
        install(world, *args, **kwargs)
        pack = Path(world) / 'datapacks/pack'
        files = {f'data/pack/{name}.json': json.dumps(value) for name, value in PACK.items()}
        files |= {f'data/pack/function/{name}.mcfunction': line for name, line in FUNCTIONS.items()}
        files['pack.mcmeta'] = json.dumps({'pack': {'description': '', 'min_format': 101, 'max_format': 1000}})
        for name, text in files.items():
            (pack / name).parent.mkdir(parents=True, exist_ok=True)
            (pack / name).write_text(text, encoding='utf-8')

    driver.install_datapack_fixtures = with_pack
    driver.corpus_module.groups = lambda: [('tests of a command item predicate', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
