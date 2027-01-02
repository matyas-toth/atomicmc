"""Where players may not touch blocks: near the spawn unless they are operators, and beyond the world
border."""

from __future__ import annotations

from typing import Any

from harness.dsl import Scenario, ScenarioContext

GUEST = "OracleB"


class Hands:
    """What a player does to the block four to the south of the middle of a row, and what comes of it."""

    def __init__(self, ctx: ScenarioContext, bot: Any, where: str) -> None:
        self.ctx, self.bot, self.where = ctx, bot, where

    def at(self, dx: int, stand: tuple[float, float], look: tuple[float, float], dz: int = 4) -> None:
        self.x, self.y, self.z = self.ctx.abs_pos(dx, 0, dz)
        self.stand, self.look = (self.ctx.ox + stand[0], self.ctx.oz + stand[1]), look

    def ready(self, block: str = "air", floor: str = "stone", held: str = "air", mode: str = "survival") -> None:
        ctx, who, (x, z) = self.ctx, self.bot.username, self.stand
        ctx.ask(f"gamemode {mode} {who}")
        ctx.ask(f"tp {who} {x} {self.y} {z} {self.look[0]} {self.look[1]}")
        ctx.ask(f"clear {who}")
        self.bot.drain(0.15)
        self.bot.send_move(x, float(self.y), z, *self.look, True)
        ctx.ask(f"fill {self.x - 3} {self.y} {self.z - 4} {self.x + 3} {self.y + 4} {self.z + 3} air")
        ctx.ask(f"fill {self.x - 3} {self.y - 2} {self.z - 4} {self.x + 3} {self.y - 1} {self.z + 3} stone")
        ctx.ask(f"setblock {self.x} {self.y - 1} {self.z} {floor}")
        ctx.ask(f"setblock {self.x} {self.y} {self.z} {block}")
        self.bot.send_set_held_slot(0)
        ctx.ask(f"item replace entity {who} hotbar.0 with {held}")
        ctx.ticks(4)
        self.bot.drain(0.15)
        self.bot.blocks_seen.clear()

    def then(self, name: str, block: str, up: int = 0) -> None:
        """What is there now, what the client was told of it and what it holds."""
        self.bot.drain(0.1)
        self.ctx.ticks(4)
        self.bot.drain(0.1)
        at = (self.x, self.y + up, self.z)
        there = self.ctx.ask(f"execute if block {at[0]} {at[1]} {at[2]} {block}")
        held = self.ctx.ask(f"data get entity {self.bot.username} SelectedItem")
        self.ctx.record_check(f"{self.where}_{name}", [there, self.bot.blocks_seen.get(at), held])

    def digs(self) -> None:
        self.ready("slime_block")
        self.bot.send_dig(self.x, self.y, self.z, 0)
        self.then("digs", "air")

    def digs_creative(self) -> None:
        self.ready("stone", mode="creative")
        self.bot.send_dig(self.x, self.y, self.z, 0)
        self.then("digs_creative", "air")

    def places(self) -> None:
        self.ready(held="dirt 3")
        self.bot.send_place(self.x, self.y - 1, self.z, 1, cursor_y=1.0)
        self.then("places", "dirt")

    def pulls(self) -> None:
        self.ready("lever[face=floor]")
        self.bot.send_place(self.x, self.y, self.z, 1)
        self.then("pulls", "lever[powered=true]")

    def hatches(self) -> None:
        self.ready(held="cow_spawn_egg")
        self.bot.send_place(self.x, self.y - 1, self.z, 1, cursor_y=1.0)
        self.then("hatches", "air")
        self.gone("hatched", "cow")

    def pours(self) -> None:
        self.ready(held="water_bucket")
        self.bot.send_use_item(0, *self.look)
        self.then("pours", "water")

    def scoops(self) -> None:
        self.ready(floor="water", held="bucket")
        self.bot.send_use_item(0, *self.look)
        self.then("scoops", "water", -1)

    def bottles(self) -> None:
        self.ready(floor="water", held="glass_bottle")
        self.bot.send_use_item(0, *self.look)
        self.then("bottles", "water", -1)

    def gone(self, name: str, kind: str) -> None:
        near = f"@e[type={kind},x={self.x},y={self.y},z={self.z},distance=..5]"
        self.ctx.record_check(f"{self.where}_{name}", self.ctx.ask(f"execute if entity {near}"))
        self.ctx.ask(f"kill {near}")

    def hits(self, kind: str, nbt: str) -> None:
        self.ready(mode="creative")
        self.ctx.ask(f"summon {kind} {self.x + 0.5} {self.y} {self.z + 0.5} {nbt}")
        self.ctx.ticks(4)
        self.bot.drain(0.2)
        near = [i for i, e in self.bot.entities.items() if e.get("type", "").endswith(kind)]
        self.bot.send_interact(near[-1] if near else -1, 1)
        self.bot.drain(0.1)
        self.ctx.ticks(4)
        self.gone(f"hits_{kind}", kind)

    def shoots(self, block: str, after: str) -> None:
        self.ready(block, held="bow[enchantments={flame:1}]")
        self.ctx.ask(f"item replace entity {self.bot.username} hotbar.1 with arrow 3")
        self.bot.drain(0.1)
        self.bot.send_use_item(0, 0.0, 33.0)
        self.bot.send_move(self.stand[0], float(self.y), self.stand[1], 0.0, 33.0, True)
        self.ctx.ticks(24)
        self.bot.send_dig(0, 0, 0, 5, 0)
        self.bot.drain(0.1)
        self.ctx.ticks(10)
        name = block.split("[")[0]
        at = f"{self.x} {self.y} {self.z}"
        self.ctx.record_check(f"{self.where}_shoots_{name}", self.ctx.ask(f"execute if block {at} {after}"))
        for kind in ("tnt", "arrow", "item"):
            self.ctx.ask(f"kill @e[type={kind}]")


