"""What a player is remembered for: the counters behind the statistics screen."""

from __future__ import annotations

from harness.dsl import Scenario, ScenarioContext

ME = "OracleA"
# Counted all the time.
TIMES = ("play_time", "total_world_time", "time_since_death", "time_since_rest", "sneak_time")


def _stats(ctx: ScenarioContext) -> dict[str, int]:
    ctx.bot.events.clear()
    ctx.bot.send_client_command(1)
    ctx.bot.drain_until(lambda c: any(e["type"] == "stats" for e in c.events), timeout=3.0)
    return dict(ctx.bot.stats)


class _Count:
    """The counters that went up while the block ran."""

    def __init__(self, ctx: ScenarioContext, check: str, wait: float = 0.25) -> None:
        self.ctx, self.check, self.wait = ctx, check, wait

    def __enter__(self) -> None:
        self.ctx.ticks(3)
        self.before = _stats(self.ctx)

    def __exit__(self, *failed) -> None:
        if failed[0]:
            return
        self.ctx.ticks(max(1, round(self.wait * 20)))
        after = _stats(self.ctx)
        diff = {k: v - self.before.get(k, 0) for k, v in after.items() if v != self.before.get(k, 0)}
        self.ctx.record_check(self.check, {k: diff[k] for k in sorted(diff) if k.split(":")[1] not in TIMES})


def _hold(ctx: ScenarioContext, item: str) -> None:
    ctx.ask(f"item replace entity {ME} weapon.mainhand with {item}")
    ctx.ticks(2)


def _put(ctx: ScenarioContext, block: str, at: tuple[int, int, int] = (0, 0, 2)) -> tuple[int, int, int]:
    ctx.ask(f"tp {ME} {ctx.ox + 0.5} {ctx.oy} {ctx.oz + 0.5} 0 0")
    p = ctx.abs_pos(*at)
    ctx.ask(f"setblock {p[0]} {p[1]} {p[2]} {block}")
    ctx.ticks(3)
    return p


def _walk(ctx: ScenarioContext, steps: int, dx: float = 0.0, dy: float = 0.0, dz: float = 0.25, ground: bool = True) -> None:
    b = ctx.bot
    x, y, z = b.pos
    for i in range(1, steps + 1):
        b.send_move(x + dx * i, y + dy * i, z + dz * i, 0.0, 0.0, ground)
        b.send_tick_end()
        b.drain(0.05)


def _start(ctx: ScenarioContext) -> None:
    ctx.ask(f"tp {ME} {ctx.ox + 0.5} {ctx.oy} {ctx.oz - 4.5} 0 0")
    ctx.ticks(4)


def _moving(ctx: ScenarioContext) -> None:
    _start(ctx)
    with _Count(ctx, "walk"):
        _walk(ctx, 8, dz=0.2)
    _start(ctx)
    ctx.bot.send_player_command(1)
    with _Count(ctx, "sprint"):
        _walk(ctx, 8)
    ctx.bot.send_player_command(2)
    _start(ctx)
    ctx.bot.send_player_input(0x20)
    with _Count(ctx, "crouch"):
        _walk(ctx, 8, dz=0.0625)
    ctx.bot.send_player_input(0)


def _jumping(ctx: ScenarioContext) -> None:
    _start(ctx)
    with _Count(ctx, "jump"):
        b, (x, y, z) = ctx.bot, ctx.bot.pos
        for h in (0.42, 0.7532, 1.0013, 1.1661, 1.2492, 1.1767, 1.0244, 0.7967, 0.4952, 0.1212, 0.0):
            b.send_move(x, y + h, z, 0.0, 0.0, h == 0.0)
            b.send_tick_end()
            b.drain(0.05)


def _falling(ctx: ScenarioContext) -> None:
    ctx.ask(f"effect give {ME} resistance 30 4 true")
    ctx.setblock(0, 6, 0, "stone")
    ctx.ask(f"tp {ME} {ctx.ox + 0.5} {ctx.oy + 7} {ctx.oz + 0.5}")
    ctx.ticks(4)
    with _Count(ctx, "fall"):
        b, (x, y, z) = ctx.bot, ctx.bot.pos
        for i in range(1, 15):
            b.send_move(x + min(1.2, 0.2 * i), y - max(0, i - 6) * 0.875, z, 0.0, 0.0, i in (1, 2, 3, 4, 5, 14))
            b.send_tick_end()
            b.drain(0.05)


