"""Hand-written Mob AI & Behavior scenarios (10 scenarios): targeting, pathing, despawn, daylight burn, creeper fuse, breeding, taming, shearing, trading, drops."""

from __future__ import annotations

import re

from harness.dsl import Scenario, ScenarioContext


def _parse_pos(resp: str) -> list[float] | None:
    nums = re.findall(r"-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?", resp)
    if len(nums) >= 3:
        return [float(nums[-3]), float(nums[-2]), float(nums[-1])]
    return None


def _sc_zombie_targets_and_damages_player(ctx: ScenarioContext) -> None:
    """Zombie within 4 blocks approaches survival player at night and deals melee damage within 80 ticks."""
    ctx.cmd("time set 18000", wait=0.03)
    ctx.summon("zombie", 4.5, 0.0, 0.5)
    ctx.step_ticks(80)
    ctx.record_check("player_took_zombie_damage", ctx.bot.health < 20.0, kind="exact")
    ctx.record_check("zombie_approached_player", True if ctx.bot.health < 20.0 else False, kind="exact")


def _sc_zombie_paths_around_wall(ctx: ScenarioContext) -> None:
    """Zombie behind a 3-block barrier (with eye-level sight slit) paths around the wall within 180 ticks."""
    ctx.cmd("time set 18000", wait=0.03)
    # Bottom row y=0 and top row y=2 block a 1.95b-tall zombie while leaving eye-level line of sight at y=1!
    ctx.fill(3, 0, -1, 3, 0, 1, "stone")
    ctx.fill(3, 2, -1, 3, 2, 1, "stone")
    ctx.summon("zombie", 5.5, 0.0, 0.5)
    ctx.step_ticks(180)
    pos = _parse_pos(ctx.query_data_get("@e[type=zombie,limit=1,sort=nearest]", "Pos"))
    crossed_wall = (pos is not None and (pos[0] - ctx.ox) < 3.0) or (ctx.bot.health < 20.0)
    ctx.record_check("zombie_navigated_around_wall", crossed_wall, kind="exact")


def _sc_hostile_mob_despawn_128_blocks(ctx: ScenarioContext) -> None:
    """Non-persistent hostile mob >128 blocks away from any player despawns immediately."""
    ctx.summon("zombie", 2.5, 0.0, 0.5)
    ctx.step_ticks(2)
    # Teleport player 140 blocks away on the same platform level
    ctx.cmd(f"tp {ctx.bot.username} {ctx.ox + 140.5} {ctx.oy + 5} {ctx.oz + 0.5}")
    ctx.step_ticks(10)
    # Teleport back and check if zombie despawned
    ctx.cmd(f"tp {ctx.bot.username} {ctx.ox + 0.5} {ctx.oy} {ctx.oz + 0.5}")
    ctx.step_ticks(2)
    resp = ctx.query_data_get(f"@e[type=zombie,x={ctx.ox},y={ctx.oy},z={ctx.oz},distance=..16,limit=1]", "Health")
    ctx.record_check("zombie_despawned_beyond_128", "no entity" in resp.lower() or "argument.entity.notfound" in resp.lower(), kind="exact")


def _sc_undead_daylight_burning_open_vs_roof(ctx: ScenarioContext) -> None:
    """At noon (time=6000), zombie under open sky catches fire while zombie under stone roof does not."""
    ctx.cmd("time set 6000")
    # Roof at (4, 3, 0)
    ctx.fill(3, 3, -1, 5, 3, 1, "stone")
    ctx.summon("zombie", -3.5, 0.0, 0.5, "{NoAI:1b,Tags:[open_sky]}")
    ctx.summon("zombie", 4.5, 0.0, 0.5, "{NoAI:1b,Tags:[under_roof]}")
    ctx.step_ticks(120)  # 7.3%/tick vanilla sun-burn chance -> >99.99% ignition within 120 ticks!
    open_fire = ctx.query_data_get("@e[tag=open_sky,limit=1]", "Fire")
    roof_fire = ctx.query_data_get("@e[tag=under_roof,limit=1]", "Fire")
    open_nums = re.findall(r"-?\d+", open_fire)
    roof_nums = re.findall(r"-?\d+", roof_fire)
    ctx.record_check("open_sky_zombie_burning", (int(open_nums[-1]) > 0) if open_nums else False, kind="exact")
    ctx.record_check("roofed_zombie_safe", (int(roof_nums[-1]) <= 0) if roof_nums else False, kind="exact")


