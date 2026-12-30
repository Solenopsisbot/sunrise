#!/usr/bin/env python3
"""What villagers and wandering traders offer by the seed of their trade set, in vanilla and in Sunrise.

Every job and level and the wandering trader with the game's own trades, then a pack's trades, whose `given_item_modifier`
runs functions and conditions the game's own never do: ones that leave nothing, fail, or read the merchant, its place and
the weather. After each merchant a draw from the sequence says where its random stands.
"""
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

JOBS = ('armorer', 'butcher', 'cartographer', 'cleric', 'farmer', 'fisherman', 'fletcher', 'leatherworker', 'librarian', 'mason',
        'shepherd', 'toolsmith', 'weaponsmith')
KINDS = ('plains', 'desert', 'jungle', 'savanna', 'snow', 'swamp', 'taiga')


def f(kind, **more):
    return {'type': 'minecraft:' + kind, **more}


def trade(gives, *modifiers, count=3, **more):
    return {'gives': gives if isinstance(gives, dict) else {'id': 'minecraft:' + gives}, 'given_item_modifier': list(modifiers),
            'wants': {'id': 'minecraft:emerald', 'count': count}, **more}


HALF = f('random_chance', chance=0.5)
BABY = f('entity_properties', entity='this', predicate={'minecraft:flags': {'is_baby': True}})
NAMED = f('entity_properties', entity='this', predicate={'minecraft:entity_type': 'minecraft:villager'})
SWORD = 'iron_sword'
TRADED = '#minecraft:on_traded_equipment'
# One level's trades, each list shorter than the ten offers a set may ask for.
PACK = {
    # What leaves nothing, and conditions that fail.
    2: {
        'discard': trade('stick', f('discard')),
        'discard_half': trade('stick', f('discard', condition=HALF)),
        'zero': trade('stick', f('set_count', count=0)),
        'fewer': trade({'id': 'minecraft:stick', 'count': 3}, f('set_count', count=-1, add=True)),
        'gone': trade({'id': 'minecraft:stick', 'count': 3}, f('set_count', count=-3, add=True), f('set_count', count=2, add=True)),
        'half': trade('stick', f('set_count', count=7, condition=HALF)),
        'range': trade('stick', f('set_count', count=f('uniform', min=1, max=9))),
        'over': trade(SWORD, f('set_count', count=5)),
    },
    # Prices the modifier asks on top.
    3: {
        'levels': trade(SWORD, f('enchant_with_levels', levels=f('uniform', min=5, max=19), options=TRADED, include_additional_cost_component=True)),
        'cheap': trade(SWORD, f('enchant_with_levels', levels=30, options=TRADED)),
        'book': trade('book', f('enchant_randomly', options='#minecraft:tradeable', include_additional_cost_component=True), count=0,
                      double_trade_price_enchantments='#minecraft:double_trade_price'),
        'most': trade(SWORD, f('enchant_with_levels', levels=30, options=TRADED, include_additional_cost_component=True), count=60),
    },
    # What reads the merchant and the world.
    4: {
        'villager': trade('stick', f('set_count', count=2, condition=NAMED), f('set_count', count=3, condition=BABY)),
        'name': trade('stick', f('copy_name', source='this')),
        'place': trade('stick', f('set_count', count=4, condition=f('location_check', predicate={'position': {'y': {'min': 190}}}))),
        'rain': trade('stick', f('set_count', count=5, condition=f('weather_check', raining=True))),
        'score': trade('stick', f('set_count', count=f('score', target=f('context', target='this') , score='told'))),
        'storage': trade('stick', f('set_count', count=f('storage', storage='fixture:told', path='n'))),
    },
    # Functions the game's own trades never call.
    5: {
        'lore': trade('stick', f('set_lore', lore=['one', 'two'], mode='append')),
        'smelted': trade('beef', f('furnace_smelt')),
        'custom': trade('stick', f('set_custom_data', tag='{a:1b,b:[1,2]}')),
        'item': trade('stick', f('set_item', item='minecraft:stone')),
        'sequence': trade('stick', f('sequence', functions=[f('set_count', count=f('binomial', n=8, p=0.5)), f('set_damage', damage=0.5)])),
        'potion': trade('tipped_arrow', f('set_potion', id='minecraft:long_swiftness')),
    },
}


