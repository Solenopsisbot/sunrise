#!/usr/bin/env python3
"""A command run in the Overworld acts on the entities `@e` finds in the Nether and the End.

`EntitySelector.findEntities` goes through every level when the selector has no position, distance or box, and the
command then acts on the entity itself, in its own level. Each command runs in vanilla and in Sunrise on entities of
the Nether, the End and the Overworld; `execute in` reads the result where the entity is.
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

KINDS = {
    'mob': ('pig', '{NoAI:1b,NoGravity:1b%s}'),
    'zombie': ('zombie', '{NoAI:1b,NoGravity:1b,PersistenceRequired:1b%s}'),
    'item': ('item', '{Item:{id:"minecraft:stone",count:3},NoGravity:1b,Age:-32768s%s}'),
    'cart': ('chest_minecart', '{NoGravity:1b%s}'),
    'boat': ('oak_boat', '{NoGravity:1b%s}'),
    'stand': ('armor_stand', '{NoGravity:1b%s}'),
    'orb': ('experience_orb', '{Value:3s,NoGravity:1b,Age:-32768s%s}'),
    'marker': ('marker', '{%s}'),
    'display': ('text_display', '{%s}'),
}
LEVELS = {'nether': 'the_nether', 'end': 'the_end', 'here': 'overworld'}
COMMANDS = [
    'tag {s} add seen', 'data get entity {s} Pos',
    'data merge entity {s} {{CustomName:"m"}}', 'data modify entity {s} Tags append value "more"',
    'execute as {s} run data get entity @s Pos', 'execute at {s} run summon marker ~ ~1 ~ {{Tags:["at"]}}',
    'execute as {s} at @s run summon marker ~ ~2 ~ {{Tags:["asat"]}}', 'execute if entity {s}',
    'execute positioned as {s} run summon marker ~ ~3 ~ {{Tags:["posas"]}}',
    'effect give {s} glowing 30 1', 'effect clear {s}', 'attribute {s} max_health base get',
    'attribute {s} max_health base set 30', 'enchant {s} sharpness', 'rotate {s} 90 10', 'team add t', 'team join t {s}',
    'scoreboard objectives add o dummy', 'scoreboard players set {s} o 4', 'scoreboard players get {s} o',
    'ride {s} mount @e[tag=seat,limit=1]', 'ride {s} dismount', 'ride {s} mount @e[tag=other,limit=1]',
    'ride @e[tag=other,limit=1] mount {s}', 'ride @e[tag=rider,limit=1] mount {s}', 'ride @e[tag=rider,limit=1] dismount',
    'execute as @e[tag=rider,limit=1] on vehicle run tag @s add vehicle', 'tp {s} 1 105 1', 'tag {s} remove x',
    'tag {s} list', 'execute as {s} run tag @s add self', 'execute as {s} if entity @s[tag=x,distance=..9000]',
    'execute as {s} if entity @s[distance=..1]', 'execute as {s} run say hi', 'say {s}', 'swing {s}',
    'rotate {s} facing entity @e[tag=other,limit=1] eyes', 'rotate @e[tag=other,limit=1] facing entity {s} eyes',
    'execute as {s} positioned 0 100 0 rotated 30 10 anchored eyes run summon marker ^ ^ ^2 {{Tags:["eyes"]}}',
    'execute rotated as {s} positioned 0 100 0 run summon marker ^ ^ ^3 {{Tags:["rot"]}}',
    'execute positioned 0 100 0 facing entity {s} eyes run summon marker ^ ^ ^3 {{Tags:["face"]}}',
    'execute as {s} run team join t', 'execute as {s} run trigger o', 'tp @e[tag=other,limit=1] 3 105 3 facing entity {s}',
    'tp @e[tag=other,limit=1] 3 105 3 facing entity {s} eyes', 'tp {s} 3 105 3 facing entity @e[tag=other,limit=1] eyes',
    'execute anchored eyes run tp @e[tag=other,limit=1] 3 105 3 facing entity {s} eyes',
    'data get entity 0-0-0-0-59 Pos', 'tag 0-0-0-0-59 add uuid',
]
TWINS = [
    'data get entity {u} Pos', 'tag {u} add seen', 'execute as {u} run data get entity @s CustomName',
    'scoreboard players set {u} o 4', 'scoreboard players add {u} o 3', 'scoreboard players add 0-0-0-0-77 o 3',
    'scoreboard players get {u} o', 'scoreboard players operation {u} o += {u} o', 'team join t {u}', 'team leave {u}',
    'execute if score {u} o = {u} o', 'execute store result score {u} o run seed', 'scoreboard players list {u}',
]
AFTER = ['Tags', 'Pos', 'CustomName', 'Rotation', 'Health', 'Item', 'Items', 'equipment']


def program(level):
    ops = []
    where = LEVELS[level]
    away = 'overworld' if level != 'here' else 'the_nether'

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': '/' + text, 'label': label})

    cmd('gamerule spawn_mobs false', 'no spawns')
    for name in (where, away):
        cmd(f'execute in {name} run forceload add 0 0', 'force')
    ops.append({'op': 'settle', 'required_chunks': [[0, 0]]})
    # The chunks of the other levels load beside the ticks: real time has to pass before their entities are found.
    ops.append({'op': 'tick', 'n': 200, 'pace_ms': 50})
    cmd('kill @e[type=!player]', 'none from the level before')
    cmd(f'execute in {where} run fill 0 100 0 15 110 15 air', 'room')
    cmd(f'execute in {where} run fill 0 99 0 15 99 15 stone', 'floor')
    cmd(f'execute in {where} run summon oak_boat 12.5 104 12.5 {{NoGravity:1b,Tags:["seat"]}}', 'seat')
    cmd(f'execute in {away} run fill 0 100 0 15 110 15 air', 'room away')
    cmd(f'execute in {away} run summon pig 9.5 104 9.5 {{NoAI:1b,NoGravity:1b,Tags:["other"]}}', 'other')
    cmd(f'execute in {where} run summon pig 7.5 104 7.5 {{NoAI:1b,NoGravity:1b,Tags:["rider"]}}', 'rider')
    for kind, (entity, nbt) in KINDS.items():
        nbt = nbt % (',Tags:["x"]' if nbt != '{%s}' else 'Tags:["x"]')
        for form in COMMANDS:
            text = form.format(s='@e[tag=x,limit=1]')
            label = f'{level}, {kind}: {text}'
            cmd(f'execute in {where} run summon {entity} 4.5 102 4.5 {nbt}', label + ' (summon)')
            cmd(text, label)
            for path in AFTER:
                cmd(f'execute in {where} run data get entity @e[tag=x,limit=1] {path}', f'{label}: {path}')
            if 'facing entity {s}' in form:
                cmd('data get entity @e[tag=other,limit=1] Rotation', f'{label}: other')
                cmd(f'execute in {away} run tp @e[tag=other,limit=1] 9.5 104 9.5 0 0', f'{label} (back)')
            if 'team join' in form:
                cmd('execute if entity @e[tag=x,team=t]', f'{label}: team')
                cmd('team empty t', f'{label} (empty)')
            if 'summon' in text:
                for path in ('Pos', 'Rotation'):
                    cmd(f'data get entity @e[type=marker,tag=!x,limit=1] {path}', f'{label}: marker {path}')
                cmd(f'execute in {where} positioned 4.5 102 4.5 if entity @e[type=marker,tag=!x,distance=..20]', label)
            cmd(f'execute in {where} run kill @e[tag=x]', label + ' (clear)')
            cmd('kill @e[type=marker]', label + ' (markers)')
            cmd('kill @e[tag=x]', label + ' (rest)')
        cmd(f'execute in {where} run summon {entity} 4.5 102 4.5 {nbt}', f'{level}, {kind}: kill (summon)')
        cmd('kill @e[tag=x]', f'{level}, {kind}: kill')
        cmd(f'execute in {where} if entity @e[tag=x,x=0,dx=15]', f'{level}, {kind}: left after kill')
        ops.append({'op': 'tick', 'n': 1})
    # One UUID in two levels, whichever was summoned first and wherever the command runs.
    twin = '00000000-0000-0000-0000-000000000077'
    for first, second in ((where, away), (away, where)):
        for form in TWINS:
            label = f'{level}, twins {first} then {second}: {form}'
            for name, x in ((first, 3.5), (second, 9.5)):
                cmd(f'execute in {name} run summon pig {x} 102 4.5 '
                    f'{{NoAI:1b,NoGravity:1b,Tags:["twin"],CustomName:"{name}",UUID:[I;0,0,0,119]}}', label + ' (summon)')
            for source in (where, away):
                cmd(f'execute in {source} run {form.format(u=twin)}', f'{label}, from {source}')
            cmd(f'scoreboard players get {twin} o', label + ': score')
            for name in (where, away):
                cmd(f'execute in {name} run data get entity @e[tag=twin,x=0,dx=15,limit=1] Tags', f'{label}: {name}')
            cmd('kill @e[tag=twin]', label + ' (clear)')
            cmd(f'scoreboard players reset {twin}', label + ' (reset)')
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'command-other-dimension')]
    driver.corpus_module.groups = lambda: [(f'command on an entity in {k}', program(k)) for k in LEVELS]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
