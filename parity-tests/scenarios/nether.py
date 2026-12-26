"""Piglins, brutes, hoglins and zoglins, and what mobs pick up and put on."""

from __future__ import annotations

import re
from typing import Callable

from harness.dsl import Scenario, ScenarioContext
from scenarios.beasts import FOE, ME, memories, mind, one, sounds, told, yard, _near
from scenarios.villagers import Yard

SAFE = "IsImmuneToZombification:1b"


def _yard(ctx: ScenarioContext, floor: str = "netherrack") -> Yard:
    y = yard(ctx, floor, 18000)
    ctx.ask("gamerule mobGriefing true")
    ctx.ask("gamerule doMobLoot false")
    return y


def _item(y: Yard, item: str, x: float, z: float, count: int = 1, more: str = "") -> None:
    y.ask(f"summon item {y.rel(x, 0, z)} {{Item:{{id:{item},count:{count}{more}}},PickupDelay:0s}}")


def _hurts(y: Yard, who: str) -> Callable[[], bool]:
    def test() -> bool:
        n = re.findall(r"(\d+\.?\d*)f\)$", y.get("Health", who))
        return bool(n) and float(n[-1]) < 900

    return test


def _mem(y: Yard, kind: str, name: str) -> Callable[[], bool]:
    return y.has(f'Brain.memories."minecraft:{name}"', one(kind))


# ---------------------------------------------------------------------------------------------
# Piglins
# ---------------------------------------------------------------------------------------------


def _barters(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    y.ask(f"summon piglin {y.rel(-0.5, 0, 0.5)} {{{SAFE}}}")
    ctx.step_ticks(25)
    ctx.bot.events.clear()
    _item(y, "gold_ingot", 2.5, 0.5, 2)
    p = one("piglin")
    y.check("takes", y.until(lambda: "gold_ingot" in y.get("equipment.offhand", p), 200, 5))
    y.check("one", y.get("equipment.offhand", p))
    y.check("left", y.get("Item.count", one("item")))
    y.check("admires", _mem(y, "piglin", "admiring_item")())
    ctx.step_ticks(60)
    y.check("still", y.get("equipment.offhand", p))
    y.check("gives", y.until(lambda: y.count("item", ",nbt=!{Item:{id:\"minecraft:gold_ingot\"}}") > 0, 200, 5))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "piglin.admiring"))


def _picks_up(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    for name, held, item, count in (
        ("nuggets", "", "gold_nugget", 5),
        ("helmet", "", "golden_helmet", 1),
        ("iron_helmet", 'head:{id:golden_helmet,count:1}', "iron_helmet", 1),
        ("sword", 'mainhand:{id:stone_sword,count:1}', "golden_sword", 1),
        ("stone_sword", 'mainhand:{id:golden_sword,count:1}', "diamond_sword", 1),
        ("crossbow", "", "crossbow", 1),
        ("pork", "", "cooked_porkchop", 2),
        ("dirt", "", "dirt", 3),
        ("block", "", "gold_block", 2),
        ("torch", "", "soul_torch", 1),
        ("clock", "", "clock", 1),
    ):
        ctx.ask("kill @e[type=!player]")
        ctx.step_ticks(22)
        ctx.ask("kill @e[type=item]")
        y.ask(f"summon piglin {y.rel(0.5, 0, 0.5)} {{{SAFE},Silent:1b,equipment:{{{held}}}}}")
        ctx.step_ticks(2)
        _item(y, item, 1.3, 0.5, count)
        ctx.step_ticks(30)
        p = one("piglin")
        y.check(name, [y.get(k, p).split("entity.minecraft.piglin, ")[-1] for k in ("equipment", "Inventory")] + [y.count("item")])


def _fights_bare(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    ctx.ask(f"gamemode survival {ME}")
    ctx.ask(f"effect give {ME} resistance infinite 4 true")
    ctx.ask(f"item replace entity {ME} armor.feet with golden_boots")
    y.ask(f"summon piglin {y.rel(2.5, 0, 2.5)} {{{SAFE},equipment:{{mainhand:{{id:golden_sword,count:1}}}}}}")
    ctx.step_ticks(80)
    y.check("spares", _mem(y, "piglin", "angry_at")() or 4 in told(ctx, 4))
    ctx.ask(f"item replace entity {ME} armor.feet with air")
    ctx.bot.events.clear()
    hit = lambda: any(e["type"] == "damage_event" for e in ctx.bot.events)
    y.check("attacks", y.until(hit, 400, 5))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "piglin.angry"))


