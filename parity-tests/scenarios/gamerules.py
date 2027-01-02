"""Every game rule that no other scenario tries: what the game does with each of its values."""

from __future__ import annotations

import re
from typing import Any, Callable

from harness.dsl import Scenario, ScenarioContext


def _number(reply: Any) -> float:
    m = re.findall(r"-?\d+(?:\.\d+)?", str(reply))
    return float(m[-1]) if m else 0.0


def _count(ctx: ScenarioContext, who: str) -> int:
    got = str(ctx.ask(f"execute if entity {who}"))
    return int(_number(got)) if "pass" in got else 0


def _items(ctx: ScenarioContext) -> int:
    """How many items lie around, stacks counted in full."""
    said = str(ctx.ask("execute as @e[type=item] run data get entity @s Item.count"))
    return sum(int(n) for n in re.findall(r", (\d+)\)", said))


def _clear(ctx: ScenarioContext) -> None:
    """What dies leaves something behind, and slimes more slimes."""
    for _ in range(3):
        ctx.ask("kill @e[type=!player]")
        ctx.ticks(21)
    ctx.ask("kill @e[type=item]")


def _die(ctx: ScenarioContext) -> None:
    ctx.ask("kill OracleA")
    ctx.bot.drain_until(lambda c: c.health <= 0.0, timeout=3.0)
    ctx.respawn_if_dead()
    ctx.bot.drain(0.3)


def _health(ctx: ScenarioContext, who: str = "OracleA") -> float:
    got = str(ctx.ask(f"data get entity {who} Health"))
    m = re.search(r"(-?\d+(?:\.\d+)?)f", got)
    return float(m[1]) if m else 0.0


def _values(ctx: ScenarioContext) -> None:
    for line in ("spawnChunkRadius 33", "spawnChunkRadius -1", "spawnChunkRadius 32", "spawnChunkRadius 2", "randomTickSpeed -1", "randomTickSpeed 0",
                 "maxEntityCramming -5", "maxEntityCramming 24", "playersSleepingPercentage 101", "playersSleepingPercentage 100",
                 "minecartMaxSpeed", "keepInventory 1", "keepInventory TRUE", "spawnRadius 1.5", "keepinventory true"):
        ctx.record_check(line, ctx.ask(f"gamerule {line}"))


