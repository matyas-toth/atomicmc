"""Animals with a mind of their own: goats, axolotls, frogs, tadpoles, allays, armadillos, camels and sniffers."""

from __future__ import annotations

import re
from typing import Callable

from harness.dsl import Scenario, ScenarioContext
from harness.registries import get_catalog
from scenarios.villagers import Yard

ME = "OracleA"
FOE = "NoAI:1b,Silent:1b,PersistenceRequired:1b,attributes:[{id:max_health,base:900d},{id:knockback_resistance,base:1d}],Health:900f"
FOODS = {
    "goat": "wheat",
    "camel": "cactus",
    "sniffer": "torchflower_seeds",
    "armadillo": "spider_eye",
    "frog": "slime_ball",
}


def one(kind: str, more: str = "") -> str:
    return f"@e[type={kind},limit=1,sort=nearest{more}]"


def mind(**memories: str) -> str:
    """A brain that already remembers things."""
    l = ",".join(f'"minecraft:{k}":{{value:{v}}}' for k, v in memories.items())
    return f"Brain:{{memories:{{{l}}}}}"


def sounds(ctx: ScenarioContext, *words: str) -> list[str]:
    seen = {get_catalog().sound_name(e["sound"]) for e in ctx.bot.events if e["type"] in ("sound", "entity_sound")}
    return sorted(s for s in seen if s and any(w in s for w in words))


def poses(ctx: ScenarioContext) -> list[int]:
    return sorted({e["pose"] for e in ctx.bot.events if e["type"] == "entity_pose"})


def told(ctx: ScenarioContext, *which: int) -> list[int]:
    return sorted({e["status"] for e in ctx.bot.events if e["type"] == "entity_event" and e["status"] in which})


def memories(y: Yard, kind: str) -> list[str]:
    return sorted(set(re.findall(r"minecraft:(\w+)", y.get("Brain.memories", one(kind)))))


def swept(ctx: ScenarioContext) -> None:
    """Whatever others have left behind, what comes out of it and what it drops."""
    for _ in range(5):
        ctx.ask("kill @e[type=!player]")
        ctx.step_ticks(22)
        if not any("pass" in s.lower() for s in ctx.ask("execute if entity @e[type=!player]")):
            break


def yard(ctx: ScenarioContext, floor: str = "grass_block", time: int = 3000) -> Yard:
    ctx.ask("difficulty normal")
    swept(ctx)
    y = Yard(ctx, time)
    y.ask(f"fill {y.rel(-7, -1, -7)} {y.rel(7, -1, 7)} {floor}")
    ctx.ask(f"gamemode creative {ME}")
    ctx.ask("clear @a")
    # Out of the way
    ctx.ask(f"tp {ME} {y.rel(-6.5, 0, -6.5)}")
    ctx.bot.events.clear()
    return y


def pool(ctx: ScenarioContext, time: int = 3000) -> Yard:
    """Two blocks of water with a shore on one side."""
    y = yard(ctx, "stone", time)
    y.ask(f"fill {y.rel(-8, 0, -8)} {y.rel(8, 3, 8)} glass hollow")
    y.ask(f"fill {y.rel(-7, 0, -7)} {y.rel(7, 1, 3)} water")
    y.ask(f"fill {y.rel(-7, 0, 4)} {y.rel(7, 1, 7)} grass_block")
    y.ask(f"fill {y.rel(-7, 2, -7)} {y.rel(7, 4, 7)} air")
    ctx.ask(f"tp {ME} {y.rel(-6.5, 2, 6.5)}")
    ctx.bot.events.clear()
    return y


def _near(y: Yard, kind: str, x: float, z: float, d: float, h: float = 0) -> Callable[[], bool]:
    c = y.ctx
    return lambda: y.count(kind, f",x={c.ox + x},y={c.oy + h},z={c.oz + z},distance=..{d}") > 0


# ---------------------------------------------------------------------------------------------
# What most of them do
# ---------------------------------------------------------------------------------------------


