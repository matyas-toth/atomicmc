"""What a player goes through when hurt: what everybody is told, what is left of health, armor and
shield, and what a totem does. Every damage type there is, one hit at a time."""

from __future__ import annotations

import json
import re
from typing import Any

from harness.dsl import Scenario, ScenarioContext
from harness.registries import get_catalog

ME = "OracleA"
KINDS = [
    "arrow", "bad_respawn_point", "cactus", "campfire", "cramming", "dragon_breath", "drown", "dry_out", "ender_pearl", "explosion",
    "fall", "falling_anvil", "falling_block", "falling_stalactite", "fireball", "fireworks", "fly_into_wall", "freeze", "generic",
    "generic_kill", "hot_floor", "in_fire", "in_wall", "indirect_magic", "lava", "lightning_bolt", "mace_smash", "magic", "mob_attack",
    "mob_attack_no_aggro", "mob_projectile", "on_fire", "out_of_world", "outside_border", "player_attack", "player_explosion",
    "sonic_boom", "spit", "stalagmite", "starve", "sting", "sweet_berry_bush", "thorns", "thrown", "trident",
    "unattributed_fireball", "wind_charge", "wither", "wither_skull",
]


def _told(ctx: ScenarioContext, wait: float = 0.35, bot: Any = None, whom: int | None = None) -> list[Any]:
    """What a client heard about the one hurt since the events were cleared, in order."""
    ctx.ticks(round(wait * 20))
    if bot is None:
        bot = ctx.bot
    else:
        bot.drain(0.15)
    me, out = whom or ctx.bot.entity_id, []
    who = lambda e: None if e is None else "me" if e == me else bot.entities.get(e, {}).get("type", "somebody")
    for e in bot.events:
        t = e["type"]
        if t == "set_health" and whom is None:
            out.append(["health", round(e["health"], 3), e["food"]])
        elif t == "sound":
            name = get_catalog().sound_name(e["sound"])
            if "ambient" in name or name == "entity.witch.drink":
                continue
            if whom is not None and name.startswith("entity.") and not name.startswith("entity.player") or re.search(r"player|shield|totem|item\.armor|entity\.item\.break|thorns", name):
                out.append(["sound", name])
        elif e.get("entity_id") != me:
            continue
        elif t == "damage_event":
            out.append(["damage", e["damage_type"], who(e["cause_entity"]), who(e["direct_entity"])])
        elif t == "hurt_animation":
            out.append(["animation", round(e["yaw"], 1)])
        elif t == "entity_motion":
            out.append(["motion", round(e["vx"], 3), round(e["vy"], 3), round(e["vz"], 3)])
        elif t == "entity_event" and e["status"] != 15:  # sparks of witches, now and then
            out.append(["event", e["status"]])
    return out


def _hit(ctx: ScenarioContext, check: str, line: str, random_push: bool = False, wait: float = 0.35) -> None:
    ctx.ticks(3)  # what is put on is worn from the next tick on
    ctx.bot.events.clear()
    ctx.ask(f"damage {ME} {line}")
    told = _told(ctx, wait)
    if random_push:
        # Without a place it came from a hit pushes any way it likes.
        told = [["motion", "any", t[2], round((t[1] ** 2 + t[3] ** 2) ** 0.5, 1)] if t[0] == "motion" and (t[1] or t[3]) else t for t in told]
        told = [["animation"] if t[0] == "animation" else t for t in told]
    ctx.record_check(check, told)


def _well(ctx: ScenarioContext, rest: float = 0.65) -> None:
    ctx.respawn_if_dead()
    ctx.ticks(round(rest * 20))
    ctx.ask(f"effect give {ME} instant_health 1 10 true")
    ctx.ask(f"tp {ME} {ctx.ox + 0.5} {ctx.oy} {ctx.oz + 0.5} 0 0")
    ctx.ticks(3)


def _kinds(kinds: list[str]):
    def run(ctx: ScenarioContext) -> None:
        for k in kinds:
            _well(ctx)
            _hit(ctx, k, f"3 {k}", random_push=True)

    return run


