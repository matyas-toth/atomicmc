"""What mobs are born with: looks by biome, babies, equipment, sizes and attributes. Everything here is
drawn at random, so shares of many are compared, within what chance allows."""

from __future__ import annotations

import re

from harness.dsl import Scenario, ScenarioContext

N = 160
LATE = 1_600_000  # local difficulty grows with the age of the world

# kind: (biome, what is counted among the many)
LOOKS: list[tuple[str, str, dict[str, str]]] = [
    *(
        (k, b, {v: f'{{variant:"minecraft:{v}"}}' for v in ("cold", "temperate", "warm")})
        for k in ("cow", "pig", "chicken", "frog")
        for b in ("plains", "snowy_plains", "desert")
    ),
    *(
        ("wolf", b, {v: f'{{variant:"minecraft:{v}"}}' for v in ("pale", "ashen", "black", "chestnut", "woods", "rusty", "spotted", "striped", "snowy")})
        for b in ("taiga", "snowy_taiga", "old_growth_pine_taiga", "old_growth_spruce_taiga", "forest", "sparse_jungle", "savanna_plateau", "wooded_badlands", "grove")
    ),
    *(
        ("sheep", b, {str(c): f"{{Color:{c}b}}" for c in (0, 6, 7, 8, 12, 15)})
        for b in ("plains", "snowy_plains", "desert")
    ),
    *(
        ("rabbit", b, {str(c): f"{{RabbitType:{c}}}" for c in range(6)})
        for b in ("plains", "snowy_plains", "desert")
    ),
    *(("fox", b, {t: f'{{Type:"{t}"}}' for t in ("red", "snow")}) for b in ("taiga", "snowy_taiga")),
    *(
        ("villager", b, {t: f'{{VillagerData:{{type:"minecraft:{t}"}}}}' for t in ("plains", "desert", "jungle", "savanna", "snow", "swamp", "taiga")})
        for b in ("plains", "desert", "jungle", "savanna", "snowy_plains", "swamp", "taiga")
    ),
]
SHARES: dict[str, dict[str, str]] = {
    "zombie": {
        "baby": "{IsBaby:1b}", "left_handed": "{LeftHanded:1b}", "picks_up": "{CanPickUpLoot:1b}", "breaks_doors": "{CanBreakDoors:1b}",
        "helmet": "{equipment:{head:{}}}", "boots": "{equipment:{feet:{}}}", "armed": "{equipment:{mainhand:{}}}", "enchanted": '{equipment:{head:{components:{"minecraft:enchantments":{}}}}}',
        "leather": '{equipment:{head:{id:"minecraft:leather_helmet"}}}', "golden": '{equipment:{head:{id:"minecraft:golden_helmet"}}}',
        "leader": '{attributes:[{id:"minecraft:max_health",modifiers:[{id:"minecraft:leader_zombie_bonus"}]}]}',
        "sees_far": '{attributes:[{id:"minecraft:follow_range",modifiers:[{id:"minecraft:zombie_random_spawn_bonus"}]}]}',
        "bonus": '{attributes:[{id:"minecraft:follow_range",modifiers:[{id:"minecraft:random_spawn_bonus"}]}]}',
        "stands": '{attributes:[{id:"minecraft:knockback_resistance",modifiers:[{id:"minecraft:random_spawn_bonus"}]}]}',
    },
    "zombie_villager": {"baby": "{IsBaby:1b}", "none": '{VillagerData:{profession:"minecraft:none"}}', "nitwit": '{VillagerData:{profession:"minecraft:nitwit"}}', "farmer": '{VillagerData:{profession:"minecraft:farmer"}}'},
    "drowned": {"baby": "{IsBaby:1b}", "trident": '{equipment:{mainhand:{id:"minecraft:trident"}}}', "rod": '{equipment:{mainhand:{id:"minecraft:fishing_rod"}}}', "shell": '{equipment:{offhand:{id:"minecraft:nautilus_shell"}}}', "helmet": "{equipment:{head:{}}}"},
    "husk": {"baby": "{IsBaby:1b}", "helmet": "{equipment:{head:{}}}"},
    "zombified_piglin": {"baby": "{IsBaby:1b}", "sword": '{equipment:{mainhand:{id:"minecraft:golden_sword"}}}', "enchanted": '{equipment:{mainhand:{components:{"minecraft:enchantments":{}}}}}', "helmet": "{equipment:{head:{}}}"},
    "skeleton": {"bow": '{equipment:{mainhand:{id:"minecraft:bow"}}}', "enchanted": '{equipment:{mainhand:{components:{"minecraft:enchantments":{}}}}}', "helmet": "{equipment:{head:{}}}", "picks_up": "{CanPickUpLoot:1b}", "left_handed": "{LeftHanded:1b}"},
    "wither_skeleton": {"sword": '{equipment:{mainhand:{id:"minecraft:stone_sword"}}}', "helmet": "{equipment:{head:{}}}", "picks_up": "{CanPickUpLoot:1b}"},
    "piglin": {"baby": "{IsBaby:1b}", "crossbow": '{equipment:{mainhand:{id:"minecraft:crossbow"}}}', "sword": '{equipment:{mainhand:{id:"minecraft:golden_sword"}}}', "helmet": "{equipment:{head:{}}}", "boots": "{equipment:{feet:{}}}"},
    "piglin_brute": {"axe": '{equipment:{mainhand:{id:"minecraft:golden_axe"}}}', "helmet": "{equipment:{head:{}}}"},
    "hoglin": {"baby": "{Age:-24000}"},
    "zoglin": {"baby": "{IsBaby:1b}"},
    "pillager": {"crossbow": '{equipment:{mainhand:{id:"minecraft:crossbow"}}}', "leader": "{PatrolLeader:1b}", "banner": '{equipment:{head:{id:"minecraft:white_banner"}}}', "joins": "{CanJoinRaid:1b}"},
    "vindicator": {"axe": '{equipment:{mainhand:{id:"minecraft:iron_axe"}}}', "leader": "{PatrolLeader:1b}", "enchanted": '{equipment:{mainhand:{components:{"minecraft:enchantments":{}}}}}'},
    "evoker": {"leader": "{PatrolLeader:1b}", "joins": "{CanJoinRaid:1b}"},
    "witch": {"leader": "{PatrolLeader:1b}", "joins": "{CanJoinRaid:1b}"},
    "vex": {"sword": '{equipment:{mainhand:{id:"minecraft:iron_sword"}}}', "chance": "{drop_chances:{mainhand:0f}}"},
    "slime": {"1": "{Size:0}", "2": "{Size:1}", "4": "{Size:3}"},
    "magma_cube": {"1": "{Size:0}", "2": "{Size:1}", "4": "{Size:3}"},
    "horse": {**{f"color_{c}": f"{{Variant:{c}}}" for c in (0, 3, 256, 1030)}, "baby": "{Age:-24000}", "speed": '{attributes:[{id:"minecraft:movement_speed"}]}', "jump": '{attributes:[{id:"minecraft:jump_strength"}]}'},
    "llama": {**{f"color_{c}": f"{{Variant:{c}}}" for c in range(4)}, **{f"strength_{c}": f"{{Strength:{c}}}" for c in range(1, 6)}},
    "axolotl": {str(c): f"{{Variant:{c}}}" for c in range(5)},
    "parrot": {str(c): f"{{Variant:{c}}}" for c in range(5)},
    "panda": {**{f"main_{c}": f'{{MainGene:"{c}"}}' for c in ("normal", "lazy", "worried", "playful", "brown", "weak", "aggressive")}, "hidden_weak": '{HiddenGene:"weak"}'},
    "goat": {"screams": "{IsScreamingGoat:1b}", "both_horns": "{HasLeftHorn:1b,HasRightHorn:1b}"},
    "salmon": {t: f'{{type:"{t}"}}' for t in ("small", "medium", "large")},
    "cat": {t: f'{{variant:"minecraft:{t}"}}' for t in ("all_black", "black", "british_shorthair", "calico", "jellie", "persian", "ragdoll", "red", "siamese", "tabby", "white")},
    "strider": {"saddled": "{equipment:{saddle:{}}}", "baby": "{Age:-24000}"},
    "tropical_fish": {"clownfish": "{Variant:65536}", "striped": "{Variant:117506305}"},
    "phantom": {"small": "{size:0}"},
    "ocelot": {"baby": "{Age:-24000}"},
    "fox": {"holds": "{equipment:{mainhand:{}}}"},
}


