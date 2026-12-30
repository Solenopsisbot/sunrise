#!/usr/bin/env python3
"""What a block entity keeps of the data `/setblock` and `/data merge` give it, in vanilla and in Sunrise.

Each field of the block entity types is given values its codec reads, reads in part and refuses. `/data get` shows what was
kept, and both servers' logs must name the same errors in the same order.

Left out, as Sunrise's block entities have no place for them: the components a block keeps, a sign's filtered lines, a
banner pattern written in place, and whether a written book is resolved.
"""
import difflib
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import test_command_exec_parity as driver

# Each fourth value is also merged into a block that is already there.
MERGED = 4
FIELDS = {
'barrel':[
 # lock
 *('lock:'+v for v in ['{}','[]','{junk:1}','{items:"stick"}','{items:["stick"]}','{items:["stick","dirt"]}','{items:[]}','{items:["stick","nope"]}','{items:"#planks"}','{items:"#nope"}','{items:3}','{items:"A b"}',
  '{count:3}','{count:{min:2}}','{count:{min:2,max:2}}','{count:{min:3,max:1}}','{count:{}}','{count:2.7d}','{count:{min:"a",max:2}}','{items:"stick",count:{min:"a"}}',
  '{components:{damage:3}}','{components:{damage:"a"}}','{components:{damage:3,nope:1}}','{components:{"minecraft:custom_name":"a"}}','{components:{custom_name:{text:"a",color:"red"}}}','{components:3}','{components:{}}','{components:{creative_slot_lock:{}}}',
  '{predicates:{damage:{durability:3}}}','{predicates:{damage:{durability:{min:1}}}}','{predicates:{damage:3}}','{predicates:{nope:{}}}','{predicates:{enchantments:[{enchantments:"sharpness",levels:2}]}}','{predicates:{}}','{predicates:3,items:"stick"}',
  '{predicates:{custom_data:{a:1}}}','{predicates:{custom_data:"{a:1}"}}','{predicates:{dyed_color:{}}}','{predicates:{trim:{material:"gold"}}}','{predicates:{container:{items:{size:2}}}}']),
 # name
 *('CustomName:'+v for v in ['"a"','""','{text:"a"}','{text:"a",color:"red"}','{text:"a",color:"nope"}','{text:3}','["a","b"]','[]','{translate:"a.b",with:["x"]}','["a",3]','{text:"a",junk:1}','{text:"a",extra:[]}','{text:"a",extra:[{nope:1}]}','{type:"text",text:"a"}','{type:"nope",text:"a"}','{keybind:"key.jump"}','{text:"a",bold:1b}','{text:"a",bold:"x"}','{text:"a",bold:0b}','"{\\"text\\":\\"a\\"}"','[3]','{score:{name:"a",objective:"b"}}','{selector:"@p"}']),
 # items
 *('Items:'+v for v in ['[]','{}','"a"','[3]','["a"]','[I;1,2]','[{}]','[{id:"stick"}]','[{Slot:0b}]','[{Slot:"a",id:"stick"}]','[{Slot:30b,id:"stick"}]','[{Slot:-1b,id:"stick"}]','[{Slot:300,id:"stick"}]','[{Slot:1.5d,id:"stick"}]','[{Slot:1b,id:"stick",count:"a"}]','[{Slot:1b,id:"nope",count:0}]','[{Slot:1b,id:3}]','[{Slot:1b,id:"A b"}]','[{Slot:1b,id:"air"}]',
  '[{Slot:1b,id:"stick",count:2.9d}]','[{Slot:1b,id:"stick",count:65}]','[{Slot:1b,id:"diamond_sword",count:2}]','[{Slot:1b,id:"stick",components:3}]','[{Slot:1b,id:"stick",components:{nope:1}}]','[{Slot:1b,id:"stick",components:{damage:"a"}}]','[{Slot:1b,id:"stick",components:{damage:2,nope:1}}]','[{Slot:1b,id:"stick",components:{max_damage:3,max_stack_size:2}}]','[{Slot:1b,id:"stick",components:{"!damage":{}}}]','[{Slot:1b,id:"stick",components:{"!nope":{}}}]','[{Slot:1b,id:"stick",junk:1}]','[{Slot:1b,id:"stick",components:{creative_slot_lock:{}}}]','[{Slot:1b,id:"stick",components:{"A b":1}}]','[{Slot:1b,id:"stick",components:{damage:"a",nope:1},count:0}]','[{Slot:1b,id:"stick"},{Slot:1b,id:"dirt"}]','[{Slot:"a",id:"nope",count:"b"}]']),
 'LootTable:"nope"','LootTable:"a:b/c"','LootTable:""','LootTable:"chests/simple_dungeon",LootTableSeed:"x"','LootTable:"nope",Items:[{Slot:0b,id:"nope"}]','LootTable:"nope",LootTableSeed:3.9d','LootTableSeed:4L','LootTable:3,LootTableSeed:"x",lock:3,CustomName:3,Items:3',
 'components:{damage:"a"}','components:{"!damage":{}}','components:{}','components:{creative_slot_lock:{}}',
 'components:{nope:1},lock:3',
],
'hopper':['TransferCooldown:3','TransferCooldown:2.5d','TransferCooldown:[]','Items:3,TransferCooldown:"a",lock:3','Items:[{Slot:7b,id:"stick"}]'],
'dispenser':['Items:[{Slot:0b,id:"nope"}],lock:3','CustomName:3'],
'shulker_box':['Items:[{Slot:0b,id:"nope"}]','LootTable:3','lock:{items:"nope"}'],
'crafter':['triggered:"a"','crafting_ticks_remaining:"a"','disabled_slots:3','disabled_slots:[1,2]','disabled_slots:[I;1,2,40]','disabled_slots:["a"]','lock:3,Items:[3]'],
'furnace':['cooking_time_spent:3.7d','cooking_total_time:"a",lit_time_remaining:"b",lit_total_time:"c",speed_multiplier:"d"','speed_multiplier:2','RecipesUsed:{stick:"a"}','RecipesUsed:{stick:2}','RecipesUsed:{stick:2,"b c":1}','RecipesUsed:{"minecraft:nope":1.5d}','RecipesUsed:[]','Items:[{Slot:1b,id:"nope"}]','lock:3'],
'brewing_stand':['BrewTime:"a"','Fuel:"a"','Fuel:300','total_brew_time:"a",total_fuel:"b",speed_multiplier:"c"','Items:[{Slot:0b,id:"nope"}]','lock:3','CustomName:3'],
'oak_sign':['front_text:'+v for v in ['{}','{messages:["a","b","c","d"]}','{messages:["a","b","c","d","e"]}','{messages:["a","b","c",3]}','{messages:["a","b","c",{nope:1}]}','{messages:3}','{messages:["a","b","c","d"],color:"nope"}','{messages:["a","b","c","d"],color:3}','{messages:["a","b","c","d"],color:"red"}','{messages:["a","b","c","d"],has_glowing_text:"a"}','{messages:["a","b","c","d"],has_glowing_text:1b}','{messages:["a","b","c","d"],filtered_messages:["a"]}','{messages:["a","b","c","d"],filtered_messages:3}','{messages:[]}']]+['is_waxed:"a"','is_waxed:5','allow_op_features:1b','allow_op_features:"a"','back_text:3,front_text:3','front_text:{messages:[{text:"a",color:"nope"},"b","c","d"]}','front_text:{messages:[{text:"a",color:"red"},"b","c",["d","e"]]}'],
'player_head':['profile:'+v for v in ['"a"','"a b"','"abcdefghijklmnopqrstu"','""','{}','{name:"a"}','{name:3}','{id:[I;1,2,3,4]}','{id:3}','{id:[I;1,2]}','{id:"a"}','{name:"a",id:[I;1,2,3,4]}','{name:"a",properties:3}','{name:"a",properties:[]}','{name:"a",properties:[{name:"t",value:"v"}]}','{name:"a",properties:[{name:"t"}]}','{properties:{textures:["v"]}}','{junk:1}','{name:"a",junk:1}','{name:"a",id:[I;1,2,3,4],properties:[{name:"t",value:"v",signature:"s"}]}','{name:"a",id:[I;1,2,3,4],properties:3}','{name:3,id:3,properties:3}','{id:[I;1,2,3,4,5]}','{id:[1,2,3,4]}','{properties:{textures:"v"}}','{texture:"a:b"}','{texture:"A b"}','{model:"slim",name:"a"}','{model:"nope",name:"a"}']]+['note_block_sound:3','note_block_sound:"A b"','note_block_sound:"a"','custom_name:3','custom_name:"a"','CustomName:3'],
'white_banner':['patterns:'+v for v in ['[]','[{pattern:"creeper",color:"red"}]','[{pattern:"creeper"}]','[{color:"red"}]','[{pattern:"creeper",color:"nope"}]','[{pattern:"creeper",color:"red"},{pattern:"nope",color:"red"}]','[{pattern:"nope",color:"red"},{pattern:"creeper",color:"red"}]','[{pattern:"nope",color:"nope"}]','[3]','[{pattern:{},color:"red"}]','[{pattern:3,color:3}]']]+['CustomName:3','CustomName:"a"','patterns:3,CustomName:3'],
'beacon':['primary_effect:"speed"','primary_effect:"minecraft:speed"','primary_effect:"poison"','primary_effect:"A b"','secondary_effect:"nope"','secondary_effect:"regeneration"','secondary_effect:3,primary_effect:3','lock:3','lock:{items:"nope"}','CustomName:3','lock:3,CustomName:3'],
'jukebox':['RecordItem:'+v for v in ['{}','{id:"nope"}','{id:"stick"}','{id:"music_disc_cat"}','{id:"music_disc_cat",count:0}','{id:"stick",components:{nope:1}}','{id:"air"}']]+['ticks_since_song_started:"a"','RecordItem:{id:"music_disc_cat"},ticks_since_song_started:"a"'],
'lectern':['Book:3','Book:{id:"written_book"},Page:"a"','Book:{id:"stick"}','Book:{id:"writable_book",components:{writable_book_content:{pages:["a","b"]}}},Page:1','Page:3','Page:"a"','Book:{id:"writable_book",count:0}'],
'campfire':['Items:3','Items:[{Slot:0b,id:"beef"}]','Items:[{Slot:9b,id:"beef"}]','CookingTimes:3','CookingTimes:"a"','CookingTimes:[I;1,2]','CookingTimes:[1,2]','CookingTimes:[I;1,2,3,4,5]','CookingTotalTimes:[1b]','Items:3,CookingTimes:3,CookingTotalTimes:"a"'],
'decorated_pot':['sherds:'+v for v in ['[]','["brick"]','["nope"]','["brick","brick","brick","brick"]','["angler_pottery_sherd","brick","nope","brick"]','["brick","brick","brick","brick","brick"]','{}','{front:"brick"}','{front:"nope"}','{back:"angler_pottery_sherd"}','{front:3}','{front:"stick"}','{front:{id:"brick"}}','{front:{id:"brick",count:2}}','{front:{id:"nope"}}','{front:3,back:"nope"}','{front:"brick",back:"nope"}']]+['item:{}','item:3','item:{id:"stick"}','item:{id:"stick",count:0}','LootTable:3','LootTable:"nope",item:3','item:3,sherds:3'],
'spawner':['SpawnData:{}','SpawnData:{entity:3}','SpawnData:{entity:{id:"pig"}}','SpawnData:{entity:{id:"nope"}}','SpawnData:{entity:{id:"A b"}}','SpawnData:{entity:{id:3,Silent:1b}}','SpawnPotentials:[{weight:1,data:{entity:{id:"A b",Silent:1b}}}]','SpawnData:{entity:{},custom_spawn_rules:3}','SpawnPotentials:[3]','SpawnPotentials:[]','SpawnPotentials:[{weight:1,data:{entity:{id:"pig"}}}]','SpawnPotentials:[{weight:-1,data:{entity:{id:"pig"}}}]','SpawnPotentials:[{data:{entity:{id:"pig"}}}]','Delay:"a"','MinSpawnDelay:"a",MaxSpawnDelay:"b",SpawnCount:"c"','MaxNearbyEntities:"a",RequiredPlayerRange:"b",SpawnRange:"c"','SpawnData:3,SpawnPotentials:3,Delay:"a"'],
'bee_nest':['flower_pos:[I;1,2]','flower_pos:[I;1,2,3]','flower_pos:[1,2,3]','flower_pos:["a",2,3]','flower_pos:[I;1,2,3,4]','bees:[3]','bees:[{}]','bees:[{entity_data:{id:"bee"},ticks_in_hive:1,min_ticks_in_hive:2}]','bees:[{entity_data:{id:"nope"},ticks_in_hive:1,min_ticks_in_hive:2}]','bees:[{entity_data:{id:"bee"},ticks_in_hive:"a",min_ticks_in_hive:2}]','bees:[{entity_data:{id:"bee"},ticks_in_hive:1,min_ticks_in_hive:2},{}]','bees:3,flower_pos:3','bees:[{entity_data:{},ticks_in_hive:1,min_ticks_in_hive:2}]','bees:[{entity_data:3,ticks_in_hive:1,min_ticks_in_hive:2}]'],
'command_block':['Command:3','Command:"say a"','SuccessCount:"a"','TrackOutput:"a"','TrackOutput:0b','LastOutput:3','LastOutput:"a"','LastExecution:"a"','UpdateLastExecution:"a"','powered:"a",conditionMet:"b",auto:"c"','CustomName:"a"','CustomName:{junk:1}','CustomName:3,Command:3,powered:"a"','TrackOutput:0b,LastOutput:3','UpdateLastExecution:0b,LastExecution:"a"'],
'conduit':['Target:[I;1,2,3]','Target:"a"','Target:[I;1,2,3,4]'],
'end_gateway':['Age:"a"','exit_portal:[I;1,2]','exit_portal:[I;1,2,3]','ExactTeleport:"a"','ExactTeleport:1b','Age:"a",exit_portal:3,ExactTeleport:"a"'],
'enchanting_table':['CustomName:{junk:1}','CustomName:"a"','CustomName:{text:"a",color:"nope"}'],
'chiseled_bookshelf':['Items:[{Slot:0b,id:"nope"}]','Items:[{Slot:0b,id:"book"}]','Items:[{Slot:9b,id:"book"}]','last_interacted_slot:"a"','last_interacted_slot:2'],
'oak_shelf':['Items:3','Items:[{Slot:0b,id:"nope"}]','align_items_to_bottom:"a"','align_items_to_bottom:1b'],
'suspicious_sand':['LootTable:3','LootTable:"nope"','LootTable:"nope",LootTableSeed:"a"','item:3','item:{id:"nope"}','item:{id:"stick"}','hit_direction:3','hit_direction:9','hit_direction:"a"','item:3,hit_direction:"a"','LootTable:3,item:3'],
'trial_spawner':['normal_config:{}','normal_config:{spawn_range:4,total_mobs:6.0f,junk:1}','normal_config:{spawn_range:5,total_mobs:6.0f}','ominous_config:{ticks_between_spawn:40},normal_config:{}','normal_config:{total_mobs:-1}','normal_config:{total_mobs:"a"}','normal_config:{spawn_range:900,total_mobs:"a",ticks_between_spawn:-1}','normal_config:{total_mobs:3,ticks_between_spawn:7b,simultaneous_mobs:2d}','normal_config:{loot_tables_to_eject:[{data:"spawners/trial_chamber/consumables",weight:1},{data:"spawners/trial_chamber/key",weight:1}],items_to_drop_when_ominous:"spawners/trial_chamber/items_to_drop_when_ominous"}','normal_config:{loot_tables_to_eject:[{data:"spawners/trial_chamber/key",weight:2}],items_to_drop_when_ominous:"a:b"}','normal_config:{loot_tables_to_eject:3}','normal_config:{spawn_potentials:[{data:{entity:{id:"pig"}},weight:1}]}','normal_config:"nope"','normal_config:"trial_chamber/zombie/normal"','normal_config:{spawn_range:"a"}','normal_config:{spawn_range:900}','ominous_config:3','target_cooldown_length:"a"','target_cooldown_length:-1','required_player_range:"a"','required_player_range:900','registered_players:3','spawn_data:3','next_mob_spawns_at:"a"','cooldown_ends_at:"a"','current_mobs:3','total_mobs_spawned:"a"','ejecting_loot_table:3','normal_config:3,ominous_config:3'],
'vault':['config:{}','config:{loot_table:3}','config:{loot_table:"a b"}','config:{key_item:3}','config:{activation_range:"a"}','config:{activation_range:9.0d,deactivation_range:3.0d}','server_data:3','server_data:{}','server_data:{rewarded_players:3}','server_data:{items_to_eject:3}','server_data:{items_to_eject:[{id:"nope"}]}','shared_data:3','shared_data:{display_item:3}','shared_data:{connected_players:3}','config:3,server_data:3,shared_data:3'],
'jigsaw':['joint:3','joint:"rollable"','joint:"aligned"','name:3','name:"A b"','name:"a"','target:3','target:"a"','pool:3','pool:"A b"','pool:"nope"','final_state:3','final_state:"nope"','placement_priority:"a",selection_priority:"b"','joint:3,name:3,target:3,pool:3'],
'structure_block':['mode:3','mode:"LOAD"','mode:"load"','name:3','name:"a"','name:"A b"','author:3','metadata:3','posX:"a",posY:"b",posZ:"c"','posX:99','sizeX:"a",sizeY:-3,sizeZ:99','rotation:3','rotation:"NONE"','rotation:"nope"','rotation:"CLOCKWISE_90"','mirror:3','mirror:"nope"','mirror:"LEFT_RIGHT"','ignoreEntities:"a"','strict:"a"','powered:"a"','showair:"a"','showboundingbox:"a"','integrity:"a"','integrity:0.5d','seed:"a"','mode:3,rotation:3,mirror:3,name:3'],
'sculk_sensor':['last_vibration_frequency:"a"','last_vibration_frequency:3','listener:{}','listener:{selector:3}','listener:{event_delay:"a"}','listener:{event_delay:-1}','listener:{event:3}'],
'sculk_shrieker':['warning_level:"a"','warning_level:2','listener:3'],
'calibrated_sculk_sensor':['listener:3'],
'sculk_catalyst':['cursors:3','cursors:[]','cursors:[3]','cursors:[{}]'],
'creaking_heart':['creaking:[I;1,2,3,4]','creaking:[I;1,2]','creaking:"a"'],
'test_block':['mode:3','mode:"start"','message:3','message:"a"','powered:"a"','powered:1b'],
'test_instance_block':['data:3','data:{}','errors:3','data:{test:"a b",size:[I;1,1,1],rotation:"none",ignore_entities:0b,status:"cleared"}'],
'comparator':['OutputSignal:"a"','OutputSignal:3'],
'potent_sulfur':['countdown:"a"','countdown:3'],
}

