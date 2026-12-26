"""What clients are told: the packets behind an action, for the acting player (B) and one watching (A)."""

from __future__ import annotations

from typing import Any, Callable

from harness.dsl import DEFAULT_GAMERULES, Scenario, ScenarioContext
from harness.packet_view import View

from .entities import awake

SWING, ABILITIES, INFO = 0x3C, 0x27, 0x0D
Act = Callable[[ScenarioContext], Any]
Step = tuple[str, Act, int]


TOUCHED = (
    "block_break_speed", "burning_time", "explosion_knockback_resistance", "fall_damage_multiplier", "gravity", "jump_strength", "luck",
    "max_absorption", "mining_efficiency", "movement_efficiency", "oxygen_bonus", "safe_fall_distance", "scale", "sneaking_speed", "step_height",
    "submerged_mining_speed", "sweeping_damage_ratio", "water_movement_efficiency",
)


def _run(ctx: ScenarioContext, steps: list[Step]) -> None:
    a, b = ctx.bot, ctx.bot2
    awake(ctx)
    ctx.ask("worldborder center 0 0")
    names = {a.entity_id: "A", b.entity_id: "B"}
    va, vb = View(a, names), View(b, names)
    ctx.ask(f"tp {b.username} {ctx.ox + 3.5} {ctx.oy} {ctx.oz + 3.5} 0 0")
    b.drain(0.1)
    b.send_move(ctx.ox + 3.5, ctx.oy, ctx.oz + 3.5, 0.0, 0.0, True)
    # What an earlier session did to this player lasts: the selected slot and which attributes were ever touched.
    b.send_set_held_slot(0)
    for slot, item in (("weapon.mainhand", "iron_sword"), ("armor.head", "netherite_helmet")):
        ctx.ask(f"item replace entity {b.username} {slot} with {item}")
    for attr in TOUCHED:
        ctx.ask(f"attribute {b.username} {attr} modifier add oracle:touch 0 add_value")
        ctx.ask(f"attribute {b.username} {attr} modifier remove oracle:touch")
    ctx.step_ticks(3)
    ctx.ask(f"clear {b.username}")
    ctx.step_ticks(6)
    b.drain(0.1)
    va.take(), vb.take()
    for v in (va, vb):
        v.center = (ctx.ox, ctx.oy, ctx.oz)
        v.assume("A", (ctx.ox + 0.5, ctx.oy, ctx.oz + 0.5))
        v.assume("B", (ctx.ox + 3.5, ctx.oy, ctx.oz + 3.5))
    for name, act, ticks in steps:
        act(ctx)
        b.drain(0.02)
        for _ in range(ticks):
            ctx.step_ticks(1)
        b.drain(0.06)
        seen, own = va.take({"A", "B"}), vb.take({"A", "B"})
        for v in (seen, own):
            # Players move themselves; what the server makes of their speed depends on when it looks.
            v.pop("motion", None)
            # The order between packets of one tick carries no meaning for these actions.
            v["events"] = sorted(v.get("events", []), key=str)
        ctx.record_check(name, {"watcher": seen, "self": own})


def _cmd(line: str) -> Act:
    def act(ctx: ScenarioContext) -> None:
        ctx.cmd(line.replace("@B", ctx.bot2.username).replace("@at", f"{ctx.ox + 3.5} {ctx.oy + (4 if 'arrow' in line else 0)} {ctx.oz + 3.5}"))

    return act


def _move(dx: float, dy: float, dz: float, yaw: float, pitch: float, ground: bool = True) -> Act:
    return lambda ctx: ctx.bot2.send_move(ctx.ox + 3.5 + dx, ctx.oy + dy, ctx.oz + 3.5 + dz, yaw, pitch, ground)


def _send(pid: int, *body: int) -> Act:
    return lambda ctx: ctx.bot2._send_packet(pid, bytes(body))


def _bot(method: str, *args: Any) -> Act:
    return lambda ctx: getattr(ctx.bot2, method)(*args)


