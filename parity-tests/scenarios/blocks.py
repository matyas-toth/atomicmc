"""Hand-written Block Placement, Mining, Drops, Gravity & Neighbor Shape scenarios (18 scenarios)."""

from __future__ import annotations

from harness.dsl import Scenario, ScenarioContext
from harness.mc_protocol import CB_PLAYER_POSITION


def _sc_place_log_axes(ctx: ScenarioContext) -> None:
    ctx.give("oak_log", 4)
    ctx.step_ticks(1)
    ctx.select_hotbar_item("oak_log")
    ctx.step_ticks(1)
    ax, ay, az = ctx.setblock(2, 0, 0, "stone")
    ctx.step_ticks(2)
    ctx.bot.send_place(ax, ay, az, face=1)  # top -> axis=y at (2,1,0)
    ctx.step_ticks(2)
    ctx.bot.send_place(ax, ay, az, face=5)  # east -> axis=x at (3,0,0)
    ctx.step_ticks(2)
    ctx.bot.send_place(ax, ay, az, face=3)  # south -> axis=z at (2,0,1)
    ctx.step_ticks(2)
    ctx.record_check("axis_y", ctx.get_block(2, 1, 0), kind="exact")
    ctx.record_check("axis_x", ctx.get_block(3, 0, 0), kind="exact")
    ctx.record_check("axis_z", ctx.get_block(2, 0, 1), kind="exact")


def _sc_place_slab_top_bottom_double(ctx: ScenarioContext) -> None:
    ctx.give("oak_slab", 4)
    ctx.step_ticks(1)
    ctx.select_hotbar_item("oak_slab")
    ctx.step_ticks(1)
    ax, ay, az = ctx.setblock(2, 0, 0, "stone")
    ctx.step_ticks(2)
    # Place bottom slab on top of stone at (2,1,0)
    ctx.bot.send_place(ax, ay, az, face=1, cursor_y=1.0)
    ctx.step_ticks(2)
    st_bottom = ctx.get_block(2, 1, 0)
    # Click top of that bottom slab to merge into double slab!
    ctx.bot.send_place(ax, ay + 1, az, face=1, cursor_y=0.5)
    ctx.step_ticks(2)
    st_double = ctx.get_block(2, 1, 0)
    # Place top slab against upper half of east face at (3,0,0)
    ctx.bot.send_place(ax, ay, az, face=5, cursor_y=0.8)
    ctx.step_ticks(2)
    st_top = ctx.get_block(3, 0, 0)
    ctx.record_check("slab_bottom", st_bottom, kind="exact")
    ctx.record_check("slab_double", st_double, kind="exact")
    ctx.record_check("slab_top", st_top, kind="exact")


def _sc_place_stairs_facings_and_corners(ctx: ScenarioContext) -> None:
    ctx.give("oak_stairs", 4)
    ctx.step_ticks(1)
    ctx.select_hotbar_item("oak_stairs")
    # Place two perpendicular stairs -> inner/outer corner auto-shape!
    ctx.bot.send_move(ctx.ox + 0.5, float(ctx.oy), ctx.oz + 0.5, yaw=-90.0, pitch=20.0, on_ground=True)
    ctx.step_ticks(2)
    bx, by, bz = ctx.abs_pos(2, -1, 0)
    ctx.bot.send_place(bx, by, bz, face=1)
    ctx.step_ticks(2)
    ctx.bot.send_move(ctx.ox + 2.5, float(ctx.oy), ctx.oz - 2.0, yaw=0.0, pitch=20.0, on_ground=True)
    ctx.step_ticks(2)
    bx2, by2, bz2 = ctx.abs_pos(2, -1, 1)
    ctx.bot.send_place(bx2, by2, bz2, face=1)
    ctx.step_ticks(2)
    ctx.record_check("stair_a", ctx.get_block(2, 0, 0), kind="exact")
    ctx.record_check("stair_b", ctx.get_block(2, 0, 1), kind="exact")


