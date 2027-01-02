"""Loot tables: every roll of a world with a known seed is reproducible, so whole drop sequences are
compared item by item (`/random reset` puts the sequences of all tables into a known state)."""

from __future__ import annotations

import re
from typing import Any

from harness.dsl import Scenario, ScenarioContext
from scenarios.beasts import swept

TABLES = """
entities/zombie entities/skeleton entities/creeper entities/cow entities/sheep entities/sheep/white entities/witch
entities/blaze blocks/gravel blocks/oak_leaves blocks/redstone_ore blocks/wheat blocks/sea_lantern
chests/simple_dungeon chests/desert_pyramid chests/stronghold_library chests/end_city_treasure chests/ancient_city
chests/bastion_treasure chests/ruined_portal chests/shipwreck_supply chests/village/village_weaponsmith
chests/trial_chambers/reward chests/jungle_temple chests/nether_bridge chests/underwater_ruin_big
chests/woodland_mansion chests/buried_treasure chests/igloo_chest chests/pillager_outpost chests/stronghold_corridor
gameplay/fishing gameplay/fishing/treasure gameplay/piglin_bartering gameplay/hero_of_the_village/farmer_gift
gameplay/cat_morning_gift gameplay/panda_sneeze archaeology/desert_pyramid archaeology/trail_ruins_common
shearing/sheep pots/trial_chambers/corridor equipment/trial_chamber equipment/trial_chamber_melee
dispensers/trial_chambers/chamber gameplay/sniffer_digging spawners/trial_chamber/consumables
""".split()

BLOCKS = [
    "stone", "diamond_ore", "lapis_ore", "oak_leaves", "grass_block", "snow[layers=3]", "potatoes[age=7]",
    "beetroots[age=3]", "glowstone", "ender_chest", "bookshelf", "gilded_blackstone", "melon", "nether_wart[age=3]",
    "sweet_berry_bush[age=3]", "torchflower_crop[age=1]", "candle[candles=3]", "oak_slab[type=double]", "chest",
    "decorated_pot", "bee_nest[honey_level=5]", "vine[up=true]", "tall_grass[half=lower]", "cave_vines[berries=true]",
    "campfire", "sculk_catalyst", "amethyst_cluster", "turtle_egg[eggs=2]", "infested_stone", "clay", "deepslate",
    "copper_ore", "nether_gold_ore", "mushroom_stem", "sea_pickle[pickles=3]", "pink_petals[flower_amount=4]",
]
TOOLS = [
    "",
    "diamond_pickaxe",
    "diamond_pickaxe[enchantments={fortune:3}]",
    "shears",
    "diamond_pickaxe[enchantments={silk_touch:1}]",
]

MOBS = [
    ("cow", "Fire:200s"), ("sheep", "Color:5b"), ("chicken", 'variant:"minecraft:cold"'), ("slime", "Size:0"),
    ("slime", "Size:3"), ("magma_cube", "Size:1"), ("pig", ""), ("rabbit", ""), ("cod", ""), ("guardian", ""),
    ("elder_guardian", ""), ("drowned", ""), ("wither_skeleton", ""), ("piglin", ""), ("evoker", ""), ("shulker", ""),
    ("phantom", ""), ("ghast", ""), ("iron_golem", ""), ("snow_golem", ""), ("turtle", ""), ("mooshroom", ""),
    ("vindicator", ""), ("strider", ""), ("breeze", ""), ("enderman", ""), ("spider", ""), ("zombified_piglin", ""),
    ("polar_bear", ""), ("salmon", ""), ("blaze", ""), ("bogged", ""), ("stray", ""), ("husk", ""), ("hoglin", ""),
    ("ravager", ""), ("squid", ""), ("glow_squid", ""), ("parrot", ""), ("zombie_villager", ""),
]


def _items(ctx: ScenarioContext) -> list[Any]:
    """Every item entity as (id, count, enchantments), then clear them."""
    out = []
    for line in ctx.ask("execute as @e[type=item] run data get entity @s Item"):
        name = re.search(r'id: "minecraft:(\w+)"', line)
        if not name:
            continue
        count = re.search(r"count: (\d+)", line)
        ench = sorted(re.findall(r'"minecraft:(\w+)": (\d+)', line))
        out.append([name.group(1), int(count.group(1)) if count else 1, [list(e) for e in ench]])
    ctx.ask("kill @e[type=item]")
    ctx.ask("kill @e[type=experience_orb]")
    ctx.step_ticks(1)
    return sorted(out, key=str)


def _setup(ctx: ScenarioContext) -> None:
    # What others have left behind, or what fell off a wall of theirs in the meantime
    swept(ctx)
    ctx.cmd("random reset * 4711 true true")
    ctx.ask("time set 18000")  # undead mobs would catch fire
    ctx.cmd(f"gamemode creative {ctx.bot.username}")
    ctx.cmd(f"tp {ctx.bot.username} {ctx.ox + 0.5} {ctx.oy} {ctx.oz - 7.5}")


def _roll(ctx: ScenarioContext, what: str) -> list[Any]:
    ctx.ask(f"loot spawn {ctx.ox + 0.5} {ctx.oy + 1} {ctx.oz + 0.5} {what}")
    ctx.step_ticks(1)
    return _items(ctx)


def _make_tables(part: int, names: list[str]) -> Scenario:
    def run(ctx: ScenarioContext) -> None:
        _setup(ctx)
        for name in names:
            ctx.record_check(name, [_roll(ctx, f"loot {name}") for _ in range(3)])

    return Scenario(id=f"loot_tables_{part}", category="loot", description="Loot tables rolled in sequence", run_fn=run)


def _make_blocks(part: int, names: list[str]) -> Scenario:
    def run(ctx: ScenarioContext) -> None:
        _setup(ctx)
        p = f"{ctx.ox + 2} {ctx.oy} {ctx.oz + 2}"
        for block in names:
            ctx.cmd(f"setblock {p} {block}")
            ctx.record_check(block, {t or "hand": _roll(ctx, f"mine {p} {t}".strip()) for t in TOOLS})
            ctx.cmd(f"setblock {p} air")

    return Scenario(id=f"loot_blocks_{part}", category="loot", description="Block drops per tool, in sequence", run_fn=run)


def _make_mobs(part: int, mobs: list[tuple[str, str]]) -> Scenario:
    def run(ctx: ScenarioContext) -> None:
        _setup(ctx)
        ctx.cmd(f"give {ctx.bot.username} diamond_sword[enchantments={{looting:3}}]")
        for kind, nbt in mobs:
            ctx.summon(kind, 3.5, 0, 3.5, "{NoAI:1b,Tags:[k]" + ("," + nbt if nbt else "") + "}")
            ctx.record_check(f"{kind} {nbt}".strip(), [_roll(ctx, "kill @e[tag=k,limit=1]") for _ in range(3)])
            ctx.cmd("tp @e[tag=k] 0 -200 0")
            ctx.cmd("kill @e[tag=k]")
            ctx.step_ticks(2)

    return Scenario(id=f"loot_mobs_{part}", category="loot", description="Mob drops with looting, in sequence", run_fn=run)


def get_scenarios() -> list[Scenario]:
    def parts(items: list[Any], n: int) -> list[list[Any]]:
        return [items[i : i + n] for i in range(0, len(items), n)]

    out = [_make_tables(i, l) for i, l in enumerate(parts(TABLES, 16))]
    out += [_make_blocks(i, l) for i, l in enumerate(parts(BLOCKS, 9))]
    out += [_make_mobs(i, l) for i, l in enumerate(parts(MOBS, 14))]
    return out
