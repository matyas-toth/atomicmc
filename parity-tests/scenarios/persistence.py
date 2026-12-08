"""Hand-written Persistence, Save-All, Restart & Anvil .mca NBT scenarios (8 scenarios)."""

from __future__ import annotations

import re

from harness.dsl import Scenario, ScenarioContext


def _sc_persist_player_inventory_and_components(ctx: ScenarioContext) -> None:
    """Player inventory including enchanted sword + renamed stack persists identically across restart."""
    ctx.give("diamond_sword", 1)
    ctx.select_hotbar_item("diamond_sword")
    ctx.cmd(f"enchant {ctx.bot.username} sharpness 5")
    ctx.cmd(f"enchant {ctx.bot.username} unbreaking 3")
    ctx.give('apple[minecraft:custom_name=\'"SavedApple"\']', 12)
    ctx.give("shulker_box", 1)
    ctx.step_ticks(4)
    before = ctx.snapshot_inventory()
    ctx.restart_and_reconnect()
    after = ctx.snapshot_inventory()
    ctx.record_check("inventory_before_restart", before, kind="exact")
    ctx.record_check("inventory_after_restart", after, kind="exact")


def _sc_persist_player_vitals_xp_effects(ctx: ScenarioContext) -> None:
    """Player HP, food, XP level/points, and active potion effects survive server restart."""
    ctx.cmd(f"damage {ctx.bot.username} 7 minecraft:generic")
    ctx.cmd(f"xp set {ctx.bot.username} 15 levels")
    ctx.cmd(f"xp add {ctx.bot.username} 12 points")
    ctx.cmd(f"effect give {ctx.bot.username} speed 200 1 true")
    ctx.step_ticks(4)
    ctx.restart_and_reconnect()
    ctx.record_check("hp_after_restart", ctx.bot.health, kind="tolerance", eps=0.01)
    ctx.record_check("xp_after_restart", {"level": ctx.bot.xp_level, "total": ctx.bot.xp_total}, kind="exact")
    ctx.record_check("speed_effect_persisted", "minecraft:speed" in ctx.bot.active_effects, kind="exact")


