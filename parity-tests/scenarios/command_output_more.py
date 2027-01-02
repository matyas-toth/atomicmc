"""More sessions of commands and their replies; see `command_output`."""

from __future__ import annotations

from harness.dsl import Scenario

from .command_output import make

SESSIONS: dict[str, str] = {
    "execute_basics": """
execute
execute run
execute if
execute as @s
execute as @s run
execute run say hi
execute as @s run data get entity @s Health
execute as @e[type=nothing] run say x
execute at @s run data get entity @s Pos
execute positioned 1 2 3 run summon marker ~ ~ ~ {Tags:[m]}
data get entity @e[tag=m,limit=1] Pos
execute as @e[tag=m] at @s run tp @s ~1 ~2 ~3
data get entity @e[tag=m,limit=1] Pos
execute as @e[tag=m] positioned as @a[limit=1] run tp @s ~ ~ ~
data get entity @e[tag=m,limit=1] Pos
execute positioned 10.7 20.2 -3.4 align xz run tp @e[tag=m] ~ ~ ~
data get entity @e[tag=m,limit=1] Pos
execute rotated 90 0 positioned 0 100 0 run tp @e[tag=m] ^1 ^2 ^3
data get entity @e[tag=m,limit=1] Pos
execute rotated 0 45 positioned 0 100 0 run tp @e[tag=m] ^ ^ ^5
data get entity @e[tag=m,limit=1] Pos
execute positioned 0 100 0 facing 0 100 10 run tp @e[tag=m] ^ ^ ^2
data get entity @e[tag=m,limit=1] Pos
execute positioned 0 100 0 facing 5 105 5 run tp @e[tag=m] ~ ~ ~ ~ ~
data get entity @e[tag=m,limit=1] Rotation
execute positioned 0 100 0 facing entity @s eyes run tp @e[tag=m] ~ ~ ~ ~ ~
data get entity @e[tag=m,limit=1] Rotation
execute positioned 0 100 0 facing entity @s feet run tp @e[tag=m] ~ ~ ~ ~ ~
data get entity @e[tag=m,limit=1] Rotation
execute as @s at @s anchored eyes run tp @e[tag=m] ^ ^ ^
data get entity @e[tag=m,limit=1] Pos
execute in the_nether run data get entity @s Pos
execute in nowhere run say x
execute in the_nether positioned 8 50 8 run tp @e[tag=m] ~ ~ ~
data get entity @e[tag=m,limit=1] Dimension
execute align yq run say x
execute align xyz
execute positioned over ocean_floor run say x
execute positioned 162 0 0 positioned over world_surface run tp @e[tag=m] ~ ~ ~
execute positioned over nothing run say x
kill @e[tag=m]
""",
    "execute_conditions": """
execute if entity @s
execute unless entity @s
execute if entity @e[type=nothing]
execute if entity @a
summon marker 160 121 0 {Tags:[q]}
summon marker 160 121 0 {Tags:[q]}
execute if entity @e[tag=q]
execute unless entity @e[tag=q]
execute if block 160 119 0 stone
execute if block 160 119 0 dirt
execute unless block 160 119 0 dirt
execute if block 160 119 0 #base_stone_overworld run say yes
execute if block 160 119 0 nonsense
execute if blocks 160 119 0 161 119 1 163 119 3 all
execute if blocks 160 119 0 161 119 1 163 120 3 all
execute if blocks 160 119 0 161 119 1 163 119 3 masked
execute if blocks 160 120 0 161 120 1 163 119 3 masked
execute if dimension overworld
execute if dimension minecraft:the_nether
execute if loaded 160 120 0
execute if loaded 100000 120 0
execute if biome 160 120 0 plains
execute if biome 160 120 0 #is_overworld
execute if biome 160 120 0 desert
execute if data entity @s Health
execute if data entity @s Nonsense
execute if data block 160 119 0 Items
execute if data storage test:a x
data merge storage test:a {x:[1,2,3],y:{z:5}}
execute if data storage test:a x
execute if data storage test:a x[]
execute if data storage test:a y.w
execute if items entity @s weapon.mainhand *
item replace entity @s weapon.mainhand with diamond_sword[damage=3]
execute if items entity @s weapon.mainhand *
execute if items entity @s weapon.mainhand diamond_sword
execute if items entity @s weapon.mainhand stone
execute if items entity @s container.* #swords
execute if items entity @s weapon.mainhand *[damage=3]
execute if items entity @s weapon.mainhand *[damage=4]
execute if items entity @s weapon.mainhand diamond_sword[damage~{damage:{min:1}}]
execute if items entity @s nonsense stone
execute if predicate {"condition":"random_chance","chance":1}
execute if predicate {"condition":"random_chance","chance":0}
execute if predicate {"condition":"entity_properties","entity":"this","predicate":{"type":"player"}}
execute if predicate {"condition":"entity_properties","entity":"this","predicate":{"type":"cow"}}
execute if predicate {"condition":"inverted","term":{"condition":"weather_check","raining":true}}
execute if predicate {"condition":"time_check","value":{"min":0,"max":24000}}
execute if predicate nothing
scoreboard objectives add n dummy
execute if score @s n matches 1..
scoreboard players set @s n 5
scoreboard players set other n 7
execute if score @s n matches 1..
execute if score @s n matches ..4
execute if score @s n < other n
execute if score @s n >= other n
execute if score @s n = @s n
execute unless score @s n matches 5
execute if score @s nope matches 5
execute if entity @s if entity @a run say both
execute if entity @s unless entity @a run say never
scoreboard objectives remove n
kill @e[tag=q]
""",
    "execute_store_each": """
scoreboard objectives add r dummy
summon armor_stand 163 120 3 {Tags:[t,a],NoGravity:1b,Rotation:[10f,0f],equipment:{head:{id:"stone",count:1}}}
summon armor_stand 164 120 3 {Tags:[t,b],NoGravity:1b,Rotation:[20f,0f]}
summon armor_stand 165 120 3 {Tags:[t,c],NoGravity:1b,Rotation:[30f,0f]}
gamerule sendCommandFeedback false
execute as @e[tag=t] store result score @s r run data get entity @s Rotation[0]
gamerule sendCommandFeedback true
scoreboard players get @e[tag=a,limit=1] r
scoreboard players get @e[tag=b,limit=1] r
scoreboard players get @e[tag=c,limit=1] r
scoreboard players set sum r 0
scoreboard players operation sum r += @e[tag=t] r
gamerule sendCommandFeedback false
execute as @e[tag=t] store success score @s r run tag @s[tag=b] add z
gamerule sendCommandFeedback true
scoreboard players get @e[tag=a,limit=1] r
scoreboard players get @e[tag=b,limit=1] r
gamerule sendCommandFeedback false
execute as @e[tag=t] store result entity @s Rotation[0] float 2 run data get entity @s Rotation[0]
gamerule sendCommandFeedback true
data get entity @e[tag=a,limit=1] Rotation[0]
data get entity @e[tag=b,limit=1] Rotation[0]
data get entity @e[tag=c,limit=1] Rotation[0]
setblock 164 120 3 chest
execute as @e[tag=t] at @s store result block ~ ~ ~ Lock int 1 run time query day
execute as @e[tag=none] store result score @s r run time query day
kill @e[tag=t]
setblock 164 120 3 air
scoreboard objectives remove r
""",
    "execute_store": """
scoreboard objectives add r dummy
execute store result score @s r run data get entity @s Health
scoreboard players get @s r
execute store success score @s r run data get entity @s Health
scoreboard players get @s r
execute store result score a r run seed
execute store success score a r run data get entity @s Nonsense
scoreboard players get a r
execute store result score a r run time query day
scoreboard players get a r
execute store result score a r run data get entity @s Pos[1]
scoreboard players get a r
execute store result score a r run data get entity @s Pos[1] 10
scoreboard players get a r
execute store result score a r run random value 7..7
scoreboard players get a r
execute store result score a r run setblock 165 120 5 dirt
scoreboard players get a r
execute store result score a r run fill 165 120 5 166 121 6 stone
scoreboard players get a r
execute store result score a r run fill 165 120 5 166 121 6 air
execute store result score a r run clone 160 119 0 161 119 1 165 120 5
scoreboard players get a r
execute store result score a r run clear @s dirt 0
scoreboard players get a r
item replace entity @s container.3 with dirt 12
execute store result score a r run clear @s dirt 0
scoreboard players get a r
execute store result score a r run clear @s dirt 5
scoreboard players get a r
execute store result score a r run give @a stone 3
scoreboard players get a r
execute store result score a r run xp query @s levels
scoreboard players get a r
execute store result score a r run xp add @s 30 levels
scoreboard players get a r
execute store result score a r run effect give @s speed 10
scoreboard players get a r
execute store result score a r run tag @s add x
scoreboard players get a r
execute store result score a r run tag @s list
scoreboard players get a r
execute store result score a r run scoreboard players set b r 41
scoreboard players get a r
execute store result score a r run scoreboard players add b r 1
scoreboard players get a r
execute store result score a r run scoreboard players get b r
scoreboard players get a r
execute store result score a r run list
scoreboard players get a r
execute store result score a r run gamerule randomTickSpeed
scoreboard players get a r
execute store result score a r run gamerule doFireTick
scoreboard players get a r
execute store result score a r run attribute @s max_health get
scoreboard players get a r
execute store result score a r run attribute @s max_health get 2.5
scoreboard players get a r
execute store result score a r run difficulty
scoreboard players get a r
execute store result score a r run time add 5
scoreboard players get a r
execute store result score a r run time set 18000
scoreboard players get a r
execute store result score a r if entity @a
scoreboard players get a r
execute store result score a r run summon marker 160 121 0 {Tags:[k]}
scoreboard players get a r
execute store result score a r run execute as @e[tag=k] run data get entity @s Pos[0]
scoreboard players get a r
execute store result score a r run kill @e[tag=k]
scoreboard players get a r
execute store result storage test:s v int 2 run data get entity @s Health
data get storage test:s v
execute store result storage test:s w double 0.5 run data get entity @s Health
data get storage test:s
execute store success storage test:s b byte 1 run data get entity @s Health
data get storage test:s b
summon marker 160 121 0 {Tags:[k],data:{}}
execute store result entity @e[tag=k,limit=1] data.v float 1.5 run data get entity @s Health
data get entity @e[tag=k,limit=1] data
execute store result entity @s Health float 1 run seed
setblock 165 120 5 chest
execute store result block 165 120 5 Lock int 1 run seed
execute store result block 165 121 5 x int 1 run seed
bossbar add test:b "B"
execute store result bossbar test:b value run data get entity @s Health
bossbar get test:b value
execute store result bossbar test:b max run data get entity @s Health
bossbar get test:b max
execute store result bossbar test:nope max run data get entity @s Health
bossbar remove test:b
execute store result score a r run bossbar list
scoreboard players get a r
execute store result score @a r run tag @s remove x
scoreboard players list
scoreboard objectives remove r
kill @e[tag=k]
setblock 165 120 5 air
""",
    "execute_relations": """
summon oak_boat 163 120 3 {Tags:[v],Passengers:[{id:"cow",NoAI:1b,Tags:[c]},{id:"pig",NoAI:1b,Tags:[p]}]}
execute as @e[tag=c] on vehicle run data get entity @s Tags
execute as @e[tag=v] on passengers run data get entity @s Tags
execute as @e[tag=v] on controller run data get entity @s Tags
execute as @e[tag=c] on owner run say x
execute as @e[tag=c] on attacker run say x
execute as @e[tag=c] on target run say x
execute as @e[tag=c] on leasher run say x
execute as @e[tag=c] on origin run say x
execute as @e[tag=c] on nonsense run say x
summon wolf 164 120 4 {NoAI:1b,Tags:[w],Owner:[I;258842179,957691830,-1091354580,-1311974361]}
execute as @e[tag=w] on owner run data get entity @s SelectedItemSlot
damage @e[tag=w,limit=1] 1 mob_attack by @s
execute as @e[tag=w] on attacker run data get entity @s SelectedItemSlot
execute summon armor_stand run data get entity @s Small
execute summon nonsense run say x
execute summon marker run tag @s add new
execute as @e[tag=new] run data get entity @s Tags
execute at @e[tag=w] as @s run tp @e[tag=new] ~ ~ ~
data get entity @e[tag=new,limit=1] Pos
kill @e[type=!player]
""",
    "functions_and_schedule": """
function
function nothing:here
function #nothing:here
schedule function nothing:here 1s
schedule function nothing:here 1t append
schedule clear nothing:here
schedule function nothing:here
schedule function nothing:here 1x
return 5
return fail
return run say hi
""",
    "biomes": """
fillbiome 160 120 0 163 123 3 desert
execute if biome 160 120 0 desert
fillbiome 160 120 0 163 123 3 plains replace desert
fillbiome 160 120 0 163 123 3 plains replace #is_ocean
fillbiome 160 120 0 163 123 3 nonsense
fillbiome 0 0 0 1000 100 1000 desert
fillbiome 160 120 0 163 1000 3 desert
fillbiome 160 120 0
""",
    "spectating": """
spectate
spectate @s
summon marker 160 121 0 {Tags:[k]}
spectate @e[tag=k,limit=1]
gamemode spectator
spectate @e[tag=k,limit=1]
spectate @s
spectate
gamemode survival
kill @e[tag=k]
""",
    "transfer": """
transfer
transfer nowhere.invalid 99999
transfer nowhere.invalid x
""",
    "scoreboard": """
scoreboard
scoreboard objectives
scoreboard objectives list
scoreboard objectives add a dummy
scoreboard objectives add a dummy
scoreboard objectives add b dummy "Shown"
scoreboard objectives add c nonsense
scoreboard objectives add c minecraft.mined:minecraft.stone
scoreboard objectives add d health
scoreboard objectives list
scoreboard players list
scoreboard players set @s a 5
scoreboard players set x a -3
scoreboard players add x a 10
scoreboard players remove x a 2
scoreboard players add x a -1
scoreboard players get x a
scoreboard players get y a
scoreboard players get x b
scoreboard players list
scoreboard players list x
scoreboard players list y
scoreboard players operation x a += @s a
scoreboard players operation x a -= @s a
scoreboard players operation x a *= @s a
scoreboard players operation x a /= @s a
scoreboard players operation x a %= @s a
scoreboard players operation x a < @s a
scoreboard players operation x a > @s a
scoreboard players operation x a = @s a
scoreboard players operation x a >< @s a
scoreboard players operation x a ?? @s a
scoreboard players operation x a += y a
scoreboard players operation * b = x a
scoreboard players list
scoreboard players reset x b
scoreboard players reset x
scoreboard players reset x
scoreboard players list
scoreboard players set @s d 5
scoreboard players enable @s a
scoreboard objectives setdisplay sidebar a
scoreboard objectives setdisplay sidebar a
scoreboard objectives setdisplay sidebar
scoreboard objectives setdisplay sidebar
scoreboard objectives setdisplay below_name b
scoreboard objectives setdisplay sidebar.team.red b
scoreboard objectives setdisplay nonsense b
scoreboard objectives modify b displayname "Other"
scoreboard objectives modify b displayname "Other"
scoreboard objectives modify b rendertype hearts
scoreboard objectives modify b rendertype integer
scoreboard objectives modify b displayautoupdate true
scoreboard objectives modify b numberformat blank
scoreboard objectives modify b numberformat fixed "x"
scoreboard objectives modify b numberformat styled {"color":"red"}
scoreboard objectives modify b numberformat
scoreboard players display name @s a "Me"
scoreboard players display name @s a
scoreboard players display numberformat @s a blank
scoreboard players display numberformat @s a
scoreboard objectives remove a
scoreboard objectives remove a
scoreboard objectives remove b
scoreboard objectives remove c
scoreboard objectives remove d
scoreboard objectives list
""",
    "storage": """
data get storage test:t
data merge storage test:t {a:1,b:"two",c:[1,2,3],d:{e:{f:5b}},l:[{n:1},{n:2,m:3}]}
data merge storage test:t {a:1}
data get storage test:t
data get storage test:t a
data get storage test:t a 2.5
data get storage test:t b
data get storage test:t c
data get storage test:t c[1]
data get storage test:t c[-1]
data get storage test:t c[7]
data get storage test:t c[]
data get storage test:t d
data get storage test:t d.e.f
data get storage test:t l[{n:2}].m
data get storage test:t l[{n:9}].m
data get storage test:t l[].n
data get storage test:t nope
data get storage test:t c[
data modify storage test:t a set value 7
data modify storage test:t a set value 7
data modify storage test:t c append value 4
data modify storage test:t c prepend value 0
data modify storage test:t c insert 2 value 9
data modify storage test:t c insert 99 value 9
data modify storage test:t c append value "s"
data modify storage test:t a append value 1
data modify storage test:t d merge value {g:1}
data modify storage test:t d merge value 5
data modify storage test:t c set from storage test:t l
data modify storage test:t s set string storage test:t b
data modify storage test:t s set string storage test:t b 1
data modify storage test:t s set string storage test:t b 0 -1
data modify storage test:t s set string storage test:t b 5 9
data modify storage test:t x.y.z set value 1
data modify storage test:t l[].n set value 8
data modify storage test:t h set from entity @s Health
data modify storage test:t h set from entity @s Nope
data get storage test:t
data remove storage test:t x.y
data remove storage test:t x.y
data remove storage test:t l[0]
data get storage test:t l
data remove storage test:t l[]
data get storage test:t
data merge storage test:t {a:}
data merge storage test:t [1]
""",
    "entity_data": """
summon cow 163 120 3 {NoAI:1b,Tags:[c]}
data get entity @e[tag=c,limit=1] Health
data get entity @e[tag=c,limit=1] Health 10
data get entity @e[tag=c] Tags
data merge entity @e[tag=c,limit=1] {Health:5f}
data merge entity @e[tag=c,limit=1] {Health:5f}
data modify entity @e[tag=c,limit=1] Health set value 7f
data modify entity @e[tag=c,limit=1] Tags append value "z"
data get entity @e[tag=c,limit=1] Tags
data remove entity @e[tag=c,limit=1] Tags[0]
data get entity @e[tag=z,limit=1] Tags
data remove entity @e[tag=z,limit=1] Nope
data merge entity @s {Health:5f}
data get entity @e[type=nothing]
data get entity @e
data get entity nobody
kill @e[tag=z]
""",
    "attributes": """
attribute @s max_health get
attribute @s max_health base get
attribute @s max_health base set 30
attribute @s max_health base get
attribute @s max_health base reset
attribute @s max_health base get
attribute @s armor get
attribute @s nonsense get
attribute @s follow_range get
attribute @s horse_jump_strength get
attribute @s max_health modifier add test:a 5 add_value
attribute @s max_health modifier add test:a 5 add_value
attribute @s max_health get
attribute @s max_health modifier value get test:a
attribute @s max_health modifier value get test:a 3
attribute @s max_health modifier value get test:b
attribute @s max_health modifier add test:b 0.5 add_multiplied_base
attribute @s max_health modifier add test:c 0.5 add_multiplied_total
attribute @s max_health get
attribute @s max_health modifier remove test:a
attribute @s max_health modifier remove test:a
attribute @s max_health modifier remove test:b
attribute @s max_health modifier remove test:c
attribute @e[type=nothing,limit=1] max_health get
summon marker 160 121 0 {Tags:[k]}
attribute @e[tag=k,limit=1] max_health get
kill @e[tag=k]
""",
    "effects_and_xp": """
effect give @s speed
effect give @s speed 10 1
effect give @s speed 5 0
effect give @s speed infinite
effect give @s nonsense
effect give @s speed 0
effect give @s speed 10 256
effect give @s speed 10 1 true
effect clear @s speed
effect clear @s speed
effect clear @s
effect give @s haste 10
effect clear
effect clear @s
effect give @e[type=nothing] speed
xp set @s 0 levels
xp set @s 0 points
xp add @s 5
xp add @s 3 levels
xp query @s points
xp query @s levels
xp set @s 5 points
xp set @s 5000 points
xp set @s 2 levels
xp add @s -1 levels
xp add @s -100 points
xp query @s levels
experience query @s points
xp set @s 0 levels
xp set @s -1 levels
xp add @a 1 points
xp set @s 0 points
""",
    "items": """
give @s stone
give @s stone 64
give @s stone 65
give @s stone 6401
give @s stone 0
give @s nonsense
give @s diamond_sword[damage=5]
give @s diamond_sword[damage=]
give @s diamond_sword[nonsense=5]
give @s diamond_sword[damage=5,damage=6]
give @s stick[custom_name="A"] 2
give @s stick[custom_name={text:"B",color:"red"}]
give @e[type=nothing] stone
clear @s
clear @s
clear @s stone
give @s dirt 5
clear @s dirt 2
clear @s dirt 0
clear @s #dirt
item replace entity @s hotbar.0 with stone 5
item replace entity @s hotbar.1 from entity @s hotbar.0
item replace entity @s hotbar.9 with stone
item replace entity @s armor.head with stone
item replace entity @s nonsense with stone
item replace entity @s weapon with stone
item replace entity @s horse.0 with stone
item replace entity @s hotbar.0 with stone 100
setblock 165 120 5 chest
item replace block 165 120 5 container.0 with stone 5
item replace block 165 120 5 container.26 with stone 5
item replace block 165 120 5 container.27 with stone 5
item replace block 166 120 5 container.0 with stone 5
item replace block 165 120 5 container.1 from block 165 120 5 container.0
item replace entity @s hotbar.2 from block 165 120 5 container.0
item replace entity @s hotbar.2 from block 165 120 5 container.99
data get block 165 120 5 Items
item modify entity @s hotbar.0 {"function":"set_count","count":3}
data get entity @s Inventory
item modify entity @s hotbar.0 {"function":"set_name","name":"N"}
item modify entity @s hotbar.0 nothing
enchant @s sharpness
item replace entity @s weapon.mainhand with diamond_sword
enchant @s sharpness 3
enchant @s sharpness 3
enchant @s smite 1
enchant @s sharpness 9
enchant @s nonsense
enchant @s efficiency
enchant @e[type=nothing] sharpness
clear @s
setblock 165 120 5 air
""",
    "blocks": """
execute in the_nether run forceload add 0 0
setblock 165 120 5 stone
setblock 165 120 5 stone
setblock 165 120 5 oak_stairs[facing=west]
setblock 165 120 5 oak_stairs[facing=up]
setblock 165 120 5 oak_stairs[nonsense=up]
setblock 165 120 5 oak_stairs[facing=west,facing=east]
setblock 165 120 5 oak_stairs[facing
setblock 165 120 5 nonsense
setblock 165 120 5 dirt keep
setblock 165 120 5 dirt destroy
setblock 165 120 5 dirt replace
setblock 165 400 5 dirt
setblock 165 -65 5 dirt
setblock 30000000 5 5 dirt
setblock 165 120 5 chest{Items:[{Slot:0b,id:stone,count:3}]}
data get block 165 120 5
setblock 165 120 5 chest{Items:[{Slot:0b,id:stone,count:3}]}
setblock 165 120 5 air
fill 164 120 4 166 122 6 stone
fill 164 120 4 166 122 6 stone
fill 164 120 4 166 122 6 dirt replace stone
fill 164 120 4 166 122 6 stone replace #sand
fill 164 120 4 166 122 6 oak_planks hollow
fill 164 120 4 166 122 6 stone outline
fill 164 120 4 166 122 6 glass keep
fill 164 120 4 166 122 6 air destroy
fill 164 120 4 166 122 6 stone strict
fill 164 120 4 166 122 6 air
fill 130 0 -20 190 100 40 stone
fill 164 120 4 166 400 6 stone
clone 160 119 0 162 119 2 164 120 4
clone 160 119 0 162 119 2 160 119 1
clone 160 119 0 162 119 2 160 119 1 replace force
clone 160 119 0 162 119 2 164 120 4 masked
clone 160 119 0 162 119 2 164 120 4 filtered dirt
clone 164 120 4 166 120 6 164 122 4 replace move
clone from the_nether 0 0 0 1 1 1 to overworld 164 120 4
execute in the_nether run forceload remove 0 0
clone 130 0 -20 190 100 40 164 120 4
fill 164 120 4 166 122 6 air
""",
    "entities": """
summon
summon nonsense
summon cow 163 120 3 {NoAI:1b,Tags:[c]}
summon cow 163 120 3 {NoAI:1b,Tags:[c],CustomName:"Bess"}
summon cow 163 120 3 {NoAI
summon player
summon cow 40000000 120 3
kill @e[tag=c]
kill @e[tag=c]
kill nobody
summon armor_stand 163 120 3 {Tags:[c]}
tp @e[tag=c] 164 120 4
tp @e[tag=c] @s
tp @e[tag=c] ~ ~ ~ 90 0
tp @e[tag=c] ~ ~ ~ facing 0 0 0
tp @e[tag=c] ~ ~ ~ facing entity @s
tp @e[tag=c] 40000000 0 0
tp @e[type=nothing] @s
tp nobody
tp 160.5 120 0.5
tp ~ ~
damage @e[tag=c,limit=1] 1
# wait
# wait
# wait
damage @s 1
damage @s 1 nonsense
# wait
# wait
# wait
damage @s 0
damage @e[type=nothing,limit=1] 1
# wait
# wait
# wait
damage @s 1 fall at 0 0 0
# wait
# wait
# wait
damage @s 0.5 arrow by @e[tag=c,limit=1]
gamemode creative
gamemode creative
gamemode survival @a
gamemode nonsense
gamemode survival nobody
kill @e[tag=c]
""",
    "world": """
time query daytime
time query gametime nonsense
time query day
time set day
time set noon
time set 5000
time set 1d
time set -5
time add 100
time add 1.5d
time set midnight
weather clear
weather rain 10
weather thunder 1d
weather nonsense
weather clear 0
weather clear
difficulty
difficulty hard
difficulty hard
difficulty nonsense
difficulty normal
gamerule
gamerule nonsense
gamerule doFireTick
gamerule doFireTick false
gamerule doFireTick true
gamerule randomTickSpeed 5
gamerule randomTickSpeed x
gamerule randomTickSpeed -5
gamerule randomTickSpeed 0
setworldspawn 0 -60 0 45
setworldspawn 0 -60 0
defaultgamemode creative
defaultgamemode survival
seed
version nonsense
""",
    "admin": """
op OracleA
op nobody_known_here
deop nobody_known_here
save-off
save-off
save-on
save-on
setidletimeout 0
banlist
banlist ips
banlist players
kick nobody
ban-ip nonsense
pardon-ip 1.2.3.4
pardon nobody_known_here
whitelist list
publish
datapack list
datapack list enabled
datapack enable nonsense
datapack disable nonsense
reload nonsense
stopsound @s
playsound nonsense master @s
""",
    "syntax": """
nonsense
minecraft:nonsense
kill @x
kill @e[
kill @e[nonsense=1]
kill @e[type=nonsense]
kill @e[limit=0]
kill @e[limit=x]
kill @e[distance=-1]
kill @e[distance=..x]
kill @e[sort=bad]
kill @e[level=5..1]
kill @e[type=cow,type=pig]
kill @e[name="a
kill @a[gamemode=nonsense]
kill @e[tag=c]extra
tp @s 1 2
tp @s 1 2 x
tp @s ^ ~ ^
tp @s 1 2 3 4
give
give @s
give @s stone x
give @s stone 1 2
effect
effect give
time
time set
gamerule doFireTick maybe
setblock 1 2 3
setblock 1.5 2 3 stone
fill 1 2 3 4 5 6
summon cow ~ ~
xp add @s
xp add @s x
xp
title @s
title @s nonsense
say
msg @s
team
team add
bossbar
bossbar add
data
data get
data get entity
data get entity @s Pos[
data merge entity @s {
advancement
advancement grant
recipe
recipe give
""",
    "waypoints_and_dialogs": """
waypoint list
waypoint modify @s color red
waypoint modify @s color hex 00ff7f
waypoint modify @s color hex 1ff7f
waypoint modify @s color nonsense
waypoint modify @s color reset
waypoint modify @s style set bowtie
waypoint modify @s style reset
summon marker 160 121 0 {Tags:[k]}
waypoint modify @e[tag=k,limit=1] style reset
waypoint modify @e[type=nothing,limit=1] style reset
waypoint
kill @e[tag=k]
dialog show @s server_links
dialog show @s nonsense
dialog show @s {type:"notice",title:"T"}
dialog show @s {type:"nonsense",title:"T"}
dialog clear @s
dialog clear nobody
""",
    "camera_and_tags": """
summon marker 160 121 0 {Tags:[k,z]}
tag @e[tag=k] add a
tag @e[tag=k] add a
tag @e[tag=k] list
tag @e[tag=k] remove z
tag @e[tag=k] remove z
tag @e[type=nothing] add a
tag @s list
execute store result score a nope run tag @e[tag=k] list
gamemode spectator
spectate @e[tag=k,limit=1]
tp @e[tag=k,limit=1] 162 122 2
# wait
data get entity @s Pos
gamemode survival
tp @s 160.5 120 0.5
# wait
data get entity @s Pos
rotate @s 45 10
data get entity @s Rotation
# wait
data get entity @s Rotation
rotate @s facing 160.5 121.62 5.5
data get entity @s Rotation
tp @s ~ ~ ~ facing 164 120 4
data get entity @s Rotation
tp @s ~ ~ ~ 0 0
kill @e[tag=k]
""",
    "help": """
minecraft:help give
minecraft:help execute
minecraft:help execute if
minecraft:help execute if block
minecraft:help execute run
minecraft:help execute as @s
minecraft:help xp
minecraft:help tp
minecraft:help tell
minecraft:help scoreboard
minecraft:help scoreboard players
minecraft:help scoreboard players set
minecraft:help team modify
minecraft:help data
minecraft:help data modify
minecraft:help worldborder
minecraft:help bossbar set
minecraft:help kill
minecraft:help seed
minecraft:help time
minecraft:help weather
minecraft:help gamerule
minecraft:help gamerule keepInventory
minecraft:help setblock
minecraft:help fill
minecraft:help fill 1 2 3 4 5 6 stone
minecraft:help loot
minecraft:help effect
minecraft:help advancement grant
minecraft:help locate
minecraft:help summon
minecraft:help nonsense
minecraft:help give x y z
""",
    "particle_options": """
particle dust
particle dust ~ ~ ~
particle dust{color:[1f,0f,0f]}
particle dust{scale:1f}
particle dust{color:[1f,0f,0f],scale:9f}
particle dust{color:[1f,0f],scale:1f}
particle dust{color:"red",scale:1f}
particle dust{color:16711680,scale:1f}
particle dust_color_transition
particle dust_color_transition{from_color:[1f,0f,0f],scale:1f}
particle block
particle block{block_state:"minecraft:stone"}
particle block{block_state:"minecraft:nonsense"}
particle block{block_state:{Name:"minecraft:stone"}}
particle block_marker
particle falling_dust
particle dust_pillar
particle block_crumble
particle item
particle item{item:"minecraft:stone"}
particle item{item:"minecraft:nonsense"}
particle item{item:{id:"minecraft:stone"}}
particle entity_effect
particle entity_effect{color:[1f,0f,0f,1f]}
particle tinted_leaves
particle sculk_charge
particle sculk_charge{roll:1f}
particle shriek
particle shriek{delay:5}
particle vibration
particle trail
particle flame{x:1}
particle nonsense{x:1}
particle dust{color:[1f,0f,0f],scale:1f} ~ ~1 ~ 0 0 0 0 1
""",
    "texts": r"""
scoreboard objectives add tx dummy
scoreboard objectives add ty dummy
scoreboard players set @s tx 7
scoreboard players set Bob tx -12
scoreboard players set #fake tx 5
data merge storage t:x {a:5,b:2.50d,c:"word",d:[1,2,3],e:{k:"v",n:1b},f:[{g:"one"},{g:"two"}],h:{text:"deep",color:"blue"},i:["x",{text:"y",bold:true}],l:[{text:"p",color:"red"},"q"],o:{selector:"@s"},z:100000000000L,y:0.1f,w:9s}
summon pig ~2 ~ ~ {Tags:[tx],NoAI:1b,CustomName:"Babe"}
summon cow ~4 ~ ~ {Tags:[tx],NoAI:1b,CustomName:{text:"Moo",color:"gold"}}
summon marker ~6 ~ ~ {Tags:[ma],data:{v:3}}
setblock ~1 ~3 ~ chest{Items:[{Slot:3b,id:"minecraft:stone",count:5}],CustomName:"Box"}
tellraw @s {"selector":"@s"}
tellraw @s {"selector":"OracleA","color":"red","bold":true}
tellraw @s {"selector":"@e[tag=tx,limit=1,sort=nearest]","color":"aqua","click_event":{"action":"run_command","command":"/help"}}
tellraw @s {"selector":"@e[tag=tx,sort=nearest]"}
tellraw @s {"selector":"@e[tag=tx,sort=nearest]","color":"green","separator":" | "}
tellraw @s {"selector":"@e[tag=tx,sort=nearest]","separator":{"text":"/","color":"red"},"extra":["!",{"selector":"@s"}]}
tellraw @s {"selector":"@e[tag=nobody]"}
tellraw @s {"selector":"Nobody"}
tellraw @s {"score":{"name":"@s","objective":"tx"}}
tellraw @s {"score":{"name":"*","objective":"tx"},"color":"yellow"}
tellraw @s {"score":{"name":"Bob","objective":"tx"}}
tellraw @s {"score":{"name":"#fake","objective":"tx"}}
tellraw @s {"score":{"name":"Bob","objective":"ty"}}
tellraw @s {"score":{"name":"Bob","objective":"nope"}}
tellraw @s {"score":{"name":"@e[tag=tx]","objective":"tx"}}
tellraw @s {"score":{"name":"@e[tag=nobody]","objective":"tx"}}
scoreboard players display numberformat Bob tx fixed {"text":"many","color":"red"}
scoreboard players display numberformat #fake tx styled {"color":"blue","bold":true}
tellraw @s {"score":{"name":"Bob","objective":"tx"}}
tellraw @s {"score":{"name":"Bob","objective":"tx"},"color":"green"}
tellraw @s {"score":{"name":"#fake","objective":"tx"}}
scoreboard objectives modify tx numberformat blank
tellraw @s ["<",{"score":{"name":"@s","objective":"tx"}},">"]
scoreboard objectives modify tx numberformat
tellraw @s {"storage":"t:x","nbt":"a"}
tellraw @s {"storage":"t:x","nbt":"b"}
tellraw @s {"storage":"t:x","nbt":"c","color":"red"}
tellraw @s {"storage":"t:x","nbt":"d"}
tellraw @s {"storage":"t:x","nbt":"d[]"}
tellraw @s {"storage":"t:x","nbt":"d[]","separator":"-"}
tellraw @s {"storage":"t:x","nbt":"d[]","separator":{"text":"-","color":"red"},"color":"green"}
tellraw @s {"storage":"t:x","nbt":"e"}
tellraw @s {"storage":"t:x","nbt":"f[].g"}
tellraw @s {"storage":"t:x","nbt":"h"}
tellraw @s {"storage":"t:x","nbt":"h","interpret":true}
tellraw @s {"storage":"t:x","nbt":"h","interpret":true,"color":"red"}
tellraw @s {"storage":"t:x","nbt":"i","interpret":true}
tellraw @s {"storage":"t:x","nbt":"i[]","interpret":true}
tellraw @s {"storage":"t:x","nbt":"i[]","interpret":true,"separator":{"text":"+","color":"red"}}
tellraw @s {"storage":"t:x","nbt":"l","interpret":true}
tellraw @s {"storage":"t:x","nbt":"o","interpret":true}
tellraw @s {"storage":"t:x","nbt":"a","interpret":true}
tellraw @s {"storage":"t:x","nbt":"z"}
tellraw @s {"storage":"t:x","nbt":"y"}
tellraw @s {"storage":"t:x","nbt":"w"}
tellraw @s {"storage":"t:x","nbt":"nope"}
tellraw @s {"storage":"t:none","nbt":"a"}
tellraw @s {"storage":"t:x","nbt":"a","source":"storage","type":"nbt"}
tellraw @s {"entity":"@e[tag=tx,sort=nearest]","nbt":"Tags"}
tellraw @s {"entity":"@e[tag=ma]","nbt":"data.v"}
tellraw @s {"entity":"@s","nbt":"SelectedItem.id"}
tellraw @s {"entity":"@e[tag=nobody]","nbt":"Tags"}
tellraw @s {"block":"~1 ~3 ~","nbt":"Items[0].id"}
tellraw @s {"block":"~1 ~4 ~","nbt":"Items[0].id"}
tellraw @s ["a ",{"selector":"@s"}," b ",{"score":{"name":"Bob","objective":"tx"}}]
tellraw @s [{"text":"red","color":"red"},{"selector":"@s"},"still"]
tellraw @s [{"text":"red","color":"red"},"still"]
tellraw @s {"translate":"commands.seed.success","with":[{"selector":"@s"},"x",{"storage":"t:x","nbt":"a"}]}
tellraw @s {"text":"hover","hover_event":{"action":"show_text","value":{"selector":"@s"}}}
tellraw @s {"text":"both","selector":"@s"}
tellraw @s {"type":"selector","text":"both","selector":"@s"}
execute as @e[tag=ma] run tellraw @a {"selector":"@s"}
title @s actionbar {"selector":"@s"}
title @s title {"score":{"name":"@e[tag=tx]","objective":"tx"}}
bossbar add t:b {"selector":"@s"}
bossbar list
bossbar remove t:b
team add tt {"score":{"name":"Bob","objective":"tx"}}
team modify tt prefix ["p",{"selector":"@s"}]
team modify tt suffix {"score":{"name":"*","objective":"tx"}}
team modify tt displayName {"storage":"t:x","nbt":"c"}
team join tt @s
tellraw @s {"selector":"@s"}
team list
team remove tt
team add tt {"score":{"name":"@e[tag=tx]","objective":"tx"}}
scoreboard players display numberformat Bob tx fixed {"selector":"@s"}
tellraw @s {"score":{"name":"Bob","objective":"tx"}}
scoreboard objectives modify ty displayname {"selector":"@s"}
scoreboard objectives list
setblock ~1 ~3 ~ air
scoreboard players reset *
scoreboard objectives remove tx
scoreboard objectives remove ty
""",
    "texts_kept": r"""
scoreboard objectives add tx dummy
scoreboard players set Bob tx -12
scoreboard players set OracleA tx 7
data merge storage t:x {a:5,c:"word",h:{text:"deep",color:"blue"},i:["x",{text:"y",bold:true}]}
summon pig ~2 ~ ~ {UUID:[I;0,0,0,71],Tags:[tx],NoAI:1b,CustomName:"Babe"}
summon cow ~4 ~ ~ {UUID:[I;0,0,0,72],Tags:[tx],NoAI:1b,CustomName:{text:"Moo",color:"gold"}}
setblock ~1 ~3 ~ oak_sign{front_text:{messages:[{selector:"@e[tag=tx,sort=nearest]"},{score:{name:"Bob",objective:"tx"},color:"red"},{storage:"t:x",nbt:"c"},"plain"]},back_text:{messages:[["a ",{selector:"@p"}],{selector:"@s"},{storage:"t:x",nbt:"h",interpret:true},{storage:"t:x",nbt:"i[]",interpret:true,separator:"/"}]}}
data get block ~1 ~3 ~ front_text.messages
tellraw @s {block:"~1 ~3 ~",nbt:"front_text.messages[]",interpret:true,separator:"|"}
tellraw @s {block:"~1 ~3 ~",nbt:"back_text.messages[]",interpret:true,separator:"|"}
data merge block ~1 ~3 ~ {front_text:{messages:[{score:{name:"@e[tag=tx]",objective:"tx"}},{score:{name:"*",objective:"tx"}},{translate:"a.b",with:[{selector:"@p"},"x"]},{text:"h",hover_event:{action:"show_text",value:{selector:"@p"}}}]}}
data get block ~1 ~3 ~ front_text.messages[0]
data get block ~1 ~3 ~ front_text.messages[2].with[0].text
data get block ~1 ~3 ~ front_text.messages[3].hover_event.value.text
data modify block ~1 ~3 ~ front_text.messages[0] set value {"block":"~1 ~3 ~","nbt":"is_waxed"}
data get block ~1 ~3 ~ front_text.messages[0]
data modify block ~1 ~3 ~ back_text.messages[1] set value {selector:"@e[tag=tx,limit=1,sort=furthest]",click_event:{action:"run_command",command:"/help"}}
data get block ~1 ~3 ~ back_text.messages[1]
scoreboard players set Bob tx 3
data get block ~1 ~3 ~ front_text.messages[1]
setblock ~1 ~3 ~ oak_hanging_sign{front_text:{messages:[{selector:"@p"},"","",""],filtered_messages:[{score:{name:"Bob",objective:"tx"}},"","",""]}}
data get block ~1 ~3 ~ front_text.messages
data get block ~1 ~3 ~ front_text.filtered_messages
clone ~1 ~3 ~ ~1 ~3 ~ ~1 ~4 ~
data get block ~1 ~4 ~ front_text.messages[0]
setblock ~1 ~4 ~ air
setblock ~1 ~3 ~ lectern[has_book=true]{Book:{id:"minecraft:written_book",count:1,components:{"minecraft:written_book_content":{title:"T",author:"A",pages:[{selector:"@p"}]}}}}
data get block ~1 ~3 ~ Book
setblock ~1 ~3 ~ air
summon text_display ~ ~3 ~ {UUID:[I;0,0,0,73],Tags:[td],CustomName:"Shown",text:{selector:"@s",color:"red"}}
data get entity @e[tag=td,limit=1] text
data merge entity @e[tag=td,limit=1] {text:["Top: ",{score:{name:"Bob",objective:"tx"}}]}
data get entity @e[tag=td,limit=1] text
data modify entity @e[tag=td,limit=1] text set value {selector:"@e[tag=tx,sort=nearest]"}
data get entity @e[tag=td,limit=1] text
data modify entity @e[tag=td,limit=1] text set value {selector:"@e[tag=td]"}
data get entity @e[tag=td,limit=1] text
data modify entity @e[tag=td,limit=1] text set value {score:{name:"@e[tag=tx]",objective:"tx"}}
data get entity @e[tag=td,limit=1] text
kill @e[tag=td]
summon text_display ~ ~3 ~ {Tags:[td],text:{score:{name:"@e[tag=tx]",objective:"tx"}}}
data get entity @e[tag=td,limit=1] text
summon cow ~4 ~ ~ {Tags:[own],NoAI:1b,UUID:[I;0,0,0,74],CustomName:{score:{name:"Bob",objective:"tx"}}}
data get entity @e[tag=own,limit=1] CustomName
item replace entity @s weapon with stone[custom_name={selector:"@s"},lore=[{selector:"@s"}]]
data get entity @s SelectedItem
item modify entity @s weapon {function:"set_name",name:{selector:"@s"}}
data get entity @s SelectedItem.components."minecraft:custom_name"
item modify entity @s weapon {function:"set_name",entity:"this",name:{selector:"@s"}}
data get entity @s SelectedItem.components."minecraft:custom_name"
item modify entity @s weapon {function:"set_name",entity:"this",target:"item_name",name:["n ",{score:{name:"*",objective:"tx"}}]}
data get entity @s SelectedItem.components."minecraft:item_name"
item modify entity @s weapon {function:"set_name",entity:"this",name:{score:{name:"@e[tag=tx]",objective:"tx"}}}
data get entity @s SelectedItem.components."minecraft:custom_name"
item modify entity @s weapon {function:"set_lore",entity:"this",mode:"replace_all",lore:[{storage:"t:x",nbt:"a"},{storage:"t:x",nbt:"h",interpret:true},"z"]}
data get entity @s SelectedItem.components."minecraft:lore"
item modify entity @s weapon {function:"set_lore",mode:"append",lore:[{storage:"t:x",nbt:"a"}]}
data get entity @s SelectedItem.components."minecraft:lore"
item modify entity @s weapon {function:"set_lore",entity:"this",mode:"insert",offset:1,lore:[{selector:"@e[tag=tx,sort=nearest]"}]}
tellraw @s {entity:"@s",nbt:"SelectedItem.components.\"minecraft:lore\"[]",interpret:true,separator:"|"}
item modify entity @s weapon {function:"set_lore",entity:"this",mode:"replace_section",offset:0,size:2,lore:["s"]}
data get entity @s SelectedItem.components."minecraft:lore"
item modify entity @s weapon {function:"set_lore",mode:"insert",offset:9,lore:["no"]}
data get entity @s SelectedItem.components."minecraft:lore"
execute as @e[type=pig,tag=tx] run item modify entity OracleA weapon {function:"set_name",entity:"this",name:{selector:"@s"}}
data get entity @s SelectedItem.components."minecraft:custom_name"
clear @s
scoreboard players reset *
scoreboard objectives remove tx
""",
}


def get_scenarios() -> list[Scenario]:
    return [make(k, [s for s in v.strip().split("\n") if s]) for k, v in SESSIONS.items()]
