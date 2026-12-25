"""Entities seen from both sides: what a client is told about each kind (spawn, data, attributes, equipment), what
`/data get entity` says, and what happens when a player uses something on one."""

from __future__ import annotations

import re
from typing import Any

from harness.dsl import DEFAULT_GAMERULES, Scenario, ScenarioContext
from harness.packet_view import View
from harness.registries import get_catalog

# Bookkeeping of the server software for its plugin API, not part of the game.
SERVER_KEYS = re.compile(r"^(Bukkit\.|Paper\.|Spigot\.|WorldUUID)")
# Holder ids of the `entity.*.ambient*` sounds: mobs make them when they feel like it.
AMBIENT = frozenset({
    1, 2, 58, 136, 163, 170, 236, 255, 308, 330, 370, 377, 436, 437, 446, 479, 480, 490, 491, 502, 511, 517, 525, 566, 597, 622,
    628, 648, 652, 661, 682, 683, 700, 740, 764, 784, 789, 846, 924, 1074, 1082, 1091, 1133, 1139, 1145, 1154, 1160, 1187, 1188,
    1213, 1219, 1247, 1293, 1307, 1319, 1323, 1326, 1330, 1384, 1417, 1425, 1439, 1452, 1478, 1497, 1532, 1536, 1556, 1566, 1577,
    1614, 1620, 1625, 1636, 1642, 1648, 1654, 1660, 1666, 1672, 1696, 1702, 1709, 1714, 1719,
    # What some say instead
    92, 93, 190, 191, 256, 262, 263, 571, 572, 1087, 1088, 1401, 1640, 1641, 1646, 1647, 1652, 1653, 1658, 1659, 1664, 1665, 1670, 1671,
    1676, 1677,
})
CLIENT_INFORMATION = 0x0D
ANY = "@e[tag=t,limit=1]"


def split(s: str) -> list[str]:
    """Parts of a printed list or compound at its top level."""
    out, depth, start, quoted = [], 0, 0, False
    for i, c in enumerate(s):
        if c == '"' and s[i - 1] != "\\":
            quoted = not quoted
        elif quoted:
            continue
        elif c in "[{":
            depth += 1
        elif c in "]}":
            depth -= 1
        elif c == "," and depth == 0:
            out.append(s[start:i].strip())
            start = i + 1
    out.append(s[start:].strip())
    return [x for x in out if x]


def nbt(ctx: ScenarioContext, who: str = ANY, drop: tuple[str, ...] = ()) -> Any:
    """`/data get entity` as key → printed value, positions relative to the arena."""
    lines = [x for x in ctx.ask(f"data get entity {who}") if "commands.data.entity.query" in x or "argument" in x]
    if not lines or "query" not in lines[0]:
        return lines
    line = lines[0]
    body = line[line.index("{") + 1 : line.rindex("}")]
    out = {}
    for part in split(body):
        k, _, v = part.partition(": ")
        k = k.strip('"')
        if SERVER_KEYS.match(k) or k in ("UUID", *drop):
            continue
        if k == "Pos":
            v = [round(float(x.rstrip("d")) - o, 3) + 0.0 for x, o in zip(v.strip("[]").split(","), (ctx.ox, ctx.oy, ctx.oz))]
        if k in ("block_pos", "sleeping_pos"):
            v = [int(x) - o for x, o in zip(v.strip("[]I;").split(","), (ctx.ox, ctx.oy, ctx.oz))]
        if k in ("active_effects", "attributes") and v.startswith("["):
            v = sorted(split(v[1:-1]))  # hash maps over objects without a stable hash
        if k in ("interaction", "attack"):
            v = re.sub(r"timestamp: \d+L", "timestamp", v)
        # The equals sign keeps them apart from the keys normalization leaves out of chunk files.
        out[k + "="] = v
    return out


# Left to chance unless given.
RANDOM = ("EggLayTime", "scute_time", "Offers", "LastGossipDecay", "ConversionTime")


def awake(ctx: ScenarioContext) -> None:
    """Midnight, so that nothing burns. Now and then Paper takes the chat of a respawned client for
    switched off until it hears its options again."""
    for _ in range(20):
        start = len(ctx.bot.chat_log)
        ctx.bot.send_command("time set 18000")
        ctx.bot.drain_until(lambda c: any("time.set" in x or "chat.disabled" in x for x in c.chat_log[start:]), timeout=2.0)
        if any("time.set" in x for x in ctx.bot.chat_log[start:]):
            return
        ctx.bot._send_packet(CLIENT_INFORMATION, bytes([5, *b"en_us", 4, 0, 1, 0x7F, 1, 0, 1, 0]))


