"""Recipes, the recipe book and advancements: what grids make, what clients are told about it and
what the commands say."""

from __future__ import annotations

import re
from typing import Any

from harness.dsl import DEFAULT_GAMERULES, Scenario, ScenarioContext
from harness.packet_view import View

from .entities import awake

BANNER = '{id:"white_banner",count:1,components:{banner_patterns:[{pattern:"cross",color:"red"}]}}'
BOOK = '{id:"written_book",count:1,components:{written_book_content:{title:"T",author:"A",pages:["one","two"]%s}}}'
STAR = '{id:"firework_star",count:1,components:{firework_explosion:{shape:"star",colors:[I;255]}}}'
SHULKER = '{id:"shulker_box",count:1,components:{container:[{slot:0,item:{id:"stone",count:3}}],custom_name:"Box"}}'
# Nine cells each, one letter per item
CRAFTS: dict[str, tuple[str, dict[str, str]]] = {
    "dye_armor": ("ab.......", {"a": "leather_boots", "b": "red_dye"}),
    "dye_armor_two": ("abc......", {"a": "leather_boots", "b": "red_dye", "c": "blue_dye"}),
    "dye_armor_dyed": ("ab.......", {"a": '{id:"leather_helmet",count:1,components:{dyed_color:255,damage:5}}', "b": "yellow_dye"}),
    "dye_two_armors": ("abc......", {"a": "leather_boots", "b": "red_dye", "c": "leather_boots"}),
    "banner_copy": ("ab.......", {"a": BANNER, "b": "white_banner"}),
    "banner_copy_other_color": ("ab.......", {"a": BANNER, "b": "red_banner"}),
    "banner_copy_two": ("ab.......", {"a": BANNER, "b": BANNER}),
    "book_copy": ("abb......", {"a": BOOK % "", "b": "writable_book"}),
    "book_copy_of_copy": ("ab.......", {"a": BOOK % ",generation:1", "b": "writable_book"}),
    "book_copy_too_old": ("ab.......", {"a": BOOK % ",generation:2", "b": "writable_book"}),
    "rocket": ("pg.......", {"p": "paper", "g": "gunpowder"}),
    "rocket_long": ("pggg.....", {"p": "paper", "g": "gunpowder"}),
    "rocket_too_long": ("pgggg....", {"p": "paper", "g": "gunpowder"}),
    "rocket_star": ("pgss.....", {"p": "paper", "g": "gunpowder", "s": STAR}),
    "star": ("gd.......", {"g": "gunpowder", "d": "red_dye"}),
    "star_everything": ("gdefht...", {"g": "gunpowder", "d": "red_dye", "e": "lime_dye", "f": "feather", "h": "glowstone_dust", "t": "diamond"}),
    "star_creeper": ("gdc......", {"g": "gunpowder", "d": "black_dye", "c": "creeper_head"}),
    "star_fade": ("sde......", {"s": STAR, "d": "white_dye", "e": "purple_dye"}),
    "repair": ("ab.......", {"a": '{id:"iron_pickaxe",count:1,components:{damage:200}}', "b": '{id:"iron_pickaxe",count:1,components:{damage:240}}'}),
    "repair_curse": ("ab.......", {
        "a": '{id:"iron_boots",count:1,components:{damage:100,enchantments:{vanishing_curse:1,protection:2}}}',
        "b": '{id:"iron_boots",count:1,components:{damage:20,enchantments:{binding_curse:1}}}'}),
    "repair_different": ("ab.......", {"a": "iron_pickaxe", "b": "iron_axe"}),
    "shield": ("ab.......", {"a": BANNER, "b": '{id:"shield",count:1,components:{damage:7}}'}),
    "shield_plain_banner": ("ab.......", {"a": "blue_banner", "b": "shield"}),
    "shield_decorated": ("ab.......", {"a": BANNER, "b": '{id:"shield",count:1,components:{banner_patterns:[{pattern:"cross",color:"red"}]}}'}),
    "tipped_arrows": ("aaaapaaaa", {"a": "arrow", "p": '{id:"lingering_potion",count:1,components:{potion_contents:{potion:"poison"}}}'}),
    "tipped_arrows_water": ("aaaapaaaa", {"a": "arrow", "p": "lingering_potion"}),
    "shulker_dye": ("ab.......", {"a": SHULKER, "b": "red_dye"}),
    "shulker_same_dye": ("ab.......", {"a": '{id:"red_shulker_box",count:1}', "b": "red_dye"}),
    "bundle_dye": ("ab.......", {"a": "bundle", "b": "blue_dye"}),
    "pot_bricks": (".b.b.b.b.", {"b": "brick"}),
    "pot_sherds": (".a.b.c.b.", {"a": "arms_up_pottery_sherd", "b": "brick", "c": "skull_pottery_sherd"}),
    "stew": ("rbo......", {"r": "red_mushroom", "b": "brown_mushroom", "o": "bowl"}),
    "stew_flower": ("rbof.....", {"r": "red_mushroom", "b": "brown_mushroom", "o": "bowl", "f": "allium"}),
    "cake": ("mmmsesww.", {"m": "milk_bucket", "s": "sugar", "e": "egg", "w": "wheat"}),
    "cake_right": ("mmmseswww", {"m": "milk_bucket", "s": "sugar", "e": "egg", "w": "wheat"}),
    "honey_block": ("hh.hh....", {"h": "honey_bottle"}),
    "axe_mirrored": (".ii.si.s.", {"i": "iron_ingot", "s": "stick"}),
    "axe": ("ii.is..s.", {"i": "iron_ingot", "s": "stick"}),
    "mixed_planks": ("ab.cd....", {"a": "oak_planks", "b": "birch_planks", "c": "crimson_planks", "d": "bamboo_planks"}),
    "map_copy": ("ab.......", {"a": '{id:"filled_map",count:1,components:{map_id:0}}', "b": "map"}),
    "nothing": ("ab.......", {"a": "dirt", "b": "stone"}),
    "enchanted_golden_apple": ("ggggagggg", {"g": "gold_block", "a": "apple"}),
}


