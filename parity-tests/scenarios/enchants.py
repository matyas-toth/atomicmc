"""Enchantments at work: on armor, weapons and boots, in the hands of players and mobs; and what
single kinds of mobs do when they bite."""

from __future__ import annotations

import re
from typing import Callable

from harness.dsl import Scenario, ScenarioContext
from scenarios.beasts import ME, sounds, told, yard
from scenarios.villagers import Yard

T = "@e[tag=t,limit=1]"
U = "@e[tag=u,limit=1]"
TOUGH = "PersistenceRequired:1b,attributes:[{id:max_health,base:900d}],Health:900f"


def _step(ctx: ScenarioContext, x: float, y: float, z: float, on_ground: bool) -> None:
    ctx.bot.send_move(x, y, z, on_ground=on_ground)


def _hp(y: Yard, who: str) -> float:
    l = re.findall(r"([\d.]+)f", y.get("Health", who))
    return float(l[-1]) if l else 0.0


def _worn(y: Yard, path: str, who: str) -> int:
    l = re.findall(r"has the following entity data: (\d+)|, (\d+)\)", y.get(path + '.components."minecraft:damage"', who))
    return int(next((a or b for a, b in l[-1:]), 0)) if l else 0


def _thorns_mob(ctx: ScenarioContext) -> None:
    """Somebody in thorns is hit by a mob, by an arrow and by magic."""
    y = yard(ctx, "stone")
    gear = "equipment:{chest:{id:diamond_chestplate,components:{enchantments:{thorns:7}}}}"
    y.ask(f"summon husk {y.rel(0.5, 0, 0.5)} {{NoAI:1b,Tags:[t],{gear},{TOUGH}}}")
    y.ask(f"summon iron_golem {y.rel(2.5, 0, 0.5)} {{Tags:[u]}}")
    y.check("pays", y.until(lambda: _hp(y, U) < 100, 400, 5))
    lost = 100 - _hp(y, U)
    y.check("a_little", 1 <= lost <= 10)
    y.check("wears", _worn(y, "equipment.chest", T) > 0)
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "thorns"))


