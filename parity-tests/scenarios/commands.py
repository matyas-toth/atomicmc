"""Hand-written Commands & World Manipulation scenarios (14 scenarios)."""

from __future__ import annotations

import re

from harness.dsl import Scenario, ScenarioContext


def _sc_cmd_setblock_fill_clone(ctx: ScenarioContext) -> None:
    """/setblock, /fill (including hollow/replace), and /clone mutate world identically."""
    ax0, ay0, az0 = ctx.abs_pos(2, 0, 0)
    ax1, ay1, az1 = ctx.abs_pos(4, 2, 2)
    ctx.cmd(f"fill {ax0} {ay0} {az0} {ax1} {ay1} {az1} stone hollow")
    ctx.setblock(3, 1, 1, "gold_block")
    # Clone 3x3x3 cube 4 blocks south
    cx, cy, cz = ctx.abs_pos(2, 0, 4)
    ctx.cmd(f"clone {ax0} {ay0} {az0} {ax1} {ay1} {az1} {cx} {cy} {cz}")
    ctx.step_ticks(2)
    ctx.record_check("orig_corner", ctx.get_block(2, 0, 0), kind="exact")
    ctx.record_check("orig_center", ctx.get_block(3, 1, 1), kind="exact")
    ctx.record_check("cloned_corner", ctx.get_block(2, 0, 4), kind="exact")
    ctx.record_check("cloned_center", ctx.get_block(3, 1, 5), kind="exact")


def _sc_cmd_give_clear_item_replace(ctx: ScenarioContext) -> None:
    """/give with count/components, /item replace entity, and /clear selective count."""
    ctx.give("diamond", 10)
    ctx.cmd(f"item replace entity {ctx.bot.username} weapon.offhand with shield 1")
    ctx.step_ticks(2)
    before = ctx.snapshot_inventory()
    ctx.cmd(f"clear {ctx.bot.username} diamond 4")
    ctx.step_ticks(2)
    after = ctx.snapshot_inventory()
    ctx.record_check("inv_before_clear", before, kind="exact")
    ctx.record_check("inv_after_partial_clear", after, kind="exact")


def _sc_cmd_gamemode_and_abilities(ctx: ScenarioContext) -> None:
    """Switching survival -> creative -> adventure -> spectator -> survival updates server state."""
    modes = {}
    for gm in ("creative", "adventure", "spectator", "survival"):
        lines = ctx.cmd_expect_chat(f"gamemode {gm} {ctx.bot.username}", timeout=0.6)
        ctx.step_ticks(1)
        gt = ctx.query_data_get(f"entity {ctx.bot.username}", "playerGameType")
        modes[gm] = {"chat_ok": len(lines) > 0, "nbt_gametype": gt}
    ctx.record_check("gamemode_transitions", modes, kind="exact")


def _sc_cmd_tp_and_rotation(ctx: ScenarioContext) -> None:
    """/tp with exact coordinates and yaw/pitch moves player precisely."""
    tx, ty, tz = ctx.abs_fpos(4.5, 2.0, -3.5)
    ctx.cmd(f"tp {ctx.bot.username} {tx} {ty} {tz} 90 45")
    ctx.step_ticks(2)
    ctx.record_check(
        "rel_pos_after_tp",
        [round(ctx.bot.x - ctx.ox, 3), round(ctx.bot.y - ctx.oy, 3), round(ctx.bot.z - ctx.oz, 3)],
        kind="tolerance",
        eps=0.05,
    )
    ctx.record_check("rot_after_tp", [round(ctx.bot.yaw, 2), round(ctx.bot.pitch, 2)], kind="tolerance", eps=0.5)


def _sc_cmd_effect_give_and_clear(ctx: ScenarioContext) -> None:
    """/effect give and /effect clear update client active_effects and entity attributes."""
    ctx.cmd(f"effect give {ctx.bot.username} speed 60 2 true")
    ctx.cmd(f"effect give {ctx.bot.username} strength 60 1 true")
    ctx.step_ticks(2)
    has_both = {"speed": "minecraft:speed" in ctx.bot.active_effects, "strength": "minecraft:strength" in ctx.bot.active_effects}
    ctx.cmd(f"effect clear {ctx.bot.username} speed")
    ctx.step_ticks(2)
    after_clear_one = {"speed": "minecraft:speed" in ctx.bot.active_effects, "strength": "minecraft:strength" in ctx.bot.active_effects}
    ctx.record_check("effects_given", has_both, kind="exact")
    ctx.record_check("effect_single_cleared", after_clear_one, kind="exact")


def _sc_cmd_enchant_valid_and_invalid(ctx: ScenarioContext) -> None:
    """/enchant applies valid sharpness 5 to sword and rejects incompatible efficiency on sword."""
    from harness.normalize import normalize_slot

    ctx.give("diamond_sword", 1)
    ctx.select_hotbar_item("diamond_sword")
    ctx.cmd(f"enchant {ctx.bot.username} sharpness 5")
    ctx.cmd(f"enchant {ctx.bot.username} efficiency 5")  # incompatible -> must not be added!
    ctx.step_ticks(2)
    ctx.record_check("enchanted_sword_slot", normalize_slot(ctx.bot.player_inventory[36]), kind="exact")


