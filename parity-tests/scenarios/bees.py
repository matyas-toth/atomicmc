"""Bees: in and out of their hive, for nectar and back, and what they make of those who take their honey."""

from __future__ import annotations

import re

from harness.dsl import Scenario, ScenarioContext
from harness.registries import get_catalog
from scenarios.villagers import Yard

ME = "OracleA"
BEE = "@e[type=bee,limit=1,sort=nearest]"


def _sounds(ctx: ScenarioContext, start: int, *words: str) -> list[str]:
    seen = {get_catalog().sound_name(e["sound"]) for e in ctx.bot.events[start:] if e["type"] == "sound"}
    return sorted(s for s in seen if any(w in s for w in words))


def _hive(y: Yard, bees: str, honey: int = 0, kind: str = "beehive", at: tuple[int, int, int] = (0, 1, 3)) -> tuple[int, int, int]:
    y.put(*at, f"{kind}[facing=south,honey_level={honey}]{{bees:[{bees}]}}")
    return at


def _in(ticks: int, least: int = 600, more: str = "") -> str:
    return f"{{entity_data:{{id:bee{',' + more if more else ''}}},ticks_in_hive:{ticks},min_ticks_in_hive:{least}}}"


def _inside(y: Yard, at: tuple[int, int, int]) -> str:
    lines = y.ask(f"execute if data block {y.rel(*at)} bees[]")
    return re.sub(r".*\(|\)", "", lines[-1]) if lines else "none"


def _honey(y: Yard, at: tuple[int, int, int]) -> int:
    for n in range(6):
        kind = "beehives"
        if any("pass" in x for x in y.ask(f"execute if block {y.rel(*at)} #{kind}[honey_level={n}]")):
            return n
    return -1


def _keys(text: str) -> list[str]:
    """Names in a printed compound at its top level."""
    out, depth, word = [], 0, ""
    for ch in text[text.index("{") + 1 :] if "{" in text else "":
        if ch in "{[":
            depth += 1
        elif ch in "}]":
            depth -= 1
            if depth < 0:
                break
        elif ch == ":" and depth == 0:
            out.append(word.strip().strip(", "))
            word = ""
            continue
        if depth == 0:
            word = "" if ch == "," else word + ch
    ours = ("Bukkit", "Paper", "Spigot", "WorldUUID", '"')
    return sorted(k for k in out if k and not k.startswith(ours))


def _angry(y: Yard) -> bool:
    """Angry, or it was and has stung somebody."""
    return y.count("bee", ",nbt={AngerTime:0,HasStung:0b}") < y.count("bee")


def _comes_out(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 3000)
    start = len(ctx.bot.events)
    at = _hive(y, f"{_in(590)},{_in(100)}")
    ctx.step_ticks(5)
    y.check("not_yet", [_inside(y, at), y.count("bee")])
    ctx.step_ticks(15)
    y.check("one_out", [_inside(y, at), y.count("bee")])
    y.check("sounds", _sounds(ctx, start, "beehive.e"))
    y.check("where", [y.get(p, BEE) for p in ("HasNectar", "Age")])
    y.check("knows_its_hive", y.has("hive_pos", BEE)())


def _with_honey(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 3000)
    at = _hive(y, _in(2396, 2400, "HasNectar:1b"), kind="bee_nest")
    ctx.step_ticks(10)
    y.check("out", [_inside(y, at), y.count("bee"), y.get("HasNectar", BEE)])
    y.check("honey", _honey(y, at) in (1, 2))
    y.ask("kill @e[type=bee]")
    at = _hive(y, _in(2396, 2400, "HasNectar:1b"), honey=5)
    ctx.step_ticks(10)
    y.check("full", _honey(y, at))
    y.ask("kill @e[type=bee]")
    at = _hive(y, _in(500, 600, "Age:-900,InLove:300"))
    ctx.step_ticks(110)
    age = re.findall(r"(-?\d+)\)", y.get("Age", BEE))
    y.check("older", bool(age) and -310 <= int(age[0]) <= -280)
    y.check("love", y.get("InLove", BEE))


def _stays_in(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 18000)
    at = _hive(y, _in(700))
    ctx.step_ticks(20)
    y.check("night", [_inside(y, at), y.count("bee")])
    ctx.ask("time set 3000")
    y.put(0, 1, 4, "stone")
    ctx.step_ticks(400)
    y.check("shut", [_inside(y, at), y.count("bee")])
    y.put(0, 1, 4, "air")
    y.check("open", y.until(lambda: y.count("bee") == 1, 700))


def _use(ctx: ScenarioContext, y: Yard, at: tuple[int, int, int], item: str) -> None:
    ctx.ask(f"item replace entity {ME} weapon.mainhand with {item}")
    ctx.step_ticks(2)
    ctx.bot.send_place(ctx.ox + at[0], ctx.oy + at[1], ctx.oz + at[2], face=3)
    ctx.step_ticks(3)


def _taking_honey(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 3000)
    for item in ("shears", "glass_bottle"):
        start = len(ctx.bot.events)
        at = _hive(y, f"{_in(10)},{_in(20)}", honey=5)
        _use(ctx, y, at, item)
        y.check(f"{item}_bees", [_inside(y, at), y.count("bee"), _honey(y, at)])
        # Before anybody picks it up
        y.check(f"{item}_comb", y.count("item"))
        y.check(f"{item}_angry", y.until(lambda: _angry(y), 60, 5))
        y.check(f"{item}_held", y.get("SelectedItem", ME))
        y.check(f"{item}_sounds", _sounds(ctx, start, "beehive", "bottle"))
        y.ask("kill @e[type=!player]")
        ctx.ask(f"clear {ME}")
        ctx.ask(f"effect clear {ME}")
    at = _hive(y, f"{_in(10)},{_in(20)}", honey=4)
    _use(ctx, y, at, "shears")
    y.check("not_ready", [_inside(y, at), y.count("bee"), _honey(y, at)])
    y.put(0, 0, 3, "campfire[lit=true]")
    at = _hive(y, f"{_in(10)},{_in(20)}", honey=5)
    _use(ctx, y, at, "shears")
    y.check("calm", [_inside(y, at), y.count("bee"), _honey(y, at)])


