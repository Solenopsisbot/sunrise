#!/usr/bin/env python3
"""A reload that is refused because a recipe or a loot table is not there, in vanilla and in Sunrise.

Two packs lie over each other. The lower one hides files that something still names, or holds an advancement that names what no
pack has; the upper one gives the files back. Turning the upper one off is refused: the command counts its packs all the same,
the failure is told, and the old packs and the old data stay. A recipe that nothing can make any more is still there.
"""
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver
from tools import test_command_pack_filter_parity as filters

# The planks are gone, and with them what can be made of planks alone.
EMPTY_TAG = 'e00'
HIDDEN = {
    'recipe': (['recipe/yellow_bed.json', 'recipe/dye_yellow_bed.json', 'recipe/yellow_carpet.json'],
               ['/recipe give @s minecraft:yellow_carpet', '/recipe take @s minecraft:yellow_carpet']),
    'recipes': (['recipe/.*'], ['/recipe give @s minecraft:stick', '/recipe take @s minecraft:stick']),
    'loot': (['loot_table/gameplay/fishing/junk.json'], ['/loot give @s loot minecraft:gameplay/fishing/junk']),
}


def criterion(trigger, **conditions):
    return {'criteria': {'done': {'trigger': f'minecraft:{trigger}', 'conditions': conditions}}}


NAMED = {
    'reward recipe': criterion('impossible') | {'rewards': {'recipes': ['minecraft:none']}},
    'reward loot': criterion('impossible') | {'rewards': {'loot': ['minecraft:none']}},
    'unlocked': criterion('recipe_unlocked', recipes='minecraft:none'),
    'crafted': criterion('recipe_crafted', recipes='minecraft:none'),
    'by a crafter': criterion('crafter_recipe_crafted', recipes='minecraft:none'),
    'one of a list': criterion('recipe_crafted', recipes=['minecraft:stick', 'minecraft:none']),
    'opened': criterion('player_generates_container_loot', loot_tables='minecraft:none'),
    'all there': criterion('recipe_unlocked', recipes='minecraft:stick')
    | {'rewards': {'recipes': ['minecraft:stick'], 'loot': ['minecraft:blocks/dirt']}},
}


def install(original):
    def installed(world, predicates, functions, jar, *rest, **named):
        original(world, predicates, functions, jar, *rest, **named)
        meta = (world / 'datapacks/k00-k/pack.mcmeta').read_text(encoding='utf-8')
        for side, values in (('f', []), ('k', ['minecraft:oak_planks'])):
            pack = world / 'datapacks' / f'{EMPTY_TAG}-{side}'
            tag = pack / 'data/minecraft/tags/item/planks.json'
            tag.parent.mkdir(parents=True, exist_ok=True)
            (pack / 'pack.mcmeta').write_text(meta, encoding='utf-8')
            tag.write_text(json.dumps({'replace': True, 'values': values}), encoding='utf-8')
        for i, advancement in enumerate(NAMED.values()):
            for side, content in (('f', advancement), ('k', criterion('impossible'))):
                pack = world / 'datapacks' / f'n{i:02}-{side}'
                file = pack / f'data/test/advancement/named_{i}.json'
                file.parent.mkdir(parents=True, exist_ok=True)
                (pack / 'pack.mcmeta').write_text(meta, encoding='utf-8')
                file.write_text(json.dumps(content), encoding='utf-8')
    return installed


def groups():
    def cmd(line, label):
        return {'op': 'cmd', 'cmd': line, 'label': label}
    ops = [cmd(line, 'setup') for line in ['/forceload add 0 0', '/tp @s 8.5 200 8.5', '/gamerule show_advancement_messages false', '/datapack list']]
    ops += [{'op': 'settle'}, {'op': 'tick', 'n': 10}]
    pairs = [(f'k{i:02}', name, asked) for i, (name, (_, asked)) in enumerate(HIDDEN.items())]
    pairs += [(f'n{i:02}', name, [f'/advancement grant @s only test:named_{i}', f'/advancement revoke @s only test:named_{i}'])
              for i, name in enumerate(NAMED)]
    pairs.append((EMPTY_TAG, 'no planks', ['/advancement grant @s only minecraft:recipes/misc/stick',
                                           '/advancement revoke @s only minecraft:recipes/misc/stick']))
    for pack, name, asked in pairs:
        ops += [cmd(line, f'{name} before') for line in asked]
        for side, state in (('k', 'refused'), ('f', 'after')):
            for change in (f'/datapack disable "file/{pack}-{side}"', '/reload'):
                ops += [cmd(change, f'{name} {state}'), {'op': 'settle'}, {'op': 'tick', 'n': 3}]
                ops += [cmd(line, f'{name} {state}') for line in ['/datapack list enabled', *asked]]
    return [('refused reloads', ops)]


filters.PACKS = HIDDEN
driver.install_datapack_fixtures = install(driver.install_datapack_fixtures)
driver.corpus_module.groups = groups
if __name__ == '__main__':
    driver.main()
