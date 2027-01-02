"""Trial spawners, with an omen and without, and vaults."""

from __future__ import annotations

import re
from typing import Callable

from harness.dsl import Scenario, ScenarioContext
from scenarios.beasts import ME, sounds, yard
from scenarios.components import _tidy
from scenarios.villagers import Yard

ZOMBIE = "{data:{entity:{id:zombie,NoAI:1b,Tags:[t]}},weight:1}"


def _start(ctx: ScenarioContext) -> Yard:
    y = yard(ctx, "stone", 18000)
    ctx.ask("gamerule doMobSpawning true")
    ctx.ask(f"tp {ME} {y.rel(-3.5, 0, 0.5)} 0 0")
    ctx.ask(f"gamemode survival {ME}")
    ctx.ask(f"effect give {ME} resistance infinite 4 true")
    ctx.bot.events.clear()
    return y


def _state(ctx: ScenarioContext, x: int = 3) -> str:
    s = ctx.get_block(x, 0, 0) or ""
    m = re.search(r"(?:trial_spawner_state|vault_state)=(\w+)", s)
    return (m.group(1) if m else s) + ("!" if "ominous=true" in s else "")


def _data(y: Yard, path: str = "", x: int = 3) -> str:
    s = _tidy(y.ask(f"data get block {y.rel(x, 0, 0)} {path}")[-1])
    return re.sub(r"\[I; [^\]]*\]", "<who>", s)


def _num(y: Yard, path: str) -> int:
    n = re.findall(r"(-?\d+)[L)]", _data(y, path))
    return int(n[-1]) if n else 0


def _events(ctx: ScenarioContext) -> list[list[int]]:
    ctx.bot.drain(0.1)
    return sorted({(e["event_id"], e["data"]) for e in ctx.bot.events if e["type"] == "level_event" and 3011 <= e["event_id"] <= 3021})


def _spawner(more: str = "") -> str:
    conf = f"normal_config:{{spawn_potentials:[{ZOMBIE}],total_mobs:3f,simultaneous_mobs:2f,ticks_between_spawn:10,spawn_range:2}}"
    return f"trial_spawner{{{conf},ominous_config:{{spawn_potentials:[{ZOMBIE}],total_mobs:1f,simultaneous_mobs:1f,ticks_between_spawn:10}},target_cooldown_length:100{more}}}"


def _empty(ctx: ScenarioContext) -> None:
    y = _start(ctx)
    # Whom it takes no notice of, as it looks for players but once in 20 ticks.
    ctx.ask(f"gamemode creative {ME}")
    y.put(3, 0, 0, "trial_spawner")
    ctx.bot.drain(0.2)
    y.check("placed", [_state(ctx), _data(y)])
    ctx.step_ticks(3)
    y.check("nobody", [_state(ctx), _data(y)])
    y.put(3, 0, 0, "air")
    y.put(3, 0, 0, 'trial_spawner{normal_config:"minecraft:trial_chamber/melee/zombie/normal",ominous_config:"minecraft:trial_chamber/melee/zombie/ominous"}')
    ctx.step_ticks(3)
    y.check("known", [_state(ctx), _data(y, "normal_config"), "zombie" in _data(y, "spawn_data")])


def _fight(ctx: ScenarioContext) -> None:
    y = _start(ctx)
    y.put(3, 0, 0, _spawner())
    y.check("wakes", y.until(lambda: _state(ctx) == "active", 60, 1))
    y.check("told", _events(ctx))
    ctx.bot.events.clear()
    y.check("two", y.until(lambda: y.count("zombie") == 2, 200, 5))
    ctx.step_ticks(40)
    y.check("no_more", [y.count("zombie"), _num(y, "total_mobs_spawned")])
    y.check("kept", y.get("PersistenceRequired", "@e[tag=t,limit=1]"))
    y.ask("kill @e[tag=t,limit=1]")
    y.check("last", y.until(lambda: _num(y, "total_mobs_spawned") == 3, 200, 5))
    y.check("flames", _events(ctx))
    y.ask("kill @e[tag=t]")
    ctx.bot.events.clear()
    y.check("over", y.until(lambda: _state(ctx) == "waiting_for_reward_ejection", 40, 1))
    y.check("ejects", y.until(lambda: _state(ctx) == "ejecting_reward", 60, 1))
    y.check("items", y.until(lambda: y.count("item") > 0, 60, 5))
    y.check("rests", y.until(lambda: _state(ctx) == "cooldown", 80, 1))
    y.check("sounds", [_events(ctx), sounds(ctx, "trial_spawner")])
    y.check("data", re.sub(r"\d+L", "nL", _data(y)))
    y.check("again", y.until(lambda: _state(ctx) in ("waiting_for_players", "active"), 200, 1))


def _creative(ctx: ScenarioContext) -> None:
    """Neither creative players nor those behind a wall count."""
    y = _start(ctx)
    ctx.ask(f"gamemode creative {ME}")
    y.put(3, 0, 0, _spawner())
    ctx.step_ticks(45)
    y.check("creative", _state(ctx))
    ctx.fill(0, 0, -7, 0, 3, 7, "stone")
    ctx.ask(f"gamemode survival {ME}")
    ctx.step_ticks(45)
    y.check("behind", _state(ctx))
    ctx.fill(0, 0, -7, 0, 3, 7, "glass")
    ctx.step_ticks(45)
    y.check("glass", _state(ctx))
    ctx.ask("difficulty peaceful")
    ctx.step_ticks(5)
    y.check("peaceful", [_state(ctx), _data(y, "registered_players")])
    ctx.ask("difficulty normal")