def view_of(ctx: ScenarioContext) -> View:
    v = View(ctx.bot, {ctx.bot.entity_id: "A"})
    v.center = (ctx.ox, ctx.oy, ctx.oz)
    v.assume("A", (ctx.ox + 0.5, ctx.oy, ctx.oz + 0.5))
    return v


def told(ctx: ScenarioContext, view: View) -> dict[str, Any]:
    ctx.bot.drain(0.06)
    seen = view.take()
    events = []
    for e in seen.get("events", []):
        if e[0] == "chat" and ("commands." in str(e[1]) or "argument." in str(e[1])):
            continue
        if e[0] == "sound" and e[1] in AMBIENT:
            continue
        if e[0] == "add" and e[1] != "T":
            # Which way something new faces is up to chance.
            e = [*e[:6], 0, 0, *e[8:]]
        events.append(e)
    seen["events"] = sorted(events, key=str)
    # So is how thrown items and newborn animals move.
    for group in ("state", "motion"):
        seen[group] = {k: v for k, v in seen.get(group, {}).items() if k in ("T", "A")}
    return {k: v for k, v in seen.items() if v}


# ---------------------------------------------------------------------------------------------
# Every kind of entity
# ---------------------------------------------------------------------------------------------

SKIPPED = {
    "player", "fishing_bobber",  # cannot be summoned
    "lightning_bolt",  # gone at once
}
# What a kind needs to stay as it is, or to be shown with more than its defaults.
EXTRA: dict[str, list[str]] = {
    "item": ['Item:{id:"diamond_sword",count:1,components:{damage:5}}'],
    "falling_block": ['BlockState:{Name:"anvil"},Time:1,HurtEntities:1b,FallHurtAmount:2.0f,FallHurtMax:40'],
    "experience_orb": ["Value:37,Count:2"],
    "tnt": ["fuse:60", 'fuse:60,block_state:{Name:"stone"},explosion_power:2.0f'],
    "item_frame": ["Facing:3b", 'Facing:3b,Item:{id:"clock",count:1},ItemRotation:3b,Invisible:1b,Fixed:1b'],
    "glow_item_frame": ['Facing:3b,Item:{id:"clock",count:1},ItemRotation:3b'],
    "painting": ['facing:2b,variant:"kebab"'],
    "cow": ['variant:"cold"', "Age:-6000", "InLove:400"],
    "pig": ['variant:"warm",equipment:{saddle:{id:"saddle",count:1}}'],
    "chicken": ['variant:"cold",EggLayTime:3000', "IsChickenJockey:1b"],
    "sheep": ["Color:4b", "Color:11b,Sheared:1b", "Age:-100"],
    "wolf": ['variant:"rusty",sound_variant:"sad"', "Owner:[I;1,2,3,4],CollarColor:3b,Sitting:1b", "AngerTime:500",
             'Owner:[I;1,2,3,4],equipment:{body:{id:"wolf_armor",count:1}}'],
    "cat": ['variant:"persian"', "Owner:[I;1,2,3,4],CollarColor:3b,Sitting:1b"],
    "parrot": ["Variant:3", "Owner:[I;1,2,3,4],Sitting:1b"],
    "fox": ['Type:"snow",Sitting:1b', "Sleeping:1b", "Crouching:1b,Trusted:[[I;1,2,3,4]]", 'equipment:{mainhand:{id:"apple",count:1}}'],
    "rabbit": ["RabbitType:3,MoreCarrotTicks:7", "RabbitType:99"],
    "frog": ['variant:"warm"'],
    "axolotl": ["Variant:4,FromBucket:1b"],
    "tropical_fish": ["Variant:67371265"],
    "salmon": ['type:"large"', 'type:"small"'],
    "pufferfish": ["PuffState:2"],
    "tadpole": ["Age:-5000,FromBucket:1b"],
    "horse": ["Variant:1025,Tame:1b,Temper:20,Bred:1b,EatingHaystack:1b", 'Tame:1b,equipment:{saddle:{id:"saddle",count:1},body:{id:"iron_horse_armor",count:1}}'],
    "donkey": ['Tame:1b,ChestedHorse:1b,Items:[{Slot:0b,id:"stone",count:3}]'],
    "mule": ["Tame:1b,ChestedHorse:1b", "Age:-300"],
    "llama": ["Variant:2,Strength:4,Tame:1b", 'Tame:1b,ChestedHorse:1b,Strength:3,equipment:{body:{id:"red_carpet",count:1}}'],
    "trader_llama": ["DespawnDelay:4000"],
    "camel": ["LastPoseTick:-1L", 'equipment:{saddle:{id:"saddle",count:1}}'],
    "skeleton_horse": ["SkeletonTrap:1b,SkeletonTrapTime:40,Tame:1b"],
    "strider": ['equipment:{saddle:{id:"saddle",count:1}}'],
    "happy_ghast": ['equipment:{body:{id:"blue_harness",count:1}}', "Age:-100"],
    "goat": ["IsScreamingGoat:1b,HasLeftHorn:0b,HasRightHorn:0b"],
    "panda": ['MainGene:"lazy",HiddenGene:"brown"'],
    "polar_bear": ["AngerTime:300"],
    "bee": ["HasNectar:1b,HasStung:1b,CropsGrownSincePollination:2", "AngerTime:300"],
    "turtle": ["has_egg:1b"],
    "sniffer": ["Age:-100"],
    "armadillo": ['state:"scared",scute_time:300'],
    "allay": ['equipment:{mainhand:{id:"stone",count:1}},CanDuplicate:0b,DuplicationCooldown:50L'],
    "villager": ['VillagerData:{type:"desert",profession:"farmer",level:3},Xp:80,FoodLevel:3b', "Age:-500"],
    "zombie_villager": ['VillagerData:{type:"snow",profession:"cleric",level:2},ConversionTime:200,Xp:5', "IsBaby:1b"],
    "wandering_trader": ["DespawnDelay:100"],
    "iron_golem": ["PlayerCreated:1b,Health:40f"],
    "snow_golem": ["Pumpkin:0b"],
    "zombie": ["IsBaby:1b,CanBreakDoors:1b", 'equipment:{mainhand:{id:"iron_sword",count:1},head:{id:"iron_helmet",count:1}},drop_chances:{head:2.0f}',
               "DrownedConversionTime:100", "LeftHanded:1b,CanPickUpLoot:1b,PersistenceRequired:1b"],
    "skeleton": ["StrayConversionTime:100"],
    "bogged": ["sheared:1b"],
    "zombified_piglin": ["AngerTime:200,IsBaby:1b"],
    "piglin": ["IsBaby:1b,CannotHunt:1b,IsImmuneToZombification:1b", 'Inventory:[{id:"gold_ingot",count:2}],TimeInOverworld:20'],
    "piglin_brute": ["IsImmuneToZombification:1b"],
    "hoglin": ["IsImmuneToZombification:1b,CannotBeHunted:1b", "Age:-100"],
    "creeper": ["powered:1b,ignited:1b,Fuse:200s,ExplosionRadius:2b"],
    "slime": ["Size:3,wasOnGround:1b"],
    "magma_cube": ["Size:1"],
    "enderman": ['carriedBlockState:{Name:"grass_block",Properties:{snowy:"false"}}', "AngerTime:100"],
    "endermite": ["Lifetime:100"],
    "shulker": ["Color:3b,Peek:30b,AttachFace:0b"],
    "phantom": ["size:4"],
    "vex": ["life_ticks:300"],
    "ghast": ["ExplosionPower:3b"],
    "warden": [],
    "wither": ["Invul:100"],
    "guardian": [],
    "breeze": [],
    "creaking": [],
    "vindicator": ["Johnny:1b"],
    "evoker": ["SpellTicks:10"],
    "pillager": ["PatrolLeader:1b,Patrolling:1b,Wave:2,CanJoinRaid:1b"],
    "ravager": ["StunTick:20,RoarTick:5"],
    "armor_stand": ['ShowArms:1b,Small:1b,NoBasePlate:1b,Pose:{Head:[10f,20f,30f],LeftArm:[0f,0f,0f]}', "Marker:1b,Invisible:1b",
                    'DisabledSlots:4,equipment:{head:{id:"stone",count:1},mainhand:{id:"stick",count:1}}'],
    "oak_boat": ["Rotation:[45f,0f]"],
    "oak_chest_boat": ['Items:[{Slot:0b,id:"stone",count:3}]'],
    "minecart": ['DisplayState:{Name:"stone"},DisplayOffset:8'],
    "chest_minecart": ['Items:[{Slot:4b,id:"stone",count:3}]', 'LootTable:"chests/simple_dungeon",LootTableSeed:5L'],
    "hopper_minecart": ['Enabled:0b,Items:[{Slot:4b,id:"stone",count:3}]'],
    "furnace_minecart": ["Fuel:100s,PushX:0.5d,PushZ:0.0d"],
    "tnt_minecart": ["fuse:50,explosion_power:3.0f"],
    "command_block_minecart": ['Command:"say hi"'],
    "spawner_minecart": ['SpawnData:{entity:{id:"pig"}},Delay:100s'],
    "block_display": ['block_state:{Name:"stone"},billboard:"center",brightness:{sky:3,block:4},shadow_radius:2f,view_range:3f,width:1f,height:2f,glow_color_override:255'],
    "item_display": ['item:{id:"stone",count:1},item_display:"gui"',
                     "transformation:{translation:[1f,2f,3f],scale:[2f,2f,2f],left_rotation:[0f,0f,0f,1f],right_rotation:[0f,0f,0f,1f]},interpolation_duration:5"],
    "text_display": ['text:"hello",background:255,line_width:50,text_opacity:100b,shadow:1b,see_through:1b,alignment:"left"'],
    "interaction": ["width:2f,height:3f,response:1b"],
    "marker": ["data:{a:1}"],
    "area_effect_cloud": ['Radius:2f,Duration:500,WaitTime:5,RadiusPerTick:0f,potion_contents:{potion:"poison"}'],
    "end_crystal": ["ShowBottom:0b,Invulnerable:1b", "beam_target:[I;1,130,1]"],
    "evoker_fangs": ["Warmup:100"],
    "arrow": ["pickup:1b,crit:1b,damage:3d,PierceLevel:2b,life:20s", 'item:{id:"tipped_arrow",count:1,components:{potion_contents:{potion:"poison"}}}'],
    "spectral_arrow": ["Duration:100"],
    "trident": ['item:{id:"trident",count:1,components:{enchantments:{loyalty:3}}},DealtDamage:1b'],
    "snowball": ['Item:{id:"stone",count:1}'],
    "splash_potion": ['Item:{id:"splash_potion",count:1,components:{potion_contents:{potion:"healing"}}}'],
    "lingering_potion": ['Item:{id:"lingering_potion",count:1,components:{potion_contents:{potion:"healing"}}}'],
    "firework_rocket": ['LifeTime:100,FireworksItem:{id:"firework_rocket",count:1,components:{fireworks:{flight_duration:2b}}}'],
    "fireball": ["ExplosionPower:3b"],
    "wither_skull": ["dangerous:1b"],
    "eye_of_ender": [],
    "shulker_bullet": ["Steps:5"],
    "ominous_item_spawner": ['item:{id:"stone",count:1},spawn_item_after_ticks:100L'],
    "leash_knot": [],
}
# Given to every living thing once.
COMMON = [
    'CustomName:"Bob",CustomNameVisible:1b,Glowing:1b,Invulnerable:1b,Fire:200s,Air:200s,TicksFrozen:50,Tags:["t","u"]',
    'Health:5f,AbsorptionAmount:3f,active_effects:[{id:"speed",duration:400,amplifier:1b},{id:"invisibility",duration:-1,show_particles:0b}],'
    'attributes:[{id:"max_health",base:40d,modifiers:[{id:"a:b",amount:2d,operation:"add_value"}]},{id:"scale",base:2d}]',
]
COMMON_FOR = ("cow", "zombie", "armor_stand", "villager", "wolf")