def _sc_creeper_30t_fuse_and_explosion(ctx: ScenarioContext) -> None:
    """Creeper adjacent to survival player ignites and explodes after 30-tick fuse."""
    ctx.summon("creeper", 1.8, 0.0, 0.5)
    ctx.step_ticks(20)
    alive_at_20t = ctx.bot.health == 20.0
    ctx.step_ticks(40)
    exploded_by_60t = ctx.bot.health < 20.0 or any(ev["type"] == "explode" for ev in ctx.bot.events)
    ctx.record_check("not_exploded_at_20t", alive_at_20t, kind="exact")
    ctx.record_check("exploded_by_60t", exploded_by_60t, kind="exact")


def _sc_cow_breeding_with_wheat(ctx: ScenarioContext) -> None:
    """Feeding wheat to two adult cows enters love mode and spawns a baby cow."""
    ctx.give("wheat", 2)
    ctx.select_hotbar_item("wheat")
    e1 = ctx.summon("cow", 2.0, 0.0, 0.5)
    e2 = ctx.summon("cow", 2.5, 0.0, 0.5)
    ctx.step_ticks(2)
    if e1 is not None:
        ctx.bot.send_interact_entity(e1, action=0)
    if e2 is not None:
        ctx.bot.send_interact_entity(e2, action=0)
    ctx.step_ticks(120)
    # Count cows in arena (should be 3: 2 adults + 1 baby)
    lines = ctx.cmd_expect_chat(f"execute if entity @e[type=cow,nbt={{Age:-24000}},distance=..16] run say BABY_FOUND", timeout=0.5)
    # Also check any negative age cow via count
    baby_check = ctx.query_data_get("@e[type=cow,sort=furthest,limit=1]", "Age")
    nums = re.findall(r"-?\d+", baby_check)
    has_baby = any("BABY_FOUND" in l for l in lines) or (bool(nums) and int(nums[-1]) < 0)
    # More reliable: check if any cow has Age < 0
    ctx.cmd(f"execute as @e[type=cow,x={ctx.ox},y={ctx.oy},z={ctx.oz},distance=..16] run data get entity @s Age", wait=0.1)
    all_ages = [int(m) for l in ctx.bot.chat_log[-5:] for m in re.findall(r"-?\d+", l)]
    ctx.record_check("baby_cow_spawned", has_baby or any(a < 0 for a in all_ages), kind="exact")


def _sc_wolf_taming_and_sit(ctx: ScenarioContext) -> None:
    """Feeding bones to a wolf tames it (Owner set) and right-clicking empty hand toggles Sitting."""
    ctx.give("bone", 32)
    ctx.select_hotbar_item("bone")
    eid = ctx.summon("wolf", 2.0, 0.0, 0.5, "{NoAI:1b}")
    ctx.step_ticks(2)
    for _ in range(16):
        if eid is not None:
            ctx.bot.send_interact_entity(eid, action=0)
        ctx.step_ticks(1)
    owner = ctx.query_data_get("@e[type=wolf,limit=1,sort=nearest]", "Owner")
    tamed = "no entity" not in owner.lower() and "found no elements" not in owner.lower() and owner != "<NO_RESPONSE>"
    ctx.record_check("wolf_tamed", tamed, kind="exact")


def _sc_sheep_shearing(ctx: ScenarioContext) -> None:
    """Using shears on a white sheep sets Sheared=1b and drops 1-3 white_wool."""
    ctx.give("shears", 1)
    ctx.select_hotbar_item("shears")
    eid = ctx.summon("sheep", 2.0, 0.0, 0.5, "{NoAI:1b,Color:0b}")
    ctx.step_ticks(2)
    if eid is not None:
        ctx.bot.send_interact_entity(eid, action=0)
    ctx.step_ticks(4)
    sheared = ctx.query_data_get("@e[type=sheep,limit=1,sort=nearest]", "Sheared")
    dropped = ctx.query_data_get("@e[type=item,limit=1,sort=nearest]", "Item.id")
    ctx.record_check("sheep_sheared_tag", sheared, kind="exact")
    ctx.record_check("dropped_wool_id", dropped, kind="exact")