def _sc_place_hopper_piston_observer(ctx: ScenarioContext) -> None:
    ctx.give("hopper", 2)
    ctx.give("piston", 1)
    ctx.give("observer", 1)
    ax, ay, az = ctx.setblock(2, 0, 0, "stone")
    ctx.step_ticks(2)
    ctx.select_hotbar_item("hopper")
    ctx.bot.send_place(ax, ay, az, face=5)  # east face -> hopper points west into stone
    ctx.bot.send_place(ax, ay, az, face=1)  # top face -> hopper points down
    ctx.select_hotbar_item("piston")
    ctx.bot.send_move(ctx.ox + 0.5, float(ctx.oy), ctx.oz + 0.5, yaw=-90.0, pitch=0.0, on_ground=True)
    ctx.step_ticks(1)
    ctx.bot.send_place(ax, ay - 1, az + 2, face=1)
    ctx.select_hotbar_item("observer")
    ctx.bot.send_place(ax, ay - 1, az - 2, face=1)
    ctx.step_ticks(2)
    ctx.record_check("hopper_side", ctx.get_block(3, 0, 0), kind="exact")
    ctx.record_check("hopper_top", ctx.get_block(2, 1, 0), kind="exact")
    ctx.record_check("piston_placed", ctx.get_block(2, 0, 2), kind="exact")
    ctx.record_check("observer_placed", ctx.get_block(2, 0, -2), kind="exact")


def _make_break_time_scenario(block: str, tool: str, expected_ticks: int, eff: int = 0, haste: int = 0) -> Scenario:
    sid = f"block_break_{block}_{tool}" + (f"_eff{eff}" if eff else "") + (f"_haste{haste}" if haste else "")

    def run(ctx: ScenarioContext) -> None:
        if tool != "hand":
            ctx.give(tool, 1)
            ctx.select_hotbar_item(tool)
            if eff > 0:
                ctx.cmd(f"enchant {ctx.bot.username} efficiency {eff}")
        if haste > 0:
            ctx.cmd(f"effect give {ctx.bot.username} haste 60 {haste - 1} true")
        bx, by, bz = ctx.setblock(2, 0, 0, block)
        ctx.step_ticks(6)  # clear any prior block-break cooldown cleanly
        ctx.bot.send_dig(bx, by, bz, status=0)  # START_DESTROY_BLOCK
        # Try stopping 4 ticks early -> must NOT break; then step to expected_ticks + 3 -> MUST break!
        if expected_ticks > 6:
            ctx.step_ticks(expected_ticks - 4)
            ctx.bot.send_dig(bx, by, bz, status=2)
            ctx.step_ticks(2)
            early_state = ctx.get_block(2, 0, 0)
            # Restart clean dig for full duration
            ctx.setblock(2, 0, 0, block)
            ctx.step_ticks(6)
            ctx.bot.send_dig(bx, by, bz, status=0)
            ctx.step_ticks(expected_ticks + 3)
            # Paper measures digging in real time (lag compensation), and stepped ticks are short.
            ctx.bot.drain(0.05 * (expected_ticks + 3))
            ctx.bot.send_dig(bx, by, bz, status=2)
            ctx.step_ticks(2)
            final_state = ctx.get_block(2, 0, 0)
            ctx.record_check("still_intact_early", early_state != "minecraft:air", kind="exact")
            ctx.record_check("broken_at_expected_time", final_state == "minecraft:air", kind="exact")
        else:
            ctx.step_ticks(expected_ticks + 3)
            ctx.bot.drain(0.05 * (expected_ticks + 3))
            ctx.bot.send_dig(bx, by, bz, status=2)
            ctx.step_ticks(2)
            ctx.record_check("broken_at_expected_time", ctx.get_block(2, 0, 0) == "minecraft:air", kind="exact")

    return Scenario(
        id=sid,
        category="blocks",
        description=f"Mining {block} with {tool} (eff={eff}, haste={haste}) around {expected_ticks}t",
        run_fn=run,
        meta={"block": block, "tool": tool, "expected_ticks": expected_ticks, "eff": eff, "haste": haste},
    )