# Item components, most of them with a part their codec can't read: only that part goes.
COMPONENTS = {
 'enchantments':['{sharpness:5,"a:gone":1}','{sharpness:5,mending:0}','{sharpness:"a",mending:1}','{"a:gone":1}','{"A b":1,mending:1}','{sharpness:300,mending:1}','3','{sharpness:5,"a:gone":1,"b:gone":2,mending:1}','{sharpness:1,"minecraft:sharpness":2}','{"A b":0,mending:1}','{sharpness:5,mending:1}'],
 'stored_enchantments':['{sharpness:5,"a:gone":1}'],
 'block_state':['{a:"b",c:3}','{a:"b"}','{c:3}'],
 'debug_stick_state':['{stone:"a"}','{oak_log:"axis",nope:"a"}','{oak_log:"nope",oak_stairs:"half"}','{oak_log:"axis",stone_stairs:"half"}'],
 'lore':['["a",3,"b"]','["a",{text:"b",color:"nope"}]','["a",{nope:1}]','[{nope:1}]','3'],
 'custom_name':['{text:"a",color:"nope"}','{text:"a",extra:[{nope:1},"b"]}','{nope:1}'],
 'item_name':['{text:"a",color:"nope"}'],
 'attribute_modifiers':['[{type:"armor",id:"a:b",amount:1,operation:"add_value"},{type:"nope",id:"a:b",amount:1,operation:"add_value"}]','[{type:"armor",id:"a:b",amount:1,operation:"add_value",slot:"nope"}]','[{type:"armor",id:"a:b",amount:1,operation:"nope"},{type:"armor",id:"a:c",amount:2,operation:"add_value",slot:"head"}]','[{type:"armor",id:"a:b",amount:1,operation:"add_value",display:{type:"nope"}}]','[3]','[{type:"armor",id:"a:b",amount:1,operation:"add_value",slot:"hand",display:{type:"override",value:"x"}}]','[{type:"armor",id:"a:b",amount:1,operation:"add_value",display:{type:"override"}}]'],
 'can_break':['[{blocks:"stone"},{blocks:"nope"}]','{blocks:["stone","nope"]}','{blocks:"stone",state:3}','[{blocks:"nope"}]','{blocks:"#planks",state:{axis:"x"}}'],
 'can_place_on':['[{blocks:"stone"},{blocks:"nope"}]'],
 'bundle_contents':['[{id:"stick"},{id:"nope"},{id:"dirt"}]','[{id:"stick",count:0}]','[{id:"stick",components:{damage:"a"}},{id:"dirt"}]','[{id:"diamond_sword",components:{enchantments:{sharpness:5,"a:gone":1}}}]','[3]','[{id:"nope"}]','["stick",{id:"dirt",count:3}]'],
 'charged_projectiles':['[{id:"arrow"},{id:"nope"}]','[{id:"arrow",count:200}]','["arrow"]'],
 'container':['[{slot:0,item:{id:"stick"}},{slot:1,item:{id:"nope"}},{slot:2,item:{id:"dirt"}}]','[{slot:0,item:{id:"stick",count:0}}]','[{slot:0,item:{id:"stick"}},{slot:300,item:{id:"dirt"}}]','[{item:{id:"stick"}},{slot:1,item:{id:"dirt"}}]','[{slot:0,item:{id:"diamond_sword",components:{enchantments:{sharpness:5,"a:gone":1}}}}]','[3,{slot:1,item:{id:"dirt"}}]','[{slot:0,item:{id:"nope"}}]','[{slot:0,item:{id:"stick",count:2}},{slot:3,item:"dirt"}]'],
 'potion_contents':['{potion:"nope",custom_color:3}','{potion:"swiftness",custom_color:"a"}','{custom_effects:[{id:"speed"},{id:"nope"}]}','{custom_effects:[{id:"speed",duration:"a"}]}','{potion:"swiftness",custom_name:3}','{custom_effects:[{id:"speed",amplifier:300}]}','"nope"','{custom_effects:3,custom_color:4}','"swiftness"','{potion:"swiftness",custom_color:3,custom_name:"a",custom_effects:[{id:"speed",amplifier:1b,duration:20,ambient:1b,show_particles:0b,show_icon:0b}]}'],
 'suspicious_stew_effects':['[{id:"speed"},{id:"nope"}]','[{id:"speed",duration:"a"}]'],
 'writable_book_content':['{pages:["a",3,"b"]}','{pages:["a",{raw:"b",filtered:3}]}','{pages:3}'],
 'written_book_content':['{title:"t",author:"a",pages:["a",3,"b"]}','{title:"t",author:"a",generation:9}','{title:"t",author:"a",resolved:"a"}','{title:"t",author:3}','{title:"t",pages:["a"]}','{title:"t",author:"a",pages:["a",{text:"b",color:"nope"}]}','{title:{raw:"t",filtered:3},author:"a"}','{title:{raw:"t",filtered:"u"},author:"a",generation:2,resolved:1b,pages:[{raw:"a",filtered:"b"},["c",{text:"d"}]]}'],
 'firework_explosion':['{shape:"star",colors:[I;1],has_trail:"a"}','{shape:"nope"}','{shape:"star",colors:["a",1]}','{shape:"star",colors:[1,2],fade_colors:3}','{colors:[I;1]}','{shape:"star",colors:[I;1,2],fade_colors:[3],has_trail:1b,has_twinkle:1b}'],
 'fireworks':['{flight_duration:1,explosions:[{shape:"star"},{shape:"nope"}]}','{flight_duration:"a",explosions:[{shape:"star"}]}','{flight_duration:300}','{explosions:3,flight_duration:2}'],
 'banner_patterns':['[{pattern:"creeper",color:"red"},{pattern:"nope",color:"red"}]','[{pattern:"creeper",color:"nope"},{pattern:"skull",color:"red"}]'],
 'recipes':['["a:b",3,"c:d"]','["a:b","A b"]'],
 'pot_decorations':['["brick","nope"]','{front:"brick",back:"nope"}','{front:"brick",back:"angler_pottery_sherd"}'],
 'custom_model_data':['{floats:[1.0f,"a"],strings:["x"]}','{floats:3,strings:["x"]}','{colors:[1,"a"],flags:[1b]}','{floats:[1.0f],flags:[1b,0b],strings:["x"],colors:[1,[1.0f,0.5f,0.0f]]}','{colors:[[1.0f,0.5f]]}'],
 'tooltip_display':['{hide_tooltip:"a",hidden_components:["damage"]}','{hidden_components:["damage","nope"]}'],
 'trim':['{material:"gold",pattern:"nope"}','{material:"nope",pattern:"coast"}','{material:"gold",pattern:"coast"}'],
 'profile':['{name:"a",id:3}','{name:"a",properties:3}','{name:"a",model:"nope"}','{name:"a",id:[I;1,2,3,4],properties:[{name:"textures",value:"x"}]}','"a"'],
 'food':['{nutrition:1,saturation:2.0f,can_always_eat:"a"}','{nutrition:-1,saturation:2.0f}','{nutrition:1}','{nutrition:3,saturation:2.0f,can_always_eat:1b}'],
 'tool':['{rules:[{blocks:"stone",speed:2.0f},{blocks:"nope"}]}','{rules:[],default_mining_speed:"a"}','{rules:[],damage_per_block:-1}','{rules:[{blocks:"stone",speed:-1.0f}]}','{rules:[{blocks:"#planks",speed:2.0f,correct_for_drops:1b}],default_mining_speed:1.5f,damage_per_block:2}'],
 'consumable':['{consume_seconds:"a"}','{animation:"nope",consume_seconds:2.0f}','{on_consume_effects:[{type:"clear_all_effects"},{type:"nope"}]}','{on_consume_effects:[{type:"apply_effects",effects:[{id:"speed"},{id:"nope"}]}]}','{on_consume_effects:[{effects:3},{type:"teleport_randomly",diameter:-1.0f}]}','{on_consume_effects:[{type:"remove_effects",effects:["speed","nope"]}]}','{consume_seconds:-1.0f}','{consume_seconds:2.0f,animation:"eat",sound:"entity.generic.eat",has_consume_particles:0b,on_consume_effects:[{type:"apply_effects",effects:[{id:"speed",duration:5,amplifier:1b}],probability:0.5f}]}','{on_consume_effects:[{type:"apply_effects",effects:[{id:"speed"}],probability:3.0f}]}'],
 'equippable':['{slot:"head",swappable:"a"}','{slot:"nope"}','{slot:"head",allowed_entities:"nope"}','{slot:"head",equip_sound:"item.armor.equip_iron",asset_id:"iron",allowed_entities:"#skeletons",dispensable:1b,swappable:0b,damage_on_hurt:1b}','{slot:"head",asset_id:"A b"}'],
 'use_cooldown':['{seconds:1.0f,cooldown_group:"A b"}','{seconds:-1.0f}','{seconds:1.5f,cooldown_group:"a:b"}'],
 'use_remainder':['{id:"stick",count:0}','{id:"nope"}'],
 'weapon':['{item_damage_per_attack:"a",disable_blocking_for_seconds:2.0f}','{item_damage_per_attack:-1}','{disable_blocking_for_seconds:-2.0f,item_damage_per_attack:3}'],
 'blocks_attacks':['{block_delay_seconds:"a",disable_cooldown_scale:2.0f}','{damage_reductions:[{base:1.0f,factor:1.0f},{base:1.0f}]}','{damage_reductions:[{base:1.0f,factor:1.0f,type:"nope"},{base:1.0f,factor:1.0f,horizontal_blocking_angle:-1.0f}]}','{item_damage:{threshold:-1.0f,base:1.0f,factor:1.0f},block_delay_seconds:1.0f}','{block_delay_seconds:1.0f,damage_reductions:[{type:"arrow",base:0.0f,factor:1.0f,horizontal_blocking_angle:90.0f}],item_damage:{threshold:1.0f,base:1.0f,factor:1.0f}}'],
 'death_protection':['{death_effects:[{type:"clear_all_effects"},{type:"nope"}]}'],
 'lodestone_tracker':['{tracked:"a"}','{target:{dimension:"overworld",pos:[I;1,2]}}','{target:{dimension:"overworld",pos:[I;1,2,3,4]}}','{target:{dimension:"overworld",pos:[I;1,2,3]},tracked:0b}'],
 'bees':['[{entity_data:{id:"bee"},ticks_in_hive:1,min_ticks_in_hive:2},{entity_data:{id:"nope"},ticks_in_hive:1,min_ticks_in_hive:2}]','[{entity_data:{id:"bee",a:1b},ticks_in_hive:1,min_ticks_in_hive:2}]'],
 'container_loot':['{loot_table:"a:b",seed:"a"}','{seed:1L}'],
 'map_decorations':['{a:{type:"red_x",x:1.0d,z:1.0d,rotation:0.0f},b:{type:"nope",x:1.0d,z:1.0d,rotation:0.0f}}','{a:{type:"red_x"}}'],
 'lock':['{items:"stick",count:{min:"a"}}','{items:["stick","nope"]}'],
 'use_effects':['{can_sprint:"a",speed_multiplier:0.5f}','{speed_multiplier:3.0f,can_sprint:1b}','{can_sprint:1b,interact_vibrations:0b,speed_multiplier:0.5f}'],
 'damage':['"a"'],
 'max_stack_size':['100'],
 'rarity':['"nope"'],
 'repairable':['{items:["stick","nope"]}'],
 'enchantable':['{value:0}'],
 'jukebox_playable':['"nope"','"cat"'],
 'instrument':['"nope"','"ponder_goat_horn"'],
 'dyed_color':['"a"','[1.0f,2.0f]','3','[1.0f,0.5f,0.0f]'],
 'entity_data':['{id:"nope"}','{a:1}','{id:"pig",a:1b}'],
 'block_entity_data':['{id:"nope"}','{a:1}'],
 'custom_data':['3'],
 'bucket_entity_data':['3'],
}
FIELDS['barrel'] += ['Items:[{Slot:0b,id:"stick",components:{%s:%s}}]' % (name, value) for name, values in COMPONENTS.items() for value in values]
FIELDS['barrel'] += ['Items:[{Slot:0b,id:"stick",components:{damage:3,enchantments:{sharpness:5,"a:gone":1},nope:2}}]',
    'Items:[{Slot:0b,id:"stick"}],id:"minecraft:furnace",cooking_time_spent:"a"']