def _tempt(kind: str, food: str):
    def run(ctx: ScenarioContext) -> None:
        y = yard(ctx)
        ctx.ask(f"tp {ME} {y.rel(-5.5, 0, 0.5)} -90 0")
        ctx.give(food)
        ctx.select_hotbar_item(food)
        y.ask(f"summon {kind} {y.rel(1.5, 0, 0.5)} {{Tags:[t],{mind(long_jump_cooling_down='6000', ram_cooldown_ticks='6000')}}}")
        y.check("tempted", y.until(y.has('Brain.memories."minecraft:is_tempted"', one(kind)), 200))
        y.check("comes", y.until(_near(y, kind, -5.5, 0.5, 3.9), 600))
        ctx.ask(f"clear {ME}")
        ctx.step_ticks(30)
        y.check("no_longer", [m for m in memories(y, kind) if "tempt" in m])

    return run


def _panic(kind: str):
    def run(ctx: ScenarioContext) -> None:
        y = yard(ctx)
        y.ask(f"summon {kind} {y.rel(0.5, 0, 0.5)} {{Health:9f,{mind(long_jump_cooling_down='6000', ram_cooldown_ticks='6000')}}}")
        ctx.step_ticks(25)
        ctx.bot.events.clear()
        # Camels and their like get better by chance: again now, and looked at right after.
        y.ask(f"data modify entity {one(kind)} Health set value 9f")
        y.ask(f"damage {one(kind)} 1 {'on_fire' if kind == 'armadillo' else 'generic'}")
        y.ask(f"damage {one(kind)} 2 cactus")
        y.check("health", y.get("Health", one(kind)))
        y.check("panics", y.until(y.has('Brain.memories."minecraft:is_panicking"', one(kind)), 60, 5))
        ctx.step_ticks(240)
        y.check("calms_down", y.has('Brain.memories."minecraft:is_panicking"', one(kind))())

    return run


def _breed(kind: str):
    def run(ctx: ScenarioContext) -> None:
        y = yard(ctx)
        still = mind(long_jump_cooling_down="6000", ram_cooldown_ticks="6000")
        for x in (-3.5, 3.5):
            y.ask(f"summon {kind} {y.rel(x, 0, 0.5)} {{InLove:600,{still}}}")
        y.check("child", y.until(lambda: y.count(kind) > 2 or y.count("item") > 0, 600))
        y.check("there", [y.count(kind), y.count("item"), y.count("experience_orb") > 0])
        y.check("item", y.get("Item.id", one("item")))

    return run


def _experience(ctx: ScenarioContext) -> None:
    """Those that leave none, and those that leave another amount than others of their kind."""
    for name, kind, nbt in (
        ("allay", "allay", ""),
        ("tadpole", "tadpole", ""),
        ("calf", "cow", "Age:-9000"),
        ("hoglin", "hoglin", "IsImmuneToZombification:1b"),
        ("young_hoglin", "hoglin", "Age:-9000,IsImmuneToZombification:1b"),
        ("jockey", "chicken", "IsChickenJockey:1b"),
    ):
        y = yard(ctx)
        y.ask(f"summon {kind} {y.rel(5.5, 0, 5.5)} {{NoAI:1b{',' if nbt else ''}{nbt}}}")
        ctx.step_ticks(2)
        y.ask(f"damage {one(kind)} 1000 player_attack by {ME}")
        ctx.step_ticks(1)
        # 3 is one orb, 5 is 3 + 1 + 1, 10 is 7 + 3
        y.check(name, [y.count("experience_orb", f",nbt={{Value:{v}}}") > 0 for v in (1, 3, 7)])


def _child(kind: str, speed: str = ""):
    """A child runs after its elders."""

    def run(ctx: ScenarioContext) -> None:
        y = yard(ctx)
        y.ask(f"summon {kind} {y.rel(5.5, 0, 5.5)} {{NoAI:1b,Tags:[old]}}")
        # Close enough to see them from the start.
        y.ask(f"summon {kind} {y.rel(-2.5, 0, -2.5)} {{Age:-20000,Tags:[young]}}")
        y.check("follows", y.until(_near(y, kind + ",tag=young", 5.5, 5.5, 7), 2400))
        y.check("size", y.get("attributes", one(kind, ",tag=young")).count("id:"))

    return run


