#!/usr/bin/env python3
"""`PortalCooldown` of every entity kind: as summoned, over ticks, down to zero, and through `/data merge`."""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

KINDS = {
    'area_effect_cloud': 'Duration:600', 'armor_stand': '', 'arrow': '', 'block_display': '', 'cushion': '',
    'end_crystal': '', 'ender_dragon': 'NoAI:1b', 'ender_pearl': '', 'evoker_fangs': 'Warmup:100',
    'experience_bottle': '', 'experience_orb': '', 'eye_of_ender': '',
    'falling_block': 'Time:1,BlockState:{Name:"minecraft:sand"}', 'fireball': '', 'interaction': '',
    'item': 'Item:{id:"minecraft:stone"}', 'item_display': '', 'item_frame': 'facing:1b', 'leash_knot': '',
    'lightning_bolt': '', 'llama_spit': '', 'marker': '', 'minecart': '', 'oak_boat': '',
    'ominous_item_spawner': 'spawn_item_after_ticks:500L,item:{id:"minecraft:stone",count:1}', 'painting': '',
    'pig': 'NoAI:1b', 'shulker_bullet': '', 'small_fireball': '', 'snowball': '', 'spectral_arrow': '',
    'text_display': '', 'tnt': 'fuse:80s', 'trident': '', 'wind_charge': '',
}
# `/data merge` does not write these kinds yet, and a bolt is gone after a random number of flashes.
ONLY_SUMMONED = {'cushion', 'end_crystal', 'ender_dragon', 'ominous_item_spawner', 'lightning_bolt'}
# Around the entity only: the two worlds hold other animals.
NEAR = 'x=4,y=200,z=4,distance=..8'


def program():
    ops = []

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': '/' + text, 'label': label})

    cmd('gamerule spawn_mobs false', 'no spawns')
    cmd('forceload add 0 0', 'force')
    ops.append({'op': 'settle', 'required_chunks': [[0, 0]]})
    for kind, own in KINDS.items():
        for start in (44, 2, 0, -3):
            nbt = ','.join(p for p in ('NoGravity:1b', f'PortalCooldown:{start}', own) if p)
            cmd(f'summon {kind} 4.5 200 4.5 {{{nbt}}}', f'{kind}, {start}: summon')
            changes = ('', '{PortalCooldown:9}', '{Glowing:1b}', '{PortalCooldown:0}', '{PortalCooldown:3}')
            for change in changes[:1] if kind in ONLY_SUMMONED else changes:
                what = f'{kind}, {start}, {change or "summoned"}'
                if change:
                    cmd(f'data merge entity @e[type={kind},{NEAR},limit=1] {change}', f'{what}: merge')
                for n in range(3):
                    cmd(f'data get entity @e[type={kind},{NEAR},limit=1] PortalCooldown', f'{what}: {n} ticks')
                    ops.append({'op': 'tick', 'n': 1})
            cmd(f'kill @e[type={kind},{NEAR}]', f'{kind}, {start}: kill')
            ops.append({'op': 'tick', 'n': 1})
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'portal-cooldown')]
    driver.corpus_module.groups = lambda: [('portal cooldown', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