def _count(ctx: ScenarioContext, kind: str, nbt: str) -> int:
    line = " ".join(ctx.ask(f"execute if entity @e[type={kind},distance=..40,nbt={nbt}]"))
    m = re.search(r"pass_count\((\d+)\)", line)
    return int(m.group(1)) if m else 0


def _summon(ctx: ScenarioContext, kind: str, n: int) -> None:
    ctx.ask("kill @e[type=!player]")
    ctx.ask("tick step 1")
    ctx.bot.drain(0.1)
    x, y, z = ctx.abs_pos(3, 0, 3)
    for i in range(n):
        ctx.bot.send_command(f"summon {kind} {x} {y} {z}")
        if i % 20 == 19:
            ctx.ask("time query gametime")


def _share(ctx: ScenarioContext, check: str, got: int, n: int) -> None:
    p = got / n
    # Both sides are drawn: four times the spread of their difference.
    eps = 0.02 + 4 * (2 * max(p * (1 - p), 1.5 / n) / n) ** 0.5
    ctx.record_check(check, round(p, 4), kind="tolerance", eps=round(eps, 4))


def _looks(rows: list[tuple[str, str, dict[str, str]]]):
    def run(ctx: ScenarioContext) -> None:
        for kind, biome, what in rows:
            x, y, z = ctx.abs_pos(-4, -4, -4)
            ctx.ask(f"fillbiome {x} {y} {z} {x + 12} {y + 12} {z + 12} {biome}")
            _summon(ctx, kind, 60)
            for name, nbt in what.items():
                _share(ctx, f"{kind}_{biome}_{name}", _count(ctx, kind, nbt), 60)
        ctx.ask("kill @e[type=!player]")

    return run


