"""Compare join-time entity tracking with the pinned Java server (issue #8784).

Start copied flat worlds on Java and Sunrise, then join both with the same recording bot.
Use the servers' packet-send ticks and verify the selected packet sequence against the
bot's wire capture. The existing pig is identified by UUID. Compare the target chunk
and the pig's AddEntity packet relative to play Login (Respawn on a dimension transfer).

    python3 tools/test_join_entity_tracking_parity.py
    python3 tools/test_join_entity_tracking_parity.py --matrix
    python3 tools/test_join_entity_tracking_parity.py --case cold-join-20

This is a real-server harness. Run with a prepared 26.3 checkout and JDK 25.
"""
import argparse
import json
import os
from pathlib import Path
import struct
import subprocess
import time
import uuid
import zipfile

import lab
import packet_capture_compare as capture_compare
import parity
import test_chunk_send_parity as chunks
import test_rust_parity as base

NAME = 'join-entity-tracking-parity'
AGENT_SOURCE = (lab.ROOT / 'mods/sunrise/src/test/java/dev/sunriselab/parity/JoinTraceAgent.java')
PLAYER = chunks.PLAYER
MOB_UUID = uuid.UUID('11223344-5566-4788-99aa-bbccddeeff00')
MOB_NBT_UUID = ','.join(str(value) for value in struct.unpack('>iiii', MOB_UUID.bytes))
PACKETS = {
    'login', 'respawn', 'player_position', 'set_chunk_cache_center', 'chunk_batch_start',
    'chunk_batch_finished', 'level_chunk_with_light', 'add_entity', 'set_health', 'set_experience',
}
JAVA_NAMES = {
    'ClientboundLoginPacket': 'login',
    'ClientboundRespawnPacket': 'respawn',
    'ClientboundPlayerPositionPacket': 'player_position',
    'ClientboundSetChunkCacheCenterPacket': 'set_chunk_cache_center',
    'ClientboundChunkBatchStartPacket': 'chunk_batch_start',
    'ClientboundChunkBatchFinishedPacket': 'chunk_batch_finished',
    'ClientboundLevelChunkWithLightPacket': 'level_chunk_with_light',
    'ClientboundAddEntityPacket': 'add_entity',
    'ClientboundSetHealthPacket': 'set_health',
    'ClientboundSetExperiencePacket': 'set_experience',
}
CASES = (
    ('near-ack-still-existing', 10, False, False, False),
    ('far-ack-still-existing', 56, False, False, False),
    ('near-hold-still-existing', 10, True, False, False),
    ('far-hold-still-existing', 56, True, False, False),
    ('near-ack-move-existing', 10, False, True, False),
    ('far-hold-move-existing', 56, True, True, False),
    ('near-ack-still-summoned', 10, False, False, True),
    ('far-hold-still-summoned', 56, True, False, True),
)
CONTROLS = (
    ('cold-join-existing', 10, False, False, False),
    ('rejoin-existing', 10, False, False, False),
    ('portal-dimension-existing', 10, False, False, False),
    ('cold-join-20', 10, False, False, False),
    ('rejoin-20', 10, False, False, False),
    ('far-ack-late-move-existing', 56, False, True, False),
    ('second-player-existing', 10, False, False, False),
    ('frozen-join-existing', 10, False, False, False),
    ('two-level-player-existing', 10, False, False, False),
)


# Run this control separately: the dedicated console's command phase is independent of the
# send-chunks step. The sending matrix uses a player entering a Nether portal instead.
CONSOLE_TRANSFER = ('dimension-change-existing', 10, False, False, False)

# The accepted movement pairs between Java ticks. Sunrise currently pairs
# that viewer in the next level pass. Pin each observed signature separately until
# the tracker change lands, so even removing the known lag requires updating this test.
KNOWN_TRACKING_TICKS = {
    'near-ack-still-existing': (1, 1, 2),
    'near-hold-still-existing': (1, 1, 2),
    'near-ack-move-existing': (1, 1, 2),
    'cold-join-existing': (1, 1, 2),
    'rejoin-existing': (1, 1, 2),
    'cold-join-20': (1, 1, 2),
    'rejoin-20': (1, 1, 2),
    'second-player-existing': (1, 1, 2),
    'two-level-player-existing': (1, 1, 2),
    'portal-dimension-existing': (0, 0, 1),
    'far-ack-late-move-existing': (2, 2, 3),
}
PLAYER_BEFORE_BATCH = ('set_health', 'set_experience')


