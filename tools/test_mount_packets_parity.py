#!/usr/bin/env python3
"""A player put on a boat, a minecart and a horse by `/ride` on a dedicated server, against vanilla's, seen by a
vanilla client.

A vanilla dedicated server and Sunrise's (`sunrise-client --dedicated --nogui`) each serve a copy of one flat world
vanilla generated first, with Alice an operator. LocatorBarClient (a player made of vanilla's protocol code), with
`mounts on`, records each teleport as its packet carries it (exact numbers, motion, rotation, relative flags), each
passenger list in order (Alice as `self`) and the effects of entities other than Alice.

ServerPlayer.startRiding seats Alice (positionRider), teleports her there keeping her look (Relative.ROTATION),
sends a living vehicle's effects (PlayerList.sendActiveEffects) and the vehicle's passengers, all before the
command's reply; the tracker sends the passengers again on its next look.
- The boat already carries a pig, so Alice sits first, in the front seat of a full boat (getPassengers().indexOf),
  and she faces 150 degrees from it: AbstractBoat.clampRotation leaves her at 105, which `/data get` shows.
- The minecart floats (NoGravity) at y 0.04 over a stone floor, where adding the cart's attachment and then taking
  off the player's rounds differently from taking off their difference.
- The horse (NoAI, so it keeps its facing) has an infinite Speed without particles.

Alice's teleports, passenger lists, the other entities' effects and the command replies in the mount steps and the
one after the boat's are compared exactly. Random UUIDs in entity hovers and insertions are normalized after checking
that each vehicle's hover and insertion agree. Clearing the world and the dismounts between the mounts are not compared.
"""
import json
import re
import sys

try:
    from . import test_locator_bar_parity as locator
except ImportError:
    import test_locator_bar_parity as locator

NAME = 'mount-packets-parity'


def build(command):
    return f'cmd Alice {command}'


def nearest(kind):
    return f'@e[type=minecraft:{kind},limit=1,sort=nearest]'


SCRIPT = [
    ('setup', [
        'chat on', 'mounts on',
        build('gamerule spawn_monsters false'), build('gamerule spawn_mobs false'),
        build('forceload add -16 -16 16 16'),
        build('tp @s 1.0 -60 0.5 150 0'),
        # A floor under the cart, so its dismount sets Alice down on it rather than in the air.
        build('fill 1 -1 -1 5 -1 2 minecraft:stone'),
    ]),
    # The flat world's own slimes and animals load with their chunks, after the setup: one that bumps the boat takes
    # its last seat. Once they are gone, the vehicles are summoned.
    ('off-world', [
        build('kill @e[type=!minecraft:player]'),
        build('summon minecraft:oak_boat 1.0 -60 0.5 {Rotation:[0f,0f]}'),
        build('summon minecraft:pig 1.0 -60 0.5 {NoAI:1b}'),
        build(f'ride {nearest("pig")} mount {nearest("oak_boat")}'),
        build('summon minecraft:minecart 3.0 0.04 0.5 {NoGravity:1b,Rotation:[0f,0f]}'),
        build('summon minecraft:horse 5.0 -60 0.5 {NoAI:1b,Rotation:[0f,0f]}'),
        build(f'effect give {nearest("horse")} minecraft:speed infinite 1 true'),
    ]),
    ('boat', [build(f'ride @s mount {nearest("oak_boat")}')]),
    ('seated', [
        build('data get entity @s Rotation'),
        build('rotate @s 0 0'),
        build('effect give @s minecraft:instant_health 1 9 true'),
    ]),
    ('off-boat', [build('ride @s dismount')]),
    ('minecart', [build(f'ride @s mount {nearest("minecart")}')]),
    ('off-minecart', [build('ride @s dismount')]),
    ('horse', [build(f'ride @s mount {nearest("horse")}')]),
]

MOUNTS = ('boat', 'minecart', 'horse')
ENTITY_REPLIES = {
    'boat': ('minecraft:oak_boat',),
    'minecart': ('minecraft:minecart',),
    'horse': ('minecraft:horse',),
}

KEPT = ('teleport', 'passengers', 'other-effect', 'chat', 'error')

# The replies that name an entity. Their UUIDs are random, so compare the complete component after normalizing them.
NAMES_ENTITY = ('"commands.ride.mount.success"',)
UUID = re.compile(r'[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}')


def canonical_uuid(value):
    if isinstance(value, list) and len(value) == 4 and all(isinstance(word, int) for word in value):
        bits = 0
        for word in value:
            bits = (bits << 32) | (word & 0xFFFFFFFF)
        raw = f'{bits:032x}'
        return f'{raw[:8]}-{raw[8:12]}-{raw[12:16]}-{raw[16:20]}-{raw[20:]}'
    if isinstance(value, str) and UUID.fullmatch(value):
        return value.lower()
    return None