def _sc_drops_normal_vs_silk_touch(ctx: ScenarioContext) -> None:
    results = {}
    for mode, ench in (("normal", None), ("silk_touch", "silk_touch")):
        ctx.cmd(f"clear {ctx.bot.username}")
        ctx.give("diamond_pickaxe", 1)
        ctx.select_hotbar_item("diamond_pickaxe")
        if ench:
            ctx.cmd(f"enchant {ctx.bot.username} {ench} 1")
        for idx_b, blk in enumerate(("stone", "diamond_ore", "glass", "grass_block")):
            dz_b = idx_b - 1
            ctx.cmd("kill @e[type=item]")
            ctx.step_ticks(4)
            bx, by, bz = ctx.setblock(3, 0, dz_b, blk)
            ctx.step_ticks(6)
            ctx.bot.clear_capture()
            ctx.bot.send_dig(bx, by, bz, status=0)
            dig_t = 4 if blk == "glass" else 22
            ctx.step_ticks(dig_t)
            ctx.bot.drain(0.05 * dig_t)  # digging is measured in real time
            ctx.bot.send_dig(bx, by, bz, status=2)
            ctx.step_ticks(4)
            # Inspect dropped item strictly around (bx, by, bz) so prior blocks cannot bleed in!
            d_txt = ctx.query_data_get(f"@e[type=item,x={bx},y={by},z={bz},distance=..2.5,limit=1,sort=nearest]", "Item.id")
            results[f"{mode}_{blk}"] = d_txt
    ctx.record_check("drops_normal_vs_silk", results, kind="exact")


def _sc_fortune3_distribution(ctx: ScenarioContext) -> None:
    """Distribution check: 24 trials of Diamond Ore mined with Fortune III (expected mean ~2.2 diamonds)."""
    ctx.give("diamond_pickaxe", 1)
    ctx.select_hotbar_item("diamond_pickaxe")
    ctx.cmd(f"enchant {ctx.bot.username} fortune 3")
    ctx.step_ticks(2)
    counts: list[int] = []
    for _ in range(24):
        ctx.cmd(f"kill @e[type=item,x={ctx.ox},y={ctx.oy},z={ctx.oz},distance=..12]")
        bx, by, bz = ctx.setblock(3, 0, 0, "diamond_ore")
        ctx.step_ticks(6)
        ctx.bot.send_dig(bx, by, bz, status=0)
        ctx.step_ticks(20)
        ctx.bot.drain(0.05 * 20)
        ctx.bot.send_dig(bx, by, bz, status=2)
        ctx.step_ticks(4)
        resp = ctx.query_data_get("@e[type=item,limit=1,sort=nearest]", "Item.count")
        import re
        nums = re.findall(r"\d+", resp)
        counts.append(int(nums[-1]) if nums else 0)
    ctx.record_check("fortune3_diamond_counts", counts, kind="distribution", alpha=0.01)


def _sc_gravity_sand_and_torch_break(ctx: ScenarioContext) -> None:
    ctx.setblock(2, 4, 0, "sand")
    ctx.setblock(4, 0, 0, "torch")
    ctx.setblock(4, 4, 0, "gravel")
    ctx.step_ticks(25)
    ctx.record_check("sand_origin", ctx.get_block(2, 4, 0), kind="exact")
    ctx.record_check("sand_landed", ctx.get_block(2, 0, 0), kind="exact")
    ctx.record_check("gravel_on_torch_broken", ctx.get_block(4, 0, 0), kind="exact")