def _angry_for_gold(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    ctx.ask(f"gamemode survival {ME}")
    ctx.ask(f"effect give {ME} resistance infinite 4 true")
    ctx.ask(f"item replace entity {ME} armor.feet with golden_boots")
    y.put(-5, 0, -6, "gold_block")
    y.ask(f"summon piglin {y.rel(2.5, 0, 2.5)} {{{SAFE},equipment:{{mainhand:{{id:golden_sword,count:1}}}}}}")
    ctx.ask(f"effect give {ME} haste infinite 100 true")
    ctx.ask(f"item replace entity {ME} weapon.mainhand with netherite_pickaxe")
    ctx.step_ticks(30)
    y.check("before", _mem(y, "piglin", "angry_at")())
    ctx.bot.send_dig(ctx.ox - 5, ctx.oy, ctx.oz - 6, 0, 1)
    ctx.step_ticks(3)
    ctx.bot.send_dig(ctx.ox - 5, ctx.oy, ctx.oz - 6, 2, 1)
    ctx.step_ticks(3)
    y.check("after", _mem(y, "piglin", "angry_at")())


def _hurt(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    for x in (1.5, 3.5):
        y.ask(f"summon piglin {y.rel(x, 0, 2.5)} {{{SAFE},Tags:[p{int(x)}],equipment:{{mainhand:{{id:golden_sword,count:1}}}}}}")
    y.ask(f"summon husk {y.rel(-3.5, 0, 2.5)} {{Tags:[foe],{FOE}}}")
    ctx.step_ticks(25)
    y.ask("damage @e[tag=p1,limit=1] 1 mob_attack by @e[tag=foe,limit=1]")
    ctx.step_ticks(1)
    angry = lambda k: y.has('Brain.memories."minecraft:angry_at"', f"@e[tag=p{k},limit=1]")()
    y.check("angry_1", angry(1))
    # Now and then they do not know each other yet.
    for _ in range(4):
        if angry(3):
            break
        ctx.step_ticks(25)
        y.ask("damage @e[tag=p1,limit=1] 1 mob_attack by @e[tag=foe,limit=1]")
        ctx.step_ticks(1)
    y.check("angry_3", angry(3))
    y.check("attacks", y.until(_hurts(y, "@e[tag=foe,limit=1]"), 300, 10))


def _baby_runs(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    y.ask(f"summon piglin {y.rel(0.5, 0, 0.5)} {{{SAFE},IsBaby:1b}}")
    y.ask(f"summon wither_skeleton {y.rel(4.5, 0, 0.5)} {{{FOE},Tags:[foe]}}")
    y.check("away", y.until(lambda: y.count("piglin", ",distance=..40") == 1 and not _near(y, "piglin", 4.5, 0.5, 8)(), 300, 10))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "piglin.retreat"))


def _shuns(what: str):
    def run(ctx: ScenarioContext) -> None:
        y = _yard(ctx)
        if what == "zombified":
            y.ask(f"summon zombified_piglin {y.rel(3.5, 0, 0.5)} {{NoAI:1b,Silent:1b}}")
        else:
            y.put(3, 0, 0, "soul_fire" if what == "fire" else "soul_torch")
        y.ask(f"summon piglin {y.rel(0.5, 0, 0.5)} {{{SAFE}}}")
        x = 3.5
        y.check("away", y.until(lambda: not _near(y, "piglin", x, 0.5, 6.5)(), 400, 10))

    return run


def _hunts(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    y.ask(f"summon hoglin {y.rel(3.5, 0, 0.5)} {{{SAFE},{FOE}}}")
    y.ask(f"summon piglin {y.rel(-2.5, 0, 0.5)} {{{SAFE},equipment:{{mainhand:{{id:golden_sword,count:1}}}}}}")
    y.check("angry", y.until(_mem(y, "piglin", "angry_at"), 100, 5))
    y.check("no_more", _mem(y, "piglin", "hunted_recently")())
    y.check("hurts", y.until(_hurts(y, one("hoglin")), 400, 10))


def _hunts_not(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    y.ask(f"summon hoglin {y.rel(3.5, 0, 0.5)} {{{SAFE},{FOE},CannotBeHunted:1b}}")
    y.ask(f"summon piglin {y.rel(-2.5, 0, 0.5)} {{{SAFE},equipment:{{mainhand:{{id:golden_sword,count:1}}}}}}")
    ctx.step_ticks(60)
    y.check("prey", _mem(y, "piglin", "angry_at")())
    y.ask("data merge entity @e[type=hoglin,limit=1] {CannotBeHunted:0b}")
    y.ask("data merge entity @e[type=piglin,limit=1] {CannotHunt:1b}")
    ctx.step_ticks(60)
    y.check("hunter", _mem(y, "piglin", "angry_at")())


def _celebrates(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    y.ask(f"summon hoglin {y.rel(2.5, 0, 0.5)} {{{SAFE},NoAI:1b,Silent:1b,Health:1f}}")
    y.ask(f"summon piglin {y.rel(-2.5, 0, 0.5)} {{{SAFE},equipment:{{mainhand:{{id:golden_sword,count:1}}}}}}")
    y.check("kills", y.until(lambda: y.count("hoglin") == 0, 400, 5))
    ctx.step_ticks(5)
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "piglin.celebrate"))
    y.check("rests", _mem(y, "piglin", "hunted_recently")())


def _shoots(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    y.ask(f"summon wither_skeleton {y.rel(5.5, 0, 0.5)} {{{FOE},Tags:[foe]}}")
    y.ask(f"summon piglin {y.rel(-2.5, 0, 0.5)} {{{SAFE},equipment:{{mainhand:{{id:crossbow,count:1}}}}}}")
    y.check("shoots", y.until(_hurts(y, "@e[tag=foe,limit=1]"), 400, 10))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "crossbow.shoot", "piglin.angry"))
    charged = [e["entries"]["18"] for e in ctx.bot.events if e["type"] == "entity_data" and "18" in e["entries"]]
    y.check("charging", True in charged)


def _zombifies(kind: str):
    def run(ctx: ScenarioContext) -> None:
        y = _yard(ctx)
        gear = "" if kind == "hoglin" else "equipment:{mainhand:{id:golden_sword,count:1}},"
        y.ask(f"summon {kind} {y.rel(0.5, 0, 0.5)} {{{gear}TimeInOverworld:280,CustomName:\"Bob\"}}")
        ctx.step_ticks(10)
        n = re.findall(r"(\d+)\)", y.get("TimeInOverworld", one(kind)))
        y.check("time", bool(n) and 288 <= int(n[-1]) <= 292)
        into = "zoglin" if kind == "hoglin" else "zombified_piglin"
        y.check("turns", y.until(lambda: y.count(into) == 1, 40, 5))
        y.check("one", y.count(kind))
        for k in ("CustomName", "equipment.mainhand", "active_effects[0].id"):
            y.check(k, y.get(k, one(into)))
        ctx.bot.drain(0.1)
        y.check("sounds", sounds(ctx, "converted"))

    return run


def _zombifies_not(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    y.ask(f"summon piglin {y.rel(0.5, 0, 0.5)} {{TimeInOverworld:290,{SAFE}}}")
    y.ask(f"summon hoglin {y.rel(3.5, 0, 0.5)} {{TimeInOverworld:290,NoAI:1b}}")
    ctx.step_ticks(30)
    y.check("there", [y.count("piglin"), y.count("hoglin")])
    y.check("time", [y.get("TimeInOverworld", one(k)) for k in ("piglin", "hoglin")])


# ---------------------------------------------------------------------------------------------
# Brutes, hoglins, zoglins
# ---------------------------------------------------------------------------------------------


def _brute(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    y.ask(f"summon piglin_brute {y.rel(2.5, 0, 2.5)}")
    ctx.step_ticks(2)
    home = y.get('Brain.memories."minecraft:home".value.pos', one("piglin_brute"))
    y.check("home", str(ctx.ox + 2) in home and str(ctx.oz + 2) in home)
    y.check("axe", y.get("equipment", one("piglin_brute")))
    ctx.ask(f"data merge entity @e[type=piglin_brute,limit=1] {{{SAFE}}}")
    ctx.ask(f"gamemode survival {ME}")
    ctx.ask(f"effect give {ME} resistance infinite 4 true")
    ctx.ask(f"item replace entity {ME} armor.feet with golden_boots")
    ctx.bot.events.clear()
    hit = lambda: any(e["type"] == "damage_event" for e in ctx.bot.events)
    y.check("attacks", y.until(hit, 400, 5))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "brute.angry"))


def _hoglin_attacks(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    ctx.ask(f"gamemode survival {ME}")
    ctx.ask(f"effect give {ME} resistance infinite 4 true")
    y.ask(f"summon hoglin {y.rel(2.5, 0, 2.5)} {{{SAFE}}}")
    y.check("strikes", y.until(lambda: 4 in told(ctx, 4), 400, 5))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "hoglin.attack", "hoglin.angry"))


