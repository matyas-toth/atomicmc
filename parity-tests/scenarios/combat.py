"""Hand-written Combat & Damage parity scenarios (26 scenarios)."""

from __future__ import annotations

import re
from harness.dsl import Scenario, ScenarioContext


def _parse_health_from_data(resp: str) -> float | None:
    m = re.search(r"(-?\d+(?:\.\d+)?)f\b", resp)
    if m:
        return round(float(m.group(1)), 4)
    nums = re.findall(r"-?\d+(?:\.\d+)?", resp)
    return round(float(nums[-1]), 4) if nums else None


def _make_melee_weapon_scenario(weapon: str, mob: str, ench: str | None = None, lvl: int = 0) -> Scenario:
    sid = f"combat_melee_{weapon}_{mob}" + (f"_{ench}{lvl}" if ench else "")

    def run(ctx: ScenarioContext) -> None:
        ctx.cmd("time set 18000", wait=0.03)  # midnight so undead mobs never burn in daylight
        ctx.give(weapon, 1)
        ctx.select_hotbar_item(weapon)
        if ench:
            ctx.cmd(f"enchant {ctx.bot.username} {ench} {lvl}")
        eid = ctx.summon(mob, 2.0, 0.0, 0.0, "{NoAI:1b,Invulnerable:0b,Fire:-1s}")
        ctx.step_ticks(20)  # full attack cooldown recharge
        hp_before = _parse_health_from_data(ctx.query_data_get(f"@e[type={mob},limit=1,sort=nearest]", "Health"))
        if eid is not None:
            ctx.bot.send_interact(eid, action=1)
        ctx.step_ticks(2)
        hp_after = _parse_health_from_data(ctx.query_data_get(f"@e[type={mob},limit=1,sort=nearest]", "Health"))
        damage_dealt = round(hp_before - hp_after, 4) if (hp_before is not None and hp_after is not None) else None
        ctx.record_check("hp_before", hp_before, kind="tolerance", eps=1e-3)
        ctx.record_check("hp_after", hp_after, kind="tolerance", eps=1e-3)
        ctx.record_check("damage_dealt", damage_dealt, kind="tolerance", eps=1e-3)

    return Scenario(
        id=sid,
        category="combat",
        description=f"Melee attack with {weapon} ({ench or 'unenchanted'}) against {mob}",
        run_fn=run,
        meta={"weapon": weapon, "mob": mob, "ench": ench, "lvl": lvl},
    )


def _make_armor_material_scenario(material: str, dmg_amount: float) -> Scenario:
    sid = f"combat_armor_{material}_dmg{int(dmg_amount)}"

    def run(ctx: ScenarioContext) -> None:
        ctx.cmd("gamerule naturalRegeneration false", wait=0.02)
        for slot, piece in (
            ("armor.head", f"{material}_helmet"),
            ("armor.chest", f"{material}_chestplate"),
            ("armor.legs", f"{material}_leggings"),
            ("armor.feet", f"{material}_boots"),
        ):
            ctx.cmd(f"item replace entity {ctx.bot.username} {slot} with minecraft:{piece}")
        ctx.step_ticks(2)
        armor_attr = ctx.query_attribute_get(ctx.bot.username, "minecraft:armor")
        tough_attr = ctx.query_attribute_get(ctx.bot.username, "minecraft:armor_toughness")
        ctx.cmd(f"damage {ctx.bot.username} {dmg_amount} minecraft:mob_attack")
        ctx.step_ticks(2)
        hp_after = round(ctx.bot.health, 4)
        ctx.cmd("gamerule naturalRegeneration true", wait=0.02)
        ctx.record_check("armor_attribute", armor_attr, kind="tolerance", eps=1e-4)
        ctx.record_check("toughness_attribute", tough_attr, kind="tolerance", eps=1e-4)
        ctx.record_check("health_after_damage", hp_after, kind="tolerance", eps=1e-3)

    return Scenario(
        id=sid,
        category="combat",
        description=f"Full {material} armor mitigation against {dmg_amount} damage",
        run_fn=run,
        meta={"material": material, "dmg_amount": dmg_amount},
    )


