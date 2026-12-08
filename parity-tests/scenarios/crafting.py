"""Hand-written Crafting, Smelting & Brewing parity scenarios (14 scenarios)."""

from __future__ import annotations

from harness.dsl import Scenario, ScenarioContext


def _sc_craft_2x2_planks_and_sticks(ctx: ScenarioContext) -> None:
    ctx.give("oak_log", 2)
    ctx.step_ticks(2)
    # 2x2 player crafting grid: 0=out, 1..4=grid, 36=hotbar0
    ctx.bot.send_container_click(0, 36, button=0, mode=0)
    ctx.bot.send_container_click(0, 1, button=1, mode=0)
    ctx.bot.send_container_click(0, 36, button=0, mode=0)
    ctx.step_ticks(1)
    ctx.bot.send_container_click(0, 0, button=0, mode=1)
    ctx.step_ticks(1)
    ctx.record_check("inv_after_2x2_planks", ctx.snapshot_inventory(), kind="exact")


def _sc_craft_3x3_iron_pickaxe(ctx: ScenarioContext) -> None:
    ctx.give("iron_ingot", 3)
    ctx.give("stick", 2)
    tx, ty, tz = ctx.setblock(2, 0, 0, "crafting_table")
    ctx.step_ticks(2)
    ctx.bot.send_place(tx, ty, tz, face=1)
    ctx.step_ticks(2)
    wid = ctx.bot.open_window_id
    ctx.bot.send_container_click(wid, 37, button=0, mode=0)
    for s in (1, 2, 3):
        ctx.bot.send_container_click(wid, s, button=1, mode=0)
    ctx.bot.send_container_click(wid, 38, button=0, mode=0)
    for s in (5, 8):
        ctx.bot.send_container_click(wid, s, button=1, mode=0)
    ctx.step_ticks(2)
    ctx.bot.send_container_click(wid, 0, button=0, mode=1)
    ctx.step_ticks(2)
    ctx.bot.send_container_close(wid)
    ctx.step_ticks(1)
    ctx.record_check("inv_after_iron_pickaxe", ctx.snapshot_inventory(), kind="exact")


def _sc_craft_cake_bucket_remainder(ctx: ScenarioContext) -> None:
    ctx.give("milk_bucket", 3)
    ctx.give("sugar", 2)
    ctx.give("egg", 1)
    ctx.give("wheat", 3)
    tx, ty, tz = ctx.setblock(2, 0, 0, "crafting_table")
    ctx.step_ticks(2)
    ctx.bot.send_place(tx, ty, tz, face=1)
    ctx.step_ticks(2)
    wid = ctx.bot.open_window_id
    # 3 milk buckets occupy hotbar slots 37, 38, 39; sugar=40; egg=41; wheat=42
    for i, g in enumerate((1, 2, 3)):
        ctx.bot.send_container_click(wid, 37 + i, button=0, mode=0)
        ctx.bot.send_container_click(wid, g, button=0, mode=0)
    ctx.bot.send_container_click(wid, 40, button=0, mode=0)
    ctx.bot.send_container_click(wid, 4, button=1, mode=0)
    ctx.bot.send_container_click(wid, 6, button=1, mode=0)
    ctx.bot.send_container_click(wid, 41, button=0, mode=0)
    ctx.bot.send_container_click(wid, 5, button=0, mode=0)
    ctx.bot.send_container_click(wid, 42, button=0, mode=0)
    for g in (7, 8, 9):
        ctx.bot.send_container_click(wid, g, button=1, mode=0)
    ctx.step_ticks(2)
    ctx.bot.send_container_click(wid, 0, button=0, mode=1)
    ctx.step_ticks(2)
    snap = ctx.snapshot_open_container()
    ctx.bot.send_container_close(wid)
    ctx.record_check("cake_and_empty_bucket_remainders", snap, kind="exact")