def _spawn(ctx: ScenarioContext) -> None:
    guest = ctx.bot2
    ctx.ask(f"deop {GUEST}")
    ctx.ask(f"setworldspawn {ctx.ox} {ctx.oy} {ctx.oz}")
    ctx.ask(f"gamemode spectator {ctx.bot.username}")
    for where, dx in (("near", 0), ("edge", 16), ("beyond", 17), ("west", -16), ("beyond_west", -17)):
        h = Hands(ctx, guest, where)
        h.at(dx, (dx + 0.5, 2.5), (0.0, 39.0))
        h.digs()
        h.places()
        if where in ("near", "beyond"):
            h.digs_creative()
            h.pulls()
            h.hatches()
            h.pours()
            h.scoops()
            h.bottles()
            h.hits("item_frame", "{Facing:1b}")
            h.hits("armor_stand", "{NoGravity:1b}")
            h.shoots("decorated_pot", "air")
            h.shoots("campfire[lit=false]", "campfire[lit=true]")
            h.shoots("tnt", "air")
    h = Hands(ctx, ctx.bot, "operator")
    h.at(0, (0.5, 2.5), (0.0, 39.0))
    h.digs()
    h.places()
    ctx.ask(f"gamemode spectator {ctx.bot.username}")
    # Without operators nothing is protected.
    h = Hands(ctx, guest, "nobody")
    h.at(0, (0.5, 2.5), (0.0, 39.0))
    h.ready("slime_block")
    # Whoever has sent that many commands and is no operator any more is kicked: do not listen to it.
    ctx.bot.send_command(f"deop {ctx.bot.username}")
    guest.drain(0.6)
    guest.send_dig(h.x, h.y, h.z, 0)
    guest.drain(0.6)
    ctx.record_check("nobody_digs", guest.blocks_seen.get((h.x, h.y, h.z)))


def _border(ctx: ScenarioContext) -> None:
    # Or what is dug may end up in the hand.
    ctx.ask("gamerule doTileDrops false")
    # The command puts it in the middle of the block.
    ctx.record_check("center", ctx.ask(f"worldborder center {ctx.ox} {ctx.oz}"))
    ctx.record_check("size", ctx.ask("worldborder set 10"))
    for where, dx, x, yaw, pitch in (
        ("last_east", 5, 4.5, -90.0, 58.0),
        ("beyond_east", 6, 4.5, -90.0, 39.0),
        ("last_west", -4, -2.5, 90.0, 58.0),
        ("beyond_west", -5, -2.5, 90.0, 39.0),
    ):
        h = Hands(ctx, ctx.bot, where)
        h.at(dx, (x, 0.5), (yaw, pitch), 0)
        h.digs()
        h.places()
        h.pulls()
        h.pours()
        h.scoops()
        h.bottles()


def get_scenarios() -> list[Scenario]:
    def make(name: str, run: Any, **kw: Any) -> Scenario:
        return Scenario(id=f"protect_{name}", category="protection", description=f"Protection: {name}", run_fn=run, use_tick_freeze=False, needs_fresh_server=True, **kw)

    return [
        make("spawn", _spawn, needs_second_bot=True, meta={"spawn_protection": 16}),
        make("border", _border),
    ]
