#!/usr/bin/env python3
"""The item a broken boat drops, with and without the boat's custom name.

Every boat type is broken by /damage: named, not named, named with styled text, renamed by
/data merge, with `entity_drops` off, killed instead of broken, and with things in the chest.
"""
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import test_command_exec_parity as driver  # noqa: E402

WOODS = ("oak", "spruce", "birch", "jungle", "acacia", "cherry", "dark_oak", "pale_oak", "mangrove", "poplar")
BOATS = [f"{wood}_{kind}" for wood in WOODS for kind in ("boat", "chest_boat")]
BOATS += ["bamboo_raft", "bamboo_chest_raft"]
NAMES = {
    "plain": "",
    "named": 'CustomName:"Ferry"',
    "shown": 'CustomName:"Ferry",CustomNameVisible:1b',
    "styled": 'CustomName:{text:"Fer",color:"red",italic:false,extra:[{text:"ry",bold:true}]}',
    "translated": 'CustomName:{translate:"block.minecraft.stone"}',
    "with numbers": 'CustomName:{translate:"%s %s %s",with:[5b,7L,1.5d]}',
    "empty": 'CustomName:""',
}
AT = "0.5 201 0.5"
NEAR = "x=0.5,y=201,z=0.5,distance=..4"


def run(*lines):
    return [{"op": "cmd", "cmd": "/" + line, "label": line} for line in lines]


def untold(*lines):
    """Commands whose own words, with the boat's name in them, aren't compared."""
    return ("gamerule send_command_feedback false", *lines, "gamerule send_command_feedback true")


def scene(boat, data, breaks, before=()):
    """Break one boat and read what lies there."""
    broken = ["summon %s %s {NoGravity:1b%s}" % (boat, AT, "," + data if data else ""), *before, breaks % boat]
    return run(
        f"kill @e[type=!player,{NEAR}]",
        *(untold(*broken) if data == NAMES["with numbers"] else broken),
        f"execute if entity @e[type={boat},{NEAR}]",
        f"execute if entity @e[type=item,{NEAR}]",
        f'data get entity @e[type=item,{NEAR},nbt={{Item:{{id:"minecraft:{boat}"}}}},limit=1] Item',
        'execute if entity @e[type=item,%s,nbt={Item:{id:"minecraft:diamond"}}]' % NEAR)


def groups():
    hit = f"damage @e[type=%s,{NEAR},limit=1] 10 generic"
    start = run("gamerule spawn_mobs false", "forceload add 0 0", "fill -2 200 -2 2 200 2 stone")
    out = [("setup", start + [{"op": "wait_chunks", "chunks": [[0, 0]]}, {"op": "settle"}])]
    for boat in BOATS:
        for label, data in NAMES.items():
            out.append((f"{boat} {label}", scene(boat, data, hit)))
    for boat in ("oak_boat", "oak_chest_boat"):
        named = NAMES["named"]
        one = f"@e[type={boat},{NEAR},limit=1]"
        out.append((f"{boat} renamed", scene(
            boat, named, hit, [f'data merge entity {one} {{CustomName:"Raft"}}'])))
        out.append((f"{boat} name removed", scene(
            boat, named, hit, [f"data remove entity {one} CustomName"])))
        out.append((f"{boat} killed", scene(boat, named, f"kill @e[type=%s,{NEAR}]")))
        out.append((f"{boat} hurt only", scene(
            boat, named, f"damage @e[type=%s,{NEAR},limit=1] 1 generic")))
        out.append((f"{boat} no drops", scene(
            boat, named, hit, ["gamerule entity_drops false"])
            + run("gamerule entity_drops true")))
    far = "x=320.5,y=201,z=320.5,distance=..4"
    out.append(("unloaded and loaded again", run(
        "forceload add 320 320", "setblock 320 200 320 stone") + [
            {"op": "wait_chunks", "chunks": [[20, 20]]}, {"op": "settle"}] + run(
        *untold("summon oak_boat 320.5 201 320.5 {NoGravity:1b,%s}" % NAMES["with numbers"]),
        "forceload remove 320 320") + [{"op": "tick", "n": 100}, {"op": "settle"}] + run(
        f"execute if entity @e[type=oak_boat,{far}]",
        "forceload add 320 320") + [
            {"op": "wait_chunks", "chunks": [[20, 20]]}, {"op": "tick", "n": 20}, {"op": "settle"}] + run(
        *untold(f"damage @e[type=oak_boat,{far},limit=1] 10 generic"),
        f"data get entity @e[type=item,{far},limit=1] Item", "forceload remove 320 320")))
    out.append(("chest boat with things", scene(
        "oak_chest_boat", NAMES["named"] + ',Items:[{Slot:0b,id:"minecraft:diamond",count:3}]',
        hit)))
    return out


if __name__ == "__main__":
    driver.corpus_module.groups = groups
    raise SystemExit(driver.main())