def _make_fall_height_scenario(height: int, landing_block: str = "stone", feather_falling: int = 0) -> Scenario:
    sid = f"combat_fall_h{height}_{landing_block}" + (f"_ff{feather_falling}" if feather_falling else "")

    def run(ctx: ScenarioContext) -> None:
        ctx.cmd("gamerule naturalRegeneration false", wait=0.02)
        ctx.setblock(0, -1, 0, landing_block)
        if landing_block == "water":
            ctx.setblock(0, 0, 0, "water")
            ctx.setblock(1, 0, 0, "stone")
            ctx.setblock(-1, 0, 0, "stone")
            ctx.setblock(0, 0, 1, "stone")
            ctx.setblock(0, 0, -1, "stone")
        if feather_falling > 0:
            ctx.cmd(f"item replace entity {ctx.bot.username} armor.feet with minecraft:diamond_boots[minecraft:enchantments={{'minecraft:feather_falling':{feather_falling}}}]")
        ctx.step_ticks(2)
        # Simulate exact fall via client vertical position steps from height -> 0
        start_y = float(ctx.oy + height)
        ctx.cmd(f"tp {ctx.bot.username} {ctx.ox + 0.5} {start_y} {ctx.oz + 0.5}")
        ctx.step_ticks(1)
        y = start_y
        vy = 0.0
        for _ in range(max(10, height * 2)):
            vy = (vy - 0.08) * 0.98
            y += vy
            if y <= float(ctx.oy):
                ctx.bot.send_move(ctx.ox + 0.5, float(ctx.oy), ctx.oz + 0.5, on_ground=True)
                ctx.step_ticks(2)
                break
            ctx.bot.send_move(ctx.ox + 0.5, y, ctx.oz + 0.5, on_ground=False)
            ctx.step_ticks(1)
        hp_after = round(ctx.bot.health, 4)
        ctx.cmd("gamerule naturalRegeneration true", wait=0.02)
        ctx.record_check("health_after_fall", hp_after, kind="tolerance", eps=1e-2)

    return Scenario(
        id=sid,
        category="combat",
        description=f"Fall from {height} blocks onto {landing_block} (FF={feather_falling})",
        run_fn=run,
        meta={"height": height, "landing_block": landing_block, "ff": feather_falling},
    )


def _sc_crit_and_cooldown(ctx: ScenarioContext) -> None:
    ctx.give("iron_sword", 1)
    ctx.select_hotbar_item("iron_sword")
    eid = ctx.summon("iron_golem", 2.0, 0.0, 0.0, "{NoAI:1b}")
    ctx.step_ticks(20)
    # 1. Full-charge falling critical hit
    ctx.bot.send_move(ctx.ox + 0.5, float(ctx.oy) + 0.8, ctx.oz + 0.5, on_ground=False)
    ctx.step_ticks(1)
    ctx.bot.send_move(ctx.ox + 0.5, float(ctx.oy) + 0.4, ctx.oz + 0.5, on_ground=False)
    if eid is not None:
        ctx.bot.send_interact(eid, action=1)
    ctx.step_ticks(2)
    hp_after_crit = _parse_health_from_data(ctx.query_data_get("@e[type=iron_golem,limit=1,sort=nearest]", "Health"))
    # 2. Immediate uncharged attack at 4 ticks (after i-frames clear at tick 11 -> hit at tick 12 then tick 15)
    ctx.bot.send_move(ctx.ox + 0.5, float(ctx.oy), ctx.oz + 0.5, on_ground=True)
    ctx.step_ticks(15)
    if eid is not None:
        ctx.bot.send_interact(eid, action=1)
    ctx.step_ticks(2)
    hp_after_full = _parse_health_from_data(ctx.query_data_get("@e[type=iron_golem,limit=1,sort=nearest]", "Health"))
    ctx.record_check("hp_after_crit", hp_after_crit, kind="tolerance", eps=1e-2)
    ctx.record_check("hp_after_full", hp_after_full, kind="tolerance", eps=1e-2)