def _hoglin_shuns(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    y.put(3, 0, 0, "warped_fungus")
    y.ask(f"summon hoglin {y.rel(0.5, 0, 0.5)} {{{SAFE}}}")
    y.check("away", y.until(lambda: not _near(y, "hoglin", 3.5, 0.5, 6.5)(), 600, 10))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "hoglin.angry", "hoglin.attack"))


def _hoglin_retaliates(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    for x in (1.5, 4.5):
        y.ask(f"summon hoglin {y.rel(x, 0, 2.5)} {{{SAFE},Tags:[h{int(x)}]}}")
    y.ask(f"summon husk {y.rel(-3.5, 0, 2.5)} {{Tags:[foe],{FOE}}}")
    ctx.step_ticks(25)
    y.ask("damage @e[tag=h1,limit=1] 1 mob_attack by @e[tag=foe,limit=1]")
    y.check("strikes", y.until(_hurts(y, "@e[tag=foe,limit=1]"), 300, 5))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "hoglin.attack", "hoglin.angry"))


def _hoglins_breed(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    for x in (-3.5, 3.5):
        y.ask(f"summon hoglin {y.rel(x, 0, 0.5)} {{InLove:600,Tags:[parent],{SAFE}}}")
    y.check("child", y.until(lambda: y.count("hoglin") > 2, 600))
    y.check("damage", y.ask("attribute @e[type=hoglin,limit=1,tag=!parent] attack_damage base get")[-1:])


def _zoglin_attacks(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    y.ask(f"summon creeper {y.rel(2.5, 0, 0.5)} {{{FOE},Tags:[creeper]}}")
    y.ask(f"summon cow {y.rel(5.5, 0, 0.5)} {{{FOE},Tags:[cow]}}")
    y.ask(f"summon zoglin {y.rel(-3.5, 0, 0.5)}")
    y.check("strikes", y.until(_hurts(y, "@e[tag=cow,limit=1]"), 400, 5))
    y.check("spares", y.get("Health", "@e[tag=creeper,limit=1]"))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "zoglin.attack", "zoglin.angry"))
    y.check("told", told(ctx, 4))


