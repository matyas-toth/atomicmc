"""Hand-written Player Vitals parity scenarios (14 scenarios)."""

from __future__ import annotations

import re
import time
from harness.dsl import Scenario, ScenarioContext


def _parse_num(resp: str) -> float | None:
    m = re.search(r"(-?\d+(?:\.\d+)?)[fdbsl]?\b", resp.split()[-1] if resp.split() else "")
    if m:
        return round(float(m.group(1)), 5)
    nums = re.findall(r"-?\d+(?:\.\d+)?", resp)
    return round(float(nums[-1]), 5) if nums else None


def _make_food_scenario(food_item: str, eat_ticks: int = 34) -> Scenario:
    def run(ctx: ScenarioContext) -> None:
        # Drain food to 10 via Hunger effect first
        ctx.cmd(f"effect give {ctx.bot.username} hunger 2 50 true")
        ctx.step_ticks(30)
        ctx.cmd(f"effect clear {ctx.bot.username}")
        ctx.step_ticks(2)
        food_before = ctx.bot.food
        sat_before = round(ctx.bot.saturation, 4)
        ctx.give(food_item, 1)
        ctx.select_hotbar_item(food_item)
        ctx.bot.send_use_item(hand=0)
        ctx.step_ticks(eat_ticks)
        ctx.record_check("food_delta", ctx.bot.food - food_before, kind="exact")
        ctx.record_check("saturation_delta", round(ctx.bot.saturation - sat_before, 4), kind="tolerance", eps=0.1)
        ctx.record_check("active_effects", sorted(ctx.bot.active_effects.keys()), kind="exact")

    return Scenario(
        id=f"vitals_food_{food_item}",
        category="vitals",
        description=f"Eat {food_item} and check food, saturation, and effect deltas",
        run_fn=run,
        meta={"food_item": food_item},
    )


def _sc_exhaustion_actions(ctx: ScenarioContext) -> None:
    ex0 = _parse_num(ctx.query_data_get(f"entity {ctx.bot.username}", "foodExhaustionLevel"))
    # Sprint 4 blocks
    ctx.bot.send_player_command(1)  # START_SPRINTING
    for i in range(1, 9):
        ctx.bot.send_move(ctx.ox + 0.5 + i * 0.5, float(ctx.oy), ctx.oz + 0.5, on_ground=True)
        ctx.step_ticks(1)
    ctx.bot.send_player_command(2)  # STOP_SPRINTING
    ex_sprint = _parse_num(ctx.query_data_get(f"entity {ctx.bot.username}", "foodExhaustionLevel"))
    # Attack a cow
    eid = ctx.summon("cow", 4.5, 0.0, 0.0, "{NoAI:1b}")
    ctx.step_ticks(2)
    if eid is not None:
        ctx.bot.send_interact(eid, action=1)
    ctx.step_ticks(2)
    ex_attack = _parse_num(ctx.query_data_get(f"entity {ctx.bot.username}", "foodExhaustionLevel"))
    ctx.record_check("exhaustion_initial", ex0, kind="tolerance", eps=0.05)
    ctx.record_check("exhaustion_after_sprint", ex_sprint, kind="tolerance", eps=0.2)
    ctx.record_check("exhaustion_after_attack", ex_attack, kind="tolerance", eps=0.2)


def _sc_natural_fast_regen(ctx: ScenarioContext) -> None:
    # Full food (20) & saturation -> damage 6 HP -> heals 1 HP every 10 ticks. Players tick in real
    # time even while the world is frozen, so read the health packets instead of polling.
    seen = len(ctx.bot.events)
    t0 = time.monotonic()
    ctx.cmd(f"damage {ctx.bot.username} 6 minecraft:generic", wait=0.0)
    ctx.bot.drain_until(lambda c: any(e["type"] == "set_health" and e["health"] < 20.0 for e in c.events[seen:]), timeout=2.0)
    ctx.bot.drain_until(lambda c: c.health >= 20.0, timeout=5.0)
    took = time.monotonic() - t0
    hp = [round(e["health"], 4) for e in ctx.bot.events[seen:] if e["type"] == "set_health"]
    hp = [h for i, h in enumerate(hp) if i == 0 or h != hp[i - 1]]
    while hp and hp[0] == 20.0:
        hp.pop(0)
    ctx.record_check("hp_sequence", hp, kind="exact")
    # 6 heals of 10 ticks each, at 200 ticks per second
    ctx.record_check("regen_not_faster_than_cadence", took >= 0.2, kind="exact")
    ctx.record_check("regen_not_much_slower_than_cadence", took <= 1.5, kind="exact")


def _sc_starvation_timing(ctx: ScenarioContext) -> None:
    # Deplete food to 0 via Hunger effect, then step 85 ticks on Normal difficulty -> takes 1.0 starvation dmg
    ctx.cmd(f"effect give {ctx.bot.username} hunger 5 120 true")
    ctx.step_ticks(105)
    ctx.cmd(f"effect clear {ctx.bot.username}")
    ctx.step_ticks(2)
    food_zero = ctx.bot.food
    hp_before = round(ctx.bot.health, 4)
    ctx.step_ticks(85)
    hp_after = round(ctx.bot.health, 4)
    ctx.record_check("food_depleted", food_zero, kind="exact")
    ctx.record_check("starve_damage_delta", round(hp_before - hp_after, 4), kind="tolerance", eps=0.05)