# Texts keep the types of the numbers in them.
FIELDS['oak_sign'] += ['front_text:{messages:[%s,"","",""]}' % line for line in [
    '{text:"a",click_event:{action:"custom",id:"a:b",payload:{s:5b,n:3L}}}', '{text:"a",click_event:{action:"custom",id:"a:b",payload:[1b,2b]}}',
    '{text:"a",click_event:{action:"custom",id:"a:b",payload:{s:5b,n:3L}},color:"nope"}', '{text:"a",hover_event:{action:"show_item",id:"stick",count:2,components:{custom_data:{a:7L,b:2s}}}}',
    '{text:"a",hover_event:{action:"show_text",value:{text:"b",bold:1}},italic:1}', '{translate:"a",with:[5b,2.5d,{text:"b"}]}', '{text:"a",shadow_color:[1.0f,0.5f,0.0f,1.0f],color:"#ff0000"}']]
FIELDS['furnace'] += ['RecipesUsed:{stick:1,"minecraft:stick":2}', 'RecipesUsed:{"minecraft:stick":2,stick:1}']
# What only a data pack has.
PACK = {
    'tags/damage_type/own': {'values': ['minecraft:lava']},
    'tags/entity_type/own': {'values': ['minecraft:pig']},
    'tags/mob_effect/own': {'values': ['minecraft:speed']},
    'banner_pattern/spiral': {'asset_id': 'pack:spiral', 'translation_key': 'block.pack.banner.spiral'},
    'trial_spawner/husks': {'spawn_range': 5, 'spawn_potentials': [{'weight': 1, 'data': {'entity': {'id': 'minecraft:husk'}}}]},
}
FIELDS['white_banner'] += ['patterns:[{pattern:"pack:spiral",color:"red"}]', 'patterns:[{pattern:"pack:nope",color:"red"},{pattern:"pack:spiral",color:"red"}]']
FIELDS['trial_spawner'] += [
    'normal_config:{spawn_range:5,total_mobs:"a"}', 'normal_config:{spawn_range:4,total_mobs:"a"}',
    'normal_config:{spawn_range:5,spawn_potentials:[{data:{entity:{id:"pig"}},weight:1},3]}', 'ominous_config:{spawn_range:900,total_mobs:3}']
