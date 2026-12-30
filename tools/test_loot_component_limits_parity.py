#!/usr/bin/env python3
"""A component typed in an inline loot value passes its codec's limits, as on vanilla.

Each value goes through `/item modify` and `/loot replace`: where the codec refuses it, the command is refused and the
stack stays. The words of a refusal are left out.
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

DYES = ('dye', 'base_color', 'wolf/collar', 'tropical_fish/base_color', 'tropical_fish/pattern_color', 'cat/collar', 'sheep/color', 'shulker/color')
VALUES = {
    'max_stack_size': ('1', '99', '0', '100', '16b', '16.9d', '"16"'), 'max_damage': ('0',), 'damage': ('0', '-1', '-1b'),
    'repair_cost': ('0', '3', '-1', '-1b'), 'ominous_bottle_amplifier': ('0', '4', '5', '-1'), 'minimum_attack_charge': ('0', '1', '1.1f', '-0.1f'),
    'potion_duration_scale': ('0', '2.5f', '-1'), 'rarity': ('"epic"', '"nope"', '1'), **{name: ('"red"', '"nope"', '3') for name in DYES},
    'fox/variant': ('"snow"', '"blue"'), 'salmon/size': ('"large"', '"huge"'), 'parrot/variant': ('"gray"', '"red"'),
    'tropical_fish/pattern': ('"kob"', '"cod"'), 'mooshroom/variant': ('"brown"', '"blue"'), 'rabbit/variant': ('"evil"', '"red"'),
    'horse/variant': ('"creamy"', '"red"'), 'llama/variant': ('"gray"', '"red"'), 'axolotl/variant': ('"lucy"', '"red"'),
    'use_effects': ('{speed_multiplier:1f}', '{speed_multiplier:1.5f}', '{can_sprint:1b}', '{}'),
    'food': ('{nutrition:0,saturation:1f}', '{nutrition:-1,saturation:1f}', '{nutrition:1}', '{saturation:1f}'),
    'consumable': ('{}', '{consume_seconds:-1f}', '{animation:"eat"}', '{animation:"nope"}',
                   '{on_consume_effects:[{type:"apply_effects",effects:[{id:"speed"}],probability:1f}]}',
                   '{on_consume_effects:[{type:"apply_effects",effects:[{id:"speed"}],probability:2f}]}',
                   '{on_consume_effects:[{type:"teleport_randomly",diameter:0f}]}', '{on_consume_effects:[{type:"teleport_randomly",diameter:3f}]}'),
    'death_protection': ('{}', '{death_effects:[{type:"teleport_randomly",diameter:-1f}]}'),
    'use_cooldown': ('{seconds:1f}', '{seconds:0f}', '{}'), 'enchantable': ('{value:1}', '{value:0}'), 'villager_food': ('{nutrition:1}', '{nutrition:0}'),
    'tool': ('{rules:[]}', '{rules:[],damage_per_block:-1}', '{rules:[{blocks:"stone",speed:1f}]}', '{rules:[{blocks:"stone",speed:0f}]}'),
    'weapon': ('{}', '{item_damage_per_attack:-1}', '{disable_blocking_for_seconds:-1f}'),
    'attack_range': ('{}', '{max_reach:64f}', '{max_reach:65f}', '{min_reach:-1f}', '{hitbox_margin:2f}', '{mob_factor:2f}', '{mob_factor:3f}'),
    'equippable': ('{slot:"head"}', '{slot:"nope"}', '{}'),
    'kinetic_weapon': ('{}', '{delay_ticks:-1}', '{contact_cooldown_ticks:-1}', '{damage_conditions:{max_duration_ticks:-1}}', '{damage_conditions:{max_duration_ticks:1}}'),
    'attack_animation': ('{}', '{type:"stab"}', '{type:"nope"}', '{duration:-1}'), 'mob_visibility': ('{targeting_entity_types:"zombie",visibility:0.5f}', '{targeting_entity_types:"zombie",visibility:11f}'),
    'firework_explosion': ('{shape:"star"}', '{shape:"nope"}', '{}'), 'fireworks': ('{flight_duration:2}', '{explosions:[{shape:"nope"}]}', '{explosions:[{shape:"burst"}]}'),
    'instrument': ('"ponder_goat_horn"', '{sound_event:"entity.cow.ambient",use_duration:1f,range:1f,description:"x"}', '{sound_event:"entity.cow.ambient",use_duration:-1f,range:1f,description:"x"}',
                   '{sound_event:"entity.cow.ambient",use_duration:1f,range:0f,description:"x"}', '{sound_event:"entity.cow.ambient",use_duration:1f,range:1f,description:"x",durability_damage:-1}'),
    'lore': ('["a"]', '[%s]' % ','.join(['"a"'] * 256), '[%s]' % ','.join(['"a"'] * 257)),
    'writable_book_content': ('{pages:["a"]}', '{pages:[%s]}' % ','.join(['"a"'] * 101), '{pages:["%s"]}' % ('a' * 1024), '{pages:["%s"]}' % ('a' * 1025), '{pages:[{raw:"a",filtered:"%s"}]}' % ('a' * 1025)),
    'written_book_content': ('{title:"%s",author:"b"}' % ('t' * 32), '{title:"%s",author:"b"}' % ('t' * 33), '{title:"t",author:"b",generation:3}', '{title:"t",author:"b",generation:4}', '{title:"t"}'),
    'blocks_attacks': ('{}', '{block_delay_seconds:-1f}', '{disable_cooldown_scale:-1f}', '{damage_reductions:[{base:0f,factor:1f,horizontal_blocking_angle:0f}]}', '{damage_reductions:[{base:0f,factor:1f}]}',
                       '{item_damage:{threshold:-1f,base:0f,factor:1f}}', '{item_damage:{threshold:0f,base:-1f,factor:-1f}}',
                       '{block_sound:{sound_id:"a:b",range:"far"}}', '{block_sound:{sound_id:"a:b",range:3f}}', '{block_sound:{range:3f}}'),
    'charged_projectiles': ('[%s]' % ','.join(['{id:"arrow"}'] * 1024), '[%s]' % ','.join(['{id:"arrow"}'] * 1025)),
    'profile': ('"%s"' % ('a' * 16), '"%s"' % ('a' * 17), '"a b"', '"~!"', '"\u00e9"', '""', '{name:"a b"}', '{name:"ab"}', '{name:"a b",id:[I;1,2,3,4]}', '{id:[I;1,2,3,4]}'),
    'enchantments': ('{sharpness:255}', '{sharpness:256}', '{sharpness:0}'), 'container': ('[{slot:0,item:{id:"stone"}}]', '[{slot:256,item:{id:"stone"}}]'),
    'unbreakable': ('{}', '1'), 'glider': ('{}', '1b'), 'dyed_color': ('255', '"red"', '[1f,0f,0f]'), 'custom_data': ('{a:1b}', '"{a:1b}"', '3'), 'map_id': ('3', '"3"'),
}
BOX = '0 200 0'


def program():
    ops = []

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': text, 'label': label})
    cmd('/gamerule spawn_mobs false', 'no spawns')
    cmd('/forceload add 0 0', 'loaded')
    ops.append({'op': 'tick', 'n': 40})
    cmd(f'/setblock {BOX} barrel', 'box')
    for component, values in VALUES.items():
        for value in values:
            name = f'{component}={value[:60]}'
            for how, text in (('modify', f'/item modify block {BOX} container.0 {{type:"set_components",components:{{"{component}":{value}}}}}'),
                              ('loot', f'/loot replace block {BOX} container.0 loot {{pools:[{{rolls:1,entries:[{{type:"item",name:"stick",modifier:{{type:"set_components",components:{{"{component}":{value}}}}}}}]}}]}}')):
                cmd(f'/item replace block {BOX} container.0 with stick', f'{name}: {how}: stick')
                cmd(text, f'{name}: {how}')
                cmd(f'/data get block {BOX} Items[0]', f'{name}: {how}: read')
    return ops


def main():
    compare = driver.compare

    def without_words(v, r, *rest):
        # Vanilla refuses while it parses, Sunrise with a failed result.
        if not any(ok for x in (v, r) for ok, _ in x.get('results', ())):
            v, r = ({**x, 'messages': [], 'results': []} for x in (v, r))
        return compare(v, r, *rest)
    driver.compare = without_words
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'loot-component-limits')]
    driver.corpus_module.groups = lambda: [('component limits', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