# ---------------------------------------------------------------------------------------------
# Gear
# ---------------------------------------------------------------------------------------------

GEAR = {
    "empty": ("zombie", "", "iron_sword", 1, ""),
    "stack": ("zombie", "", "dirt", 5, ""),
    "better": ("zombie", "mainhand:{id:stone_sword,count:1}", "iron_sword", 1, ""),
    "worse": ("zombie", "mainhand:{id:iron_sword,count:1}", "stone_sword", 1, ""),
    "same": ("zombie", "mainhand:{id:iron_sword,count:1}", "iron_sword", 1, ""),
    "worn_sword": ("zombie", "mainhand:{id:iron_sword,count:1,components:{damage:50}}", "iron_sword", 1, ""),
    "enchanted": ("zombie", "mainhand:{id:iron_sword,count:1}", "iron_sword", 1, ",components:{enchantments:{unbreaking:1}}"),
    "helmet": ("zombie", "", "iron_helmet", 1, ""),
    "better_helmet": ("zombie", "head:{id:iron_helmet,count:1}", "diamond_helmet", 1, ""),
    "worse_helmet": ("zombie", "head:{id:diamond_helmet,count:1},mainhand:{id:stone,count:1}", "iron_helmet", 1, ""),
    "helmet_in_hand": ("zombie", "head:{id:diamond_helmet,count:1}", "iron_helmet", 1, ""),
    "tough": ("zombie", "chest:{id:diamond_chestplate,count:1}", "netherite_chestplate", 1, ""),
    "cursed": ("zombie", "head:{id:iron_helmet,count:1,components:{enchantments:{binding_curse:1}}}", "diamond_helmet", 1, ""),
    "shield": ("zombie", "", "shield", 1, ""),
    "pumpkin": ("zombie", "", "carved_pumpkin", 3, ""),
    "elytra": ("zombie", "", "elytra", 1, ""),
    "ink": ("zombie", "", "glow_ink_sac", 1, ""),
    "bow": ("skeleton", "mainhand:{id:iron_sword,count:1}", "bow", 1, ""),
    "keeps_bow": ("skeleton", "mainhand:{id:bow,count:1}", "diamond_sword", 1, ""),
    "trident": ("drowned", "mainhand:{id:diamond_sword,count:1}", "trident", 1, ""),
    "wither_bow": ("wither_skeleton", "", "bow", 1, ""),
    "wither_sword": ("wither_skeleton", "", "diamond_sword", 1, ""),
    "pillager": ("pillager", "mainhand:{id:crossbow,count:1}", "diamond_axe", 1, ""),
    "creeper": ("creeper", "", "diamond_sword", 1, ""),
    "saddle": ("zombie", "", "saddle", 1, ""),
    "harness": ("zombie", "", "red_harness", 1, ""),
}


