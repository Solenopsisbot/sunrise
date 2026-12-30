#!/usr/bin/env python3
"""What a killed mob drops starts at its feet, as on vanilla.

`Entity.spawnAtLocation` puts an item at the entity's own position and `LivingEntity.dropExperience` awards the orbs
there. Each case kills one mob in the air and looks for items and orbs there and anywhere else before the next tick moves
them: the loot table's items, the equipment it held, a saddle, a carried block and the experience, by `/kill` and by a player's blow.
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

HELD = 'equipment:{mainhand:{id:"stick"},head:{id:"stone"}},drop_chances:{mainhand:2.0f,head:2.0f}'
MOBS = {'zombie': HELD, 'skeleton': HELD, 'husk': HELD, 'villager': HELD, 'copper_golem': HELD, 'iron_golem': HELD,
        'fox': 'equipment:{mainhand:{id:"stick"}},drop_chances:{mainhand:2.0f}', 'sheep': 'Color:3b', 'cow': '',
        'pig': 'equipment:{saddle:{id:"saddle"}},drop_chances:{saddle:2.0f}', 'chicken': 'IsChickenJockey:0b',
        'enderman': 'carriedBlockState:{Name:"dirt"}', 'ghast': HELD, 'spider': HELD, 'wither': 'Health:300f', 'ravager': '', 'horse': 'Tame:1b,equipment:{saddle:{id:"saddle"}},drop_chances:{saddle:2.0f}',
        'donkey': 'Tame:1b,ChestedHorse:1b,Items:[{Slot:0b,id:"stick",count:3}]', 'armor_stand': HELD}
BLOWS = (('/kill MOB', 0.5, 0, 0.5), ('/damage MOB 1000 player_attack by @s', 0.5, 0, 0.5),
         ('/kill MOB', 1.25, 0.75, 5.875), ('/damage MOB 1000 player_attack by @s', 1.25, 0.75, 5.875))


def program():
    ops = []

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': text, 'label': label})
    cmd('/gamerule spawn_mobs false', 'no spawns')
    cmd('/gamerule show_advancement_messages false', 'no advancements')
    cmd('/tp @s 4.5 90 12.5', 'out of the way')
    cmd('/forceload add 0 0', 'loaded')
    ops.append({'op': 'tick', 'n': 40})
    # Every case has its own place, out of reach of the others.
    for i, (kind, more, (blow, dx, dy, dz)) in enumerate((k, m, b) for k, m in MOBS.items() for b in BLOWS):
        x, y, z = i % 2 * 8 + dx, 100 + i // 2 * 5 + dy, dz
        name = f'{kind} at {x} {y} {z}'
        cmd(f'/summon {kind} {x} {y} {z} {{Tags:["m{i}"],NoAI:1b,NoGravity:1b{"," * bool(more)}{more}}}', f'{name}: summon')
        cmd(blow.replace('MOB', f'@e[tag=m{i},limit=1]'), f'{name}: {blow}')
        for what in 'item', 'experience_orb':
            at = f'/execute positioned {x} {y} {z}'
            cmd(f'{at} if entity @e[type={what},distance=..0.0001,limit=1]', f'{name}: {what} at its feet')
            cmd(f'{at} unless entity @e[type={what},distance=0.0001..2.4]', f'{name}: {what} elsewhere')
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'loot-death-place')]
    driver.corpus_module.groups = lambda: [('loot death place', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
