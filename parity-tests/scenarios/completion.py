"""What the server proposes while a command is being typed (`ServerboundCommandSuggestionPacket`)."""

from __future__ import annotations

import hashlib

from harness.dsl import Scenario, ScenarioContext
from harness.mc_protocol import SB_COMMAND_SUGGESTION, pack_str, pack_varint

ME = "OracleA"
SETUP = [
    f"op {ME}", "op OracleB", "random reset *",
    "scoreboard objectives add kills dummy", "scoreboard objectives add Alpha dummy", "scoreboard objectives add go trigger",
    "scoreboard objectives add minecraft.custom dummy", "scoreboard players set Fake kills 3", "scoreboard players set #hidden kills 4",
    f"scoreboard players enable {ME} go", "team add red", "team add bLue", "team add green_team", "bossbar add one \"One\"", "bossbar add foo:two \"Two\"",
    "data merge storage a:b {x:1}", "data merge storage mine {x:1}", f"tag {ME} add first", f"tag {ME} add second", "random reset my:sequence 5",
    f"attribute {ME} max_health modifier add my:more 2 add_value",
    "summon cow ~ ~ ~5 {NoAI:1b,Tags:[third]}",
]
# Commands of Bukkit, Spigot and Paper themselves, which the game does not know, and the profilers
# and tests of those who develop it, which look into its JVM.
EXTRA = {
    "debug", "jfr", "perf", "test",
    "?", "about", "help", "icanhasbukkit", "mspt", "paper", "pl", "plugins", "reload", "restart", "rl", "spark", "spigot", "timings", "tps", "ver", "version",
}
GROUPS: dict[str, str] = {
    "names": """
/
/g
/ga
/gamem
/gamemode
/gamemode c
/gamemode creative
/gamemode creative O
/gamemode creative @
/gamemode creative @a
/gamemode x
g
/minecraft:
/tp
/tp O
/tp @s ~
/w
/w O
/w OracleA hello @
/execute
/execute a
/execute as @s at @s run
/execute as @s at @s run g
/execute if
/execute if e
/execute store result score
/execute store result
/time
/time set
/time set d
/weather r
/difficulty
""",
    "selectors": """
/kill
/kill @
/kill @e
/kill @e[
/kill @e[t
/kill @e[type
/kill @e[type=
/kill @e[type=c
/kill @e[type=!
/kill @e[type=!c
/kill @e[type=#
/kill @e[type=!#a
/kill @e[type=cow
/kill @e[type=cow,
/kill @e[type=!cow,
/kill @e[type=!cow,type=
/kill @a[
/kill @a[gamemode=
/kill @a[gamemode=!
/kill @a[gamemode=s
/kill @a[gamemode=!survival,gamemode=
/kill @s[
/kill @p[sort=
/kill @p[sort=n
/kill @p[limit=1,
/kill @p[team=
/kill @p[name=Or
/kill @p[distance=..5
/kill @p[distance=..5]
/kill @x
/kill @s x
/kill Ora
/kill oracle
/kill Nobody
/kill @e[scores={
/kill @e[x=1,y=2,z=3,dx=4,dy=5,dz=6,
/op
/op O
/deop
/whitelist add
/pardon
/spectate @s
""",
    "places": """
/setblock
/setblock ~
/setblock ~ ~
/setblock 1
/setblock 1 2
/setblock ^
/setblock ^ ^
/setblock ~ ~ ~
/setblock ~ ~ ~ sto
/setblock ~ ~ ~ minecraft:sto
/setblock ~ ~ ~ stone_br
/setblock ~ ~ ~ foo:
/setblock ~ ~ ~ oak_stairs
/setblock ~ ~ ~ oak_stairs[
/setblock ~ ~ ~ oak_stairs[f
/setblock ~ ~ ~ oak_stairs[facing
/setblock ~ ~ ~ oak_stairs[facing=
/setblock ~ ~ ~ oak_stairs[facing=n
/setblock ~ ~ ~ oak_stairs[facing=north
/setblock ~ ~ ~ oak_stairs[facing=north,
/setblock ~ ~ ~ oak_stairs[facing=north]
/setblock ~ ~ ~ wheat[age=
/setblock ~ ~ ~ chest
/setblock ~ ~ ~ chest[facing=north]
/setblock ~ ~ ~ stone
/setblock ~ ~ ~ #
/setblock ~ ~ ~ chest{
/setblock ~ ~ ~ stone d
/fill ~ ~ ~ ~ ~ ~ air
/fill ~ ~ ~ ~ ~ ~ air replace #lo
/fill ~ ~ ~ ~ ~ ~ air replace #logs
/fill ~ ~ ~ ~ ~ ~ air replace #logs[
/fill ~ ~ ~ ~ ~ ~ air replace #logs[axis=
/fill ~ ~ ~ ~ ~ ~ air replace #logs[axis=x
/fill ~ ~ ~ ~ ~ ~ air replace #logs[axis=x,
/fill ~ ~ ~ ~ ~ ~ air replace #beds
/worldborder center
/worldborder center 5
/tp 1
/tp 1 2 3
/tp @s ^ ^
/forceload add
/forceload add ~
/tp @s 1 2 3 facing entity @s
/execute positioned over
/execute align
/execute in
/execute in the
/execute anchored
/place
/place feature
/place feature oa
/place structure
/place structure vill
/place jigsaw
/place jigsaw village/pl
/place template
/place template vill
/place template x ~ ~ ~
/locate
/locate structure
/locate structure #v
/locate biome
/locate biome #is_o
/locate poi
""",
    "things": """
/give @s
/give @s dia
/give @s diamond_sw
/give @s minecraft:diamond_sword
/give @s diamond_sword[
/give @s diamond_sword[da
/give @s diamond_sword[damage
/give @s diamond_sword[damage=
/give @s diamond_sword[damage=3
/give @s diamond_sword[damage=3,
/give @s diamond_sword[!
/give @s diamond_sword[!da
/give @s diamond_sword[damage=3]
/give @s diamond_sword x
/clear @s dia
/item replace entity @s
/item replace entity @s w
/item replace entity @s hotbar.
/item modify entity @s hotbar.1
/execute if items entity @s hotbar.
/summon
/summon co
/summon minecraft:co
/summon player
/summon light
/effect give @s
/effect give @s sp
/effect clear @s
/enchant @s
/enchant @s sh
/attribute @s
/attribute @s ma
/attribute @s max_health
/attribute @s max_health modifier remove
/attribute @s max_health modifier value get
/damage @s 1
/damage @s 1 fi
/particle
/particle fl
/particle dust
/playsound
/playsound entity.cow
/playsound entity.cow.hurt
/playsound entity.cow.hurt m
/stopsound @s
/stopsound @s *
/stopsound @s master entity.cow
/loot give @s
/loot give @s loot
/loot give @s loot blocks/oak_l
/loot spawn ~ ~ ~ kill
/recipe give @s
/recipe give @s oak_
/advancement grant @s
/advancement grant @s only
/advancement grant @s only story/
/advancement grant @s only story/lava_bucket
/advancement grant @s only husbandry/balanced_diet
/advancement grant @s only husbandry/balanced_diet ap
/fillbiome ~ ~ ~ ~ ~ ~
/fillbiome ~ ~ ~ ~ ~ ~ des
/fillbiome ~ ~ ~ ~ ~ ~ plains replace #is_n
/dialog show @s
/waypoint modify @s color
/rotate @s
""",
    "names_of_the_world": """
/scoreboard players
/scoreboard players set
/scoreboard players set F
/scoreboard players set #
/scoreboard players set *
/scoreboard players set * k
/scoreboard players set *
/scoreboard players set @s
/scoreboard players set @s k
/scoreboard players set @s a
/scoreboard players set @s c
/scoreboard players operation @s kills
/scoreboard players operation @s kills +
/scoreboard players operation @s kills += @s
/scoreboard players enable @s
/scoreboard players enable Fake
/scoreboard objectives add x
/scoreboard objectives add x d
/scoreboard objectives add x minecraft.custom:minecraft.ju
/scoreboard objectives add x teamkill
/scoreboard objectives setdisplay
/scoreboard objectives setdisplay sidebar.team.
/scoreboard objectives modify kills
/scoreboard objectives modify kills rendertype
/scoreboard objectives modify kills numberformat
/team join
/team join r
/team join red
/team leave
/team modify red
/team modify red color
/team modify red color d
/team modify red collisionRule
/team modify red friendlyFire
/tag @s
/tag @s add
/tag @s remove
/tag @s remove f
/bossbar set
/bossbar set f
/bossbar set one
/bossbar set one color
/bossbar get
/data get
/data get storage a
/data get storage m
/data get entity @s
/data modify storage mine x set from
/data modify storage mine x set from storage m
/datapack enable
/datapack disable
/datapack disable "f
/datapack disable v
/function
/function #
/schedule clear
/schedule function
/random value 1..5
/random reset
/random reset my
/trigger
/trigger g
/trigger go
/tick
/tick rate
/tick rate 2
/tick step
/tick step 5
/tick sprint
/gamerule
/gamerule keep
/gamerule keepInventory
/gamerule keepInventory f
/title @s title
/title @s times 5
/title @s times 5 5
/ride @s
/return
/setworldspawn ~ ~ ~
/worldborder damage
/list
/stop
""",
}