def _climbing_and_swimming(ctx: ScenarioContext) -> None:
    for y in range(4):
        ctx.setblock(0, y, 1, "stone")
        ctx.setblock(0, y, 0, "ladder[facing=north]")
    ctx.ask(f"tp {ME} {ctx.ox + 0.5} {ctx.oy} {ctx.oz + 0.5} 0 0")
    ctx.ticks(4)
    _walk(ctx, 2, dz=0.0)
    with _Count(ctx, "climb"):
        _walk(ctx, 8, dy=0.1, dz=0.0, ground=False)
    ctx.fill(-6, -1, -6, -2, -1, 6, "water")
    ctx.ask(f"tp {ME} {ctx.ox - 3.5} {ctx.oy - 1} {ctx.oz - 4.5} 0 0")
    ctx.ticks(6)
    with _Count(ctx, "on_water"):
        _walk(ctx, 8, dz=0.125, ground=False)
    ctx.fill(-6, -1, -6, -2, 2, 6, "water")
    ctx.ask(f"tp {ME} {ctx.ox - 3.5} {ctx.oy - 1} {ctx.oz - 4.5} 0 0")
    ctx.ticks(6)
    with _Count(ctx, "under_water"):
        _walk(ctx, 8, dz=0.125, ground=False)


def _mining(ctx: ScenarioContext) -> None:
    _hold(ctx, "diamond_pickaxe")
    p = _put(ctx, "stone")
    with _Count(ctx, "stone", wait=1.5):
        ctx.bot.send_dig(*p, 0)
        ctx.ticks(12)
        ctx.bot.send_dig(*p, 2)
    _hold(ctx, "wooden_shovel[damage=58]")
    p = _put(ctx, "dirt")
    with _Count(ctx, "last_use", wait=1.5):
        ctx.bot.send_dig(*p, 0)
        ctx.ticks(16)
        ctx.bot.send_dig(*p, 2)
    _hold(ctx, "air")
    p = _put(ctx, "stone")
    with _Count(ctx, "without_a_tool", wait=0.3):
        ctx.bot.send_dig(*p, 0)
        ctx.ticks(160)
        ctx.bot.send_dig(*p, 2)
    ctx.ask(f"gamemode creative {ME}")
    _hold(ctx, "diamond_pickaxe")
    p = _put(ctx, "stone")
    with _Count(ctx, "creative"):
        ctx.bot.send_dig(*p, 0)


def _placing(ctx: ScenarioContext) -> None:
    p = _put(ctx, "stone")
    _hold(ctx, "oak_planks 4")
    with _Count(ctx, "planks"):
        ctx.bot.send_place(*p, face=1)
    _hold(ctx, "bone_meal 4")
    p = _put(ctx, "grass_block")
    ctx.setblock(0, 1, 2, "air")
    with _Count(ctx, "bone_meal"):
        ctx.bot.send_place(*p, face=1)
    ctx.setblock(0, 1, 2, "air")
    _hold(ctx, "flint_and_steel")
    p = _put(ctx, "netherrack")
    with _Count(ctx, "flint_and_steel"):
        ctx.bot.send_place(*p, face=1)
    ctx.setblock(0, 1, 2, "air")
    _hold(ctx, "wooden_hoe")
    p = _put(ctx, "dirt")
    with _Count(ctx, "hoe"):
        ctx.bot.send_place(*p, face=1)
    _hold(ctx, "wooden_axe")
    p = _put(ctx, "oak_log")
    with _Count(ctx, "strip"):
        ctx.bot.send_place(*p, face=2)


def _dropping(ctx: ScenarioContext) -> None:
    _start(ctx)
    _hold(ctx, "stone 5")
    with _Count(ctx, "one"):
        ctx.bot.send_dig(0, 0, 0, 4, 0)
    with _Count(ctx, "all"):
        ctx.bot.send_dig(0, 0, 0, 3, 0)
    ctx.ask("kill @e[type=item]")
    with _Count(ctx, "picked_up", wait=0.5):
        ctx.ask(f"execute at {ME} run summon item ~ ~ ~ {{Item:{{id:dirt,count:7}}}}")
    _hold(ctx, "stone 5")
    with _Count(ctx, "from_the_window"):
        ctx.bot.send_container_click(0, 36, 0, 0)
        ctx.ticks(2)
        ctx.bot.send_container_click(0, -999, 0, 0)


