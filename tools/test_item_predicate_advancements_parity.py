#!/usr/bin/env python3
"""The items an advancement asks for, the equipment it reads and the lock of a container, in vanilla and in Sunrise.

Each item test of `test_loot_item_filter_parity` is an `inventory_changed` advancement of a pack. A player is given an item
that has the component and one that hasn't, then `execute if entity` tells which advancements were earned. The same tests are
put to what a player holds, with an empty hand and head too, and to the item that opens a locked barrel.
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver
from tools.test_loot_item_filter_parity import EXACT, ITEMS, TESTS, as_json

# The empty stack is asked for by its count, its id or by having no component.
EMPTY = ('count:0', 'items:"air"', 'count:{max:3}', 'predicates:{damage:{}}', 'components:{}', 'items:"stick"', 'components:{max_stack_size:64}', 'components:{max_stack_size:64},count:0', 'components:{rarity:"common"}')
LOCKS = {
    'two of one stick': ('stick[custom_data={a:1},custom_name="k"] 2', 'components:{custom_name:"k"},count:2,predicates:{custom_data:{a:1}}'),
    'one is too few': ('stick[custom_name="k"]', 'components:{custom_name:"k"},count:2'),
    'a long is no int': ('stick[custom_data={a:1L}]', 'predicates:{custom_data:{a:1}}'),
    'a named potion': ('potion[potion_contents=swiftness]', 'predicates:{potion_contents:{potions:"swiftness"}}'),
    'another potion': ('potion[potion_contents=strength]', 'predicates:{potion_contents:{potions:"swiftness"}}'),
    'dyed boots': ('leather_boots[dyed_color=255]', 'items:"leather_boots",predicates:{dyed_color:{}}'),
    'plain boots': ('leather_boots', 'items:"leather_boots",predicates:{dyed_color:{}}'),
    'trimmed': ('iron_helmet[trim={material:"gold",pattern:"coast"}]', 'predicates:{trim:{material:"iron"}}'),
    'nothing': ('air', 'items:"stick"'), 'nothing with a component': ('air', 'components:{max_stack_size:64}'),
    'a stick stacks so high': ('stick', 'components:{max_stack_size:64}'),
    **{f'a star with trail {has} for {want}': ('firework_star[firework_explosion={shape:"star",has_trail:%s}]' % has, 'predicates:{firework_explosion:{has_trail:%s}}' % want)
       for has in ('0b', '1b') for want in ('false', 'true', '2b', '0')},
}


def tests():
    """Every test: the item that has the component, and the item predicate."""
    found = [(ITEMS[name], f'predicates:{{"{space}{name}":{value}}}')
             for name, values in TESTS.items() for value in values for space in ('', 'minecraft:')]
    return found + list(EXACT)


def advancements():
    def of(trigger, conditions):
        return {'criteria': {'c': {'trigger': trigger, 'conditions': conditions}}}

    def wears(slot, item):
        worn = {'type': 'minecraft:entity_properties', 'entity': 'this', 'predicate': {'minecraft:equipment': {slot: item}}}
        return of('minecraft:tick', {'player': worn})
    made = {}
    for i, (_, test) in enumerate(tests()):
        item = as_json('{' + test + '}')
        made[f'fixture:has/{i}'] = of('minecraft:inventory_changed', {'items': [item]})
        made[f'fixture:held/{i}'] = wears('mainhand', item)
    for i, test in enumerate(EMPTY):
        made[f'fixture:bare/{i}'] = wears('head', as_json('{' + test + '}'))
    return made


def program():
    ops = []

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': text, 'label': label})

    def tick(n=1):
        ops.append({'op': 'tick', 'n': n})
    for rule in ('spawn_mobs', 'show_advancement_messages'):
        cmd(f'/gamerule {rule} false', rule)
    cmd('/setworldspawn 500 200 500', 'spawn away')
    cmd('/forceload add 0 0', 'loaded')
    cmd('/gamemode survival @s', 'survival')
    # Off the spawn, which keeps blocks from being used.
    cmd('/setblock 2 199 1 stone', 'floor')
    cmd('/tp @s 2.5 200 1.5', 'player')
    tick(40)
    ops.append({'op': 'settle'})
    ops.append({'op': 'wait_chunks', 'chunks': [[0, 0]]})
    tick(40)
    for i, test in enumerate(EMPTY):
        for worn in ('air', 'iron_helmet'):
            cmd(f'/item replace entity @s armor.head with {worn}', f'head {worn} {test}: wear')
            tick()
            cmd(f'/advancement revoke @s only fixture:bare/{i}', f'head {worn} {test}: revoke')
            tick(2)
            cmd(f'/execute if entity @s[advancements={{fixture:bare/{i}=true}}]', f'head {worn} {test}')
    cmd('/item replace entity @s armor.head with air', 'bare')
    for i, (item, test) in enumerate(tests()):
        for own in (item, 'stick', 'air'):
            name = f'{test} on {own}'
            cmd('/clear @s', f'{name}: clear')
            tick()
            for kind in ('has', 'held'):
                cmd(f'/advancement revoke @s only fixture:{kind}/{i}', f'{name}: {kind}: revoke')
            cmd(f'/item replace entity @s weapon.mainhand with {own}', f'{name}: hold')
            tick(2)
            for kind in ('has', 'held'):
                cmd(f'/execute if entity @s[advancements={{fixture:{kind}/{i}=true}}]', f'{name}: {kind}')
    cmd('/clear @s', 'clear')
    for name, (item, lock) in LOCKS.items():
        cmd(f'/setblock 2 200 4 barrel{{lock:{{{lock}}}}}', f'{name}: place')
        cmd(f'/item replace entity @s weapon.mainhand with {item}', f'{name}: hold')
        tick(6)
        ops.append({'op': 'use_block', 'pos': [2, 200, 4], 'face': 1})
        tick(2)
        cmd('/execute if block 2 200 4 barrel[open=true]', f'{name}: opened')
        ops.append({'op': 'close_menu'})
        tick(6)
        cmd('/setblock 2 200 4 air', f'{name}: gone')
    return ops


def main():
    install = driver.install_datapack_fixtures

    def with_advancements(world, predicates, functions, jar, more=None, *args, **kwargs):
        return install(world, predicates, functions, jar, {**(more or {}), **advancements()}, *args, **kwargs)
    driver.install_datapack_fixtures = with_advancements
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'item-predicate-advancements')]
    driver.corpus_module.groups = lambda: [('advancement item predicate', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
