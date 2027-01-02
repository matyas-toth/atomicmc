"""What single animals and monsters do with themselves: errands to blocks, stalking, doors, shoulders, and whom their children take after."""

from __future__ import annotations

import re
from typing import Callable

from harness.dsl import Scenario, ScenarioContext
from scenarios.beasts import ME, one, sounds, told, yard
from scenarios.villagers import Yard

KEPT = "PersistenceRequired:1b"


def _uuid(y: Yard, who: str) -> str:
    l = re.findall(r"\[I;[^\]]*\]", y.get("UUID", who))
    return l[-1] if l else "[I;0,0,0,0]"


def _is(y: Yard, x: int, h: int, z: int, block: str) -> bool:
    return any("pass" in s.lower() for s in y.ask(f"execute if block {y.rel(x, h, z)} {block}"))


def _number(y: Yard, path: str, who: str) -> float:
    l = re.findall(r"-?\d+(?:\.\d+)?", y.get(path, who).split(")")[0].split(",")[-1])
    return float(l[-1]) if l else -1.0


def _close(y: Yard, kind: str, x: float, h: float, z: float, r: float) -> bool:
    return any("pass" in s.lower() for s in y.ask(f"execute positioned {y.rel(x, h, z)} if entity @e[type={kind},distance=..{r}]"))


# Foxes


def _fox_mouth(ctx: ScenarioContext) -> None:
    """They pick up what lies about, prefer food, and eat it in the end."""
    y = yard(ctx)
    held = lambda: re.findall(r'id: ?"(?:minecraft:)?(\w+)"', y.get("equipment.mainhand", one("fox")))
    y.ask(f"summon fox {y.rel(0.5, 0, 0.5)} {{{KEPT},CanPickUpLoot:1b}}")
    ctx.step_ticks(5)
    y.ask(f"summon item {y.rel(3.5, 0, 0.5)} {{Item:{{id:stick,count:3}},PickupDelay:0}}")
    y.check("takes", [y.until(lambda: held() == ["stick"], 600), y.get("equipment.mainhand.count", one("fox")).split()[-1:]])
    y.check("leaves_two", y.until(lambda: y.count("item") == 1, 60))
    y.ask("kill @e[type=item]")
    y.ask(f"summon item {y.rel(-3.5, 0, 0.5)} {{Item:{{id:apple}},PickupDelay:0}}")
    y.ask(f"tp @e[type=fox] {y.rel(-3.5, 0, 0.5)}")
    y.check("rather_food", [y.until(lambda: held() == ["apple"], 200), y.until(lambda: y.count("item") == 1, 40)])
    y.ask("kill @e[type=item]")
    y.check("eats", y.until(lambda: held() == [], 900))