def _crafts(name: str, cases: list[str]) -> Scenario:
    def run(ctx: ScenarioContext) -> None:
        awake(ctx)
        at = f"{ctx.ox + 2} {ctx.oy} {ctx.oz}"
        near = f"@e[type=item,x={ctx.ox + 2},y={ctx.oy},z={ctx.oz},distance=..6]"
        for case in cases:
            cells, items = CRAFTS[case]
            stack = lambda s: s if s.startswith("{") else f'{{id:"{s}",count:2}}'  # noqa: E731
            slots = ",".join(f"{{Slot:{i}b,{stack(items[c])[1:]}" for i, c in enumerate(cells) if c != ".")
            ctx.ask(f"setblock {at} air")
            ctx.ask(f"setblock {at} crafter[orientation=up_north]{{Items:[{slots}]}}")
            ctx.step_ticks(1)
            ctx.ask(f"setblock {ctx.ox + 3} {ctx.oy} {ctx.oz} redstone_block")
            ctx.step_ticks(6)
            got = ctx.ask(f"execute as {near} run data get entity @s Item")
            left = ctx.ask(f"data get block {at} Items")
            ctx.record_check(case, {"made": sorted(x for x in got if "commands.data" in x), "left": left})
            ctx.ask(f"setblock {ctx.ox + 3} {ctx.oy} {ctx.oz} air")
            ctx.ask(f"kill {near}")
            ctx.step_ticks(2)

    return Scenario(id=f"craft_special_{name}", category="recipes", description="What a crafter makes of special ingredients", run_fn=run)


def _view(ctx: ScenarioContext) -> View:
    v = View(ctx.bot, {ctx.bot.entity_id: "A"})
    v.books = True
    v.center = (ctx.ox, ctx.oy, ctx.oz)
    v.assume("A", (ctx.ox + 0.5, ctx.oy, ctx.oz + 0.5))
    return v


