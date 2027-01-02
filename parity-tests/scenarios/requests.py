"""Things clients ask for: picking blocks and mobs, chatting, looking into data, following others as a
spectator, and brushing suspicious sand."""

from __future__ import annotations

import re
from typing import Any

from harness.dsl import Scenario, ScenarioContext
from harness.registries import get_catalog

ME = "OracleA"


def _pocket(ctx: ScenarioContext) -> list[Any]:
    ctx.ticks(5)
    return [ctx.bot.held_slot, {k: v for k, v in ctx.snapshot_inventory()["slots"].items()}]


PICKED = [
    "oak_log[axis=x]", "wall_torch[facing=north]", "wheat[age=3]", "potted_fern", "potted_azalea_bush", "redstone_wire", "tripwire",
    "water_cauldron[level=2]", "piston_head[facing=up]", "piston_head[facing=up,type=sticky]", "oak_wall_sign", "red_candle_cake",
    "nether_portal", "kelp_plant", "bamboo_sapling", "big_dripleaf_stem", "cave_vines", "melon_stem", "attached_pumpkin_stem", "cocoa",
    "sweet_berry_bush", "tall_seagrass[half=lower]", "red_bed[part=head]", "oak_door[half=upper]", "player_wall_head", "white_wall_banner",
    "fire", "end_portal", "pitcher_crop", "torchflower_crop", "frosted_ice", "bubble_column", "farmland", "infested_stone", "light[level=7]",
    "beehive", "decorated_pot", "powder_snow", "carrots", "twisting_vines_plant",
]


def _first_slot(ctx: ScenarioContext) -> None:
    ctx.bot.send_set_held_slot(0)
    ctx.bot.held_slot = 0


def _pick_blocks(blocks: list[str]):
    def run(ctx: ScenarioContext) -> None:
        ctx.ask(f"gamemode creative {ME}")
        _first_slot(ctx)
        p = ctx.abs_pos(0, 1, 2)
        for b in blocks:
            ctx.ask(f"clear {ME}")
            ctx.ask(f"setblock {p[0]} {p[1]} {p[2]} {b} strict")
            ctx.ticks(2)
            ctx.bot.send_pick_block(*p)
            ctx.record_check(b, _pocket(ctx))

    return run


def _pick_in_survival(ctx: ScenarioContext) -> None:
    p = ctx.setblock(0, 1, 2, "stone")
    _first_slot(ctx)
    ctx.bot.send_pick_block(*p)
    ctx.record_check("without_any", _pocket(ctx))
    ctx.ask(f"item replace entity {ME} hotbar.4 with stone 3")
    ctx.bot.send_pick_block(*p)
    ctx.record_check("in_the_hotbar", _pocket(ctx))
    ctx.bot.send_set_held_slot(0)
    ctx.ask(f"clear {ME}")
    ctx.ask(f"item replace entity {ME} inventory.7 with stone 5")
    ctx.ask(f"item replace entity {ME} hotbar.0 with dirt 5")
    ctx.bot.send_pick_block(*p)
    ctx.record_check("in_the_bag", _pocket(ctx))
    ctx.ask(f"clear {ME}")
    ctx.ask(f"item replace entity {ME} inventory.7 with stone 5")
    for i in range(9):
        ctx.ask(f"item replace entity {ME} hotbar.{i} with dirt {i + 1}")
    ctx.bot.send_set_held_slot(2)
    ctx.bot.send_pick_block(*p)
    ctx.record_check("hotbar_full", _pocket(ctx))
    ctx.ask(f"tp {ME} {ctx.ox + 0.5} {ctx.oy} {ctx.oz - 5.5}")
    ctx.ask(f"clear {ME}")
    ctx.ask(f"item replace entity {ME} inventory.7 with stone 5")
    ctx.bot.send_pick_block(*p)
    ctx.record_check("too_far", _pocket(ctx))


def _pick_in_creative(ctx: ScenarioContext) -> None:
    ctx.ask(f"gamemode creative {ME}")
    p = ctx.setblock(0, 1, 2, "stone")
    for i in range(9):
        ctx.ask(f"item replace entity {ME} hotbar.{i} with dirt {i + 1}")
    ctx.bot.send_set_held_slot(3)
    ctx.bot.send_pick_block(*p)
    ctx.record_check("hotbar_full", _pocket(ctx))
    ctx.ask(f"item replace entity {ME} hotbar.6 with air")
    p = ctx.setblock(0, 1, 2, "granite")
    ctx.bot.send_pick_block(*p)
    ctx.record_check("one_free", _pocket(ctx))
    p = ctx.setblock(0, 1, 2, "stone")
    ctx.bot.send_pick_block(*p)
    ctx.record_check("there_already", _pocket(ctx))


