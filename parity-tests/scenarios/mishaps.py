"""What is shot, blown up, covered or turned into something else: crystals, death messages, hangings, mob data, owners."""

from __future__ import annotations

import re
from typing import Callable

from harness.dsl import Scenario, ScenarioContext
from scenarios.beasts import ME, one, yard

WHO = "[I;1,2,3,4]"
DATA = 'data:{foo:1,b:{c:"x"}}'


def _crystals(ctx: ScenarioContext) -> None:
    """Which projectiles blow up a crystal, and what is left of them."""
    y = yard(ctx, "obsidian")
    y.ask("gamerule mobGriefing false")
    for name, kind, nbt, crystal in (
        ("arrow", "arrow", "", ""),
        ("spectral", "spectral_arrow", "", ""),
        ("burning", "arrow", ",Fire:200s", ""),
        ("piercing", "arrow", ",PierceLevel:3b", ""),
        ("trident", "trident", "", ""),
        ("snowball", "snowball", "", ""),
        ("egg", "egg", "", ""),
        ("pearl", "ender_pearl", "", ""),
        ("bottle", "experience_bottle", "", ""),
        ("potion", "splash_potion", "", ""),
        ("wind", "wind_charge", "", ""),
        ("small_fireball", "small_fireball", "", ""),
        ("fireball", "fireball", "", ""),
        ("skull", "wither_skull", "", ""),
        ("breath", "dragon_fireball", "", ""),
        ("safe_arrow", "arrow", "", "Invulnerable:1b"),
        ("safe_snowball", "snowball", "", "Invulnerable:1b"),
    ):
        y.ask(f"summon end_crystal {y.rel(0.5, 0, 3.5)} {{{crystal}}}")
        y.ask(f"summon {kind} {y.rel(0.5, 1, -3.9)} {{Motion:[0.0,0.05,1.0]{nbt}}}")
        ctx.step_ticks(11)
        y.check(name, [y.count("end_crystal"), y.count(kind)])
        y.ask("kill @e[type=!player]")
        y.ask(f"fill {y.rel(-7, 0, -7)} {y.rel(7, 4, 7)} air")
        ctx.step_ticks(2)
    y.ask("summon end_crystal " + y.rel(0.5, 0, 3.5))
    ctx.step_ticks(1)
    y.check("fire", [y.ask(f"damage {one('end_crystal')} 5 {k}") for k in ("in_fire", "lava", "fireball")] + [y.count("end_crystal")])
    y.ask("gamerule mobGriefing true")


def _killers(ctx: ScenarioContext) -> None:
    """Death messages name a killer who is gone, and what was shot by nobody."""
    y = yard(ctx, "obsidian")
    y.ask("gamerule mobGriefing false")
    creeper = "ExplosionRadius:6b,Fuse:1s,ignited:1b,powered:1b"
    arrow = "summon arrow {} {{Motion:[0.0,0.0,2.0],damage:50.0{}}}"
    here, front = y.rel(0.5, 0, 1.5), y.rel(0.5, 1, -2.5)
    for name, lines in (
        ("creeper", [f"summon creeper {here} {{{creeper}}}"]),
        ("creeper_named", [f"summon creeper {here} {{{creeper},CustomName:'Bob'}}"]),
        ("creeper_armed", [f"summon creeper {here} {{{creeper},equipment:{{mainhand:{{id:stick,components:{{custom_name:'Zap'}}}}}}}}"]),
        ("arrow", [arrow.format(front, "")]),
        ("trident", [f"damage {ME} 18 generic", f"summon trident {front} {{Motion:[0.0,0.0,2.0],damage:50.0}}"]),
        ("shooter_gone", [f"summon skeleton {y.rel(5.5, 0, 5.5)} {{UUID:{WHO},NoAI:1b}}", "kill @e[type=skeleton]", arrow.format(front, f",Owner:{WHO}")]),
        ("tnt_minecart", [f"summon tnt_minecart {here} {{fuse:1}}"]),
    ):
        ctx.respawn_if_dead()
        ctx._heard()
        ctx.ask(f"gamemode survival {ME}")
        ctx.ask(f"tp {ME} {y.rel(0.5, 0, 0.5)} 0 0")
        ctx.ask(f"effect give {ME} instant_health 1 10")
        ctx.step_ticks(65)
        start = len(ctx.bot.chat_log)
        for line in lines[:-1]:
            # Until whoever was killed is gone, and hits count again
            ctx.ask(line)
            ctx.step_ticks(25)
        ctx.ask(lines[-1])
        ctx.step_ticks(8)
        ctx.bot.drain(0.2)
        y.check(name, [x for x in ctx.bot.chat_log[start:] if x.startswith("death.")])
        ctx.respawn_if_dead()
        ctx._heard()
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(2)
    y.ask("gamerule mobGriefing true")


