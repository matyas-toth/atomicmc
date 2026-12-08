"""Hand-written Inventory & Container parity scenarios (18 scenarios)."""

from __future__ import annotations

from harness.dsl import Scenario, ScenarioContext


def _sc_click_pickup_and_split(ctx: ScenarioContext) -> None:
    ctx.give("cobblestone", 10)
    ctx.step_ticks(2)
    # Left-click pick up slot 36 -> right-click place 1 in slot 37 -> right-click place 1 in slot 38 -> left-click put rest in 36
    ctx.bot.send_container_click(0, 36, button=0, mode=0)
    ctx.step_ticks(1)
    ctx.bot.send_container_click(0, 37, button=1, mode=0)
    ctx.step_ticks(1)
    ctx.bot.send_container_click(0, 38, button=1, mode=0)
    ctx.step_ticks(1)
    ctx.bot.send_container_click(0, 36, button=0, mode=0)
    ctx.step_ticks(1)
    # Right-click split slot 36 (8 -> 4 on cursor, 4 in slot)
    ctx.bot.send_container_click(0, 36, button=1, mode=0)
    ctx.step_ticks(1)
    ctx.record_check("inventory_state", ctx.snapshot_inventory(), kind="exact")


def _sc_click_quick_move_and_swap(ctx: ScenarioContext) -> None:
    ctx.give("iron_ingot", 16)
    ctx.step_ticks(2)
    # Shift-click (mode=1) moves hotbar 36 -> main inventory 9
    ctx.bot.send_container_click(0, 36, button=0, mode=1)
    ctx.step_ticks(1)
    after_quick = ctx.snapshot_inventory()
    # Swap key (mode=2, button=2 -> hotbar slot 2 / idx 38) with slot 9
    ctx.bot.send_container_click(0, 9, button=2, mode=2)
    ctx.step_ticks(1)
    after_swap = ctx.snapshot_inventory()
    ctx.record_check("after_quick_move", after_quick, kind="exact")
    ctx.record_check("after_hotbar_swap", after_swap, kind="exact")


def _sc_click_throw_and_pickup_all(ctx: ScenarioContext) -> None:
    ctx.give("oak_planks", 10)
    ctx.step_ticks(2)
    # Split into 36 (5) and 37 (5)
    ctx.bot.send_container_click(0, 36, button=1, mode=0)
    ctx.bot.send_container_click(0, 37, button=0, mode=0)
    ctx.step_ticks(1)
    # Mode 4 button 0 = drop 1 item from slot 36
    ctx.bot.send_container_click(0, 36, button=0, mode=4)
    ctx.step_ticks(1)
    after_throw1 = ctx.snapshot_inventory()
    # Mode 6 (double-click pickup_all): pick up slot 36 then double-click slot 36 to gather slot 37
    ctx.bot.send_container_click(0, 36, button=0, mode=0)
    ctx.bot.send_container_click(0, 36, button=0, mode=6)
    ctx.bot.send_container_click(0, 36, button=0, mode=0)
    ctx.step_ticks(1)
    ctx.record_check("after_throw1", after_throw1, kind="exact")
    ctx.record_check("after_pickup_all", ctx.snapshot_inventory(), kind="exact")


def _sc_click_quick_craft_drag(ctx: ScenarioContext) -> None:
    ctx.give("stone", 9)
    ctx.step_ticks(2)
    # Pick up 9 stone, left-drag across slots 37, 38, 39 -> 3 each!
    ctx.bot.send_container_click(0, 36, button=0, mode=0)
    ctx.bot.send_container_click(0, -999, button=0, mode=5)  # start even drag
    ctx.bot.send_container_click(0, 37, button=1, mode=5)
    ctx.bot.send_container_click(0, 38, button=1, mode=5)
    ctx.bot.send_container_click(0, 39, button=1, mode=5)
    ctx.bot.send_container_click(0, -999, button=2, mode=5)  # end even drag
    ctx.step_ticks(2)
    ctx.record_check("after_even_drag", ctx.snapshot_inventory(), kind="exact")