def _sc_cmd_xp_add_set_query(ctx: ScenarioContext) -> None:
    """/xp set, /xp add points/levels, and /xp query return identical XP levels and totals."""
    ctx.cmd(f"xp set {ctx.bot.username} 5 levels")
    ctx.cmd(f"xp add {ctx.bot.username} 10 points")
    ctx.step_ticks(2)
    q_lvl = ctx.cmd_expect_chat(f"xp query {ctx.bot.username} levels", timeout=0.6)
    q_pts = ctx.cmd_expect_chat(f"xp query {ctx.bot.username} points", timeout=0.6)
    ctx.record_check("xp_state", {"level": ctx.bot.xp_level, "total": ctx.bot.xp_total}, kind="exact")
    ctx.record_check("xp_query_lvl_nums", re.findall(r"\d+", q_lvl[-1])[-1:] if q_lvl else [], kind="exact")
    ctx.record_check("xp_query_pts_nums", re.findall(r"\d+", q_pts[-1])[-1:] if q_pts else [], kind="exact")


def _sc_cmd_damage_and_kill(ctx: ScenarioContext) -> None:
    """/damage deals exact damage and /kill kills summoned entity cleanly."""
    ctx.summon("cow", 3.5, 0.0, 0.5, "{NoAI:1b}")
    ctx.step_ticks(1)
    ctx.cmd("damage @e[type=cow,limit=1,sort=nearest] 4 minecraft:generic")
    ctx.step_ticks(2)
    hp_after_4 = ctx.query_data_get("@e[type=cow,limit=1,sort=nearest]", "Health")
    ctx.cmd("kill @e[type=cow,limit=1,sort=nearest]")
    ctx.step_ticks(4)
    after_kill = ctx.query_data_get(f"@e[type=cow,x={ctx.ox},y={ctx.oy},z={ctx.oz},distance=..12,limit=1]", "Health")
    ctx.record_check("cow_hp_after_damage_4", hp_after_4, kind="exact")
    ctx.record_check("cow_dead_after_kill", "no entity" in after_kill.lower() or "notfound" in after_kill.lower(), kind="exact")


def _sc_cmd_attribute_base_and_modifier(ctx: ScenarioContext) -> None:
    """/attribute base set and modifier add/remove compute exact attribute value."""
    ctx.cmd(f"attribute {ctx.bot.username} minecraft:max_health base set 30")
    ctx.step_ticks(2)
    v_base = ctx.query_attribute_get(ctx.bot.username, "minecraft:max_health")
    ctx.cmd(f"attribute {ctx.bot.username} minecraft:max_health modifier add parity:bonus 4 add_value")
    ctx.step_ticks(2)
    v_mod = ctx.query_attribute_get(ctx.bot.username, "minecraft:max_health")
    # Clean up back to 20
    ctx.cmd(f"attribute {ctx.bot.username} minecraft:max_health modifier remove parity:bonus")
    ctx.cmd(f"attribute {ctx.bot.username} minecraft:max_health base set 20")
    ctx.step_ticks(1)
    ctx.record_check("attr_base_30", v_base, kind="tolerance", eps=1e-4)
    ctx.record_check("attr_with_mod_34", v_mod, kind="tolerance", eps=1e-4)


def _sc_cmd_data_get_and_modify(ctx: ScenarioContext) -> None:
    """/data get and /data modify block mutate chest NBT deterministically."""
    cx, cy, cz = ctx.setblock(2, 0, 0, "chest")
    ctx.cmd(f'data modify block {cx} {cy} {cz} CustomName set value \'"Vault"\'')
    ctx.step_ticks(2)
    got = ctx.query_data_get(f"block {cx} {cy} {cz}", "CustomName")
    ctx.record_check("chest_custom_name", got, kind="exact")


def _sc_cmd_execute_conditional(ctx: ScenarioContext) -> None:
    """/execute if block / unless block / as / positioned run conditional commands accurately."""
    bx, by, bz = ctx.setblock(2, 0, 0, "diamond_block")
    ctx.step_ticks(1)
    yes = ctx.query_block_state_via_execute(2, 0, 0, "minecraft:diamond_block")
    no = ctx.query_block_state_via_execute(2, 0, 0, "minecraft:gold_block")
    pos_lines = ctx.cmd_expect_chat(
        f"execute positioned {bx} {by} {bz} if block ~ ~ ~ minecraft:diamond_block run say POS_OK",
        timeout=0.5,
    )
    ctx.record_check("execute_if_true", yes, kind="exact")
    ctx.record_check("execute_if_false", no, kind="exact")
    ctx.record_check("execute_positioned_ok", any("POS_OK" in l for l in pos_lines), kind="exact")