def _hangings(ctx: ScenarioContext) -> None:
    """Paintings and frames need all of their place for themselves."""
    y = yard(ctx, "stone")
    y.ask(f"tp {ME} {y.rel(0.5, 0, -0.5)} 0 0")
    kebab = 'painting[painting/variant="minecraft:kebab"]'
    big = 'painting[painting/variant="minecraft:pointer"]'
    old = lambda kind, x, h: f'summon painting {y.rel(x, h, 2)} {{facing:2b,variant:"minecraft:{kind}"}}'
    wall = f"fill {y.rel(3, 0, -4)} {y.rel(3, 5, 3)} stone"
    # The wall is at z 3, and at x 3 where there is a corner. 2 is north, 4 is west, 1 is up.
    for name, before, item, at in (
        ("on_big", [old("pointer", 0, 1)], kebab, (-1, 1, 3, 2)),
        ("beside_big", [old("pointer", 0, 1)], kebab, (2, 1, 3, 2)),
        ("frame_on_big", [old("pointer", 0, 1)], "item_frame", (-1, 1, 3, 2)),
        ("frame_beside_big", [old("pointer", 0, 1)], "item_frame", (2, 1, 3, 2)),
        ("frame_on_small", [old("kebab", 0, 1)], "item_frame", (0, 1, 3, 2)),
        ("big_on_small", [old("kebab", 0, 1)], big, (1, 1, 3, 2)),
        ("big_alone", [], big, (0, 1, 3, 2)),
        ("corner", [wall, old("kebab", 2, 1)], kebab, (3, 1, 2, 4)),
        ("corner_frame", [wall, old("kebab", 2, 1)], "item_frame", (3, 1, 2, 4)),
        ("corner_frames", [wall, f"summon item_frame {y.rel(2, 1, 2)} {{Facing:2b}}"], "item_frame", (3, 1, 2, 4)),
        ("floor_and_wall", [f"summon item_frame {y.rel(0, 0, 2)} {{Facing:2b}}"], "item_frame", (0, -1, 2, 1)),
        ("behind_block", [f"setblock {y.rel(0, 1, 2)} stone"], "item_frame", (0, 1, 3, 2)),
    ):
        y.ask(f"fill {y.rel(-7, 0, -7)} {y.rel(7, 5, 7)} air")
        y.ask(f"fill {y.rel(-7, 0, 3)} {y.rel(7, 5, 3)} stone")
        for line in before:
            y.ask(line)
        y.ask(f"item replace entity {ME} weapon.mainhand with {item}")
        ctx.step_ticks(2)
        x, h, z, face = at
        ctx.bot.send_place(ctx.ox + x, ctx.oy + h, ctx.oz + z, face)
        ctx.bot.drain(0.1)
        ctx.step_ticks(1)
        now = [y.count("painting"), y.count("item_frame")]
        ctx.step_ticks(105)
        y.check(name, [now, y.count("painting"), y.count("item_frame")])
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(2)