def _sc_click_creative_clone(ctx: ScenarioContext) -> None:
    ctx.cmd(f"gamemode creative {ctx.bot.username}")
    ctx.give("diamond", 1)
    ctx.step_ticks(2)
    ctx.bot.send_container_click(0, 36, button=2, mode=3)  # middle-click clone full 64 stack!
    ctx.step_ticks(1)
    ctx.bot.send_container_click(0, 37, button=0, mode=0)
    ctx.step_ticks(1)
    ctx.record_check("after_creative_clone", ctx.snapshot_inventory(), kind="exact")


def _sc_stacking_limits(ctx: ScenarioContext) -> None:
    ctx.give("ender_pearl", 20)  # max stack 16 -> 16 + 4
    ctx.give("iron_sword", 2)  # max stack 1 -> 1 + 1
    ctx.step_ticks(2)
    ctx.record_check("stack_limits_inventory", ctx.snapshot_inventory(), kind="exact")


def _sc_chest_container(ctx: ScenarioContext) -> None:
    ctx.give("diamond", 12)
    cx, cy, cz = ctx.setblock(2, 0, 0, "chest")
    ctx.step_ticks(2)
    ctx.bot.send_place(cx, cy, cz, face=1)
    ctx.step_ticks(2)
    wid = ctx.bot.open_window_id
    # Hotbar slot 0 in 27-slot chest window is index 27 + 27 = 54
    ctx.bot.send_container_click(wid, 54, button=0, mode=1)  # shift-click into chest slot 0
    ctx.step_ticks(2)
    snap = ctx.snapshot_open_container()
    ctx.bot.send_container_close(wid)
    ctx.step_ticks(1)
    ctx.record_check("chest_state", snap, kind="exact")


def _sc_furnace_container(ctx: ScenarioContext) -> None:
    ctx.give("raw_iron", 2)
    ctx.give("coal", 1)
    fx, fy, fz = ctx.setblock(2, 0, 0, "furnace")
    ctx.step_ticks(2)
    ctx.bot.send_place(fx, fy, fz, face=1)
    ctx.step_ticks(2)
    wid = ctx.bot.open_window_id
    # Furnace slots: 0=input, 1=fuel, 2=output, 3..29=main, 30..38=hotbar
    ctx.bot.send_container_click(wid, 30, button=0, mode=0)
    ctx.bot.send_container_click(wid, 0, button=0, mode=0)
    ctx.bot.send_container_click(wid, 31, button=0, mode=0)
    ctx.bot.send_container_click(wid, 1, button=0, mode=0)
    ctx.step_ticks(4)
    snap = ctx.snapshot_open_container()
    ctx.bot.send_container_close(wid)
    ctx.record_check("furnace_loaded", snap, kind="exact")


def _sc_crafting_table_container(ctx: ScenarioContext) -> None:
    ctx.give("oak_planks", 8)
    tx, ty, tz = ctx.setblock(2, 0, 0, "crafting_table")
    ctx.step_ticks(2)
    ctx.bot.send_place(tx, ty, tz, face=1)
    ctx.step_ticks(2)
    wid = ctx.bot.open_window_id
    # Crafting table: 0=out, 1..9=3x3 grid, 10..36=main, 37..45=hotbar
    ctx.bot.send_container_click(wid, 37, button=0, mode=0)
    for gslot in (1, 2, 3, 4, 6, 7, 8, 9):
        ctx.bot.send_container_click(wid, gslot, button=1, mode=0)
    ctx.step_ticks(2)
    before_take = ctx.snapshot_open_container()
    ctx.bot.send_container_click(wid, 0, button=0, mode=1)
    ctx.step_ticks(2)
    after_take = ctx.snapshot_open_container()
    ctx.bot.send_container_close(wid)
    ctx.record_check("chest_recipe_preview", before_take, kind="exact")
    ctx.record_check("chest_recipe_taken", after_take, kind="exact")