def summon(server, x, dimension=None):
    prefix = f'execute in {dimension} run ' if dimension else ''
    height = 180 if dimension else chunks.FLOOR_Y
    server.console(f'{prefix}summon minecraft:pig {x}.5 {height} 8.5 '
                   f'{{UUID:[I;{MOB_NBT_UUID}],NoAI:1b,NoGravity:1b,Invulnerable:1b,PersistenceRequired:1b}}')
    server.wait_for(r'Summoned new Pig', timeout=30)


def make_template(work, java):
    world = chunks.generate(work, java)
    server = chunks.Server(java, world.parent, 'template')
    try:
        server.wait_for(r'Done \(')
        server.console(f'setworldspawn 8 {chunks.FLOOR_Y} 8')
        server.wait_for(r'Set the world spawn point', timeout=30)
    finally:
        server.stop()
    return world


def make_cold_template(work, world, java):
    path = work / 'cold-template'
    chunks.write_dir(path, chunks.free_port(), world)
    server = chunks.Server(java, path, 'cold-template')
    try:
        server.wait_for(r'Done \(')
        summon(server, 10)
        server.console('forceload remove all')
        server.wait_for(r'Unmarked all force loaded chunks', timeout=20)
        server.console('forceload query')
        server.wait_for(r'No force loaded chunks', timeout=20)
        server.console('save-all flush')
        server.wait_for(r'Saved the game', timeout=60)
    finally:
        server.stop()
    return path / 'world'


def wire_packets(path):
    data = path.read_bytes()
    cursor = 0
    events = []
    while cursor + 12 <= len(data):
        ms, packet_id, length = struct.unpack_from('<IiI', data, cursor)
        end = cursor + 12 + length
        if end > len(data):
            break
        body = data[cursor + 12:end]
        cursor = end
        name = chunks.CLIENTBOUND[packet_id]
        if name not in PACKETS:
            continue
        detail = None
        if name == 'level_chunk_with_light':
            detail = list(struct.unpack_from('>ii', body))
        elif name == 'add_entity':
            _, offset = chunks.varint(body, 0)
            detail = str(uuid.UUID(bytes=body[offset:offset + 16]))
        events.append((ms, name, detail))
    return events


def sunrise_ticks(path, wire, ordinal):
    trace = capture_compare.load_directory(path)[(PLAYER, ordinal)]
    named = [(row.tick, chunks.CLIENTBOUND[row.packet_id]) for row in trace.packets]
    trace = [(tick, name) for tick, name in named if name in PACKETS]
    if [name for _, name in trace[:len(wire)]] != [name for _, name, _ in wire]:
        raise AssertionError('server capture and client capture diverged before EOF')
    return [(tick, name, detail) for (tick, name), (_, _, detail) in zip(trace, wire)]


def vanilla_ticks(lines, wire):
    sent, received = [], []
    for line in lines:
        if 'JOIN_TRACE ' not in line:
            continue
        _, game_time, direction, name, *detail = line.split('JOIN_TRACE ', 1)[1].split()
        if direction == 'in':
            received.append((int(game_time), name))
            continue
        packet = JAVA_NAMES[name]
        payload = None
        if packet == 'level_chunk_with_light':
            payload = [int(coordinate) for coordinate in detail[0].split(',')]
        elif packet == 'add_entity':
            payload = detail[0]
        sent.append((int(game_time), packet, payload))
    # Each buffered packet in the client capture must agree with Java's send sequence.
    if [event[1:] for event in sent[:len(wire)]] != [event[1:] for event in wire]:
        raise AssertionError('Java recorder and client capture diverged before EOF')
    return sent[:len(wire)], received


def stop_bot(client):
    if client is None or client.poll() is not None:
        return
    try:
        client.stdin.write('stop\n')
        client.stdin.flush()
        client.wait(timeout=25)
    except subprocess.TimeoutExpired:
        client.kill()
        client.wait()