def _data(ctx: ScenarioContext) -> None:
    """Data of their own stays with mobs that turn into others."""
    y = yard(ctx, "stone")
    at = y.rel(0.5, 0, 0.5)
    bolt = f"summon lightning_bolt {at}"
    for name, old, nbt, then, new, ticks in (
        ("slime", "slime", "Size:1", "kill @e[type=slime]", "slime", 30),
        ("pig", "pig", "NoAI:1b", bolt, "zombified_piglin", 4),
        ("villager", "villager", "NoAI:1b", bolt, "witch", 4),
        ("cured", "zombie_villager", "ConversionTime:3", "", "villager", 12),
        ("hoglin", "hoglin", "TimeInOverworld:299", "", "zoglin", 6),
        ("tadpole", "tadpole", "Age:23995", "", "frog", 10),
    ):
        y.ask(f"summon {old} {at} {{{nbt},{DATA}}}")
        if then:
            ctx.step_ticks(2)
            y.ask(then)
        ctx.step_ticks(ticks)
        said = y.ask(f"execute as @e[type={new}] run data get entity @s data")
        y.check(name, sorted(set(said)))
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(22)
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(22)


def _owner(ctx: ScenarioContext) -> None:
    """A pearl still knows who threw it after a command changed it."""
    y = yard(ctx, "stone")
    for name, change in (("plain", ""), ("tags", '{Tags:["x"]}'), ("gravity", "{NoGravity:0b}")):
        y.ask(f"tp {ME} {y.rel(0.5, 0, -6.5)} 0 0")
        y.ask(f"item replace entity {ME} weapon.mainhand with ender_pearl")
        ctx.step_ticks(25)
        ctx.bot.send_use_item(0, 0, 0)
        ctx.bot.drain(0.1)
        ctx.step_ticks(1)
        if change:
            y.ask(f"data merge entity {one('ender_pearl')} {change}")
        same = y.get("Owner", one("ender_pearl")).split("[")[-1] == y.get("UUID", ME).split("[")[-1]
        ctx.step_ticks(30)
        y.check(name, [same, y.count("ender_pearl"), y.count("player", f",x={ctx.ox},y={ctx.oy},z={ctx.oz - 7},distance=..4")])


def _tenths(said: str) -> list[float]:
    return [round(float(v), 1) + 0.0 for v in re.findall(r"(-?\d+(?:\.\d+)?(?:E-?\d+)?)d", said)]