def _sc_xp_level_math(ctx: ScenarioContext) -> None:
    snapshots = {}
    for pts in (7, 55, 315, 1395):
        ctx.cmd(f"xp set {ctx.bot.username} 0 levels")
        ctx.cmd(f"xp set {ctx.bot.username} 0 points")
        ctx.cmd(f"xp add {ctx.bot.username} {pts} points")
        ctx.step_ticks(2)
        snapshots[str(pts)] = {"level": ctx.bot.xp_level, "bar": round(ctx.bot.xp_bar, 4)}
    ctx.record_check("xp_curve", snapshots, kind="tolerance", eps=1e-3)


def _sc_xp_orb_pickup(ctx: ScenarioContext) -> None:
    ctx.summon("experience_orb", 0.5, 0.2, 0.5, "{Value:25s}")
    ctx.step_ticks(6)
    ctx.record_check("xp_level", ctx.bot.xp_level, kind="exact")
    ctx.record_check("xp_total", ctx.bot.xp_total, kind="exact")


def _make_effect_attr_scenario(effect: str, amp: int, attr: str) -> Scenario:
    def run(ctx: ScenarioContext) -> None:
        base_val = ctx.query_attribute_get(ctx.bot.username, attr)
        ctx.cmd(f"effect give {ctx.bot.username} {effect} 30 {amp} true")
        ctx.step_ticks(2)
        mod_val = ctx.query_attribute_get(ctx.bot.username, attr)
        ctx.cmd(f"effect clear {ctx.bot.username}")
        ctx.step_ticks(2)
        restored_val = ctx.query_attribute_get(ctx.bot.username, attr)
        ctx.record_check("base_attr", base_val, kind="tolerance", eps=1e-4)
        ctx.record_check("modified_attr", mod_val, kind="tolerance", eps=1e-4)
        ctx.record_check("restored_attr", restored_val, kind="tolerance", eps=1e-4)

    return Scenario(
        id=f"vitals_effect_{effect}_amp{amp}",
        category="vitals",
        description=f"Status effect {effect} amp={amp} attribute modifier on {attr}",
        run_fn=run,
        meta={"effect": effect, "amp": amp, "attr": attr},
    )


def _sc_poison_wither_regen_ticks(ctx: ScenarioContext) -> None:
    # Poison I damages every 25 ticks (stops at 1.0 HP); Wither I damages every 40 ticks
    ctx.cmd("gamerule naturalRegeneration false", wait=0.02)
    ctx.cmd(f"effect give {ctx.bot.username} poison 5 0 true")
    ctx.step_ticks(55)
    hp_after_poison = round(ctx.bot.health, 4)
    ctx.cmd(f"effect clear {ctx.bot.username}")
    ctx.cmd(f"effect give {ctx.bot.username} instant_health 1 10 true")
    ctx.step_ticks(2)
    ctx.cmd(f"effect give {ctx.bot.username} wither 5 0 true")
    ctx.step_ticks(85)
    hp_after_wither = round(ctx.bot.health, 4)
    ctx.cmd("gamerule naturalRegeneration true", wait=0.02)
    ctx.record_check("hp_after_poison_55t", hp_after_poison, kind="tolerance", eps=0.5)
    ctx.record_check("hp_after_wither_85t", hp_after_wither, kind="tolerance", eps=0.5)


def get_scenarios() -> list[Scenario]:
    return [
        _make_food_scenario("apple"),
        _make_food_scenario("bread"),
        _make_food_scenario("cooked_beef"),
        _make_food_scenario("golden_apple"),
        _make_food_scenario("rotten_flesh"),
        Scenario(id="vitals_exhaustion_actions", category="vitals", description="Exhaustion from sprint and melee attack", run_fn=_sc_exhaustion_actions),
        Scenario(id="vitals_natural_fast_regen", category="vitals", description="Natural regeneration tick cadence", run_fn=_sc_natural_fast_regen),
        Scenario(id="vitals_starvation_timing", category="vitals", description="Starvation damage after 80 ticks at 0 food", run_fn=_sc_starvation_timing),
        Scenario(id="vitals_xp_level_math", category="vitals", description="Exact vanilla XP points-to-level formula", run_fn=_sc_xp_level_math),
        Scenario(id="vitals_xp_orb_pickup", category="vitals", description="Experience orb pickup & XP sync", run_fn=_sc_xp_orb_pickup),
        _make_effect_attr_scenario("speed", 1, "minecraft:movement_speed"),
        _make_effect_attr_scenario("slowness", 1, "minecraft:movement_speed"),
        _make_effect_attr_scenario("strength", 1, "minecraft:attack_damage"),
        Scenario(id="vitals_poison_wither_ticks", category="vitals", description="Poison and Wither periodic damage timing", run_fn=_sc_poison_wither_regen_ticks),
    ]