# language, view distance 4, full chat, colours, all skin layers but the hat, left hand, no filter, listed
OPTIONS = [5, *b"en_us", 4, 0, 1, 0x3F, 0, 0, 1, 0]

SESSIONS: dict[str, list[Step]] = {
    "movement": [
        ("walk", _move(0.5, 0, 0, 45, 10), 4),
        ("turn", _move(0.5, 0, 0, 90, 20), 4),
        ("jump", _move(0.5, 0.42, 0, 90, 20, False), 4),
        ("land", _move(0.5, 0, 0, 90, 20), 4),
        ("far", _move(4.0, 0, 3.0, 90, 20), 4),
        ("rest", _move(4.0, 0, 3.0, 90, 20), 4),
        ("teleport", _cmd("tp @B ~6 ~ ~ 10 20"), 4),
    ],
    "poses": [
        ("sneak", _bot("send_player_input", 0x20), 3),
        ("stand", _bot("send_player_input", 0), 3),
        ("sprint", _bot("send_player_command", 1), 3),
        ("stop_sprint", _bot("send_player_command", 2), 3),
        ("swing", _send(SWING, 0), 8),
        ("swing_off_hand", _send(SWING, 1), 4),
        ("client_options", _send(INFO, *OPTIONS), 3),
    ],
    "equipment": [
        ("main_hand", _cmd("item replace entity @B weapon.mainhand with iron_sword"), 3),
        ("helmet", _cmd("item replace entity @B armor.head with diamond_helmet"), 3),
        ("boots", _cmd("item replace entity @B armor.feet with netherite_boots"), 3),
        ("off_hand", _cmd("item replace entity @B weapon.offhand with shield"), 3),
        ("raise_shield", _bot("send_use_item", 1), 7),
        ("lower_shield", _bot("send_dig", 0, 0, 0, 5, 0), 3),
        ("swap_hands", _bot("send_dig", 0, 0, 0, 6, 0), 3),
        ("other_slot", _bot("send_set_held_slot", 3), 3),
        ("enchanted", _cmd("item replace entity @B weapon.mainhand with diamond_pickaxe[enchantments={efficiency:3}]"), 3),
        ("clear", _cmd("clear @B"), 3),
    ],
    "effects": [
        ("speed", _cmd("effect give @B speed infinite 1"), 3),
        ("weaker_but_longer", _cmd("effect give @B speed infinite 0"), 3),
        ("stronger", _cmd("effect give @B speed infinite 2"), 3),
        ("hidden_particles", _cmd("effect give @B strength infinite 0 true"), 3),
        ("clear", _cmd("effect clear @B"), 3),
        ("glowing", _cmd("effect give @B glowing infinite 0 true"), 3),
        ("invisible", _cmd("effect give @B invisibility infinite 0 true"), 3),
        ("absorption", _cmd("effect give @B absorption infinite 1"), 3),
        ("health_boost", _cmd("effect give @B health_boost infinite 1"), 3),
        ("clear_all", _cmd("effect clear @B"), 3),
    ],
    "gamemode": [
        ("creative", _cmd("gamemode creative @B"), 3),
        ("fly", _send(ABILITIES, 2), 3),
        ("spectator", _cmd("gamemode spectator @B"), 3),
        ("adventure", _cmd("gamemode adventure @B"), 3),
        ("survival", _cmd("gamemode survival @B"), 3),
        ("reduced_debug", _cmd("gamerule reducedDebugInfo true"), 2),
        ("reduced_debug_off", _cmd("gamerule reducedDebugInfo false"), 2),
        ("limited_crafting", _cmd("gamerule doLimitedCrafting true"), 2),
        ("limited_crafting_off", _cmd("gamerule doLimitedCrafting false"), 2),
        ("immediate_respawn", _cmd("gamerule doImmediateRespawn true"), 2),
        ("immediate_respawn_off", _cmd("gamerule doImmediateRespawn false"), 2),
    ],
    "damage": [
        ("cactus", _cmd("damage @B 3 cactus"), 3),
        ("generic", _cmd("damage @B 2 generic"), 12),
        ("scale", _cmd("attribute @B scale base set 2"), 3),
        ("scale_reset", _cmd("attribute @B scale base reset"), 3),
        ("max_health", _cmd("attribute @B max_health base set 30"), 3),
        ("xp", _cmd("xp add @B 100 points"), 3),
        ("levels", _cmd("xp add @B 2 levels"), 3),
        ("kill", _cmd("kill @B"), 3),
        ("respawn", _bot("send_client_command", 0), 6),
    ],
}

