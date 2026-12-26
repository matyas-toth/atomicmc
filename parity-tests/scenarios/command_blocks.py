"""Command blocks: set by hand and by command, switched on, repeating, in chains and on conditions; what
they answer, what comparators make of it, and minecarts that carry one."""

from __future__ import annotations

import re
import struct
from typing import Any

from harness.dsl import Scenario, ScenarioContext
from harness.mc_protocol import SB_SET_COMMAND_BLOCK, SB_SET_COMMAND_MINECART, pack_block_pos, pack_str, pack_varint

ME = "OracleA"
CHAIN, AUTO, REDSTONE = 0, 1, 2
LISTENS, CONDITIONAL, AUTOMATIC = 1, 2, 4


def _no_clock(v: Any) -> Any:
    if isinstance(v, str):
        v = re.sub(r"\[\d\d:\d\d:\d\d\]", "[time]", v)
        v = re.sub(r"uuid: \[I;[-\d, ]+\]", "uuid: (u)", v)
        return re.sub(r"LastExecution: \d+L", "LastExecution: (n)", v)
    if isinstance(v, list):
        return [_no_clock(x) for x in v]
    return {k: _no_clock(x) for k, x in v.items()} if isinstance(v, dict) else v


def _times(lines: list[str]) -> list[str]:
    """How often something has run is up to how long the test took."""
    return [re.sub(r'("(?:r|cart)"), \d+', r", (n)", x) for x in lines]


def _data(ctx: ScenarioContext, p: tuple[int, int, int], path: str = "") -> list[str]:
    # Others hear what the block itself says while it is being asked.
    return _no_clock([x for x in ctx.ask(f"data get block {p[0]} {p[1]} {p[2]} {path}".strip()) if not x.startswith("chat.type.admin")])


def _set(ctx: ScenarioContext, p: tuple[int, int, int], command: str, mode: int, flags: int) -> None:
    ctx.bot._send_packet(SB_SET_COMMAND_BLOCK, pack_block_pos(*p) + pack_str(command) + pack_varint(mode) + struct.pack("B", flags))
    ctx.ticks(2)


def _score(ctx: ScenarioContext, who: str) -> str:
    return " ".join(ctx.ask(f"scoreboard players get {who} cb"))


def _start(ctx: ScenarioContext) -> None:
    ctx.ask("scoreboard objectives remove cb")
    ctx.ask("scoreboard objectives add cb dummy")
    ctx.ask(f"gamemode creative {ME}")
    ctx.ticks(2)


def _pulse(ctx: ScenarioContext, at: tuple[int, int, int]) -> None:
    p = ctx.setblock(*at, "redstone_block")
    ctx.ticks(4)
    ctx.ask(f"setblock {p[0]} {p[1]} {p[2]} air")
    ctx.ticks(5)


def _by_hand(ctx: ScenarioContext) -> None:
    _start(ctx)
    p = ctx.setblock(0, 0, 2, "command_block[facing=up]")
    ctx.ticks(3)
    ctx.record_check("new", _data(ctx, p))
    start = len(ctx.bot.chat_log)
    _set(ctx, p, "scoreboard players add a cb 1", REDSTONE, LISTENS)
    ctx.record_check("told", [x for x in ctx.bot.chat_log[start:] if "advMode" in x])
    ctx.record_check("set", _data(ctx, p))
    _pulse(ctx, (1, 0, 2))
    ctx.record_check("ran", _score(ctx, "a"))
    ctx.record_check("after", _data(ctx, p))
    _pulse(ctx, (1, 0, 2))
    ctx.record_check("ran_again", _score(ctx, "a"))
    _set(ctx, p, "scoreboard players add b cb 1", AUTO, LISTENS)
    ctx.record_check("repeating", [ctx.get_block(0, 0, 2), _data(ctx, p)])
    ctx.record_check("quiet", _score(ctx, "b"))
    _set(ctx, p, "scoreboard players add b cb 1", CHAIN, CONDITIONAL)
    ctx.record_check("chain", [ctx.get_block(0, 0, 2), _data(ctx, p)])
    _set(ctx, p, "", REDSTONE, LISTENS)
    ctx.record_check("empty", _data(ctx, p))


