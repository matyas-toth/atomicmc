"""Hand-written Fluid Mechanics scenarios (12 scenarios): spread, timing, infinite source, mixing, waterlogging, bubble columns, pushing."""

from __future__ import annotations

from harness.dsl import Scenario, ScenarioContext


def _sc_water_spread_shape_and_5t_timing(ctx: ScenarioContext) -> None:
    """Water source spreads 1 block per 5 ticks up to distance 7 on flat stone."""
    ctx.setblock(0, 0, 2, "water[level=0]")
    ctx.step_ticks(5)
    t5 = {str(dx): ctx.get_block(dx, 0, 2) for dx in range(0, 4)}
    ctx.step_ticks(35)  # total 40 ticks -> full 7-block diamond spread
    t40 = {str(dx): ctx.get_block(dx, 0, 2) for dx in range(0, 9)}
    ctx.record_check("water_at_5t", t5, kind="exact")
    ctx.record_check("water_at_40t", t40, kind="exact")


def _sc_lava_spread_overworld_30t(ctx: ScenarioContext) -> None:
    """Overworld lava spreads 1 block per 30 ticks up to distance 3 (levels 0, 2, 4, 6)."""
    ctx.setblock(0, 0, 2, "lava[level=0]")
    ctx.step_ticks(30)
    t30 = {str(dx): ctx.get_block(dx, 0, 2) for dx in range(0, 5)}
    ctx.step_ticks(95)  # total 125t -> full 3-block reach
    t125 = {str(dx): ctx.get_block(dx, 0, 2) for dx in range(0, 5)}
    ctx.record_check("lava_at_30t", t30, kind="exact")
    ctx.record_check("lava_at_125t", t125, kind="exact")


def _sc_water_infinite_2x2_and_line(ctx: ScenarioContext) -> None:
    """Two water sources separated by 1 air block over solid floor create a 3rd source block."""
    ctx.fill(1, 0, 1, 5, 0, 3, "stone")
    ctx.setblock(2, 0, 2, "water[level=0]")
    ctx.setblock(3, 0, 2, "air")
    ctx.setblock(4, 0, 2, "water[level=0]")
    ctx.step_ticks(12)
    ctx.record_check("middle_became_source", ctx.get_block(3, 0, 2), kind="exact")


def _sc_water_drainage_when_source_removed(ctx: ScenarioContext) -> None:
    """Removing water source drains flowing water completely within 50 ticks."""
    ctx.setblock(2, 0, 0, "water[level=0]")
    ctx.step_ticks(20)
    flowing_before = ctx.get_block(4, 0, 0)
    ctx.setblock(2, 0, 0, "air")
    ctx.step_ticks(50)
    after_drain = {str(dx): ctx.get_block(dx, 0, 0) for dx in range(2, 7)}
    ctx.record_check("flowing_before", flowing_before, kind="exact")
    ctx.record_check("drained_after_50t", after_drain, kind="exact")


def _sc_water_lava_obsidian_cobblestone_stone(ctx: ScenarioContext) -> None:
    """Fluid mixing: water onto lava source -> obsidian; water beside flowing lava -> cobblestone; lava onto water -> stone."""
    # 1) Water flows into lava source -> obsidian
    ctx.fill(1, 0, 0, 4, 0, 2, "stone")
    ctx.setblock(2, 0, 1, "water[level=0]")
    ctx.setblock(3, 0, 1, "lava[level=0]")
    # 2) Flowing water meets flowing lava -> cobblestone
    ctx.fill(1, 0, 4, 6, 0, 6, "stone")
    ctx.setblock(2, 0, 5, "water[level=0]")
    ctx.setblock(3, 0, 5, "air")
    ctx.setblock(4, 0, 5, "air")
    ctx.setblock(5, 0, 5, "lava[level=0]")
    # 3) Lava flows down onto water source -> stone
    ctx.setblock(-2, 0, 1, "water[level=0]")
    ctx.setblock(-2, 1, 1, "air")
    ctx.setblock(-2, 2, 1, "lava[level=0]")

    ctx.step_ticks(45)
    ctx.record_check("water_hits_lava_source", ctx.get_block(3, 0, 1), kind="exact")
    ctx.record_check("cobble_gen_row", {str(dx): ctx.get_block(dx, 0, 5) for dx in range(2, 6)}, kind="exact")
    ctx.record_check("lava_onto_water_stone", ctx.get_block(-2, 0, 1), kind="exact")