def _thorns_player(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    ctx.ask(f"item replace entity {ME} armor.chest with diamond_chestplate[enchantments={{thorns:7}}]")
    ctx.ask(f"gamemode survival {ME}")
    ctx.ask(f"effect give {ME} regeneration infinite 9 true")
    ctx.ask(f"tp {ME} {y.rel(0.5, 0, 0.5)}")
    y.ask(f"summon husk {y.rel(1.5, 0, 0.5)} {{Tags:[t],{TOUGH}}}")
    y.check("pays", y.until(lambda: _hp(y, T) < 900, 600, 5))
    y.check("wears", bool(re.search(r"damage\W+\d", y.get("equipment.chest", ME))))
    ctx.ask(f"gamemode creative {ME}")
    y.ask("kill @e[type=husk]")
    ctx.step_ticks(22)
    # A skeleton far away pays, too.
    ctx.ask(f"gamemode survival {ME}")
    y.ask(f"summon skeleton {y.rel(6.5, 0, 0.5)} {{Tags:[t],{TOUGH},equipment:{{mainhand:{{id:bow}},head:{{id:iron_helmet}}}}}}")
    y.check("from_afar", y.until(lambda: _hp(y, T) < 900, 1200, 5))
    ctx.ask(f"gamemode creative {ME}")


def _weapons(ctx: ScenarioContext) -> None:
    """What a mob's sword does is what its enchantments say."""
    y = yard(ctx, "stone")
    for name, ench, who, victim in (
        ("plain", "", "husk", "iron_golem"),
        ("sharp", "sharpness:3", "husk", "iron_golem"),
        ("smite", "smite:3", "husk", "iron_golem"),
        ("smite_undead", "smite:3", "piglin_brute", "wither_skeleton"),
        ("impaling", "impaling:3", "husk", "turtle"),
        ("fire", "fire_aspect:1", "husk", "iron_golem"),
    ):
        y.ask(f"summon {victim} {y.rel(0.5, 0, 0.5)} {{NoAI:1b,Tags:[t],Age:-9000,{TOUGH}}}")
        gear = f"equipment:{{mainhand:{{id:iron_sword,components:{{enchantments:{{{ench}}}}}}}}}"
        y.ask(f"summon {who} {y.rel(2.5, 0, 0.5)} {{Tags:[u],{gear}}}")
        y.check(f"{name}_hits", y.until(lambda: _hp(y, T) < 900, 400, 1))
        y.check(f"{name}_damage", round(900 - _hp(y, T), 2))
        burns = int((re.findall(r"(-?\d+)s", y.get("Fire", T)) or ["0"])[-1]) > 0
        y.check(f"{name}_burns", burns)
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(22)


def _knockback(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    for name, ench in (("none", ""), ("two", "knockback:2")):
        y.ask(f"summon husk {y.rel(2.5, 0, 0.5)} {{Tags:[u],equipment:{{mainhand:{{id:stick,components:{{enchantments:{{{ench}}}}}}}}}}}")
        y.ask(f"summon iron_golem {y.rel(0.5, 0, 0.5)} {{NoAI:1b,Tags:[t],{TOUGH}}}")
        y.ask(f"attribute {T} knockback_resistance base set 0")
        y.check(f"{name}_hits", y.until(lambda: _hp(y, T) < 900, 300, 1))
        v = [float(x) for x in re.findall(r"(-?\d+\.\d+(?:E-?\d+)?)d", y.get("Motion", T))[-3:]]
        y.check(f"{name}_speed", round((v[0] ** 2 + v[2] ** 2) ** 0.5, 1) if len(v) == 3 else v)
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(22)


def _breach(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.ask(f"summon husk {y.rel(3.5, 0, 0.5)} {{NoAI:1b,Tags:[u]}}")
    ctx.ask(f"gamemode survival {ME}")
    for name, ench in (("none", ""), ("one", "breach:1"), ("four", "breach:4")):
        y.ask(f"item replace entity {U} weapon.mainhand with mace[enchantments={{{ench}}}]")
        ctx.ask(f"item replace entity {ME} armor.chest with diamond_chestplate")
        ctx.ask(f"item replace entity {ME} armor.legs with diamond_leggings")
        ctx.ask(f"effect give {ME} instant_health 1 5 true")
        ctx.step_ticks(22)
        y.ask(f"damage {ME} 10 mob_attack by {U}")
        y.check(name, re.findall(r"([\d.]+)f", y.get("Health", ME))[-1:])
        y.ask(f"summon husk {y.rel(-3.5, 0, 0.5)} {{NoAI:1b,Tags:[t],equipment:{{chest:{{id:diamond_chestplate}},legs:{{id:diamond_leggings}}}}}}")
        ctx.step_ticks(2)
        y.ask(f"damage {T} 10 mob_attack by {U}")
        y.check(f"{name}_mob", _hp(y, T))
        y.ask(f"kill {T}")
        ctx.step_ticks(2)
    ctx.ask(f"gamemode creative {ME}")


def _mending(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    ctx.ask(f"gamemode survival {ME}")
    for name, where, item, value in (
        ("held", "weapon.mainhand", "diamond_sword[damage=100,enchantments={mending:1}]", 20),
        ("worn", "armor.feet", "iron_boots[damage=5,enchantments={mending:1}]", 20),
        ("off", "weapon.offhand", "shield[damage=300,enchantments={mending:1}]", 11),
        ("elsewhere", "container.20", "diamond_sword[damage=100,enchantments={mending:1}]", 7),
        ("plain", "weapon.mainhand", "diamond_sword[damage=100]", 7),
    ):
        ctx.ask(f"clear {ME}")
        ctx.ask(f"xp set {ME} 0 points")
        ctx.ask(f"xp set {ME} 0 levels")
        ctx.ask(f"item replace entity {ME} {where} with {item}")
        y.ask(f"summon experience_orb ~ ~ ~ {{Value:{value}s}}".replace("~ ~ ~", y.rel(-6.5, 0.5, -6.5)))
        ctx.step_ticks(12)
        y.check(f"{name}_xp", y.ask(f"xp query {ME} points"))
        y.check(f"{name}_item", sorted(re.findall(r"damage\W+(\d+)", " ".join(y.ask(f"data get entity {ME} Inventory") + y.ask(f"data get entity {ME} equipment")))))
    ctx.ask(f"clear {ME}")
    ctx.ask(f"gamemode creative {ME}")


def _pond(y: Yard) -> None:
    y.ask(f"fill {y.rel(-7, -2, -7)} {y.rel(7, -2, 7)} stone")
    y.ask(f"fill {y.rel(-7, -1, -7)} {y.rel(7, -1, 7)} water")
    y.ask(f"setblock {y.rel(0, -1, 0)} stone")


def _ice(y: Yard) -> list[list[int]]:
    out = []
    for x in range(-6, 7):
        for z in range(-6, 7):
            if "frosted_ice" in y.ctx.get_block(x, -1, z):
                out.append([x, z])
    return out


def _frost_walker(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    _pond(y)
    y.ask("gamerule randomTickSpeed 0")
    y.ask(f"setblock {y.rel(2, 0, 0)} stone_button[face=floor]")
    y.ask(f"setblock {y.rel(0, -1, 2)} water[level=3]")
    ctx.step_ticks(5)
    ctx.ask(f"item replace entity {ME} armor.feet with iron_boots[enchantments={{frost_walker:2}}]")
    ctx.ask(f"tp {ME} {y.rel(0.5, 0, 0.5)}")
    ctx.step_ticks(1)
    _step(ctx, ctx.ox + 0.5, ctx.oy, ctx.oz + 0.5, on_ground=True)
    ctx.step_ticks(2)
    y.check("standing", _ice(y))
    _step(ctx, ctx.ox + 0.5, ctx.oy, ctx.oz - 0.6, on_ground=True)
    ctx.step_ticks(2)
    y.check("walked", _ice(y))
    y.ask(f"summon husk {y.rel(-5.5, 0, 5.5)} {{NoAI:1b,Tags:[t]}}")
    ctx.step_ticks(5)
    ctx.ask(f"clear {ME}")
    y.ask("gamerule randomTickSpeed 3")


def _frost_walker_mob(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    _pond(y)
    y.ask(f"summon husk {y.rel(0.5, 0, 0.5)} {{Tags:[t],{TOUGH},equipment:{{feet:{{id:iron_boots,components:{{enchantments:{{frost_walker:1}}}}}}}}}}")
    ctx.step_ticks(3)
    y.check("there_is", bool(_ice(y)))
    y.ask("fill " + y.rel(-7, -1, -7) + " " + y.rel(7, -1, 7) + " magma_block")
    ctx.step_ticks(40)
    y.check("cool_feet", _hp(y, T))
    y.ask(f"item replace entity {T} armor.feet with iron_boots")
    ctx.step_ticks(40)
    y.check("hot_feet", _hp(y, T) < 900)


def _soul_speed(ctx: ScenarioContext) -> None:
    y = yard(ctx, "soul_soil")
    y.ask(f"fill {y.rel(0, -1, -7)} {y.rel(7, -1, 7)} stone")
    ctx.ask(f"item replace entity {ME} armor.feet with iron_boots[enchantments={{soul_speed:3}}]")

    def go(name: str, x: float, y_: float = 0, ground: bool = True) -> None:
        ctx.bot.events.clear()
        _step(ctx, ctx.ox + x, ctx.oy + y_, ctx.oz + 0.5, on_ground=ground)
        ctx.step_ticks(2)
        y.check(f"{name}_speed", y.ask(f"attribute {ME} movement_speed get"))
        y.check(f"{name}_efficiency", y.ask(f"attribute {ME} movement_efficiency get"))

    ctx.ask(f"tp {ME} {y.rel(-3.5, 0, 0.5)}")
    ctx.step_ticks(1)
    go("on", -2.5)
    go("up", -1.5, 0.6, False)
    go("on_again", -0.5)
    go("off", 1.5)
    go("off_up", 0.5, 0.6, False)
    ctx.ask(f"clear {ME}")
    go("bare", -1.5)


def _soul_speed_mob(ctx: ScenarioContext) -> None:
    y = yard(ctx, "soul_soil")
    boots = "equipment:{feet:{id:iron_boots,components:{enchantments:{soul_speed:2}}}}"
    y.ask(f"summon husk {y.rel(0.5, 0, 0.5)} {{Tags:[t],{TOUGH},{boots}}}")
    ctx.step_ticks(3)
    y.check("speed", y.ask(f"attribute {T} movement_speed get"))
    y.check("told", y.until(lambda: bool(sounds(ctx, "soul_escape")), 2400, 20))
    y.ask(f"item replace entity {T} armor.feet with air")
    ctx.step_ticks(2)
    y.check("bare", y.ask(f"attribute {T} movement_speed get"))


def _breath(ctx: ScenarioContext) -> None:
    """Respiration makes air last, on players and mobs."""
    y = yard(ctx, "stone")
    y.ask(f"fill {y.rel(-3, 0, -3)} {y.rel(3, 5, 3)} glass")
    y.ask(f"fill {y.rel(-2, 0, -2)} {y.rel(2, 4, 2)} water")
    for name, gear in (("bare", ""), ("helmet", "equipment:{head:{id:iron_helmet,components:{enchantments:{respiration:9}}}}")):
        y.ask(f"summon pillager {y.rel(0.5, 0, 0.5)} {{NoAI:1b,Tags:[t],{gear}}}")
        ctx.step_ticks(100)
        air = int(re.findall(r"(-?\d+)s", y.get("Air", T))[-1])
        y.check(name, [air < 210, air > 270])
        y.ask(f"kill {T}")
        ctx.step_ticks(22)
    ctx.ask(f"gamemode survival {ME}")
    ctx.ask(f"item replace entity {ME} armor.head with iron_helmet[enchantments={{respiration:9}}]")
    ctx.ask(f"tp {ME} {y.rel(0.5, 0, 0.5)}")
    ctx.step_ticks(100)
    air = int(re.findall(r"(-?\d+)s", y.get("Air", ME))[-1])
    y.check("player", air > 250)
    ctx.ask(f"gamemode creative {ME}")


def _alight(ctx: ScenarioContext) -> None:
    """Fire protection burns shorter."""
    y = yard(ctx, "stone")
    for name, level in (("none", 0), ("one", 1), ("four", 4)):
        gear = f"equipment:{{chest:{{id:iron_chestplate,components:{{enchantments:{{fire_protection:{level}}}}}}}}}" if level else ""
        y.ask(f"summon pillager {y.rel(0.5, 0, 0.5)} {{NoAI:1b,Tags:[t],{TOUGH},{gear}}}".replace(",}", "}"))
        y.ask(f"setblock {y.rel(0, 0, 0)} fire")
        ctx.step_ticks(3)
        y.check(name, re.findall(r"(-?\d+)s", y.get("Fire", T))[-1:])
        y.ask(f"setblock {y.rel(0, 0, 0)} air")
        y.ask(f"kill {T}")
        ctx.step_ticks(22)


def _golem(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.ask(f"summon iron_golem {y.rel(3.5, 0, 0.5)} {{Tags:[u]}}")
    y.ask(f"summon husk {y.rel(0.5, 0, 0.5)} {{NoAI:1b,Tags:[t],{TOUGH}}}")
    y.check("hits", y.until(lambda: _hp(y, T) < 900, 400, 1))
    lost = 900 - _hp(y, T)
    y.check("lost", [lost, 6.5 <= lost <= 22][1])
    v = [float(x) for x in re.findall(r"(-?\d+\.\d+(?:E-?\d+)?)d", y.get("Motion", T))[-3:]]
    y.check("up", v[1] > 0.3)
    ctx.bot.drain(0.1)
    y.check("told", told(ctx, 4))
    y.check("sounds", sounds(ctx, "golem.attack"))


def _stings(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    ctx.ask(f"gamemode survival {ME}")
    ctx.ask(f"effect give {ME} regeneration infinite 9 true")
    ctx.bot.events.clear()
    y.ask(f"summon bee {y.rel(-5.5, 0.5, -6.5)} {{Tags:[t],AngerTime:4000,AngryAt:{_me(y)}}}")
    y.check("stung", y.until(lambda: "HasStung: 1b" in " ".join(y.ask(f"data get entity {T}")) or "1b" in y.get("HasStung", T), 800, 5))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "bee.sting"))
    y.check("poison", "poison" in y.get("active_effects", ME))
    ctx.ask(f"gamemode creative {ME}")


def _me(y: Yard) -> str:
    return "[I;" + ",".join(re.findall(r"-?\d{4,}", y.get("UUID", ME))[-4:]) + "]"


def _ravager(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.ask(f"summon iron_golem {y.rel(0.5, 0, 0.5)} {{NoAI:1b,Tags:[t],{TOUGH}}}")
    y.ask(f"summon ravager {y.rel(4.5, 0, 0.5)} {{Tags:[u],{TOUGH}}}")
    y.check("bites", y.until(lambda: _hp(y, T) < 900, 400, 1))
    y.check("tick", re.findall(r"(\d+)", y.get("AttackTick", U))[-1:])
    y.check("stands", y.ask(f"attribute {U} movement_speed base get"))
    ctx.bot.drain(0.1)
    y.check("told", told(ctx, 4))
    y.check("sounds", sounds(ctx, "ravager.attack"))
    ctx.step_ticks(9)
    y.check("moves", y.ask(f"attribute {U} movement_speed base get"))


def _ravager_roars(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.ask(f"summon ravager {y.rel(0.5, 0, 0.5)} {{Tags:[u],StunTick:5,{TOUGH}}}")
    for i, k in enumerate(("cow", "vindicator", "witch", "armor_stand")):
        x, z = [(3.5, 0.5), (-2.5, 0.5), (0.5, 3.5), (0.5, -2.5)][i]
        y.ask(f"summon {k} {y.rel(x, 0, z)} {{Tags:[{k}_],NoAI:1b}}")
    ctx.step_ticks(4)
    y.check("stunned", [re.findall(r"(\d+)", y.get(k, U))[-1:] for k in ("StunTick", "RoarTick")])
    ctx.step_ticks(3)
    y.check("roars", [re.findall(r"(\d+)", y.get(k, U))[-1:] for k in ("StunTick", "RoarTick")])
    ctx.step_ticks(12)
    ctx.bot.drain(0.1)
    y.check("told", told(ctx, 69))
    y.check("sounds", sounds(ctx, "ravager.roar"))
    y.check("health", [_hp(y, f"@e[tag={k}_,limit=1]") for k in ("cow", "vindicator", "witch", "armor_stand")])
    ctx.step_ticks(12)
    y.check("over", [re.findall(r"(\d+)", y.get(k, U))[-1:] for k in ("StunTick", "RoarTick")])


def _leaves(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.ask(f"fill {y.rel(2, 0, -3)} {y.rel(2, 3, 3)} oak_leaves[persistent=true]")
    y.ask(f"summon ravager {y.rel(4.5, 0, 0.5)} {{Tags:[u],{TOUGH}}}")
    y.ask(f"summon iron_golem {y.rel(-3.5, 0, 0.5)} {{NoAI:1b,Tags:[t],{TOUGH}}}")
    y.check("bites", y.until(lambda: _hp(y, T) < 900, 600, 5))
    y.check("through", any("air" in ctx.get_block(2, h, z) for h in range(3) for z in range(-3, 4)))


def _friends(ctx: ScenarioContext) -> None:
    """One zombified piglin is wronged, and the others hear of it."""
    y = yard(ctx, "stone")
    ctx.ask(f"gamemode survival {ME}")
    ctx.ask(f"effect give {ME} regeneration infinite 9 true")
    ctx.ask(f"effect give {ME} resistance infinite 3 true")
    y.ask(f"summon zombified_piglin {y.rel(3.5, 0, 0.5)} {{Tags:[t],{TOUGH}}}")
    y.ask(f"summon zombified_piglin {y.rel(3.5, 0, 3.5)} {{Tags:[u],{TOUGH}}}")
    ctx.step_ticks(5)
    y.check("calm", [y.get("AngerTime", T), y.get("AngryAt", T)])
    y.ask(f"damage {T} 1 player_attack by {ME}")
    ctx.step_ticks(5)
    y.check("angry", [int(re.findall(r"(\d+)", y.get("AngerTime", T))[-1]) > 390, _me(y)[3:-1].split(",")[0] in y.get("AngryAt", T)])
    y.check("fast", y.ask(f"attribute {T} movement_speed get"))
    y.check("other", y.until(lambda: "nothing" not in y.get("AngryAt", U), 400, 5))
    ctx.step_ticks(30)
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "piglin.angry")[-1:])
    ctx.ask(f"gamemode creative {ME}")
    ctx.step_ticks(5)
    y.check("lets_go", y.get("AngryAt", T).split("[")[0])


def _defends(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    ctx.ask(f"gamemode survival {ME}")
    ctx.ask(f"effect give {ME} resistance infinite 4 true")
    ctx.ask(f"tp {ME} {y.rel(-3.5, 0, 0.5)}")
    y.ask(f"summon iron_golem {y.rel(3.5, 0, 0.5)} {{Tags:[u],{TOUGH}}}")
    y.ask(f"summon villager {y.rel(0.5, 0, 4.5)} {{NoAI:1b,Tags:[t]}}")
    ctx.step_ticks(40)
    ctx.bot.drain(0.1)
    y.check("nothing_wrong", told(ctx, 4))
    y.ask(f"data merge entity {T} {{Gossips:[{{Type:'minecraft:major_negative',Target:{_me(y)},Value:30}}]}}")
    y.check("defends", y.until(lambda: 4 in told(ctx, 4), 400, 5))
    ctx.ask(f"gamemode creative {ME}")


def _wolf(ctx: ScenarioContext) -> None:
    """A wolf that is hit stays angry for a while, and longer when it was a player."""
    y = yard(ctx, "stone")
    y.ask(f"summon wolf {y.rel(3.5, 0, 0.5)} {{Tags:[t],{TOUGH}}}")
    y.ask(f"summon husk {y.rel(0.5, 0, 0.5)} {{NoAI:1b,Tags:[u],{TOUGH}}}")
    ctx.step_ticks(3)
    y.ask(f"damage {T} 1 mob_attack by {U}")
    ctx.step_ticks(5)
    time = lambda: int(re.findall(r"(\d+)", y.get("AngerTime", T))[-1])
    a = time()
    y.check("angry", a > 380)
    ctx.step_ticks(20)
    y.check("counts", a - time())
    y.ask(f"kill {U}")
    ctx.step_ticks(3)
    y.check("over", [time(), y.get("AngryAt", T)])


def _unbreaking(ctx: ScenarioContext) -> None:
    """How often things wear, within what chance allows."""
    y = yard(ctx, "stone")
    ctx.ask(f"gamemode survival {ME}")
    ctx.ask(f"effect give {ME} regeneration infinite 9 true")
    for name, ench, lo, hi in (("none", "", 40, 40), ("three", "unbreaking:3", 17, 37)):
        ctx.ask(f"item replace entity {ME} armor.chest with netherite_chestplate[enchantments={{{ench}}}]")
        for _ in range(40):
            ctx.step_ticks(12)
            y.ask(f"damage {ME} 1 generic")
        worn = [int(v) for v in re.findall(r"damage\W+(\d+)", y.get("equipment.chest", ME))][-1:] or [0]
        # `generic` bypasses armor: it does not wear
        y.check(f"{name}_generic", worn)
        for _ in range(40):
            ctx.step_ticks(12)
            y.ask(f"damage {ME} 1 mob_attack")
        worn = ([int(v) for v in re.findall(r"damage\W+(\d+)", y.get("equipment.chest", ME))][-1:] or [0])[0]
        y.check(f"{name}_blows", lo <= worn <= hi)
    ctx.ask(f"gamemode creative {ME}")


def get_scenarios() -> list[Scenario]:
    def make(name: str, run: Callable[[ScenarioContext], None]) -> Scenario:
        return Scenario(id=f"enchants_{name}", category="enchants", description=f"Enchantments and bites: {name.replace('_', ' ')}", run_fn=run)

    return [
        make("thorns_mob", _thorns_mob),
        make("thorns_player", _thorns_player),
        make("weapons", _weapons),
        make("knockback", _knockback),
        make("breach", _breach),
        make("mending", _mending),
        make("frost_walker", _frost_walker),
        make("frost_walker_mob", _frost_walker_mob),
        make("soul_speed", _soul_speed),
        make("soul_speed_mob", _soul_speed_mob),
        make("breath", _breath),
        make("alight", _alight),
        make("golem", _golem),
        make("stings", _stings),
        make("ravager", _ravager),
        make("ravager_roars", _ravager_roars),
        make("leaves", _leaves),
        make("unbreaking", _unbreaking),
        make("friends", _friends),
        make("defends", _defends),
        make("wolf", _wolf),
    ]