def _not_allowed(ctx: ScenarioContext) -> None:
    _start(ctx)
    p = ctx.setblock(0, 0, 2, "command_block")
    ctx.ask(f"gamemode survival {ME}")
    start = len(ctx.bot.chat_log)
    _set(ctx, p, "say hi", REDSTONE, LISTENS)
    ctx.record_check("told", [x for x in ctx.bot.chat_log[start:] if "advMode" in x])
    ctx.record_check("data", _data(ctx, p))
    ctx.bot.events.clear()
    ctx.bot.send_place(*p, face=2)
    ctx.ticks(3)
    ctx.record_check("not_opened", [e for e in ctx.bot.events if e["type"] == "block_entity_data"])
    ctx.ask(f"gamemode creative {ME}")
    ctx.bot.events.clear()
    ctx.bot.send_place(*p, face=2)
    ctx.ticks(3)
    ctx.record_check("opened", [{k: v for k, v in e.items() if k != "tick"} for e in ctx.bot.events if e["type"] == "block_entity_data"])


def _repeating(ctx: ScenarioContext) -> None:
    _start(ctx)
    p = ctx.setblock(0, 0, 2, 'repeating_command_block{auto:1b,Command:"scoreboard players add r cb 1"}')
    ctx.ticks(20)
    n = int(re.findall(r"(\d+), chat", _score(ctx, "r"))[-1])
    ctx.record_check("many", 18 <= n <= 40)
    ctx.ask(f"data merge block {p[0]} {p[1]} {p[2]} {{auto:0b}}")
    ctx.ticks(3)
    before = _score(ctx, "r")
    ctx.ticks(5)
    ctx.record_check("stops", before == _score(ctx, "r"))
    ctx.setblock(1, 0, 2, "redstone_block")
    ctx.ticks(10)
    ctx.record_check("powered", before != _score(ctx, "r"))
    ctx.record_check("data", _times(_data(ctx, p)))


def _chains(ctx: ScenarioContext) -> None:
    _start(ctx)
    row = [
        'command_block[facing=east]{Command:"scoreboard players add one cb 1"}',
        'chain_command_block[facing=east]{auto:1b,Command:"scoreboard players add two cb 1"}',
        'chain_command_block[facing=east]{Command:"scoreboard players add off cb 1"}',
        'chain_command_block[facing=east]{auto:1b,Command:"scoreboard players get nobody cb"}',
        'chain_command_block[facing=east,conditional=true]{auto:1b,Command:"scoreboard players add never cb 1"}',
        'chain_command_block[facing=up]{auto:1b,Command:"scoreboard players add three cb 1"}',
    ]
    at = [ctx.setblock(i - 3, 0, 3, b) for i, b in enumerate(row)]
    at.append(ctx.setblock(2, 1, 3, 'chain_command_block[facing=west,conditional=true]{auto:1b,Command:"execute as @a run scoreboard players add four cb 1"}'))
    ctx.ticks(3)
    _pulse(ctx, (-3, 0, 2))
    for who in ("one", "two", "off", "never", "three", "four"):
        ctx.record_check(who, _score(ctx, who))
    for i, p in enumerate(at):
        ctx.record_check(f"block_{i}", _data(ctx, p))


def _answers(ctx: ScenarioContext) -> None:
    _start(ctx)
    p = ctx.setblock(0, 0, 2, "command_block[facing=up]")
    ctx.setblock(0, 0, 3, "comparator[facing=north]")
    ctx.summon("cow", 4, 0, 4, "{NoAI:1b,Tags:[x]}")
    ctx.summon("cow", 4, 0, 6, "{NoAI:1b,Tags:[x]}")
    for i, line in enumerate([
        "scoreboard players set a cb 5",
        "scoreboard players get nobody cb",
        "/time query day",
        "nonsense",
        "give nobody stone",
        "op OracleA",
        "tick rate 20",
        "gamemode",
        "tp @s ~ ~ ~",
        "say hello from here",
        "me waves",
        "msg @a psst",
        "tellraw @a \"plain\"",
        "execute as @e[tag=x] run scoreboard players add s cb 1",
        "execute as @e[tag=x,limit=1,sort=nearest] at @s run setblock ~ ~3 ~ stone",
        "execute if entity @e[tag=x]",
        "execute if entity @e[tag=nobody]",
        "execute positioned ~ ~ ~ run summon marker ~ ~ ~ {Tags:[m]}",
        "kill @e[tag=m]",
        "seed",
        "Searge",
        "setblock ~ ~3 ~ gold_block",
        "setblock ^ ^ ^2 iron_block",
        "minecraft:list",
        "minecraft:help time",
        "summon marker ~1 ~ ~ {Tags:[here]}",
    ]):
        start = len(ctx.bot.chat_log)
        _set(ctx, p, line, REDSTONE, LISTENS)
        _pulse(ctx, (1, 0, 2))
        name = f"{i:02}_{line[:40]}"
        ctx.record_check(name, _data(ctx, p, "LastOutput"))
        ctx.record_check(f"{name}_count", [_data(ctx, p, "SuccessCount"), ctx.get_block(0, 0, 3)])
        skip = ("advMode", "chat.type.admin(OracleA", "commands.")
        ctx.record_check(f"{name}_heard", _no_clock([x for x in ctx.bot.chat_log[start:] if not x.startswith(skip)]))
    ctx.record_check("facing_up", ctx.ask("data get entity @e[tag=here,limit=1] Pos"))
    ctx.ask("gamerule commandBlockOutput false")
    start = len(ctx.bot.chat_log)
    _set(ctx, p, "scoreboard players set a cb 6", REDSTONE, LISTENS)
    _pulse(ctx, (1, 0, 2))
    ctx.record_check("silent", [x for x in ctx.bot.chat_log[start:] if "(@" in x])
    ctx.record_check("silent_output", _data(ctx, p, "LastOutput"))
    _set(ctx, p, "scoreboard players set a cb 7", REDSTONE, 0)
    _pulse(ctx, (1, 0, 2))
    ctx.record_check("deaf_output", _data(ctx, p))