def _sc_support_attachment_breaking(ctx: ScenarioContext) -> None:
    ctx.setblock(2, 1, 0, "stone")
    ctx.setblock(2, 2, 0, "torch")
    ctx.setblock(4, 1, 0, "stone")
    ctx.setblock(4, 2, 0, "rail")
    ctx.step_ticks(2)
    ctx.setblock(2, 1, 0, "air")
    ctx.setblock(4, 1, 0, "air")
    ctx.step_ticks(4)
    ctx.record_check("torch_popped", ctx.get_block(2, 2, 0), kind="exact")
    ctx.record_check("rail_popped", ctx.get_block(4, 2, 0), kind="exact")


def _sc_neighbor_shapes_fence_wall_pane(ctx: ScenarioContext) -> None:
    ctx.setblock(2, 0, 0, "oak_fence")
    ctx.setblock(3, 0, 0, "oak_fence")
    ctx.setblock(2, 0, 2, "cobblestone_wall")
    ctx.setblock(3, 0, 2, "cobblestone_wall")
    ctx.setblock(2, 0, 4, "glass_pane")
    ctx.setblock(3, 0, 4, "glass_pane")
    ctx.step_ticks(2)
    ctx.record_check("fence_w", ctx.get_block(2, 0, 0), kind="exact")
    ctx.record_check("fence_e", ctx.get_block(3, 0, 0), kind="exact")
    ctx.record_check("wall_w", ctx.get_block(2, 0, 2), kind="exact")
    ctx.record_check("wall_e", ctx.get_block(3, 0, 2), kind="exact")
    ctx.record_check("pane_w", ctx.get_block(2, 0, 4), kind="exact")
    ctx.record_check("pane_e", ctx.get_block(3, 0, 4), kind="exact")


def _sc_copper_wax_and_scrape(ctx: ScenarioContext) -> None:
    ctx.give("honeycomb", 1)
    ctx.give("diamond_axe", 1)
    cx, cy, cz = ctx.setblock(2, 0, 0, "exposed_copper")
    ctx.step_ticks(2)
    ctx.select_hotbar_item("honeycomb")
    ctx.step_ticks(1)
    ctx.bot.send_place(cx, cy, cz, face=1)
    ctx.step_ticks(2)
    st_waxed = ctx.get_block(2, 0, 0)
    ctx.select_hotbar_item("diamond_axe")
    ctx.step_ticks(1)
    ctx.bot.send_place(cx, cy, cz, face=1)
    ctx.step_ticks(2)
    st_unwaxed = ctx.get_block(2, 0, 0)
    ctx.bot.send_place(cx, cy, cz, face=1)
    ctx.step_ticks(2)
    st_scraped = ctx.get_block(2, 0, 0)
    ctx.record_check("waxed", st_waxed, kind="exact")
    ctx.record_check("unwaxed", st_unwaxed, kind="exact")
    ctx.record_check("scraped", st_scraped, kind="exact")


def _sc_farming_till_and_bonemeal(ctx: ScenarioContext) -> None:
    ctx.give("iron_hoe", 1)
    ctx.give("wheat_seeds", 1)
    ctx.give("bone_meal", 8)
    dx, dy, dz = ctx.setblock(2, -1, 0, "dirt")
    ctx.bot.send_move(ctx.ox + 0.5, float(ctx.oy), ctx.oz + 0.5, yaw=-90.0, pitch=55.0, on_ground=True)
    ctx.step_ticks(2)
    ctx.select_hotbar_item("iron_hoe")
    ctx.step_ticks(2)
    ctx.bot.send_place(dx, dy, dz, face=1)
    ctx.step_ticks(3)
    tilled = ctx.get_block(2, -1, 0)
    ctx.select_hotbar_item("wheat_seeds")
    ctx.step_ticks(1)
    ctx.bot.send_place(dx, dy, dz, face=1)
    ctx.step_ticks(2)
    planted = ctx.get_block(2, 0, 0)
    ctx.select_hotbar_item("bone_meal")
    ctx.step_ticks(1)
    for _ in range(5):
        ctx.bot.send_place(dx, dy + 1, dz, face=1)
        ctx.step_ticks(2)
    grown = ctx.get_block(2, 0, 0)
    ctx.record_check("farmland_state", tilled, kind="exact")
    ctx.record_check("wheat_planted", planted, kind="exact")
    ctx.record_check("wheat_grown", grown != planted, kind="exact")


