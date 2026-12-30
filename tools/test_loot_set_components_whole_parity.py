#!/usr/bin/env python3
"""Play `set_components` against vanilla where the patched stack is one no item may be."""
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

SIZES = [97, 89, 83, 79, 73, 71]
HEAVY = [{'id': 'minecraft:stick', 'components': {'minecraft:max_stack_size': size}} for size in SIZES]


def held(item, count):
    return {'id': 'minecraft:' + item, 'count': count}


def slot(item, count):
    return {'slot': 3, 'item': held(item, count)}


# Name: the item, how many, and the patches in order.
CASES = {
    'sword_stacks': ('iron_sword', 1, [{'max_stack_size': 16}]),
    'stick_wears': ('stick', 1, [{'max_damage': 10}]),
    'stick_wears_alone': ('stick', 1, [{'max_damage': 10, 'max_stack_size': 1}]),
    'sword_without_wear': ('iron_sword', 1, [{'!max_damage': {}, 'max_stack_size': 16}]),
    'name_goes_too': ('iron_sword', 1, [{'max_stack_size': 16, 'custom_name': 'lost'}]),
    'second_patch_stays': ('iron_sword', 1, [{'max_stack_size': 16}, {'custom_name': 'kept'}]),
    'first_patch_stays': ('iron_sword', 1, [{'custom_name': 'kept'}, {'max_stack_size': 16, 'custom_name': 'lost'}]),
    'box_with_swords': ('chest', 1, [{'container': [slot('iron_sword', 2)]}]),
    'box_with_a_sword': ('chest', 1, [{'container': [slot('iron_sword', 1)]}]),
    'box_with_dirt': ('chest', 1, [{'container': [slot('dirt', 65)]}]),
    'box_with_a_bad_box': ('chest', 1, [{'container': [{'slot': 0, 'item': {'id': 'minecraft:chest', 'components': {'minecraft:container': [slot('dirt', 65)]}}}]}]),
    'bundle_with_pearls': ('bundle', 1, [{'bundle_contents': [held('ender_pearl', 17)]}]),
    'bundle_over_full': ('bundle', 1, [{'bundle_contents': [held('dirt', 64), held('dirt', 64)]}]),
    'bundle_weight_overflows': ('bundle', 1, [{'bundle_contents': HEAVY}]),
    'bow_with_arrows': ('crossbow', 1, [{'charged_projectiles': [held('arrow', 65)]}]),
    'bow_with_an_arrow': ('crossbow', 1, [{'charged_projectiles': [held('arrow', 1)]}]),
    'too_many': ('dirt', 32, [{'max_stack_size': 16}]),
    'just_enough': ('dirt', 16, [{'max_stack_size': 16}]),
    'too_many_already': ('dirt', 100, [{'custom_name': 'lost'}]),
    'remainder_is_free': ('dirt', 1, [{'use_remainder': held('iron_sword', 2)}]),
}


def named(patch):
    return {('!minecraft:' + key[1:]) if key[0] == '!' else 'minecraft:' + key: value for key, value in patch.items()}


def functions(patches):
    return [{'type': 'minecraft:set_components', 'components': named(patch)} for patch in patches]


def table(item, count, patches):
    steps = [{'type': 'minecraft:set_count', 'count': count}] + functions(patches)
    return {
        'type': 'minecraft:generic',
        'pools': [{'rolls': 1, 'entries': [{'type': 'minecraft:item', 'name': 'minecraft:' + item,
                                             'modifier': {'type': 'minecraft:sequence', 'functions': steps}}]}],
    }


def commands():
    ops = []

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': text, 'label': label})

    cmd('/forceload add 0 0', 'load')
    ops.append({'op': 'tick', 'n': 40})
    for name, (item, count, patches) in CASES.items():
        cmd('/setblock 0 200 0 air', name + ': clear')
        cmd('/setblock 0 200 0 chest', name + ': chest')
        cmd(f'/loot insert 0 200 0 loot whole:{name}', name + ': roll')
        cmd('/data get block 0 200 0 Items', name + ': rolled')
        cmd(f'/item replace block 0 200 0 container.0 with {item} {min(count, 64)}', name + ': put')
        for step in functions(patches):
            cmd('/item modify block 0 200 0 container.0 ' + json.dumps(step), name + ': modify')
        cmd('/data get block 0 200 0 Items[{Slot:0b}]', name + ': modified')
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'loot-set-components-whole')]
    tables = {'whole:' + name: table(*case) for name, case in CASES.items()}
    driver.corpus_module.advancement_loot_fixtures = lambda names: ({}, tables)
    driver.corpus_module.groups = lambda: [('whole stack', commands())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