for tag in ('pack:own', 'pack:nope'):
    FIELDS['barrel'] += ['Items:[{Slot:0b,id:"stick",components:{%s}}]' % components for components in (
        'equippable:{slot:"head",allowed_entities:"#%s"}' % tag, 'damage_resistant:{types:"#%s"}' % tag,
        'consumable:{on_consume_effects:[{type:"remove_effects",effects:"#%s"}]}' % tag)]
FIELDS['trial_spawner'] += ['normal_config:"pack:husks"', 'ominous_config:"pack:husks",normal_config:"pack:nope"']
# Merged after other data, so what is there is read again.
AGAIN = {'white_banner': 'CustomName:"b"', 'trial_spawner': 'required_player_range:20', 'oak_sign': 'is_waxed:1b'}


# Sunrise writes at most 100 warnings a minute of one kind, so each run gives fewer.
FIELDS_A_RUN = 90


def groups(given):
    setup = ['/forceload add 0 0', '/gamerule send_command_feedback true']
    ops = [{'op': 'cmd', 'cmd': cmd, 'label': 'setup'} for cmd in setup] + [{'op': 'tick', 'n': 40, 'label': 'setup'}]
    for index, (block, field) in given:
        data = block + '{' + field + '}'
        steps = ['/setblock 2 200 2 air', '/setblock 2 200 2 ' + data, '/data get block 2 200 2']
        if index % MERGED == 0:
            steps += ['/setblock 2 200 2 air', '/setblock 2 200 2 ' + block, '/data merge block 2 200 2 {' + field + '}', '/data get block 2 200 2']
        if block in AGAIN:
            steps += ['/data merge block 2 200 2 {' + AGAIN[block] + '}', '/data get block 2 200 2']
        ops += [{'op': 'cmd', 'cmd': cmd, 'label': data} for cmd in steps]
    return [('block entity fields', ops)]


