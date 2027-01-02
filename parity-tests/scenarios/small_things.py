"""Small things players notice: bells that give raiders away, tripwires cut with shears, wet wolves, sponges, closed chests."""

from __future__ import annotations

from harness.dsl import Scenario, ScenarioContext

from .beasts import ME, one, sounds, told, yard


def _use(ctx: ScenarioContext, x: int, y: int, z: int, face: int = 1) -> None:
    ctx.bot.send_place(ctx.ox + x, ctx.oy + y, ctx.oz + z, face)


def _bell(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.put(0, 0, 0, "bell[attachment=floor,facing=north]")
    ctx.ask(f"tp {ME} {y.rel(0.5, 0, -2.5)} 0 20")
    glows = lambda kind: "glowing" in y.get("active_effects", one(kind))
    for name, mob in (("raider", "pillager"), ("other", "zombie")):
        y.ask(f"summon {mob} {y.rel(4.5, 0, 4.5)} {{NoAI:1b,PersistenceRequired:1b,Silent:1b}}")
        ctx.step_ticks(5)
        ctx.bot.events.clear()
        _use(ctx, 0, 0, 0, 2)
        ctx.step_ticks(15)
        y.check(f"{name}_resonates", sounds(ctx, "bell.resonate"))
        y.check(f"{name}_not_yet", glows(mob))
        ctx.step_ticks(45)
        y.check(f"{name}_glows", glows(mob))
        ctx.step_ticks(65)
        y.check(f"{name}_no_more", glows(mob))
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(25)


def _tripwire(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    for tool in ("shears", "stick"):
        y.ask(f"fill {y.rel(-5, 0, -2)} {y.rel(5, 2, 2)} air")
        for x, facing in ((-3, "east"), (3, "west")):
            y.put(x + (-1 if x < 0 else 1), 0, 0, "stone")
            y.put(x, 0, 0, f"tripwire_hook[facing={facing},attached=true]")
        for x in range(-2, 3):
            y.put(x, 0, 0, "tripwire[attached=true,east=true,west=true]")
        y.put(5, 0, 0, "redstone_lamp")
        ctx.ask(f"item replace entity {ME} weapon.mainhand with {tool}")
        ctx.ask(f"tp {ME} {y.rel(0.5, 0, -2.5)} 0 20")
        ctx.step_ticks(3)
        ctx.bot.events.clear()
        ctx.bot.send_dig(ctx.ox, ctx.oy, ctx.oz, 0)
        ctx.step_ticks(4)
        y.check(f"{tool}_gone", y.ask(f"execute if block {y.rel(0, 0, 0)} air")[-1:])
        y.check(f"{tool}_sets_off", y.ask(f"execute if block {y.rel(3, 0, 0)} tripwire_hook[powered=true]")[-1:])
        y.check(f"{tool}_lamp", y.ask(f"execute if block {y.rel(5, 0, 0)} redstone_lamp[lit=true]")[-1:])
        ctx.step_ticks(15)


def _wolf(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.ask(f"summon wolf {y.rel(0.5, 0, 3.5)} {{PersistenceRequired:1b,Sitting:1b}}")
    ctx.step_ticks(20)
    ctx.bot.events.clear()
    ctx.step_ticks(20)
    y.check("dry", [told(ctx, 8, 56), sounds(ctx, "wolf.shake")])
    y.ask(f"fill {y.rel(-7, 0, -7)} {y.rel(7, 0, 7)} water")
    ctx.step_ticks(20)
    ctx.bot.events.clear()
    y.ask(f"fill {y.rel(-7, 0, -7)} {y.rel(7, 2, 7)} air replace water")
    ctx.step_ticks(20)
    y.check("shakes", [told(ctx, 8), sounds(ctx, "wolf.shake")])
    y.ask(f"fill {y.rel(-7, 0, -7)} {y.rel(7, 0, 7)} water")
    ctx.step_ticks(10)
    y.check("wet_again", told(ctx, 56))


def _sponge(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.put(0, 0, 0, "sponge")
    ctx.step_ticks(3)
    y.check("dry", sounds(ctx, "sponge"))
    y.put(1, 0, 0, "water")
    ctx.step_ticks(3)
    y.check("absorbs", [sounds(ctx, "sponge"), y.ask(f"execute if block {y.rel(0, 0, 0)} wet_sponge")[-1:]])


def _sealed(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    ctx.ask(f"gamemode spectator {ME}")
    ctx.ask(f"tp {ME} {y.rel(0.5, 0, -2.5)} 0 20")
    texts = lambda: {str(e.get("text") or e.get("message")) for e in ctx.bot.events if "chat" in e["type"]}
    opens = lambda: any(e["type"] == "open_screen" for e in ctx.bot.events)
    seen = lambda: [sorted(t for t in texts() if t.startswith("container.")), opens()]
    for name, block in {
        "chest": "chest{LootTable:'chests/igloo_chest'}",
        "barrel": "barrel{LootTable:'chests/igloo_chest'}",
        "dispenser": "dispenser{LootTable:'chests/igloo_chest'}",
        "opened": "chest{Items:[{Slot:0b,id:stone}]}",
    }.items():
        y.put(0, 0, 0, "air")
        y.put(0, 0, 0, block)
        ctx.step_ticks(2)
        ctx.bot.events.clear()
        _use(ctx, 0, 0, 0, 2)
        ctx.step_ticks(3)
        y.check(name, seen())
        y.check(f"{name}_still", "LootTable" in y.ask(f"data get block {y.rel(0, 0, 0)}")[-1])


def get_scenarios() -> list[Scenario]:
    l = [
        ("bell", _bell, "A bell resonates when a raider is near, and shows where it is"),
        ("tripwire", _tripwire, "Shears cut a tripwire without setting it off"),
        ("wolf", _wolf, "A wolf shakes off the water"),
        ("sponge", _sponge, "The sound of a sponge"),
        ("sealed", _sealed, "Spectators cannot open what still has to get its loot"),
    ]
    return [Scenario(id=f"small_things_{n}", category="blocks" if n != "wolf" else "entities", description=d, run_fn=f, needs_fresh_server=False) for n, f, d in l]