def _sc_anvil_rename_and_combine(ctx: ScenarioContext) -> None:
    ctx.cmd(f"xp set {ctx.bot.username} 30 levels")
    ctx.give("diamond_sword", 1)
    ax, ay, az = ctx.setblock(2, 0, 0, "anvil")
    ctx.step_ticks(2)
    ctx.bot.send_place(ax, ay, az, face=1)
    ctx.step_ticks(2)
    wid = ctx.bot.open_window_id
    # Anvil: 0=left, 1=right, 2=out, 3..29=main, 30..38=hotbar
    ctx.bot.send_container_click(wid, 30, button=0, mode=0)
    ctx.bot.send_container_click(wid, 0, button=0, mode=0)
    ctx.bot.send_rename_item("OracleSword")
    ctx.step_ticks(2)
    preview = ctx.snapshot_open_container()
    ctx.bot.send_container_click(wid, 2, button=0, mode=1)
    ctx.step_ticks(2)
    ctx.bot.send_container_close(wid)
    ctx.step_ticks(1)
    ctx.record_check("anvil_preview", preview, kind="exact")
    ctx.record_check("inventory_after_rename", ctx.snapshot_inventory(), kind="exact")
    ctx.record_check("xp_level_after_rename", ctx.bot.xp_level, kind="exact")


def _sc_enchanting_table_container(ctx: ScenarioContext) -> None:
    ctx.give("diamond_sword", 1)
    ctx.give("lapis_lazuli", 3)
    ex, ey, ez = ctx.setblock(2, 0, 0, "enchanting_table")
    # Place 15 bookshelves around (2, 0, 0) at radius 2
    for dx in (-2, -1, 0, 1, 2):
        ctx.setblock(2 + dx, 0, -2, "bookshelf")
        ctx.setblock(2 + dx, 0, 2, "bookshelf")
    for dz in (-1, 0, 1):
        ctx.setblock(4, 0, dz, "bookshelf")
    ctx.step_ticks(2)
    ctx.bot.send_place(ex, ey, ez, face=1)
    ctx.step_ticks(2)
    wid = ctx.bot.open_window_id
    # Enchanting: 0=item, 1=lapis, 2..28=main, 29..37=hotbar
    ctx.bot.send_container_click(wid, 29, button=0, mode=0)
    ctx.bot.send_container_click(wid, 0, button=0, mode=0)
    ctx.bot.send_container_click(wid, 30, button=0, mode=0)
    ctx.bot.send_container_click(wid, 1, button=0, mode=0)
    ctx.step_ticks(2)
    snap = ctx.snapshot_open_container()
    ctx.bot.send_container_close(wid)
    ctx.record_check("menu_type", snap["menu_type"], kind="exact")
    # Top offer level (property 2) with 13 bookshelves should be > 20
    lvl3 = int(snap["properties"].get("2", 0))
    ctx.record_check("offer3_level_high", lvl3 >= 20, kind="exact")


def _sc_grindstone_disenchant(ctx: ScenarioContext) -> None:
    ctx.give("diamond_sword", 1)
    ctx.select_hotbar_item("diamond_sword")
    ctx.cmd(f"enchant {ctx.bot.username} sharpness 5")
    gx, gy, gz = ctx.setblock(2, 0, 0, "grindstone")
    ctx.step_ticks(2)
    ctx.bot.send_place(gx, gy, gz, face=1)
    ctx.step_ticks(2)
    wid = ctx.bot.open_window_id
    # Grindstone: 0=top, 1=bottom, 2=out, 3..29=main, 30..38=hotbar
    ctx.bot.send_container_click(wid, 30, button=0, mode=0)
    ctx.bot.send_container_click(wid, 0, button=0, mode=0)
    ctx.step_ticks(2)
    snap = ctx.snapshot_open_container()
    ctx.bot.send_container_close(wid)
    ctx.record_check("grindstone_disenchant_preview", snap, kind="exact")


def _sc_smithing_table_netherite(ctx: ScenarioContext) -> None:
    ctx.give("netherite_upgrade_smithing_template", 1)
    ctx.give("diamond_sword", 1)
    ctx.give("netherite_ingot", 1)
    sx, sy, sz = ctx.setblock(2, 0, 0, "smithing_table")
    ctx.step_ticks(2)
    ctx.bot.send_place(sx, sy, sz, face=1)
    ctx.step_ticks(2)
    wid = ctx.bot.open_window_id
    # Smithing: 0=template, 1=base, 2=addition, 3=out, 4..30=main, 31..39=hotbar
    ctx.bot.send_container_click(wid, 31, button=0, mode=0)
    ctx.bot.send_container_click(wid, 0, button=0, mode=0)
    ctx.bot.send_container_click(wid, 32, button=0, mode=0)
    ctx.bot.send_container_click(wid, 1, button=0, mode=0)
    ctx.bot.send_container_click(wid, 33, button=0, mode=0)
    ctx.bot.send_container_click(wid, 2, button=0, mode=0)
    ctx.step_ticks(2)
    snap = ctx.snapshot_open_container()
    ctx.bot.send_container_close(wid)
    ctx.record_check("smithing_netherite_preview", snap, kind="exact")