def _sc_persist_placed_blocks_and_states(ctx: ScenarioContext) -> None:
    """Placed directional blocks (stairs, slab, redstone repeater, waterlogged slab) survive restart."""
    ctx.setblock(2, 0, 0, "oak_stairs[facing=east,half=top,shape=straight]")
    ctx.setblock(3, 0, 0, "oak_slab[type=double,waterlogged=false]")
    ctx.setblock(4, 0, 0, "repeater[facing=south,delay=3,locked=false,powered=false]")
    ctx.setblock(5, 0, 0, "oak_log[axis=x]")
    ctx.step_ticks(4)
    ctx.restart_and_reconnect()
    ctx.cmd(f"tp {ctx.bot.username} {ctx.ox + 0.5} {ctx.oy} {ctx.oz + 0.5}")
    ctx.bot.send_move(ctx.ox + 0.5, float(ctx.oy), ctx.oz + 0.5, 0.0, 0.0, True)
    ctx.bot.drain_until(lambda c: (ctx.ox // 16, ctx.oz // 16) in c.chunks, timeout=5.0)
    ctx.bot.drain(0.2)
    states = {
        "stairs": ctx.get_block(2, 0, 0),
        "slab": ctx.get_block(3, 0, 0),
        "repeater": ctx.get_block(4, 0, 0),
        "log": ctx.get_block(5, 0, 0),
    }
    ctx.record_check("blocks_after_restart", states, kind="exact")


def _sc_persist_block_entities_chest_furnace_sign(ctx: ScenarioContext) -> None:
    """Chest contents, furnace inventory, and sign text persist across restart."""
    cx, cy, cz = ctx.setblock(2, 0, 0, "chest")
    fx, fy, fz = ctx.setblock(3, 0, 0, "furnace[facing=north]")
    sx, sy, sz = ctx.setblock(4, 0, 0, "oak_sign")
    ctx.cmd(f"item replace block {cx} {cy} {cz} container.0 with diamond 16")
    ctx.cmd(f"item replace block {cx} {cy} {cz} container.5 with emerald 7")
    ctx.cmd(f"item replace block {fx} {fy} {fz} container.0 with raw_iron 8")
    ctx.cmd(f"item replace block {fx} {fy} {fz} container.2 with iron_ingot 4")
    ctx.cmd(f'data merge block {sx} {sy} {sz} {{front_text:{{messages:[\'\"Parity\"\',\'\"Oracle\"\',\'\"Test\"\',\'\"1.21.8\"\']}}}}')
    ctx.step_ticks(4)
    ctx.restart_and_reconnect()
    chest_items = ctx.query_data_get(f"block {cx} {cy} {cz}", "Items")
    furnace_items = ctx.query_data_get(f"block {fx} {fy} {fz}", "Items")
    sign_front = ctx.query_data_get(f"block {sx} {sy} {sz}", "front_text.messages")
    ctx.record_check("chest_items_after_restart", chest_items, kind="exact")
    ctx.record_check("furnace_items_after_restart", furnace_items, kind="exact")
    ctx.record_check("sign_text_after_restart", sign_front, kind="exact")


def _sc_persist_entities_nbt_and_health(ctx: ScenarioContext) -> None:
    """Named cow with custom health and NoAI survives server restart intact."""
    ctx.summon("cow", 3.5, 0.0, 0.5, '{NoAI:1b,PersistenceRequired:1b,Health:6.0f,CustomName:\'"Bessie"\'}')
    ctx.step_ticks(4)
    ctx.restart_and_reconnect()
    hp = ctx.query_data_get("@e[type=cow,limit=1,sort=nearest]", "Health")
    cname = ctx.query_data_get("@e[type=cow,limit=1,sort=nearest]", "CustomName")
    ctx.record_check("cow_health_after_restart", hp, kind="exact")
    ctx.record_check("cow_name_after_restart", cname, kind="exact")


def _sc_persist_mca_region_blocks_and_be_nbt(ctx: ScenarioContext) -> None:
    """Direct Anvil .mca disk verification: save-all flushes exact block states and chest NBT to region/r.x.z.mca."""
    cx, cy, cz = ctx.setblock(2, 0, 0, "chest[facing=north,type=single,waterlogged=false]")
    ctx.setblock(3, 0, 0, "diamond_block")
    ctx.setblock(4, 0, 0, "oak_slab[type=top,waterlogged=false]")
    ctx.cmd(f"item replace block {cx} {cy} {cz} container.0 with netherite_ingot 5")
    ctx.step_ticks(4)
    mca = ctx.observe_mca_box(2, 0, 0, 4, 0, 0)
    ctx.record_check("mca_files_present", mca["mca_present"], kind="exact")
    ctx.record_check("mca_blocks", mca["blocks"], kind="exact")
    ctx.record_check("mca_block_entities", mca["block_entities"], kind="exact")


def _sc_persist_mca_entities_region_nbt(ctx: ScenarioContext) -> None:
    """Direct Anvil entities/r.x.z.mca verification: summoned pig persists in entity region file."""
    ctx.summon("pig", 3.5, 0.0, 0.5, "{NoAI:1b,PersistenceRequired:1b,Health:8.0f}")
    ctx.step_ticks(4)
    mca = ctx.observe_mca_box(2, -1, -1, 5, 2, 2)
    pig_entries = [
        {"id": e.get("id"), "Health": e.get("Health"), "NoAI": e.get("NoAI")}
        for e in mca["entities"]
        if e.get("id") == "minecraft:pig"
    ]
    ctx.record_check("mca_pig_entities", pig_entries, kind="exact")


def _sc_persist_ender_chest_across_restart(ctx: ScenarioContext) -> None:
    """Items stored in player's Ender Chest survive server restart."""
    ctx.cmd(f"item replace entity {ctx.bot.username} enderchest.0 with diamond 32")
    ctx.step_ticks(4)
    ctx.restart_and_reconnect()
    ec = ctx.query_data_get(f"entity {ctx.bot.username}", "EnderItems")
    ctx.record_check("ender_chest_after_restart", ec, kind="exact")


def get_scenarios() -> list[Scenario]:
    return [
        Scenario(id="persist_player_inventory", category="persistence", description="Player inventory & item components survive restart", run_fn=_sc_persist_player_inventory_and_components, needs_fresh_server=True),
        Scenario(id="persist_player_vitals_xp_effects", category="persistence", description="Player HP, XP, and active effects survive restart", run_fn=_sc_persist_player_vitals_xp_effects, needs_fresh_server=True),
        Scenario(id="persist_placed_blocks", category="persistence", description="Placed block states survive restart", run_fn=_sc_persist_placed_blocks_and_states, needs_fresh_server=True),
        Scenario(id="persist_block_entities", category="persistence", description="Chest, furnace, and sign block entities survive restart", run_fn=_sc_persist_block_entities_chest_furnace_sign, needs_fresh_server=True),
        Scenario(id="persist_entities_nbt", category="persistence", description="Summoned mob health & custom name survive restart", run_fn=_sc_persist_entities_nbt_and_health, needs_fresh_server=True),
        Scenario(id="persist_mca_blocks_be", category="persistence", description="Direct Anvil .mca block & block-entity NBT verification", run_fn=_sc_persist_mca_region_blocks_and_be_nbt, needs_fresh_server=True),
        Scenario(id="persist_mca_entities", category="persistence", description="Direct Anvil entities/*.mca NBT verification", run_fn=_sc_persist_mca_entities_region_nbt, needs_fresh_server=True),
        Scenario(id="persist_ender_chest", category="persistence", description="Player Ender Chest contents survive restart", run_fn=_sc_persist_ender_chest_across_restart, needs_fresh_server=True),
    ]