# ---------------------------------------------------------------------------------------------
# Goats
# ---------------------------------------------------------------------------------------------


def _goat_jumps(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    for x, z in ((-4, -4), (4, 4), (-4, 4), (4, -4)):
        ctx.fill(x - 1, 0, z - 1, x + 1, 1, z + 1, "stone")
    y.ask(f"summon goat {y.rel(0.5, 0, 0.5)} {{{mind(long_jump_cooling_down='5', ram_cooldown_ticks='6000')}}}")
    y.check("jumps", y.until(lambda: 6 in poses(ctx), 6000))
    ctx.step_ticks(60)
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "goat.long_jump", "goat.screaming.long_jump")[:1] != [])
    y.check("waits", y.has('Brain.memories."minecraft:long_jump_cooling_down"', one("goat"))())
    y.check("poses", poses(ctx))
    y.check("health", y.get("Health", one("goat")))


def _goat_rams(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    y.ask(f"summon goat {y.rel(0.5, 0, 5.5)} {{IsScreamingGoat:0b,{mind(long_jump_cooling_down='6000', ram_cooldown_ticks='5')}}}")
    y.ask(f"summon husk {y.rel(0.5, 0, -1.5)} {{Tags:[foe],{FOE}}}")
    y.check("prepares", y.until(lambda: 58 in told(ctx, 58, 59), 400))
    y.check("rams", y.until(lambda: "entity.goat.ram_impact" in sounds(ctx, "ram_impact"), 200, 5))
    y.check("hurt", y.get("Health", one("husk")))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "prepare_ram", "ram_impact"))
    y.check("told", told(ctx, 58, 59))
    y.check("rests", y.has('Brain.memories."minecraft:ram_cooldown_ticks"', one("goat"))())


def _goat_loses_horn(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    # Only one way to come from.
    ctx.fill(-7, 0, -7, -1, 2, 7, "glass")
    ctx.fill(2, 0, -7, 7, 2, 7, "glass")
    ctx.fill(0, 0, -7, 1, 2, -3, "glass")
    y.ask(f"summon goat {y.rel(1, 0, 5.5)} {{IsScreamingGoat:0b,UUID:[I;1,2,3,4],{mind(long_jump_cooling_down='6000', ram_cooldown_ticks='5')}}}")
    y.ask(f"summon husk {y.rel(1, 0, -1.5)} {{Tags:[foe],{FOE}}}")
    y.check("prepares", y.until(lambda: "entity.goat.prepare_ram" in sounds(ctx, "prepare_ram"), 600, 2))
    y.ask("tp @e[tag=foe] ~ ~40 ~")
    ctx.fill(0, 0, -2, 1, 2, -1, "stone")
    y.check("breaks", y.until(lambda: y.count("item") > 0, 200, 5))
    y.check("horn", y.get("Item", one("item")))
    y.check("horns", sorted(y.get(k, one("goat")).split()[-1] for k in ("HasLeftHorn", "HasRightHorn")))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "ram_impact", "horn_break"))


# ---------------------------------------------------------------------------------------------
# Armadillos
# ---------------------------------------------------------------------------------------------


def _armadillo_rolls(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    y.ask(f"summon armadillo {y.rel(0.5, 0, 0.5)}")
    ctx.step_ticks(20)
    y.ask(f"summon husk {y.rel(4.5, 0, 0.5)} {{Tags:[foe],{FOE}}}")
    a = one("armadillo")
    y.check("rolls", y.until(lambda: "idle" not in y.get("state", a), 40, 1))
    y.check("state", y.get("state", a))
    y.check("scared", y.until(lambda: "scared" in y.get("state", a), 40, 2))
    y.ask(f"damage {a} 5 mob_attack by @e[tag=foe,limit=1]")
    y.check("health", y.get("Health", a))
    ctx.step_ticks(100)
    y.check("stays", y.get("state", a))
    y.check("peeks", y.until(lambda: 64 in told(ctx, 64), 600, 20))
    y.ask("tp @e[tag=foe] ~ ~50 ~")
    y.check("unrolls", y.until(lambda: "unrolling" in y.get("state", a), 100, 2))
    y.check("walks", y.until(lambda: "idle" in y.get("state", a), 100, 2))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "armadillo.roll", "armadillo.unroll", "armadillo.land", "armadillo.hurt"))