def _types() -> list[str]:
    return sorted(n for n, d in get_catalog().entity_defs.items() if d.get("summonable", True) and n not in SKIPPED)


def _shown(kind: str) -> Scenario:
    variants = ["", *EXTRA.get(kind, []), *(COMMON if kind in COMMON_FOR else [])]

    def run(ctx: ScenarioContext) -> None:
        view = view_of(ctx)
        awake(ctx)
        ctx.step_ticks(2)
        for i, extra in enumerate(variants):
            told(ctx, view)
            view.names.clear()
            view.known = {k: v for k, v in view.known.items() if k[1] == "A" or k[0] in ("own", "slots")}
            view.names[ctx.bot.entity_id] = "A"
            view.count.clear()
            tags = "" if "Tags:" in extra else ',Tags:["t"]'
            tag = f"{{NoAI:1b,Silent:1b,NoGravity:1b{tags}{',' if extra else ''}{extra}}}"
            ctx.ask(f"summon {kind} {ctx.ox + 2.5} {ctx.oy + 1} {ctx.oz + 2.5} {tag}")
            drop = tuple(k for k in RANDOM if k not in extra)
            before = nbt(ctx, drop=drop)
            ctx.step_ticks(1)
            seen = told(ctx, view)
            ctx.record_check(f"v{i}_nbt", before)
            ctx.record_check(f"v{i}_seen", seen)
            ctx.step_ticks(3)
            ctx.record_check(f"v{i}_later", {"nbt": nbt(ctx, drop=drop), "seen": told(ctx, view)})
            ctx.ask("tp @e[tag=t] ~ -200 ~")
            ctx.ask("kill @e[tag=t]")
            ctx.step_ticks(21)

    return Scenario(
        id=f"entity_{kind}",
        category="entities",
        description=f"Data of {kind}",
        run_fn=run,
        gamerules={**DEFAULT_GAMERULES, "doMobLoot": "false"},
    )


