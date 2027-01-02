"""Maps: drawn while held, who and what is marked on them, made larger, locked and copied; and eyes of
ender on their way."""

from __future__ import annotations

import hashlib
import re

from harness.dsl import Scenario, ScenarioContext
from scenarios.portals import _go_far

ME = "OracleA"


def _ids(v):
    """Numbers of maps depend on how many there were before."""
    if isinstance(v, str):
        return re.sub(r'(map_id"?: ?)\d+', r"\1(id)", v)
    return [_ids(x) for x in v] if isinstance(v, list) else v


class Seen:
    """What a client knows of its maps."""

    def __init__(self, ctx: ScenarioContext) -> None:
        self.ctx = ctx

    def last(self) -> tuple[int, bytearray, dict]:
        colors, marks, about = bytearray(128 * 128), None, {}
        which = -1
        for e in self.ctx.bot.events:
            if e["type"] != "map_data":
                continue
            if e["id"] != which:
                colors, marks, which = bytearray(128 * 128), None, e["id"]
            about = {"scale": e["scale"], "locked": e["locked"]}
            if e["marks"] is not None:
                marks = e["marks"]
            if e["patch"]:
                x0, z0, w, h, data = e["patch"]
                for z in range(h):
                    colors[(z0 + z) * 128 + x0 : (z0 + z) * 128 + x0 + w] = data[z * w : z * w + w]
        about["marks"] = marks
        return which, colors, about


def _middle(ctx: ScenarioContext, colors: bytearray, center: tuple[int, int], scale: int, reach: int) -> list[str]:
    """Rows around the player, in base 16."""
    i = 1 << scale
    x, z = (ctx.ox - center[0]) // i + 64, (ctx.oz - center[1]) // i + 64
    r = reach // i
    rows = []
    for k in range(max(0, z - r), min(128, z + r)):
        rows.append(bytes(colors[k * 128 + max(0, x - r) : k * 128 + min(128, x + r)]).hex())
    return rows


def _center(v: int, scale: int) -> int:
    i = 128 << scale
    return (v + 64) // i * i + i // 2 - 64


def _apart(ctx: ScenarioContext, k: int) -> None:
    """Somewhere nobody else has built anything, with the land around it there to be drawn."""
    # What the client knows of it from before says nothing of whether it is loaded now.
    for c in [c for c in ctx.bot.chunks if max(abs(c[0] * 16 - 1000 * k), abs(c[1] * 16 - 1000 * k)) < 200]:
        del ctx.bot.chunks[c]
    _go_far(ctx, k)
    x, z = ctx.ox // 16, ctx.oz // 16
    ctx.bot.drain_until(lambda c: all((x + i, z + j) in c.chunks for i in range(-3, 4) for j in range(-3, 4)), timeout=30.0)


def _new_map(ctx: ScenarioContext, item: str = "map") -> None:
    ctx.ask(f"item replace entity {ME} weapon.mainhand with {item}")
    ctx.step_ticks(2)
    ctx.bot.events.clear()
    ctx.bot.send_use_item(0, 0.0, 0.0)
    ctx.step_ticks(2)


def _held(ctx: ScenarioContext) -> list[str]:
    return _ids(ctx.ask(f"data get entity {ME} SelectedItem"))