def _sc_waterlogging_slab_and_stairs(ctx: ScenarioContext) -> None:
    """Right-clicking a slab with water_bucket sets waterlogged=true and water flows out."""
    ctx.give("water_bucket", 1)
    ctx.select_hotbar_item("water_bucket")
    sx, sy, sz = ctx.setblock(2, 0, 0, "oak_slab[type=bottom,waterlogged=false]")
    ctx.step_ticks(2)
    ctx.bot.send_place(sx, sy, sz, face=1)
    ctx.step_ticks(8)
    ctx.record_check("slab_waterlogged", ctx.get_block(2, 0, 0), kind="exact")
    ctx.record_check("adjacent_water_flow", ctx.get_block(3, 0, 0), kind="exact")


def _sc_water_pathfinding_toward_drop(ctx: ScenarioContext) -> None:
    """Water prefers flowing toward a 1-block drop within 4 blocks instead of spreading evenly."""
    ctx.setblock(4, -1, 0, "air")  # hole 2 blocks east of source
    ctx.setblock(2, 0, 0, "water[level=0]")
    ctx.step_ticks(20)
    ctx.record_check("east_toward_hole", ctx.get_block(3, 0, 0), kind="exact")
    ctx.record_check("west_away_from_hole", ctx.get_block(1, 0, 0), kind="exact")
    ctx.record_check("north_away_from_hole", ctx.get_block(2, 0, -1), kind="exact")


def _rel_pos_from_data(ctx: ScenarioContext, resp: str) -> list[float] | None:
    import re
    nums = re.findall(r"-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?", resp)
    if len(nums) >= 3:
        return [
            round(float(nums[-3]) - ctx.ox, 3),
            round(float(nums[-2]) - ctx.oy, 3),
            round(float(nums[-1]) - ctx.oz, 3),
        ]
    return None


def _sc_bubble_column_soul_sand_up(ctx: ScenarioContext) -> None:
    """Soul sand under water sources creates upward bubble column (drag=false) and lifts items."""
    ctx.fill(1, 0, 1, 3, 4, 3, "glass")
    ctx.setblock(2, 0, 2, "soul_sand")
    for dy in range(1, 5):
        ctx.setblock(2, dy, 2, "water[level=0]")
    ctx.step_ticks(6)
    col_state = ctx.get_block(2, 2, 2)
    eid = ctx.summon("item", 2.5, 1.2, 2.5, '{Item:{id:"minecraft:stone",count:1}}')
    ctx.step_ticks(20)
    pos_rel = _rel_pos_from_data(ctx, ctx.query_data_get("@e[type=item,limit=1,sort=nearest]", "Pos"))
    ctx.record_check("bubble_column_state", col_state, kind="exact")
    ctx.record_check("item_lifted_pos", pos_rel, kind="tolerance", eps=0.05)


def _sc_bubble_column_magma_down(ctx: ScenarioContext) -> None:
    """Magma block under water sources creates downward whirlpool bubble column (drag=true)."""
    ctx.fill(1, 0, 1, 3, 4, 3, "glass")
    ctx.setblock(2, 0, 2, "magma_block")
    for dy in range(1, 5):
        ctx.setblock(2, dy, 2, "water[level=0]")
    ctx.step_ticks(6)
    ctx.record_check("magma_bubble_state", ctx.get_block(2, 2, 2), kind="exact")