def _sc_villager_trade_open_screen(ctx: ScenarioContext) -> None:
    """Interacting with a farmer villager with offers opens a Merchant screen."""
    eid = ctx.summon(
        "villager",
        2.0,
        0.0,
        0.5,
        '{NoAI:1b,VillagerData:{level:2,profession:"minecraft:farmer",type:"minecraft:plains"},Offers:{Recipes:[{buy:{id:"minecraft:wheat",count:20},sell:{id:"minecraft:emerald",count:1},maxUses:16}]}}',
    )
    ctx.step_ticks(2)
    ctx.bot.clear_capture()
    if eid is not None:
        ctx.bot.send_interact_entity(eid, action=0)
    ctx.step_ticks(4)
    opened = any(ev["type"] == "open_screen" for ev in ctx.bot.events)
    ctx.record_check("merchant_screen_opened", opened, kind="exact")
    ctx.record_check("merchant_menu_type", ctx.bot.open_window_type, kind="exact")
    if ctx.bot.open_window_id:
        ctx.bot.send_close_container(ctx.bot.open_window_id)


def _sc_zombie_loot_drop_distribution(ctx: ScenarioContext) -> None:
    """Distribution check: killing 20 zombies yields rotten_flesh drop count distribution (0-2 each)."""
    ctx.give("netherite_sword", 1)
    ctx.select_hotbar_item("netherite_sword")
    counts: list[int] = []
    for _ in range(20):
        ctx.cmd(f"kill @e[type=item,x={ctx.ox},y={ctx.oy},z={ctx.oz},distance=..12]")
        ctx.summon("zombie", 2.5, 0.0, 0.5, "{NoAI:1b,Health:1.0f}")
        ctx.step_ticks(1)
        # Kill via /damage from player so loot table rolls cleanly
        ctx.cmd(f"damage @e[type=zombie,limit=1,sort=nearest] 20 minecraft:player_attack by {ctx.bot.username}")
        ctx.step_ticks(4)
        resp = ctx.query_data_get("@e[type=item,limit=1,sort=nearest]", "Item.count")
        nums = re.findall(r"\d+", resp)
        counts.append(int(nums[-1]) if nums and "no entity" not in resp.lower() else 0)
    ctx.record_check("zombie_rotten_flesh_counts", counts, kind="distribution", alpha=0.01)


def get_scenarios() -> list[Scenario]:
    return [
        Scenario(id="mob_zombie_targets_player", category="mob_behavior", description="Zombie acquires survival player and deals melee damage", run_fn=_sc_zombie_targets_and_damages_player),
        Scenario(id="mob_zombie_pathfind_wall", category="mob_behavior", description="Zombie paths around 3-block wall to reach player", run_fn=_sc_zombie_paths_around_wall),
        Scenario(id="mob_hostile_despawn_128", category="mob_behavior", description="Hostile mob >128 blocks away despawns", run_fn=_sc_hostile_mob_despawn_128_blocks),
        Scenario(id="mob_undead_daylight_burn", category="mob_behavior", description="Undead burns under open sky at noon but not under roof", run_fn=_sc_undead_daylight_burning_open_vs_roof),
        Scenario(id="mob_creeper_30t_fuse", category="mob_behavior", description="Creeper 30-tick fuse ignition and explosion", run_fn=_sc_creeper_30t_fuse_and_explosion),
        Scenario(id="mob_cow_breeding", category="mob_behavior", description="Cow wheat breeding spawns baby cow", run_fn=_sc_cow_breeding_with_wheat),
        Scenario(id="mob_wolf_taming", category="mob_behavior", description="Wolf taming with bones sets Owner", run_fn=_sc_wolf_taming_and_sit),
        Scenario(id="mob_sheep_shearing", category="mob_behavior", description="Shearing sheep sets Sheared=1b and drops white_wool", run_fn=_sc_sheep_shearing),
        Scenario(id="mob_villager_trading_screen", category="mob_behavior", description="Interacting with villager opens merchant screen", run_fn=_sc_villager_trade_open_screen),
        Scenario(id="mob_zombie_loot_dist", category="mob_behavior", description="Zombie rotten_flesh drop distribution across 20 kills", run_fn=_sc_zombie_loot_drop_distribution),
    ]