class Program:
    def __init__(self):
        self.ops = []
        self.asked = 0
        self.cmd('/gamerule spawn_mobs false', 'no spawns')
        self.cmd('/gamerule advance_weather false', 'no weather')
        self.cmd('/gamemode survival @s', 'survival')
        self.cmd('/tp @s 2.5 200 0.5', 'player')
        self.cmd('/forceload add 0 0', 'load')
        self.ops.append({'op': 'tick', 'n': 40})

    def cmd(self, text, label):
        self.ops.append({'op': 'cmd', 'cmd': text, 'label': label})

    def ask(self, label, entity, sequences, seed):
        """Summons `entity`, a merchant, opens its window and reads its offers and its sequences."""
        self.asked += 1
        uuid = f'00000000-0000-0000-0000-{self.asked:012x}'
        for sequence in sequences:
            self.cmd(f'/random reset minecraft:trade_set/{sequence} {seed} false false', f'{label}: seed')
        self.cmd('/summon %s 2 200 2 {Tags:["v"],UUID:[I;0,0,0,%d],NoAI:1b,NoGravity:1b%s}' % (entity[0], self.asked, entity[1]), f'{label}: merchant')
        self.cmd('/scoreboard players set @e[tag=v] told 6', f'{label}: score')
        self.ops.append({'op': 'mob_interact', 'uuid': uuid})
        self.cmd(f'/data get entity {uuid} Offers', f'{label}: offers')
        self.ops.append({'op': 'close_menu'})
        for sequence in sequences:
            self.cmd(f'/random value 0..1000000000 minecraft:trade_set/{sequence}', f'{label}: next draw')
        self.cmd('/tp @e[tag=v] 8 -200 8', f'{label}: away')
        self.cmd('/kill @e[tag=v]', f'{label}: kill')

    def villager(self, job, level, kind, seed, more=''):
        data = ',VillagerData:{profession:"%s",level:%d,type:"%s"}%s' % (job, level, kind, more)
        self.ask(f'{job} {level} {kind} {seed}{more}', ('villager', data), [f'{job}/level_{level}'], seed)


def told(program):
    program.cmd('/scoreboard objectives add told dummy', 'objective')


def jobs(names):
    program = Program()
    told(program)
    for job in names:
        # Down, since an open window of ours still holds the sequences of the levels above.
        for level in range(5, 0, -1):
            for seed in range(6):
                program.villager(job, level, KINDS[(seed + level) % len(KINDS)], seed)
    return program.ops


def trader():
    program = Program()
    told(program)
    sets = [f'wandering_trader/{name}' for name in ('buying', 'common', 'uncommon')]
    for seed in range(30):
        program.ask(f'trader {seed}', ('wandering_trader', ''), sets, seed)
    return program.ops


def pack():
    program = Program()
    told(program)
    program.cmd('/data merge storage fixture:told {n:7}', 'storage')
    for weather in ('clear', 'rain'):
        program.cmd(f'/weather {weather}', weather)
        program.ops.append({'op': 'tick', 'n': 2})
        for level in sorted(PACK, reverse=True):
            for seed in range(10):
                program.villager('mason', level, 'plains', seed, ',CustomName:"Ann"' if seed % 2 else '')
    return program.ops


install = driver.install_datapack_fixtures


def with_trades(world, *args, **kwargs):
    install(world, *args, **kwargs)
    data = Path(world) / 'datapacks/command-selector-fixture/data'

    def write(path, value):
        path = data / f'{path}.json'
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(value), encoding='utf-8')

    for level, trades in PACK.items():
        for name, value in trades.items():
            write(f'fixture/villager_trade/{name}', value)
        write(f'minecraft/trade_set/mason/level_{level}', {
            'amount': len(trades), 'random_sequence': f'minecraft:trade_set/mason/level_{level}',
            'trades': ['fixture:' + name for name in trades]})


def main():
    driver.install_datapack_fixtures = with_trades
    driver.corpus_module.advancement_loot_fixtures = lambda names: ({}, {'fixture:none': {'type': 'minecraft:generic', 'pools': []}})
    driver.corpus_module.groups = lambda: [
        *((f'jobs {i}', jobs(JOBS[i::4])) for i in range(4)),
        ('trader', trader()),
        ('pack', pack()),
    ]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