def _fox_berries(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    y.put(4, 0, 0, "sweet_berry_bush[age=3]")
    y.ask(f"summon fox {y.rel(0.5, 0, 0.5)} {{{KEPT}}}")
    y.check("picked", y.until(lambda: _is(y, 4, 0, 0, "sweet_berry_bush[age=1]"), 4000, 40))
    y.check("mouth", y.until(lambda: "sweet_berries" in y.get("equipment.mainhand", one("fox")), 60, 5))


def _fox_sleeps(ctx: ScenarioContext) -> None:
    """By day, under a roof, when nobody is around."""
    y = yard(ctx, time=6000)
    y.ask(f"fill {y.rel(-7, 4, -7)} {y.rel(7, 4, 7)} stone")
    y.ask(f"summon fox {y.rel(0.5, 0, 0.5)} {{{KEPT}}}")
    sleeps = y.reads("Sleeping", "1b", one("fox"))
    y.check("sleeps", y.until(sleeps, 2000))
    y.ask(f"summon chicken {y.rel(4.5, 0, 0.5)} {{{KEPT},NoAI:1b}}")
    y.check("wakes", y.until(lambda: not sleeps(), 60, 5))


def _fox_hunts(ctx: ScenarioContext) -> None:
    y = yard(ctx, time=14000)
    y.ask("time set 14000")
    for i in range(3):
        y.ask(f"summon fox {y.rel(-5.5, 0, i * 2 - 1.5)} {{{KEPT}}}")
    y.ask(f"summon chicken {y.rel(5.5, 0, 0.5)} {{{KEPT},NoAI:1b,Health:1f}}")
    y.check("caught", y.until(lambda: y.count("chicken") == 0, 4000, 40))
    y.check("carries", y.until(lambda: "id:" in y.get("equipment.mainhand", one("fox")) or y.count("item") > 0, 600))


def _fox_cubs(ctx: ScenarioContext) -> None:
    """Cubs trust whoever brought their parents together."""
    y = yard(ctx)
    me = _uuid(y, ME)
    for x in (0.5, 1.5):
        y.ask(f"summon fox {y.rel(x, 0, 0.5)} {{{KEPT},InLove:600,LoveCause:{me},Tags:[p],Type:snow}}")
    cub = one("fox", ",tag=!p")
    y.check("born", y.until(lambda: y.count("fox") == 3, 400, 10))
    y.check("trusts", [me in y.get("Trusted", cub), y.get("Type", cub)])
    y.check("rests", _number(y, "Age", one("fox", ",tag=p")) > 5000)


# Pandas


def _panda_eats(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    held = lambda: "bamboo" in y.get("equipment.mainhand", one("panda"))
    # A lazy one sits long enough to finish; others keep dropping it and taking it up again.
    y.ask(f"summon panda {y.rel(0.5, 0, 0.5)} {{{KEPT},CanPickUpLoot:1b,MainGene:lazy,HiddenGene:lazy}}")
    ctx.step_ticks(5)
    y.ask(f"summon item {y.rel(3.5, 0, 0.5)} {{Item:{{id:bamboo}},PickupDelay:0}}")
    y.check("takes", y.until(held, 1500))
    y.check("eats", y.until(lambda: not held() and y.count("item", ',nbt={Item:{id:"minecraft:bamboo"}}') == 0, 12000, 40))
    y.ask(f"summon item {y.rel(0.5, 0, 0.5)} {{Item:{{id:stick}},PickupDelay:0}}")
    y.ask(f"tp @e[type=panda] {y.rel(0.5, 0, 0.5)}")
    ctx.step_ticks(40)
    # Pandas sneeze slime balls.
    y.check("no_sticks", y.count("item", ',nbt={Item:{id:"minecraft:stick"}}'))


def _panda_love(ctx: ScenarioContext) -> None:
    """Without bamboo around they are not in the mood."""
    y = yard(ctx)
    for x in (0.5, 2.5):
        y.ask(f"summon panda {y.rel(x, 0, 0.5)} {{{KEPT},InLove:600,MainGene:lazy,HiddenGene:lazy}}")
    ctx.step_ticks(200)
    y.check("no_bamboo", y.count("panda"))
    y.ask("kill @e[type=panda]")
    ctx.step_ticks(25)
    y.put(0, 0, 3, "bamboo")
    for x in (0.5, 2.5):
        y.ask(f"summon panda {y.rel(x, 0, 0.5)} {{{KEPT},InLove:600,MainGene:normal,HiddenGene:normal}}")
    y.check("bamboo", y.until(lambda: y.count("panda") == 3, 900))


def _panda_sneezes(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    for i in range(6):
        y.ask(f"summon panda {y.rel(i - 2.5, 0, 0.5)} {{{KEPT},Age:-24000,MainGene:weak,HiddenGene:weak}}")
    ctx.bot.events.clear()
    y.check("sneezes", y.until(lambda: "entity.panda.sneeze" in sounds(ctx, "panda.sneeze"), 2000))
    y.check("before", sounds(ctx, "pre_sneeze"))


# Turtles, rabbits, cats


def _turtle_lays(ctx: ScenarioContext) -> None:
    y = yard(ctx, "sand")
    y.ask(f"summon turtle {y.rel(0.5, 0, 0.5)} {{{KEPT},has_egg:1b,home_pos:[I;{ctx.ox},{ctx.oy},{ctx.oz}]}}")
    ctx.bot.events.clear()
    found = lambda: any(_is(y, x, 0, z, "turtle_egg") for x in range(-7, 8) for z in range(-7, 8))
    y.check("lays", y.until(lambda: "0b" in y.get("has_egg", one("turtle")), 4000, 40))
    y.check("eggs", found())
    y.check("heard", sounds(ctx, "lay_egg"))


def _turtle_love(ctx: ScenarioContext) -> None:
    """One of them carries an egg; no young ones yet."""
    y = yard(ctx, "stone")
    me = _uuid(y, ME)
    for x in (0.5, 1.5):
        y.ask(f"summon turtle {y.rel(x, 0, 0.5)} {{{KEPT},InLove:600,LoveCause:{me}}}")
    eggs = lambda: y.count("turtle", ",nbt={has_egg:1b}")
    y.check("egg", y.until(lambda: eggs() == 1, 600, 10))
    y.check("turtles", y.count("turtle"))
    y.check("orbs", y.count("experience_orb") > 0)


def _rabbit_garden(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    for x in range(-2, 3):
        y.put(x, -1, 3, "farmland[moisture=7]")
        y.put(x, 0, 3, "carrots[age=7]")
    y.ask("gamerule randomTickSpeed 0")
    for i in range(3):
        y.ask(f"summon rabbit {y.rel(i - 0.5, 0, 0.5)} {{{KEPT},RabbitType:0}}")
    ripe = lambda: sum(_is(y, x, 0, 3, "carrots[age=7]") for x in range(-2, 3))
    y.check("raids", y.until(lambda: ripe() < 5, 5000, 40))
    y.ask("gamerule randomTickSpeed 3")


def _rabbit_killer(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    y.ask(f"summon rabbit {y.rel(0.5, 0, 0.5)} {{{KEPT},RabbitType:99}}")
    y.check("armor", y.ask(f"attribute {one('rabbit')} armor base get"))
    y.check("power", y.ask(f"attribute {one('rabbit')} attack_damage get"))
    y.ask(f"summon wolf {y.rel(4.5, 0, 0.5)} {{{KEPT},NoAI:1b}}")
    y.check("bites", y.until(lambda: _number(y, "Health", one("wolf")) < 8, 600))
    y.check("type", y.get("RabbitType", one("rabbit")))


def _cat_seat(ctx: ScenarioContext) -> None:
    """Chests and beds are there for cats."""
    y = yard(ctx)
    me = _uuid(y, ME)
    y.put(3, 0, 3, "chest")
    y.ask(f"summon cat {y.rel(0.5, 0, 0.5)} {{{KEPT},Owner:{me}}}")
    y.ask(f"tp {ME} {y.rel(-2.5, 0, 0.5)}")
    y.check("chest", y.until(lambda: _close(y, "cat", 3.5, 0.9, 3.5, 0.6), 6000, 20))
    y.put(3, 0, 3, "air")
    y.ask(f"setblock {y.rel(3, 0, -3)} red_bed[facing=north,part=foot]")
    y.ask(f"setblock {y.rel(3, 0, -4)} red_bed[facing=north,part=head]")
    on = lambda: _close(y, "cat", 3.5, 0.6, -2.5, 0.7) or _close(y, "cat", 3.5, 0.6, -3.5, 0.7)
    y.check("bed", y.until(on, 6000, 20))


# Monsters


def _zombie_eggs(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone", 18000)
    y.put(4, 0, 0, "turtle_egg[eggs=1]")
    y.ask(f"summon husk {y.rel(0.5, 0, 0.5)} {{{KEPT},IsBaby:0b}}")
    ctx.bot.events.clear()
    y.check("tramples", y.until(lambda: _is(y, 4, 0, 0, "air"), 4000, 40))
    y.check("heard", sounds(ctx, "egg_break"))


def _doors(y: Yard, block: str = "oak_door") -> None:
    y.ask(f"fill {y.rel(0, 0, -7)} {y.rel(0, 3, 7)} stone")
    y.ask(f"setblock {y.rel(0, 0, 0)} {block}[facing=east,half=lower]")
    y.ask(f"setblock {y.rel(0, 1, 0)} {block}[facing=east,half=upper]")


def _zombie_door(ctx: ScenarioContext) -> None:
    """Those that can break doors break them, but only when it is hard."""
    y = yard(ctx, "stone", 18000)
    for name, difficulty, able in (("normal", "normal", 1), ("unable", "hard", 0), ("hard", "hard", 1)):
        _doors(y)
        y.ask(f"difficulty {difficulty}")
        y.ask(f"summon villager {y.rel(4.5, 0, 0.5)} {{{KEPT},NoAI:1b,attributes:[{{id:max_health,base:900d}}],Health:900f}}")
        y.ask(f"summon husk {y.rel(-3.5, 0, 0.5)} {{{KEPT},IsBaby:0b,CanBreakDoors:{able}b,CanPickUpLoot:0b}}")
        ctx.bot.events.clear()
        y.check(name, y.until(lambda: _is(y, 0, 0, 0, "air"), 900 if name == "hard" else 400, 20))
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(22)
    y.check("events", sorted({e["event_id"] for e in ctx.bot.events if e["type"] == "level_event" and e["event_id"] in (1019, 1021)}))
    y.ask("difficulty normal")


def _johnny(ctx: ScenarioContext) -> None:
    """Here is Johnny."""
    y = yard(ctx, "stone", 18000)
    for name, tag in (("tame", ""), ("johnny", ",Johnny:1b")):
        y.ask(f"summon cow {y.rel(3.5, 0, 0.5)} {{{KEPT},NoAI:1b}}")
        y.ask(f"summon vindicator {y.rel(-2.5, 0, 0.5)} {{{KEPT},equipment:{{mainhand:{{id:iron_axe}}}}{tag}}}")
        y.check(name, y.until(lambda: y.count("cow") == 0, 300))
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(22)


# The sea


def _pool(y: Yard) -> None:
    y.ask(f"fill {y.rel(-7, 0, -7)} {y.rel(7, 3, 7)} water")


def _puffs(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    _pool(y)
    y.ask(f"summon pufferfish {y.rel(0.5, 1, 0.5)} {{{KEPT}}}")
    size = lambda: int(_number(y, "PuffState", one("pufferfish")))
    ctx.step_ticks(5)
    y.check("calm", size())
    ctx.bot.events.clear()
    y.ask(f"summon iron_golem {y.rel(1.5, 1, 0.5)} {{{KEPT},NoAI:1b}}")
    y.ask(f"execute as @e[type=pufferfish] at @s run tp @e[type=iron_golem] ~1.2 ~ ~")
    y.check("swells", y.until(lambda: size() > 0, 40, 2))
    y.check("heard", sounds(ctx, "blow_up"))
    y.check("stings", y.until(lambda: _number(y, "Health", one("iron_golem")) < 100, 60, 4))
    y.ask("kill @e[type=iron_golem]")
    y.check("shrinks", y.until(lambda: size() == 0, 600, 10))
    y.check("out", sounds(ctx, "blow_out"))


def _dolphin_dry(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.ask(f"summon dolphin {y.rel(0.5, 0, 0.5)} {{{KEPT},Moistness:30}}")
    ctx.step_ticks(20)
    y.check("moist", y.get("Moistness", one("dolphin")))
    ctx.step_ticks(20)
    y.check("dry", [y.get("Moistness", one("dolphin")), y.get("Health", one("dolphin"))])
    y.ask("kill @e[type=dolphin]")
    ctx.step_ticks(22)
    _pool(y)
    y.ask(f"fill {y.rel(-7, 4, -7)} {y.rel(7, 4, 7)} stone")
    y.ask(f"summon dolphin {y.rel(0.5, 1, 0.5)} {{{KEPT},Moistness:30}}")
    ctx.step_ticks(20)
    y.check("wet", [y.get("Moistness", one("dolphin")), y.get("Air", one("dolphin"))])
    y.ask(f"fill {y.rel(-7, 4, -7)} {y.rel(7, 4, 7)} air")


def _splashes(ctx: ScenarioContext) -> None:
    """Who falls into water is heard."""
    y = yard(ctx, "stone")
    # What the dead leave behind would fall in, too.
    y.ask("gamerule doMobLoot false")
    _pool(y)
    for kind in ("cow", "zombie", "slime", "iron_golem"):
        ctx.bot.events.clear()
        y.ask(f"summon {kind} {y.rel(0.5, 8, 0.5)} {{{KEPT},Silent:0b}}")
        ctx.step_ticks(30)
        ctx.bot.drain(0.05)
        y.check(kind, sounds(ctx, "splash"))
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(22)
    for name, line in (("item", f"summon item {y.rel(0.5, 8, 0.5)} {{Item:{{id:stone}}}}"), ("arrow", f"summon arrow {y.rel(0.5, 8, 0.5)} {{Motion:[0d,-1d,0d]}}")):
        ctx.bot.events.clear()
        y.ask(line)
        ctx.step_ticks(30)
        ctx.bot.drain(0.05)
        y.check(name, sounds(ctx, "splash"))
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(3)
    y.ask("gamerule doMobLoot true")


# On and behind each other


def _shoulder(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    me = _uuid(y, ME)
    y.ask(f"gamemode survival {ME}")
    y.ask(f"tp {ME} {y.rel(0.5, 0, 0.5)}")
    y.ask(f"summon parrot {y.rel(1.5, 0, 0.5)} {{{KEPT},Owner:{me},Variant:3}}")
    y.check("lands", y.until(y.has("ShoulderEntityLeft", ME), 6000))
    who = y.get("ShoulderEntityLeft", ME)
    y.check("sits", ["parrot" in who, "Variant: 3" in who, me.replace(" ", "") in who.replace(" ", "")])
    ctx.step_ticks(25)
    y.ask(f"gamemode creative {ME}")
    y.ask(f"gamemode spectator {ME}")
    y.check("leaves", [y.until(lambda: y.count("parrot") == 1, 60), y.get("Variant", one("parrot"))])
    y.check("free", y.get("ShoulderEntityLeft", ME))
    y.ask(f"gamemode creative {ME}")


def _shoulder_kept(ctx: ScenarioContext) -> None:
    """Whoever sits on a shoulder leaves the game with its owner and comes back too."""
    y = yard(ctx)
    me = _uuid(y, ME)
    y.ask(f"gamemode survival {ME}")
    y.ask(f"tp {ME} {y.rel(0.5, 0, 0.5)}")
    y.ask(f"summon parrot {y.rel(1.5, 0, 0.5)} {{{KEPT},Owner:{me},Variant:2,Health:4f}}")
    y.check("lands", y.until(y.has("ShoulderEntityLeft", ME), 6000))
    ctx.restart_and_reconnect()
    who = y.get("ShoulderEntityLeft", ME)
    y.check("sits", ["parrot" in who, "Variant: 2" in who, "Health: 4.0f" in who])
    y.check("not_beside", y.count("parrot"))
    ctx.step_ticks(25)
    y.ask(f"gamemode spectator {ME}")
    y.check("leaves", [y.until(lambda: y.count("parrot") == 1, 60), y.get("Variant", one("parrot"))])
    y.ask(f"gamemode creative {ME}")


def _hive_blown_up(ctx: ScenarioContext) -> None:
    """Bees survive the end of their hive, and know who to blame."""
    y = yard(ctx, "obsidian")
    bee = "{entity_data:{id:bee,Health:10f},ticks_in_hive:0,min_ticks_in_hive:2400}"
    for name, rule in (("bees", "true"), ("no_drops", "false")):
        y.ask(f"gamerule doTileDrops {rule}")
        y.put(0, 1, 0, f"beehive{{bees:[{bee},{bee}]}}")
        y.ask(f"summon tnt {y.rel(0.5, 0, 0.5)} {{fuse:3,explosion_power:1f}}")
        ctx.step_ticks(5)
        y.check(name, [_is(y, 0, 1, 0, "air"), y.count("bee")])
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(22)
    y.ask("gamerule doTileDrops true")


def _cart_robbed(ctx: ScenarioContext) -> None:
    """Piglins mind when a chest on wheels is broken, a plain cart is nobody's gold."""
    y = yard(ctx, "stone")
    y.ask(f"gamemode survival {ME}")
    y.ask(f"effect give {ME} resistance infinite 4 true")
    angry = lambda: y.has("Brain.memories.minecraft:angry_at", one("piglin"))()
    for name, kind in (("plain", "minecart"), ("chest", "chest_minecart"), ("boat", "oak_chest_boat")):
        y.ask(f"tp {ME} {y.rel(0.5, 0, -1.5)} 0 20")
        y.ask(f"item replace entity {ME} armor.head with golden_helmet[unbreakable={{}}]")
        y.ask(f"summon piglin {y.rel(4.5, 0, 3.5)} {{{KEPT},IsImmuneToZombification:1b,CannotHunt:1b}}")
        y.ask(f"summon {kind} {y.rel(0.5, 0, 0.5)}")
        ctx.step_ticks(30)
        y.check(f"{name}_before", angry())
        y.ask(f"damage {one(kind)} 10 player_attack by {ME}")
        ctx.step_ticks(3)
        y.check(name, [y.count(kind), angry()])
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(22)
    y.ask(f"effect clear {ME}")
    y.ask(f"gamemode creative {ME}")


def _flaps(ctx: ScenarioContext) -> None:
    """Sculk hears wings."""
    y = yard(ctx, "stone")
    ctx.ask("gamerule doMobLoot false")
    for name, line in (
        ("chicken", "summon chicken {} {{PersistenceRequired:1b}}"),
        ("parrot", "summon parrot {} {{PersistenceRequired:1b}}"),
        ("bee", "summon bee {} {{PersistenceRequired:1b}}"),
        ("cow", "summon cow {} {{PersistenceRequired:1b,NoGravity:1b}}"),
    ):
        # Wool below, so that nobody is heard to land.
        y.ask(f"fill {y.rel(-2, 0, -2)} {y.rel(2, 0, 2)} white_wool")
        y.put(0, 0, 5, "sculk_sensor")
        ctx.step_ticks(3)
        y.ask(line.format(y.rel(0.5, 7, 3.5)))
        heard = lambda: (re.findall(r"-?\d+", y.ask(f"data get block {y.rel(0, 0, 5)} last_vibration_frequency")[-1]) or ["?"])[-1]
        l = []
        for _ in range(12):
            ctx.step_ticks(1)
            l.append(heard())
        y.check(name, sorted(set(l) - {"0"}))
        y.ask("kill @e[type=!player]")
        y.put(0, 0, 5, "air")
        ctx.step_ticks(42)


def _caravan(ctx: ScenarioContext) -> None:
    """Llamas line up behind one on a lead."""
    y = yard(ctx)
    y.put(6, 0, 6, "oak_fence")
    y.ask(f"summon llama {y.rel(4.5, 0, 4.5)} {{{KEPT},Tags:[first],leash:[I;{ctx.ox + 6},{ctx.oy},{ctx.oz + 6}]}}")
    y.ask(f"summon llama {y.rel(-4.5, 0, -4.5)} {{{KEPT},Tags:[second]}}")
    close = lambda: any("pass" in s.lower() for s in y.ask("execute at @e[tag=first] if entity @e[tag=second,distance=..4]"))
    y.check("follows", y.until(close, 400, 10))
    ctx.step_ticks(200)
    y.check("stays", close())


def _strider(ctx: ScenarioContext) -> None:
    """Lava carries it and keeps it warm."""
    y = yard(ctx, "stone")
    who = one("strider")
    y.ask(f"summon strider {y.rel(0.5, 0, 0.5)} {{{KEPT}}}")
    ctx.step_ticks(10)
    y.check("cold", y.ask(f"attribute {who} movement_speed get"))
    y.ask("kill @e[type=strider]")
    ctx.step_ticks(22)
    y.ask(f"fill {y.rel(-7, 0, -7)} {y.rel(7, 1, 7)} lava")
    y.ask(f"summon strider {y.rel(0.5, 3, 0.5)} {{{KEPT}}}")
    ctx.step_ticks(40)
    y.check("warm", y.ask(f"attribute {who} movement_speed get"))
    y.check("height", _number(y, "Pos[1]", who) - ctx.oy)
    y.check("stands", y.get("OnGround", who))
    y.ask("kill @e[type=strider]")
    ctx.step_ticks(2)
    y.ask(f"summon strider {y.rel(0.5, 0, 0.5)} {{{KEPT}}}")
    y.check("comes_up", y.until(lambda: _number(y, "Pos[1]", who) - ctx.oy == 1.5, 200, 5))


# Whom they take after


def _pair(y: Yard, a: str, b: str, ticks: int = 500) -> None:
    for x, (kind, nbt) in ((0.5, a.split(" ", 1)), (1.5, b.split(" ", 1))):
        y.ask(f"summon {kind} {y.rel(x, 0, 0.5)} {{{KEPT},InLove:600,Tags:[p],{nbt}}}")
    y.until(lambda: y.count("*", ",tag=!p,type=!player,type=!experience_orb,type=!item,distance=..30") > 0, ticks, 10)


def _heirs(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    me = _uuid(y, ME)
    child = "@e[tag=!p,type=!player,type=!experience_orb,type=!item,limit=1]"
    for name, a, b, look in (
        ("mule", "horse Tame:1b", "donkey Tame:1b", ("Age",)),
        ("mule_too", "donkey Tame:1b", "horse Tame:1b", ("Age",)),
        ("wild_horses", "horse Tame:0b", "horse Tame:0b", ()),
        ("sheep_orange", "sheep Color:14b", "sheep Color:4b", ("Color", "Sheared")),
        ("sheep_gray", "sheep Color:0b", "sheep Color:15b,Sheared:1b", ("Color", "Sheared")),
        ("cats", f"cat Owner:{me},variant:black,CollarColor:11b", f"cat Owner:{me},variant:black,CollarColor:0b", ("variant", "CollarColor")),
        ("strays", "cat variant:black", "cat variant:black", ()),
        ("wolves", f"wolf Owner:{me},variant:pale,CollarColor:14b", f"wolf Owner:{me},variant:pale,CollarColor:14b", ("variant", "CollarColor")),
        ("cows", "cow variant:cold", "cow variant:cold", ("variant",)),
        ("mooshrooms", "mooshroom Type:brown", "mooshroom Type:brown", ("Type",)),
        ("cow_and_mooshroom", "cow Age:0", "mooshroom Age:0", ()),
        ("llamas", "llama Tame:1b,Variant:2,Strength:1", "llama Tame:1b,Variant:2,Strength:1", ("Variant",)),
        ("horses", "horse Tame:1b,Variant:0", "horse Tame:1b,Variant:0", ("Tame",)),
    ):
        _pair(y, a, b, 500 if look else 120)
        kinds = [k for k in ("horse", "donkey", "mule", "sheep", "cat", "wolf", "cow", "mooshroom", "llama") if y.count(k, ",tag=!p,distance=..30")]
        y.check(name, [kinds, [y.get(k, child) if k != "Age" else _number(y, k, child) < -23000 for k in look]])
        if name in ("cats", "wolves"):
            y.check(f"{name}_owner", me in y.get("Owner", child))
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(22)


def get_scenarios() -> list[Scenario]:
    def make(name: str, run: Callable[[ScenarioContext], None]) -> Scenario:
        return Scenario(id=f"habits_{name}", category="habits", description=f"Habits: {name.replace('_', ' ')}", run_fn=run)

    return [
        make("fox_mouth", _fox_mouth),
        make("fox_berries", _fox_berries),
        make("fox_sleeps", _fox_sleeps),
        make("fox_hunts", _fox_hunts),
        make("fox_cubs", _fox_cubs),
        make("panda_eats", _panda_eats),
        make("panda_love", _panda_love),
        make("panda_sneezes", _panda_sneezes),
        make("turtle_lays", _turtle_lays),
        make("turtle_love", _turtle_love),
        make("rabbit_garden", _rabbit_garden),
        make("rabbit_killer", _rabbit_killer),
        make("cat_seat", _cat_seat),
        make("zombie_eggs", _zombie_eggs),
        make("zombie_door", _zombie_door),
        make("johnny", _johnny),
        make("puffs", _puffs),
        make("dolphin_dry", _dolphin_dry),
        make("splashes", _splashes),
        make("shoulder", _shoulder),
        make("hive_blown_up", _hive_blown_up),
        make("cart_robbed", _cart_robbed),
        make("flaps", _flaps),
        make("caravan", _caravan),
        make("strider", _strider),
        make("heirs", _heirs),
        Scenario(id="habits_shoulder_kept", category="habits", description="Habits: shoulder kept", run_fn=_shoulder_kept, needs_fresh_server=True),
    ]