def _make_smelt_timing_scenario(station: str, item_in: str, fuel: str, expected_ticks: int) -> Scenario:
    def run(ctx: ScenarioContext) -> None:
        ctx.give(item_in, 1)
        ctx.give(fuel, 1)
        fx, fy, fz = ctx.setblock(2, 0, 0, station)
        ctx.step_ticks(2)
        ctx.bot.send_place(fx, fy, fz, face=1)
        ctx.step_ticks(2)
        wid = ctx.bot.open_window_id
        ctx.bot.send_container_click(wid, 30, button=0, mode=0)
        ctx.bot.send_container_click(wid, 0, button=0, mode=0)
        ctx.step_ticks(1)
        ctx.bot.send_container_click(wid, 31, button=0, mode=0)
        ctx.bot.send_container_click(wid, 1, button=0, mode=0)
        ctx.step_ticks(1)
        # Check right BEFORE completion (expected_ticks - 5) and right AFTER (expected_ticks + 10)
        ctx.step_ticks(expected_ticks - 6)
        before_out = ctx.snapshot_open_container()["slots"].get("2")
        ctx.step_ticks(16)
        after_out = ctx.snapshot_open_container()["slots"].get("2")
        fuel_slot = ctx.snapshot_open_container()["slots"].get("1")
        # Take output to verify smelting XP payout!
        xp_before = ctx.bot.xp_total
        ctx.bot.send_container_click(wid, 2, button=0, mode=1)
        ctx.step_ticks(2)
        xp_after = ctx.bot.xp_total
        ctx.bot.send_container_close(wid)
        ctx.record_check("output_before_completion", before_out, kind="exact")
        ctx.record_check("output_after_completion", after_out, kind="exact")
        ctx.record_check("fuel_slot_after", fuel_slot, kind="exact")
        # Vanilla fractional smelt XP (e.g. beef=0.35, raw_iron=0.7, sand=0.1) stochastically rounds
        # floor/ceil on a single item; raw_gold=1.0 XP is exact integer, others verify [0..1] bounds.
        xp_delta = xp_after - xp_before
        if item_in == "raw_gold":
            ctx.record_check("xp_gained_from_smelt", xp_delta, kind="exact")
        else:
            ctx.record_check("xp_gained_in_bounds", 0 <= xp_delta <= 2, kind="exact")

    return Scenario(
        id=f"craft_smelt_{station}_{item_in}_{fuel}",
        category="crafting",
        description=f"{station} smelting {item_in} with {fuel} in {expected_ticks} ticks",
        run_fn=run,
        meta={"station": station, "item_in": item_in, "fuel": fuel, "ticks": expected_ticks},
    )


def _sc_campfire_cooking_600t(ctx: ScenarioContext) -> None:
    ctx.give("beef", 1)
    ctx.select_hotbar_item("beef")
    cx, cy, cz = ctx.setblock(2, 0, 0, "campfire")
    ctx.step_ticks(2)
    ctx.bot.clear_capture()
    ctx.bot.send_place(cx, cy, cz, face=1)
    ctx.step_ticks(598)
    early_drops = [ev for ev in ctx.bot.events if ev["type"] == "add_entity" and ev["entity_type"] == "minecraft:item"]
    ctx.step_ticks(5)
    after_drops = [ev for ev in ctx.bot.events if ev["type"] == "add_entity" and ev["entity_type"] == "minecraft:item"]
    ctx.record_check("dropped_before_600t", len(early_drops) > 0, kind="exact")
    ctx.record_check("dropped_by_603t", len(after_drops) > 0, kind="exact")


def _sc_fuel_burn_times(ctx: ScenarioContext) -> None:
    # Check property 1 (max burn time) for oak_planks (300t), coal (1600t), blaze_rod (2400t)
    burn_max = {}
    for idx, fuel in enumerate(("oak_planks", "coal", "blaze_rod")):
        ctx.cmd(f"clear {ctx.bot.username}")
        ctx.give("raw_iron", 1)
        ctx.give(fuel, 1)
        fx, fy, fz = ctx.setblock(2, 0, idx - 1, "furnace")
        ctx.step_ticks(2)
        ctx.bot.container_properties.clear()
        ctx.bot.send_place(fx, fy, fz, face=1)
        ctx.step_ticks(2)
        wid = ctx.bot.open_window_id
        ctx.bot.send_container_click(wid, 30, button=0, mode=0)
        ctx.bot.send_container_click(wid, 0, button=0, mode=0)
        ctx.step_ticks(1)
        ctx.bot.send_container_click(wid, 31, button=0, mode=0)
        ctx.bot.send_container_click(wid, 1, button=0, mode=0)
        ctx.step_ticks(3)
        ctx.bot.drain_until(lambda c: c.container_properties.get(1, 0) > 0, timeout=1.0)
        burn_max[fuel] = ctx.bot.container_properties.get(1)
        ctx.bot.send_container_close(wid)
        ctx.step_ticks(1)
    ctx.record_check("fuel_burn_durations", burn_max, kind="exact")


def _sc_brewing_400tick_awkward_and_swiftness(ctx: ScenarioContext) -> None:
    ctx.cmd(f"give {ctx.bot.username} minecraft:potion[minecraft:potion_contents={{potion:'minecraft:water'}}] 1")
    ctx.give("nether_wart", 1)
    ctx.give("blaze_powder", 1)
    bx, by, bz = ctx.setblock(2, 0, 0, "brewing_stand")
    ctx.step_ticks(2)
    ctx.bot.send_place(bx, by, bz, face=1)
    ctx.step_ticks(2)
    wid = ctx.bot.open_window_id
    ctx.bot.send_container_click(wid, 32, button=0, mode=0)
    ctx.bot.send_container_click(wid, 0, button=0, mode=0)
    ctx.bot.send_container_click(wid, 33, button=0, mode=0)
    ctx.bot.send_container_click(wid, 3, button=0, mode=0)
    ctx.bot.send_container_click(wid, 34, button=0, mode=0)
    ctx.bot.send_container_click(wid, 4, button=0, mode=0)
    ctx.step_ticks(395)
    before_brew = ctx.snapshot_open_container()["slots"].get("0")
    ctx.step_ticks(10)
    after_brew = ctx.snapshot_open_container()["slots"].get("0")
    ctx.bot.send_container_close(wid)
    ctx.record_check("bottle_at_395t", before_brew, kind="exact")
    ctx.record_check("bottle_at_405t", after_brew, kind="exact")