class _Pulls:
    """Counts how often the server puts the player back."""

    def __init__(self) -> None:
        self.n = 0

    def add(self, pid: int, payload: bytes) -> None:
        self.n += pid == CB_PLAYER_POSITION


def _sc_scaffolding_climb(ctx: ScenarioContext) -> None:
    sneak, jump = 0x20, 0x10
    ctx.fill(0, 0, 0, 0, 9, 0, "scaffolding[distance=0]")
    # Two pieces out, the last of them without one below: it has a thin floor.
    ctx.setblock(4, 0, 0, "stone")
    ctx.setblock(4, 1, 0, "stone")
    ctx.setblock(4, 2, 0, "scaffolding[distance=0]")
    ctx.setblock(5, 2, 0, "scaffolding[distance=1,bottom=true]")
    ctx.ticks(4)
    bot, tap = ctx.bot, ctx.bot.packet_tap
    ways = [
        # name, x, height, held keys, speed, steps
        ("down_from_the_top_sneaking", 0, 10.0, sneak, -0.15, 30),
        ("down_from_the_top", 0, 10.0, 0, -0.15, 5),
        ("down_from_inside_sneaking", 0, 5.5, sneak, -0.15, 30),
        ("down_from_inside", 0, 5.5, 0, -0.15, 3),
        ("up_from_the_bottom_jumping", 0, 0.0, jump, 0.1176, 60),
        ("down_to_a_hanging_floor_sneaking", 5, 3.0, sneak, -0.15, 5),
        ("down_through_a_hanging_floor_sneaking", 5, 3.0, sneak, -0.15, 10),
        ("up_through_a_hanging_floor", 5, 0.2, jump, 0.1176, 20),
    ]
    for name, x, y, keys, dy, steps in ways:
        bot.send_player_input(0)
        ctx.ask(f"tp OracleA {ctx.ox + x + 0.5} {ctx.oy + y} {ctx.oz + 0.5} 0 0")
        ctx.ticks(3)
        px, py, pz = bot.pos
        bot.send_player_input(keys)
        # The first movement after a teleport is one to get over.
        for _ in range(2):
            bot.send_move(px, py, pz, 0.0, 0.0, False)
            bot.send_tick_end()
            bot.drain(0.05)
        bot.packet_tap = pulls = _Pulls()
        for i in range(1, steps + 1):
            bot.send_move(px, py + dy * i, pz, 0.0, 0.0, False)
            bot.send_tick_end()
            bot.drain(0.05)
            if pulls.n:
                break
        bot.drain(0.2)
        bot.packet_tap = tap
        ctx.record_check(name, "put back" if pulls.n else "goes through")
    bot.send_player_input(0)


def _sc_walk_between_stalks(ctx: ScenarioContext) -> None:
    """Every stalk stands a bit off the middle of its block, to a side that depends on where it is in the world."""
    bot, tap = ctx.bot, ctx.bot.packet_tap
    # The same place in every run, wherever the arena is
    x0, y0, z0 = 600, 150, 600
    ctx.ask(f"tp OracleA {x0} {y0 + 5} {z0}")
    ctx.ticks(20)
    for n, (block, apart) in enumerate((("bamboo", 1), ("pointed_dripstone", 2))):
        z = z0 + 8 * n
        ctx.ask(f"fill {x0 - 2} {y0 - 1} {z - 3} {x0 + 9} {y0 - 1} {z + 3} dirt")
        for x in range(x0, x0 + 8, apart):
            ctx.ask(f"fill {x} {y0} {z} {x} {y0 + 2} {z} {block}")
        ctx.ticks(4)
        ways = ""
        for i in range(29):
            x = x0 + 1.0 + i * 0.2
            ctx.ask(f"tp OracleA {x:.1f} {y0} {z - 0.9:.1f} 0 0")
            ctx.ticks(3)
            px, py, pz = bot.pos
            # The first movement after a teleport is one to get over.
            for _ in range(2):
                bot.send_move(px, py, pz, 0.0, 0.0, True)
                bot.send_tick_end()
                bot.drain(0.05)
            bot.packet_tap = pulls = _Pulls()
            for step in range(1, 13):
                bot.send_move(px, py, pz + 0.2 * step, 0.0, 0.0, True)
                bot.send_tick_end()
                bot.drain(0.05)
                if pulls.n:
                    break
            bot.drain(0.1)
            bot.packet_tap = tap
            ways += "#" if pulls.n else "."
        ctx.record_check(f"{block}_ways_through", ways)


