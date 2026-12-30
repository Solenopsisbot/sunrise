#!/usr/bin/env python3
"""What a data pack's `filter` hides of the game's own files, in vanilla and in Sunrise.

Each pair of packs hides some files and gives them back. The second pack is turned off, so the files are hidden, then the first
one too. A registry's entry stays until the world opens again, in both. Files whose absence makes vanilla refuse the reload, and
keep the old data, are left out: Sunrise does not refuse all of those yet.
"""
import itertools
import json
import re
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

DATA = 'data/minecraft/'
BLOCKS = ['/setblock 2 200 2 dirt', '/setblock 4 200 2 barrel', '/setblock 6 200 2 crafter']
RECIPES = ['/recipe give @s minecraft:stick', '/recipe take @s minecraft:stick', '/recipe give @s minecraft:spyglass', '/recipe take @s minecraft:spyglass', '/recipe give @s minecraft:bread', '/recipe take @s minecraft:bread']
# What is hidden, by path or as the filter's own entries, and what is asked before, while and after it is.
PACKS = {
    'loot-dirt':(['loot_table/blocks/dirt.json'],['/loot insert 4 200 2 mine 2 200 2','/loot give @s loot minecraft:blocks/dirt','/loot insert 4 200 2 loot minecraft:chests/igloo_chest']),
    'recipe-stick':(['recipe/stick.json'],['/recipe give @s minecraft:stick','/recipe take @s minecraft:stick']),
    'recipe-adv':(['recipe/stick.json','advancement/recipes/misc/stick.json'],['/recipe give @s minecraft:stick','/recipe take @s minecraft:stick']),
    'adv-leaf':(['advancement/husbandry/plant_seed.json'],['/advancement grant @s only minecraft:husbandry/plant_seed','/advancement revoke @s only minecraft:husbandry/plant_seed']),
    'adv-root':(['advancement/story/root.json'],['/advancement grant @s only minecraft:story/root','/advancement grant @s only minecraft:story/mine_stone','/advancement grant @s from minecraft:story/mine_stone','/advancement grant @s everything','/advancement revoke @s everything']),
    'adv-all':(['advancement/nether/.*'],['/advancement grant @s only minecraft:nether/root','/advancement grant @s everything','/advancement revoke @s everything']),
    'tag-item':(['tags/item/boats.json'],['/execute if items entity @s weapon.mainhand #minecraft:boats','/item replace entity @s weapon.mainhand with oak_boat','/execute if items entity @s weapon.mainhand #boats']),
    'tag-block':(['tags/block/wolves_spawnable_on.json'],['/execute if block 2 200 2 #minecraft:wolves_spawnable_on','/execute if block 2 200 2 #minecraft:dirt']),
    'tag-block-used':(['tags/block/dirt.json'],['/execute if block 2 200 2 #minecraft:dirt','/execute if block 2 200 2 #minecraft:mineable/shovel']),
    'tag-fluid':(['tags/fluid/water.json'],['/execute if entity @s']),
    'tag-enchant':(['tags/enchantment/tradeable.json'],['/enchant @s minecraft:mending', ('librarian', 1), ('librarian', 4), ('fletcher', 5)]),
    'tag-trade':(['tags/villager_trade/farmer/level_1.json'],[('farmer', 1)]),
    'tag-map':(['tags/worldgen/structure/on_[a-z_]*(village|swamp_hut|jungle_pyramid|trial_chambers)_maps.*'],[('cartographer', 2), ('cartographer', 3)]),
    'tag-replaced':(['tags/item/boats.json'],['/item replace entity @s weapon.mainhand with oak_boat','/execute if items entity @s weapon.mainhand #boats']),
    'enchant-provider':(['enchantment_provider/.*'],['/execute if entity @s']),
    'reg-painting':(['painting_variant/kebab.json'],['/summon painting 2 201 5 {variant:"minecraft:kebab"}','/data get entity @e[type=painting,limit=1] variant','/kill @e[type=painting]']),
    'reg-damage':(['damage_type/cactus.json'],['/damage @s 0 minecraft:cactus']),
    'reg-enchant':(['enchantment/mending.json'],['/item replace entity @s weapon.mainhand with diamond_sword','/enchant @s minecraft:mending']),
    'reg-jukebox':(['jukebox_song/13.json'],['/item replace entity @s weapon.mainhand with music_disc_13','/data get entity @s SelectedItem']),
    'reg-trade':(['villager_trade/farmer/1/.*'],[('farmer', 1)]),
    'reg-trade-set':(['trade_set/farmer/level_1.json'],[('farmer', 1)]),
    'part-not':([{'namespace': 'minecraft', 'path': '^recipe/(?!stick)s.{2,7}[.]json$'}],RECIPES),
    'any-case':([{'namespace': '(?i)^MINECRAFT$', 'path': '(?i)^RECIPE/STICK[.]JSON$'}],RECIPES),
    'counted':([{'path': '^recipe/[a-z]{5}[.]json$'}],RECIPES),
    'classes':([{'path': r'^recipe/[\w]+?\bjson\b|^recipe/[\w]*?ick[.]\S+$'}],RECIPES),
    'parts-of-two':([{'namespace': '^foo$', 'path': '^recipe/stick[.]json$'}, {'namespace': '^minecraft$', 'path': '^none$'}],RECIPES),
    'no-namespace':([{'namespace': '^foo$', 'path': '^recipe/stick[.]json$'}],RECIPES),
    'null-namespace':([{'namespace': None, 'path': '^recipe/stick[.]json$'}],RECIPES),
    'broken':([{'path': '['}],RECIPES),
    'one-broken':([{'path': '^recipe/stick[.]json$'}, {'namespace': '(a'}],RECIPES),
    'not-text':([{'path': '^recipe/stick[.]json$'}, {'namespace': 3}],RECIPES),
    'not-an-entry':([{'path': '^recipe/stick[.]json$'}, 'recipe'],RECIPES),
    'any-namespace':(None,['/loot give @s loot minecraft:blocks/dirt','/loot give @s loot minecraft:blocks/stone']),
}