def _targets(ctx: ScenarioContext) -> None:
    """What does not live is in the way of projectiles, too."""
    y = yard(ctx, "obsidian")
    y.ask("gamerule mobGriefing false")
    wall = f"fill {y.rel(-1, 0, 4)} {y.rel(1, 3, 4)} obsidian"
    still = "NoGravity:1b,Motion:[0.0,0.0,0.0]"
    shots = (
        ("arrow", "arrow", ""),
        ("piercing", "arrow", ",PierceLevel:3b"),
        ("trident", "trident", ""),
        ("snowball", "snowball", ""),
        ("small_fireball", "small_fireball", ""),
        ("wind", "wind_charge", ""),
    )
    for name, kind, at, nbt in (
        ("painting", "painting", (0, 1, 3), 'facing:2b,variant:"minecraft:kebab"'),
        ("frame", "item_frame", (0, 1, 3), "Facing:2b"),
        ("full_frame", "glow_item_frame", (0, 1, 3), "Facing:2b,Item:{id:stick}"),
        ("fixed_frame", "item_frame", (0, 1, 3), "Facing:2b,Fixed:1b"),
        ("safe_painting", "painting", (0, 1, 3), 'facing:2b,variant:"minecraft:kebab",Invulnerable:1b'),
        ("tnt", "tnt", (0.5, 1, 3), f"fuse:200,{still}"),
        ("falling_block", "falling_block", (0.5, 1, 3), f"BlockState:{{Name:sand}},Time:1,{still}"),
        ("bullet", "shulker_bullet", (0.5, 1.2, 3), still),
        ("fireball", "fireball", (0.5, 1, 3), f"{still},acceleration_power:0.0d"),
        ("wind_charge", "breeze_wind_charge", (0.5, 1.2, 3), f"{still},acceleration_power:0.0d"),
        ("interaction", "interaction", (0.5, 1, 3), "width:1f,height:1f"),
        ("marker", "marker", (0.5, 1, 3), ""),
        ("display", "block_display", (0.5, 1, 3), "block_state:{Name:stone}"),
        ("boat", "oak_boat", (0.5, 1, 3), "NoGravity:1b"),
    ):
        for how, shot, more in shots:
            y.ask(wall)
            y.ask(f"summon {kind} {y.rel(*at)} {{Tags:[t],{nbt}}}")
            y.ask(f"summon {shot} {y.rel(0.5, 1.4, -2.9)} {{Tags:[s],NoGravity:1b,Motion:[0.0,0.0,1.0]{more}}}")
            ctx.step_ticks(9)
            y.check(f"{name}_{how}", [y.count(kind, ",tag=t"), y.count(shot, ",tag=s"), y.count("item")])
            y.ask("kill @e[type=!player]")
            ctx.step_ticks(1)
            y.ask("kill @e[type=!player]")
            y.ask(f"fill {y.rel(-7, 0, -7)} {y.rel(7, 4, 7)} air")
            ctx.step_ticks(1)
    # A fireball flies on where the shooter looks.
    me = ",".join(re.findall(r"-?\d+", y.get("UUID", ME).split("[I;")[-1])[:4])
    y.ask(f"tp {ME} {y.rel(-6.5, 0, -6.5)} -90 0")
    for name, owner in (("redirected", f",Owner:[I;{me}]"), ("nudged", "")):
        y.ask(f"summon fireball {y.rel(0.5, 1, 3)} {{Tags:[t],{still},acceleration_power:0.0d}}")
        y.ask(f"summon arrow {y.rel(0.5, 1.4, -2.9)} {{Tags:[s],NoGravity:1b,Motion:[0.0,0.0,1.0]{owner}}}")
        ctx.step_ticks(7)
        y.check(name, [_tenths(y.get(k, "@e[tag=t,limit=1]")) for k in ("Motion", "acceleration_power")] + ["Owner" in y.get("", "@e[tag=t,limit=1]")])
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(2)
    y.ask("gamerule mobGriefing true")


SAFE = "{id:resistance,duration:400,amplifier:4b},{id:fire_resistance,duration:400}"


def _turning(ctx: ScenarioContext) -> None:
    """A mob that becomes another one keeps its effects, its team, its rider and its seat."""
    y = yard(ctx)
    at = y.rel(0.5, 0, 0.5)
    bolt = f"summon lightning_bolt {at}"
    fx = f"active_effects:[{{id:glowing,duration:500}},{{id:speed,duration:-1,amplifier:1b}}]"
    y.ask("team add t")
    # The bolts would burn the boats.
    y.ask("gamerule doFireTick false")
    for name, old, nbt, then, new, ticks in (
        ("pig", "pig", "NoAI:1b,equipment:{saddle:{id:saddle}}", bolt, "zombified_piglin", 4),
        ("piglet", "pig", "NoAI:1b,Age:-400", bolt, "zombified_piglin", 4),
        ("villager", "villager", "NoAI:1b", bolt, "witch", 4),
        ("child", "villager", "NoAI:1b,Age:-400", bolt, "witch", 4),
        ("cured", "zombie_villager", "ConversionTime:3", "", "villager", 12),
        ("hoglin", "hoglin", "TimeInOverworld:299", "", "zoglin", 6),
        ("tadpole", "tadpole", "Age:23995", "", "frog", 10),
        ("zombie", "zombie", "DrownedConversionTime:3,equipment:{head:{id:stone}}", "", "drowned", 6),
        ("husk", "husk", "DrownedConversionTime:3,equipment:{head:{id:stone}},drop_chances:{head:0.5f}", "", "zombie", 6),
        ("small_husk", "husk", "DrownedConversionTime:3,IsBaby:1b,CanPickUpLoot:1b", "", "zombie", 6),
    ):
        for how in ("alone", "ridden", "riding"):
            own = f"Tags:[m],{fx},{nbt}"
            rider = f"{{id:cow,Tags:[r],NoAI:1b,active_effects:[{SAFE}]}}"
            if how == "riding":
                y.ask(f"summon oak_boat {at} {{Tags:[v],Invulnerable:1b,Passengers:[{{id:{old},{own}}}]}}")
            else:
                y.ask(f"summon {old} {at} {{{own}{',Passengers:[' + rider + ']' if how == 'ridden' else ''}}}")
            y.ask("team join t @e[tag=m]")
            if then:
                ctx.step_ticks(2)
                y.ask(then)
            ctx.step_ticks(ticks)
            sel = one(new)
            out = [y.count(old), y.count(new), y.count(new, ",tag=m,team=t")]
            if how == "alone":
                out.append(sorted(re.findall(r'id: "minecraft:(\w+)"', y.get("active_effects", sel))))
                out += [y.get(k, sel).split(": ", 1)[-1] for k in ("equipment", "drop_chances", "IsBaby", "Age", "CanPickUpLoot")]
            elif how == "ridden":
                out.append(len([x for x in y.ask(f"execute as @e[tag=r] on vehicle if entity @s[type={new}]") if "pass" in x]))
            else:
                out.append(len([x for x in y.ask(f"execute as @e[type={new}] on vehicle if entity @s[type=oak_boat]") if "pass" in x]))
            y.check(f"{name}_{how}", out)
            for _ in range(2):
                y.ask("kill @e[type=!player]")
                ctx.step_ticks(22)
    y.ask("gamerule doFireTick true")
    y.ask("team remove t")


