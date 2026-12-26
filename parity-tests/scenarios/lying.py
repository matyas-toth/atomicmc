"""Items and orbs that lie around: coming together, burning, breaking, getting out of blocks, who may take them."""

from __future__ import annotations

import re
from typing import Callable

from harness.dsl import Scenario, ScenarioContext
from harness.registries import get_catalog

ME = "OracleA"


def _rel(ctx: ScenarioContext, x: float, y: float, z: float) -> str:
    return f"{ctx.ox + x} {ctx.oy + y} {ctx.oz + z}"


def _drop(ctx: ScenarioContext, item: str, x: float, y: float, z: float, more: str = "", count: int = 1) -> None:
    ctx.ask(f"summon item {_rel(ctx, x, y, z)} {{Item:{{id:{item},count:{count}}},PickupDelay:1000s{',' + more if more else ''}}}")


def _count(ctx: ScenarioContext, kind: str = "item") -> int:
    lines = ctx.ask(f"execute if entity @e[type={kind},distance=..40]")
    n = re.findall(r"\d+", lines[-1]) if lines else []
    return int(n[-1]) if n and "pass" in lines[-1] else 0


def _get(ctx: ScenarioContext, path: str, who: str = "@e[type=item,limit=1,sort=nearest]") -> str:
    lines = ctx.ask(f"data get entity {who} {path}")
    return lines[-1].rsplit(", ", 1)[-1] if lines else "?"


def _start(ctx: ScenarioContext) -> None:
    ctx.ask(f"tp {ME} {_rel(ctx, -6.5, 0, -6.5)}")
    ctx.bot.events.clear()


def _merges(ctx: ScenarioContext) -> None:
    _start(ctx)
    cases = {
        "two": [("stone", 0.0, "", 3), ("stone", 0.3, "", 5)],
        "far": [("stone", 0.0, "", 3), ("stone", 0.9, "", 5)],
        "other": [("stone", 0.0, "", 3), ("dirt", 0.3, "", 5)],
        "full": [("stone", 0.0, "", 40), ("stone", 0.3, "", 40)],
        "just_full": [("stone", 0.0, "", 30), ("stone", 0.3, "", 34)],
        "never": [("stone", 0.0, "PickupDelay:32767s", 3), ("stone", 0.3, "", 5)],
        "forever": [("stone", 0.0, "Age:-32768s", 3), ("stone", 0.3, "", 5)],
        "owned": [("stone", 0.0, "Owner:[I;1,2,3,4]", 3), ("stone", 0.3, "", 5)],
        "named": [("stone", 0.0, "", 3), ('stone",components:{custom_name:"x"},b:"', 0.3, "", 5)],
        "three": [("stone", 0.0, "", 3), ("stone", 0.3, "", 5), ("stone", -0.3, "", 1)],
    }
    for name, l in cases.items():
        ctx.ask("kill @e[type=item]")
        ctx.step_ticks(2)
        for item, dx, more, n in l:
            item = f'"{item}"'
            nbt = [f"Item:{{id:{item},count:{n}}}"] + ([more] if more else []) + ([] if "PickupDelay" in more else ["PickupDelay:1000s"])
            ctx.ask(f"summon item {_rel(ctx, 2.5 + dx, 0, 2.5)} {{{','.join(nbt)}}}")
        ctx.step_ticks(45)
        ctx.record_check(name, [_count(ctx), sorted(int(c) for c in (re.findall(r"\d+", " ".join(_get(ctx, "Item.count", f"@e[type=item,limit=1,sort={s}]") for s in ("nearest", "furthest")))))])


def _merged_state(ctx: ScenarioContext) -> None:
    """The younger age and the longer wait stay."""
    _start(ctx)
    ctx.ask(f"summon item {_rel(ctx, 2.5, 0, 2.5)} {{Item:{{id:stone,count:3}},PickupDelay:900s,Age:2000s}}")
    ctx.ask(f"summon item {_rel(ctx, 2.8, 0, 2.5)} {{Item:{{id:stone,count:5}},PickupDelay:300s,Age:500s}}")
    ctx.step_ticks(41)
    ctx.record_check("count", _get(ctx, "Item.count"))
    for k, base in (("Age", 500), ("PickupDelay", 900)):
        n = re.findall(r"-?\d+", _get(ctx, k))
        ctx.record_check(k, abs(int(n[-1]) - base) <= 45 if n else None)