def _pick_entities(ctx: ScenarioContext) -> None:
    _first_slot(ctx)
    ctx.ask(f"gamemode creative {ME}")
    for kind, nbt in (
        ("cow", "{NoAI:1b}"), ("zombie", "{NoAI:1b}"), ("minecart", "{}"), ("chest_minecart", "{}"), ("spawner_minecart", "{}"), ("oak_boat", "{}"),
        ("bamboo_chest_raft", "{}"), ("armor_stand", "{}"), ("end_crystal", "{}"), ("iron_golem", "{NoAI:1b}"), ("item_frame", "{Facing:3b}"),
        ("item_frame", "{Facing:3b,Item:{id:apple,count:3}}"), ("painting", "{facing:0b,variant:kebab}"), ("tnt", "{fuse:200}"),
    ):
        ctx.ask(f"clear {ME}")
        if kind in ("item_frame", "painting"):
            ctx.setblock(0, 1, 1, "stone")
            e = ctx.summon(kind, 0, 1, 2, nbt)
        else:
            ctx.setblock(0, 1, 1, "air")
            e = ctx.summon(kind, 0, 0, 2, nbt)
        ctx.ticks(2)
        ctx.bot.send_pick_entity(e)
        ctx.record_check(kind + ("_full" if "apple" in nbt else ""), _pocket(ctx))
        ctx.ask("kill @e[type=!player]")


def _chat(ctx: ScenarioContext) -> None:
    ctx.ask("team add red")
    for name, setup, words in (
        ("hello", [], "hello there"),
        ("spaces", [], "  a   b  "),
        ("link", [], "see https://example.com now"),
        ("team", ["team modify red color red", 'team modify red prefix "[R] "', f"team join red {ME}"], "in a team"),
        ("slash", [], "/not a command"),
        ("long", [], "x" * 256),
    ):
        for s in setup:
            ctx.ask(s)
        ctx.ticks(6)
        ctx.bot2.drain(0.3)
        for b in (ctx.bot, ctx.bot2):
            b.clear_capture()
            b.chat_styles.clear()
        ctx.bot.send_chat(words)
        ctx.ticks(10)
        ctx.bot2.drain(0.1)
        for who, b in (("mine", ctx.bot), ("other", ctx.bot2)):
            said = [(x, _no_uuids(y)) for x, y in zip(b.chat_log, b.chat_styles) if x.startswith("[")]
            ctx.record_check(f"{name}_{who}", said)
    ctx.ask("team remove red")


def _no_uuids(v: Any) -> Any:
    if isinstance(v, dict):
        return {k: "<uuid>" if k == "uuid" else _no_uuids(x) for k, x in v.items()}
    return [_no_uuids(x) for x in v] if isinstance(v, list) else v


def _queries(ctx: ScenarioContext) -> None:
    from harness.mc_protocol import SB_BLOCK_ENTITY_TAG_QUERY, SB_ENTITY_TAG_QUERY, pack_block_pos, pack_varint

    def answer(pid: int, body: bytes) -> Any:
        ctx.bot.events.clear()
        ctx.bot._send_packet(pid, body)
        ctx.ticks(6)
        got = [e for e in ctx.bot.events if e["type"] == "tag_query"]
        return [[e["transaction"], sorted(k for k in e["tag"] if "." not in k and not k.startswith("WorldUUID")) if isinstance(e["tag"], dict) else e["tag"]] for e in got]

    p = ctx.setblock(0, 1, 2, 'chest{Items:[{Slot:3b,id:"stone",count:2}]}')
    q = ctx.setblock(1, 1, 2, "stone")
    cow = ctx.summon("cow", 0, 0, -2, "{NoAI:1b,Tags:[a]}")
    ctx.record_check("chest", answer(SB_BLOCK_ENTITY_TAG_QUERY, pack_varint(5) + pack_block_pos(*p)))
    ctx.record_check("stone", answer(SB_BLOCK_ENTITY_TAG_QUERY, pack_varint(6) + pack_block_pos(*q)))
    ctx.record_check("cow", answer(SB_ENTITY_TAG_QUERY, pack_varint(7) + pack_varint(cow)))
    ctx.record_check("nobody", answer(SB_ENTITY_TAG_QUERY, pack_varint(8) + pack_varint(99999999)))