def _sc_scaffolding_lands(ctx: ScenarioContext) -> None:
    ctx.setblock(2, 8, 0, "scaffolding")
    ctx.step_ticks(40)
    ctx.record_check("landed", ctx.get_block(2, 0, 0), kind="exact")
    ctx.setblock(2, 1, 0, "scaffolding")
    ctx.step_ticks(10)
    ctx.record_check("lower", ctx.get_block(2, 0, 0), kind="exact")
    ctx.record_check("upper", ctx.get_block(2, 1, 0), kind="exact")
    # Placed on the ground without anything next to it that changes
    ctx.setblock(6, 0, 0, "scaffolding[distance=7,bottom=true]")
    ctx.step_ticks(5)
    ctx.record_check("set_on_the_ground", ctx.get_block(6, 0, 0), kind="exact")


def _sc_break_heard(ctx: ScenarioContext) -> None:
    """Whose client is told of the sound and the particles: the one that breaks a block makes them itself."""
    ctx.ask(f"gamemode creative {ctx.bot2.username}")
    ctx.ask(f"item replace entity {ctx.bot.username} hotbar.0 with diamond_pickaxe")
    ctx.bot.send_set_held_slot(0)
    bed = "red_bed[facing=east,part={}]"
    ways = [
        # name, game mode, blocks by their place, the one to break, ticks it takes
        ("stone", "survival", {(0, 0, 2): "stone"}, (0, 0, 2), 10),
        ("slime_block", "survival", {(0, 0, 2): "slime_block"}, (0, 0, 2), 0),
        ("torch_on_top", "survival", {(0, 0, 2): "stone", (0, 1, 2): "torch"}, (0, 0, 2), 10),
        ("stone_creative", "creative", {(0, 0, 2): "stone"}, (0, 0, 2), 0),
    ]
    for name, low, high in (("door", "oak_door[half=lower]", "oak_door[half=upper]"), ("plant", "sunflower[half=lower]", "sunflower[half=upper]")):
        both = {(0, -1, 2): "grass_block", (0, 0, 2): low, (0, 1, 2): high}
        ways.append((f"{name}_top_creative", "creative", both, (0, 1, 2), 0))
        ways.append((f"{name}_bottom_creative", "creative", both, (0, 0, 2), 0))
    both = {(0, 0, 2): bed.format("foot"), (1, 0, 2): bed.format("head")}
    ways.append(("bed_foot_creative", "creative", both, (0, 0, 2), 0))
    ways.append(("bed_head_creative", "creative", both, (1, 0, 2), 0))
    for name, mode, blocks, at, ticks in ways:
        ctx.ask(f"gamemode {mode} {ctx.bot.username}")
        ctx.fill(0, 0, 2, 1, 1, 2, "air")
        for (x, y, z), block in blocks.items():
            # Strict, so that the first half stays without the second one.
            ctx.ask(f"setblock {ctx.ox + x} {ctx.oy + y} {ctx.oz + z} {block} strict")
        ctx.ticks(3)
        for b in (ctx.bot, ctx.bot2):
            b.drain(0.1)
            b.events.clear()
        x, y, z = ctx.abs_pos(*at)
        ctx.bot.send_dig(x, y, z, 0)
        if ticks:
            ctx.ticks(ticks)
            ctx.bot.send_dig(x, y, z, 2)
        ctx.ticks(4)
        for who, b in (("breaks", ctx.bot), ("looks_on", ctx.bot2)):
            b.drain(0.1)
            told = [[e["pos"][0] - ctx.ox, e["pos"][1] - ctx.oy, e["pos"][2] - ctx.oz, e["data"]] for e in b.events if e["type"] == "level_event" and e["event_id"] == 2001]
            ctx.record_check(f"{name}_{who}", sorted(told), kind="exact")