def _armadillo_sheds(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    y.ask(f"summon armadillo {y.rel(0.5, 0, 0.5)} {{scute_time:10}}")
    ctx.step_ticks(9)
    y.check("not_yet", y.count("item"))
    ctx.step_ticks(5)
    y.check("item", y.get("Item", one("item")))
    ctx.bot.drain(0.1)
    y.check("sound", sounds(ctx, "scute_drop"))
    n = re.findall(r"(\d+)$", y.get("scute_time", one("armadillo")))
    n = n or re.findall(r"(\d+)\)$", y.get("scute_time", one("armadillo")))
    y.check("next", bool(n) and 5900 < int(n[-1]) <= 12000)


# ---------------------------------------------------------------------------------------------
# Camels
# ---------------------------------------------------------------------------------------------


def _camel_sits(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    y.ask(f"summon camel {y.rel(0.5, 0, 0.5)}")
    sits = lambda: "-" in y.get("LastPoseTick", one("camel"))
    y.check("sits", y.until(sits, 6000, 40))
    y.check("up_again", y.until(lambda: not sits(), 6000, 40))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "camel.sit", "camel.stand"))
    y.check("poses", poses(ctx))


def _camel_gets_up(ctx: ScenarioContext) -> None:
    """Sitting, it stays where it is until it has a reason not to."""
    y = yard(ctx)
    ctx.ask(f"tp {ME} {y.rel(-5.5, 0, 0.5)} -90 0")
    y.ask(f"summon camel {y.rel(4.5, 0, 0.5)} {{LastPoseTick:-1L}}")
    ctx.step_ticks(10)
    c = one("camel")
    y.check("sits", "-" in y.get("LastPoseTick", c))
    ctx.bot.events.clear()
    y.ask(f"damage {c} 1")
    ctx.step_ticks(1)
    y.check("hurt", "-" in y.get("LastPoseTick", c))
    ctx.bot.drain(0.1)
    y.check("silent", sounds(ctx, "camel.sit", "camel.stand"))


# ---------------------------------------------------------------------------------------------
# Axolotls
# ---------------------------------------------------------------------------------------------


def _axolotl_hunts(ctx: ScenarioContext) -> None:
    y = pool(ctx)
    y.ask(f"summon cod {y.rel(-3.5, 1.2, -3.5)} {{NoAI:1b}}")
    y.ask(f"summon axolotl {y.rel(3.5, 0.5, -3.5)}")
    y.check("kills", y.until(lambda: y.count("cod") == 0, 2400))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "axolotl.attack"))
    ctx.step_ticks(20)
    y.check("rests", y.has('Brain.memories."minecraft:has_hunting_cooldown"', one("axolotl"))())
    y.ask(f"summon cod {y.rel(-3.5, 1.2, -3.5)} {{NoAI:1b}}")
    ctx.step_ticks(200)
    y.check("spares", y.count("cod"))


def _axolotl_plays_dead(ctx: ScenarioContext) -> None:
    y = pool(ctx)
    y.ask(f"summon husk {y.rel(-5.5, 2, 6.5)} {{Tags:[foe],{FOE}}}")
    y.ask(f"summon axolotl {y.rel(3.5, 0.5, -3.5)} {{attributes:[{{id:max_health,base:900d}}],Health:900f}}")
    ctx.step_ticks(20)
    a = one("axolotl")
    dead = y.has('Brain.memories."minecraft:play_dead_ticks"', a)
    for _ in range(40):
        y.ask(f"damage {a} 3 mob_attack by @e[tag=foe,limit=1]")
        ctx.step_ticks(1)
        if dead():
            break
        ctx.step_ticks(20)
    y.check("plays_dead", dead())
    ctx.step_ticks(25)
    y.check("heals", re.findall(r"minecraft:\w+", y.get("active_effects", a)))
    ctx.step_ticks(200)
    y.check("lives_again", dead())


