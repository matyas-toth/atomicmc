"""Hand-written Entities, Physics, Vehicles, Projectiles & Attributes scenarios (14 scenarios)."""

from __future__ import annotations

import re

from harness.dsl import Scenario, ScenarioContext


def _parse_pos_list(resp: str) -> list[float] | None:
    nums = re.findall(r"-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?", resp)
    if len(nums) >= 3:
        return [round(float(nums[-3]), 4), round(float(nums[-2]), 4), round(float(nums[-1]), 4)]
    return None


def _rel_pos(ctx: ScenarioContext, raw: list[float] | None) -> list[float] | None:
    if raw is None:
        return None
    return [round(raw[0] - ctx.ox, 4), round(raw[1] - ctx.oy, 4), round(raw[2] - ctx.oz, 4)]


def _sc_item_gravity_and_drag_per_tick(ctx: ScenarioContext) -> None:
    """Item entity dropped from y+5 falls with gravity 0.04 and drag 0.98 per tick."""
    ctx.summon("item", 2.5, 5.0, 0.5, '{Item:{id:"minecraft:stone",count:1},Motion:[0.0,0.0,0.0]}')
    trajectory = []
    for t in (1, 2, 5, 10, 20):
        step = t - (trajectory[-1]["t"] if trajectory else 0)
        ctx.step_ticks(step)
        pos = _rel_pos(ctx, _parse_pos_list(ctx.query_data_get("@e[type=item,limit=1,sort=nearest]", "Pos")))
        trajectory.append({"t": t, "pos": pos})
    ctx.record_check("item_fall_trajectory", trajectory, kind="tolerance", eps=0.05)


def _sc_falling_block_gravity_per_tick(ctx: ScenarioContext) -> None:
    """Falling sand entity trajectory and landing block conversion."""
    ctx.setblock(2, 6, 0, "sand")
    trajectory = []
    for t in (2, 5, 10, 15, 25):
        step = t - (trajectory[-1]["t"] if trajectory else 0)
        ctx.step_ticks(step)
        pos = _rel_pos(ctx, _parse_pos_list(ctx.query_data_get("@e[type=falling_block,limit=1,sort=nearest]", "Pos")))
        trajectory.append({"t": t, "pos": pos, "landed": ctx.get_block(2, 0, 0)})
    ctx.record_check("falling_sand_trajectory", trajectory, kind="tolerance", eps=0.05)


def _sc_tnt_80t_fuse_and_explosion(ctx: ScenarioContext) -> None:
    """Primed TNT with default 80-tick fuse explodes on tick 80 and destroys surrounding stone."""
    ctx.fill(1, 0, -1, 3, 1, 1, "stone")
    ctx.setblock(2, 0, 0, "air")
    ctx.summon("tnt", 2.5, 0.0, 0.5, "{fuse:80}")
    ctx.step_ticks(78)
    intact_78 = ctx.get_block(3, 0, 0)
    ctx.step_ticks(5)
    after_83 = ctx.get_block(3, 0, 0)
    explode_events = [ev["type"] for ev in ctx.bot.events if ev["type"] == "explode"]
    ctx.record_check("stone_intact_at_78t", intact_78, kind="exact")
    ctx.record_check("stone_destroyed_at_83t", after_83, kind="exact")
    ctx.record_check("explode_packet_sent", len(explode_events) > 0, kind="exact")


def _sc_arrow_ballistic_trajectory(ctx: ScenarioContext) -> None:
    """Arrow launched horizontally with fixed velocity follows vanilla gravity 0.05 & drag 0.99."""
    ctx.summon("arrow", 0.5, 3.0, 0.5, "{Motion:[1.0,0.2,0.0]}")
    samples = []
    for t in (1, 3, 6, 10):
        step = t - (samples[-1]["t"] if samples else 0)
        ctx.step_ticks(step)
        pos = _rel_pos(ctx, _parse_pos_list(ctx.query_data_get("@e[type=arrow,limit=1,sort=nearest]", "Pos")))
        samples.append({"t": t, "pos": pos})
    ctx.record_check("arrow_trajectory", samples, kind="tolerance", eps=0.05)


def _sc_ender_pearl_teleport_and_damage(ctx: ScenarioContext) -> None:
    """Throwing an ender_pearl teleports the player to landing spot and deals 5.0 fall damage."""
    ctx.cmd("gamerule naturalRegeneration false", wait=0.02)
    ctx.give("ender_pearl", 1)
    ctx.select_hotbar_item("ender_pearl")
    # Look down-forward at stone floor 5 blocks away
    ctx.bot.send_move(ctx.ox + 0.5, float(ctx.oy), ctx.oz + 0.5, yaw=-90.0, pitch=35.0, on_ground=True)
    ctx.step_ticks(2)
    ctx.bot.send_use_item(hand=0)
    ctx.step_ticks(25)
    hp_after = ctx.bot.health
    ctx.cmd("gamerule naturalRegeneration true", wait=0.02)
    ctx.record_check("hp_after_pearl", hp_after, kind="tolerance", eps=0.01)
    ctx.record_check("player_moved_east", ctx.bot.pos[0] - (ctx.ox + 0.5) > 2.0, kind="exact")