def _sc_stonecutter_container(ctx: ScenarioContext) -> None:
    ctx.give("stone", 4)
    sx, sy, sz = ctx.setblock(2, 0, 0, "stonecutter")
    ctx.step_ticks(2)
    ctx.bot.send_place(sx, sy, sz, face=1)
    ctx.step_ticks(2)
    wid = ctx.bot.open_window_id
    # Stonecutter: 0=in, 1=out, 2..28=main, 29..37=hotbar
    ctx.bot.send_container_click(wid, 29, button=0, mode=0)
    ctx.bot.send_container_click(wid, 0, button=0, mode=0)
    ctx.step_ticks(1)
    ctx.bot.send_container_button_click(wid, 0)
    ctx.step_ticks(2)
    ctx.bot.drain_until(lambda c: c.container_properties.get(0) == 0, timeout=0.5)
    snap = ctx.snapshot_open_container()
    ctx.bot.send_container_close(wid)
    ctx.record_check("stonecutter_selected", snap, kind="exact")


def _sc_brewing_stand_container(ctx: ScenarioContext) -> None:
    ctx.give("blaze_powder", 1)
    ctx.give("nether_wart", 1)
    bx, by, bz = ctx.setblock(2, 0, 0, "brewing_stand")
    ctx.step_ticks(2)
    ctx.bot.send_place(bx, by, bz, face=1)
    ctx.step_ticks(2)
    wid = ctx.bot.open_window_id
    # Brewing stand: 0..2=bottles, 3=ingredient, 4=fuel, 5..31=main, 32..40=hotbar
    ctx.bot.send_container_click(wid, 32, button=0, mode=0)
    ctx.bot.send_container_click(wid, 4, button=0, mode=0)
    ctx.bot.send_container_click(wid, 33, button=0, mode=0)
    ctx.bot.send_container_click(wid, 3, button=0, mode=0)
    ctx.step_ticks(2)
    snap = ctx.snapshot_open_container()
    ctx.bot.send_container_close(wid)
    ctx.record_check("brewing_stand_loaded", snap, kind="exact")


def _sc_hopper_container(ctx: ScenarioContext) -> None:
    ctx.give("gold_ingot", 4)
    hx, hy, hz = ctx.setblock(2, 0, 0, "hopper")
    ctx.step_ticks(2)
    ctx.bot.send_place(hx, hy, hz, face=1)
    ctx.step_ticks(2)
    wid = ctx.bot.open_window_id
    # Hopper: 0..4=slots, 5..31=main, 32..40=hotbar
    ctx.bot.send_container_click(wid, 32, button=0, mode=1)
    ctx.step_ticks(2)
    snap = ctx.snapshot_open_container()
    ctx.bot.send_container_close(wid)
    ctx.record_check("hopper_state", snap, kind="exact")


def _sc_shulker_box_portable_and_no_nest(ctx: ScenarioContext) -> None:
    ctx.give("emerald", 7)
    ctx.give("shulker_box", 1)
    sx, sy, sz = ctx.setblock(2, 0, 0, "shulker_box")
    ctx.step_ticks(2)
    ctx.bot.send_place(sx, sy, sz, face=1)
    ctx.step_ticks(2)
    wid = ctx.bot.open_window_id
    # Shulker: 0..26=slots, 27..53=main, 54..62=hotbar
    ctx.bot.send_container_click(wid, 54, button=0, mode=1)  # emerald -> slot 0
    ctx.bot.send_container_click(wid, 55, button=0, mode=0)  # pick up shulker_box
    ctx.bot.send_container_click(wid, 1, button=0, mode=0)  # attempt nest -> must be rejected!
    ctx.step_ticks(2)
    snap = ctx.snapshot_open_container()
    ctx.bot.send_container_close(wid)
    ctx.record_check("shulker_no_nest_state", snap, kind="exact")


