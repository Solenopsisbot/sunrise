#!/usr/bin/env python3
"""Boats placed by hand and shot by a dispenser: each has a UUID of its own, so a level can hold more than one."""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver  # noqa: E402

COUNT = '/execute if entity @e[type=oak_boat]'
NONE = '/execute if entity 00000000-0000-0000-0000-000000000000'


def cmd(text, label, **extra):
    return {'op': 'cmd', 'cmd': text, 'label': label, **extra}


def groups():
    ops = [cmd(text, 'setup') for text in ('/gamemode creative', '/forceload add 0 0 31 31', '/fill 0 199 0 31 199 15 stone')]
    ops.append({'op': 'settle'})
    ops.append(cmd('/item replace entity @s weapon.mainhand with oak_boat', 'by hand'))
    for index, x in enumerate((4.5, 8.5, 12.5)):
        ops += [cmd(f'/tp @s {x} 200 3.5 0 45', 'by hand'),
                {'op': 'use_item', 'sequence': index + 1, 'yaw': 0.0, 'pitch': 45.0, 'label': 'by hand'},
                {'op': 'tick', 'n': 2, 'label': 'by hand'}, cmd(COUNT, 'by hand'), cmd(NONE, 'by hand')]
    for x in (18, 22, 26):
        ops += [cmd(f'/setblock {x} 200 8 dispenser[facing=south]{{Items:[{{Slot:0b,id:"minecraft:oak_boat",count:1}}]}}', 'dispensed'),
                cmd(f'/setblock {x} 199 9 water', 'dispensed'), cmd(f'/setblock {x} 201 8 redstone_block', 'dispensed'),
                {'op': 'tick', 'n': 6, 'label': 'dispensed'}, cmd(COUNT, 'dispensed'), cmd(NONE, 'dispensed')]
    ops.append(cmd('/kill @e[type=oak_boat]', 'cleanup'))
    return [('boat uuids', ops)]


def main():
    driver.corpus_module.groups = groups
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
