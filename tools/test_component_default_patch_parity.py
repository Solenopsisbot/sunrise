#!/usr/bin/env python3
"""A stack keeps no component patch that says what its item already says, as on vanilla.

`PatchedDataComponentMap.fromPatch` and `set` drop a value equal to the item's own component, and the removal of one the
item doesn't have. Two stacks that read the same are then the same stack: they merge, match and save alike.
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

# item, a patch as a command writes it, the same as data writes it
PATCHES = [
    ('ender_pearl', 'max_stack_size=16', '"minecraft:max_stack_size":16'),
    ('ender_pearl', 'max_stack_size=17', '"minecraft:max_stack_size":17'),
    ('stick', '!food', '"!minecraft:food":{}'),
    ('stick', '!max_stack_size', '"!minecraft:max_stack_size":{}'),
    ('stick', 'rarity=common,lore=[],enchantments={}', '"minecraft:rarity":"common","minecraft:lore":[],"minecraft:enchantments":{}'),
    ('apple', 'food={nutrition:4,saturation:2.4f}', '"minecraft:food":{nutrition:4,saturation:2.4f}'),
    ('apple', 'food={nutrition:5,saturation:2.4f},rarity=common', '"minecraft:food":{nutrition:5,saturation:2.4f},"minecraft:rarity":"common"'),
    ('iron_pickaxe', 'damage=0,max_damage=250', '"minecraft:damage":0,"minecraft:max_damage":250'),
    ('iron_pickaxe', 'damage=3,repair_cost=0', '"minecraft:damage":3,"minecraft:repair_cost":0'),
    ('iron_pickaxe', '!damage', '"!minecraft:damage":{}'),
    ('firework_rocket', 'fireworks={flight_duration:1}', '"minecraft:fireworks":{flight_duration:1b}'),
    ('goat_horn', 'instrument="minecraft:ponder_goat_horn"', '"minecraft:instrument":"minecraft:ponder_goat_horn"'),
    ('goat_horn', 'instrument="minecraft:sing_goat_horn"', '"minecraft:instrument":"minecraft:sing_goat_horn"'),
    ('potion', 'potion_contents={}', '"minecraft:potion_contents":{}'),
    ('crossbow', 'charged_projectiles=[]', '"minecraft:charged_projectiles":[]'),
    ('shulker_box', 'container=[]', '"minecraft:container":[]'),
    ('bundle', 'bundle_contents=[]', '"minecraft:bundle_contents":[]'),
    ('filled_map', 'map_decorations={}', '"minecraft:map_decorations":{}'),
    ('white_banner', 'banner_patterns=[]', '"minecraft:banner_patterns":[]'),
    ('elytra', 'glider={},rarity=epic', '"minecraft:glider":{},"minecraft:rarity":"epic"'),
    ('nether_star', 'enchantment_glint_override=true', '"minecraft:enchantment_glint_override":1b'),
    ('stick', 'item_model="minecraft:stick",item_name={translate:"item.minecraft.stick"}', '"minecraft:item_model":"minecraft:stick","minecraft:item_name":{translate:"item.minecraft.stick"}'),
    ('stick', 'custom_data={}', '"minecraft:custom_data":{}'),
    ('stick', 'damage=0', '"minecraft:damage":0'),
]
BOX = '0 200 0'


def program():
    ops = []

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': text, 'label': label})

    def tick(n=1):
        ops.append({'op': 'tick', 'n': n})
    cmd('/gamerule spawn_mobs false', 'no spawns')
    cmd('/gamerule show_advancement_messages false', 'no advancements')
    cmd('/gamerule mob_drops false', 'no drops')
    cmd('/forceload add 0 0', 'loaded')
    tick(40)
    cmd('/setblock 2 200 0 stone', 'floor')
    for item, typed, saved in PATCHES:
        name = f'{item}[{typed}]'
        stack = f'{{id:"minecraft:{item}",count:1,components:{{{saved}}}}}'

        def see(label, where):
            cmd(f'/data get {where}', f'{name}: {label}')
        cmd('/clear @s', f'{name}: clear')
        cmd(f'/setblock {BOX} barrel', f'{name}: box')
        # Beside a plain one: they are the same stack when the patch says nothing.
        cmd(f'/loot insert {BOX} loot {{pools:[{{rolls:1,entries:[{{type:"item",name:"{item}",modifier:{{type:"set_components",components:{{{saved}}}}}}}]}}]}}', f'{name}: loot')
        cmd(f'/loot insert {BOX} loot {{pools:[{{rolls:1,entries:[{{type:"item",name:"{item}"}}]}}]}}', f'{name}: plain loot')
        see('loot beside a plain one', f'block {BOX} Items')
        cmd(f'/item replace block {BOX} container.5 with {item}[{typed}]', f'{name}: replace')
        see('/item replace', f'block {BOX} Items[-1]')
        cmd(f'/item modify block {BOX} container.5 {{type:"set_components",components:{{{saved}}}}}', f'{name}: modify')
        see('/item modify', f'block {BOX} Items[-1]')
        cmd(f'/data merge block {BOX} {{Items:[{stack[:-1]},Slot:7b}}]}}', f'{name}: merge')
        see('/data merge', f'block {BOX} Items')
        cmd(f'/setblock {BOX} air', f'{name}: gone')
        cmd(f'/setblock {BOX} barrel{{Items:[{stack[:-1]},Slot:3b}}]}}', f'{name}: placed')
        see('/setblock', f'block {BOX} Items')
        cmd(f'/setblock {BOX} air', f'{name}: gone again')
        cmd(f'/give @s {item}[{typed}]', f'{name}: give')
        cmd(f'/give @s {item}', f'{name}: give a plain one')
        see('inventory', 'entity @s Inventory')
        cmd(f'/execute if items entity @s container.* {item}[{typed.split(",")[0] if "{" not in typed and "[" not in typed and "!" not in typed else "count=1"}]', f'{name}: matches')
        cmd(f'/item replace entity @s armor.head with {item}[{typed}]', f'{name}: head')
        see('head', 'entity @s equipment')
        cmd('/item replace entity @s armor.head with air', f'{name}: no head')
        for kind, data, path in (('item', f'Item:{stack},NoGravity:1b', 'Item'), ('armor_stand', f'equipment:{{mainhand:{stack}}},NoGravity:1b', 'equipment'),
                                 ('husk', f'equipment:{{mainhand:{stack}}},NoGravity:1b,NoAI:1b', 'equipment'), ('item_display', f'item:{stack}', 'item'),
                                 ('item_frame', f'Item:{stack},Facing:1b,Fixed:1b', 'Item'), ('snowball', f'Item:{stack},NoGravity:1b', 'Item'),
                                 ('chest_minecart', f'Items:[{stack[:-1]},Slot:2b}}],NoGravity:1b', 'Items'), ('eye_of_ender', f'Item:{stack}', 'Item'),
                                 ('villager', f'Inventory:[{stack}],Offers:{{Recipes:[{{buy:{stack},sell:{stack}}}]}},NoAI:1b,NoGravity:1b,VillagerData:{{profession:"farmer",level:1,type:"plains"}}', 'Inventory')):
            cmd(f'/summon {kind} 4.5 200 4.5 {{Tags:["m"],{data}}}', f'{name}: summon {kind}')
            see(kind, f'entity @e[tag=m,limit=1] {path}')
            # A cost only takes values: a removal is no part of it.
            if kind == 'villager' and '!' not in typed:
                see('offer', 'entity @e[tag=m,limit=1] Offers.Recipes[0].buy')
                see('offered', 'entity @e[tag=m,limit=1] Offers.Recipes[0].sell')
            cmd('/kill @e[tag=m]', f'{name}: kill {kind}')
            tick()
            cmd('/kill @e[type=item]', f'{name}: clean {kind}')
        # Inside another stack.
        cmd(f'/setblock {BOX} barrel', f'{name}: outer box')
        cmd(f'/item replace block {BOX} container.0 with shulker_box[container=[{{slot:0,item:{stack}}}]]', f'{name}: in a box')
        see('in a box', f'block {BOX} Items')
        cmd(f'/item replace block {BOX} container.0 with bundle[bundle_contents=[{stack}]]', f'{name}: in a bundle')
        see('in a bundle', f'block {BOX} Items')
        cmd(f'/setblock {BOX} air', f'{name}: outer gone')
    # Loot joins a stack that was there, whichever of the two has the patch.
    for held, more in (('ender_pearl[max_stack_size=16]', ''), ('ender_pearl', ',modifier:{type:"set_components",components:{max_stack_size:16}}'),
                       ('ender_pearl[max_stack_size=17]', ''), ('iron_pickaxe[damage=0]', '')):
        name = f'{held} joined{" by a patched one" if more else ""}'
        cmd(f'/setblock {BOX} barrel', f'{name}: box')
        cmd(f'/item replace block {BOX} container.0 with {held} {1 if "axe" in held else 3}', f'{name}: held')
        cmd(f'/loot insert {BOX} loot {{pools:[{{rolls:1,entries:[{{type:"item",name:"{held.split("[")[0]}"{more}}}]}}]}}', f'{name}: loot')
        cmd(f'/data get block {BOX} Items', f'{name}: read')
        cmd(f'/setblock {BOX} air', f'{name}: gone')
    # Two worn tools make an unpatched one.
    for a, b in ((100, 100), (240, 240), (0, 5)):
        cmd('/setblock 2 201 0 crafter[orientation=up_north]{Items:[{Slot:0b,id:"iron_pickaxe",count:1,components:{damage:%d}},{Slot:1b,id:"iron_pickaxe",count:1,components:{damage:%d}}]}' % (a, b), f'crafter {a} {b}')
        cmd('/setblock 2 201 1 redstone_block', f'crafter {a} {b}: power')
        tick(8)
        cmd('/data get entity @e[type=item,limit=1] Item', f'crafter {a} {b}: made')
        cmd('/setblock 2 201 1 air', f'crafter {a} {b}: off')
        cmd('/setblock 2 201 0 air', f'crafter {a} {b}: gone')
        cmd('/kill @e[type=item]', f'crafter {a} {b}: clean')
        tick(2)
    return ops


PEARL = '{id:"minecraft:ender_pearl",count:2,components:{"minecraft:max_stack_size":16}}'
PLAIN = '{id:"minecraft:ender_pearl",count:2}'


def taken_out():
    """A stack that comes out of another is a new one: it joins a plain one."""
    ops, seq = [], [0]

    def cmd(text, label):
        ops.append({'op': 'cmd', 'cmd': text, 'label': label})

    def tick(n=1):
        ops.append({'op': 'tick', 'n': n})

    def click(slot, button=0):
        ops.append({'op': 'craft_menu_click', 'slot': slot, 'button': button, 'input': 0})

    def use(pos):
        seq[0] += 1
        ops.append({'op': 'use_block', 'pos': pos, 'face': 1, 'sequence': seq[0]})

    def use_item():
        seq[0] += 1
        ops.append({'op': 'use_item', 'sequence': seq[0], 'yaw': 0.0, 'pitch': 90.0})

    def inventory(label):
        cmd('/data get entity @s Inventory', label)

    def give(slot, stack, label):
        cmd(f'/item replace entity @s hotbar.{slot} with {stack}', label)

    def joins(at, label):
        cmd(f'/loot insert {at} loot {{pools:[{{rolls:1,entries:[{{type:"item",name:"ender_pearl"}}]}}]}}', f'{label}: a plain one')
        cmd(f'/data get block {at} Items', f'{label}: joined')
    cmd('/gamerule spawn_mobs false', 'no spawns')
    cmd('/gamerule show_advancement_messages false', 'no advancements')
    cmd('/forceload add 0 0', 'loaded')
    ops.append({'op': 'wait_chunks', 'chunks': [[0, 0], [-1, 0], [0, -1], [-1, -1]]})
    tick(40)
    cmd('/fill -4 199 -4 6 199 6 stone', 'floor')
    cmd('/tp @s 0.5 200 0.5 0 90', 'here')
    cmd('/gamemode survival', 'survival')
    tick(40)
    # The table's slots: 10-36 the inventory, 37-45 the hotbar.
    for name, inside in (('patched', PEARL), ('plain and patched', f'{PLAIN},{PEARL}'), ('patched and plain', f'{PEARL},{PLAIN}')):
        for other in ('ender_pearl', 'ender_pearl[max_stack_size=16]', 'ender_pearl[max_stack_size=17]', 'stick'):
            label = f'{name} beside {other}'
            cmd('/setblock 1 200 1 crafting_table', label)
            tick(2)
            use([1, 200, 1])
            for put_in in (False, True):
                cmd('/clear @s', label)
                give(0, f'bundle[bundle_contents=[{inside}]]', label)
                give(1, f'{other} 3', label)
                if put_in:
                    click(38)
                    click(37)
                    inventory(f'{label}: put in')
                for n in range(3):
                    click(37, 1)
                    click(39 if put_in else 38)
                    inventory(f'{label}: {"back " if put_in else ""}out {n + 1}')
                    click(40)
            ops.append({'op': 'craft_menu_close'})
            tick()
            cmd('/setblock 1 200 1 air', label)
    # What a burnt one held lies beside a plain one.
    for held in (f'bundle[bundle_contents=[{PEARL}]]', f'shulker_box[container=[{{slot:0,item:{PEARL}}}]]'):
        label = held.split('[')[0] + ' burnt'
        cmd('/clear @s', label)
        cmd('/setblock 5 200 5 barrel', label)
        cmd(f'/item replace block 5 200 5 container.0 with {held}', label)
        cmd('/summon item 3.5 200 3.5 {PickupDelay:32767s,Tags:["b"],Item:{id:"stick",count:1}}', label)
        cmd('/item replace entity @e[tag=b,limit=1] contents from block 5 200 5 container.0', label)
        cmd('/damage @e[tag=b,limit=1] 20 minecraft:lava', label)
        cmd('/kill @e[tag=b]', label)
        cmd('/data get entity @e[type=item,limit=1] Item', f'{label}: spilt')
        cmd('/tp @e[type=item] 3.5 200 3.5', label)
        cmd('/execute as @e[type=item] run data merge entity @s {Motion:[0d,0d,0d],PickupDelay:32767s}', label)
        cmd(f'/summon item 3.5 200 3.5 {{PickupDelay:32767s,Item:{PLAIN}}}', label)
        tick(45)
        cmd('/execute if entity @e[type=item]', f'{label}: how many')
        cmd('/data get entity @e[type=item,limit=1] Item', f'{label}: joined')
        cmd('/kill @e[type=item]', label)
        cmd('/setblock 5 200 5 air', label)
    # A box placed by hand, then emptied by a hopper.
    cmd('/clear @s', 'box')
    cmd('/gamemode creative', 'box')
    give(0, f'shulker_box[container=[{{slot:0,item:{PEARL}}}]]', 'box')
    use([2, 199, 2])
    joins('2 200 2', 'box placed')
    cmd('/setblock 2 198 2 barrel{Items:[{Slot:0b,id:"ender_pearl",count:1}]}', 'box')
    cmd('/setblock 2 199 2 hopper[facing=down]', 'box')
    tick(40)
    cmd('/data get block 2 198 2 Items', 'box: emptied by a hopper')
    cmd('/setblock 2 200 2 air', 'box: gone')
    cmd('/setblock 2 199 2 stone', 'box: floor')
    cmd('/gamemode survival', 'box: survival')
    # A modifier changes the stacks inside.
    for item, component, value in (('bundle', 'bundle_contents', f'[{PEARL}]'), ('shulker_box', 'container', f'[{{slot:0,item:{PEARL}}}]'),
                                   ('crossbow', 'charged_projectiles', '[{id:"minecraft:arrow",count:1,components:{"minecraft:max_stack_size":64}}]')):
        cmd('/clear @s', item)
        give(0, f'{item}[{component}={value}]', item)
        for modifier in ('{type:"set_count",count:1,add:true}', '{type:"set_components",components:{"minecraft:max_stack_size":16}}',
                         '{type:"set_components",components:{"minecraft:max_stack_size":17}}'):
            cmd(f'/item modify entity @s hotbar.0 {{type:"modify_contents",component:"{component}",modifier:{modifier}}}', f'{item}: {modifier[7:20]}')
            inventory(f'{item}: {modifier}')
    return ops


def main():
    if '--work-dir' not in sys.argv:
        sys.argv += ['--work-dir', str(driver.lab.LOCAL / 'component-default-patch')]
    driver.corpus_module.groups = lambda: [('component default patch', program()), ('taken out', taken_out())]
    return driver.main()


if __name__ == '__main__':
    raise SystemExit(main())