def _named(ctx: ScenarioContext) -> None:
    _start(ctx)
    start = len(ctx.bot.chat_log)
    p = ctx.setblock(0, 0, 2, 'command_block{CustomName:{text:"Boss",color:"red"},auto:1b,Command:"say hi"}')
    ctx.ticks(4)
    ctx.bot.drain(0.6)
    ctx.record_check("says", [x for x in ctx.bot.chat_log[start:] if "Boss" in x])
    ctx.record_check("data", _data(ctx, p))
    ctx.ask(f"item replace entity {ME} weapon.mainhand with command_block")
    q = ctx.setblock(3, 0, 2, "stone")
    ctx.ask(f"tp {ME} {ctx.ox + 3.5} {ctx.oy} {ctx.oz + 0.5} 0 10")
    ctx.ticks(3)
    ctx.bot.send_place(*q, face=1)
    ctx.ticks(3)
    ctx.record_check("placed", [ctx.get_block(3, 1, 2), _data(ctx, (q[0], q[1] + 1, q[2]))])


def _minecart(ctx: ScenarioContext) -> None:
    _start(ctx)
    for z in range(-1, 2):
        ctx.setblock(3, 0, z, "rail")
    cart = ctx.summon("command_block_minecart", 3, 0, 0, "{Tags:[c]}")
    ctx.ticks(3)
    ctx.record_check("new", _no_clock(ctx.ask("data get entity @e[tag=c,limit=1] Command")))
    start = len(ctx.bot.chat_log)
    ctx.bot._send_packet(SB_SET_COMMAND_MINECART, pack_varint(cart) + pack_str("scoreboard players add cart cb 1") + b"\x01")
    ctx.ticks(2)
    ctx.record_check("told", [x for x in ctx.bot.chat_log[start:] if "advMode" in x])
    ctx.ticks(5)
    ctx.record_check("not_yet", _score(ctx, "cart"))
    ctx.setblock(3, -1, 0, "redstone_block")
    ctx.setblock(3, 0, 0, "activator_rail[powered=true]")
    ctx.ticks(20)
    n = int((re.findall(r"(\d+), chat", _score(ctx, "cart")) or ["0"])[-1])
    ctx.record_check("runs_now_and_then", 4 <= n <= 9)
    ctx.record_check("output", _times(_no_clock(ctx.ask("data get entity @e[tag=c,limit=1] LastOutput"))))
    ctx.record_check("count", _no_clock(ctx.ask("data get entity @e[tag=c,limit=1] SuccessCount")))


def get_scenarios() -> list[Scenario]:
    def make(name: str, run, **kw) -> Scenario:
        def tidy(ctx: ScenarioContext) -> None:
            run(ctx)
            ctx.ask("scoreboard objectives remove cb")

        return Scenario(id=f"cblock_{name}", category="command_blocks", description=f"Command blocks: {name.replace('_', ' ')}", run_fn=tidy, use_tick_freeze=False, gamerules={"doMobLoot": "false"}, **kw)

    return [
        make("by_hand", _by_hand),
        make("not_allowed", _not_allowed),
        make("repeating", _repeating),
        make("chains", _chains),
        make("answers", _answers),
        make("named", _named),
        make("minecart", _minecart),
    ]