def _sc_snowball_egg_trident_spawn(ctx: ScenarioContext) -> None:
    """Summoned snowball, egg, and trident follow vanilla projectile motion and land cleanly."""
    ctx.summon("snowball", 1.5, 4.0, 0.5, "{Motion:[0.5,0.0,0.0]}")
    ctx.summon("trident", 1.5, 4.0, 2.5, "{Motion:[0.5,0.0,0.0]}")
    ctx.step_ticks(5)
    sb_pos = _rel_pos(ctx, _parse_pos_list(ctx.query_data_get("@e[type=snowball,limit=1,sort=nearest]", "Pos")))
    tr_pos = _rel_pos(ctx, _parse_pos_list(ctx.query_data_get("@e[type=trident,limit=1,sort=nearest]", "Pos")))
    ctx.record_check("snowball_at_5t", sb_pos, kind="tolerance", eps=0.05)
    ctx.record_check("trident_at_5t", tr_pos, kind="tolerance", eps=0.05)


def _sc_boat_water_buoyancy(ctx: ScenarioContext) -> None:
    """Oak boat placed in a 3x3 water pool floats at water surface rather than sinking."""
    ctx.fill(1, 0, 1, 5, 1, 5, "stone")
    ctx.fill(2, 0, 2, 4, 1, 4, "water[level=0]")
    ctx.step_ticks(2)
    ctx.summon("oak_boat", 3.5, 0.5, 3.5)
    ctx.step_ticks(25)
    pos = _rel_pos(ctx, _parse_pos_list(ctx.query_data_get("@e[type=oak_boat,limit=1,sort=nearest]", "Pos")))
    ctx.record_check("boat_floated_pos", pos, kind="tolerance", eps=0.15)


def _sc_minecart_powered_rail_travel(ctx: ScenarioContext) -> None:
    """Minecart on powered_rail boosted by redstone_block travels east along track."""
    ctx.setblock(1, 0, 0, "stone")
    ctx.setblock(2, -1, 0, "redstone_block")
    ctx.setblock(2, 0, 0, "powered_rail[shape=east_west,powered=true]")
    for dx in range(3, 8):
        ctx.setblock(dx, 0, 0, "rail[shape=east_west]")
    ctx.step_ticks(2)
    ctx.summon("minecart", 2.1, 0.1, 0.5)
    ctx.step_ticks(20)
    pos = _rel_pos(ctx, _parse_pos_list(ctx.query_data_get("@e[type=minecart,limit=1,sort=nearest]", "Pos")))
    ctx.record_check("minecart_at_20t", pos, kind="tolerance", eps=0.25)


def _sc_entity_riding_passengers_packet(ctx: ScenarioContext) -> None:
    """Right-clicking a saddled pig mounts the player and emits SET_PASSENGERS."""
    eid = ctx.summon("pig", 2.0, 0.0, 0.5, "{NoAI:1b,Saddle:1b}")
    ctx.step_ticks(2)
    ctx.bot.clear_capture()
    if eid is not None:
        ctx.bot.send_interact_entity(eid, action=0)
    ctx.step_ticks(4)
    pass_events = [ev for ev in ctx.bot.events if ev["type"] == "set_passengers"]
    ctx.record_check("mounted_passengers_event", len(pass_events) > 0, kind="exact")


def _sc_mob_base_attributes_sweep(ctx: ScenarioContext) -> None:
    """Exact vanilla max_health and movement_speed attributes for 8 canonical mob families."""
    mobs = ("zombie", "skeleton", "creeper", "spider", "enderman", "iron_golem", "cow", "chicken")
    res = {}
    for m in mobs:
        ctx.cmd(f"kill @e[type={m},x={ctx.ox},y={ctx.oy},z={ctx.oz},distance=..12]")
        ctx.summon(m, 3.5, 0.0, 0.5, "{NoAI:1b}")
        ctx.step_ticks(1)
        hp = ctx.query_attribute_get(f"@e[type={m},limit=1,sort=nearest]", "minecraft:max_health")
        spd = ctx.query_attribute_get(f"@e[type={m},limit=1,sort=nearest]", "minecraft:movement_speed")
        res[m] = {"max_health": hp, "movement_speed": spd}
    ctx.record_check("mob_base_attributes", res, kind="tolerance", eps=1e-4)