def _omen(ctx: ScenarioContext) -> None:
    y = _start(ctx)
    ctx.ask(f"effect give {ME} bad_omen 1000 1")
    y.put(3, 0, 0, _spawner())
    y.check("turns", y.until(lambda: _state(ctx).endswith("!"), 60, 1))
    s = y.get("active_effects", ME)
    y.check("effects", sorted(re.findall(r'id: "minecraft:(\w+)"', s)))
    y.check("trial", [int(n) // 1000 for n in re.findall(r"duration: (\d{4,})", s)])
    y.check("told", _events(ctx))
    y.check("one", y.until(lambda: y.count("zombie") == 1, 200, 5))
    y.check("item_comes", y.until(lambda: y.count("ominous_item_spawner") > 0, 400, 5))
    y.check("item", bool(re.search(r"item: \{", y.get("", "@e[type=ominous_item_spawner,limit=1]"))))
    ctx.bot.events.clear()
    y.check("item_goes", y.until(lambda: (3021, 1) in _events(ctx), 300, 10))
    y.check("sounds", [s for s in sounds(ctx, "trial_spawner") if "ambient" not in s])


def _vault(ctx: ScenarioContext) -> None:
    y = _start(ctx)
    ctx.ask(f"tp {ME} {y.rel(-6.5, 0, 0.5)}")
    y.put(3, 0, 0, "vault")
    ctx.step_ticks(25)
    y.check("sleeps", [_state(ctx), _data(y, "config"), re.sub(r"\d+L", "nL", _data(y, "server_data"))])
    ctx.ask(f"tp {ME} {y.rel(1.5, 0, 0.5)}")
    y.check("wakes", y.until(lambda: _state(ctx) == "active", 60, 1))
    y.check("shows", "display_item" in _data(y, "shared_data"))
    y.check("told", _events(ctx))
    use = lambda: ctx.bot.send_place(*ctx.abs_pos(3, 0, 0), 4)
    ctx.ask(f"item replace entity {ME} weapon.mainhand with stick")
    ctx.bot.send_set_held_slot(0)
    ctx.step_ticks(20)
    ctx.bot.events.clear()
    use()
    ctx.step_ticks(2)
    ctx.bot.drain(0.1)
    y.check("wrong", [_state(ctx), sounds(ctx, "vault.insert", "vault.reject")])
    ctx.ask(f"item replace entity {ME} weapon.mainhand with trial_key 3")
    ctx.step_ticks(20)
    ctx.bot.events.clear()
    use()
    ctx.step_ticks(2)
    y.check("opens", [_state(ctx), y.get("SelectedItem.count", ME)])
    y.check("ejects", y.until(lambda: y.count("item") > 0, 100, 1))
    y.check("ends", y.until(lambda: _state(ctx) in ("inactive", "active"), 400, 5))
    ctx.bot.drain(0.1)
    y.check("sounds", [s for s in sounds(ctx, "vault") if "ambient" not in s])
    y.check("not_again", _state(ctx))
    y.check("rewarded", _data(y, "server_data.rewarded_players"))


def _vault_other(ctx: ScenarioContext) -> None:
    y = _start(ctx)
    ctx.ask(f"tp {ME} {y.rel(1.5, 0, 0.5)}")
    y.put(3, 0, 0, 'vault[ominous=true]{config:{key_item:{id:stick,count:2},loot_table:"minecraft:blocks/stone",activation_range:2d,deactivation_range:3d}}')
    y.check("wakes", y.until(lambda: _state(ctx) == "active!", 60, 1))
    y.check("shows", _data(y, "shared_data"))
    ctx.bot.send_set_held_slot(0)
    ctx.ask(f"item replace entity {ME} weapon.mainhand with stick 5")
    ctx.step_ticks(2)
    ctx.bot.send_place(*ctx.abs_pos(3, 0, 0), 4)
    ctx.step_ticks(2)
    y.check("opens", [_state(ctx), y.get("SelectedItem.count", ME)])
    y.check("item", y.until(lambda: y.count("item") > 0, 100, 1))
    y.check("which", y.get("Item.id", "@e[type=item,limit=1]"))
    y.put(3, 0, 0, "air")
    y.put(3, 0, 0, "vault{config:{}}")
    ctx.step_ticks(45)
    y.check("no_key", [_state(ctx), "display_item" in _data(y, "shared_data")])


def get_scenarios() -> list[Scenario]:
    def make(name: str, run: Callable[[ScenarioContext], None]) -> Scenario:
        def both(ctx: ScenarioContext) -> None:
            run(ctx)
            ctx.ask("gamerule doMobSpawning false")
            ctx.ask(f"clear {ME}")

        return Scenario(id=f"trials_{name}", category="trials", description=f"Trial spawners and vaults: {name.replace('_', ' ')}", run_fn=both)

    return [
        make("empty", _empty),
        make("fight", _fight),
        make("creative", _creative),
        make("omen", _omen),
        make("vault", _vault),
        make("vault_other", _vault_other),
    ]