def _sc_loom_and_cartography_screens(ctx: ScenarioContext) -> None:
    lx, ly, lz = ctx.setblock(2, 0, 0, "loom")
    cx, cy, cz = ctx.setblock(2, 0, 1, "cartography_table")
    ctx.step_ticks(2)
    ctx.bot.send_place(lx, ly, lz, face=1)
    ctx.step_ticks(2)
    loom_type = ctx.bot.open_window_type
    ctx.bot.send_container_close(ctx.bot.open_window_id)
    ctx.step_ticks(1)
    ctx.bot.send_place(cx, cy, cz, face=1)
    ctx.step_ticks(2)
    carto_type = ctx.bot.open_window_type
    ctx.bot.send_container_close(ctx.bot.open_window_id)
    ctx.record_check("loom_menu_type", loom_type, kind="exact")
    ctx.record_check("cartography_menu_type", carto_type, kind="exact")


def get_scenarios() -> list[Scenario]:
    return [
        Scenario(id="inv_click_pickup_split", category="inventory", description="Mode 0 left/right pickup, single-place, and half-split", run_fn=_sc_click_pickup_and_split),
        Scenario(id="inv_click_quick_move_swap", category="inventory", description="Mode 1 shift-click quick-move & Mode 2 hotbar swap", run_fn=_sc_click_quick_move_and_swap),
        Scenario(id="inv_click_throw_pickup_all", category="inventory", description="Mode 4 throw single item & Mode 6 double-click gather", run_fn=_sc_click_throw_and_pickup_all),
        Scenario(id="inv_click_quick_craft_drag", category="inventory", description="Mode 5 quick-craft even drag across 3 slots", run_fn=_sc_click_quick_craft_drag),
        Scenario(id="inv_click_creative_clone", category="inventory", description="Mode 3 creative middle-click full-stack clone", run_fn=_sc_click_creative_clone),
        Scenario(id="inv_stacking_limits", category="inventory", description="Stacking limits for 16-stack pearls and 1-stack swords", run_fn=_sc_stacking_limits),
        Scenario(id="inv_chest_container", category="inventory", description="Chest 27-slot open & shift-click transfer", run_fn=_sc_chest_container),
        Scenario(id="inv_furnace_container", category="inventory", description="Furnace slot loading & burn/cook properties", run_fn=_sc_furnace_container),
        Scenario(id="inv_crafting_table_container", category="inventory", description="3x3 Crafting Table preview & output take", run_fn=_sc_crafting_table_container),
        Scenario(id="inv_anvil_rename", category="inventory", description="Anvil live rename, custom_name component, and XP cost", run_fn=_sc_anvil_rename_and_combine),
        Scenario(id="inv_enchanting_table", category="inventory", description="Enchanting table bookshelf level scaling", run_fn=_sc_enchanting_table_container),
        Scenario(id="inv_grindstone_disenchant", category="inventory", description="Grindstone enchantment stripping", run_fn=_sc_grindstone_disenchant),
        Scenario(id="inv_smithing_table_netherite", category="inventory", description="Smithing Table template + diamond + netherite upgrade", run_fn=_sc_smithing_table_netherite),
        Scenario(id="inv_stonecutter_container", category="inventory", description="Stonecutter button selection & output", run_fn=_sc_stonecutter_container),
        Scenario(id="inv_brewing_stand_container", category="inventory", description="Brewing Stand fuel & ingredient slots", run_fn=_sc_brewing_stand_container),
        Scenario(id="inv_hopper_container", category="inventory", description="Hopper 5-slot container open & transfer", run_fn=_sc_hopper_container),
        Scenario(id="inv_shulker_box_no_nest", category="inventory", description="Shulker Box storage & nested-shulker rejection", run_fn=_sc_shulker_box_portable_and_no_nest),
        Scenario(id="inv_loom_and_cartography", category="inventory", description="Loom & Cartography Table screen types", run_fn=_sc_loom_and_cartography_screens),
    ]