def _sc_item_entity_merging(ctx: ScenarioContext) -> None:
    """Two identical stone item entities dropped nearby merge into one stack of 2."""
    ctx.summon("item", 2.5, 0.2, 0.5, '{Item:{id:"minecraft:stone",count:1}}')
    ctx.summon("item", 2.7, 0.2, 0.5, '{Item:{id:"minecraft:stone",count:1}}')
    ctx.step_ticks(25)
    cnt = ctx.query_data_get("@e[type=item,limit=1,sort=nearest]", "Item.count")
    ctx.record_check("merged_item_count", cnt, kind="exact")


def _sc_xp_orb_pickup(ctx: ScenarioContext) -> None:
    """Summoned experience_orb near player is absorbed and increases player total XP."""
    xp0 = ctx.bot.xp_total
    ctx.summon("experience_orb", 0.7, 0.2, 0.5, "{Value:17}")
    ctx.step_ticks(12)
    ctx.record_check("xp_after_orb", {"delta": ctx.bot.xp_total - xp0}, kind="exact")


def _sc_slime_block_bounce(ctx: ScenarioContext) -> None:
    """Entity falling onto a slime_block bounces upward with preserved Y velocity."""
    ctx.setblock(2, 0, 0, "slime_block")
    ctx.summon("cow", 2.5, 5.0, 0.5, "{NoAI:1b}")
    ctx.step_ticks(12)
    mot = ctx.query_data_get("@e[type=cow,limit=1,sort=nearest]", "Motion")
    pos = _rel_pos(ctx, _parse_pos_list(ctx.query_data_get("@e[type=cow,limit=1,sort=nearest]", "Pos")))
    ctx.record_check("cow_pos_after_slime_12t", pos, kind="tolerance", eps=0.25)
    ctx.record_check("cow_motion_present", mot != "<NO_RESPONSE>", kind="exact")


def _sc_cobweb_slowdown(ctx: ScenarioContext) -> None:
    """Mob falling through cobweb slows dramatically compared to air."""
    ctx.setblock(2, 2, 0, "cobweb")
    ctx.summon("pig", 2.5, 2.8, 0.5, "{NoAI:1b}")
    ctx.step_ticks(15)
    pos = _rel_pos(ctx, _parse_pos_list(ctx.query_data_get("@e[type=pig,limit=1,sort=nearest]", "Pos")))
    ctx.record_check("pig_in_cobweb_15t", pos, kind="tolerance", eps=0.15)


def get_scenarios() -> list[Scenario]:
    return [
        Scenario(id="phys_item_gravity_drag", category="entities_physics", description="Item gravity (0.04) and drag (0.98) per-tick trajectory", run_fn=_sc_item_gravity_and_drag_per_tick),
        Scenario(id="phys_falling_sand", category="entities_physics", description="Falling sand entity trajectory and landing", run_fn=_sc_falling_block_gravity_per_tick),
        Scenario(id="phys_tnt_80t_explosion", category="entities_physics", description="TNT 80-tick fuse timing and block destruction", run_fn=_sc_tnt_80t_fuse_and_explosion),
        Scenario(id="phys_arrow_trajectory", category="entities_physics", description="Arrow ballistic gravity (0.05) and air drag (0.99)", run_fn=_sc_arrow_ballistic_trajectory),
        Scenario(id="phys_ender_pearl_tp_damage", category="entities_physics", description="Ender pearl throw teleports player and deals 5 damage", run_fn=_sc_ender_pearl_teleport_and_damage),
        Scenario(id="phys_projectiles_motion", category="entities_physics", description="Snowball and trident projectile physics", run_fn=_sc_snowball_egg_trident_spawn),
        Scenario(id="phys_boat_buoyancy", category="entities_physics", description="Boat floats to water surface", run_fn=_sc_boat_water_buoyancy),
        Scenario(id="phys_minecart_powered_rail", category="entities_physics", description="Minecart acceleration on powered rail", run_fn=_sc_minecart_powered_rail_travel),
        Scenario(id="phys_entity_riding_passengers", category="entities_physics", description="Mounting saddled pig emits SET_PASSENGERS", run_fn=_sc_entity_riding_passengers_packet),
        Scenario(id="phys_mob_base_attributes", category="entities_physics", description="Exact base max_health and movement_speed for 8 mob types", run_fn=_sc_mob_base_attributes_sweep),
        Scenario(id="phys_item_merging", category="entities_physics", description="Adjacent identical item entities merge stacks", run_fn=_sc_item_entity_merging),
        Scenario(id="phys_xp_orb_pickup", category="entities_physics", description="Experience orb pickup awards exact XP", run_fn=_sc_xp_orb_pickup),
        Scenario(id="phys_slime_block_bounce", category="entities_physics", description="Slime block vertical bounce", run_fn=_sc_slime_block_bounce),
        Scenario(id="phys_cobweb_slowdown", category="entities_physics", description="Cobweb fall velocity slowdown", run_fn=_sc_cobweb_slowdown),
    ]