def _place(what: str, *at: float, to: tuple[int, int, int] | None = None) -> Act:
    def act(ctx: ScenarioContext) -> None:
        x, y, z = ctx.abs_pos(*at)
        ctx.ask(f"setblock {x} {y} {z} {what}" if to is None else f"fill {x} {y} {z} " + " ".join(map(str, ctx.abs_pos(*to))) + f" {what}")

    return act


def _both(*acts: Act) -> Act:
    def act(ctx: ScenarioContext) -> None:
        for a in acts:
            a(ctx)

    return act


SESSIONS.update(
    {
        "tight": [
            ("low", _both(_place("stone", 4, 1, 3), _bot("send_player_input", 0x20), _move(0.9, 0, 0, 0, 0)), 3),
            ("released", _bot("send_player_input", 0), 3),
            ("lower", _both(_place("stone_slab[type=top]", 4, 1, 3), _place("stone_slab[type=top]", 4, 0, 3)), 3),
            ("free", _place("air", 4, 0, 3, to=(4, 1, 3)), 3),
            ("slab", _both(_place("stone_slab[type=top]", 4, 1, 3), _move(0.9, 0, 0, 0, 0)), 3),
            ("open", _place("air", 4, 1, 3), 3),
        ],
        "swimming": [
            # Air is counted in real time
            ("pool", _both(_cmd("effect give @B water_breathing infinite 0 true"), _place("glass", 2, 0, 2, to=(6, 3, 6)), _place("water", 3, 0, 3, to=(5, 2, 5))), 3),
            ("sprints", _bot("send_player_command", 1), 3),
            ("up", _move(0, 1.9, 0, 0, 0, False), 3),
            ("sneaks", _bot("send_player_input", 0x20), 3),
            ("stops", _both(_bot("send_player_input", 0), _bot("send_player_command", 2)), 3),
            ("dry", _both(_bot("send_player_command", 1), _place("air", 3, 0, 3, to=(5, 2, 5))), 3),
            ("slow", _bot("send_player_command", 2), 3),
        ],
        "gliding": [
            ("elytra", _cmd("item replace entity @B armor.chest with elytra"), 3),
            ("jumps", _move(0, 3.0, 0, 0, 0, False), 2),
            ("glides", _bot("send_player_command", 6), 2),
            ("sneaks", _bot("send_player_input", 0x20), 2),
            ("lands", _both(_bot("send_player_input", 0), _move(0, 0, 0, 0, 0, True)), 3),
        ],
        "riptide": [
            ("trident", _both(_place("water", 3, 0, 3), _cmd("item replace entity @B weapon.mainhand with trident[enchantments={riptide:2}]")), 3),
            ("draws", _bot("send_use_item", 0), 12),
            ("spins", _bot("send_dig", 0, 0, 0, 5, 0), 3),
            ("on", _move(0, 2.0, 0, 0, 0, False), 10),
            ("over", _move(0, 0, 0, 0, 0, True), 10),
        ],
        "stuck": [
            ("arrow", _cmd("summon arrow @at {Motion:[0d,-1d,0d],damage:0.1d}"), 4),
        ],
        "souls": [
            ("soil", _both(_place("soul_soil", 0, -1, 0, to=(6, -1, 6)), _cmd("item replace entity @B armor.feet with iron_boots[enchantments={soul_speed:1}]")), 3),
            ("walks", _move(0, 0, 1.0, 0, 0), 2),
            ("bare", _cmd("clear @B"), 3),
            ("stone", _place("stone", 0, -1, 0, to=(6, -1, 6)), 2),
        ],
        "horse": [
            ("horse", _cmd("summon horse @at {Tame:1b,NoAI:1b,Tags:[h],equipment:{saddle:{id:saddle}},variant:'minecraft:white'}"), 3),
            ("mounts", _cmd("ride @B mount @e[tag=h,limit=1]"), 3),
            ("weak", _bot("send_player_command", 3, 0), 3),
            ("jumps", _bot("send_player_command", 3, 50), 3),
            ("stops", _bot("send_player_command", 4), 3),
            ("down", _cmd("ride @B dismount"), 3),
        ],
        "camel": [
            ("camel", _cmd("summon camel @at {NoAI:1b,Tags:[h],equipment:{saddle:{id:saddle}}}"), 60),
            ("mounts", _cmd("ride @B mount @e[tag=h,limit=1]"), 3),
            ("dashes", _bot("send_player_command", 3, 50), 3),
            ("lands", _bot("send_player_command", 4), 3),
            ("again", _bot("send_player_command", 3, 50), 3),
            ("ready", _bot("send_player_command", 4), 50),
            ("down", _cmd("ride @B dismount"), 3),
        ],
    }
)