def _ask(lines: list[str]):
    def run(ctx: ScenarioContext) -> None:
        for s in SETUP:
            ctx.ask(s)
        ctx.ticks(2)
        ctx.bot.events.clear()
        # The blank at the end of a line is what is typed next; lines are asked for with and without it.
        asked = [x for line in lines for x in (line, line + " ")]
        for i, line in enumerate(asked):
            ctx.bot._send_packet(SB_COMMAND_SUGGESTION, pack_varint(i) + pack_str(line))
            if i % 20 == 19:
                ctx.bot.drain(0.05)
        ctx.ticks(8)
        got = {e["id"]: e for e in ctx.bot.events if e["type"] == "suggestions"}
        for i, line in enumerate(asked):
            e = got.get(i)
            if e is None:
                ctx.record_check(f"{line}|", None)
                continue
            commands = e["start"] <= 1 or line.strip().endswith("run")
            own = lambda t: t.removeprefix("minecraft:") in EXTRA or t.startswith(("bukkit:", "paper:", "spigot:"))
            e["list"] = [x for x in e["list"] if not commands or not own(x[0])]
            if not e["list"]:
                ctx.record_check(f"{line}|", None)
                continue
            texts = [t for t, _ in e["list"]]
            shown: list = texts
            if len(texts) > 24:
                digest = hashlib.sha1("\n".join(texts).encode()).hexdigest()[:12]
                shown = [*texts[:8], f"... {len(texts)} {digest}", *texts[-4:]]
            tips = [f"{t}: {tip}" for t, tip in e["list"] if tip][:8]
            ctx.record_check(f"{line}|", [e["start"], e["length"], shown, tips])
        ctx.ask("team remove red")
        for t in ("bLue", "green_team"):
            ctx.ask(f"team remove {t}")
        for o in ("kills", "Alpha", "go", "minecraft.custom"):
            ctx.ask(f"scoreboard objectives remove {o}")
        ctx.ask("bossbar remove one")
        ctx.ask("bossbar remove foo:two")
        for t in ("first", "second"):
            ctx.ask(f"tag {ME} remove {t}")
        ctx.ask(f"attribute {ME} max_health modifier remove my:more")

    return run


def get_scenarios() -> list[Scenario]:
    out = []
    for name, text in GROUPS.items():
        lines = [x for x in text.strip().split("\n") if x]
        out.append(Scenario(id=f"complete_{name}", category="completion", description=f"Completion of {name.replace('_', ' ')}", run_fn=_ask(lines), use_tick_freeze=False, meta={"lines": lines}))
    return out