# The filters that vanilla doesn't read, so nothing has to be given back.
KEPT = {'broken', 'one-broken', 'not-text', 'not-an-entry'}


def offers(job, level, number):
    """What new villagers of a level offer: a world keeps its trades through a reload."""
    for seed in range(4):
        uuid = f'00000000-0000-0000-0000-{number * 4 + seed:012x}'
        yield f'/random reset minecraft:trade_set/{job}/level_{level} {seed} false false'
        yield ('/summon villager 2 200 2 {Tags:["v"],UUID:[I;0,0,0,%d],NoAI:1b,NoGravity:1b,VillagerData:{profession:"%s",level:%d,type:"plains"}}'
               % (number * 4 + seed, job, level))
        yield {'op': 'mob_interact', 'uuid': uuid}
        yield f'/data get entity {uuid} Offers'
        yield {'op': 'close_menu'}
        yield '/tp @e[tag=v] 8 -200 8'
        yield '/kill @e[tag=v]'


def pattern(path):
    return path if '.*' in path else '^' + path.replace('.json', '[.]json') + '$'


def write_packs(world, jar):
    with zipfile.ZipFile(jar) as files:
        version = json.loads(files.read('version.json'))['pack_version']
        version = [version['data_major'], version['data_minor']]
        names = [name[len(DATA):] for name in files.namelist() if name.startswith(DATA) and not name.endswith('/')]
        for i, (kind, (paths, _)) in enumerate(PACKS.items()):
            block = [part if isinstance(part, dict) or part == 'recipe' else {'namespace': 'minecraft', 'path': pattern(part)} for part in paths or [{'path': 'loot_table/blocks/dirt'}]]
            hides, gives = (world / 'datapacks' / f'k{i:02}-{side}' for side in ('f', 'k'))
            for pack in (hides, gives):
                pack.mkdir(parents=True, exist_ok=True)
                meta = {'pack': {'description': kind, 'min_format': version, 'max_format': version}}
                if pack == hides:
                    meta['filter'] = {'block': block}
                (pack / 'pack.mcmeta').write_text(json.dumps(meta), encoding='utf-8')
            for name in names:
                if kind not in KEPT and any(re.search(part['path'], name) for part in block):
                    given = gives / DATA / name
                    given.parent.mkdir(parents=True, exist_ok=True)
                    given.write_bytes(files.read(DATA + name))
            if kind == 'tag-replaced':
                own = hides / DATA / 'tags/item/boats.json'
                own.parent.mkdir(parents=True, exist_ok=True)
                own.write_text('{"values":["minecraft:stick"]}', encoding='utf-8')


def install(original):
    def installed(world, predicates, functions, jar, *rest, **named):
        original(world, predicates, functions, jar, *rest, **named)
        write_packs(world, jar)
    return installed


def groups():
    def cmd(line, label):
        return {'op': 'cmd', 'cmd': line, 'label': label}
    ops = [cmd(line, 'setup') for line in ['/forceload add 0 0', '/fill 0 199 0 15 199 15 stone', '/tp @s 8.5 200 8.5',
                                           '/gamerule show_advancement_messages false', '/datapack list', *BLOCKS]]
    ops += [{'op': 'settle'}, {'op': 'tick', 'n': 10}]
    numbers = itertools.count(1)

    def ask(asked, label):
        for line in asked:
            lines = offers(*line, next(numbers)) if isinstance(line, tuple) else [line]
            yield from (cmd(line, label) if isinstance(line, str) else line for line in lines)

    for i, (kind, (_, asked)) in enumerate(PACKS.items()):
        ops += ask(asked, kind + ' before')
        for side, state in (('k', 'hidden'), ('f', 'after')):
            ops += [cmd(f'/datapack disable "file/k{i:02}-{side}"', f'{kind} {state}'), {'op': 'settle'}, {'op': 'tick', 'n': 3}]
            ops += ask(['/datapack list enabled', *asked], f'{kind} {state}')
    return [('pack filters', ops)]


driver.install_datapack_fixtures = install(driver.install_datapack_fixtures)
driver.corpus_module.groups = groups
if __name__ == '__main__':
    driver.main()