DEATHS = """fall cactus lava drown starve in_wall magic wither out_of_world on_fire in_fire lightning_bolt fly_into_wall
stalagmite falling_anvil falling_block freeze generic generic_kill hot_floor cramming dragon_breath sweet_berry_bush campfire
outside_border dry_out mace_smash ender_pearl falling_stalactite""".split()
BY_ENTITY = """mob_attack arrow trident fireball explosion player_explosion indirect_magic thorns sonic_boom sting
wither_skull mob_projectile thrown cactus fall spit wind_charge bad_respawn_point unattributed_fireball""".split()


def _deaths(name: str, kinds: list[str], by: str) -> Scenario:
    def run(ctx: ScenarioContext) -> None:
        ctx.ask(f"summon zombie {ctx.ox + 5.5} {ctx.oy} {ctx.oz + 5.5} {{NoAI:1b,Silent:1b,Tags:[z],CustomName:Bob}}")
        ctx.ask(f"summon skeleton {ctx.ox + 5.5} {ctx.oy} {ctx.oz + 3.5} {{NoAI:1b,Silent:1b,Tags:[s]}}")
        ctx.step_ticks(4)
        me = ctx.bot.username
        # Respawn here, so that the attackers stay loaded.
        ctx.ask(f"spawnpoint {me} {ctx.ox} {ctx.oy} {ctx.oz}")
        for kind in kinds:
            # A client that has only just respawned is sometimes told that it cannot chat yet.
            ctx.record_check(kind, [x for x in ctx.ask(f"damage {me} 1000 {kind}{by}") if "chat.disabled" not in x])
            ctx.bot.send_client_command(0)
            ctx.step_ticks(3)
            ctx.ask(f"tp {me} {ctx.ox + 0.5} {ctx.oy} {ctx.oz + 0.5}")
            ctx.step_ticks(1)

    return Scenario(id=f"death_messages_{name}", category="client_view", description="Death messages", run_fn=run)


def _make(name: str, steps: list[Step]) -> Scenario:
    def run(ctx: ScenarioContext) -> None:
        _run(ctx, steps)

    return Scenario(
        id=f"client_view_{name}",
        category="client_view",
        description=f"Packets of {name}",
        run_fn=run,
        needs_second_bot=True,
        # Players go on ticking while the world is frozen.
        gamerules={**DEFAULT_GAMERULES, "naturalRegeneration": "false", "keepInventory": "true", "spawnRadius": "0"},
    )


def get_scenarios() -> list[Scenario]:
    out = [_make(k, v) for k, v in SESSIONS.items()]
    out.append(_deaths("environment", DEATHS, ""))
    out.append(_deaths("by_named_mob", BY_ENTITY, " by @e[tag=z,limit=1]"))
    out.append(_deaths("by_shooter", BY_ENTITY, " by @e[tag=s,limit=1] from @e[tag=z,limit=1]"))
    return out