def _burns(ctx: ScenarioContext) -> None:
    _start(ctx)
    for name, block, item in (
        ("lava", "lava", "stone"),
        ("lava_netherite", "lava", "netherite_ingot"),
        ("fire", "fire", "stone"),
        ("soul_fire", "soul_fire", "stone"),
        ("fire_debris", "fire", "ancient_debris"),
        ("cactus", "cactus", "stone"),
        ("cactus_netherite", "cactus", "netherite_sword"),
        ("campfire", "campfire", "stone"),
        ("magma", "air", "stone"),
        ("berries", "sweet_berry_bush[age=3]", "stone"),
        ("rose", "wither_rose", "stone"),
    ):
        ctx.ask("kill @e[type=item]")
        ctx.fill(1, 0, 1, 4, 2, 4, "air")
        ctx.fill(1, -1, 1, 4, -1, 4, "stone")
        ctx.setblock(3, -1, 3, {"cactus": "sand", "fire": "netherrack", "soul_fire": "soul_sand", "berries": "dirt", "wither_rose": "dirt"}.get(block, "magma_block" if name == "magma" else "dirt"))
        if block == "lava":
            ctx.fill(2, 0, 2, 4, 0, 4, "glass")
        ctx.setblock(3, 0, 3, block)
        ctx.step_ticks(1)
        start = len(ctx.bot.events)
        _drop(ctx, item, 3.5, 1.05 if block == "cactus" else 0.5, 3.5, "Motion:[0d,0d,0d]")
        line = []
        for _ in range(8):
            ctx.step_ticks(2)
            line.append(_get(ctx, "Health") if _count(ctx) else "gone")
        ctx.bot.drain(0.1)
        heard = {get_catalog().sound_name(e["sound"]) for e in ctx.bot.events[start:] if e["type"] in ("sound", "entity_sound")}
        if block == "cactus":
            # It pricks when the item stirs, which is every fourth tick of its own.
            ctx.step_ticks(40)
            line = [line[0] != "gone", _count(ctx)]
        ctx.record_check(name, [line, sorted(s for s in heard if s and "burn" in s)])
    ctx.fill(1, 0, 1, 4, 2, 4, "air")
    ctx.fill(1, -1, 1, 4, -1, 4, "stone")


def _keeps_burning(ctx: ScenarioContext) -> None:
    _start(ctx)
    ctx.setblock(3, 0, 3, "fire")
    _drop(ctx, "stone", 3.5, 0.2, 3.5, "Health:4s")
    ctx.step_ticks(1)
    ctx.setblock(3, 0, 3, "air")
    line = []
    for _ in range(6):
        line.append(_get(ctx, "Health") if _count(ctx) else "gone")
        ctx.step_ticks(20)
    ctx.record_check("health", line)
    ctx.ask("kill @e[type=item]")
    _drop(ctx, "stone", 3.5, 0, 3.5, "Fire:200s")
    ctx.step_ticks(41)
    ctx.record_check("lit", _get(ctx, "Health"))