def _from_somewhere(ctx: ScenarioContext) -> None:
    ctx.summon("husk", 3, 0, 0, "{NoAI:1b,Tags:[a]}")
    ctx.summon("cow", 0, 0, 4, "{NoAI:1b,Tags:[b]}")
    x, y, z = ctx.abs_fpos(-2.5, 0, -2.5)
    for name, line in (
        ("by_husk", "3 mob_attack by @e[tag=a,limit=1]"),
        ("by_husk_from_cow", "3 mob_projectile by @e[tag=b,limit=1] from @e[tag=a,limit=1]"),
        ("at_a_place", f"3 generic at {x} {y} {z}"),
        ("at_a_place_mob", f"3 mob_attack at {x} {y} {z}"),
        ("from_oneself", f"3 player_attack by {ME}"),
        ("tiny", "0.01 mob_attack by @e[tag=a,limit=1]"),
        ("nothing", "0 mob_attack by @e[tag=a,limit=1]"),
        ("deadly", "100 mob_attack by @e[tag=a,limit=1]"),
    ):
        _well(ctx)
        _hit(ctx, name, line, random_push=name == "from_oneself")


def _at_once(ctx: ScenarioContext, *lines: str) -> None:
    """All in one tick: right after one of them has begun, with the next a while away."""
    now = lambda: ctx.ask("time query gametime")
    ctx.ask("tick rate 2")
    t = now()
    while now() == t:
        ctx.bot.drain(0.01)
    for line in lines:
        ctx.ask(line)
    ctx.ask("tick rate 20")


def _again_and_again(ctx: ScenarioContext) -> None:
    ctx.summon("husk", 3, 0, 0, "{NoAI:1b,Tags:[a]}")
    for name, first, second in (("weaker", 5, 3), ("equal", 4, 4), ("stronger", 3, 7), ("deadly", 3, 100)):
        _well(ctx)
        ctx.bot.events.clear()
        _at_once(ctx, *(f"damage {ME} {n} mob_attack by @e[tag=a,limit=1]" for n in (first, second)))
        ctx.record_check(name, _told(ctx))


def _worn(ctx: ScenarioContext) -> list[Any]:
    out = []
    for slot in ("head", "chest", "legs", "feet"):
        line = ctx.ask(f"data get entity {ME} equipment.{slot}.components")
        m = re.search(r'damage"?: (\d+)', line[-1]) if line else None
        out.append(int(m.group(1)) if m else 0)
    return out


def _armor(ctx: ScenarioContext) -> None:
    ctx.summon("husk", 3, 0, 0, "{NoAI:1b,Tags:[a]}")
    cases = [
        ("weak", "diamond", "1 mob_attack by @e[tag=a,limit=1]"),
        ("strong", "diamond", "13 mob_attack by @e[tag=a,limit=1]"),
        ("huge", "iron", "30 mob_attack by @e[tag=a,limit=1]"),
        ("magic", "iron", "5 magic"),
        ("fire", "iron", "5 in_fire"),
        ("fire_netherite", "netherite", "5 in_fire"),
        ("lava_netherite", "netherite", "9 lava"),
        ("anvil", "iron", "12 falling_anvil"),
        ("block", "iron", "8 falling_block"),
        ("fall", "iron", "8 fall"),
        ("freeze", "leather", "4 freeze"),
        ("explosion", "golden", "10 explosion"),
    ]
    for name, kind, line in cases:
        _well(ctx)
        for slot, piece in (("head", "helmet"), ("chest", "chestplate"), ("legs", "leggings"), ("feet", "boots")):
            ctx.ask(f"item replace entity {ME} armor.{slot} with {kind}_{piece}")
        _hit(ctx, name, line, random_push="by" not in line)
        ctx.record_check(f"{name}_worn", _worn(ctx))


def _armor_breaks(ctx: ScenarioContext) -> None:
    ctx.summon("husk", 3, 0, 0, "{NoAI:1b,Tags:[a]}")
    ctx.ask(f"item replace entity {ME} armor.head with leather_helmet[damage=54]")
    ctx.ask(f"item replace entity {ME} armor.feet with iron_boots[damage=190]")
    ctx.ask(f"item replace entity {ME} armor.chest with elytra")
    ctx.ask(f"item replace entity {ME} armor.legs with diamond_leggings[unbreakable={{}}]")
    _well(ctx)
    _hit(ctx, "hit", "16 mob_attack by @e[tag=a,limit=1]")
    ctx.record_check("worn", _worn(ctx))
    ctx.record_check("left", ["pass" in ctx.ask(f"execute if items entity {ME} armor.{s} *")[-1] for s in ("head", "chest", "legs", "feet")])