def _sc_craft_shapeless_dye(ctx: ScenarioContext) -> None:
    ctx.give("white_wool", 1)
    ctx.give("red_dye", 1)
    ctx.step_ticks(2)
    ctx.bot.send_container_click(0, 36, button=0, mode=0)
    ctx.bot.send_container_click(0, 1, button=0, mode=0)
    ctx.bot.send_container_click(0, 37, button=0, mode=0)
    ctx.bot.send_container_click(0, 4, button=0, mode=0)
    ctx.step_ticks(1)
    ctx.bot.send_container_click(0, 0, button=0, mode=1)
    ctx.step_ticks(1)
    ctx.record_check("inv_after_red_wool", ctx.snapshot_inventory(), kind="exact")


def _sc_craft_mirrored_bow(ctx: ScenarioContext) -> None:
    ctx.give("stick", 3)
    ctx.give("string", 3)
    tx, ty, tz = ctx.setblock(2, 0, 0, "crafting_table")
    ctx.step_ticks(2)
    ctx.bot.send_place(tx, ty, tz, face=1)
    ctx.step_ticks(2)
    wid = ctx.bot.open_window_id
    # Mirrored bow: sticks on left/middle (2, 1, 8? no: standard is sticks at 2,6,8 & string at 3,6? standard is sticks 2,4,8 & string 3,6,9; mirror is sticks 2,6,8 & string 1,4,7)
    ctx.bot.send_container_click(wid, 37, button=0, mode=0)
    for s in (2, 6, 8):
        ctx.bot.send_container_click(wid, s, button=1, mode=0)
    ctx.step_ticks(1)
    ctx.bot.send_container_click(wid, 38, button=0, mode=0)
    for s in (1, 4, 7):
        ctx.bot.send_container_click(wid, s, button=1, mode=0)
    ctx.step_ticks(2)
    ctx.bot.drain_until(lambda c: bool(c.open_window_slots) and c.open_window_slots[0] is not None, timeout=1.2)
    out = ctx.snapshot_open_container()["slots"].get("0")
    ctx.bot.send_container_close(wid)
    ctx.record_check("mirrored_bow_output", out, kind="exact")


def _sc_craft_firework_rocket(ctx: ScenarioContext) -> None:
    ctx.give("paper", 1)
    ctx.give("gunpowder", 1)
    ctx.step_ticks(2)
    ctx.bot.send_container_click(0, 36, button=0, mode=0)
    ctx.bot.send_container_click(0, 1, button=0, mode=0)
    ctx.bot.send_container_click(0, 37, button=0, mode=0)
    ctx.bot.send_container_click(0, 2, button=0, mode=0)
    ctx.step_ticks(1)
    ctx.bot.send_container_click(0, 0, button=0, mode=1)
    ctx.step_ticks(1)
    ctx.record_check("firework_rocket_crafted", ctx.snapshot_inventory(), kind="exact")


def get_scenarios() -> list[Scenario]:
    return [
        Scenario(id="craft_2x2_planks", category="crafting", description="2x2 player grid oak_log -> 4 oak_planks", run_fn=_sc_craft_2x2_planks_and_sticks),
        Scenario(id="craft_3x3_iron_pickaxe", category="crafting", description="3x3 Crafting Table Iron Pickaxe", run_fn=_sc_craft_3x3_iron_pickaxe),
        Scenario(id="craft_cake_bucket_remainder", category="crafting", description="Cake recipe leaves 3 empty bucket remainders", run_fn=_sc_craft_cake_bucket_remainder),
        _make_smelt_timing_scenario("furnace", "raw_iron", "coal", 200),
        _make_smelt_timing_scenario("furnace", "raw_gold", "lava_bucket", 200),
        _make_smelt_timing_scenario("blast_furnace", "raw_iron", "coal", 100),
        _make_smelt_timing_scenario("smoker", "beef", "coal", 100),
        Scenario(id="craft_campfire_600t", category="crafting", description="Campfire cooking exact 600-tick drop", run_fn=_sc_campfire_cooking_600t),
        Scenario(id="craft_fuel_burn_times", category="crafting", description="Exact fuel burn durations (planks 300t, coal 1600t, blaze_rod 2400t)", run_fn=_sc_fuel_burn_times),
        Scenario(id="craft_brewing_400t_awkward", category="crafting", description="Brewing Stand exact 400-tick water -> awkward potion", run_fn=_sc_brewing_400tick_awkward_and_swiftness),
        Scenario(id="craft_shapeless_red_wool", category="crafting", description="Shapeless white_wool + red_dye -> red_wool", run_fn=_sc_craft_shapeless_dye),
        Scenario(id="craft_mirrored_bow", category="crafting", description="Horizontally mirrored Bow recipe", run_fn=_sc_craft_mirrored_bow),
        Scenario(id="craft_firework_rocket", category="crafting", description="Firework Rocket flight duration component", run_fn=_sc_craft_firework_rocket),
        _make_smelt_timing_scenario("furnace", "sand", "oak_planks", 200),
    ]