def _merged(ctx: ScenarioContext) -> None:
    """Changing the data of a vehicle does nothing to who sits in it."""
    y = yard(ctx, "stone")
    for kind in ("oak_boat", "minecart", "pig"):
        y.ask(f"summon {kind} {y.rel(0.5, 0, 0.5)} {{Tags:[v],NoAI:1b,Passengers:[{{id:cow,Tags:[r],NoAI:1b}}]}}")
        ctx.step_ticks(2)
        out = []
        for change in ("{Invulnerable:1b}", "{Invulnerable:0b}", "{Passengers:[{id:sheep}]}", "{Passengers:[]}"):
            y.ask(f"data merge entity @e[tag=v,limit=1] {change}")
            ctx.step_ticks(2)
            on = [x for x in y.ask("execute as @e[tag=r] on vehicle if entity @s[tag=v]") if "pass" in x]
            out.append([y.count("cow"), y.count("sheep"), y.count(kind), len(on)])
        y.check(kind, out)
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(22)


def _soaked(ctx: ScenarioContext) -> None:
    """Zombies and husks turn under water, skeletons in powder snow."""
    y = yard(ctx, "stone")
    homes = (("zombie", -4, "water", "drowned"), ("husk", 0, "water", "zombie"), ("skeleton", 4, "powder_snow", "stray"))
    for kind, x, block, _ in homes:
        y.ask(f"fill {y.rel(x - 1, 0, -1)} {y.rel(x + 1, 3, 1)} glass")
        y.ask(f"fill {y.rel(x, 0, 0)} {y.rel(x, 3, 0)} {block}")
        y.ask(f"summon {kind} {y.rel(x + 0.5, 0, 0.5)} {{Tags:[m],PersistenceRequired:1b}}")
    # One that does not think does not turn either.
    y.ask(f"fill {y.rel(-5, 0, 3)} {y.rel(-3, 3, 5)} glass")
    y.ask(f"fill {y.rel(-4, 0, 4)} {y.rel(-4, 3, 4)} water")
    y.ask(f"summon zombie {y.rel(-3.5, 0, 4.5)} {{Tags:[still],NoAI:1b}}")
    times = lambda: [
        y.get("InWaterTime", "@e[type=zombie,tag=m,limit=1]").split(": ")[-1],
        y.get("InWaterTime", one("husk")).split(": ")[-1],
        *(y.get("DrownedConversionTime", s).split(": ")[-1] for s in ("@e[type=zombie,tag=m,limit=1]", one("husk"))),
        y.get("StrayConversionTime", one("skeleton")).split(": ")[-1],
    ]
    spent = 0
    for until in (100, 138, 139, 140, 141, 142, 143, 439, 440, 441, 442, 443, 444, 598, 599, 600, 601, 602, 603):
        ctx.step_ticks(until - spent)
        spent = until
        y.check(f"at_{until}", times() + [y.count("stray")])
    for until in (898, 899, 900, 901, 902, 903, 904):
        ctx.step_ticks(until - spent)
        spent = until
        y.check(f"at_{until}", [y.count("drowned"), y.count("zombie", ",tag=m"), y.count("husk")])
    y.check("still", [y.count("zombie", ",tag=still"), y.get("InWaterTime", "@e[tag=still,limit=1]").split(": ")[-1]])
    # Out of it, they start over.
    y.ask("kill @e[type=!player]")
    ctx.step_ticks(22)
    y.ask(f"summon husk {y.rel(0.5, 0, 0.5)} {{Tags:[m]}}")
    ctx.step_ticks(50)
    wet = times()[1]
    y.ask(f"fill {y.rel(0, 0, 0)} {y.rel(0, 3, 0)} air")
    ctx.step_ticks(5)
    y.check("dried", [wet, times()[1]])
    y.ask(f"fill {y.rel(0, 0, 0)} {y.rel(0, 3, 0)} water")
    ctx.step_ticks(20)
    y.check("wet_again", times()[1])