def _shield(ctx: ScenarioContext) -> None:
    ctx.summon("husk", 0, 0, 3, "{NoAI:1b,Tags:[front]}")
    ctx.summon("husk", 0, 0, -3, "{NoAI:1b,Tags:[back]}")
    ctx.summon("husk", 3, 0, 0, "{NoAI:1b,Tags:[side]}")
    ctx.summon("zombie_villager", 1, 0, 3, "{NoAI:1b,Tags:[axe],equipment:{mainhand:{id:iron_axe,count:1},head:{id:stone,count:1}}}")
    front = "by @e[tag=front,limit=1]"
    cases = [
        ("small", f"2.9 mob_attack {front}"),
        ("three", f"3 mob_attack {front}"),
        ("big", f"17.6 mob_attack {front}"),
        ("behind", "4 mob_attack by @e[tag=back,limit=1]"),
        ("side", "4 mob_attack by @e[tag=side,limit=1]"),
        ("magic", f"4 indirect_magic {front}"),
        ("arrow", f"4 arrow {front}"),
        ("sonic_boom", f"4 sonic_boom {front}"),
        ("no_place", "4 generic"),
        ("explosion", f"6 player_explosion {front}"),
        ("axe", "4 mob_attack by @e[tag=axe,limit=1]"),
    ]
    for name, line in cases:
        _well(ctx)
        ctx.ask(f"item replace entity {ME} weapon.offhand with shield")
        ctx.bot.send_use_item(1, 0.0, 0.0)
        ctx.ticks(10)
        _hit(ctx, name, line, random_push="by" not in line)
        shield = ctx.ask(f"data get entity {ME} equipment.offhand.components")
        ctx.record_check(f"{name}_shield", re.findall(r'damage"?: (\d+)', " ".join(shield)))
        ctx.bot.send_dig(0, 0, 0, 5, 0)


def _shield_then_hit(ctx: ScenarioContext) -> None:
    ctx.summon("husk", 0, 0, 3, "{NoAI:1b,Tags:[front]}")
    ctx.summon("husk", 0, 0, -3, "{NoAI:1b,Tags:[back]}")
    ctx.ask(f"item replace entity {ME} weapon.offhand with shield")
    ctx.bot.send_use_item(1, 0.0, 0.0)
    ctx.ticks(10)
    ctx.bot.events.clear()
    ctx.ask(f"damage {ME} 4 mob_attack by @e[tag=front,limit=1]")
    ctx.ask(f"damage {ME} 2 mob_attack by @e[tag=back,limit=1]")
    ctx.record_check("both", _told(ctx))
    ctx.ask(f"item replace entity {ME} weapon.offhand with shield[damage=334]")
    ctx.bot.send_dig(0, 0, 0, 5, 0)
    ctx.ticks(12)
    ctx.bot.send_use_item(1, 0.0, 0.0)
    ctx.ticks(10)
    _hit(ctx, "breaks", "6 mob_attack by @e[tag=front,limit=1]")
    ctx.record_check("gone", ctx.ask(f"execute if items entity {ME} weapon.offhand shield"))


def _totem(ctx: ScenarioContext) -> None:
    for name, slot, line in (
        ("main_hand", "weapon.mainhand", "100 generic"),
        ("off_hand", "weapon.offhand", "100 lava"),
        ("void", "weapon.offhand", "100 out_of_world"),
        ("kill", "weapon.offhand", "100 generic_kill"),
    ):
        _well(ctx)
        ctx.ask(f"clear {ME}")
        ctx.ask(f"item replace entity {ME} {slot} with totem_of_undying")
        ctx.ask(f"effect give {ME} speed 100 1 true")
        _hit(ctx, name, line, random_push=True)
        effects = ctx.ask(f"data get entity {ME} active_effects")
        ctx.record_check(f"{name}_effects", sorted(re.findall(r'id: "([a-z:_]+)"', " ".join(effects))))
        ctx.record_check(f"{name}_left", ctx.ask(f"execute if items entity {ME} {slot} totem_of_undying"))
        ctx.respawn_if_dead()
        ctx.ask(f"effect clear {ME}")