def _sc_iframes_and_override(ctx: ScenarioContext) -> None:
    # Hit player with 4.0 damage, immediately hit with 2.0 (blocked by i-frames), then 8.0 (higher damage overrides!)
    ctx.cmd("gamerule naturalRegeneration false", wait=0.02)
    ctx.cmd(f"damage {ctx.bot.username} 4 minecraft:generic")
    ctx.step_ticks(1)
    hp1 = round(ctx.bot.health, 4)
    ctx.cmd(f"damage {ctx.bot.username} 2 minecraft:generic")
    ctx.step_ticks(1)
    hp2 = round(ctx.bot.health, 4)
    ctx.cmd(f"damage {ctx.bot.username} 8 minecraft:generic")
    ctx.step_ticks(2)
    hp3 = round(ctx.bot.health, 4)
    ctx.cmd("gamerule naturalRegeneration true", wait=0.02)
    ctx.record_check("hp_after_4", hp1, kind="tolerance", eps=1e-3)
    ctx.record_check("hp_after_blocked_2", hp2, kind="tolerance", eps=1e-3)
    ctx.record_check("hp_after_override_8", hp3, kind="tolerance", eps=1e-3)


def _sc_protection_resistance_absorption(ctx: ScenarioContext) -> None:
    for slot, piece in (
        ("armor.head", "diamond_helmet"),
        ("armor.chest", "diamond_chestplate"),
        ("armor.legs", "diamond_leggings"),
        ("armor.feet", "diamond_boots"),
    ):
        ctx.cmd(f"item replace entity {ctx.bot.username} {slot} with minecraft:{piece}[minecraft:enchantments={{'minecraft:protection':4}}]")
    ctx.cmd(f"effect give {ctx.bot.username} resistance 60 0 true")
    ctx.cmd(f"effect give {ctx.bot.username} absorption 60 0 true")
    ctx.step_ticks(2)
    ctx.cmd(f"damage {ctx.bot.username} 20 minecraft:mob_attack")
    ctx.step_ticks(2)
    abs_amt = _parse_health_from_data(ctx.query_data_get(f"entity {ctx.bot.username}", "AbsorptionAmount"))
    ctx.record_check("health_after_20", round(ctx.bot.health, 4), kind="tolerance", eps=1e-2)
    ctx.record_check("absorption_remaining", abs_amt, kind="tolerance", eps=1e-2)


def _sc_sweeping_edge(ctx: ScenarioContext) -> None:
    ctx.give("diamond_sword", 1)
    ctx.cmd("time set 18000", wait=0.03)
    ctx.select_hotbar_item("diamond_sword")
    ctx.cmd(f"enchant {ctx.bot.username} sweeping_edge 3")
    e1 = ctx.summon("zombie", 2.0, 0.0, 0.0, "{NoAI:1b,Fire:-1s}")
    _e2 = ctx.summon("zombie", 2.0, 0.0, 0.8, "{NoAI:1b,Fire:-1s}")
    ctx.step_ticks(20)
    if e1 is not None:
        ctx.bot.send_interact(e1, action=1)
    ctx.step_ticks(2)
    h1 = _parse_health_from_data(ctx.query_data_get("@e[type=zombie,limit=1,sort=nearest]", "Health"))
    h2 = _parse_health_from_data(ctx.query_data_get("@e[type=zombie,limit=1,sort=furthest]", "Health"))
    ctx.record_check("primary_hp", h1, kind="tolerance", eps=1e-2)
    ctx.record_check("swept_hp", h2, kind="tolerance", eps=1e-2)


def _sc_knockback_vector(ctx: ScenarioContext) -> None:
    ctx.give("wooden_sword", 1)
    ctx.select_hotbar_item("wooden_sword")
    ctx.cmd(f"enchant {ctx.bot.username} knockback 2")
    ctx.step_ticks(20)  # recharge attack cooldown BEFORE summoning live-AI cow so it cannot wander!
    eid = ctx.summon("cow", 2.0, 0.0, 0.0, "{NoAI:0b}")
    ctx.step_ticks(1)
    ctx.bot.clear_capture()
    if eid is not None:
        ctx.bot.send_interact(eid, action=1)
    ctx.step_ticks(3)
    motions = [ev for ev in ctx.bot.events if ev["type"] == "entity_motion" and ev["entity_id"] == eid]
    first_mot = motions[0] if motions else None
    ctx.record_check("has_knockback_motion", first_mot is not None, kind="exact")
    if first_mot is not None:
        ctx.record_check("kb_vx", first_mot["vx"], kind="tolerance", eps=0.05)
        ctx.record_check("kb_vy", first_mot["vy"], kind="tolerance", eps=0.05)