def entity_hover_nodes(value):
    """Entity hover styles and the component that carries each insertion."""
    if isinstance(value, dict):
        hover = value.get('hover_event')
        if isinstance(hover, dict) and hover.get('action') == 'show_entity':
            yield value, hover
        for child in value.values():
            yield from entity_hover_nodes(child)
    elif isinstance(value, list):
        for child in value:
            yield from entity_hover_nodes(child)


def validate_entity_reply(text, expected_types):
    try:
        component = json.loads(text)
    except json.JSONDecodeError as error:
        return f'not component JSON: {error}'
    nodes = list(entity_hover_nodes(component))
    for entity_type in expected_types:
        matches = [(node, hover) for node, hover in nodes if hover.get('id') == entity_type]
        if not matches:
            return f'missing show_entity hover for {entity_type}'
        if not any(
            canonical_uuid(hover.get('uuid')) == canonical_uuid(node.get('insertion'))
            and canonical_uuid(node.get('insertion')) is not None
            for node, hover in matches
        ):
            return f'{entity_type} hover UUID does not match its insertion'
    return None


def normalize_uuids(value):
    if isinstance(value, dict):
        normalized = {}
        for key, child in value.items():
            if key in ('uuid', 'insertion', 'value') and canonical_uuid(child) is not None:
                normalized[key] = 'U'
            else:
                normalized[key] = normalize_uuids(child)
        return normalized
    if isinstance(value, list):
        return [normalize_uuids(child) for child in value]
    return value


def shown(lines):
    """Alice's teleports, passenger lists, other entities' effects and command replies from the first mount on; the
    setup and the steps between the mounts (`off-*`: clearing the world, the dismounts) are left out."""
    steps = {f'step={step}' for step, _ in SCRIPT if step != 'setup' and not step.startswith('off-')}
    kept = []
    for line in lines:
        parts = line.split(' ', 3)
        if len(parts) < 3 or parts[1] not in steps or parts[2] not in KEPT:
            continue
        key = next((key for key in NAMES_ENTITY if key in line), None)
        step = parts[1].removeprefix('step=')
        if key and step in ENTITY_REPLIES:
            if len(parts) < 4:
                kept.append(f'{parts[0]} {parts[1]} invalid entity reply: missing component JSON')
                continue
            error = validate_entity_reply(parts[3], ENTITY_REPLIES[step])
            if error:
                kept.append(f'{parts[0]} {parts[1]} invalid entity reply: {error}')
                continue
            component = normalize_uuids(json.loads(parts[3]))
            kept.append(' '.join(parts[:3] + [json.dumps(component, sort_keys=True)]))
        else:
            kept.append(line)
    return kept


def check(vanilla, vanilla_all):
    """Each mount's packets reach vanilla's client in startRiding's order, before the reply: the seat teleport, the
    horse's effect, then the passengers."""
    for step, entity_types in ENTITY_REPLIES.items():
        reply_line = next((line for line in vanilla_all
                           if f'step={step}' in line and ' chat ' in line and NAMES_ENTITY[0] in line), None)
        reply = reply_line.split(' ', 3)[3] if reply_line and len(reply_line.split(' ', 3)) == 4 else None
        if reply is None:
            return f'vanilla had no entity-naming ride reply at {step}'
        error = validate_entity_reply(reply, entity_types)
        if error:
            return f'vanilla {step} reply: {error}'
    for step in MOUNTS:
        kinds = []
        for line in vanilla:
            parts = line.split(' ')
            if parts[1] != f'step={step}':
                continue
            if parts[2] == 'chat' and NAMES_ENTITY[0] in line:
                kinds.append('reply')
                break
            if parts[2] in ('teleport', 'other-effect', 'passengers') and parts[2] not in kinds:
                kinds.append(parts[2])
        want = ['teleport'] + (['other-effect'] if step == 'horse' else []) + ['passengers', 'reply']
        if kinds != want:
            return f'vanilla\'s {step} mount sent {kinds}, not {want}'
    return None


def main():
    lines = locator.one_player(NAME, SCRIPT, shown, check, 'A player put on a boat, a minecart and a horse by /ride '
                               'on a dedicated server: the seat teleport, the mount\'s effects and the passengers '
                               'before the reply.')
    print(f'mount packets: {len(lines)} lines identical')


if __name__ == '__main__':
    try:
        main()
    except AssertionError as error:
        sys.exit(f'{NAME}: {error}')