def logged(path):
    """The error lines a server logged while it loaded block entities."""
    lines = []
    inside = False
    for line in path.read_text(encoding='utf-8', errors='replace').splitlines():
        if inside and re.match(r'(minecraft:\w+ // \S+@BlockPos\{.*?\})?:|  \S', line):
            lines.append(line)
        else:
            inside = 'Serialization errors:' in line
    return lines


def main():
    """Each run plays a part of the fields in its own folder."""
    install = driver.install_datapack_fixtures

    def with_pack(world, *args, **kwargs):
        install(world, *args, **kwargs)
        pack = Path(world) / 'datapacks/pack'
        files = {f'data/pack/{name}.json': value for name, value in PACK.items()}
        files['pack.mcmeta'] = {'pack': {'description': '', 'min_format': 101, 'max_format': 1000}}
        for name, value in files.items():
            (pack / name).parent.mkdir(parents=True, exist_ok=True)
            (pack / name).write_text(json.dumps(value), encoding='utf-8')

    driver.install_datapack_fixtures = with_pack
    fields = list(enumerate((block, field) for block, fields in FIELDS.items() for field in fields))
    arguments = sys.argv[1:]
    at = arguments.index('--work-dir') if '--work-dir' in arguments else None
    folder = Path(arguments[at + 1]) if at is not None else driver.lab.LOCAL / 'command-block-entity-fields-parity'
    if at is not None:
        del arguments[at:at + 2]
    code = 0
    for start in range(0, len(fields), FIELDS_A_RUN):
        part = fields[start:start + FIELDS_A_RUN]
        build = folder / f'part{start // FIELDS_A_RUN}'
        driver.corpus_module.groups = lambda part=part: groups(part)
        sys.argv[1:] = [*arguments, '--work-dir', str(build)]
        try:
            driver.main()
        except SystemExit as stop:
            code = stop.code or code
        if not (build / 'rust.log').is_file():
            continue
        java, rust = logged(build / 'java.log'), logged(build / 'rust.log')
        changes = [line for line in difflib.ndiff(java, rust) if line[0] in '+-']
        print(f'log: {len(java)} error lines, {len(changes)} differ')
        for line in changes[:20]:
            print('  ' + line[:500])
        code = code or int(bool(changes))
    sys.exit(code)


if __name__ == '__main__':
    main()