def _sc_fire_lava_drown_suffocate_void(ctx: ScenarioContext) -> None:
    # Test exact damage values from fire, lava, drown, in_wall, starve, out_of_world via /damage
    ctx.cmd("gamerule naturalRegeneration false", wait=0.02)
    results = {}
    for dtype in ("in_fire", "lava", "drown", "in_wall", "starve", "out_of_world"):
        ctx.cmd(f"effect give {ctx.bot.username} instant_health 1 10 true")
        ctx.step_ticks(15)
        ctx.bot.drain_until(lambda c: c.health >= 19.9, timeout=1.0)
        hp0 = ctx.bot.health
        ctx.cmd(f"damage {ctx.bot.username} 4 minecraft:{dtype}")
        ctx.step_ticks(2)
        results[dtype] = round(hp0 - ctx.bot.health, 4)
    ctx.cmd("gamerule naturalRegeneration true", wait=0.02)
    ctx.record_check("env_damage_deltas", results, kind="tolerance", eps=1e-3)


def _sc_explosion_distances(ctx: ScenarioContext) -> None:
    ctx.cmd("gamerule naturalRegeneration false", wait=0.02)
    # Blast-proof obsidian pad so earlier explosions never create holes under player/TNT
    ctx.fill(-1, -1, -1, 7, -1, 1, "obsidian")
    ctx.step_ticks(1)
    hp_by_dist = {}
    for dist in (6, 3, 1):
        ctx.respawn_if_dead()
        ctx.cmd(f"tp {ctx.bot.username} {ctx.ox + 0.5} {ctx.oy} {ctx.oz + 0.5} 0 0")
        ctx.cmd(f"effect give {ctx.bot.username} instant_health 1 10 true")
        ctx.step_ticks(15)
        ctx.bot.send_move(ctx.ox + 0.5, float(ctx.oy), ctx.oz + 0.5, on_ground=True)
        ctx.step_ticks(1)
        ctx.summon("tnt", float(dist) + 0.5, 0.0, 0.5, "{fuse:4s}")
        ctx.step_ticks(6)
        hp_by_dist[str(dist)] = round(ctx.bot.health, 4)
        ctx.respawn_if_dead()
    ctx.cmd("gamerule naturalRegeneration true", wait=0.02)
    ctx.record_check("hp_by_tnt_distance", hp_by_dist, kind="tolerance", eps=0.5)


def _sc_shield_block_and_axe_disable(ctx: ScenarioContext) -> None:
    assert ctx.bot2 is not None
    # OracleB holds Shield raised; OracleA attacks with Sword (blocked) then Diamond Axe (disables shield!)
    ctx.cmd(f"item replace entity {ctx.bot2.username} weapon.offhand with minecraft:shield")
    ctx.give("diamond_sword", 1, bot=ctx.bot)
    ctx.give("diamond_axe", 1, bot=ctx.bot)
    ctx.step_ticks(2)
    # Face each other
    ctx.cmd(f"tp {ctx.bot.username} {ctx.ox + 0.5} {ctx.oy} {ctx.oz + 0.5} -90 0")
    ctx.cmd(f"tp {ctx.bot2.username} {ctx.ox + 2.5} {ctx.oy} {ctx.oz + 0.5} 90 0")
    ctx.step_ticks(2)
    # Raise shield on OracleB (offhand = 1)
    ctx.bot2.send_use_item(hand=1, yaw=90.0, pitch=0.0)
    ctx.step_ticks(8)  # 5-tick shield warm-up in vanilla MC
    ctx.select_hotbar_item("diamond_sword", bot=ctx.bot)
    ctx.step_ticks(15)
    ctx.bot.send_interact(ctx.bot2.entity_id, action=1)
    ctx.step_ticks(2)
    hp_after_blocked_sword = round(ctx.bot2.health, 4)

    ctx.select_hotbar_item("diamond_axe", bot=ctx.bot)
    ctx.step_ticks(20)
    ctx.bot.send_interact(ctx.bot2.entity_id, action=1)
    ctx.step_ticks(2)
    hp_after_axe = round(ctx.bot2.health, 4)
    ctx.record_check("hp_after_blocked_sword", hp_after_blocked_sword, kind="tolerance", eps=1e-2)
    ctx.record_check("hp_after_axe_disable", hp_after_axe, kind="tolerance", eps=1e-2)