def _breaking(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 3000)

    def dig(at: tuple[int, int, int], tool: str) -> None:
        ctx.ask(f"item replace entity {ME} weapon.mainhand with {tool}")
        ctx.step_ticks(2)
        p = (ctx.ox + at[0], ctx.oy + at[1], ctx.oz + at[2])
        ctx.bot.send_dig(*p, 0, 3)
        ctx.step_ticks(12)
        ctx.bot.send_dig(*p, 2, 3)
        ctx.step_ticks(3)

    axe = "netherite_axe[enchantments={efficiency:5%s}]"
    at = _hive(y, f"{_in(10)},{_in(20)}", honey=3)
    dig(at, axe % "")
    y.check("by_axe", [y.count("bee"), y.count("item")])
    y.check("angry", y.until(lambda: _angry(y), 60, 5))
    y.check("dropped", y.get("Item", "@e[type=item,limit=1,sort=nearest,distance=..9]"))
    y.ask("kill @e[type=!player]")
    at = _hive(y, f"{_in(10)},{_in(20)}", honey=3)
    dig(at, axe % ",silk_touch:1")
    y.check("by_silk", [y.count("bee"), y.count("item")])
    y.check("silk_dropped", re.sub(r"ticks_in_hive: \d+", "ticks_in_hive: n", y.get("Item", "@e[type=item,limit=1,sort=nearest,distance=..9]")))


def _fire(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 18000)
    ctx.ask("gamerule doFireTick false")
    at = _hive(y, _in(10))
    ctx.step_ticks(5)
    y.put(1, 0, 3, "netherrack")
    y.put(1, 1, 3, "fire")
    y.check("out", y.until(lambda: y.count("bee") == 1, 40, 5))
    y.check("inside", _inside(y, at))


def _nectar(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 3000)
    # Or it may fly away over the walls.
    y.ask(f"fill {y.rel(-7, 4, -7)} {y.rel(7, 4, 7)} glass")
    start = len(ctx.bot.events)
    y.put(3, 0, 0, "poppy")
    y.ask(f"summon bee {y.rel(2, 1, 0)} {{PersistenceRequired:1b}}")
    y.check("nectar", y.until(y.reads("HasNectar", "1b", BEE), 8000))
    y.check("flower", y.get("flower_pos", BEE))
    y.check("sings", _sounds(ctx, start, "pollinate"))
    at = _hive(y, "", at=(-3, 1, 0))
    y.check("home", y.until(lambda: y.count("bee") == 0, 8000))
    y.check("inside", _inside(y, at))
    y.check("enters", _sounds(ctx, start, "beehive.enter"))
    y.check("flower_kept", y.ask(f"data get block {y.rel(*at)} flower_pos"))
    y.check("stay", y.ask(f"data get block {y.rel(*at)} bees[0].min_ticks_in_hive"))
    y.check("keys", _keys(" ".join(y.ask(f"data get block {y.rel(*at)} bees[0].entity_data"))))


def _night(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 18000)
    at = _hive(y, "", at=(-3, 1, 0))
    y.ask(f"summon bee {y.rel(2, 1, 0)} {{PersistenceRequired:1b}}")
    y.check("home", y.until(lambda: y.count("bee") == 0, 2400))
    y.check("inside", _inside(y, at))
    y.check("stay", y.ask(f"data get block {y.rel(*at)} bees[0].min_ticks_in_hive"))
    at = _hive(y, f"{_in(1)},{_in(2)},{_in(3)}", at=(-3, 1, 0))
    y.ask(f"summon bee {y.rel(2, 1, 0)} {{PersistenceRequired:1b}}")
    ctx.step_ticks(600)
    y.check("no_room", _inside(y, at))


def _dispensers(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 3000)
    for item in ("shears", "glass_bottle"):
        at = _hive(y, f"{_in(10)},{_in(20)}", honey=5)
        y.put(0, 1, 2, f"dispenser[facing=south]{{Items:[{{Slot:0b,id:{item},count:1}}]}}")
        y.put(0, 0, 2, "redstone_block")
        ctx.step_ticks(8)
        y.check(item, [_inside(y, at), y.count("bee"), _honey(y, at), y.count("item")])
        y.put(0, 0, 2, "air")
        y.put(0, 1, 2, "air")
        y.ask("kill @e[type=!player]")


def get_scenarios() -> list[Scenario]:
    def make(name: str, run, **kw) -> Scenario:
        kw.setdefault("difficulty", "easy")
        kw.setdefault("gamerules", {"doMobLoot": "false"})
        return Scenario(id=f"bee_{name}", category="bees", description=f"Bees: {name.replace('_', ' ')}", run_fn=run, **kw)

    return [
        make("comes_out", _comes_out),
        make("with_honey", _with_honey),
        make("stays_in", _stays_in),
        make("taking_honey", _taking_honey),
        make("breaking", _breaking),
        make("fire", _fire),
        make("nectar", _nectar),
        make("night", _night),
        make("dispensers", _dispensers),
    ]