def _axolotl_finds_water(ctx: ScenarioContext) -> None:
    y = pool(ctx)
    y.ask(f"summon axolotl {y.rel(0.5, 2, 6.5)}")
    c = ctx
    wet = lambda: y.count("axolotl", f",x={c.ox - 7},y={c.oy - 1},z={c.oz - 8},dx=14,dy=2,dz=11") > 0
    y.check("swims", y.until(wet, 6000))


# ---------------------------------------------------------------------------------------------
# Frogs and tadpoles
# ---------------------------------------------------------------------------------------------


def _frog_eats(kind: str, nbt: str, variant: str):
    def run(ctx: ScenarioContext) -> None:
        y = yard(ctx)
        y.ask(f"summon {kind} {y.rel(4.5, 0, 0.5)} {{NoAI:1b,{nbt}}}")
        y.ask(f"summon frog {y.rel(-3.5, 0, 0.5)} {{variant:{variant},{mind(long_jump_cooling_down='6000')}}}")
        y.check("eats", y.until(lambda: y.count(kind) == 0, 3000))
        ctx.bot.drain(0.1)
        y.check("sounds", sounds(ctx, "frog.tongue", "frog.eat"))
        y.check("poses", [p for p in poses(ctx) if p in (9,)])
        ctx.step_ticks(5)
        y.check("left", y.get("Item.id", one("item")))

    return run


def _frog_spares(ctx: ScenarioContext) -> None:
    """Too big to be eaten."""
    y = yard(ctx)
    y.ask(f"summon slime {y.rel(4.5, 0, 0.5)} {{NoAI:1b,Size:1}}")
    y.ask(f"summon frog {y.rel(-3.5, 0, 0.5)} {{{mind(long_jump_cooling_down='6000')}}}")
    ctx.step_ticks(300)
    y.check("slime", y.count("slime"))


def _frog_lays_spawn(ctx: ScenarioContext) -> None:
    y = pool(ctx)
    for x in (-1.5, 1.5):
        y.ask(f"summon frog {y.rel(x, 2, 6.5)} {{InLove:600,{mind(long_jump_cooling_down='6000')}}}")
    laid = lambda: any("pass" in s for s in y.ask(f"execute if blocks {y.rel(-7, 2, -7)} {y.rel(7, 2, 3)} {y.rel(-7, 30, -7)} all")) is False
    y.check("lays", y.until(laid, 2400, 20))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "lay_spawn"))
    y.check("frogs", [y.count("frog"), y.count("tadpole")])


def _frog_jumps(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    for x, z in ((-4, -4), (4, 4), (-4, 4), (4, -4)):
        ctx.fill(x - 1, 0, z - 1, x + 1, 0, z + 1, "stone")
    y.ask(f"summon frog {y.rel(0.5, 0, 0.5)} {{{mind(long_jump_cooling_down='5')}}}")
    y.check("jumps", y.until(lambda: 6 in poses(ctx), 6000))
    ctx.step_ticks(40)
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "frog.long_jump"))