def _spectate(ctx: ScenarioContext) -> None:
    import uuid

    from harness.mc_protocol import SB_TELEPORT_TO_ENTITY

    def goto(who: str) -> list[Any]:
        ctx.bot.events.clear()
        ctx.bot._send_packet(SB_TELEPORT_TO_ENTITY, uuid.UUID(who).bytes)
        ctx.ticks(10)
        place = [e for e in ctx.bot.events if e["type"] == "player_position"]
        return [[round(e["x"] - ctx.ox, 2), round(e["y"] - ctx.oy, 2), round(e["z"] - ctx.oz, 2)] for e in place]

    ctx.ask(f"tp OracleB {ctx.ox + 5.5} {ctx.oy} {ctx.oz + 5.5} 30 10")
    ctx.ticks(4)
    lines = ctx.ask("data get entity OracleB UUID")
    nums = [int(x) & 0xFFFFFFFF for x in re.findall(r"-?\d+", lines[-1].split("[I;")[-1])[:4]]
    who = "".join(f"{n:08x}" for n in nums)
    ctx.record_check("in_survival", goto(who))
    ctx.ask(f"gamemode spectator {ME}")
    ctx.record_check("to_a_player", goto(who))
    ctx.record_check("to_nobody", goto("0" * 32))


def _brush(ctx: ScenarioContext, block: str, secs: float) -> dict[str, Any]:
    ctx.setblock(0, 0, 2, "stone")
    p = ctx.setblock(0, 1, 2, block)
    ctx.ask(f"item replace entity {ME} weapon.mainhand with brush")
    ctx.ticks(6)
    ctx.bot.events.clear()
    ctx.bot.send_place(*p, face=2)
    ctx.ticks(round(secs * 20))
    ctx.bot.send_dig(0, 0, 0, 5, 0)
    seen = [e["state"].removeprefix("minecraft:") for e in ctx.bot.events if e["type"] == "block_update" and e["pos"] == list(p)]
    heard = [get_catalog().sound_name(e["sound"]) for e in ctx.bot.events if e["type"] == "sound"]
    level = [[e["event_id"], get_catalog().state_name(e["data"])] for e in ctx.bot.events if e["type"] == "level_event"]
    return {"states": seen, "sounds": heard, "events": level}


def _brushing(ctx: ScenarioContext) -> None:
    _first_slot(ctx)
    ctx.record_check("sand", _brush(ctx, "suspicious_sand{item:{id:emerald,count:1}}", 5.6))
    ctx.ticks(6)
    ctx.record_check("sand_found", _pocket(ctx))
    ctx.record_check("brush", ctx.ask(f"data get entity {ME} SelectedItem"))
    ctx.ask("kill @e[type=item]")
    table = 'suspicious_gravel{LootTable:"minecraft:archaeology/trail_ruins_common",LootTableSeed:42L}'
    ctx.record_check("gravel_a_bit", _brush(ctx, table, 1.5))
    p = ctx.abs_pos(0, 1, 2)
    ctx.record_check("gravel_known", ctx.ask(f"data get block {p[0]} {p[1]} {p[2]}"))
    ctx.bot.events.clear()
    ctx.ticks(60)
    ctx.record_check("gravel_settles", [e["state"] for e in ctx.bot.events if e["type"] == "block_update"])
    ctx.record_check("gravel", _brush(ctx, table, 5.6))
    ctx.record_check("gravel_found", _pocket(ctx))
    ctx.record_check("stone", _brush(ctx, "stone", 1.2))


def get_scenarios() -> list[Scenario]:
    def make(name: str, run, **kw) -> Scenario:
        return Scenario(id=f"ask_{name}", category="requests", description=f"Clients ask: {name.replace('_', ' ')}", run_fn=run, use_tick_freeze=False, gamerules={"doMobLoot": "false"}, **kw)

    return [
        make("pick_blocks_a", _pick_blocks(PICKED[:20]), meta={"blocks": PICKED[:20]}),
        make("pick_blocks_b", _pick_blocks(PICKED[20:]), meta={"blocks": PICKED[20:]}),
        make("pick_in_survival", _pick_in_survival),
        make("pick_in_creative", _pick_in_creative),
        make("pick_entities", _pick_entities),
        make("chat", _chat, needs_second_bot=True),
        make("queries", _queries),
        make("spectate", _spectate, needs_second_bot=True),
        make("brushing", _brushing),
    ]