def _gets_out(ctx: ScenarioContext) -> None:
    """Nothing stays inside a block when there is room next to it."""
    _start(ctx)
    for name, x, z, wall in (("east", 3.9, 3.5, []), ("up", 3.5, 3.5, [(2, 3), (4, 3), (3, 2), (3, 4)]), ("west", 3.1, 3.5, []), ("south", 3.5, 3.9, []), ("only_north", 3.9, 3.5, [(4, 3), (2, 3), (3, 4)])):
        ctx.ask("kill @e[type=item]")
        ctx.fill(1, 0, 1, 5, 3, 5, "air")
        ctx.setblock(3, 0, 3, "stone")
        for wx, wz in wall:
            ctx.setblock(wx, 0, wz, "stone")
        if name == "only_north":
            ctx.setblock(3, 1, 3, "stone")
        _drop(ctx, "dirt", x, 0.3, z, "Motion:[0d,0d,0d]")
        ctx.step_ticks(30)
        p = [float(v) for v in re.findall(r"(-?\d+\.\d+)d", ctx.ask("data get entity @e[type=item,limit=1] Pos")[-1])]
        at = [int(p[0] // 1) - ctx.ox, int(p[1] // 1) - ctx.oy, int(p[2] // 1) - ctx.oz] if len(p) == 3 else [3, 0, 3]
        # Which way it goes may change as it does.
        ctx.record_check(name, at != [3, 0, 3])
    ctx.fill(1, 0, 1, 5, 3, 5, "air")


def _ages(ctx: ScenarioContext) -> None:
    _start(ctx)
    for name, more in (("old", "Age:5990s"), ("forever", "Age:-32768s"), ("young", "Age:-100s"), ("spent", "Age:6000s")):
        ctx.ask("kill @e[type=item]")
        _drop(ctx, "stone", 3.5, 0, 3.5, more)
        ctx.step_ticks(8)
        a = [_count(ctx), _get(ctx, "Age") if name == "forever" else None]
        ctx.step_ticks(4)
        ctx.record_check(name, [*a, _count(ctx)])


def _who_may(ctx: ScenarioContext) -> None:
    ctx.ask(f"tp {ME} {_rel(ctx, 0.5, 0, 0.5)}")
    ctx.ask(f"clear {ME}")
    uuid = _get(ctx, "UUID", ME)
    ids = re.findall(r"-?\d+", ctx.ask(f"data get entity {ME} UUID")[-1])[-4:]
    for name, more in (
        ("anyone", "PickupDelay:0s"),
        ("mine", f"PickupDelay:0s,Owner:[I;{','.join(ids)}]"),
        ("not_mine", "PickupDelay:0s,Owner:[I;1,2,3,4]"),
        ("waits", "PickupDelay:30s"),
        ("never", "PickupDelay:32767s"),
    ):
        ctx.ask("kill @e[type=item]")
        ctx.ask(f"summon item {_rel(ctx, 1.2, 0, 0.5)} {{Item:{{id:stone,count:1}},{more}}}")
        ctx.step_ticks(5)
        a = _count(ctx)
        ctx.step_ticks(30)
        ctx.record_check(name, [a, _count(ctx)])
    ctx.record_check("uuid", uuid != "?")


def _orbs(ctx: ScenarioContext) -> None:
    _start(ctx)
    ctx.ask(f"summon experience_orb {_rel(ctx, 3.5, 0, 3.5)} {{Value:5s}}")
    ctx.step_ticks(3)
    ctx.record_check("health", _get(ctx, "Health", "@e[type=experience_orb,limit=1]"))
    ctx.ask("kill @e[type=experience_orb]")
    ctx.setblock(3, 0, 3, "fire")
    ctx.ask(f"summon experience_orb {_rel(ctx, 3.5, 0.2, 3.5)} {{Value:5s}}")
    ctx.step_ticks(12)
    ctx.record_check("burns", _count(ctx, "experience_orb"))
    ctx.setblock(3, 0, 3, "cactus")
    ctx.ask(f"summon experience_orb {_rel(ctx, 3.5, 1, 3.5)} {{Value:5s}}")
    ctx.step_ticks(12)
    ctx.record_check("cactus", _count(ctx, "experience_orb"))
    ctx.setblock(3, 0, 3, "air")


def _named(ctx: ScenarioContext) -> None:
    """A UUID that is asked for, and one that is taken."""
    _start(ctx)
    for kind in ("cow", "item", "armor_stand", "arrow", "oak_boat"):
        more = "Item:{id:stone,count:1}," if kind == "item" else ""
        line = f"summon {kind} {_rel(ctx, 3.5, 0, 3.5)} {{{more}UUID:[I;11,22,33,44]}}"
        first = ctx.ask(line)
        ctx.record_check(kind, [first[-1:], ctx.ask(f"data get entity 0000000b-0000-0016-0000-00210000002c UUID")[-1:], ctx.ask(line)[-1:]])
        ctx.ask(f"kill @e[type={kind}]")
        ctx.step_ticks(25)
    ctx.record_check("rider", ctx.ask(f"summon cow {_rel(ctx, 3.5, 0, 3.5)} {{NoAI:1b,Passengers:[{{id:chicken,UUID:[I;11,22,33,44]}}]}}")[-1:])
    ctx.record_check("rider_again", ctx.ask(f"summon cow {_rel(ctx, 3.5, 0, 3.5)} {{NoAI:1b,Passengers:[{{id:chicken,UUID:[I;11,22,33,44]}}]}}")[-1:])


def get_scenarios() -> list[Scenario]:
    def make(name: str, run: Callable[[ScenarioContext], None]) -> Scenario:
        return Scenario(id=f"lying_{name}", category="lying", description=f"Things lying around: {name.replace('_', ' ')}", run_fn=run)

    return [
        make("merges", _merges),
        make("merged_state", _merged_state),
        make("burns", _burns),
        make("keeps_burning", _keeps_burning),
        make("gets_out", _gets_out),
        make("ages", _ages),
        make("who_may", _who_may),
        make("orbs", _orbs),
        make("uuids", _named),
    ]