def _damage(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    ask("gamemode survival OracleA")
    for rule, kind in (("drowningDamage", "drown"), ("fallDamage", "fall"), ("fallDamage", "ender_pearl"), ("fireDamage", "lava"), ("fireDamage", "hot_floor"), ("freezeDamage", "freeze")):
        for on in ("false", "true"):
            ask(f"gamerule {rule} {on}")
            ask("effect give OracleA instant_health 1 5")
            ctx.ticks(25)
            ask(f"damage OracleA 4 minecraft:{kind}")
            ctx.record_check(f"{kind}_{on}", _health(ctx) < 20)


def _for_real(ctx: ScenarioContext) -> None:
    """The same rules with lava, water and powder snow instead of a command."""
    ask = ctx.ask
    ask("gamemode survival OracleA")
    x, y, z = ctx.abs_pos(0, 0, 0)
    for rule, what, ticks in (("fireDamage", "lava", 30), ("drowningDamage", "water", 360), ("freezeDamage", "powder_snow", 240)):
        ask(f"fill {x - 1} {y} {z - 1} {x + 1} {y + 3} {z + 1} stone")
        ask(f"fill {x} {y} {z} {x} {y + 2} {z} {what}")
        for on in ("false", "true"):
            ask(f"gamerule {rule} {on}")
            ask("effect give OracleA instant_health 1 5")
            ask(f"tp OracleA {x + 0.5} {y} {z + 0.5}")
            low = 20.0
            for _ in range(ticks // 15):
                ctx.ticks(15)
                low = min(low, _health(ctx))
                if low < 20:
                    break
            ctx.record_check(f"{what}_{on}", low < 20)
        ask("gamemode creative OracleA")
        ask(f"fill {x - 1} {y} {z - 1} {x + 1} {y + 3} {z + 1} air")
        ask("gamemode survival OracleA")
        ctx.respawn_if_dead()


def _drops(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    x, y, z = ctx.abs_pos(4, 0, 4)
    _clear(ctx)
    for on in ("false", "true"):
        ask(f"gamerule doMobLoot {on}")
        # Far enough away from the orbs.
        ask(f"tp OracleA {x - 12} {y} {z - 12}")
        ask(f"summon chicken {x} {y} {z} {{Tags:[t]}}")
        ask("damage @e[tag=t,limit=1] 100 minecraft:player_attack by OracleA")
        ctx.ticks(30)
        ctx.record_check(f"mob_{on}", [_count(ctx, "@e[type=item]") > 0, _count(ctx, "@e[type=experience_orb]") > 0])
        ask(f"tp OracleA {ctx.ox + 0.5} {y} {ctx.oz + 0.5}")
        ask("kill @e[type=!player]")
        ask(f"gamerule doTileDrops {on}")
        ask(f"setblock {x} {y} {z} oak_planks")
        ask(f"setblock {x} {y} {z} air destroy")
        ctx.record_check(f"tile_{on}", _items(ctx))
        ask("kill @e[type=item]")
        ask(f"setblock {x} {y - 1} {z} dirt")
        ask(f"setblock {x} {y} {z} sweet_berry_bush[age=3]")
        ctx.bot.send_place(x, y, z, 1)
        ctx.bot.drain(0.3)
        ctx.record_check(f"berries_{on}", _count(ctx, "@e[type=item]") > 0)
        ask(f"setblock {x} {y} {z} air")
        ask("kill @e[type=!player]")
        ask(f"gamerule doEntityDrops {on}")
        for kind in ("minecart", "oak_boat", "chest_minecart", "item_frame", "painting", "armor_stand"):
            more = ",Facing:1b" if kind == "item_frame" else ",facing:0b" if kind == "painting" else ""
            if kind == "painting":
                ask(f"setblock {x} {y} {z - 1} stone")
            ask(f"summon {kind} {x} {y} {z} {{Tags:[t]{more}}}")
            for _ in range(2):
                ask("damage @e[tag=t,limit=1] 100 minecraft:arrow")
            ctx.ticks(4)
            ctx.record_check(f"{kind}_{on}", [_count(ctx, "@e[tag=t]"), _items(ctx)])
            ask("kill @e[type=!player]")
        ask(f"setblock {x} {y} {z} torch")
        ask(f"setblock {x} {y + 3} {z} sand")
        ctx.ticks(30)
        ctx.record_check(f"sand_{on}", _items(ctx))
        ask("kill @e[type=!player]")


def _griefing(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    x, y, z = ctx.abs_pos(5, 0, 5)
    for on in ("false", "true"):
        ask(f"gamerule mobGriefing {on}")
        ask(f"fill {x - 2} {y} {z - 2} {x + 2} {y} {z + 2} dirt")
        ask(f"summon creeper {x} {y + 1} {z} {{ignited:1b,Fuse:5}}")
        ctx.ticks(20)
        ctx.record_check(f"creeper_{on}", _number(ask(f"fill {x - 2} {y} {z - 2} {x + 2} {y} {z + 2} air replace dirt")) == 25)
        ask("kill @e[type=!player]")
        ask(f"fill {x - 3} {y - 1} {z - 3} {x + 3} {y - 1} {z + 3} stone")
        ask(f"fillbiome {x - 4} {y - 4} {z - 4} {x + 4} {y + 4} {z + 4} snowy_plains")
        ask(f"summon snow_golem {x} {y} {z}")
        ctx.ticks(40)
        ctx.record_check(f"snow_golem_{on}", "fill.success" in str(ask(f"fill {x - 3} {y} {z - 3} {x + 3} {y} {z + 3} air replace snow")))
        ask("kill @e[type=!player]")
        ask("kill @e[type=item]")
        ask(f"summon zombie {x} {y} {z} {{CanPickUpLoot:1b,NoAI:0b,Silent:1b}}")
        ask(f'summon item {x} {y} {z} {{Item:{{id:"minecraft:diamond_sword",count:1}}}}')
        ctx.ticks(40)
        ctx.record_check(f"zombie_takes_{on}", _count(ctx, "@e[type=item]"))
        ask("kill @e[type=!player]")
        ask(f"setblock {x} {y - 1} {z} farmland")
        ask(f"summon cow {x + 0.5} {y + 5} {z + 0.5}")
        ctx.ticks(40)
        ctx.record_check(f"cow_tramples_{on}", ask(f"execute if block {x} {y - 1} {z} farmland"))
        ask("kill @e[type=!player]")
        ask(f"setblock {x} {y - 1} {z} stone")


def _explosions(ctx: ScenarioContext) -> None:
    """Without decay every block that is gone lies there as an item."""
    ask = ctx.ask
    ask("gamemode creative OracleA")
    x, y, z = ctx.abs_pos(0, 20, 0)
    for rule, boom in (("blockExplosionDropDecay", "end_crystal"), ("mobExplosionDropDecay", "creeper"), ("tntExplosionDropDecay", "tnt")):
        for on in ("false", "true"):
            ask(f"gamerule {rule} {on}")
            ask(f"fill {x - 6} {y - 6} {z - 6} {x + 6} {y + 6} {z + 6} dirt")
            ask(f"setblock {x} {y} {z} air")
            if boom == "creeper":
                ask(f"summon creeper {x + 0.5} {y} {z + 0.5} {{ignited:1b,Fuse:1,powered:1b}}")
            elif boom == "tnt":
                ask(f"summon tnt {x + 0.5} {y} {z + 0.5} {{fuse:1}}")
            else:
                ask(f"summon end_crystal {x + 0.5} {y} {z + 0.5} {{Tags:[t]}}")
                ask("damage @e[tag=t,limit=1] 1")
            ctx.ticks(6)
            ask("tick freeze")
            left = _number(re.sub(r"\D+", " ", str(ask(f"fill {x - 6} {y - 6} {z - 6} {x + 6} {y + 6} {z + 6} air replace dirt"))))
            gone, lie = 13 ** 3 - 1 - left, _items(ctx)
            ask("tick unfreeze")
            ctx.record_check(f"{boom}_{on}", "none" if gone < 20 else "all" if lie == gone else "few" if lie < gone * 0.7 else f"{lie} of {gone}")
            ask("kill @e[type=!player]")


def _tnt(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    x, y, z = ctx.abs_pos(4, 0, 4)
    for on in ("false", "true"):
        ask(f"gamerule tntExplodes {on}")
        ask(f"setblock {x} {y} {z} tnt")
        ask(f"setblock {x + 1} {y} {z} redstone_block")
        ctx.ticks(3)
        ctx.record_check(f"redstone_{on}", [_count(ctx, "@e[type=tnt]"), ask(f"execute if block {x} {y} {z} tnt")])
        ask("kill @e[type=tnt]")
        ask(f"fill {x} {y} {z} {x + 1} {y} {z} air")
        ask(f"summon tnt {x} {y} {z} {{fuse:2}}")
        ask(f"setblock {x + 1} {y} {z} dirt")
        ctx.ticks(8)
        ctx.record_check(f"lit_{on}", ask(f"execute if block {x + 1} {y} {z} dirt"))
        ask("kill @e[type=!player]")
        ask(f"fill {x - 4} {y - 1} {z - 4} {x + 4} {y - 1} {z + 4} stone")


def _growing(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    x, y, z = ctx.abs_pos(4, 0, 4)
    ask(f"fill {x} {y - 1} {z} {x + 3} {y - 1} {z + 3} farmland[moisture=7]")
    for speed in (0, 300):
        ask(f"fill {x} {y} {z} {x + 3} {y} {z + 3} wheat[age=0]")
        ask(f"gamerule randomTickSpeed {speed}")
        ctx.ticks(100)
        ctx.record_check(f"wheat_{speed}", _number(re.sub(r"\D+", " ", str(ask(f"fill {x} {y} {z} {x + 3} {y} {z + 3} air replace wheat[age=0]")))) == 16)
    ask("gamerule randomTickSpeed 3000")
    for on in ("false", "true"):
        ask(f"gamerule doVinesSpread {on}")
        ask(f"fill {x} {y} {z + 1} {x + 3} {y + 8} {z + 1} stone")
        ask(f"fill {x} {y} {z} {x + 3} {y + 8} {z} air")
        ask(f"setblock {x + 1} {y + 5} {z} vine[south=true]")
        ctx.ticks(200)
        got = _number(re.sub(r"\D+", " ", str(ask(f"fill {x - 2} {y} {z - 2} {x + 5} {y + 9} {z + 3} air replace vine"))))
        ctx.record_check(f"vines_{on}", got > 1)


def _fluids(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    x, y, z = ctx.abs_pos(4, 0, 4)
    for rule, what, ticks in (("waterSourceConversion", "water", 40), ("lavaSourceConversion", "lava", 120)):
        for on in ("false", "true"):
            ask(f"gamerule {rule} {on}")
            ask(f"fill {x - 1} {y} {z - 1} {x + 3} {y} {z + 1} stone")
            ask(f"setblock {x + 1} {y} {z} air")
            ask(f"setblock {x} {y} {z} {what}")
            ask(f"setblock {x + 2} {y} {z} {what}")
            ctx.ticks(ticks)
            ctx.record_check(f"{what}_{on}", ask(f"execute if block {x + 1} {y} {z} {what}[level=0]"))


def _fire(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    x, y, z = ctx.abs_pos(4, 0, 4)
    for on in ("false", "true"):
        ask(f"gamerule doFireTick {on}")
        ask(f"fill {x} {y} {z} {x + 3} {y} {z + 3} oak_planks")
        ask(f"fill {x} {y + 1} {z} {x + 3} {y + 1} {z + 3} fire[age=0]")
        ctx.ticks(300)
        ctx.record_check(on, _number(re.sub(r"\D+", " ", str(ask(f"fill {x} {y + 1} {z} {x + 3} {y + 1} {z + 3} air replace fire[age=0]")))) == 16)
        ask(f"fill {x - 2} {y} {z - 2} {x + 5} {y + 6} {z + 5} air")


def _snow(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    x, y, z = ctx.abs_pos(4, 0, 4)
    x, z = x // 16 * 16, z // 16 * 16
    ask(f"fill {x} {y - 1} {z} {x + 15} {y - 1} {z + 15} stone")
    ask(f"fillbiome {x} {y - 4} {z} {x + 15} {y + 8} {z + 15} snowy_plains")
    ask("gamerule randomTickSpeed 300")
    for most in (0, 1, 3):
        ask(f"gamerule snowAccumulationHeight {most}")
        ask("weather rain")
        ctx.ticks(500)
        seen = []
        for layers in range(1, 9):
            got = ask(f"fill {x} {y} {z} {x + 15} {y} {z + 15} air replace snow[layers={layers}]")
            if "fill.success" in str(got):
                seen.append(layers)
        ctx.record_check(f"most_{most}", max(seen, default=0))
    ask("weather clear")


def _clock(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    for on in ("false", "true"):
        ask(f"gamerule doDaylightCycle {on}")
        ask("time set 1000")
        ctx.ticks(40)
        ctx.record_check(f"sun_{on}", _number(ask("time query daytime")) >= 1040)
        ask(f"gamerule doWeatherCycle {on}")
        ask("weather rain 2s")
        ctx.ticks(130)
        # It gets stronger by 1 % per tick, and weaker again once it is over.
        ctx.record_check(f"rain_stops_{on}", ctx.bot.game_events.get(7, 0.0) < 0.5)
        ask("weather clear")


def _chat(ctx: ScenarioContext) -> None:
    ask, bot = ctx.ask, ctx.bot
    for on in ("false", "true"):
        ask(f"gamerule announceAdvancements {on}")
        ask("advancement revoke OracleA everything")
        start = len(bot.chat_log)
        ask("advancement grant OracleA only minecraft:story/mine_stone")
        ctx.record_check(f"advancement_{on}", any("chat.type.advancement" in x for x in bot.chat_log[start:]))
        ask(f"gamerule showDeathMessages {on}")
        start = len(bot.chat_log)
        _die(ctx)
        ctx.record_check(f"death_{on}", any("death.attack" in x for x in bot.chat_log[start:]))
        ask(f"gamerule sendCommandFeedback {on}")
        ctx.record_check(f"feedback_{on}", ask("time set 6000"))


def _limits(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    x, y, z = ctx.abs_pos(2, 0, 2)
    ask("gamerule commandModificationBlockLimit 10")
    ctx.record_check("fill", ask(f"fill {x} {y} {z} {x + 10} {y} {z} stone"))
    ctx.record_check("fill_ten", ask(f"fill {x} {y} {z} {x + 4} {y} {z + 1} stone"))
    ctx.record_check("clone", ask(f"clone {x} {y} {z} {x + 10} {y} {z} {x} {y + 3} {z}"))
    ctx.record_check("biome", ask(f"fillbiome {x} {y} {z} {x + 10} {y} {z} plains"))
    ask("gamerule commandModificationBlockLimit 32768")
    ask("scoreboard objectives add n dummy")
    ask("gamerule commandBlockOutput false")
    for i in range(1, 7):
        ask(f'setblock {x + i} {y + 5} {z} chain_command_block[facing=east]{{auto:1b,Command:"scoreboard players add c n 1"}}')
    for most in (3, 65536):
        ask(f"gamerule maxCommandChainLength {most}")
        ask("scoreboard players set c n 0")
        ask(f'setblock {x} {y + 5} {z} command_block[facing=east]{{Command:"scoreboard players add c n 1"}}')
        ask(f"setblock {x} {y + 6} {z} redstone_block")
        ctx.ticks(5)
        ctx.record_check(f"chain_{most}", ask("scoreboard players get c n"))
        ask(f"fill {x} {y + 5} {z} {x} {y + 6} {z} air")


def _crowds(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    x, y, z = ctx.abs_pos(5, 0, 5)
    ask(f"fill {x - 1} {y} {z - 1} {x + 1} {y + 4} {z + 1} glass")
    ask(f"fill {x} {y} {z} {x} {y + 3} {z} air")
    for most in (0, 5):
        ask(f"gamerule maxEntityCramming {most}")
        for _ in range(12):
            ask(f"summon pig {x + 0.5} {y} {z + 0.5}")
        ctx.ticks(300)
        ctx.record_check(f"{most}", _count(ctx, "@e[type=pig]") == 12)
        ask("kill @e[type=!player]")


def _arrows(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    x, y, z = ctx.abs_pos(5, 0, 5)
    for on in ("false", "true"):
        ask(f"gamerule projectilesCanBreakBlocks {on}")
        for block in ("decorated_pot", "chorus_flower"):
            ask(f"setblock {x} {y - 1} {z} end_stone")
            ask(f"setblock {x} {y} {z} {block}")
            ask(f"summon arrow {x + 0.5} {y + 3} {z + 0.5} {{Motion:[0.0,-2.0,0.0]}}")
            ctx.ticks(15)
            ctx.record_check(f"{block}_{on}", ask(f"execute if block {x} {y} {z} {block}"))
            ask("kill @e[type=!player]")
            ask(f"setblock {x} {y} {z} air")


def _moves(ctx: ScenarioContext) -> None:
    ask, bot = ctx.ask, ctx.bot
    ask("gamemode survival OracleA")
    x, y, z = ctx.abs_fpos(0.5, 60, 0.5)
    sent = {"walk": ("disablePlayerMovementCheck", 15.0), "glide": ("disableElytraMovementCheck", 25.0)}
    for name, (rule, far) in sent.items():
        for on in ("false", "true"):
            ask(f"gamerule {rule} {on}")
            ask("item replace entity OracleA armor.chest with air")
            bot.drain(0.3)
            ask(f"tp OracleA {x} {y} {z} 0 0")
            bot.drain(0.3)
            if name == "glide":
                ask("item replace entity OracleA armor.chest with elytra")
                for i in range(1, 6):
                    bot.send_move(x, y - 0.2 * i, z, 0.0, 0.0, False)
                    bot.drain(0.05)
                bot.send_player_command(6)
                bot.drain(0.2)
                ctx.record_check(f"glides_{on}", ask("data get entity OracleA FallFlying"))
            bot.send_move(x + far, y - 1.2, z, 0.0, 0.0, False)
            bot.drain(0.3)
            ctx.record_check(f"{name}_{on}", _number(str(ask("data get entity OracleA Pos[0]")).rstrip("d)]'")) > x + 5)
        ask(f"gamerule {rule} false")
    ask(f"tp OracleA {x} {y - 60} {z}")


def _spawn(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    x, y, z = ctx.abs_pos(0, 0, 0)
    ask(f"fill {x - 20} {y - 1} {z - 20} {x + 20} {y - 1} {z + 20} stone")
    ask(f"setworldspawn {x} {y} {z}")
    ask("gamemode survival OracleA")
    for radius in (0, 15):
        ask(f"gamerule spawnRadius {radius}")
        far = 0.0
        for _ in range(6):
            _die(ctx)
            far = max(far, abs(ctx.bot.x - x - 0.5), abs(ctx.bot.z - z - 0.5))
        ctx.record_check(f"{radius}", [far > 1, far < 15.5])


def _respawn(ctx: ScenarioContext) -> None:
    ask, bot = ctx.ask, ctx.bot
    for rule in ("doImmediateRespawn", "reducedDebugInfo", "doLimitedCrafting"):
        for on in ("true", "false"):
            bot.clear_capture()
            bot.game_events.clear()
            ask(f"gamerule {rule} {on}")
            told = {str(k): v for k, v in bot.game_events.items() if k in (11, 12)}
            ctx.record_check(f"{rule}_{on}", [told, [e["status"] for e in bot.events if e["type"] == "entity_event"]])
    for on in ("true", "false"):
        ask(f"gamerule keepInventory {on}")
        ask("gamemode survival OracleA")
        ask("clear OracleA")
        ask("give OracleA diamond 5")
        ask("experience set OracleA 7 levels")
        # The ones it loses stay up there.
        ask(f"tp OracleA {ctx.ox} {ctx.oy + 60} {ctx.oz}")
        bot.drain(0.3)
        _die(ctx)
        ctx.record_check(f"keeps_{on}", [ask("clear OracleA diamond 0"), ask("experience query OracleA levels")])
        ask("kill @e[type=!player]")


def _regeneration(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    ask("gamemode survival OracleA")
    for on in ("false", "true"):
        ask(f"gamerule naturalRegeneration {on}")
        ask("effect give OracleA instant_health 1 5")
        ask("effect give OracleA saturation 1 20")
        ctx.ticks(25)
        ask("damage OracleA 10")
        ctx.ticks(60)
        ctx.record_check(on, _health(ctx) > 10)


def _sleep(ctx: ScenarioContext) -> None:
    ask, bot = ctx.ask, ctx.bot
    x, y, z = ctx.abs_pos(1, 0, 1)
    ask("gamemode survival @a")
    ask("gamerule doDaylightCycle true")
    ask(f"setblock {x} {y} {z + 1} red_bed[part=head,facing=south]")
    ask(f"setblock {x} {y} {z} red_bed[part=foot,facing=south]")
    for share in (100, 50, 101):
        ask(f"gamerule playersSleepingPercentage {share}")
        ask("time set 15000")
        ask(f"tp OracleA {x + 1.5} {y} {z + 0.5}")
        bot.drain(0.5)
        bot.send_place(x, y, z, 1)
        ctx.ticks(130)
        ctx.record_check(f"{share}", _number(ask("time query daytime")) < 14000)
        bot.send_player_command(0)
        bot.drain(0.3)


def _anger(ctx: ScenarioContext) -> None:
    ask, bot, other = ctx.ask, ctx.bot, ctx.bot2
    x, y, z = ctx.abs_pos(0, 0, 0)
    ask("gamemode creative OracleA")
    ask("gamemode survival OracleB")
    ask("effect give OracleB resistance infinite 4")
    for on in ("false", "true"):
        ask(f"gamerule universalAnger {on}")
        ask(f"tp OracleA {x + 0.5} {y} {z + 0.5}")
        ask(f"tp OracleB {x + 3.5} {y} {z + 0.5}")
        ask(f"summon zombified_piglin {x + 0.5} {y} {z + 6.5} {{Tags:[t]}}")
        bot.drain(0.2)
        ask("damage @e[tag=t,limit=1] 1 minecraft:player_attack by OracleA")
        ctx.ticks(50)
        said = [str(ask(f"data get entity {who}")) for who in ("@e[tag=t,limit=1] AngryAt", "OracleB UUID")]
        ids = [re.findall(r"-?\d+", s.split("[I;")[-1]) for s in said]
        ctx.record_check(f"universal_{on}", ids[0] == ids[1])
        ask("kill @e[type=!player]")
    ask("gamemode survival OracleA")
    ask("gamerule universalAnger false")
    ask("gamemode creative OracleB")
    for on in ("false", "true"):
        ask(f"gamerule forgiveDeadPlayers {on}")
        ask(f"summon zombified_piglin {x + 0.5} {y} {z + 5.5} {{Tags:[t]}}")
        ask(f"tp OracleA {x + 0.5} {y} {z + 0.5}")
        bot.drain(0.3)
        ask("damage @e[tag=t,limit=1] 1 minecraft:player_attack by OracleA")
        ctx.ticks(10)
        ctx.record_check(f"angry_{on}", _number(ask("data get entity @e[tag=t,limit=1] AngerTime")) > 0)
        ask("kill OracleA")
        ctx.ticks(10)
        ctx.record_check(f"after_death_{on}", _number(ask("data get entity @e[tag=t,limit=1] AngerTime")) > 0)
        ctx.respawn_if_dead()
        ask("kill @e[type=!player]")


class _Heard:
    """Counts the packets of the locator bar."""

    def __init__(self) -> None:
        self.n = 0

    def add(self, pid: int, payload: bytes) -> None:
        self.n += pid == 0x83


def _bar(ctx: ScenarioContext) -> None:
    ask, bot = ctx.ask, ctx.bot
    ask("gamemode survival @a")
    ask("gamerule locatorBar true")
    for i, on in enumerate(("false", "true", "false")):
        bot.packet_tap = heard = _Heard()
        ask(f"gamerule locatorBar {on}")
        bot.drain(0.3)
        changed = heard.n > 0
        heard.n = 0
        ask(f"tp OracleB {ctx.ox + 30 + 5 * i} {ctx.oy} {ctx.oz + 30}")
        ctx.ticks(20)
        ctx.record_check(f"{i}_{on}", [changed, heard.n > 0])
    bot.packet_tap = None


def _warden(ctx: ScenarioContext) -> None:
    ask, bot = ctx.ask, ctx.bot
    ask("gamemode survival OracleA")
    x, y, z = ctx.abs_pos(3, 0, 3)
    for on in ("false", "true"):
        ask(f"gamerule doWardenSpawning {on}")
        ask(f"setblock {x} {y} {z} sculk_shrieker[can_summon=true]")
        ask(f"tp OracleA {x + 0.5} {y + 0.5} {z + 0.5}")
        bot.drain(0.3)
        bot.send_move(x + 0.5, y + 0.5, z + 0.5, 0.0, 0.0, True)
        ctx.ticks(110)
        ctx.record_check(on, "darkness" in str(ask("data get entity OracleA active_effects")))
        ask("effect clear OracleA")
        ask(f"setblock {x} {y} {z} air")


def _mobs_come(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    ask("gamemode creative OracleA")
    ask("time set 18000")
    # Down on the ground, where there is enough room.
    ask("tp OracleA 3000 -60 3000")
    ctx.bot.drain(1.5)
    for on in ("false", "true"):
        ask(f"gamerule doMobSpawning {on}")
        if on == "false":
            _clear(ctx)
        ctx.ticks(200)
        ctx.record_check(on, _count(ctx, "@e[type=!player,type=!item,type=!experience_orb]") > 0)
    ask("gamerule doMobSpawning false")
    ask("kill @e[type=!player]")


def get_scenarios() -> list[Scenario]:
    def make(name: str, run: Callable[[ScenarioContext], None], **kw: Any) -> Scenario:
        rules = {"doMobSpawning": "false", "doWeatherCycle": "false", "doDaylightCycle": "false"}
        return Scenario(id=f"gamerules_{name}", category="gamerules", description=f"Game rules: {name}", run_fn=run, use_tick_freeze=False, gamerules=rules, **kw)

    return [
        make("values", _values),
        make("damage", _damage),
        make("for_real", _for_real),
        make("drops", _drops),
        make("griefing", _griefing),
        make("explosions", _explosions),
        make("tnt", _tnt),
        make("growing", _growing),
        make("fluids", _fluids),
        make("fire", _fire),
        make("snow", _snow),
        make("clock", _clock),
        make("chat", _chat),
        make("limits", _limits),
        make("crowds", _crowds),
        make("arrows", _arrows),
        make("moves", _moves),
        make("spawn", _spawn),
        make("respawn", _respawn),
        make("regeneration", _regeneration),
        make("sleep", _sleep, needs_second_bot=True),
        make("anger", _anger, needs_second_bot=True),
        make("bar", _bar, needs_second_bot=True),
        make("warden", _warden),
        make("mobs_come", _mobs_come, difficulty="hard"),
    ]