def _strength(ctx: ScenarioContext) -> None:
    ctx.summon("husk", 3, 0, 0, "{NoAI:1b,Tags:[a],PersistenceRequired:1b}")
    by = "by @e[tag=a,limit=1]"
    for name, setup, line in (
        ("easy", ["difficulty easy"], f"5 mob_attack {by}"),
        ("easy_weak", [], f"1 mob_attack {by}"),
        ("easy_unscaled", [], "5 generic"),
        ("hard", ["difficulty hard"], f"5 mob_attack {by}"),
        ("hard_explosion", [], "5 explosion"),
        ("hard_sting", [], "5 sting"),
        ("resistance", ["difficulty normal", f"effect give {ME} resistance 100 1 true"], f"5 mob_attack {by}"),
        ("resistance_sonic", [], f"5 sonic_boom {by}"),
        ("resistance_full", [f"effect give {ME} resistance 100 4 true"], f"5 mob_attack {by}"),
        ("absorption", [f"effect clear {ME}", f"effect give {ME} absorption 100 0 true"], f"3 mob_attack {by}"),
        ("absorption_through", [], f"3 mob_attack {by}"),
        ("fire_resistance", [f"effect clear {ME}", f"effect give {ME} fire_resistance 100 0 true"], "5 lava"),
        ("knockback_resistance", [f"effect clear {ME}", f"attribute {ME} knockback_resistance base set 0.5"], f"3 mob_attack {by}"),
        ("knockback_resistance_full", [f"attribute {ME} knockback_resistance base set 1"], f"3 mob_attack {by}"),
    ):
        for s in setup:
            ctx.ask(s)
        _well(ctx)
        _hit(ctx, name, line, random_push="by" not in line)
    ctx.ask(f"attribute {ME} knockback_resistance base reset")
    ctx.ask("difficulty normal")


def _protection(ctx: ScenarioContext) -> None:
    ctx.summon("husk", 3, 0, 0, "{NoAI:1b,Tags:[a]}")
    for name, ench, line in (
        ("protection", "protection:4", "10 generic"),
        ("fire", "fire_protection:4", "10 in_fire"),
        ("blast", "blast_protection:4", "10 explosion"),
        ("projectile", "projectile_protection:4", "10 arrow"),
        ("feather_falling", "feather_falling:4", "10 fall"),
        ("wrong_one", "fire_protection:4", "10 explosion"),
        ("too_much", "protection:20", "10 generic"),
        ("magic", "protection:4", "10 magic"),
        ("void", "protection:4", "10 out_of_world"),
    ):
        _well(ctx)
        for slot, piece in (("chest", "chestplate"), ("feet", "boots")):
            ctx.ask(f"item replace entity {ME} armor.{slot} with golden_{piece}[enchantments={{{ench}}}]")
        _hit(ctx, name, line, random_push=True)


def _mob_hit(ctx: ScenarioContext, check: str, kind: str, nbt: str, lines: list[str]) -> None:
    e = ctx.summon(kind, 0, 0, 3, "{NoAI:1b,Silent:0b,Tags:[t]" + (f",{nbt}" if nbt else "") + "}")
    ctx.ticks(3)
    ctx.bot.events.clear()
    for line in lines:
        ctx.ask(f"damage @e[tag=t,limit=1] {line}")
    told = _told(ctx, 0.3, whom=e)
    if not any(" by " in x or " at " in x for x in lines):
        told = [["motion", "any", t[2], round((t[1] ** 2 + t[3] ** 2) ** 0.5, 1)] if t[0] == "motion" and (t[1] or t[3]) else t for t in told]
    # Told once for the push and once for the hurt; now and then it is due for an update as well.
    told = [t for i, t in enumerate(told) if not (t[0] == "motion" and i > 1 and told[i - 2:i] == [t, t])]
    ctx.record_check(check, told)
    health = re.findall(r"([\d.]+)f", " ".join(ctx.ask("data get entity @e[tag=t,limit=1] Health")))
    ctx.record_check(f"{check}_health", health)
    ctx.ask("tag @e[tag=t] remove t")
    ctx.ask("kill @e[type=!player,tag=!a]")
    ctx.ticks(2)


def _mob_kinds(kinds: list[str]):
    def run(ctx: ScenarioContext) -> None:
        for k in kinds:
            _mob_hit(ctx, k, "cow", "", [f"3 {k}"])

    return run