def _seen(ctx: ScenarioContext, view: View) -> dict[str, Any]:
    ctx.bot.drain(0.1)
    seen = view.take()
    quiet = [e for e in seen.get("events", []) if not (e[0] == "chat" and re.search(r"commands\.(random|recipe|advancement|item|clear|data)", str(e[1])))]
    return {k: v for k, v in {**seen, "events": sorted(quiet, key=str)}.items() if v and k in ("events", "slots")}


def _book(ctx: ScenarioContext) -> None:
    awake(ctx)
    me = ctx.bot.username
    ctx.ask(f"recipe take {me} *")
    view = _view(ctx)
    view.take()
    ctx.ask(f"recipe give {me} *")
    ctx.bot.drain(0.5)
    ctx.record_check("everything", _seen(ctx, view))


def _book_steps(ctx: ScenarioContext) -> None:
    awake(ctx)
    me = ctx.bot.username
    ctx.ask(f"recipe take {me} *")
    ctx.step_ticks(3)
    view = _view(ctx)
    view.take()
    for name, line in (
        ("give", f"recipe give {me} stick"),
        ("give_again", f"recipe give {me} minecraft:stick"),
        ("give_special", f"recipe give {me} repair_item"),
        ("give_unknown", f"recipe give {me} nonsense"),
        ("take", f"recipe take {me} stick"),
        ("take_again", f"recipe take {me} stick"),
        ("give_all_players", "recipe give @a furnace"),
        ("item", f"item replace entity {me} container.12 with honeycomb"),
        ("same_item", f"item replace entity {me} container.13 with honeycomb"),
        ("another_item", f"item replace entity {me} container.14 with oak_log"),
    ):
        said = ctx.ask(line)
        ctx.step_ticks(2)
        ctx.record_check(name, {"said": said, "seen": _seen(ctx, view)})


def _placing(ctx: ScenarioContext) -> None:
    """Clicks on recipes in the book, numbered as `recipe give` tells."""
    awake(ctx)
    me = ctx.bot.username
    view = _view(ctx)
    ctx.ask(f"recipe take {me} *")
    ids: dict[str, int] = {}
    for r in ("stick", "oak_planks", "furnace", "iron_ingot_from_smelting_iron_ore", "oak_door", "hopper", "crafting_table"):
        view.take()
        ctx.ask(f"recipe give {me} {r}")
        ctx.bot.drain(0.1)
        ids[r] = next((int(k) for e in view.take().get("events", []) if e[0] == "recipe_book_add" for k in e[1]), -1)
    ctx.record_check("ids", ids)
    items = {"container.0": "oak_planks 5", "container.9": "oak_planks 40", "container.10": "cobblestone 20", "container.11": "iron_ore 3",
             "container.12": "oak_log 2", "container.13": 'oak_planks[custom_name="X"] 10', "container.14": "iron_ingot 5"}
    for slot, item in items.items():
        ctx.ask(f"item replace entity {me} {slot} with {item}")
    ctx.step_ticks(2)
    view.take()

    def place(name: str, window: int, recipe: str, all_: bool = False) -> None:
        body = bytes(_varint(window) + _varint(ids[recipe]) + [int(all_)])
        ctx.bot._send_packet(0x26, body)
        ctx.bot.drain(0.05)
        ctx.step_ticks(2)
        ctx.record_check(name, {"seen": _seen(ctx, view), "inventory": ctx.ask(f"data get entity {me} Inventory")})

    place("own_stick", 0, "stick")
    place("own_stick_more", 0, "stick")
    place("own_table", 0, "crafting_table")
    place("own_furnace_too_big", 0, "furnace")
    place("own_unknown_window", 5, "stick")
    ctx.setblock(2, 0, 0, "crafting_table")
    ctx.setblock(2, 0, 2, "furnace")
    ctx.step_ticks(1)
    ctx.bot.send_place(ctx.ox + 2, ctx.oy, ctx.oz, face=1)
    ctx.step_ticks(2)
    view.take()
    wid = ctx.bot.open_window_id
    place("table_furnace", wid, "furnace")
    place("table_furnace_all", wid, "furnace", True)
    place("table_stick_all", wid, "stick", True)
    place("table_door", wid, "oak_door")
    place("table_hopper_ghost", wid, "hopper")
    ctx.ask(f"recipe take {me} stick")
    place("table_forgotten", wid, "stick")
    ctx.bot.send_container_close(wid)
    ctx.step_ticks(1)
    ctx.bot.send_place(ctx.ox + 2, ctx.oy, ctx.oz + 2, face=1)
    ctx.step_ticks(2)
    view.take()
    wid = ctx.bot.open_window_id
    place("furnace_ore", wid, "iron_ingot_from_smelting_iron_ore")
    place("furnace_ore_more", wid, "iron_ingot_from_smelting_iron_ore")
    place("furnace_ore_all", wid, "iron_ingot_from_smelting_iron_ore", True)