def run_case(work, world, bot, command, side, case):
    name, x, held, moves, late = case
    path = work / side / name
    port = chunks.free_port()
    chunks.write_dir(path, port, world)
    hold = path / 'hold-acks'
    if held:
        hold.touch()
    wire_path = path / 'client.bin'
    capture_path = path / 'server-capture'
    env = lab.game_env()
    if side == 'sunrise':
        env['SUNRISE_PACKET_CAPTURE'] = str(capture_path)
    server = chunks.Server(command, path, name, env=env)
    rejoin = name.startswith('rejoin-')
    cold = name.startswith('cold-')
    portal = name.startswith('portal-')
    dimension = 'minecraft:the_nether' if portal or name.startswith('dimension-') else None
    controlled_hold = held and x >= 48
    controlled_summon = late and not held
    two_levels = name.startswith('two-level-')
    frozen = name.startswith('frozen-')
    ordinal = 2 if rejoin else 1
    java_start = 0
    client = companion = None
    try:
        server.wait_for(r'Done \(')
        if not name.endswith('-20'):
            server.console('tick rate 5')
            server.wait_for(r'tick rate to 5', timeout=20)
        if dimension or two_levels:
            server.console('execute in minecraft:the_nether run forceload add -48 -48 63 63')
            server.wait_for(r'Marked .* chunks in minecraft:the_nether', timeout=60)
        if portal:
            server.console('fill 7 -61 6 7 -57 10 minecraft:obsidian')
            server.console('fill 7 -60 7 7 -58 9 minecraft:nether_portal[axis=z]')
            server.console('execute in minecraft:the_nether run fill 0 180 0 3 184 0 minecraft:obsidian')
            server.console('execute in minecraft:the_nether run fill 1 181 0 2 183 0 minecraft:nether_portal[axis=x]')
        if not late and not cold:
            summon(server, x, dimension)
        if frozen or controlled_hold or controlled_summon:
            server.console('tick freeze')
            server.console('tick query')
            server.wait_for(r'The game is frozen', timeout=20)
        client_args = [
            str(bot), '--server', f'127.0.0.1:{port}', '--bots', '1', '--ack-mode', '64',
            '--behaviour', 'explore' if portal else 'walk' if moves else 'stand', '--height', '0', '--ground',
            '--view-distance', str(chunks.VIEW), '--name', PLAYER[:-1], '--controlled',
            '--capture', str(wire_path), '--hold-acks', str(hold),
        ]
        if portal:
            # This seed sends the first exploration step west from the spawn into the frame.
            client_args += ['--seed', '1', '--explore-distance', '1.1']
        if two_levels or name.startswith('second-player-'):
            other_args = client_args.copy()
            other_args[other_args.index('--name') + 1] = 'Other'
            other_args[other_args.index('--capture') + 1] = str(path / 'companion.bin')
            with (path / 'companion.log').open('w') as output:
                companion = subprocess.Popen(other_args, stdin=subprocess.PIPE, stdout=output,
                                             stderr=subprocess.STDOUT, text=True)
            server.wait_for(r'Other0 joined the game', timeout=60)
            chunks.wait_until(path / 'companion.bin', companion, lambda packets: any(p[0] == 'batch' for p in packets),
                              'companion first batch')
            if two_levels:
                server.console('execute in minecraft:the_nether run tp Other0 8.5 180 8.5')
                server.wait_for(r'Teleported Other0', timeout=60)
        if rejoin:
            first_args = client_args.copy()
            first_args[first_args.index('--capture') + 1] = str(path / 'first-client.bin')
            with (path / 'first-client.log').open('w') as output:
                client = subprocess.Popen(first_args, stdin=subprocess.PIPE, stdout=output,
                                          stderr=subprocess.STDOUT, text=True)
            server.wait_for(rf'{PLAYER} joined the game', timeout=60)
            chunks.wait_until(path / 'first-client.bin', client, lambda packets: any(p[0] == 'batch' for p in packets),
                              'first login batch')
            stop_bot(client)
            server.wait_for(rf'{PLAYER} left the game', timeout=20)
            # Keep the server alive across both sessions. Anchor to the second play login.
            java_start = len(server.lines)
        with (path / 'client.log').open('w') as output:
            client = subprocess.Popen(client_args, stdin=subprocess.PIPE, stdout=output,
                                      stderr=subprocess.STDOUT, text=True)
        server.wait_for(rf'{PLAYER} joined the game', timeout=60, after=java_start)
        if portal:
            chunks.wait_until(wire_path, client, lambda packets: ('chunk', (0, 0)) in packets,
                              'overworld spawn chunk before entering the portal')
            client.stdin.write('run 1\n')
            client.stdin.flush()
            chunks.wait_until(
                wire_path, client,
                lambda _: wire_path.exists() and any(kind == 'respawn' for _, kind, _ in wire_packets(wire_path)),
                'portal dimension transfer', limit=120.0,
            )
        elif dimension:
            chunks.wait_until(wire_path, client, lambda packets: any(p[0] == 'batch' for p in packets),
                              'overworld batch before crossing')
            server.console(f'execute in {dimension} run tp {PLAYER} 8.5 180 8.5')
            server.wait_for(rf'Teleported {PLAYER}', timeout=60)
        if controlled_summon:
            chunks.wait_until(wire_path, client, lambda packets: ('chunk', (x // 16, 0)) in packets,
                              'target chunk before summoning')
        if late:
            summon(server, x)
        if moves or held:
            chunks.wait_until(wire_path, client, lambda packets: any(name == 'batch' for name, _ in packets),
                              'first finished batch')
        if name.startswith('far-ack-late-'):
            target = (x // 16, 0)
            chunks.wait_until(wire_path, client, lambda packets: ('chunk', target) in packets,
                              'target chunk before movement')
        if moves:
            client.stdin.write('run 3\n')
            client.stdin.flush()
        if controlled_hold:
            # The clock is frozen until the observed first batch and movement.
            # Advance exactly one game tick before a directed packet wakes the bot.
            server.console('tick step 1')
            server.wait_for(r'Stepping 1 tick', timeout=20)
            server.console('say held-release-fence')
            server.wait_for(r'held-release-fence', timeout=20)
            time.sleep(1.0)
            hold.unlink()
            server.console(f'tell {PLAYER} release')
        elif held:
            time.sleep(1.2)
            hold.unlink()
        time.sleep(4.8)
    finally:
        try:
            stop_bot(client)
            stop_bot(companion)
        finally:
            server.stop()
    samples = [json.loads(line) for line in (path / 'client.log').read_text().splitlines()
               if line.startswith('{')]
    move_count = max((sample.get('moves', 0) for sample in samples), default=0)
    if bool(move_count) != (moves or portal):
        raise AssertionError(f'{name}: bot sent {move_count} move packets (movement requested: {moves})')
    wire = wire_packets(wire_path)
    if not wire or wire[0][1] != 'login':
        raise AssertionError(f'{name}: no play login in client recording')
    if side == 'java':
        sent, received = vanilla_ticks(server.lines[java_start:], wire)
    else:
        sent, received = sunrise_ticks(capture_path, wire, ordinal), []
    if dimension:
        respawn = next(index for index, (_, packet, _) in enumerate(sent) if packet == 'respawn')
        sent = sent[respawn:]
    origin = sent[0][0]
    target = [x // 16, 0]
    rows = [(tick - origin, kind, value) for tick, kind, value in sent if
            (kind != 'level_chunk_with_light' or value == target) and
            (kind != 'add_entity' or value == str(MOB_UUID))]
    # Without the column both sides' timings are empty and would compare equal.
    if not any(kind == 'level_chunk_with_light' for _, kind, _ in rows):
        raise AssertionError(f'{name}: {side} sent no level_chunk_with_light for chunk {target} after {sent[0][1]}')
    result = {'packets': rows, 'bot_moves': move_count,
              'java_inputs': [(tick - origin, kind) for tick, kind in received]}
    (path / 'ticks.json').write_text(json.dumps(result, indent=2) + '\n')
    print(side, name, json.dumps(result), flush=True)
    first_batch = next(index for index, (_, kind, _) in enumerate(rows) if kind == 'chunk_batch_start')
    first_player_packets = tuple(
        kind for _, kind, _ in rows[:first_batch] if kind in ('set_health', 'set_experience')
    )
    timing = tuple((tick, kind) for tick, kind, _ in rows if kind in ('level_chunk_with_light', 'add_entity'))
    return timing, first_player_packets


def build_agent(work, dependencies):
    classes = work / 'agent-classes'
    classes.mkdir(exist_ok=True)
    subprocess.run(['javac', '-proc:none', '-cp', dependencies, '-d', str(classes), str(AGENT_SOURCE)], check=True)
    jar = work / 'join-trace-agent.jar'
    with zipfile.ZipFile(jar, 'w') as archive:
        archive.writestr('META-INF/MANIFEST.MF', 'Premain-Class: dev.sunriselab.parity.JoinTraceAgent\n')
        for path in classes.rglob('*.class'):
            archive.write(path, path.relative_to(classes))
    return jar


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--case', choices=[case[0] for case in (*CASES, *CONTROLS, CONSOLE_TRANSFER)])
    parser.add_argument('--controls', action='store_true')
    parser.add_argument('--matrix', action='store_true')
    parser.add_argument('--sunrise-bin', type=Path)
    parser.add_argument('--template', type=Path)
    parser.add_argument('--side', choices=('java', 'sunrise', 'both'), default='both')
    parser.add_argument('--run', type=Path, default=lab.LOCAL / NAME)
    parser.add_argument('--agent', type=Path)
    parser.add_argument('--skip-build', action='store_true', help='use existing instrumented binaries')
    args = parser.parse_args()
    work = args.run.resolve()
    work.mkdir(parents=True, exist_ok=True)
    (work / 'java').mkdir(exist_ok=True)
    (work / 'sunrise').mkdir(exist_ok=True)
    _, jars, libraries = base.verify_artifacts()
    dependencies = os.pathsep.join(map(str, [jars['server'], *libraries]))
    java = ['java', '-Xmx2g', '-Duser.timezone=UTC', '-cp', dependencies, 'net.minecraft.server.Main', 'nogui']
    agent = args.agent or build_agent(work, dependencies)
    traced_java = [java[0], f'-javaagent:{agent}', *java[1:]]
    if not args.skip_build:
        subprocess.run(
            ['cargo', 'build', '--locked', '--profile', 'fast', '-p', 'sunrise-game',
             '--bin', 'sunrise-client', '-p', 'sunrise-bots', '--bin', 'sunrise-bots',
             *lab.VANILLA_GAME, '--features', 'net-trace'],
            env=parity.run_environment(), check=True,
        )
    fast = parity.TARGET / 'fast'
    sunrise = [args.sunrise_bin or fast / 'sunrise-client', '--resources', lab.RESOURCES, '--dedicated', '--nogui']
    world = args.template or work / 'generate' / 'world'
    if not world.is_dir():
        world = make_template(work, java)
    cases = (*CASES, *CONTROLS) if args.matrix else CONTROLS if args.controls else CASES[:1]
    if args.case:
        cases = [case for case in (*CASES, *CONTROLS, CONSOLE_TRANSFER) if case[0] == args.case]
    cold_world = work / 'cold-template' / 'world'
    if any(case[0].startswith('cold-') for case in cases) and not cold_world.is_dir():
        cold_world = make_cold_template(work, world, java)
    commands = [('java', traced_java), ('sunrise', sunrise)]
    results = {}
    for side, command in commands:
        if args.side in (side, 'both'):
            for case in cases:
                name = case[0]
                fixture = cold_world if name.startswith('cold-') else world
                results[side, name] = run_case(work, fixture, fast / 'sunrise-bots', command, side, case)
    if args.side != 'both':
        return 0
    differences = known = 0
    for name, *_ in cases:
        expected = results['java', name]
        actual = results['sunrise', name]
        if name in KNOWN_TRACKING_TICKS:
            chunk, java_pig, sunrise_pig = KNOWN_TRACKING_TICKS[name]
            target_chunk = (chunk, 'level_chunk_with_light')
            expected_java = ((target_chunk, (java_pig, 'add_entity')), PLAYER_BEFORE_BATCH)
            expected_sunrise = ((target_chunk, (sunrise_pig, 'add_entity')), PLAYER_BEFORE_BATCH)
            if expected == expected_java and actual == expected_sunrise:
                known += 1
                print(f'KNOWN {name}: movement pairs at Java tick {java_pig}, Sunrise tick {sunrise_pig}')
                continue
        elif actual == expected:
            continue
        differences += 1
        print(f'DIFFERS {name}: Java {expected}, Sunrise {actual}')
    print(f'{len(cases) - known - differences} matched, {known} known differences, {differences} unexpected')
    return int(differences != 0)


if __name__ == '__main__':
    raise SystemExit(main())