# ---------------------------------------------------------------------------------------------
# Using things on them
# ---------------------------------------------------------------------------------------------

MINE = "Owner:[I;258842179,957691830,-1091354580,-1311974361]"
# kind, its NBT, what is held, how (letters: s sneaking, o off hand, c creative, 2 twice, r random drops)
USES: dict[str, tuple[str, str, str, str]] = {
    "cow_milk": ("cow", "", "bucket 1", ""),
    "cow_milk_stack": ("cow", "", "bucket 3", ""),
    "cow_milk_creative": ("cow", "", "bucket 1", "c"),
    "cow_baby_milk": ("cow", "Age:-1000", "bucket 1", ""),
    "cow_feed": ("cow", "", "wheat 3", "2"),
    "cow_feed_baby": ("cow", "Age:-10000", "wheat 3", "2"),
    "cow_feed_cooldown": ("cow", "Age:500", "wheat 3", ""),
    "cow_not_food": ("cow", "", "carrot 3", ""),
    "cow_feed_offhand": ("cow", "", "wheat 3", "o"),
    "cow_name": ("cow", "", 'name_tag[custom_name="Bob"] 2', ""),
    "cow_name_blank": ("cow", "", "name_tag 1", ""),
    "cow_name_dead": ("zombie", "", 'name_tag[custom_name="Bob"] 1', "c"),
    "cow_egg": ("cow", 'variant:"warm"', "cow_spawn_egg 2", ""),
    "cow_other_egg": ("cow", "", "pig_spawn_egg 2", ""),
    "goat_milk": ("goat", "", "bucket 1", ""),
    "goat_feed": ("goat", "", "wheat 1", ""),
    "sheep_shear": ("sheep", "Color:3b", "shears 1", "2r"),
    "sheep_shear_baby": ("sheep", "Age:-100", "shears 1", ""),
    "sheep_dye": ("sheep", "", "red_dye 2", "2"),
    "sheep_dye_sheared": ("sheep", "Sheared:1b", "red_dye 2", ""),
    "mooshroom_stew": ("mooshroom", "", "bowl 2", ""),
    "mooshroom_flower": ("mooshroom", 'Type:"brown"', "allium 2", "2"),
    "mooshroom_shear": ("mooshroom", "", "shears 1", ""),
    "mooshroom_milk": ("mooshroom", "", "bucket 1", ""),
    "snow_golem_shear": ("snow_golem", "", "shears 1", "2"),
    "bogged_shear": ("bogged", "", "shears 1", "r"),
    "pig_saddle": ("pig", "", "saddle 1", ""),
    "pig_saddle_baby": ("pig", "Age:-100", "saddle 1", ""),
    "pig_ride": ("pig", 'equipment:{saddle:{id:"saddle",count:1}}', "air 1", ""),
    "pig_unsaddle": ("pig", 'equipment:{saddle:{id:"saddle",count:1}}', "shears 1", ""),
    "pig_unsaddle_sneaking": ("pig", 'equipment:{saddle:{id:"saddle",count:1}}', "shears 1", "s"),
    "strider_feed": ("strider", "", "warped_fungus 1", ""),
    "strider_saddle": ("strider", "", "saddle 1", ""),
    "wolf_sit": ("wolf", MINE, "air 1", "2"),
    "wolf_sit_foreign": ("wolf", "Owner:[I;1,2,3,4]", "air 1", ""),
    "wolf_heal": ("wolf", MINE + ",Health:10f", "beef 2", ""),
    "wolf_feed": ("wolf", MINE + ",Health:40f", "beef 2", ""),
    "wolf_dye": ("wolf", MINE, "blue_dye 2", ""),
    "wolf_armor": ("wolf", MINE, "wolf_armor 1", ""),
    "wolf_armor_repair": ("wolf", MINE + ',Sitting:1b,equipment:{body:{id:"wolf_armor",count:1,components:{damage:30}}}', "armadillo_scute 2", ""),
    "wolf_armor_off": ("wolf", MINE + ',equipment:{body:{id:"wolf_armor",count:1}}', "shears 1", ""),
    "wolf_angry_bone": ("wolf", "AngerTime:400", "bone 1", ""),
    "cat_sit": ("cat", MINE, "air 1", "2"),
    "cat_dye": ("cat", MINE, "lime_dye 2", ""),
    "cat_heal": ("cat", MINE + ",Health:4f", "cod 2", ""),
    "cat_feed": ("cat", MINE, "cod 2", ""),
    "parrot_sit": ("parrot", MINE + ",OnGround:1b", "air 1", "2"),
    "parrot_cookie": ("parrot", "", "cookie 2", "r"),
    "horse_mount": ("horse", "Tame:1b", "air 1", ""),
    "horse_mount_wild": ("horse", "", "air 1", ""),
    "horse_feed_wild": ("horse", "", "wheat 2", "2"),
    "horse_feed_golden": ("horse", "Tame:1b,Health:5f", "golden_carrot 2", ""),
    "horse_feed_baby": ("horse", "Age:-9000", "apple 2", ""),
    "horse_mad": ("horse", "", "stick 1", ""),
    "horse_saddle": ("horse", "Tame:1b", "saddle 1", ""),
    "horse_armor": ("horse", "Tame:1b", "iron_horse_armor 1", ""),
    "horse_menu": ("horse", 'Tame:1b,equipment:{saddle:{id:"saddle",count:1}}', "stick 1", "s"),
    "donkey_chest": ("donkey", "Tame:1b", "chest 2", ""),
    "donkey_menu": ("donkey", 'Tame:1b,ChestedHorse:1b,Items:[{Slot:0b,id:"stone",count:3}]', "air 1", "s"),
    "llama_carpet": ("llama", "Tame:1b,Strength:2", "red_carpet 1", ""),
    "llama_chest": ("llama", "Tame:1b,Strength:2", "chest 1", ""),
    "llama_feed": ("llama", "Tame:1b,Strength:2", "hay_block 1", ""),
    "camel_saddle": ("camel", "", "saddle 1", ""),
    "camel_feed": ("camel", "", "cactus 1", ""),
    "camel_ride": ("camel", "", "air 1", ""),
    "skeleton_horse_wild": ("skeleton_horse", "", "air 1", ""),
    "happy_ghast_harness": ("happy_ghast", "", "blue_harness 1", ""),
    "happy_ghast_feed": ("happy_ghast", "", "snowball 2", ""),
    "iron_golem_repair": ("iron_golem", "Health:50f", "iron_ingot 2", ""),
    "iron_golem_full": ("iron_golem", "", "iron_ingot 2", ""),
    "armadillo_brush": ("armadillo", "", "brush 1", ""),
    "axolotl_bucket": ("axolotl", "Variant:2,Health:9f", "water_bucket 1", ""),
    "axolotl_feed": ("axolotl", "", "tropical_fish_bucket 1", ""),
    "cod_bucket": ("cod", 'CustomName:"Bob"', "water_bucket 1", ""),
    "salmon_bucket": ("salmon", 'type:"large"', "water_bucket 1", ""),
    "tropical_fish_bucket": ("tropical_fish", "Variant:67371265", "water_bucket 1", ""),
    "tadpole_bucket": ("tadpole", "", "water_bucket 1", ""),
    "tadpole_feed": ("tadpole", "", "slime_ball 2", ""),
    "creeper_ignite": ("creeper", "", "flint_and_steel 1", ""),
    "creeper_fire_charge": ("creeper", "", "fire_charge 2", ""),
    "zombie_villager_cure": ("zombie_villager", 'active_effects:[{id:"weakness",duration:400}]', "golden_apple 1", ""),
    "zombie_villager_apple": ("zombie_villager", "", "golden_apple 1", ""),
    "allay_give": ("allay", "", "stone 3", ""),
    "allay_take": ("allay", 'equipment:{mainhand:{id:"stone",count:1}}', "air 1", ""),
    "panda_feed": ("panda", "", "bamboo 2", ""),
    "piglin_gold": ("piglin", "", "gold_ingot 2", ""),
    "turtle_feed": ("turtle", "", "seagrass 1", ""),
    "chicken_feed": ("chicken", "", "wheat_seeds 1", ""),
    "rabbit_feed": ("rabbit", "", "carrot 1", ""),
    "fox_feed": ("fox", "", "sweet_berries 1", ""),
    "bee_feed": ("bee", "", "dandelion 1", ""),
    "frog_feed": ("frog", "", "slime_ball 1", ""),
    "sniffer_feed": ("sniffer", "", "torchflower_seeds 1", ""),
    "hoglin_feed": ("hoglin", "", "crimson_fungus 1", ""),
    "dolphin_feed": ("dolphin", "", "cod 1", ""),
    "villager_unemployed": ("villager", "", "air 1", ""),
    "villager_baby": ("villager", "Age:-100", "air 1", ""),
    "villager_nitwit": ("villager", 'VillagerData:{type:"plains",profession:"nitwit",level:1}', "air 1", ""),
    "villager_offers": (
        "villager",
        'VillagerData:{type:"plains",profession:"farmer",level:2},Xp:12,Offers:{Recipes:[{buy:{id:"wheat",count:20},sell:{id:"emerald",count:1},'
        'maxUses:16,uses:1,xp:2,priceMultiplier:0.05f},{buy:{id:"emerald",count:3},buyB:{id:"stone",count:2},sell:{id:"bread",count:6},maxUses:5,uses:5}]}',
        "air 1",
        "",
    ),
    "boat_enter": ("oak_boat", "", "air 1", ""),
    "boat_sneaking": ("oak_boat", "", "air 1", "s"),
    "chest_boat_open": ("oak_chest_boat", "", "air 1", "s"),
    "minecart_enter": ("minecart", "", "air 1", ""),
    "chest_minecart_open": ("chest_minecart", "", "air 1", ""),
    "furnace_minecart_fuel": ("furnace_minecart", "", "coal 2", ""),
    "stand_helmet": ("armor_stand", "", "iron_helmet 1", ""),
    "stand_sword": ("armor_stand", "", "iron_sword 1", ""),
    "stand_sword_arms": ("armor_stand", "ShowArms:1b", "iron_sword 1", ""),
    "stand_stack": ("armor_stand", "ShowArms:1b", "stone 5", ""),
    "stand_take": ("armor_stand", 'equipment:{chest:{id:"iron_chestplate",count:1}}', "air 1", ""),
    "stand_disabled": ("armor_stand", "DisabledSlots:4144959", "iron_helmet 1", ""),
    "stand_marker": ("armor_stand", "Marker:1b", "iron_helmet 1", ""),
    "stand_name": ("armor_stand", "", 'name_tag[custom_name="Bob"] 1', ""),
    "frame_put": ("item_frame", "Facing:3b", "clock 2", ""),
    "frame_turn": ("item_frame", 'Facing:3b,Item:{id:"clock",count:1}', "air 1", "2"),
    "frame_fixed": ("item_frame", "Facing:3b,Fixed:1b", "clock 2", ""),
    "interaction_use": ("interaction", "response:1b", "air 1", ""),
    "lead_cow": ("cow", "", "lead 2", "2"),
    "lead_villager": ("villager", "", "lead 1", ""),
    "cow_unleash_shears": ("cow", "leash:{UUID:[I;258842179,957691830,-1091354580,-1311974361]}", "shears 1", ""),
}


