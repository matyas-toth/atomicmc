"""What commands answer: whole sessions of one command family, comparing every chat line."""

from __future__ import annotations

import json
import re

from harness.dsl import Scenario, ScenarioContext

SESSIONS: dict[str, str] = {
    "random": """
random reset * 5
random value 1..100 minecraft:test
random value 1..100 minecraft:test
random roll 1..100 minecraft:foo
random reset minecraft:test
random value 1..100 minecraft:test
random reset minecraft:test 7 false true
random value 1..1000000 minecraft:test
random value 5..5
random reset * 9 true false
random value 1..1000 minecraft:q
random reset * 0 true true
random value
""",
    "tag": """
tag @s list
tag @s add foo
tag @s add foo
tag @s add bar
tag @s list
tag @e[tag=foo] list
tag @s remove foo
tag @s remove foo
tag @s remove bar
tag @s list
tag
""",
    "spawnpoint": """
spawnpoint
spawnpoint @s 10 70 10
spawnpoint @s 10 70 10 90
spawnpoint @s ~ ~ ~ ~
spawnpoint @s 1.5 70 10
seed
list
""",
    "messages": """
me waves
msg OracleA hello there
tell OracleA hi
teammsg hi
tellraw @s "raw text"
tellraw @s {"text":"colored","color":"red"}
tellraw @s ["a",{"text":"b"},"c"]
tellraw @s {"translate":"item.minecraft.stick"}
say hello
""",
    "team": """
team list
team add red
team add red
team add blue "Blue Team"
team add green {"text":"Green","color":"green"}
team list
team join red
team join blue OracleA
team list blue
team list red
team modify blue color blue
team modify blue color blue
team modify blue color foo
team modify blue friendlyFire false
team modify blue friendlyFire false
team modify blue seeFriendlyInvisibles true
team modify blue seeFriendlyInvisibles false
team modify blue nametagVisibility never
team modify blue nametagVisibility never
team modify blue deathMessageVisibility hideForOtherTeams
team modify blue collisionRule pushOwnTeam
team modify blue prefix "[B] "
team modify blue suffix "!"
team modify blue displayName "BB"
team modify blue displayName "BB"
team join blue
tag @s add x
tag @s remove x
teammsg hello team
team leave OracleA
team empty blue
team join blue
team empty blue
team remove red
team remove nope
team remove blue
team remove green
team list
team
""",
    "bossbar": """
bossbar list
bossbar add foo "Foo Bar"
bossbar add foo "Foo Bar"
bossbar add test:bar {"text":"T"}
bossbar add zz "Z"
bossbar list
bossbar get foo max
bossbar get foo value
bossbar get foo visible
bossbar get foo players
bossbar set foo value 50
bossbar set foo value 50
bossbar set foo max 200
bossbar set foo color red
bossbar set foo color red
bossbar set foo style notched_10
bossbar set foo name "New"
bossbar set foo visible false
bossbar set foo visible false
bossbar set foo visible true
bossbar set foo players @s
bossbar set foo players @s
bossbar get foo players
bossbar set foo players
bossbar remove foo
bossbar remove foo
bossbar remove test:bar
bossbar remove zz
bossbar set
""",
    "worldborder": """
worldborder get
worldborder set 1000
worldborder set 1000
worldborder add 100
worldborder center 10 20
worldborder center 10 20
worldborder damage amount 1
worldborder damage amount 1
worldborder damage buffer 3
worldborder warning distance 10
worldborder warning distance 10
worldborder warning time 20
worldborder warning time 20
worldborder set 0.5
worldborder set 59999968
worldborder center 0 0
worldborder damage amount 0.2
worldborder damage buffer 5
worldborder warning distance 5
worldborder warning time 15
worldborder get
""",
    "title_and_sound": """
title @s title "Hello"
title @s subtitle {"text":"sub"}
title @s actionbar "bar"
title @s times 10 20 30
title @s times 1s 2s 3s
title @s clear
title @s reset
title @a title "x"
playsound entity.pig.ambient
playsound minecraft:entity.pig.ambient master @s
playsound entity.pig.ambient master @s ~ ~ ~ 1 1
playsound entity.pig.ambient master @s ~100 ~ ~ 1 1
playsound entity.pig.ambient master @s ~100 ~ ~ 1 1 0.5
playsound foo:bar block @s
stopsound @s
stopsound @s master
stopsound @s * entity.pig.ambient
stopsound @s block foo:bar
""",
    "particle": """
particle flame
particle minecraft:heart ~ ~1 ~ 0.5 0.5 0.5 0.1 5
particle dust{color:[1.0,0.0,0.0],scale:1.0} ~ ~ ~
particle block{block_state:"minecraft:stone"} ~ ~ ~ 0 0 0 0 1 force
particle nope
particle flame ~1000 ~ ~
""",
    "forceload": """
forceload query
forceload add ~ ~
forceload add ~ ~
forceload query
forceload query ~ ~
forceload add 0 0 40 40
forceload query
forceload add 0 0 1000 1000
forceload query 1000 1000
forceload remove ~ ~
forceload remove ~ ~
forceload remove all
forceload query
""",
    "rotate_and_ride": """
rotate @s 90 0
rotate @s ~10 ~
rotate @s facing 0 64 0
rotate @s facing entity @s
ride @s dismount
""",
    "trigger": """
scoreboard objectives add tr trigger
trigger tr
scoreboard players enable @s tr
scoreboard players enable @s tr
trigger tr
trigger tr add 5
scoreboard players enable @s tr
trigger tr add 5
scoreboard players enable @s tr
trigger tr set 42
scoreboard players get @s tr
scoreboard players enable @s nope
scoreboard objectives add du dummy
trigger du
scoreboard players enable @s du
scoreboard objectives remove tr
scoreboard objectives remove du
""",
    "whitelist": """
whitelist list
whitelist add OracleZ
whitelist add OracleZ
whitelist list
whitelist remove OracleZ
whitelist remove OracleZ
banlist
setidletimeout 5
setidletimeout 0
""",
    "locate_and_place": """
locate structure minecraft:nope
locate biome plains
locate biome desert
locate biome #minecraft:is_forest
locate biome nope
place feature oak ~3 ~ ~3
place feature nope ~ ~ ~
place template nope
place template minecraft:igloo/top ~3 ~2 ~-6
""",
    "block_data": """
setblock ~5 ~ ~5 chest{Items:[{Slot:3b,id:"minecraft:stone",count:5}],CustomName:"Box"}
data get block ~5 ~ ~5
setblock ~5 ~ ~5 chest[facing=west]{Items:[{Slot:3b,id:"minecraft:stone",count:5}]} destroy
setblock ~5 ~ ~5 air destroy
setblock ~5 ~ ~5 spawner{SpawnData:{entity:{id:"minecraft:pig"}}}
data get block ~5 ~ ~5 SpawnData
setblock ~5 ~ ~5 lectern[has_book=true]{Book:{id:"minecraft:writable_book",count:1}}
data get block ~5 ~ ~5 Book
setblock ~5 ~ ~5 jukebox
data get block ~5 ~ ~5
setblock ~5 ~ ~5 white_banner{patterns:[{pattern:"minecraft:cross",color:"red"}]}
data get block ~5 ~ ~5 patterns
setblock ~5 ~ ~5 player_head
data get block ~5 ~ ~5
setblock ~5 ~ ~5 furnace{Items:[{Slot:0b,id:"minecraft:iron_ore",count:3}],lit_time_remaining:100s,lit_total_time:200s}
data get block ~5 ~ ~5 lit_total_time
fill ~4 ~ ~4 ~5 ~ ~5 barrel{Items:[{Slot:0b,id:"minecraft:dirt",count:1}]}
data get block ~4 ~ ~4
setblock ~5 ~ ~5 air
""",
}