def _drawing(ctx: ScenarioContext) -> None:
    _apart(ctx, 7)
    ctx.fill(-8, 0, -8, 8, 4, 8, "air")
    # Nothing flows: barriers, which are not drawn, are all around, and water and lava do not touch.
    ctx.fill(-7, 0, 4, 3, 2, 7, "barrier")
    for i, block in enumerate(["water", "grass_block", "lava", "oak_leaves", "red_wool", "glass", "snow_block", "oak_slab[waterlogged=true]", "gold_block"]):
        ctx.setblock(-6 + i, 0, 5, block)
        ctx.setblock(-6 + i, i % 3, 6, block)
    _new_map(ctx)
    ctx.record_check("held", _held(ctx))
    ctx.step_ticks(40)
    ctx.bot.drain(0.2)
    _, colors, about = Seen(ctx).last()
    at = (_center(ctx.ox, 0), _center(ctx.oz, 0))
    ctx.record_check("about", {k: about[k] for k in ("scale", "locked")})
    ctx.record_check("marks", about["marks"])
    ctx.record_check("near", _middle(ctx, colors, at, 0, 9))
    ctx.record_check("wide", hashlib.sha1("".join(_middle(ctx, colors, at, 0, 40)).encode()).hexdigest())
    ctx.setblock(0, 3, 5, "blue_wool")
    ctx.step_ticks(20)
    ctx.bot.drain(0.2)
    ctx.record_check("changed", _middle(ctx, Seen(ctx).last()[1], at, 0, 9))


def _marks(ctx: ScenarioContext) -> None:
    _new_map(ctx)
    ctx.step_ticks(12)
    out = {}
    for name, dx, dz, yaw in (("turned", 0, 0, 90), ("behind", 0, 0, -170), ("off", 100, 0, 0), ("far", 500, 0, 0), ("back", 3, 3, 45)):
        ctx.ask(f"tp {ME} {ctx.ox + dx + 0.5} {ctx.oy} {ctx.oz + dz + 0.5} {yaw} 0")
        ctx.step_ticks(12)
        ctx.bot.drain(0.1)
        out[name] = Seen(ctx).last()[2]["marks"]
    for k, v in out.items():
        ctx.record_check(k, v)
    ctx.ask(f"item replace entity {ME} hotbar.5 from entity {ME} weapon.mainhand")
    ctx.ask(f"item replace entity {ME} weapon.mainhand with stick")
    ctx.step_ticks(12)
    ctx.record_check("carried", Seen(ctx).last()[2]["marks"])


def _banners(ctx: ScenarioContext) -> None:
    ctx.setblock(2, 0, 2, "red_banner")
    ctx.setblock(-3, 0, 2, 'blue_banner{CustomName:{text:"Home",color:"gold"}}')
    _new_map(ctx)
    ctx.step_ticks(6)
    for name, x in (("first", 2), ("second", -3), ("again", 2)):
        ctx.bot.send_place(ctx.ox + x, ctx.oy, ctx.oz + 2, face=1)
        ctx.step_ticks(12)
        ctx.bot.drain(0.1)
        ctx.record_check(name, sorted(Seen(ctx).last()[2]["marks"], key=str))
    ctx.setblock(-3, 0, 2, "air")
    ctx.step_ticks(40)
    ctx.bot.drain(0.1)
    ctx.record_check("gone", Seen(ctx).last()[2]["marks"])


def _frames(ctx: ScenarioContext) -> None:
    ctx.setblock(3, 1, 3, "stone")
    _new_map(ctx)
    ctx.step_ticks(6)
    ctx.summon("item_frame", 3, 1, 2, "{Facing:2b,Tags:[f]}")
    ctx.step_ticks(2)
    ctx.ask(f"item replace entity @e[tag=f,limit=1] contents from entity {ME} weapon.mainhand")
    ctx.step_ticks(40)
    ctx.bot.drain(0.1)
    ctx.record_check("hung", sorted(Seen(ctx).last()[2]["marks"], key=str))
    ctx.ask("kill @e[tag=f]")
    ctx.step_ticks(40)
    ctx.bot.drain(0.1)
    ctx.record_check("taken_down", sorted(Seen(ctx).last()[2]["marks"], key=str))