def _frog_croaks(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    y.ask(f"summon frog {y.rel(0.5, 0, 0.5)} {{{mind(long_jump_cooling_down='60000')}}}")
    y.check("croaks", y.until(lambda: 8 in poses(ctx), 2400))


def _frog_leaves_water(ctx: ScenarioContext) -> None:
    y = pool(ctx)
    y.ask(f"summon frog {y.rel(0.5, 0.5, -1.5)} {{{mind(long_jump_cooling_down='60000')}}}")
    c = ctx
    dry = lambda: y.count("frog", f",x={c.ox - 7},y={c.oy + 2},z={c.oz + 4},dx=14,dy=2,dz=3") > 0
    y.check("lands", y.until(dry, 900))


def _tadpole_swims(ctx: ScenarioContext) -> None:
    y = pool(ctx)
    y.ask(f"summon tadpole {y.rel(3.5, 0.5, -3.5)}")
    start = [f"{ctx.ox + 3.5}d"]
    moved = lambda: start[0] not in y.get("Pos[0]", one("tadpole"))
    y.check("moves", y.until(moved, 400))
    ctx.ask(f"tp {ME} {y.rel(-5.5, 1, -5.5)}")
    ctx.give("slime_ball")
    ctx.select_hotbar_item("slime_ball")
    y.check("tempted", y.until(_near(y, "tadpole", -5.5, -5.5, 4, 1), 600))


def _tadpole_grows(ctx: ScenarioContext) -> None:
    y = pool(ctx)
    y.ask(f"summon tadpole {y.rel(3.5, 0.5, -3.5)} {{Age:23990}}")
    ctx.step_ticks(15)
    y.check("frog", [y.count("tadpole"), y.count("frog")])
    y.check("memories", [m for m in memories(y, "frog") if "jump" in m])
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "grow_up"))


# ---------------------------------------------------------------------------------------------
# Allays
# ---------------------------------------------------------------------------------------------