def _sc_water_pushes_item_and_mob(ctx: ScenarioContext) -> None:
    """Flowing water channel pushes both item entity and NoAI pig downstream."""
    ctx.fill(1, 0, -1, 7, 0, 1, "stone")
    ctx.fill(2, 0, 0, 6, 0, 0, "air")
    ctx.setblock(2, 0, 0, "water[level=0]")
    ctx.step_ticks(25)
    ctx.summon("item", 2.5, 0.2, 0.5, '{Item:{id:"minecraft:diamond",count:1}}')
    ctx.summon("pig", 3.5, 0.1, 0.5, "{NoAI:1b}")
    ctx.step_ticks(30)
    item_pos = _rel_pos_from_data(ctx, ctx.query_data_get("@e[type=item,limit=1,sort=nearest]", "Pos"))
    pig_pos = _rel_pos_from_data(ctx, ctx.query_data_get("@e[type=pig,limit=1,sort=nearest]", "Pos"))
    ctx.record_check("item_pushed_pos", item_pos, kind="tolerance", eps=0.05)
    ctx.record_check("pig_pushed_pos", pig_pos, kind="tolerance", eps=0.05)


def _sc_water_breaks_torch_and_dust(ctx: ScenarioContext) -> None:
    """Flowing water washes away torches and redstone wire."""
    ctx.setblock(3, 0, 0, "torch")
    ctx.setblock(4, 0, 0, "redstone_wire")
    ctx.setblock(2, 0, 0, "water[level=0]")
    ctx.step_ticks(20)
    ctx.record_check("torch_washed", ctx.get_block(3, 0, 0), kind="exact")
    ctx.record_check("wire_washed", ctx.get_block(4, 0, 0), kind="exact")


def _sc_sponge_absorbs_water(ctx: ScenarioContext) -> None:
    """Dry sponge absorbs connected water blocks and turns into wet_sponge."""
    ctx.fill(1, 0, 1, 5, 0, 5, "stone")
    ctx.fill(2, 0, 2, 4, 0, 4, "water[level=0]")
    ctx.step_ticks(2)
    ctx.setblock(3, 0, 3, "sponge")
    ctx.step_ticks(4)
    ctx.record_check("sponge_became_wet", ctx.get_block(3, 0, 3), kind="exact")
    ctx.record_check("adjacent_water_absorbed", ctx.get_block(2, 0, 3), kind="exact")


def get_scenarios() -> list[Scenario]:
    return [
        Scenario(id="fluid_water_spread_5t", category="fluids", description="Water spread 5t per step up to 7 blocks", run_fn=_sc_water_spread_shape_and_5t_timing),
        Scenario(id="fluid_lava_spread_overworld_30t", category="fluids", description="Overworld lava spread 30t per step up to 3 blocks", run_fn=_sc_lava_spread_overworld_30t),
        Scenario(id="fluid_water_infinite_source", category="fluids", description="Infinite water source formation between 2 sources", run_fn=_sc_water_infinite_2x2_and_line),
        Scenario(id="fluid_water_drainage", category="fluids", description="Flowing water drains cleanly after source removal", run_fn=_sc_water_drainage_when_source_removed),
        Scenario(id="fluid_water_lava_mixing", category="fluids", description="Water + lava mixing produces obsidian, cobblestone, and stone", run_fn=_sc_water_lava_obsidian_cobblestone_stone),
        Scenario(id="fluid_waterlogging_slab", category="fluids", description="Waterlogging oak_slab with water_bucket and outflow", run_fn=_sc_waterlogging_slab_and_stairs),
        Scenario(id="fluid_water_drop_pathfinding", category="fluids", description="Water preferentially flows toward nearby drop", run_fn=_sc_water_pathfinding_toward_drop),
        Scenario(id="fluid_bubble_column_soul_sand", category="fluids", description="Soul sand upward bubble column + item lift", run_fn=_sc_bubble_column_soul_sand_up),
        Scenario(id="fluid_bubble_column_magma", category="fluids", description="Magma block downward bubble column", run_fn=_sc_bubble_column_magma_down),
        Scenario(id="fluid_water_pushes_entities", category="fluids", description="Flowing water pushes item and pig downstream", run_fn=_sc_water_pushes_item_and_mob),
        Scenario(id="fluid_water_washes_attachments", category="fluids", description="Flowing water washes away torch and redstone_wire", run_fn=_sc_water_breaks_torch_and_dust),
        Scenario(id="fluid_sponge_absorption", category="fluids", description="Dry sponge absorbs water and becomes wet_sponge", run_fn=_sc_sponge_absorbs_water),
    ]