def _loyalty(ctx: ScenarioContext) -> None:
    """A trident with Loyalty finds its owner after a restart, and waits for one who is away."""
    y = yard(ctx, "stone")
    me = re.findall(r"-?\d+", y.get("UUID", ME).split("[I;")[-1])[:4]
    item = "item:{id:trident,count:1,components:{enchantments:{loyalty:3}}},pickup:1b"
    for name, more in (("old", "life:1199s"), ("plain", "life:1199s,item:{id:trident,count:1}"), ("gift", "life:1199s,pickup:0b")):
        y.ask(f"setblock {y.rel(0, 0, 0)} stone")
        nbt = {k: v for k, v in (("item", "{id:trident,count:1,components:{enchantments:{loyalty:3}}}"), ("pickup", "1b"))}
        for part in more.split(",", 1) if "item" in more else more.split(","):
            k, v = part.split(":", 1)
            nbt[k] = v
        y.ask(f"summon trident {y.rel(0.5, 1.2, 0.5)} {{Owner:{WHO},Motion:[0.0,-0.5,0.0],{','.join(f'{k}:{v}' for k, v in nbt.items())}}}")
        ctx.step_ticks(20)
        y.check(name, y.count("trident"))
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(2)
    y.ask(f"tp {ME} {y.rel(0.5, 0, 0.5)} 0 0")
    y.ask(f"summon trident {y.rel(4.5, 3, 4.5)} {{Owner:[I;{','.join(me)}],{item},Motion:[0.0,0.5,0.0]}}")
    ctx.step_ticks(3)
    ctx.restart_and_reconnect()
    ctx.step_ticks(80)
    y.check("returned", [y.count("trident"), len(y.ask(f"clear {ME} trident 0"))])
    y.check("has_it", "trident" in y.get("Inventory", ME))


def get_scenarios() -> list[Scenario]:
    def make(name: str, run: Callable[[ScenarioContext], None], fresh: bool = False) -> Scenario:
        return Scenario(id=f"mishaps_{name}", category="mishaps", description=f"Mishaps: {name}", run_fn=run, needs_fresh_server=fresh)

    return [
        make("crystals", _crystals),
        make("killers", _killers),
        make("hangings", _hangings),
        make("data", _data),
        make("owner", _owner),
        make("targets", _targets),
        make("turning", _turning),
        make("merged", _merged),
        make("soaked", _soaked),
        make("loyalty", _loyalty, fresh=True),
    ]