def _use(name: str, kind: str, extra: str, held: str, how: str) -> Scenario:
    def run(ctx: ScenarioContext) -> None:
        me = ctx.bot.username
        slot = "weapon.offhand" if "o" in how else "weapon.mainhand"
        awake(ctx)
        # The one before may have left the sneak key pressed.
        ctx.bot.send_player_input(0)
        if "c" in how:
            ctx.ask(f"gamemode creative {me}")
        ctx.bot.send_set_held_slot(0)
        item, count = held.rsplit(" ", 1)
        if item != "air":
            ctx.ask(f"item replace entity {me} {slot} with {item} {count}")
        ctx.ask(f"tp {me} {ctx.ox + 0.5} {ctx.oy} {ctx.oz + 0.5} 0 20")
        if kind == "item_frame":
            ctx.setblock(0, 0, 1, "stone")
        eid = ctx.summon(kind, 0.5, 0, 2.5, f"{{NoAI:1b,NoGravity:1b,Tags:[\"t\"]{',' if extra else ''}{extra}}}")
        ctx.step_ticks(2)
        # How long the cure takes is up to chance, and so are its effects.
        drop = (*RANDOM, "active_effects") if name.endswith("cure") else RANDOM
        view = view_of(ctx)
        view.names[eid or -1] = "T"
        view.assume("T", (ctx.ox + 0.5, ctx.oy, ctx.oz + 2.5))
        if "s" in how:
            ctx.bot.send_player_input(0x20)
            ctx.bot.drain(0.05)
            ctx.step_ticks(2)
        ctx.bot.drain(0.05)
        view.take()
        for i in range(2 if "2" in how else 1):
            hand = 1 if "o" in how else 0
            # What a client does: the point first, the entity when that did nothing.
            ctx.bot.send_interact(eid or -1, 2, hand, "s" in how, at=(0.0, 1.2, -0.3))
            if kind != "armor_stand" or "name_tag" in held:
                ctx.bot.send_interact(eid or -1, 0, hand, "s" in how)
            ctx.bot.drain(0.05)
            ctx.step_ticks(1)
            seen = told(ctx, view)
            if "r" in how:
                # What falls out is up to chance.
                seen["events"] = [e for e in seen.get("events", []) if not (e[0] == "add" and e[1] != "T")]
                seen["data"] = {k: v for k, v in seen.get("data", {}).items() if k in ("T", "A")}
            ctx.record_check(f"use_{i}", seen)
            # What fell out, before somebody picks it up.
            near = f"@e[tag=!t,type=!player,x={ctx.ox},y={ctx.oy},z={ctx.oz},distance=..12]"
            got = ctx.ask(f"execute as {near} run data get entity @s Item") + ctx.ask(f"execute as {near} run data get entity @s Age")
            if "r" in how:
                # How many and which colour of mushroom is rolled, that something falls out is not. Parrot feathers may be none at all.
                kinds = {re.sub("(red|brown)_mushroom", "?_mushroom", x) for g in got for x in re.findall(r'id: "([a-z_:]+)"', g)}
                orbs = "commands.data" in " ".join(ctx.ask(f"execute as @e[tag=!t,type=experience_orb,x={ctx.ox},y={ctx.oy},z={ctx.oz},distance=..12,limit=1] run data get entity @s Health"))
                ctx.record_check(f"others_{i}", {"kinds": sorted(kinds - {"minecraft:feather"}), "orbs": orbs})
            else:
                ctx.record_check(f"others_{i}", sorted(x for x in got if "commands.data" in x))
            ctx.ask(f"kill {near}")
            ctx.step_ticks(4)
            later = told(ctx, view)
            if "r" in how:
                later["events"] = [e for e in later.get("events", []) if e[0] != "remove"]
            ctx.record_check(f"after_{i}", {"seen": later, "nbt": nbt(ctx, drop=drop), "hand": ctx.ask(f"data get entity {me} {'equipment' if hand else 'SelectedItem'}")})

    return Scenario(id=f"use_{name}", category="entity_use", description=f"{held} on {kind}", run_fn=run, gamerules={**DEFAULT_GAMERULES})


def get_scenarios() -> list[Scenario]:
    out = [_shown(k) for k in _types()]
    out += [_use(k, *v) for k, v in USES.items()]
    return out