def _shares(kinds: list[str]):
    def run(ctx: ScenarioContext) -> None:
        ctx.ask("difficulty hard")
        ctx.ask(f"time set {LATE}")
        for kind in kinds:
            _summon(ctx, kind, N)
            for name, nbt in SHARES[kind].items():
                _share(ctx, f"{kind}_{name}", _count(ctx, kind, nbt), N)
        ctx.ask("kill @e[type=!player]")
        ctx.ask("difficulty normal")
        ctx.ask("time set 6000")

    return run


def _early(ctx: ScenarioContext) -> None:
    """A young world is easy: nobody wears anything yet."""
    for kind in ("zombie", "skeleton"):
        _summon(ctx, kind, N)
        for name in ("helmet", "picks_up"):
            _share(ctx, f"{kind}_{name}", _count(ctx, kind, SHARES[kind][name]), N)
    ctx.ask("kill @e[type=!player]")


def _riders(ctx: ScenarioContext) -> None:
    for kind, rider, n in (("spider", "skeleton", 600), ("strider", "zombified_piglin", 300), ("strider", "strider", 300)):
        _summon(ctx, kind, n)
        ctx.ask(f"execute as @e[type={rider},distance=..40] on vehicle run tag @s add ridden")
        _share(ctx, f"{rider}_on_{kind}", _count(ctx, kind, "{Tags:[ridden]}"), n)
    ctx.ask("kill @e[type=!player]")


def get_scenarios() -> list[Scenario]:
    def make(name: str, run, **kw) -> Scenario:
        return Scenario(id=f"birth_{name}", category="births", description=f"Born: {name.replace('_', ' ')}", run_fn=run, gamerules={"doMobLoot": "false", "doMobSpawning": "false"}, **kw)

    kinds = list(SHARES)
    out = [make("early", _early), make("riders", _riders)]
    for i in range(0, len(LOOKS), 9):
        rows = LOOKS[i:i + 9]
        out.append(make(f"looks_{i // 9}", _looks(rows), meta={"rows": [f"{k} {b} {' '.join(w)}" for k, b, w in rows]}))
    for i in range(0, len(kinds), 7):
        some = kinds[i:i + 7]
        out.append(make(f"shares_{i // 7}", _shares(some), meta={"kinds": [f"{k} {' '.join(SHARES[k])}" for k in some]}))
    return out