def _varint(v: int) -> list[int]:
    out = []
    while True:
        out.append(v & 0x7F | (0x80 if v > 0x7F else 0))
        v >>= 7
        if not v:
            return out


def _limited(ctx: ScenarioContext) -> None:
    awake(ctx)
    me = ctx.bot.username
    ctx.ask(f"recipe take {me} *")
    ctx.ask("gamerule doLimitedCrafting true")
    ctx.ask(f"item replace entity {me} container.0 with oak_planks 8")
    ctx.step_ticks(2)
    view = _view(ctx)
    ctx.ask(f"recipe take {me} *")

    def lay() -> None:
        ctx.bot.send_container_click(0, 36, button=0, mode=0)
        ctx.bot.send_container_click(0, 1, button=1, mode=0)
        ctx.bot.send_container_click(0, 3, button=1, mode=0)
        ctx.bot.send_container_click(0, 36, button=0, mode=0)
        ctx.step_ticks(2)

    lay()
    ctx.record_check("unknown", _seen(ctx, view)["slots"]["0"].get("0"))
    ctx.ask(f"recipe give {me} stick")
    lay()
    ctx.record_check("known", _seen(ctx, view)["slots"]["0"].get("0"))
    ctx.bot.send_container_click(0, 0, button=0, mode=1)
    ctx.step_ticks(2)
    ctx.record_check("taken", ctx.ask(f"data get entity {me} Inventory"))


ADVANCEMENTS = (
    ("grant_root", "advancement grant @s only story/root"),
    ("grant_again", "advancement grant @s only story/root"),
    ("revoke_root", "advancement revoke @s only story/root"),
    ("revoke_again", "advancement revoke @s only minecraft:story/root"),
    ("grant_until", "advancement grant @s until story/iron_tools"),
    ("grant_criterion", "advancement grant @s only adventure/kill_all_mobs zombie"),
    ("grant_criterion_again", "advancement grant @s only adventure/kill_all_mobs zombie"),
    ("grant_no_criterion", "advancement grant @s only adventure/kill_all_mobs cow"),
    ("revoke_criterion", "advancement revoke @s only adventure/kill_all_mobs zombie"),
    ("unknown", "advancement grant @s only story/nothing"),
    ("grant_from", "advancement grant @s from nether/brew_potion"),
    ("grant_through", "advancement grant @s through end/dragon_egg"),
    ("revoke_from", "advancement revoke @s from story/smelt_iron"),
    ("revoke_everything", "advancement revoke @s everything"),
    ("revoke_everything_again", "advancement revoke @s everything"),
    ("hidden", "advancement grant @s only adventure/arbalistic"),
    ("recipe", "advancement grant @s only recipes/decorations/chest"),
    ("experience", "advancement grant @s only adventure/bullseye"),
)


def _advancements(ctx: ScenarioContext) -> None:
    awake(ctx)
    ctx.step_ticks(2)
    ctx.ask("recipe take @s *")
    ctx.ask("advancement revoke @s everything")
    ctx.step_ticks(2)
    view = _view(ctx)
    view.take()
    for name, line in ADVANCEMENTS:
        said = ctx.ask(line)
        ctx.step_ticks(2)
        seen = _seen(ctx, view)
        ctx.record_check(name, {"said": said, "seen": seen})
    for name, body in (("tab", b"\0\x14minecraft:story/root"), ("tab_again", b"\0\x14minecraft:story/root"), ("tab_child", b"\0\x1aminecraft:story/mine_stone"), ("closed", b"\x01")):
        ctx.bot._send_packet(0x31, body)
        ctx.step_ticks(1)
        ctx.record_check(name, _seen(ctx, view))


