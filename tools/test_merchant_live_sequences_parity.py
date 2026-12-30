#!/usr/bin/env python3
"""A level-up draws its new offers from the world's own trade set sequences, whatever happened since the window opened.

Each case opens a villager one experience point short of the next level, moves the next level's sequence with a command or
another villager, or leaves it, then trades once or closes. The offers and the sequence's next draw say where it stands.
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

JOBS = ('mason', 'librarian', 'weaponsmith')
# The experience at which a level ends.
NEEDED = {1: 10, 2: 70, 3: 150, 4: 250}


class Program:
    def __init__(self):
        self.ops = []
        self.asked = 0
        for text in ('/gamerule spawn_mobs false', '/gamemode survival @s', '/tp @s 2.5 200 0.5', '/forceload add 0 0'):
            self.cmd(text, 'world')
        self.ops.append({'op': 'tick', 'n': 40})
        # Loot elsewhere in the world would add sequences of its own to what `/random reset *` counts.
        self.cmd('/tick freeze', 'frozen')

    def cmd(self, text, label):
        self.ops.append({'op': 'cmd', 'cmd': text, 'label': label})

    def act(self, action, **more):
        self.ops.append({'op': 'merchant_action', 'action': action, **more})

    def villager(self, label, job, level):
        self.asked += 1
        offer = ('{buy:{id:"minecraft:emerald",count:1},sell:{id:"minecraft:glass",count:1},uses:0,maxUses:9,rewardExp:0b,xp:1,'
                 'priceMultiplier:0f,demand:0,specialPrice:0}')
        self.cmd('/summon villager 2 200 2 {Tags:["v"],UUID:[I;0,0,0,%d],NoAI:1b,NoGravity:1b,VillagerData:{profession:"%s",level:%d,'
                 'type:"plains"},Xp:%d,Offers:{Recipes:[%s]}}' % (self.asked, job, level, NEEDED[level] - 1, offer), f'{label}: villager')
        return f'00000000-0000-0000-0000-{self.asked:012x}'

    def open(self, uuid):
        self.act('open', uuid=uuid)

    def trade(self, label, uuid):
        """One emerald for one glass, which ends the level, and what the villager offers then."""
        self.act('select', index=0)
        self.act('click', slot=2)
        self.act('click', slot=31)
        self.offers(label, uuid)

    def offers(self, label, uuid):
        self.cmd(f'/data get entity {uuid} VillagerData.level', f'{label}: level')
        self.cmd(f'/data get entity {uuid} Offers', f'{label}: offers')

    def next(self, label, sequence):
        self.cmd(f'/random value 0..1000000000 {sequence}', f'{label}: next draw')

    def seed(self, label, sequence, seed):
        self.cmd(f'/random reset {sequence} {seed} false false', f'{label}: seed')


def moves(program, name, sequence, label):
    if name == 'reset':
        program.seed(label, sequence, 77)
    elif name == 'reset all':
        program.cmd('/random reset * 78 false true', f'{label}: seed all')
    elif name == 'drawn':
        program.next(label + ', open', sequence)


def program():
    p = Program()
    for job in JOBS:
        for level in range(1, 5):
            sequence = f'minecraft:trade_set/{job}/level_{level + 1}'
            for move in ('left alone', 'reset', 'reset all', 'drawn'):
                for ending in ('trades', 'closes'):
                    label = f'{job} {level} {move}, {ending}'
                    p.cmd('/clear @s', f'{label}: clear')
                    p.cmd('/item replace entity @s hotbar.0 with emerald 4', f'{label}: emeralds')
                    p.seed(label, sequence, level)
                    first = p.villager(label, job, level)
                    p.open(first)
                    moves(p, move, sequence, label)
                    if ending == 'trades':
                        p.trade(label, first)
                        p.next(label + ', still open', sequence)
                    p.act('close')
                    p.next(label, sequence)
                    p.ops.append({'op': 'tick', 'n': 1})
                    p.next(label + ', later', sequence)
                    # The same job's next villager goes on from there.
                    other = p.villager(label + ', next', job, level)
                    p.open(other)
                    p.trade(label + ', next', other)
                    p.act('close')
                    p.next(label + ', next', sequence)
                    p.cmd('/tp @e[tag=v] 8 -200 8', f'{label}: away')
                    p.cmd('/kill @e[tag=v]', f'{label}: kill')
    return p.ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'trading-live-sequences')]
    driver.corpus_module.groups = lambda: [('live sequences', program())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