def _allay_fetches(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    ctx.ask(f"gamemode survival {ME}")
    ctx.ask(f"tp {ME} {y.rel(-5.5, 0, 0.5)}")
    y.ask(f"summon allay {y.rel(4.5, 1, 0.5)} {{equipment:{{mainhand:{{id:stone,count:1}}}}}}")
    ctx.step_ticks(5)
    y.ask(f"summon item {y.rel(6.5, 0, 6.5)} {{Item:{{id:stone,count:3}},PickupDelay:0s}}")
    y.ask(f"summon item {y.rel(6.5, 0, -6.5)} {{Item:{{id:dirt,count:3}},PickupDelay:0s}}")
    y.check("takes", y.until(lambda: "stone" in y.get("Inventory", one("allay")), 600))
    y.check("bag", y.get("Inventory", one("allay")))
    y.check("leaves", y.count("item"))


def _allay_note(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    y.ask(f"setblock {y.rel(-5, 0, -5)} note_block")
    y.ask(f"summon allay {y.rel(4.5, 1, 0.5)} {{equipment:{{mainhand:{{id:stone,count:1}}}},Inventory:[{{id:stone,count:2}}]}}")
    ctx.step_ticks(5)
    ctx.bot.events.clear()
    y.ask(f"setblock {y.rel(-5, 0, -4)} redstone_block")
    ctx.step_ticks(20)
    y.check("likes", y.get('Brain.memories."minecraft:liked_noteblock"', one("allay")).split("contents")[-1].count("pos"))
    y.check("waits", y.has('Brain.memories."minecraft:liked_noteblock_cooldown_ticks"', one("allay"))())
    y.check("brings", y.until(lambda: y.count("item") > 0, 300, 5))
    ctx.step_ticks(20)
    y.check("near", y.until(_near(y, "item", -4.5, -4.5, 4), 40, 5))
    y.check("one", y.get("Item", one("item")))
    y.check("cooldown", y.has('Brain.memories."minecraft:item_pickup_cooldown_ticks"', one("allay"))())
    ctx.step_ticks(620)
    y.check("forgets", y.has('Brain.memories."minecraft:liked_noteblock"', one("allay"))())


def _allay_dances(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    ctx.ask(f"gamemode survival {ME}")
    y.ask(f"summon allay {y.rel(1.5, 1, 2.5)} {{NoAI:0b}}")
    ctx.step_ticks(3)
    dances = lambda: any(e["type"] == "entity_data" and e["entries"].get("16") is True for e in ctx.bot.events)
    stops = lambda: any(e["type"] == "entity_data" and e["entries"].get("16") is False for e in ctx.bot.events)
    y.ask(f"setblock {y.rel(2, 0, 2)} jukebox")
    y.ask(f"item replace block {y.rel(2, 0, 2)} container.0 with music_disc_cat")
    y.check("dances", y.until(dances, 60, 5))
    y.ask(f"item replace block {y.rel(2, 0, 2)} container.0 with air")
    y.check("stops", y.until(stops, 60, 5))


# ---------------------------------------------------------------------------------------------
# Sniffers
# ---------------------------------------------------------------------------------------------


def _sniffer_digs(ctx: ScenarioContext) -> None:
    y = yard(ctx, "grass_block")
    y.ask(f"summon sniffer {y.rel(0.5, 0, 0.5)}")
    y.check("digs", y.until(lambda: 63 in told(ctx, 63), 6000, 40))
    y.check("finds", y.until(lambda: y.count("item") > 0, 200, 10))
    item = y.get("Item.id", one("item"))
    y.check("seed", "torchflower_seeds" in item or "pitcher_pod" in item)
    y.check("explored", y.until(y.has('Brain.memories."minecraft:sniffer_explored_positions"', one("sniffer")), 200, 10))
    y.check("rests", y.has('Brain.memories."minecraft:sniff_cooldown"', one("sniffer"))())
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "sniffer.sniffing", "sniffer.drop_seed", "digging_stop"))


def _sniffer_happy(ctx: ScenarioContext) -> None:
    """On stone there is nothing to dig for."""
    y = yard(ctx, "stone")
    y.ask(f"summon sniffer {y.rel(0.5, 0, 0.5)}")
    y.check("sniffs", y.until(lambda: {"entity.sniffer.scenting", "entity.sniffer.sniffing"} <= set(sounds(ctx, "sniffer.sc", "sniffer.sn")), 6000, 40))
    y.check("never_digs", told(ctx, 63))


def get_scenarios() -> list[Scenario]:
    def make(name: str, run: Callable[[ScenarioContext], None]) -> Scenario:
        return Scenario(id=f"beast_{name}", category="beasts", description=f"Animals: {name.replace('_', ' ')}", run_fn=run)

    out = [make(f"{k}_tempted", _tempt(k, f)) for k, f in FOODS.items()]
    out += [make(f"{k}_panics", _panic(k)) for k in ("goat", "camel", "sniffer", "armadillo", "frog", "allay")]
    out += [make(f"{k}_breeds", _breed(k)) for k in ("goat", "camel", "sniffer", "armadillo")]
    out += [make(f"{k}_child", _child(k)) for k in ("goat", "camel", "armadillo")]
    out += [
        make("experience", _experience),
        make("goat_jumps", _goat_jumps),
        make("goat_rams", _goat_rams),
        make("goat_loses_horn", _goat_loses_horn),
        make("armadillo_rolls", _armadillo_rolls),
        make("armadillo_sheds", _armadillo_sheds),
        make("camel_sits", _camel_sits),
        make("camel_gets_up", _camel_gets_up),
        make("axolotl_hunts", _axolotl_hunts),
        make("axolotl_plays_dead", _axolotl_plays_dead),
        make("axolotl_finds_water", _axolotl_finds_water),
        make("frog_eats_slime", _frog_eats("slime", "Size:0", '"minecraft:temperate"')),
        make("frog_eats_magma", _frog_eats("magma_cube", "Size:0", '"minecraft:warm"')),
        make("frog_spares", _frog_spares),
        make("frog_lays_spawn", _frog_lays_spawn),
        make("frog_jumps", _frog_jumps),
        make("frog_croaks", _frog_croaks),
        make("frog_leaves_water", _frog_leaves_water),
        make("tadpole_swims", _tadpole_swims),
        make("tadpole_grows", _tadpole_grows),
        make("allay_fetches", _allay_fetches),
        make("allay_note", _allay_note),
        make("allay_dances", _allay_dances),
        make("sniffer_digs", _sniffer_digs),
        make("sniffer_happy", _sniffer_happy),
    ]
    return out
