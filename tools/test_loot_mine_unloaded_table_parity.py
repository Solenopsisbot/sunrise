#!/usr/bin/env python3
"""`/loot ... mine` on blocks whose loot table is not in the data, in vanilla and in Sunrise.

A block names its table whether it is loaded or not, so the command drops nothing from it. The pack takes some of the game's
tables out: with its `filter` for vanilla, with a load condition that never holds for Sunrise.
"""
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

GONE = ('dirt', 'torch', 'oak_sign', 'chest', 'stone', 'oak_door', 'white_banner', 'skeleton_skull')
BLOCKS = ('dirt', 'torch', 'wall_torch', 'oak_sign', 'oak_wall_sign', 'chest{Items:[{Slot:0b,id:"minecraft:stick",count:3}]}', 'stone',
          'oak_door', 'white_banner', 'white_wall_banner', 'skeleton_skull', 'skeleton_wall_skull', 'cobblestone', 'cobblestone_wall',
          'soul_wall_torch', 'spawner', 'fire', 'nether_portal', 'frosted_ice', 'budding_amethyst', 'infested_stone', 'candle_cake',
          'cake', 'potted_poppy')


def without_tables(install):
    def run(world, *args, **more):
        install(world, *args, **more)
        pack = Path(world) / 'datapacks' / 'command-selector-fixture'
        if 'universe' in Path(world).parts:
            meta = json.loads((pack / 'pack.mcmeta').read_text(encoding='utf-8'))
            meta['filter'] = {'block': [{'namespace': 'minecraft', 'path': f'loot_table/blocks/{name}\\.json'} for name in GONE]}
            (pack / 'pack.mcmeta').write_text(json.dumps(meta), encoding='utf-8')
            return
        for name in GONE:
            path = pack / 'data' / 'minecraft' / 'loot_table' / 'blocks' / f'{name}.json'
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text('{"neoforge:conditions": [{"type": "neoforge:never"}], "pools": []}', encoding='utf-8')
    return run


def program():
    ops = [{'op': 'cmd', 'cmd': c, 'label': 'bench'} for c in ('/forceload add 0 0', '/gamemode survival @s', '/gamerule show_advancement_messages false')]
    ops.append({'op': 'tick', 'count': 40, 'label': 'bench'})

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': text, 'label': label})
    for block in BLOCKS:
        label = block.split('{')[0]
        cmd('/kill @e[type=item,distance=..1000]', label)
        cmd(f'/setblock 2 200 2 {block} strict', label)
        for how in ('give @s', 'spawn 2 201 2', 'replace entity @s hotbar.2', 'insert 5 200 5'):
            cmd('/clear @s', label)
            cmd('/setblock 5 200 5 barrel', label)
            cmd(f'/loot {how} mine 2 200 2', label)
            cmd(f'/loot {how} mine 2 200 2 iron_pickaxe', label)
            cmd('/data get entity @s Inventory', label)
        cmd('/execute if entity @e[type=item,x=2,y=200,z=2,distance=..5]', label)
    return ops


def main():
    driver.install_datapack_fixtures = without_tables(driver.install_datapack_fixtures)
    driver.corpus_module.advancement_loot_fixtures = lambda names: ({}, {'fixture:none': {'type': 'minecraft:generic', 'pools': []}})
    driver.corpus_module.groups = lambda: [('mining a block whose loot table is not loaded', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
