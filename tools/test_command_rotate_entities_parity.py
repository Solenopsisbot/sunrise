#!/usr/bin/env python3
"""`/tp` with a rotation and `/rotate` on every entity kind: its angles, place and motion after the command and a tick on."""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

STILL = 'NoGravity:1b,Rotation:[10f,5f]'
ENTITIES = [
    ('end_crystal', ''), ('item', 'Item:{id:"minecraft:stone",count:1},'), ('armor_stand', ''), ('minecart', ''),
    ('chest_minecart', ''), ('oak_boat', ''), ('oak_chest_boat', ''), ('experience_orb', ''), ('arrow', ''), ('trident', ''),
    ('snowball', ''), ('tnt', 'fuse:200s,'), ('falling_block', 'BlockState:{Name:"minecraft:sand"},Time:1,'),
    ('area_effect_cloud', 'Duration:600,Radius:1f,'), ('marker', ''), ('interaction', ''), ('text_display', ''),
    ('item_display', ''), ('block_display', ''), ('evoker_fangs', ''), ('eye_of_ender', ''), ('firework_rocket', 'LifeTime:300,'),
    ('fireball', ''), ('small_fireball', ''), ('wind_charge', ''), ('shulker_bullet', ''), ('experience_bottle', ''),
    ('ominous_item_spawner', 'spawn_item_after_ticks:500L,item:{id:"minecraft:stone",count:1},'), ('llama_spit', ''), ('pig', 'NoAI:1b,'), ('lightning_bolt', ''), ('spectral_arrow', ''), ('ender_pearl', ''),
]
MOVES = [
    'tp {e} 6.5 205 6.5 90 20', 'tp {e} 6.5 205 6.5 -200 120', 'tp {e} 6.5 205 6.5 ~15 ~-30', 'tp {e} ~ ~1 ~ 45 0',
    'tp {e} 6.5 205 6.5 facing 0 205 0', 'tp {e} 6.5 205 6.5', 'rotate {e} 70 -10', 'rotate {e} ~5 ~5',
    'rotate {e} 400 -100', 'rotate {e} facing 0 200 0',
]
# The command's own place and turn, which `~` counts from.
SOURCE = 'execute positioned 4.5 200 4.5 rotated 40 8 run '


def program():
    ops = []

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': '/' + text, 'label': label})

    cmd('gamerule spawn_mobs false', 'no spawns')
    cmd('forceload add 0 0', 'force')
    ops.append({'op': 'settle', 'required_chunks': [[0, 0]]})
    e = '@e[tag=e,limit=1]'
    cmd('summon marker 8.5 200 8.5 {Tags:["probe"]}', 'probe')
    for kind, fields in ENTITIES:
        for move in MOVES:
            label = f'{kind}, {move}'
            cmd(f'summon {kind} 4.5 200 4.5 {{{fields}{STILL},Tags:["e"]}}', label + ': summon')
            cmd(SOURCE + move.format(e=e), label)
            for field in ('Rotation', 'Pos', 'Motion', 'OnGround'):
                cmd(f'data get entity {e} {field}', f'{label}: {field}')
            # The angles other commands and selectors take from it.
            cmd(f'execute rotated as {e} run rotate @e[tag=probe,limit=1] ~ ~', label + ': rotated as')
            cmd('data get entity @e[tag=probe,limit=1] Rotation', label + ': rotated as, angles')
            for turn in ('y_rotation=60..100', 'x_rotation=-30..-5'):
                cmd(f'execute if entity @e[tag=e,{turn}]', f'{label}: {turn}')
            ops.append({'op': 'tick', 'n': 1})
            cmd(f'data get entity {e} Rotation', label + ': Rotation after a tick')
            cmd(f'data get entity {e} Pos', label + ': Pos after a tick')
            cmd('kill @e[tag=e]', label + ': kill')
            ops.append({'op': 'tick', 'n': 1})
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'command-rotate')]
    driver.corpus_module.groups = lambda: [('teleport rotation', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