def _crafting(ctx: ScenarioContext) -> None:
    _hold(ctx, "oak_log 5")
    with _Count(ctx, "planks"):
        for slot in (36, 1, 0, 37):
            ctx.bot.send_container_click(0, slot, 0, 0)
            ctx.ticks(3)
    with _Count(ctx, "all_of_it"):
        ctx.bot.send_container_click(0, 0, 0, 1)


def _using(ctx: ScenarioContext) -> None:
    _start(ctx)
    for name, item in (("snowball", "snowball 4"), ("bucket", "bucket"), ("pearl", "ender_pearl 2"), ("horn", "goat_horn")):
        _hold(ctx, item)
        with _Count(ctx, name):
            ctx.bot.send_use_item(0, 0.0, -60.0)
            ctx.ticks(2)
            if name == "pearl":
                ctx.ask("kill @e[type=ender_pearl]")
    ctx.ask(f"effect give {ME} hunger 3 250 true")
    ctx.ticks(64)
    ctx.ask(f"effect clear {ME}")
    _hold(ctx, "bread 3")
    with _Count(ctx, "bread", wait=2.0):
        ctx.bot.send_use_item(0, 0.0, 0.0)
    _hold(ctx, "potion[potion_contents=water]")
    with _Count(ctx, "potion", wait=2.0):
        ctx.bot.send_use_item(0, 0.0, 0.0)
    _hold(ctx, "bow")
    ctx.ask(f"item replace entity {ME} hotbar.3 with arrow 8")
    with _Count(ctx, "bow"):
        ctx.bot.send_use_item(0, 0.0, 0.0)
        ctx.ticks(24)
        ctx.bot.send_dig(0, 0, 0, 5, 0)


OPENED = [
    "crafting_table", "furnace", "blast_furnace", "smoker", "chest", "trapped_chest", "ender_chest", "barrel", "shulker_box",
    "dispenser", "dropper", "hopper", "brewing_stand", "beacon", "loom", "stonecutter", "cartography_table", "grindstone",
    "smithing_table", "anvil", "enchanting_table", "crafter", "note_block", "bell[attachment=floor]", "cake", "lectern", "campfire",
    "flower_pot", "jukebox", "water_cauldron[level=3]", "cauldron", "composter", "lever[face=floor]", "oak_door", "chiseled_bookshelf",
]


def _opening(blocks: list[str]):
    def run(ctx: ScenarioContext) -> None:
        _hold(ctx, "air")
        for b in blocks:
            p = _put(ctx, b)
            if b == "cake":
                ctx.ask(f"effect give {ME} hunger 3 250 true")
                ctx.ticks(64)
            with _Count(ctx, b.split("[")[0]):
                ctx.bot.send_place(*p, face=2)
                ctx.ticks(3)
                if ctx.bot.open_window_id:
                    ctx.bot.send_container_close(ctx.bot.open_window_id)
                    ctx.bot.open_window_id = 0

    return run


ON_BLOCKS = [
    ("flower_pot", "dandelion 2"),
    ("jukebox", "music_disc_cat"),
    ("water_cauldron[level=3]", "glass_bottle"),
    ("water_cauldron[level=3]", "bucket"),
    ("water_cauldron[level=3]", "leather_boots[dyed_color=255]"),
    ("water_cauldron[level=3]", 'white_banner[banner_patterns=[{pattern:"minecraft:cross",color:red}]]'),
    ("water_cauldron[level=3]", "red_shulker_box"),
    ("cauldron", "water_bucket"),
    ("cauldron", "potion[potion_contents=water]"),
    ("composter", "wheat_seeds 4"),
    ("lectern", "writable_book"),
    ("campfire", "beef 2"),
    ("candle", "flint_and_steel"),
    ("cake", "red_candle"),
    ("chiseled_bookshelf[facing=north]", "book"),
    ("respawn_anchor", "glowstone 2"),
    ("oak_sign", "red_dye 2"),
    ("tnt", "flint_and_steel"),
    ("beehive[honey_level=5]", "glass_bottle"),
    ("beehive[honey_level=5]", "shears"),
    ("end_portal_frame", "ender_eye 2"),
    ("copper_block", "honeycomb 2"),
    ("waxed_copper_block", "wooden_axe"),
    ("suspicious_sand", "brush"),
    ("oak_fence", "lead"),
]


