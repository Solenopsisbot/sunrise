#!/usr/bin/env python3
"""A mob and prey that can't be hurt: `Invulnerable` from the start, and set while the hunt is on.

Each pair stands in a glass corridor. The mob's target is read, and whether the protected prey lost health.
Where a mob walks and when it strikes come from the level's random, so neither is compared.
"""
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import test_command_exec_parity as driver  # noqa: E402

# A brain's own hunt, a frog's tongue, target goals and a golem's.
PAIRS = [("breeze", "iron_golem", 6), ("axolotl", "cod", 1), ("zoglin", "pig", 2), ("ocelot", "chicken", 2),
         ("zombie", "villager", 2), ("fox", "chicken", 1), ("wolf", "skeleton", 1),
         ("iron_golem", "zombie", 1), ("vindicator", "villager", 1), ("frog", "slime", 1)]
STRONG = 'attributes:[{id:"minecraft:max_health",base:1024}],Health:1024f'
PREY = "@e[tag=prey,limit=1]"


def run(label, *lines):
    return [{"op": "cmd", "cmd": "/" + line, "label": label} for line in lines]


# A command block, so that the number of drops left behind is not compared.
CLEAR = 'setblock 0 198 5 command_block{auto:1b,Command:"kill @e[type=!player]"}'
TARGET = "execute as @e[tag=hunter] on target if entity @s[tag=prey]"


def looks(label, waits):
    out = []
    for wait in waits:
        out += [{"op": "tick", "n": wait}] + run(f"{label} +{wait}", TARGET)
    return out


def unhurt(label):
    return run(label, f"data get entity {PREY} Health")


def groups():
    out = [("start", run(
        "start", "forceload add 0 0", "gamerule spawn_mobs false", "gamerule mob_griefing false",
        "difficulty normal", "time set midnight",
        "fill -1 199 0 9 204 4 air", "gamemode spectator @s", "tp @s 40 230 40")
        + [{"op": "wait_chunks", "chunks": [[0, 0]]}, {"op": "settle"}])]
    number = 0
    for hunter, prey, times in PAIRS:
        for time in range(times):
            for when in ("never hunted", "while hunted"):
                number += 1
                label = f"{hunter} {prey} {time} {when}"
                flag = ",Invulnerable:1b" if when == "never hunted" else ""
                inside = "water" if hunter == "axolotl" else "air"
                ops = run(label, CLEAR) + [{"op": "tick", "n": 3}]
                ops += run(label, "setblock 0 198 5 air", "fill -1 199 0 9 203 2 glass", f"fill 0 200 1 8 202 1 {inside}")
                ops += [{"op": "sync_randoms", "uniquifier": 5211 + 7919 * number, "entity_id": 5211000 + 1000 * number, "level_seed": 5211 + number}]
                ops += run(
                    label, "summon %s 1.5 200 1.5 {Tags:[hunter],PersistenceRequired:1b,%s}" % (hunter, STRONG),
                    "summon %s 5.5 200 1.5 {Tags:[prey],NoAI:1b,PersistenceRequired:1b,%s%s}" % (prey, STRONG, flag))
                if flag:
                    ops += looks(label, (100, 200, 300)) + unhurt(label)
                else:
                    ops += looks(label, (100,)) + run(label, "data merge entity %s {Invulnerable:1b,Health:1024f}" % PREY)
                    ops += run(label, TARGET) + looks(label, (1,) * 10 + (20, 60)) + unhurt(label)
                    ops += run(label, "data merge entity %s {Invulnerable:0b}" % PREY) + looks(label, (80,))
                out.append((label, ops))
    return out


def anger():
    """How long the golem stays angry. The end time counts from each server's own clock, so only what is left is compared."""
    end = run("clock", "execute store result score end t run data get entity @e[tag=hunter,limit=1] anger_end_time",
              "execute store result score now t run time query gametime")
    return [dict(op, record=False, trace=True) for op in end] + run(
        "anger", "execute if score end t matches 0.. run scoreboard players operation end t -= now t")


def pushed():
    """A golem without AI in the same place as a zombie: only the push names a target. Its anger starts over
    each tick it has one, from its own random, so the end time tells whether both golems drew the same."""
    out = [("objective", run("objective", "scoreboard objectives add t dummy"))]
    for time in range(4):
        for flag in ("", ",Invulnerable:1b"):
            label = f"pushed golem {time}{flag}"
            ops = run(label, CLEAR) + [{"op": "tick", "n": 3}]
            ops += run(label, "setblock 0 198 5 air", "fill -1 199 0 9 203 2 glass", "fill 0 200 1 8 202 1 air")
            number = 900 + 10 * time + len(flag)
            ops += [{"op": "sync_randoms", "uniquifier": 5211 + 7919 * number, "entity_id": 5211000 + 1000 * number, "level_seed": 5211 + number}]
            for tag, mob, more in (("hunter", "iron_golem", ""), ("prey", "zombie", flag)):
                ops += run(label, "summon %s 4.5 200 1.5 {Tags:[%s],NoAI:1b,PersistenceRequired:1b,%s%s}" % (mob, tag, STRONG, more))
            for wait in (40, 40, 80):
                ops += [{"op": "tick", "n": wait}] + run(f"{label} +{wait}", TARGET) + anger()
            for now in ("1b", "0b"):
                ops += run(label, "data merge entity %s {Invulnerable:%s,Health:1024f}" % (PREY, now))
                for wait in (1, 5, 80):
                    ops += [{"op": "tick", "n": wait}] + run(f"{label} {now} +{wait}", TARGET) + anger()
            out.append((label, ops))
    return out


if __name__ == "__main__":
    driver.corpus_module.groups = lambda: groups() + pushed()
    raise SystemExit(driver.main())