def make(name: str, lines: list[str]) -> Scenario:
    def run(ctx: ScenarioContext) -> None:
        ctx.ask("gamerule sendCommandFeedback true")
        # Scores outlive the objectives of earlier sessions.
        ctx.ask("scoreboard players reset *")
        ctx.ask("gamerule doMobSpawning false")
        for _ in range(3):  # slimes split, and what dies leaves things behind
            ctx.ask("kill @e[type=!player]")
        for i, line in enumerate(lines):
            if line == "# wait":
                ctx.bot.drain(0.3)
                continue
            start, seen = len(ctx.bot.chat_styles), len(ctx.bot.chat_log)
            reply = [re.sub(r"[0-9a-f]{8}-[0-9a-f-]{27}", "<uuid>", x) for x in ctx.ask(line)]
            if re.search(r"(^|run )(say|me|msg|tell|w|teammsg|tm) ", line):
                # What players say is passed on after the commands that came with it.
                ctx.bot.drain(0.3)
                reply += [x for x in ctx.bot.chat_log[seen:] if x.startswith("[") and x not in reply]
            look = [s for s in ctx.bot.chat_styles[start:] if s and "random.error" not in json.dumps(s)]
            # The count of sequences used before depends on what ran earlier on this server.
            if "reset *" in line:
                reply = [re.sub(r"\(\d+\)", "(n)", x) for x in reply]
            ctx.record_check(f"{i:02}_{line[:60]}", reply)
            if look:
                text = re.sub(r"[0-9a-f]{8}-[0-9a-f-]{27}", "<uuid>", json.dumps(look, ensure_ascii=False))
                text = re.sub(r'"uuid": \[[-\d, ]*\]', '"uuid": "<uuid>"', text)
                ctx.record_check(f"{i:02}_look", json.loads(text))

    return Scenario(id=f"cmd_output_{name}", category="command_output", description=f"Replies of /{name}", run_fn=run)


def get_scenarios() -> list[Scenario]:
    return [make(k, [s for s in v.strip().split("\n") if s]) for k, v in SESSIONS.items()]
