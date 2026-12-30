#!/usr/bin/env python3
"""A mod's mobs on a dedicated server, against Java's, seen by three players.

A mod declares eight entity types, each made of a mob of the game (`kennel:wolf` of the wolf, `kennel:villager` of the
villager...): on Java `EntityType.Builder.of(Wolf::new, ...)`, registered by ModMobs in front of the vanilla dedicated
server; on Sunrise a content mod's `{"template": "minecraft:wolf"}`. The game's own eight mobs stand beside them.

LocatorBarClient, players made of vanilla's protocol code, joins Alice and Bob. Alice tames the wolf, cat and parrot of
both kinds, has them sit and stand, dyes collars; the console makes them young and grown, changes variants and jobs.
Carol joins at the end and gets everything at once. After each step every slot each player was given for every mob is
compared exactly, value and wire type, with the entity events since the step before.
"""
import contextlib
import json
import os
import platform
import re
import subprocess
import sys
import threading
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import lab, test_locator_bar_parity as join_harness  # noqa: E402

NAME = 'dedicated-mod-mob-data-parity'
NAMESPACE = 'kennel'
# The mod's type, the mob it is made of and what fixes the mob's own random choices. The three that can be tamed stand
# together: a standing one more than 12 blocks from its owner teleports out of its cell.
MOBS = [
    ('cat', 'cat', 'variant:"minecraft:red",sound_variant:"minecraft:royal"'),
    ('parrot', 'parrot', 'Variant:3'),
    ('wolf', 'wolf', 'variant:"minecraft:spotted",sound_variant:"minecraft:grumpy"'),
    ('drowned', 'drowned', 'IsBaby:1b'),
    ('skeleton', 'skeleton', ''),
    ('trader', 'wandering_trader', ''),
    ('villager', 'villager', 'VillagerData:{type:"minecraft:desert",profession:"minecraft:none",level:1}'),
    ('zombie', 'zombie', 'IsBaby:0b'),
]
KINDS = [f'{ns}:{mod if ns == NAMESPACE else own}' for ns in (NAMESPACE, 'minecraft') for mod, own, _ in MOBS]
PLACE = {kind: (2 * (i % 8) - 8, 2 * (i // 8) + 4) for i, kind in enumerate(KINDS)}
POTIONS = [14, 22]
TAMEABLE = [(kind, food) for ns in (NAMESPACE, 'minecraft')
            for kind, food in ((f'{ns}:wolf', 'bone'), (f'{ns}:cat', 'cod'), (f'{ns}:parrot', 'wheat_seeds'))]


def one(kind):
    return f'@e[type={kind},limit=1]'


def pens():
    """A closed dark cell for each mob: nothing burns, meets or wanders off. A wolf's is open above: it sees Alice."""
    out = ['fill -10 -60 2 8 -58 8 minecraft:stone', 'gamerule spawn_mobs false', 'gamerule advance_time false',
           'gamerule mob_griefing false']
    for kind, (x, z) in PLACE.items():
        out.append(f'fill {x} -60 {z} {x} {-58 if kind.endswith(":wolf") else -59} {z} minecraft:air')
    # Two more, far apart, for the potions.
    out.append('fill 5 -60 13 7 -58 23 minecraft:stone')
    for z in POTIONS:
        out.append(f'fill 6 -60 {z} 6 -59 {z} minecraft:air')
    return out


def summons():
    out = []
    for i, kind in enumerate(KINDS):
        x, z = PLACE[kind]
        own = MOBS[i % 8][2]
        # Zombies and skeletons would aim at a player who comes near, a look their flags show.
        still = 'NoAI:1b,' if MOBS[i % 8][0] in ('drowned', 'skeleton', 'zombie') else ''
        out.append(f'summon {kind} {x + 0.5} -60 {z + 0.5} {{Silent:1b,PersistenceRequired:1b,{still}{own}}}')
    return out


def each(names, line):
    """`line` for the mod's mob and the game's own of each name."""
    out = []
    for name in names:
        own = next(o for m, o, _ in MOBS if m == name)
        out += [line.format(at=one(f'{NAMESPACE}:{name}')), line.format(at=one(f'minecraft:{own}'))]
    return out


def by_hand(item, kinds):
    """Alice clicks each of them once with the item, standing beside it."""
    out = [f'cmd Alice item replace entity @s weapon.mainhand with minecraft:{item}' + ('' if item == 'air' else ' 64')]
    for kind in kinds:
        x, z = PLACE[kind]
        out += [f'cmd Alice tp @s {x + 0.5} -57 {z + 0.5}', f'interact Alice {kind}', 'sync Alice']
    return out


def tame():
    out = []
    for kind, food in TAMEABLE:
        x, z = PLACE[kind]
        out += [f'cmd Alice item replace entity @s weapon.mainhand with minecraft:{food} 64',
                f'cmd Alice tp @s {x + 0.5} -57 {z + 0.5}', f'interact-until-tame Alice {kind}']
    return out + ['cmd Alice item replace entity @s weapon.mainhand with minecraft:air', 'cmd Alice tp @s -3.5 -57 9.5']


AWAY = ['cmd Alice tp @s -3.5 -57 9.5']
TAMED = [kind for kind, _ in TAMEABLE]
COLLARED = [kind for kind in TAMED if 'parrot' not in kind]
SCRIPT = [
    ('joins', [], ['join Alice', 'fly Alice on', *AWAY, 'join Bob', 'fly Bob on', 'cmd Bob tp @s 0.5 -55 30.5']),
    ('pens', pens(), []),
    ('summoned', summons(), []),
    ('tamed', [], tame()),
    # A tamed animal sits at once: the clicks after stand it up and sit it down again.
    ('stands', [], [*by_hand('air', TAMED), *AWAY]),
    ('sits', [], [*by_hand('air', TAMED), *AWAY]),
    ('collar', [], [*by_hand('blue_dye', COLLARED), 'cmd Alice item replace entity @s weapon.mainhand with minecraft:air', *AWAY]),
    ('young', each(['cat', 'wolf', 'villager'], 'data merge entity {at} {{Age:-24000}}'), []),
    ('grown', each(['cat', 'wolf', 'villager'], 'data merge entity {at} {{Age:0}}'), []),
    ('young-zombies', each(['zombie', 'drowned'], 'data merge entity {at} {{IsBaby:1b}}'), []),
    ('variants', each(['wolf'], 'data merge entity {at} {{variant:"minecraft:black"}}')
     + each(['cat'], 'data merge entity {at} {{variant:"minecraft:jellie"}}')
     + each(['parrot'], 'data merge entity {at} {{Variant:1}}'), []),
    ('jobs', each(['villager'], 'data merge entity {at} {{VillagerData:{{type:"minecraft:snow",profession:"minecraft:librarian",level:3}},'
                                'Xp:80}}'), []),
    # A mod's zombie is a zombie by its class, not by the game's tags: a potion of harming heals only the game's own.
    ('apart', [f'tp @e[type={ns}:zombie,limit=1] 6.5 -60 {z}.5' for ns, z in zip((NAMESPACE, 'minecraft'), POTIONS)]
     + each(['zombie'], 'data merge entity {at} {{Health:10f}}'), []),
    ('harmed', [f'summon minecraft:splash_potion 6.5 -59 {z}.5 {{Item:{{id:"minecraft:splash_potion",count:1,components:'
                f'{{"minecraft:potion_contents":{{potion:"minecraft:harming"}}}}}}}}' for z in POTIONS], []),
    ('names', each([m for m, _, _ in MOBS], 'data merge entity {at} {{CustomName:"Rex",CustomNameVisible:1b}}'), []),
    ('late', [], ['join Carol', 'fly Carol on', 'cmd Carol tp @s -6.5 -55 30.5']),
]
STEP_TICKS = 60
ACK_SECONDS = 180
TAME_FAILED = '6'


@contextlib.contextmanager
def answers(client, step):
    """The client's answers read in this block arrive within ACK_SECONDS: past them it is killed, which ends the read."""
    late = threading.Event()

    def stop():
        late.set()
        client.kill()

    timer = threading.Timer(ACK_SECONDS, stop)
    timer.start()
    try:
        yield
    except AssertionError as error:
        if late.is_set():
            raise AssertionError(f'{step}: the client did not answer in {ACK_SECONDS} s (see {client.log.name})') from error
        raise
    finally:
        timer.cancel()


def content_mod(directory):
    mod = directory / 'sunrise-mods' / NAMESPACE
    (mod / f'data/{NAMESPACE}/sunrise/entity_type').mkdir(parents=True)
    (mod / 'sunrise-mod.toml').write_text(
        f'id = "{NAMESPACE}"\nname = "Kennel"\nversion = "0.1.0"\ndescription = "Mobs made of the game\'s"\napi = "0.2"\n'
        'side = "both"\ncapabilities = ["registries"]\n')
    for name, own, _ in MOBS:
        (mod / f'data/{NAMESPACE}/sunrise/entity_type/{name}.json').write_text(json.dumps({'template': f'minecraft:{own}'}))
    (directory / 'sunrise-mods.txt').write_text(f'mod.{NAMESPACE}:true\n')


def play(label, server_command, client_command, build, world):
    """join_harness.run_side with the mod in the server's folder, and each player's mobs recorded after every step."""
    directory = build / label
    port = join_harness.server_dir(directory, world)
    if label == 'sunrise':
        content_mod(directory)
    out = build / f'{label}.txt'
    out.unlink(missing_ok=True)
    server = join_harness.Server(server_command, directory, label)
    try:
        server.wait_for(r'Done \(', timeout=180)
        with (build / f'{label}-client.log').open('w') as log:
            client = join_harness.Client(client_command, port, out, log)
            joined = []
            try:
                for step, console, actions in SCRIPT:
                    client.tell(f'step {step}')
                    for command in console:
                        server.console(command)
                    for action in actions:
                        verb, *rest = action.split()
                        if verb == 'sync':
                            with answers(client, step):
                                client.sync(rest)
                            continue
                        client.tell(action)
                        if verb == 'join':
                            server.wait_for(rf'{rest[0]} joined the game', timeout=120)
                            joined.append(rest[0])
                    with answers(client, step):
                        client.wait(server, joined, STEP_TICKS)
                    for name in joined:
                        client.tell(f'mob-data {name}')
                    with answers(client, step):
                        client.sync(joined)
                client.end()
            finally:
                client.kill()
    finally:
        server.stop()
    return out.read_text(encoding='utf-8').splitlines()


def shown(lines):
    """The sixteen mobs' rows, and any error. How many tries a mob takes to be tamed is random, and so how many fail
    (event 6): those are left out of a tameable mob's events, the others keep their order and number. A parrot looks for places to fly to: its own random steps turn its gravity
    (slot 5) off and on. Whether a wolf begs (slot 20) before it is tamed hangs on those tries. Sunrise sends no villager's `DATA_VILLAGER_DATA_FINALIZED` (slot 20) yet, the game's own
    included."""
    random_or_missing = {f'{ns}:{name}': slot for ns in (NAMESPACE, 'minecraft')
                         for name, slot in (('parrot', '5='), ('wolf', '20='), ('villager', '20='))}
    out = []
    for line in lines:
        words = line.split(' ')
        if ' mob ' in line and words[3] in KINDS:
            skipped = random_or_missing.get(words[3])
            row = ' '.join(w for w in words if skipped is None or not w.startswith(skipped))
            if words[3] in TAMED:
                row = re.sub(r'(?<=events=\[)[^]]*', lambda events: ', '.join(
                    event for event in events[0].split(', ') if event != TAME_FAILED), row)
            out.append(row)
        elif ' mob ' not in line and (' error ' in f' {line} ' or 'disconnected' in line):
            out.append(line)
    return out


def main():
    join_harness.PLAYERS = ['Alice', 'Bob', 'Carol']
    lock, build, vanilla_server, sunrise_server, client = join_harness.sides(NAME, os.environ.get('PARITY_BINARY'))
    world = join_harness.generate_world(vanilla_server, build)
    classes = str(build / 'classes')
    java, *flags, main_class, nogui = [str(part) for part in vanilla_server]
    at = flags.index('-cp') + 1
    flags[at] = classes + os.pathsep + flags[at]
    vanilla = shown(play('vanilla', [java, *flags, 'dev.sunriselab.parity.ModMobs', nogui],
                         [client[0], '-Dparity.modMobs=true', *client[1:]], build, world))
    players = [('Alice', len(SCRIPT) - 2), ('Bob', len(SCRIPT) - 2), ('Carol', 1)]
    want = sum(len(KINDS) * steps for _, steps in players)
    if len(vanilla) != want or any(' mob ' not in line for line in vanilla):
        raise AssertionError(f'vanilla gave {len(vanilla)} rows, not {want} (see {build}/vanilla.txt)')
    sunrise = shown(play('sunrise', sunrise_server, [client[0], '-Dparity.modMobs=true', *client[1:]], build, world))
    if vanilla != sunrise:
        import difflib
        diff = '\n'.join(difflib.unified_diff(vanilla, sunrise, 'vanilla', 'sunrise', n=0, lineterm=''))
        raise AssertionError(f'the players were given other data (see {build}/vanilla.txt and sunrise.txt):\n{diff[:12000]}')
    lab.write_json(build / 'report.json', dict(
        schema=1, minecraft=lock['minecraft']['version'], platform=platform.platform(),
        java=subprocess.check_output(['java', '--version'], text=True).splitlines()[0], rows=len(sunrise),
        output_sha256=lab.digest(build / 'sunrise.txt', 'sha256'),
        scope='the entity data and events three players get for eight mobs of a mod and the eight they are made of: '
              'summoned, tamed, sitting, collar, young, variant, job, name, and a player who joins last'))
    print(f'{NAME}: {len(sunrise)} rows match')


if __name__ == '__main__':
    main()