def _items_on_blocks(ctx: ScenarioContext) -> None:
    for i, (block, item) in enumerate(ON_BLOCKS):
        _hold(ctx, item)
        p = _put(ctx, block)
        with _Count(ctx, f"{i:02}_{item.split('[')[0].split(' ')[0]}_on_{block.split('[')[0]}"):
            ctx.bot.send_place(*p, face=2)
        ctx.ask("kill @e[type=!player]")
        ctx.ask(f"clear {ME}")


def _fighting(ctx: ScenarioContext) -> None:
    _start(ctx)
    _hold(ctx, "diamond_sword")
    ctx.ticks(20)
    cow = ctx.summon("cow", 0, 0, -3, "{NoAI:1b,Health:100f,attributes:[{id:max_health,base:100}]}")
    with _Count(ctx, "hit"):
        ctx.bot.send_interact(cow, action=1)
    ctx.ticks(20)
    zombie = ctx.summon("husk", 0, 0, -3, "{NoAI:1b,Health:3f}")
    with _Count(ctx, "kill"):
        ctx.bot.send_interact(zombie, action=1)
    with _Count(ctx, "hurt"):
        ctx.ask(f"damage {ME} 4 generic")
    ctx.ask(f"effect give {ME} resistance 5 1 true")
    ctx.ticks(14)
    with _Count(ctx, "resisted"):
        ctx.ask(f"damage {ME} 5 generic")
    ctx.ask(f"effect clear {ME}")
    ctx.ask(f"effect give {ME} absorption 5 1 true")
    ctx.ticks(14)
    with _Count(ctx, "absorbed"):
        ctx.ask(f"damage {ME} 5 generic")
    ctx.ask(f"effect clear {ME}")
    ctx.ticks(14)
    ctx.summon("husk", 2, 0, -3, "{NoAI:1b,Tags:[k]}")
    with _Count(ctx, "killed_by", wait=0.6):
        ctx.ask(f"damage {ME} 100 mob_attack by @e[tag=k,limit=1]")
        ctx.respawn_if_dead()


def _with_animals(ctx: ScenarioContext) -> None:
    _start(ctx)
    cases = [
        ("shear", "sheep", "{NoAI:1b}", "shears"),
        ("feed", "cow", "{NoAI:1b}", "wheat 3"),
        ("milk", "cow", "{NoAI:1b}", "bucket"),
        ("name", "pig", "{NoAI:1b}", "name_tag[custom_name=Bob]"),
        ("dye", "sheep", "{NoAI:1b}", "blue_dye 2"),
        ("trade", "villager", "{NoAI:1b,VillagerData:{profession:farmer,level:1,type:plains}}", "air"),
        ("saddle", "pig", "{NoAI:1b}", "saddle"),
        ("mount", "minecart", "{}", "air"),
    ]
    for name, kind, nbt, item in cases:
        _hold(ctx, item)
        e = ctx.summon(kind, 0, 0, -3, nbt)
        with _Count(ctx, name):
            ctx.bot.send_interact(e, action=0)
            ctx.ticks(4)
            if ctx.bot.open_window_id:
                ctx.bot.send_container_close(ctx.bot.open_window_id)
                ctx.bot.open_window_id = 0
        ctx.ask("kill @e[type=!player]")
        ctx.ask(f"clear {ME}")


def get_scenarios() -> list[Scenario]:
    def make(name: str, run, **kw) -> Scenario:
        return Scenario(id=f"stats_{name}", category="stats", description=f"Statistics: {name.replace('_', ' ')}", run_fn=run, use_tick_freeze=False, gamerules={"doMobLoot": "false", "doTileDrops": "false"}, **kw)

    return [
        make("moving", _moving),
        make("jumping", _jumping),
        make("falling", _falling),
        make("climbing_and_swimming", _climbing_and_swimming),
        make("mining", _mining),
        make("placing", _placing),
        make("dropping", _dropping),
        make("crafting", _crafting),
        make("using", _using),
        make("opening_a", _opening(OPENED[:18]), meta={"blocks": OPENED[:18]}),
        make("opening_b", _opening(OPENED[18:]), meta={"blocks": OPENED[18:]}),
        make("items_on_blocks", _items_on_blocks, meta={"cases": [" on ".join(reversed(c)) for c in ON_BLOCKS]}),
        make("fighting", _fighting),
        make("with_animals", _with_animals),
    ]
