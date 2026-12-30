#!/usr/bin/env python3
"""The tick in which a boat, an orb or a thrown projectile presses a plate or tripwire, and the tick it lets go.

`Entity.applyEffectsFromBlocks` runs in the entity's own tick, after its move and before a projectile's hit: a snowball
that breaks on the block under a plate still presses it, and one that flies through a tripwire within a tick powers it.
Eggs and experience bottles are left out: what they release at random presses the blocks too. Llama spit never applies
block effects. The same summons run in vanilla and in Sunrise and the block is read after every tick.
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

STILL = '{NoGravity:1b}'
KINDS = [
    ('snowball', '', 0.6), ('snowball', '', 3.0), ('snowball', STILL, 0.1),
    ('snowball', '{NoGravity:1b,Motion:[0.7d,0d,0d]}', 0.1), ('snowball', '{Motion:[1.5d,-0.6d,0d]}', 1.4),
    ('ender_pearl', '', 0.6), ('ender_pearl', '', 3.0),
    ('splash_potion', '', 0.6),
    ('small_fireball', STILL, 0.1), ('fireball', STILL, 0.1), ('wind_charge', STILL, 0.1),
    ('shulker_bullet', STILL, 0.1), ('llama_spit', STILL, 0.1), ('llama_spit', '', 0.6),
    ('experience_orb', '{Value:1s}', 0.0), ('experience_orb', '{Value:1s}', 0.6), ('experience_orb', '{Value:1s}', 3.0),
    ('experience_orb', '{Value:1s,Motion:[0.4d,0d,0d]}', 0.6),
    ('oak_boat', '', 0.0), ('oak_boat', '', 0.6), ('oak_boat', '', 3.0), ('oak_chest_boat', '', 0.6),
    ('oak_boat', '{Motion:[0.5d,0d,0d]}', 0.0),
    ('item', '{Item:{id:"minecraft:coal"}}', 0.6), ('arrow', '', 3.0), ('trident', '', 3.0),
    ('item', '{Item:{id:"minecraft:coal"},Motion:[1.5d,-0.6d,0d]}', 1.4),
    ('arrow', '{Motion:[1.5d,-0.6d,0d]}', 1.4), ('trident', '{Motion:[1.5d,-0.6d,0d]}', 1.4),
]
BLOCKS = ['oak_pressure_plate', 'light_weighted_pressure_plate', 'stone_pressure_plate', 'tripwire']
SIGNAL = {'light_weighted_pressure_plate': 'power=0'}
TICKS = 40
RESTING = (4, 12, 20, 28)
# Arrows that hit in the tick they pass the blocks: where from, how, the blocks, the cows and the stone in their way.
SHOTS = [
    ((33, 46), '{NoGravity:1b,Motion:[3d,0d,0d]}', (1,), (2,), ()),
    ((2, 43), '{NoGravity:1b,PierceLevel:1b,Motion:[8d,0d,0d]}', (1, 4, 7), (2, 5), ()),
    ((18, 43), '{NoGravity:1b,Motion:[3d,0d,0d]}', (1,), (), (2,)),
]


def program(block):
    ops = []

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': '/' + text, 'label': label})

    cmd('gamerule spawn_mobs false', 'no spawns')
    cmd('gamerule random_tick_speed 0', 'no random ticks')
    cmd('forceload add 0 0 47 47', 'force')
    ops.append({'op': 'settle', 'required_chunks': [[x, z] for x in range(3) for z in range(3)]})
    spots = [(8 + 8 * (i % 5), 4 + 7 * (i // 5)) for i in range(len(KINDS))]
    cmd('fill 0 199 0 47 199 47 stone', 'floor')
    for (kind, nbt, height), (x, z) in zip(KINDS, spots):
        for dx in range(3):
            cmd(f'setblock {x + dx} 200 {z} {block}', 'block')
    ops.append({'op': 'tick', 'n': 2})
    # Items that rest when the block comes: they move, and so press it, in one tick of four.
    for x in RESTING:
        cmd(f'summon item {x}.5 200 46.5 {{Item:{{id:"minecraft:coal"}}}}', 'resting item')
    for (x, z), _, blocks, cows, stones in SHOTS:
        for dx in blocks:
            cmd(f'setblock {x + dx} 200 {z} {block}', 'block in a shot')
        for dx in stones:
            cmd(f'setblock {x + dx} 200 {z} stone', 'stone in a shot')
        for dx in cows:
            cmd(f'summon cow {x + dx}.5 200 {z}.5 {{NoAI:1b,Silent:1b}}', 'cow in a shot')
    ops.append({'op': 'tick', 'n': 1})
    for (x, z), nbt, *_ in SHOTS:
        cmd(f'summon arrow {x}.5 200.1 {z}.5 {nbt}', f'shot {nbt}')
    for (kind, nbt, height), (x, z) in zip(KINDS, spots):
        cmd(f'summon {kind} {x}.5 {200 + height} {z}.5 {nbt}'.strip(), f'{kind}{nbt} from {height}')
    idle = SIGNAL.get(block, 'powered=false')
    for n in range(1, TICKS + 1):
        ops.append({'op': 'tick', 'n': 1})
        if n == 10:
            for x in RESTING:
                cmd(f'setblock {x} 200 46 {block}', 'block under a resting item')
        if n > 10:
            for x in RESTING:
                cmd(f'execute if block {x} 200 46 {block}[{idle}]', f'resting item at {x}, tick {n}')
        for (x, z), nbt, blocks, *_ in SHOTS:
            for dx in blocks:
                cmd(f'execute if block {x + dx} 200 {z} {block}[{idle}]', f'shot {nbt} from {x}, +{dx}, tick {n}')
        for (kind, nbt, height), (x, z) in zip(KINDS, spots):
            for dx in range(3):
                cmd(f'execute if block {x + dx} 200 {z} {block}[{idle}]', f'{kind}{nbt} from {height}, +{dx}, tick {n}')
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'entity-press-tick')]
    driver.corpus_module.groups = lambda: [(f'entity press tick, {b}', program(b)) for b in BLOCKS]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