def _larger(ctx: ScenarioContext) -> None:
    _apart(ctx, 8)
    _new_map(ctx)
    ctx.step_ticks(20)
    for scale in range(1, 6):
        ctx.ask(f"item replace entity {ME} inventory.0 from entity {ME} weapon.mainhand")
        ctx.ask(f"item replace entity {ME} weapon.mainhand with air")
        ctx.ask(f"item replace entity {ME} inventory.1 with paper 8")
        ctx.setblock(0, 0, 2, "cartography_table")
        ctx.step_ticks(2)
        ctx.bot.send_place(ctx.ox, ctx.oy, ctx.oz + 2, face=1)
        ctx.bot.drain_until(lambda c: c.open_window_id != 0, timeout=3.0)
        w = ctx.bot.open_window_id
        # Slots 0 and 1 take map and paper, 2 is the result, 3 the first of the inventory.
        ctx.bot.send_container_click(w, 3, 0, 1)
        ctx.step_ticks(1)
        ctx.bot.send_container_click(w, 4, 0, 1)
        ctx.step_ticks(2)
        ctx.bot.send_container_click(w, 2, 0, 1)
        ctx.step_ticks(2)
        ctx.bot.send_container_close(w)
        ctx.bot.open_window_id = 0
        ctx.step_ticks(3)
        items = _ids(ctx.ask(f"data get entity {ME} Inventory"))
        ctx.record_check(f"scale_{scale}", items)
        found = re.search(r"Slot: (\d+)b, id: \"minecraft:filled_map\"|id: \"minecraft:filled_map\"[^{}]*Slot: (\d+)b", " ".join(items))
        ctx.ask(f"clear {ME} paper")
        if not found:
            break
        slot = int(found[1] or found[2])
        where = f"hotbar.{slot}" if slot < 9 else f"inventory.{slot - 9}"
        ctx.ask(f"item replace entity {ME} weapon.offhand from entity {ME} {where}")
        ctx.ask(f"item replace entity {ME} {where} with air")
        ctx.ask(f"item replace entity {ME} weapon.mainhand from entity {ME} weapon.offhand")
        ctx.ask(f"item replace entity {ME} weapon.offhand with air")
        ctx.step_ticks(24)
        ctx.bot.drain(0.1)
        _, colors, about = Seen(ctx).last()
        ctx.record_check(f"about_{scale}", about)
        if scale < 4:
            at = (_center(ctx.ox, scale), _center(ctx.oz, scale))
            ctx.record_check(f"near_{scale}", _middle(ctx, colors, at, scale, 32 if scale < 3 else 48))


def _eye(ctx: ScenarioContext) -> None:
    ctx.ticks(80)
    ctx.ask(f"gamemode creative {ME}")
    ctx.ask(f"item replace entity {ME} weapon.mainhand with ender_eye 3")
    ctx.ticks(2)
    ctx.bot.send_use_item(0, 0.0, 0.0)
    where = lambda who: [float(v) for v in re.findall(r"(-?\d[\d.E-]*)d", " ".join(ctx.ask(f"data get entity {who} Pos")))]
    start, flown = where(ME), []
    for _ in range(4):
        ctx.ticks(10)
        at = where("@e[type=eye_of_ender,limit=1]")
        flown.append(bool(at) and (at[0] - start[0]) ** 2 + (at[2] - start[2]) ** 2 > (flown and 4 or 0.01) and at[1] > start[1])
    ctx.record_check("flown", flown)
    ctx.record_check("item", ctx.ask("data get entity @e[type=eye_of_ender,limit=1] Item"))
    ctx.ticks(60)
    ctx.record_check("over", ctx.ask("execute if entity @e[type=eye_of_ender]"))


def get_scenarios() -> list[Scenario]:
    def make(name: str, run, **kw) -> Scenario:
        return Scenario(id=f"map_{name}", category="maps", description=f"Maps: {name.replace('_', ' ')}", run_fn=run, **kw)

    return [
        make("drawing", _drawing),
        make("marks", _marks),
        make("banners", _banners),
        make("frames", _frames),
        make("larger", _larger),
        make("eye", _eye, level_type="normal", use_tick_freeze=False, needs_fresh_server=True),
    ]