def get_scenarios() -> list[Scenario]:
    return [
        Scenario(id="block_place_log_axes", category="blocks", description="Directional oak_log axis X/Y/Z from hit face", run_fn=_sc_place_log_axes),
        Scenario(id="block_place_slab_merge", category="blocks", description="Bottom, top, and double-slab merge placement", run_fn=_sc_place_slab_top_bottom_double),
        Scenario(id="block_place_stairs_corners", category="blocks", description="Stairs facing & inner/outer corner auto-shape", run_fn=_sc_place_stairs_facings_and_corners),
        Scenario(id="block_place_directional_machines", category="blocks", description="Hopper, Piston, and Observer directional placement", run_fn=_sc_place_hopper_piston_observer),
        _make_break_time_scenario("stone", "wooden_pickaxe", 23),
        _make_break_time_scenario("stone", "stone_pickaxe", 12),
        _make_break_time_scenario("stone", "iron_pickaxe", 8),
        _make_break_time_scenario("stone", "diamond_pickaxe", 6),
        _make_break_time_scenario("stone", "diamond_pickaxe", 2, eff=5),
        _make_break_time_scenario("stone", "diamond_pickaxe", 1, eff=5, haste=2),
        _make_break_time_scenario("oak_log", "diamond_axe", 8),
        _make_break_time_scenario("dirt", "hand", 15),
        Scenario(id="block_drops_normal_vs_silk", category="blocks", description="Normal vs Silk Touch drops for stone, diamond_ore, glass, grass", run_fn=_sc_drops_normal_vs_silk_touch),
        Scenario(id="block_drops_fortune3_dist", category="blocks", description="Fortune III diamond_ore drop count distribution (24 trials)", run_fn=_sc_fortune3_distribution),
        Scenario(id="block_gravity_sand_torch", category="blocks", description="Sand fall landing & Gravel breaking onto Torch", run_fn=_sc_gravity_sand_and_torch_break),
        Scenario(id="block_scaffolding_climb", category="blocks", description="Up and down through scaffolding, sneaking, jumping or neither", run_fn=_sc_scaffolding_climb, use_tick_freeze=False),
        Scenario(id="block_walk_between_stalks", category="blocks", description="Where one gets through rows of bamboo and pointed dripstone", run_fn=_sc_walk_between_stalks, use_tick_freeze=False),
        Scenario(id="block_scaffolding_lands", category="blocks", description="Distance of scaffolding that fell and of what is put on it", run_fn=_sc_scaffolding_lands),
        Scenario(id="block_break_heard", category="blocks", description="Who is told of the sound and particles of a broken block", run_fn=_sc_break_heard, use_tick_freeze=False, needs_second_bot=True),
        Scenario(id="block_support_attachment_break", category="blocks", description="Torch and Rail pop off when support block breaks", run_fn=_sc_support_attachment_breaking),
        Scenario(id="block_neighbor_shapes", category="blocks", description="Fence, Wall, and Glass Pane dynamic neighbor connections", run_fn=_sc_neighbor_shapes_fence_wall_pane),
        Scenario(id="block_copper_wax_scrape", category="blocks", description="Honeycomb copper waxing & Axe unwax/scrape", run_fn=_sc_copper_wax_and_scrape),
        Scenario(id="block_farming_till_bonemeal", category="blocks", description="Hoe tilling, seed planting, and bone meal growth", run_fn=_sc_farming_till_and_bonemeal),
    ]