def _mobs(ctx: ScenarioContext) -> None:
    ctx.ask("time set 18000")  # or the undead burn
    ctx.summon("husk", 3, 0, 3, "{NoAI:1b,Tags:[a]}")
    by = "by @e[tag=a,limit=1]"
    for check, kind, nbt, lines in [
        ("cow", "cow", "", [f"3 mob_attack {by}"]),
        ("cow_by_me", "cow", "", [f"3 player_attack by {ME}"]),
        ("cow_deadly", "cow", "", [f"30 mob_attack {by}"]),
        ("cow_twice", "cow", "", [f"3 mob_attack {by}", f"5 mob_attack {by}"]),
        ("cow_weaker", "cow", "", [f"5 mob_attack {by}", f"3 mob_attack {by}"]),
        ("cow_at", "cow", "", ["3 generic at 163 120 3"]),
        ("chicken_fall", "chicken", "", ["3 fall"]),
        ("cat_fall", "cat", "", ["3 fall"]),
        ("golem", "iron_golem", "", [f"3 mob_attack {by}"]),
        ("witch_magic", "witch", "", [f"10 indirect_magic {by}"]),
        ("witch_plain", "witch", "", [f"10 mob_attack {by}"]),
        ("strider_freeze", "strider", "", ["2 freeze"]),
        ("blaze_fire", "blaze", "", ["2 in_fire"]),
        ("blaze_freeze", "blaze", "", ["2 freeze"]),
        ("zombie_armored", "zombie", 'equipment:{chest:{id:diamond_chestplate,count:1},head:{id:iron_helmet,count:1}}', [f"10 mob_attack {by}"]),
        ("zombie_anvil", "zombie", 'equipment:{head:{id:iron_helmet,count:1}}', ["8 falling_anvil"]),
        ("zombie_protected", "zombie", 'equipment:{chest:{id:leather_chestplate,count:1,components:{enchantments:{protection:4}}}}', [f"10 mob_attack {by}"]),
        ("skeleton_drown", "skeleton", "", ["2 drown"]),
        ("wolf_armor", "wolf", 'equipment:{body:{id:wolf_armor,count:1}}', [f"5 mob_attack {by}"]),
        ("horse_armor", "horse", 'equipment:{body:{id:diamond_horse_armor,count:1}}', [f"10 mob_attack {by}"]),
        ("creeper_blast", "creeper", "", ["3 explosion"]),
        ("snow_golem", "snow_golem", "", [f"2 mob_attack {by}"]),
        ("shulker", "shulker", "", [f"5 mob_attack {by}"]),
        ("wither", "wither", "", [f"5 mob_attack {by}"]),
        ("wither_wither", "wither", "", ["5 wither"]),
        ("bat", "bat", "", [f"1 mob_attack {by}"]),
        ("bee", "bee", "", [f"1 mob_attack {by}"]),
        ("vex", "vex", "", [f"1 mob_attack {by}"]),
        ("villager", "villager", "", [f"3 mob_attack {by}"]),
        ("resistant", "cow", 'active_effects:[{id:"resistance",amplifier:1,duration:1000}]', [f"5 mob_attack {by}"]),
        ("absorbing", "cow", "AbsorptionAmount:4f", [f"5 mob_attack {by}"]),
        ("invulnerable", "cow", "Invulnerable:1b", [f"5 mob_attack {by}"]),
        ("invulnerable_void", "cow", "Invulnerable:1b", ["5 out_of_world"]),
        ("ravager", "ravager", "", [f"5 mob_attack {by}"]),
        ("dolphin", "dolphin", "", [f"2 mob_attack {by}"]),
        ("turtle", "turtle", "", [f"2 thorns {by}"]),
        ("thorned", "cow", "", [f"2 thorns {by}"]),
        ("berries", "cow", "", ["2 sweet_berry_bush"]),
        ("fox_berries", "fox", "", ["2 sweet_berry_bush"]),
        ("slime", "slime", "Size:2", [f"3 mob_attack {by}"]),
    ]:
        _mob_hit(ctx, check, kind, nbt, lines)


def _seen_by_others(ctx: ScenarioContext) -> None:
    ctx.summon("husk", 0, 0, 3, "{NoAI:1b,Tags:[a]}")
    ctx.ask(f"tp {ctx.bot2.username} {ctx.ox + 3.5} {ctx.oy} {ctx.oz + 0.5} 90 0")
    by = "by @e[tag=a,limit=1]"
    for name, held, line in (
        ("hit", "air", f"3 mob_attack {by}"),
        ("fire", "air", f"3 in_fire {by}"),
        ("drown", "air", f"3 drown {by}"),
        ("berries", "air", f"3 sweet_berry_bush {by}"),
        ("freeze", "air", f"3 freeze {by}"),
        ("thorns", "air", f"3 thorns {by}"),
        ("shield", "shield", f"3 mob_attack {by}"),
        ("shield_breaks", "shield[damage=335]", f"9 mob_attack {by}"),
        ("totem", "totem_of_undying", f"100 mob_attack {by}"),
        ("deadly", "air", f"100 mob_attack {by}"),
    ):
        _well(ctx)
        ctx.ask(f"item replace entity {ME} weapon.offhand with {held}")
        if "shield" in held:
            ctx.bot.send_use_item(1, 0.0, 0.0)
        ctx.ticks(10)
        ctx.bot2.drain(0.05)
        ctx.bot2.events.clear()
        ctx.bot.events.clear()
        ctx.ask(f"damage {ME} {line}")
        ctx.record_check(f"{name}_self", _told(ctx))
        ctx.record_check(f"{name}_other", _told(ctx, 0.05, ctx.bot2))
        ctx.bot.send_dig(0, 0, 0, 5, 0)