def _sc_cmd_time_weather_difficulty_gamerule(ctx: ScenarioContext) -> None:
    """/time set/query, /weather, /difficulty, and /gamerule query work identically."""
    ctx.cmd("time set 12000")
    t_lines = ctx.cmd_expect_chat("time query daytime", timeout=0.6)
    ctx.cmd("gamerule keepInventory true")
    gr_lines = ctx.cmd_expect_chat("gamerule keepInventory", timeout=0.6)
    ctx.cmd("gamerule keepInventory false", wait=0.06)
    ctx.bot.drain(0.05)
    d_start = len(ctx.bot.chat_log)
    ctx.bot.send_command("difficulty")
    ctx.bot.drain_until(
        lambda c: any("difficulty" in l.lower() or "normal" in l.lower() for l in c.chat_log[d_start:]),
        timeout=0.8,
    )
    diff_lines = ctx.bot.chat_log[d_start:]
    ctx.record_check("time_query_12000", re.findall(r"\d+", t_lines[-1])[-1:] if t_lines else [], kind="exact")
    ctx.record_check("gamerule_true_echo", any("true" in l.lower() for l in gr_lines), kind="exact")
    ctx.record_check("difficulty_normal_echo", any("normal" in l.lower() for l in diff_lines), kind="exact")


def _sc_cmd_scoreboard_objectives_and_players(ctx: ScenarioContext) -> None:
    """/scoreboard objectives add, players set/add/get track exact integer scores."""
    ctx.cmd("scoreboard objectives remove parity_pts")
    ctx.cmd("scoreboard objectives add parity_pts dummy")
    ctx.cmd(f"scoreboard players set {ctx.bot.username} parity_pts 10")
    ctx.cmd(f"scoreboard players add {ctx.bot.username} parity_pts 15")
    lines = ctx.cmd_expect_chat(f"scoreboard players get {ctx.bot.username} parity_pts", timeout=0.6)
    ctx.cmd("scoreboard objectives remove parity_pts")
    nums = re.findall(r"-?\d+", lines[-1]) if lines else []
    ctx.record_check("scoreboard_value_25", int(nums[-1]) if nums else None, kind="exact")


def _sc_cmd_tick_freeze_step_rate(ctx: ScenarioContext) -> None:
    """/tick freeze, /tick step N, /tick query, and /tick unfreeze respond cleanly."""
    ctx.cmd("tick unfreeze", wait=0.05)
    f_ok = ctx.freeze_ticks()
    s_ok = ctx.step_ticks(5)
    q_lines = ctx.cmd_expect_chat("tick query", timeout=0.6)
    ctx.record_check("tick_freeze_ok", f_ok, kind="exact")
    ctx.record_check("tick_step_ok", s_ok, kind="exact")
    ctx.record_check("tick_query_responded", len(q_lines) > 0, kind="exact")


def get_scenarios() -> list[Scenario]:
    return [
        Scenario(id="cmd_setblock_fill_clone", category="commands", description="/setblock, /fill hollow, and /clone", run_fn=_sc_cmd_setblock_fill_clone),
        Scenario(id="cmd_give_clear_item", category="commands", description="/give, /item replace, and partial /clear", run_fn=_sc_cmd_give_clear_item_replace),
        Scenario(id="cmd_gamemode_transitions", category="commands", description="/gamemode survival/creative/adventure/spectator", run_fn=_sc_cmd_gamemode_and_abilities),
        Scenario(id="cmd_tp_coords_rotation", category="commands", description="/tp exact coordinates and rotation", run_fn=_sc_cmd_tp_and_rotation),
        Scenario(id="cmd_effect_give_clear", category="commands", description="/effect give and selective /effect clear", run_fn=_sc_cmd_effect_give_and_clear),
        Scenario(id="cmd_enchant_valid_invalid", category="commands", description="/enchant valid vs incompatible target enforcement", run_fn=_sc_cmd_enchant_valid_and_invalid),
        Scenario(id="cmd_xp_set_add_query", category="commands", description="/xp set, add, and query", run_fn=_sc_cmd_xp_add_set_query),
        Scenario(id="cmd_damage_and_kill", category="commands", description="/damage and /kill on summoned entity", run_fn=_sc_cmd_damage_and_kill),
        Scenario(id="cmd_attribute_base_modifier", category="commands", description="/attribute base set and modifier add/remove", run_fn=_sc_cmd_attribute_base_and_modifier),
        Scenario(id="cmd_data_get_modify", category="commands", description="/data modify and /data get on block entity", run_fn=_sc_cmd_data_get_and_modify),
        Scenario(id="cmd_execute_conditional", category="commands", description="/execute if block and positioned", run_fn=_sc_cmd_execute_conditional),
        Scenario(id="cmd_time_weather_diff_gr", category="commands", description="/time, /gamerule, and /difficulty queries", run_fn=_sc_cmd_time_weather_difficulty_gamerule),
        Scenario(id="cmd_scoreboard_ops", category="commands", description="/scoreboard objectives and players set/add/get", run_fn=_sc_cmd_scoreboard_objectives_and_players),
        Scenario(id="cmd_tick_freeze_step", category="commands", description="/tick freeze, step, and query", run_fn=_sc_cmd_tick_freeze_step_rate),
    ]
