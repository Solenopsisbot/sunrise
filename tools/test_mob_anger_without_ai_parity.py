#!/usr/bin/env python3
"""The anger of the six neutral mobs, with and without AI.

Each hunter is summoned angry at prey that stands next to it. While it has a target, a wolf, a golem, a polar bear and an
enderman start their anger over each tick, from their own random, AI or not; a bee and a zombified piglin only with AI.
The end time tells whether both games drew the same.
"""
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import test_command_exec_parity as driver  # noqa: E402

HUNTERS = ("wolf", "enderman", "polar_bear", "iron_golem", "bee", "zombified_piglin")
STRONG = 'attributes:[{id:"minecraft:max_health",base:1024}],Health:1024f,PersistenceRequired:1b'
PREY = "@e[tag=prey,limit=1]"
UUID = "[I;1,2,3,4]"
TARGET = "execute as @e[tag=hunter] on target if entity @s[tag=prey]"


def run(label, *lines):
    return [{"op": "cmd", "cmd": "/" + line, "label": label} for line in lines]


def anger(label):
    """What is left of the anger: the end time counts from each server's own clock."""
    who = "".join(c if c.isalnum() else "_" for c in label)
    read = run("clock", f"execute store result score {who} t run data get entity @e[tag=hunter,limit=1] anger_end_time",
               "execute store result score now t run time query gametime")
    return run(label, TARGET) + [dict(op, record=False, trace=True) for op in read] + run(
        label, f"execute if score {who} t matches 2.. run scoreboard players operation {who} t -= now t",
        f"scoreboard players get {who} t", f"data get entity @e[tag=hunter,limit=1] angry_at")


def waits(label, *ticks):
    out = []
    for wait in ticks:
        out += [{"op": "tick", "n": wait}] + anger(f"{label} +{wait}")
    return out


def groups():
    out = [("start", run(
        "start", "forceload add 0 0", "scoreboard objectives add t dummy", "gamerule spawn_mobs false",
        "gamerule mob_griefing false", "difficulty normal", "time set midnight", "fill -1 199 0 9 204 4 air",
        "gamemode spectator @s", "tp @s 40 230 40") + [{"op": "wait_chunks", "chunks": [[0, 0]]}, {"op": "settle"}])]
    number = 0
    for hunter in HUNTERS:
        for no_ai in ("1b", "0b"):
            for time in range(2):
                number += 1
                label = f"{hunter} NoAI:{no_ai} {time}"
                ops = run(label, 'setblock 0 198 5 command_block{auto:1b,Command:"kill @e[type=!player]"}') + [{"op": "tick", "n": 3}]
                ops += run(label, "setblock 0 198 5 air", "fill -1 199 0 9 204 2 glass", "fill 1 200 1 1 203 1 air", "fill 4 200 1 4 203 1 air")
                ops += [{"op": "sync_randoms", "uniquifier": 7211 + 7919 * number, "entity_id": 7211000 + 1000 * number, "level_seed": 7211 + number}]
                ops += run(label, "summon husk 4.5 200 1.5 {UUID:%s,Tags:[prey],NoAI:1b,%s}" % (UUID, STRONG),
                           "summon %s 1.5 200 1.5 {Tags:[hunter],NoAI:%s,anger_end_time:1L,angry_at:%s,%s}" % (hunter, no_ai, UUID, STRONG))
                if time:
                    # Angry for 300 more ticks, by the server's clock.
                    left = run("clock", "execute store result score now t run time query gametime", "scoreboard players add now t 300",
                               "execute store result entity @e[tag=hunter,limit=1] anger_end_time long 1 run scoreboard players get now t")
                    ops += [dict(op, record=False, trace=True) for op in left]
                ops += waits(label, 1, 1, 1, 20)
                # Protected prey is no target, so what is left runs down; then it is one again.
                for now in ("1b", "0b"):
                    ops += run(label, "data merge entity %s {Invulnerable:%s}" % (PREY, now)) + waits(f"{label} safe {now}", 1, 5, 40)
                ops += run(label, "data merge entity @e[tag=hunter,limit=1] {NoAI:%s}" % ("0b" if no_ai == "1b" else "1b"))
                ops += waits(f"{label} turned", 1, 1, 10)
                ops += run(label, f"kill {PREY}") + waits(f"{label} prey dead", 1, 1, 30)
                out.append((label, ops))
    return out


if __name__ == "__main__":
    driver.corpus_module.groups = groups
    raise SystemExit(driver.main())