def _gear(names: list[str]):
    def run(ctx: ScenarioContext) -> None:
        y = _yard(ctx)
        for name in names:
            kind, held, item, count, more = GEAR[name]
            ctx.ask("kill @e[type=!player]")
            ctx.step_ticks(22)
            ctx.ask("kill @e[type=item]")
            y.ask(f"summon {kind} {y.rel(0.5, 0, 0.5)} {{CanPickUpLoot:1b,Silent:0b,equipment:{{{held}}},drop_chances:{{mainhand:1f,head:1f,chest:1f}},attributes:[{{id:movement_speed,base:0d}},{{id:follow_range,base:0d}}]}}")
            ctx.step_ticks(3)
            ctx.bot.events.clear()
            _item(y, item, 1.2, 0.5, count, more)
            ctx.step_ticks(4)
            left = sorted(s.split(", ")[-1] for s in {y.get("Item.id", f"@e[type=item,limit=1,sort={s}]") for s in ("nearest", "furthest")})
            ctx.bot.drain(0.1)
            y.check(name, [y.get("equipment", one(kind)).split(f"entity.minecraft.{kind}, ")[-1], left, y.get("PersistenceRequired", one(kind)).split(", ")[-1], sounds(ctx, "armor.equip", "item.shield", "item.elytra")])

    return run


def _picks_not(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    still = "attributes:[{id:movement_speed,base:0d},{id:follow_range,base:0d}]"
    y.ask(f"summon zombie {y.rel(0.5, 0, 0.5)} {{{still}}}")
    _item(y, "iron_sword", 1.2, 0.5)
    ctx.step_ticks(5)
    y.check("may_not", y.count("item"))
    y.ask("data merge entity @e[type=zombie,limit=1] {CanPickUpLoot:1b}")
    ctx.ask("gamerule mobGriefing false")
    ctx.step_ticks(5)
    y.check("no_griefing", y.count("item"))
    ctx.ask("gamerule mobGriefing true")
    ctx.step_ticks(5)
    y.check("then", y.count("item"))


def get_scenarios() -> list[Scenario]:
    def make(name: str, run: Callable[[ScenarioContext], None]) -> Scenario:
        return Scenario(id=f"nether_{name}", category="nether", description=f"Piglins and their like: {name.replace('_', ' ')}", run_fn=run)

    names = list(GEAR)
    return [
        make("piglin_barters", _barters),
        make("piglin_picks_up", _picks_up),
        make("piglin_fights_bare", _fights_bare),
        make("piglin_angry_for_gold", _angry_for_gold),
        make("piglin_hurt", _hurt),
        make("piglin_baby_runs", _baby_runs),
        make("piglin_shuns_zombified", _shuns("zombified")),
        make("piglin_shuns_torch", _shuns("torch")),
        make("piglin_hunts", _hunts),
        make("piglin_hunts_not", _hunts_not),
        make("piglin_celebrates", _celebrates),
        make("piglin_shoots", _shoots),
        make("piglin_zombifies", _zombifies("piglin")),
        make("brute_zombifies", _zombifies("piglin_brute")),
        make("hoglin_zombifies", _zombifies("hoglin")),
        make("zombifies_not", _zombifies_not),
        make("brute", _brute),
        make("hoglin_attacks", _hoglin_attacks),
        make("hoglin_shuns", _hoglin_shuns),
        make("hoglin_retaliates", _hoglin_retaliates),
        make("hoglins_breed", _hoglins_breed),
        make("zoglin_attacks", _zoglin_attacks),
        make("gear_hands", _gear(names[:7])),
        make("gear_armor", _gear(names[7:17])),
        make("gear_kinds", _gear(names[17:])),
        make("gear_rules", _picks_not),
    ]
