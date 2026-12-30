#!/usr/bin/env python3
"""An End gateway lets the next entity in on vanilla's tick.

`TheEndGatewayBlockEntity.triggerCooldown` sets 40 ticks and queues a block event; the next tick's `runBlockEvents`,
before the entities, calls `triggerEvent`, which sets the 40 again. So the gateway is closed for 41 ticks after an
entity, and also after the cooldown it starts by itself every 2400 ticks of `Age`.

Two ender pearls wait in one gateway, in vanilla and in Sunrise. After every tick `/execute if entity` tells whether
each is still there, so both must leave on the same tick. A gateway replaced in the tick after an entry still gets the
queued event.

The event has no position of its own but the `MutableBlockPos` of `Entity.checkInsideBlocks`, so it runs at the last
block of the box that walk was in. When that is not the gateway, nothing sets the 40 again: it opens after 40 ticks.
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

GATEWAY = 'setblock 2 200 2 end_gateway{Age:%dL,exit_portal:[I;8,210,8],ExactTeleport:1b}'
PEARL = 'ender_pearl 2.5 200.2 2.5 {Tags:["%s"],NoGravity:1b%s}'
FIRST, SECOND = PEARL % ('a', ''), PEARL % ('b', '')
AGAIN = ('/setblock 2 200 2 air', '/' + GATEWAY % 200)
# name, the gateway's age, entities, ticks, {tick: command}
CASES = [
    ('two', 200, [FIRST, SECOND], 90, {}),
    ('later', 200, [FIRST], 90, {20: '/summon ' + SECOND}),
    ('at the end', 200, [FIRST], 90, {40: '/summon ' + SECOND}),
    ('one tick after', 200, [FIRST], 90, {41: '/summon ' + SECOND}),
    ('cooling', 200, [PEARL % ('a', ',PortalCooldown:20')], 86, {}),
    ('own cooldown', 2396, [], 50, {5: '/summon ' + FIRST}),
    ('replaced at once', 200, [FIRST, SECOND], 45, {1: AGAIN}),
    ('replaced', 200, [FIRST, SECOND], 45, {2: AGAIN}),
    ('replaced later', 200, [FIRST, SECOND], 45, {5: AGAIN}),
]
AT = 'ender_pearl %s 200.2 %s {Tags:["%s"],NoGravity:1b,Motion:[%s]}'
STILL = '0d,0d,0d'
# The first pearl's walk ends in another block than the gateway: over an edge, or at the end of a fast move.
CASES += [(f'over an edge at {x} {z}', 200, [AT % (x, z, 'a', STILL), AT % (2.5, 2.5, 'b', STILL)], 50, {})
          for x, z in ((2.95, 2.5), (2.05, 2.5), (2.5, 2.95), (2.95, 2.95), (2.05, 2.95))]
CASES += [(f'flying {motion} from {x} {y} {z}', 200,
           [f'ender_pearl {x} {y} {z} {{Tags:["a"],NoGravity:1b,Motion:[{motion}]}}'], 60, {8: '/summon ' + SECOND})
          for x, y, z, motion in (
              (-2.5, 200.5, 2.5, '3d,0d,0d'), (-2.4, 200.5, 2.95, '3d,0d,0d'), (7.5, 200.5, 2.5, '-3d,0d,0d'),
              (2.5, 206.5, 2.5, '0d,-3d,0d'), (2.95, 206.4, 2.5, '0d,-3d,0d'), (2.5, 194.5, 2.95, '0d,3d,0d'),
              (-3.5, 205.6, -2.5, '2.1d,-1.9d,1.7d'), (8.3, 204.9, 7.9, '-1.7d,-1.3d,-1.5d'), (1.5, 200.5, 2.5, '0.9d,0d,0d'),
              (1.6, 200.9, 2.9, '0.3d,0.1d,0d'), (3.4, 201.4, 2.1, '-0.3d,-0.3d,0d'))]
# One pearl in two gateways side by side closes both: the next waits in the one or the other.
BOTH = '/' + (GATEWAY % 200).replace('setblock 2', 'setblock 3')
CASES += [(f'two gateways, next at {x}', 200, [AT % (3.0, 2.5, 'a', STILL), AT % (x, 2.5, 'b', STILL)], 50, {0: BOTH})
          for x in (2.5, 3.5, 3.0)]
CASES += [('one in each gateway', 200, [AT % (2.5, 2.5, 'a', STILL), AT % (3.5, 2.5, 'b', STILL)], 50, {0: BOTH})]


def program():
    ops = []

    def cmd(text, label, result=None):
        op = {'op': 'cmd', 'cmd': text, 'label': label}
        if result is not None:
            op['expect_result'] = result
        ops.append(op)

    cmd('/gamerule spawn_mobs false', 'no spawns')
    cmd('/gamerule show_advancement_messages false', 'no advancement messages')
    cmd('/execute in minecraft:the_end run tp @s 28.5 230 8.5', 'to the End, out of the way')
    ops.append({'op': 'settle'})
    for name, age, entities, ticks, changes in CASES:
        cmd('/' + GATEWAY % age, name + ': gateway', 1)
        if 0 in changes:
            cmd(changes[0], name + ': other gateway', 1)
        for entity in entities:
            cmd('/summon ' + entity, name + ': summon', 1)
        for tick in range(1, ticks + 1):
            ops.append({'op': 'tick', 'n': 1})
            for tag in 'ab':
                cmd(f'/execute if entity @e[tag={tag},x=2,y=200,z=2,dx=1,dy=0,dz=0]', f'{name}: {tag} at {tick}')
                cmd(f'/execute if entity @e[tag={tag},x=8,y=210,z=8,dx=0,dy=0,dz=0]', f'{name}: {tag} through at {tick}')
            change = changes.get(tick, ())
            for text in (change,) if isinstance(change, str) else change:
                cmd(text, f'{name}: change at {tick}')
        for tag in 'ab':
            cmd(f'/kill @e[tag={tag}]', f'{name}: kill {tag}')
        cmd('/fill 2 200 2 3 200 2 air', name + ': remove')
        ops.append({'op': 'tick', 'n': 2})
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'gateway-cooldown-trip')]
    driver.corpus_module.groups = lambda: [('gateway cooldown trip', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