# What a player does, or has done to them
DEEDS: dict[str, list[str]] = {
    "crafting_table": ["give @s crafting_table"],
    "stone_and_iron": ["give @s cobblestone", "give @s iron_ingot", "give @s iron_pickaxe"],
    "diamonds": ["give @s diamond", "give @s diamond_chestplate"],
    "lava": ["give @s lava_bucket"],
    "blaze": ["give @s blaze_rod", "give @s ancient_debris", "give @s crying_obsidian"],
    "ten_slots": [f"item replace entity @s container.{i} with dirt" for i in range(10)],
    "effects": ["effect give @s speed 10", "effect clear @s"],
    "all_effects": [f"effect give @s {e} 30" for e in "absorption bad_omen blindness conduit_power darkness dolphins_grace fire_resistance glowing haste "
                    "hero_of_the_village hunger infested invisibility jump_boost levitation mining_fatigue nausea night_vision oozing poison raid_omen "
                    "regeneration resistance slow_falling slowness speed strength trial_omen water_breathing weakness weaving wind_charged wither".split()],
    "water": ["setblock ~ ~ ~ water"],
    "kill_zombie": ["summon zombie ~2 ~ ~ {NoAI:1b,Tags:[z]}", "damage @e[tag=z,limit=1] 100 player_attack by @s"],
    "big_blow": ["summon cow ~2 ~ ~ {NoAI:1b,Tags:[z],attributes:[{id:max_health,base:500}],Health:500f}", "damage @e[tag=z,limit=1] 150 mace_smash by @s"],
    "die_by_zombie": ["summon zombie ~2 ~ ~ {NoAI:1b,Tags:[z]}", "damage @s 100 mob_attack by @e[tag=z,limit=1]"],
    "ride_with_goat": ["summon oak_boat ~2 ~ ~ {Tags:[z],Passengers:[{id:goat,NoAI:1b}]}", "ride @s mount @e[tag=z,limit=1]"],
}


def _deed(name: str, lines: list[str]) -> Scenario:
    def run(ctx: ScenarioContext) -> None:
        awake(ctx)
        ctx.step_ticks(2)
        ctx.ask("recipe take @s *")
        ctx.ask("advancement revoke @s everything")
        ctx.step_ticks(2)
        view = _view(ctx)
        view.take()
        for i, line in enumerate(lines):
            ctx.ask(line)
            ctx.step_ticks(2)
            told = [e for e in _seen(ctx, view).get("events", []) if e[0] == "update_advancements" or e[0] == "recipe_book_add" or "advancement" in str(e)]
            ctx.record_check(f"step_{i}", told)

    return Scenario(id=f"advance_{name}", category="advancements", description=f"Advancements for {name}", run_fn=run)


def get_scenarios() -> list[Scenario]:
    rules = {**DEFAULT_GAMERULES}
    names = list(CRAFTS)
    out = [_crafts(str(i), names[i * 7 : i * 7 + 7]) for i in range((len(names) + 6) // 7)]
    out += [
        Scenario(id="recipe_book_everything", category="recipes", description="Every recipe as clients are told", run_fn=_book, gamerules=rules),
        Scenario(id="recipe_book_steps", category="recipes", description="/recipe and recipes found", run_fn=_book_steps, gamerules=rules),
        Scenario(id="recipe_book_placing", category="recipes", description="Recipes laid out from the book", run_fn=_placing, gamerules=rules),
        Scenario(id="recipe_book_limited", category="recipes", description="doLimitedCrafting", run_fn=_limited, gamerules=rules),
        Scenario(id="advancement_commands", category="advancements", description="/advancement and its packets", run_fn=_advancements, gamerules=rules),
    ]
    out += [_deed(k, v) for k, v in DEEDS.items()]
    return out