def _sc_death_drops_and_xp(ctx: ScenarioContext) -> None:
    ctx.give("diamond", 5)
    ctx.cmd(f"xp set {ctx.bot.username} 10 levels")
    ctx.step_ticks(2)
    ctx.bot.clear_capture()
    ctx.cmd(f"kill {ctx.bot.username}")
    ctx.step_ticks(4)
    dropped_items = [ev for ev in ctx.bot.events if ev["type"] == "add_entity" and ev["entity_type"] == "minecraft:item"]
    dropped_xp = [ev for ev in ctx.bot.events if ev["type"] == "add_entity" and ev["entity_type"] == "minecraft:experience_orb"]
    ctx.bot.send_client_command(0)  # PERFORM_RESPAWN
    ctx.step_ticks(4)
    ctx.record_check("health_after_respawn", round(ctx.bot.health, 4), kind="tolerance", eps=1e-3)
    ctx.record_check("xp_level_after_respawn", ctx.bot.xp_level, kind="exact")
    ctx.record_check("dropped_item_count_ge_1", len(dropped_items) >= 1, kind="exact")
    ctx.record_check("dropped_xp_orbs_ge_1", len(dropped_xp) >= 1, kind="exact")


def get_scenarios() -> list[Scenario]:
    return [
        # Melee weapons & enchants (9)
        _make_melee_weapon_scenario("wooden_sword", "cow"),
        _make_melee_weapon_scenario("stone_sword", "cow"),
        _make_melee_weapon_scenario("iron_sword", "zombie"),
        _make_melee_weapon_scenario("diamond_sword", "zombie"),
        _make_melee_weapon_scenario("netherite_sword", "zombie"),
        _make_melee_weapon_scenario("diamond_axe", "zombie"),
        _make_melee_weapon_scenario("diamond_sword", "zombie", "sharpness", 5),
        _make_melee_weapon_scenario("diamond_sword", "zombie", "smite", 5),
        _make_melee_weapon_scenario("diamond_sword", "spider", "bane_of_arthropods", 5),
        # Armor materials × damage amounts (6)
        _make_armor_material_scenario("leather", 10.0),
        _make_armor_material_scenario("chainmail", 10.0),
        _make_armor_material_scenario("iron", 10.0),
        _make_armor_material_scenario("golden", 10.0),
        _make_armor_material_scenario("diamond", 20.0),
        _make_armor_material_scenario("netherite", 20.0),
        # Fall heights + Feather Falling + landing blocks (5)
        _make_fall_height_scenario(3, "stone"),
        _make_fall_height_scenario(10, "stone"),
        _make_fall_height_scenario(15, "stone", feather_falling=4),
        _make_fall_height_scenario(15, "hay_block"),
        _make_fall_height_scenario(15, "water"),
        # Advanced combat mechanics (6)
        Scenario(id="combat_crit_and_cooldown", category="combat", description="Critical hit & 1.9+ attack cooldown", run_fn=_sc_crit_and_cooldown),
        Scenario(id="combat_iframes_and_override", category="combat", description="10-tick i-frames & higher-damage override", run_fn=_sc_iframes_and_override),
        Scenario(id="combat_protection_resistance_absorption", category="combat", description="Protection IV + Resistance + Absorption stacking", run_fn=_sc_protection_resistance_absorption),
        Scenario(id="combat_sweeping_edge", category="combat", description="Sweeping Edge III AoE hit on adjacent mob", run_fn=_sc_sweeping_edge),
        Scenario(id="combat_knockback_vector", category="combat", description="Knockback II velocity vector", run_fn=_sc_knockback_vector),
        Scenario(id="combat_env_damage_types", category="combat", description="Fire, lava, drown, suffocation, starvation, void damage", run_fn=_sc_fire_lava_drown_suffocate_void),
        Scenario(id="combat_explosion_distances", category="combat", description="TNT explosion damage falloff at 1/3/6 blocks", run_fn=_sc_explosion_distances),
        Scenario(id="combat_shield_block_and_axe", category="combat", description="Shield blocking & axe disable (2 players)", run_fn=_sc_shield_block_and_axe_disable, needs_second_bot=True),
        Scenario(id="combat_death_drops_and_xp", category="combat", description="Death drops, XP drop, and respawn vitals reset", run_fn=_sc_death_drops_and_xp),
    ]