def _rule(name: str, kinds: list[str], cause: str = ""):
    def run(ctx: ScenarioContext) -> None:
        ctx.summon("cow", 4, 0, 4, "{NoAI:1b,Tags:[a]}")
        for on in ("true", "false"):
            ctx.ask(f"gamerule {name} {on}")
            for k in kinds:
                _well(ctx)
                ctx.record_check(f"{k}_{on}_says", ctx.ask(f"damage {ME} 0.5 {k}"))
                _well(ctx)
                _hit(ctx, f"{k}_{on}", f"3 {k}", random_push=True)
            ctx.record_check(f"cow_{on}", ctx.ask(f"damage @e[tag=a,limit=1] 1 {kinds[0]}"))
            if cause:
                _well(ctx)
                ctx.record_check(f"{cause}_{on}", _suffers(ctx, cause))

    return run


def _suffers(ctx: ScenarioContext, cause: str) -> bool:
    """Whether the real thing hurts, however often it gets to within the time."""
    x, y, z = ctx.ox + 0.5, float(ctx.oy), ctx.oz + 0.5
    if cause == "falls":
        ctx.ask(f"tp {ME} {x} {y + 10} {z} 0 0")
        at, speed = y + 10, 0.0
        while at > y:
            speed = (speed - 0.08) * 0.98
            at = max(y, at + speed)
            ctx.bot.send_move(x, at, z, 0.0, 0.0, at <= y)
            ctx.bot.drain(0.05)
        ctx.ticks(5)
    else:
        block, ticks = {"burns": ("fire", 30), "freezes": ("powder_snow", 220)}[cause]
        ctx.setblock(0, 0, 0, block)
        ctx.ticks(ticks)
        ctx.setblock(0, 0, 0, "air")
    return ctx.bot.health < 20.0


def get_scenarios() -> list[Scenario]:
    def make(name: str, run, **kw) -> Scenario:
        rules = {"naturalRegeneration": "false", "doMobLoot": "false", "showDeathMessages": "false"}
        return Scenario(id=f"hurt_{name}", category="hurting", description=f"Hurt: {name.replace('_', ' ')}", run_fn=run, use_tick_freeze=False, gamerules=rules, **kw)

    return [
        make("kinds_a", _kinds(KINDS[:25]), meta={"kinds": json.dumps(KINDS[:25])}),
        make("kinds_b", _kinds(KINDS[25:]), meta={"kinds": json.dumps(KINDS[25:])}),
        make("mob_kinds_a", _mob_kinds(KINDS[:25]), meta={"kinds": json.dumps(KINDS[:25])}),
        make("mob_kinds_b", _mob_kinds(KINDS[25:]), meta={"kinds": json.dumps(KINDS[25:])}),
        make("mobs", _mobs),
        make("from_somewhere", _from_somewhere),
        make("again_and_again", _again_and_again),
        make("armor", _armor),
        make("armor_breaks", _armor_breaks),
        make("shield", _shield),
        make("shield_then_hit", _shield_then_hit),
        make("seen_by_others", _seen_by_others, needs_second_bot=True),
        make("totem", _totem),
        make("strength", _strength),
        make("protection", _protection),
        make("rule_drowning", _rule("drowningDamage", ["drown", "generic", "in_wall"])),
        make("rule_fall", _rule("fallDamage", ["fall", "ender_pearl", "stalagmite", "fly_into_wall"], "falls"), meta={"cause": "falls"}),
        make("rule_fire", _rule("fireDamage", ["in_fire", "on_fire", "lava", "hot_floor", "campfire", "fireball", "lightning_bolt"], "burns"), meta={"cause": "burns"}),
        make("rule_freeze", _rule("freezeDamage", ["freeze", "magic"], "freezes"), meta={"cause": "freezes"}),
    ]
