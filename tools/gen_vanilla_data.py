"""
Offline Vanilla MC 1.21.8 (Protocol 772) Data Compiler -> crates/atomic-data/src/generated/

Reads official extracted MC 1.21.8 registries, recipes, tags, loot tables, items, blocks,
entities, enchantments, status effects, potions, fuels, and damage types, and compiles them
into dense, O(1)-indexed, zero-per-tenant-RAM Rust static `.rodata` tables + binary LUTs.

Zero JSON parsing and zero string lookups at runtime!
"""

import json
import math
import os
import struct
import zipfile
from collections import defaultdict

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
FERRUM_EXT = os.path.join(ROOT, ".research", "upstreams", "ferrumc", "assets", "extracted")
FERRUM_DATA = os.path.join(ROOT, ".research", "upstreams", "ferrumc", "assets", "data")
PUMPKIN_ASSETS = os.path.join(ROOT, ".research", "upstreams", "pumpkin", "assets")
PAPER_JAR = os.path.join(
    ROOT, ".research", "paper-baseline", "runs", "warmup", "versions", "1.21.8", "paper-1.21.8.jar"
)
OUT_DIR = os.path.join(ROOT, "crates", "atomic-data", "src", "generated")


def strip_ns(s: str) -> str:
    return s[10:] if s.startswith("minecraft:") else s


def rust_str(s: str) -> str:
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def load_jar_json_map(prefix: str) -> dict:
    out = {}
    if not os.path.exists(PAPER_JAR):
        return out
    with zipfile.ZipFile(PAPER_JAR) as z:
        for name in z.namelist():
            if name.startswith(prefix) and name.endswith(".json"):
                key = name[len(prefix) : -5]
                try:
                    out[key] = json.loads(z.read(name).decode("utf-8"))
                except Exception:
                    pass
    return out


# ---------------- Block & State Flags ----------------
BF_AIR = 1 << 0
BF_SOLID = 1 << 1
BF_FULL_CUBE = 1 << 2
BF_FLUID = 1 << 3
BF_WATER = 1 << 4
BF_LAVA = 1 << 5
BF_REPLACEABLE = 1 << 6
BF_GRAVITY = 1 << 7
BF_TOOL_REQUIRED = 1 << 8
BF_BURNABLE = 1 << 9
BF_RANDOM_TICK = 1 << 10
BF_REDSTONE_CONDUCTOR = 1 << 11
BF_CONTAINER = 1 << 12
BF_INTERACTIVE = 1 << 13
BF_PORTAL = 1 << 14
BF_BED = 1 << 15

# Tool kinds
TK_NONE = 0
TK_PICKAXE = 1
TK_AXE = 2
TK_SHOVEL = 3
TK_HOE = 4
TK_SWORD = 5
TK_SHEARS = 6

# Item flags
IF_FOOD = 1 << 0
IF_ALWAYS_EAT = 1 << 1
IF_BLOCKS_ATTACKS = 1 << 2
IF_GLIDER = 1 << 3
IF_DEATH_PROTECTION = 1 << 4
IF_FIRE_RESISTANT = 1 << 5
IF_SWAPPABLE = 1 << 6

# Entity capability flags (u32)
EF_MOB = 1 << 0
EF_HOSTILE = 1 << 1
EF_PASSIVE = 1 << 2
EF_NEUTRAL = 1 << 3
EF_UNDEAD = 1 << 4
EF_ARTHROPOD = 1 << 5
EF_AQUATIC = 1 << 6
EF_FLYING = 1 << 7
EF_CLIMBER = 1 << 8
EF_FIRE_IMMUNE = 1 << 9
EF_WATER_SENSITIVE = 1 << 10
EF_FALL_IMMUNE = 1 << 11
EF_BURNS_IN_DAYLIGHT = 1 << 12
EF_CAN_BREED = 1 << 13
EF_TAMEABLE = 1 << 14
EF_RANGED = 1 << 15
EF_BOSS = 1 << 16
EF_ATTACKABLE = 1 << 17
EF_SUMMONABLE = 1 << 18
EF_ILLAGER = 1 << 19
EF_NETHER_NATIVE = 1 << 20
EF_CAN_EQUIP = 1 << 21

# Compositional AI Goal bitmask (u32)
G_FLOAT_SWIM = 1 << 0
G_PANIC_FLEE = 1 << 1
G_RANDOM_STROLL = 1 << 2
G_LOOK_AT_PLAYER = 1 << 3
G_TEMPT_FOOD = 1 << 4
G_MELEE_ATTACK = 1 << 5
G_RANGED_BOW = 1 << 6
G_RANGED_FIREBALL = 1 << 7
G_RANGED_CROSSBOW = 1 << 8
G_RANGED_TRIDENT = 1 << 9
G_SWELL_EXPLODE = 1 << 10
G_SPIDER_LEAP = 1 << 11
G_ENDERMAN_TELEPORT = 1 << 12
G_SLIME_HOP_SPLIT = 1 << 13
G_NEUTRAL_ANGER = 1 << 14
G_AVOID_PLAYER = 1 << 15
G_FLY_WANDER = 1 << 16
G_SWIM_WANDER = 1 << 17
G_IRON_GOLEM_DEFEND = 1 << 18
G_VILLAGER_SOCIAL = 1 << 19
G_PHANTOM_SWOOP = 1 << 20
G_BOSS_WITHER = 1 << 21
G_BOSS_DRAGON = 1 << 22
G_RANGED_WIND = 1 << 23
G_SONIC_BOOM = 1 << 24


def extract_loot_entries(lt_json: dict, item_name_to_id: dict) -> list[tuple]:
    """
    Flatten an official Mojang loot_table JSON into compact numeric LootEntryDef tuples:
    (item_id, min_count, max_count, chance_x1000, flags)
    flags bit 0 = silk_touch_only, bit 1 = not_silk_touch, bit 2 = fortune_ore,
          bit 3 = looting_bonus, bit 4 = smelt_if_on_fire, bit 5 = killed_by_player
    """
    entries = []
    if not isinstance(lt_json, dict):
        return entries

    def walk_entry(ent, cond_flags=0):
        etype = ent.get("type", "")
        local_flags = cond_flags
        chance = 1000
        for cond in ent.get("conditions", []):
            ct = cond.get("condition", "")
            if ct == "minecraft:killed_by_player":
                local_flags |= 1 << 5
            elif ct == "minecraft:random_chance":
                chance = int(round(float(cond.get("chance", 1.0)) * 1000))
            elif ct == "minecraft:random_chance_with_enchanted_bonus":
                chance = int(round(float(cond.get("unenchanted_chance", 0.05)) * 1000))
            elif ct == "minecraft:match_tool":
                s = json.dumps(cond)
                if "silk_touch" in s:
                    local_flags |= 1 << 0
            elif ct == "minecraft:inverted":
                s = json.dumps(cond)
                if "silk_touch" in s:
                    local_flags |= 1 << 1

        if etype == "minecraft:alternatives":
            children = ent.get("children", [])
            for idx, ch in enumerate(children):
                ch_flags = local_flags
                # If an earlier sibling required silk_touch, later siblings are non-silk fallback!
                if idx > 0 and any("silk_touch" in json.dumps(c) for c in children[:idx]):
                    ch_flags |= 1 << 1
                walk_entry(ch, ch_flags)
            return

        if etype in ("minecraft:group", "minecraft:sequence"):
            for ch in ent.get("children", []):
                walk_entry(ch, local_flags)
            return

        if etype != "minecraft:item":
            return

        iname = strip_ns(ent.get("name", ""))
        iid = item_name_to_id.get(iname)
        if iid is None or iid == 0:
            return

        mn, mx = 1, 1
        for fn in ent.get("functions", []):
            ft = fn.get("function", "")
            if ft == "minecraft:set_count":
                cnt = fn.get("count", 1)
                if isinstance(cnt, (int, float)):
                    mn = mx = max(0, int(cnt))
                elif isinstance(cnt, dict):
                    mn = max(0, int(round(float(cnt.get("min", 1)))))
                    mx = max(mn, int(round(float(cnt.get("max", mn)))))
            elif ft == "minecraft:apply_bonus":
                if "fortune" in str(fn.get("enchantment", "")):
                    local_flags |= 1 << 2
            elif ft == "minecraft:enchanted_count_increase":
                if "looting" in str(fn.get("enchantment", "")):
                    local_flags |= 1 << 3
            elif ft == "minecraft:furnace_smelt":
                local_flags |= 1 << 4

        entries.append((iid, min(64, mn), min(64, mx), max(1, min(1000, chance)), local_flags))

    for pool in lt_json.get("pools", []):
        pool_flags = 0
        for cond in pool.get("conditions", []):
            ct = cond.get("condition", "")
            if ct == "minecraft:killed_by_player":
                pool_flags |= 1 << 5
            elif ct == "minecraft:match_tool" and "silk_touch" in json.dumps(cond):
                # pool-level `match_tool` silk touch (glass, ice, ...): silk-only pool
                pool_flags |= 1 << 0
            elif ct == "minecraft:inverted" and "silk_touch" in json.dumps(cond):
                pool_flags |= 1 << 1
        for ent in pool.get("entries", []):
            walk_entry(ent, pool_flags)

    return entries


def main():
    os.makedirs(OUT_DIR, exist_ok=True)
    print("Loading official MC 1.21.8 extracted datasets...")

    blocks_raw = json.load(open(os.path.join(FERRUM_EXT, "blocks.json")))["blocks"]
    props_raw = json.load(open(os.path.join(FERRUM_EXT, "properties.json")))
    props_by_hash = {int(p["hash_key"]): p for p in props_raw}
    items_raw = json.load(open(os.path.join(FERRUM_EXT, "items.json")))
    entities_raw = json.load(open(os.path.join(FERRUM_EXT, "entities.json")))
    recipes_raw = json.load(open(os.path.join(FERRUM_EXT, "recipes.json")))
    tags_raw = json.load(open(os.path.join(FERRUM_EXT, "tags.json")))
    enchants_raw = json.load(open(os.path.join(FERRUM_EXT, "enchantments.json")))
    effects_raw = json.load(open(os.path.join(FERRUM_EXT, "effect.json")))
    potions_raw = json.load(open(os.path.join(FERRUM_EXT, "potion.json")))
    brewing_raw = json.load(open(os.path.join(FERRUM_EXT, "potion_brewing.json")))
    fuels_raw = json.load(open(os.path.join(FERRUM_EXT, "fuels.json")))
    composter_raw = json.load(open(os.path.join(FERRUM_EXT, "composter_increase_chance.json")))
    damage_raw = json.load(open(os.path.join(FERRUM_EXT, "damage_type.json")))
    rem_raw = json.load(open(os.path.join(FERRUM_EXT, "recipe_remainder.json")))

    pumpkin_entities = json.load(open(os.path.join(PUMPKIN_ASSETS, "entities.json")))
    jar_entity_loots = load_jar_json_map("data/minecraft/loot_table/entities/")

    # Build dense item ID maps
    items_by_id = {}
    item_name_to_id = {}
    for name, info in items_raw.items():
        iid = int(info["id"])
        items_by_id[iid] = (name, info)
        item_name_to_id[name] = iid
    num_items = max(items_by_id.keys()) + 1

    # Build dense block ID maps
    blocks_by_id = {}
    block_name_to_id = {}
    max_state_id = 0
    for b in blocks_raw:
        bid = int(b["id"])
        blocks_by_id[bid] = b
        block_name_to_id[b["name"]] = bid
        for st in b["states"]:
            if st["id"] > max_state_id:
                max_state_id = st["id"]
    num_blocks = max(blocks_by_id.keys()) + 1
    num_states = max_state_id + 1

    # Build dense entity ID maps
    ents_by_id = {}
    ent_name_to_id = {}
    for name, info in entities_raw.items():
        eid = int(info["id"])
        ents_by_id[eid] = (name, info)
        ent_name_to_id[name] = eid
    num_entities = max(ents_by_id.keys()) + 1

    # Build dense effect ID maps
    effect_name_to_id = {}
    effects_by_id = {}
    for name, info in effects_raw.items():
        eid = int(info["id"])
        effect_name_to_id[name] = eid
        effects_by_id[eid] = (name, info)
    num_effects = max(effects_by_id.keys()) + 1

    print(f"  Blocks: {num_blocks}, States: {num_states}, Items: {num_items}, Entities: {num_entities}, Effects: {num_effects}")

    # =========================================================================
    # 1. TAGS (Compile-time [u64; WORDS] Bitsets!)
    # =========================================================================
    block_tags_src = {k: v for k, v in tags_raw.get("block", {}).items() if k.startswith("minecraft:")}
    item_tags_src = {k: v for k, v in tags_raw.get("item", {}).items() if k.startswith("minecraft:")}
    entity_tags_src = {k: v for k, v in tags_raw.get("entity_type", {}).items() if k.startswith("minecraft:")}
    damage_tags_src = {k: v for k, v in tags_raw.get("damage_type", {}).items() if k.startswith("minecraft:")}

    block_tag_names = sorted(block_tags_src.keys())
    item_tag_names = sorted(item_tags_src.keys())
    entity_tag_names = sorted(entity_tags_src.keys())

    block_tag_id = {k: i for i, k in enumerate(block_tag_names)}
    item_tag_id = {k: i for i, k in enumerate(item_tag_names)}
    entity_tag_id = {k: i for i, k in enumerate(entity_tag_names)}

    block_tag_sets = {
        k: {block_name_to_id[strip_ns(x)] for x in vals if strip_ns(x) in block_name_to_id}
        for k, vals in block_tags_src.items()
    }
    item_tag_sets = {
        k: {item_name_to_id[strip_ns(x)] for x in vals if strip_ns(x) in item_name_to_id}
        for k, vals in item_tags_src.items()
    }
    entity_tag_sets = {
        k: {ent_name_to_id[strip_ns(x)] for x in vals if strip_ns(x) in ent_name_to_id}
        for k, vals in entity_tags_src.items()
    }

    BLOCK_WORDS = (num_blocks + 63) // 64
    ITEM_WORDS = (num_items + 63) // 64
    ENTITY_WORDS = (num_entities + 63) // 64

    def pack_bitset(id_set: set, words: int) -> list[int]:
        arr = [0] * words
        for x in id_set:
            arr[x >> 6] |= 1 << (x & 63)
        return arr

    with open(os.path.join(OUT_DIR, "tags.rs"), "w", encoding="utf-8") as f:
        f.write("// AUTO-GENERATED by tools/gen_vanilla_data.py from official MC 1.21.8 tags.\n\n")
        f.write(f"pub const BLOCK_TAG_WORDS: usize = {BLOCK_WORDS};\n")
        f.write(f"pub const ITEM_TAG_WORDS: usize = {ITEM_WORDS};\n")
        f.write(f"pub const ENTITY_TAG_WORDS: usize = {ENTITY_WORDS};\n\n")

        # Named constants for hot gameplay tags
        hot_item_tags = [
            "minecraft:planks", "minecraft:logs", "minecraft:wool", "minecraft:coals",
            "minecraft:stone_tool_materials", "minecraft:stone_crafting_materials",
            "minecraft:wooden_tool_materials", "minecraft:iron_tool_materials",
            "minecraft:diamond_tool_materials", "minecraft:gold_tool_materials",
            "minecraft:netherite_tool_materials", "minecraft:swords", "minecraft:pickaxes",
            "minecraft:axes", "minecraft:shovels", "minecraft:hoes", "minecraft:arrows",
            "minecraft:cow_food", "minecraft:pig_food", "minecraft:chicken_food",
            "minecraft:sheep_food", "minecraft:wolf_food", "minecraft:cat_food",
            "minecraft:horse_food", "minecraft:bee_food", "minecraft:rabbit_food",
            "minecraft:piglin_loved", "minecraft:enchantable/sword", "minecraft:enchantable/mining",
            "minecraft:enchantable/armor", "minecraft:enchantable/bow",
            "minecraft:enchantable/durability", "minecraft:enchantable/weapon",
        ]
        for t in hot_item_tags:
            if t in item_tag_id:
                cname = "TAG_ITEM_" + strip_ns(t).upper().replace("/", "_")
                f.write(f"pub const {cname}: u16 = {item_tag_id[t]};\n")

        hot_block_tags = [
            "minecraft:mineable/pickaxe", "minecraft:mineable/axe", "minecraft:mineable/shovel",
            "minecraft:mineable/hoe", "minecraft:needs_stone_tool", "minecraft:needs_iron_tool",
            "minecraft:needs_diamond_tool", "minecraft:logs", "minecraft:leaves",
            "minecraft:planks", "minecraft:crops", "minecraft:saplings", "minecraft:beds",
            "minecraft:doors", "minecraft:wooden_doors", "minecraft:buttons", "minecraft:fences",
            "minecraft:climbable", "minecraft:fire", "minecraft:portals", "minecraft:shulker_boxes",
            "minecraft:wool", "minecraft:sand", "minecraft:ice", "minecraft:soul_speed_blocks",
        ]
        for t in hot_block_tags:
            if t in block_tag_id:
                cname = "TAG_BLOCK_" + strip_ns(t).upper().replace("/", "_")
                f.write(f"pub const {cname}: u16 = {block_tag_id[t]};\n")

        hot_entity_tags = [
            "minecraft:undead", "minecraft:arthropod", "minecraft:aquatic", "minecraft:illager",
            "minecraft:raiders", "minecraft:zombies", "minecraft:skeletons",
            "minecraft:sensitive_to_smite", "minecraft:sensitive_to_bane_of_arthropods",
            "minecraft:sensitive_to_impaling", "minecraft:fall_damage_immune",
            "minecraft:arrows", "minecraft:impact_projectiles",
        ]
        for t in hot_entity_tags:
            if t in entity_tag_id:
                cname = "TAG_ENTITY_" + strip_ns(t).upper().replace("/", "_")
                f.write(f"pub const {cname}: u16 = {entity_tag_id[t]};\n")

        f.write(f"\npub static BLOCK_TAGS: [[u64; BLOCK_TAG_WORDS]; {len(block_tag_names)}] = [\n")
        for k in block_tag_names:
            bits = pack_bitset(block_tag_sets[k], BLOCK_WORDS)
            f.write("    [" + ", ".join(f"0x{w:016x}" for w in bits) + "],\n")
        f.write("];\n\n")

        f.write(f"pub static ITEM_TAGS: [[u64; ITEM_TAG_WORDS]; {len(item_tag_names)}] = [\n")
        for k in item_tag_names:
            bits = pack_bitset(item_tag_sets[k], ITEM_WORDS)
            f.write("    [" + ", ".join(f"0x{w:016x}" for w in bits) + "],\n")
        f.write("];\n\n")

        f.write(f"pub static ENTITY_TAGS: [[u64; ENTITY_TAG_WORDS]; {len(entity_tag_names)}] = [\n")
        for k in entity_tag_names:
            bits = pack_bitset(entity_tag_sets[k], ENTITY_WORDS)
            f.write("    [" + ", ".join(f"0x{w:016x}" for w in bits) + "],\n")
        f.write("];\n\n")

        f.write(f"pub static ITEM_TAG_NAMES: [(&str, u16); {len(item_tag_names)}] = [\n")
        for k in item_tag_names:
            f.write(f"    ({rust_str(strip_ns(k))}, {item_tag_id[k]}),\n")
        f.write("];\n\n")

        f.write(f"pub static BLOCK_TAG_NAMES: [(&str, u16); {len(block_tag_names)}] = [\n")
        for k in block_tag_names:
            f.write(f"    ({rust_str(strip_ns(k))}, {block_tag_id[k]}),\n")
        f.write("];\n\n")

        f.write(f"pub static ENTITY_TAG_NAMES: [(&str, u16); {len(entity_tag_names)}] = [\n")
        for k in entity_tag_names:
            f.write(f"    ({rust_str(strip_ns(k))}, {entity_tag_id[k]}),\n")
        f.write("];\n")

    # =========================================================================
    # 2. BLOCKS & BINARY STATE LUTs
    # =========================================================================
    state_to_block = [0] * num_states
    state_flags = [0] * num_states
    state_lum = [0] * num_states
    state_waterlog = [0x7FFF] * num_states
    state_next_age = [0xFFFF] * num_states

    def prop_values(p: dict) -> list[str]:
        t = p["type"]
        if t == "boolean":
            return ["true", "false"]
        if t == "int":
            return [str(i) for i in range(int(p["min"]), int(p["max"]) + 1)]
        return list(p["values"])

    # Placement kinds (matches atomic_data::placement_kind)
    PL_DEFAULT = 0
    PL_AXIS = 1
    PL_SLAB = 2
    PL_OPPOSITE_H = 3
    PL_SAME_H = 4
    PL_OPPOSITE_6 = 5
    PL_OBSERVER_6 = 6
    PL_CLICKED_FACE_6 = 7
    PL_HOPPER = 8
    PL_WALL_ATTACH = 9

    placement_defs = []

    pickaxe_set = block_tag_sets.get("minecraft:mineable/pickaxe", set())
    axe_set = block_tag_sets.get("minecraft:mineable/axe", set())
    shovel_set = block_tag_sets.get("minecraft:mineable/shovel", set())
    hoe_set = block_tag_sets.get("minecraft:mineable/hoe", set())
    needs_stone = block_tag_sets.get("minecraft:needs_stone_tool", set())
    needs_iron = block_tag_sets.get("minecraft:needs_iron_tool", set())
    needs_diamond = block_tag_sets.get("minecraft:needs_diamond_tool", set())
    beds_set = block_tag_sets.get("minecraft:beds", set())
    portals_set = block_tag_sets.get("minecraft:portals", set())
    doors_set = block_tag_sets.get("minecraft:doors", set())
    buttons_set = block_tag_sets.get("minecraft:buttons", set())
    crops_set = block_tag_sets.get("minecraft:crops", set())
    saplings_set = block_tag_sets.get("minecraft:saplings", set())

    GRAVITY_BLOCKS = {
        "sand", "red_sand", "gravel", "anvil", "chipped_anvil", "damaged_anvil",
        "dragon_egg", "suspicious_sand", "suspicious_gravel", "pointed_dripstone",
    }
    CONTAINER_BLOCKS = {
        "chest", "trapped_chest", "ender_chest", "barrel", "furnace", "blast_furnace",
        "smoker", "hopper", "dropper", "dispenser", "brewing_stand", "shulker_box",
    }
    INTERACTIVE_BLOCKS = CONTAINER_BLOCKS | {
        "crafting_table", "enchanting_table", "anvil", "chipped_anvil", "damaged_anvil",
        "grindstone", "stonecutter", "smithing_table", "loom", "cartography_table",
        "lever", "repeater", "comparator", "note_block", "jukebox", "beacon", "composter",
        "cauldron", "water_cauldron", "lava_cauldron", "campfire", "soul_campfire",
    }
    ORE_XP = {
        "coal_ore": (0, 2), "deepslate_coal_ore": (0, 2),
        "diamond_ore": (3, 7), "deepslate_diamond_ore": (3, 7),
        "emerald_ore": (3, 7), "deepslate_emerald_ore": (3, 7),
        "lapis_ore": (2, 5), "deepslate_lapis_ore": (2, 5),
        "nether_quartz_ore": (2, 5), "nether_gold_ore": (0, 1),
        "redstone_ore": (1, 5), "deepslate_redstone_ore": (1, 5),
        "spawner": (15, 43), "sculk": (1, 1), "sculk_catalyst": (5, 5),
        "sculk_sensor": (5, 5), "sculk_shrieker": (5, 5),
    }

    block_loot_all = []
    block_defs = []

    for bid in range(num_blocks):
        b = blocks_by_id.get(bid)
        if b is None:
            block_defs.append((bid, "air", 0, 0, 0, 0, 0.0, 0.0, 0.6, 0, 0, 0, 0, 0, 0))
            placement_defs.append((PL_DEFAULT, [0xFFFF]*3, [0xFFFF]*6, [0xFFFF]*4, [0xFFFF]*3, 0xFFFF))
            continue
        name = b["name"]
        def_st = int(b["default_state_id"])
        min_st = min(s["id"] for s in b["states"])
        max_st = max(s["id"] for s in b["states"])
        iid = int(b.get("item_id", 0))
        hardness = float(b.get("hardness", 0.0))
        blast = float(b.get("blast_resistance", 0.0))
        slip = float(b.get("slipperiness", 0.6))
        xp_min, xp_max = ORE_XP.get(name, (0, 0))

        tool_mask = 0
        if bid in pickaxe_set:
            tool_mask |= 1 << TK_PICKAXE
        if bid in axe_set:
            tool_mask |= 1 << TK_AXE
        if bid in shovel_set:
            tool_mask |= 1 << TK_SHOVEL
        if bid in hoe_set:
            tool_mask |= 1 << TK_HOE
        min_tier = 0
        if bid in needs_diamond:
            min_tier = 4
        elif bid in needs_iron:
            min_tier = 3
        elif bid in needs_stone:
            min_tier = 2
        elif bid in pickaxe_set and hardness >= 0.4:
            min_tier = 1

        lt_start = len(block_loot_all)
        entries = extract_loot_entries(b.get("loot_table"), item_name_to_id)
        block_loot_all.extend(entries)
        lt_len = len(entries)

        base_flags = 0
        if name in ("air", "cave_air", "void_air"):
            base_flags |= BF_AIR | BF_REPLACEABLE
        if name in ("water", "lava"):
            base_flags |= BF_FLUID | BF_REPLACEABLE | (BF_WATER if name == "water" else BF_LAVA)
        if name in GRAVITY_BLOCKS or name.endswith("_concrete_powder"):
            base_flags |= BF_GRAVITY
        if name in CONTAINER_BLOCKS or name.endswith("_shulker_box"):
            base_flags |= BF_CONTAINER | BF_INTERACTIVE
        if name in INTERACTIVE_BLOCKS or bid in doors_set or bid in buttons_set or name.endswith("_fence_gate") or name.endswith("_trapdoor"):
            base_flags |= BF_INTERACTIVE
        if bid in portals_set or name in ("nether_portal", "end_portal"):
            base_flags |= BF_PORTAL
        if bid in beds_set:
            base_flags |= BF_BED | BF_INTERACTIVE
        if bid in crops_set or bid in saplings_set or name in ("sugar_cane", "bamboo", "cactus", "grass_block", "farmland", "fire", "ice", "sweet_berry_bush", "nether_wart") or name.endswith("_leaves"):
            base_flags |= BF_RANDOM_TICK

        # Decode exact Cartesian property coordinates for every state of this block!
        prop_specs = []
        for hk in b.get("properties", []):
            pinfo = props_by_hash.get(int(hk))
            if pinfo:
                prop_specs.append((pinfo["serialized_name"], prop_values(pinfo)))
        strides = []
        acc = 1
        for _, pvals in reversed(prop_specs):
            strides.append(acc)
            acc *= len(pvals)
        strides.reverse()

        def decode_props(rel_idx: int) -> dict[str, str]:
            out = {}
            for (pname, pvals), st_sz in zip(prop_specs, strides):
                out[pname] = pvals[(rel_idx // st_sz) % len(pvals)]
            return out

        def encode_props(overrides: dict[str, str], base_rel: int) -> int:
            cur = decode_props(base_rel)
            cur.update(overrides)
            rel = 0
            for (pname, pvals), st_sz in zip(prop_specs, strides):
                v = cur.get(pname)
                if v not in pvals:
                    return 0xFFFF
                rel += pvals.index(v) * st_sz
            return min_st + rel

        prop_names = {pn for pn, _ in prop_specs}
        def_rel = def_st - min_st

        # Waterlog & Age LUTs across all states of this block
        has_wl = "waterlogged" in prop_names
        has_age = "age" in prop_names
        age_vals = next((pv for pn, pv in prop_specs if pn == "age"), []) if has_age else []
        for st in b["states"]:
            sid = int(st["id"])
            rel = sid - min_st
            if has_wl:
                pm = decode_props(rel)
                is_wl = pm["waterlogged"] == "true"
                toggled = encode_props({"waterlogged": "false" if is_wl else "true"}, rel)
                state_waterlog[sid] = (0x8000 if is_wl else 0) | (toggled & 0x7FFF)
            if has_age and age_vals:
                pm = decode_props(rel)
                cur_a = pm["age"]
                ai = age_vals.index(cur_a)
                if ai + 1 < len(age_vals):
                    state_next_age[sid] = encode_props({"age": age_vals[ai + 1]}, rel)

        # Build data-driven placement LUT for this block!
        axis_states = [0xFFFF, 0xFFFF, 0xFFFF]
        facing_states = [0xFFFF] * 6  # [north, south, west, east, up, down]
        facing_top = [0xFFFF] * 4     # [north, south, west, east] for half=top
        slab_states = [0xFFFF, 0xFFFF, 0xFFFF]  # [bottom, top, double]
        wall_variant = 0xFFFF
        pl_kind = PL_DEFAULT

        if "axis" in prop_names:
            axis_vals = next(pv for pn, pv in prop_specs if pn == "axis")
            if "x" in axis_vals and "y" in axis_vals and "z" in axis_vals:
                pl_kind = PL_AXIS
                axis_states = [
                    encode_props({"axis": "x"}, def_rel),
                    encode_props({"axis": "y"}, def_rel),
                    encode_props({"axis": "z"}, def_rel),
                ]
        elif "type" in prop_names and name.endswith("_slab"):
            pl_kind = PL_SLAB
            slab_states = [
                encode_props({"type": "bottom", "waterlogged": "false"} if has_wl else {"type": "bottom"}, def_rel),
                encode_props({"type": "top", "waterlogged": "false"} if has_wl else {"type": "top"}, def_rel),
                encode_props({"type": "double", "waterlogged": "false"} if has_wl else {"type": "double"}, def_rel),
            ]
        elif "facing" in prop_names:
            fvals = next(pv for pn, pv in prop_specs if pn == "facing")
            has_half = "half" in prop_names and "top" in next(pv for pn, pv in prop_specs if pn == "half")
            base_ovr = {"waterlogged": "false"} if has_wl else {}
            if has_half:
                base_ovr_bot = {**base_ovr, "half": "bottom"}
                base_ovr_top = {**base_ovr, "half": "top"}
            else:
                base_ovr_bot = base_ovr
                base_ovr_top = None
            for fi, fname in enumerate(("north", "south", "west", "east", "up", "down")):
                if fname in fvals:
                    facing_states[fi] = encode_props({**base_ovr_bot, "facing": fname}, def_rel)
                    if fi < 4 and base_ovr_top is not None:
                        facing_top[fi] = encode_props({**base_ovr_top, "facing": fname}, def_rel)
            if name == "hopper":
                pl_kind = PL_HOPPER
            elif name == "observer":
                pl_kind = PL_OBSERVER_6
            elif "up" in fvals and "down" in fvals:
                if name in ("end_rod", "lightning_rod", "amethyst_cluster", "large_amethyst_bud", "medium_amethyst_bud", "small_amethyst_bud") or name.endswith("shulker_box"):
                    pl_kind = PL_CLICKED_FACE_6
                else:
                    pl_kind = PL_OPPOSITE_6
            elif name.endswith("_stairs") or name.endswith("_door") or name.endswith("_fence_gate") or name in ("repeater", "comparator"):
                pl_kind = PL_SAME_H
            elif name in ("ladder", "wall_torch", "soul_wall_torch", "redstone_wall_torch", "tripwire_hook", "cocoa") or name.endswith("_wall_sign") or name.endswith("_wall_banner") or name.endswith("_button") or name == "lever":
                pl_kind = PL_WALL_ATTACH
            else:
                pl_kind = PL_OPPOSITE_H

        WALL_MAP = {
            "torch": "wall_torch",
            "soul_torch": "soul_wall_torch",
            "redstone_torch": "redstone_wall_torch",
            "oak_sign": "oak_wall_sign",
            "spruce_sign": "spruce_wall_sign",
            "birch_sign": "birch_wall_sign",
            "jungle_sign": "jungle_wall_sign",
            "acacia_sign": "acacia_wall_sign",
            "dark_oak_sign": "dark_oak_wall_sign",
            "mangrove_sign": "mangrove_wall_sign",
            "cherry_sign": "cherry_wall_sign",
            "bamboo_sign": "bamboo_wall_sign",
            "crimson_sign": "crimson_wall_sign",
            "warped_sign": "warped_wall_sign",
        }
        if name in WALL_MAP and WALL_MAP[name] in block_name_to_id:
            wall_variant = block_name_to_id[WALL_MAP[name]]

        placement_defs.append((pl_kind, axis_states, facing_states, facing_top, slab_states, wall_variant))

        for st in b["states"]:
            sid = int(st["id"])
            state_to_block[sid] = bid
            sf = base_flags
            raw_sf = int(st.get("state_flags", 0))
            if (raw_sf & (1 << 0)) != 0:
                sf |= BF_AIR | BF_REPLACEABLE
            if (raw_sf & (1 << 1)) != 0:
                sf |= BF_BURNABLE
            if (raw_sf & (1 << 2)) != 0:
                sf |= BF_TOOL_REQUIRED
            if (raw_sf & (1 << 4)) != 0:
                sf |= BF_REPLACEABLE
            if (raw_sf & (1 << 7)) != 0 or st.get("collision_shapes") == [0]:
                sf |= BF_FULL_CUBE | BF_SOLID
            elif (raw_sf & (1 << 6)) != 0 or st.get("collision_shapes"):
                sf |= BF_SOLID
            if (raw_sf & (1 << 8)) != 0 and not (sf & (BF_AIR | BF_FLUID | BF_PORTAL)):
                sf |= BF_REDSTONE_CONDUCTOR
            state_flags[sid] = sf
            lum = int(st.get("luminance", 0)) & 0x0F
            op = st.get("opacity", None)
            if name == "tinted_glass":
                op = 15
            elif name == "bubble_column":
                op = 1
            elif op is None:
                if name in ("water", "ice", "frosted_ice", "cobweb") or name.endswith("_leaves"):
                    op = 1
                elif (raw_sf & (1 << 8)) != 0:
                    op = 15
                else:
                    op = 0
            op = int(op) & 0x0F
            # Pack (opacity << 4) | luminance into 1 byte -> 0 extra RAM!
            state_lum[sid] = (op << 4) | lum

        block_defs.append((
            bid, name, def_st, min_st, max_st, iid, hardness, blast, slip,
            tool_mask, min_tier, xp_min, xp_max, lt_start, lt_len,
        ))

    with open(os.path.join(OUT_DIR, "state_to_block.bin"), "wb") as f:
        f.write(struct.pack(f"<{num_states}H", *state_to_block))
    with open(os.path.join(OUT_DIR, "state_flags.bin"), "wb") as f:
        f.write(struct.pack(f"<{num_states}H", *state_flags))
    with open(os.path.join(OUT_DIR, "state_lum.bin"), "wb") as f:
        f.write(bytes(state_lum))
    with open(os.path.join(OUT_DIR, "state_waterlog.bin"), "wb") as f:
        f.write(struct.pack(f"<{num_states}H", *state_waterlog))
    with open(os.path.join(OUT_DIR, "state_next_age.bin"), "wb") as f:
        f.write(struct.pack(f"<{num_states}H", *state_next_age))

    with open(os.path.join(OUT_DIR, "blocks.rs"), "w", encoding="utf-8") as f:
        f.write("// AUTO-GENERATED by tools/gen_vanilla_data.py from official MC 1.21.8 blocks.\n\n")
        f.write("use crate::{BlockDef, BlockPlacementDef, LootEntryDef};\n\n")
        f.write(f"pub const NUM_BLOCKS: usize = {num_blocks};\n")
        f.write(f"pub const NUM_BLOCK_STATES: usize = {num_states};\n\n")
        f.write('pub static STATE_TO_BLOCK_BYTES: &[u8] = include_bytes!("state_to_block.bin");\n')
        f.write('pub static STATE_FLAGS_BYTES: &[u8] = include_bytes!("state_flags.bin");\n')
        f.write('pub static STATE_LUM_BYTES: &[u8] = include_bytes!("state_lum.bin");\n')
        f.write('pub static STATE_WATERLOG_BYTES: &[u8] = include_bytes!("state_waterlog.bin");\n')
        f.write('pub static STATE_NEXT_AGE_BYTES: &[u8] = include_bytes!("state_next_age.bin");\n\n')
        f.write(f"pub static BLOCK_PLACEMENT: [BlockPlacementDef; {num_blocks}] = [\n")
        for (pk, ax, fc, ft, sl, wv) in placement_defs:
            f.write(
                f"    BlockPlacementDef {{ kind: {pk}, axis_states: {ax}, "
                f"facing_states: {fc}, facing_top: {ft}, slab_states: {sl}, wall_variant: {wv} }},\n"
            )
        f.write("];\n\n")
        f.write(f"pub static BLOCKS: [BlockDef; {num_blocks}] = [\n")
        for (bid, name, def_st, min_st, max_st, iid, h, bl, sl, tm, mt, x0, x1, ls, ll) in block_defs:
            f.write(
                f"    BlockDef {{ id: {bid}, name: {rust_str(name)}, default_state: {def_st}, "
                f"min_state: {min_st}, max_state: {max_st}, item_id: {iid}, "
                f"hardness: {h:.3}_f32, blast_resistance: {bl:.3}_f32, slipperiness: {sl:.3}_f32, "
                f"tool_mask: {tm}, min_tool_tier: {mt}, xp_min: {x0}, xp_max: {x1}, "
                f"loot_start: {ls}, loot_len: {ll} }},\n"
            )
        f.write("];\n\n")

        sorted_bnames = sorted((b[1], b[0]) for b in block_defs)
        f.write(f"pub static BLOCK_NAMES: [(&str, u16); {len(sorted_bnames)}] = [\n")
        for name, bid in sorted_bnames:
            f.write(f"    ({rust_str(name)}, {bid}),\n")
        f.write("];\n\n")

        f.write(f"pub static BLOCK_LOOT_ENTRIES: [LootEntryDef; {len(block_loot_all)}] = [\n")
        for (iid, mn, mx, ch, fl) in block_loot_all:
            f.write(f"    LootEntryDef {{ item_id: {iid}, min_count: {mn}, max_count: {mx}, chance_x1000: {ch}, flags: {fl} }},\n")
        f.write("];\n")

    # =========================================================================
    # 3. ITEMS (ALL 1,416 MC 1.21.8 Items + Vanilla Components + 269 Fuels)
    # =========================================================================
    item_to_block = {}
    for b in blocks_raw:
        iid = int(b.get("item_id", 0))
        if iid > 0 and iid not in item_to_block:
            item_to_block[iid] = int(b["id"])
    # Explicit non-matching block-placement items (seeds, buckets, redstone, string, etc.)
    explicit_item_block = {
        "water_bucket": "water", "lava_bucket": "lava", "redstone": "redstone_wire",
        "wheat_seeds": "wheat", "beetroot_seeds": "beetroots", "carrot": "carrots",
        "potato": "potatoes", "melon_seeds": "melon_stem", "pumpkin_seeds": "pumpkin_stem",
        "sweet_berries": "sweet_berry_bush", "nether_wart": "nether_wart", "string": "tripwire",
    }
    for iname, bname in explicit_item_block.items():
        if iname in item_name_to_id and bname in block_name_to_id:
            item_to_block[item_name_to_id[iname]] = block_name_to_id[bname]

    fuels_map = {int(k): int(v) for k, v in fuels_raw.items()}
    composter_map = {int(k): int(round(float(v) * 100)) for k, v in composter_raw.items()}
    remainder_map = {int(k): int(v) for k, v in rem_raw.items()}

    consume_effects = []
    item_defs = []

    for iid in range(num_items):
        pair = items_by_id.get(iid)
        if pair is None:
            item_defs.append((iid, "air", 64, 0, 0, 65535, 0, 0, 0, 0, 0, 10, 400, 0, 0, 0, 0, 0, 0, 10, 0, 0, 0, 0))
            continue
        name, info = pair
        comps = info.get("components", {})
        max_stack = int(comps.get("minecraft:max_stack_size", 64))
        max_dmg = int(comps.get("minecraft:max_damage", 0))
        iflags = 0
        if "minecraft:blocks_attacks" in comps:
            iflags |= IF_BLOCKS_ATTACKS
        if "minecraft:glider" in comps:
            iflags |= IF_GLIDER
        if "minecraft:death_protection" in comps:
            iflags |= IF_DEATH_PROTECTION
        if "minecraft:damage_resistant" in comps:
            iflags |= IF_FIRE_RESISTANT

        food = comps.get("minecraft:food")
        f_nut, f_sat10 = 0, 0
        if isinstance(food, dict):
            iflags |= IF_FOOD
            f_nut = int(food.get("nutrition", 0))
            f_sat10 = int(round(float(food.get("saturation", 0.0)) * 10.0))
            if food.get("can_always_eat", False):
                iflags |= IF_ALWAYS_EAT

        ce_start = len(consume_effects)
        cons = comps.get("minecraft:consumable")
        if isinstance(cons, dict):
            for oce in cons.get("on_consume_effects", []):
                prob = int(round(float(oce.get("probability", 1.0)) * 1000))
                for eff in oce.get("effects", []):
                    if not isinstance(eff, dict):
                        continue
                    ename = strip_ns(eff.get("id", ""))
                    if ename in effect_name_to_id:
                        consume_effects.append((
                            effect_name_to_id[ename],
                            int(eff.get("duration", 100)),
                            int(eff.get("amplifier", 0)),
                            prob,
                        ))
        ce_len = len(consume_effects) - ce_start

        # Attribute modifiers -> attack_damage, attack_speed, armor, toughness, kb_res
        atk_dmg = 1.0
        atk_spd = 4.0
        armor_def = 0.0
        armor_tough = 0.0
        kb_res = 0.0
        for am in comps.get("minecraft:attribute_modifiers", []):
            atype = strip_ns(am.get("type", ""))
            amt = float(am.get("amount", 0.0))
            if atype == "attack_damage":
                atk_dmg += amt
            elif atype == "attack_speed":
                atk_spd += amt
            elif atype == "armor":
                armor_def += amt
            elif atype == "armor_toughness":
                armor_tough += amt
            elif atype == "knockback_resistance":
                kb_res += amt

        armor_slot = 0
        eq = comps.get("minecraft:equippable")
        if isinstance(eq, dict):
            slot_map = {"head": 5, "chest": 6, "legs": 7, "feet": 8, "offhand": 45}
            armor_slot = slot_map.get(eq.get("slot", ""), 0)
            if eq.get("swappable", True):
                iflags |= IF_SWAPPABLE

        # Tool kind, tier & speed
        tool_kind = TK_NONE
        tool_tier = 0
        tool_speed = 1.0
        tool_dmg_per_blk = 0
        if "minecraft:tool" in comps and isinstance(comps["minecraft:tool"], dict):
            tcomp = comps["minecraft:tool"]
            tool_dmg_per_blk = int(tcomp.get("damage_per_block", 1))
            for rule in tcomp.get("rules", []):
                blks = str(rule.get("blocks", ""))
                spd = float(rule.get("speed", 0.0))
                if "mineable/pickaxe" in blks:
                    tool_kind = TK_PICKAXE
                    tool_speed = max(tool_speed, spd)
                elif "mineable/axe" in blks:
                    tool_kind = TK_AXE
                    tool_speed = max(tool_speed, spd)
                elif "mineable/shovel" in blks:
                    tool_kind = TK_SHOVEL
                    tool_speed = max(tool_speed, spd)
                elif "mineable/hoe" in blks:
                    tool_kind = TK_HOE
                    tool_speed = max(tool_speed, spd)
                elif "sword_efficient" in blks:
                    tool_kind = TK_SWORD
                    tool_speed = max(tool_speed, 1.5)
                if "incorrect_for_wooden_tool" in blks or "incorrect_for_gold_tool" in blks:
                    tool_tier = max(tool_tier, 1)
                elif "incorrect_for_stone_tool" in blks:
                    tool_tier = max(tool_tier, 2)
                elif "incorrect_for_iron_tool" in blks:
                    tool_tier = max(tool_tier, 3)
                elif "incorrect_for_diamond_tool" in blks or "incorrect_for_netherite_tool" in blks:
                    tool_tier = max(tool_tier, 4)
        if name == "shears":
            tool_kind = TK_SHEARS
            tool_speed = 5.0
            tool_dmg_per_blk = 1

        ench_val = 0
        if isinstance(comps.get("minecraft:enchantable"), dict):
            ench_val = int(comps["minecraft:enchantable"].get("value", 0))

        placed_blk = item_to_block.get(iid, 65535)
        rem_item = remainder_map.get(iid, 0)
        if rem_item == 0 and name in ("water_bucket", "lava_bucket", "milk_bucket", "powder_snow_bucket"):
            rem_item = item_name_to_id.get("bucket", 0)
        fuel_t = fuels_map.get(iid, 0)
        comp_ch = composter_map.get(iid, 0)

        item_defs.append((
            iid, name, min(64, max(1, max_stack)), min(65535, max_dmg), iflags,
            placed_blk, rem_item, min(255, f_nut), min(255, f_sat10), ce_start, ce_len,
            max(1, int(round(atk_dmg * 10.0))), max(10, int(round(atk_spd * 100.0))),
            min(255, int(round(armor_def))), min(255, int(round(armor_tough * 10.0))),
            min(100, int(round(kb_res * 100.0))), armor_slot,
            tool_kind, tool_tier, min(65535, int(round(tool_speed * 10.0))),
            min(255, tool_dmg_per_blk), min(255, ench_val), min(65535, fuel_t), min(100, comp_ch),
        ))

    with open(os.path.join(OUT_DIR, "items.rs"), "w", encoding="utf-8") as f:
        f.write("// AUTO-GENERATED by tools/gen_vanilla_data.py from official MC 1.21.8 items.\n\n")
        f.write("use crate::{ConsumeEffectDef, ItemDef};\n\n")
        f.write(f"pub const NUM_ITEMS: usize = {num_items};\n\n")
        f.write(f"pub static ITEMS: [ItemDef; {num_items}] = [\n")
        for row in item_defs:
            (iid, name, ms, md, fl, pb, rm, fnut, fsat, ces, cel, ad, aspd, adef, atgh, kbr, aslot, tk, tt, tspd, tdpb, ev, ft, cc) = row
            f.write(
                f"    ItemDef {{ id: {iid}, name: {rust_str(name)}, max_stack: {ms}, max_damage: {md}, "
                f"flags: {fl}, placed_block: {pb}, crafting_remainder: {rm}, "
                f"food_nutrition: {fnut}, food_saturation_x10: {fsat}, consume_effect_start: {ces}, consume_effect_len: {cel}, "
                f"attack_damage_x10: {ad}, attack_speed_x100: {aspd}, armor_defense: {adef}, armor_toughness_x10: {atgh}, "
                f"knockback_res_x100: {kbr}, armor_slot: {aslot}, tool_kind: {tk}, tool_tier: {tt}, "
                f"tool_speed_x10: {tspd}, tool_damage_per_block: {tdpb}, enchantability: {ev}, "
                f"fuel_ticks: {ft}, composter_chance_x100: {cc} }},\n"
            )
        f.write("];\n\n")

        sorted_inames = sorted((row[1], row[0]) for row in item_defs)
        f.write(f"pub static ITEM_NAMES: [(&str, u16); {len(sorted_inames)}] = [\n")
        for name, iid in sorted_inames:
            f.write(f"    ({rust_str(name)}, {iid}),\n")
        f.write("];\n\n")

        f.write(f"pub static CONSUME_EFFECTS: [ConsumeEffectDef; {len(consume_effects)}] = [\n")
        for (eid, dur, amp, prob) in consume_effects:
            f.write(f"    ConsumeEffectDef {{ effect_id: {eid}, duration_ticks: {dur}, amplifier: {amp}, probability_x1000: {prob} }},\n")
        f.write("];\n")

    # =========================================================================
    # 4. RECIPES (ALL 1,407 Official MC 1.21.8 Recipes -> Numeric + O(1) Indices!)
    # =========================================================================
    oneof_pool = []

    def encode_ing(ing) -> str:
        if ing is None:
            return "Ing::Empty"
        if isinstance(ing, str):
            if ing.startswith("#"):
                tname = ing[1:]
                if tname in item_tag_id:
                    return f"Ing::Tag({item_tag_id[tname]})"
                return "Ing::Empty"
            iid = item_name_to_id.get(strip_ns(ing))
            return f"Ing::Item({iid})" if iid else "Ing::Empty"
        if isinstance(ing, list):
            ids = []
            for x in ing:
                if isinstance(x, str):
                    if x.startswith("#"):
                        ids.extend(sorted(item_tag_sets.get(x[1:], set())))
                    else:
                        iid = item_name_to_id.get(strip_ns(x))
                        if iid:
                            ids.append(iid)
            ids = sorted(set(ids))
            if not ids:
                return "Ing::Empty"
            if len(ids) == 1:
                return f"Ing::Item({ids[0]})"
            start = len(oneof_pool)
            oneof_pool.extend(ids)
            return f"Ing::OneOf({start}, {min(255, len(ids))})"
        return "Ing::Empty"

    def expand_ing_items(ing) -> list[int]:
        if isinstance(ing, str):
            if ing.startswith("#"):
                return sorted(item_tag_sets.get(ing[1:], set()))
            iid = item_name_to_id.get(strip_ns(ing))
            return [iid] if iid else []
        if isinstance(ing, list):
            out = set()
            for x in ing:
                out.update(expand_ing_items(x))
            return sorted(out)
        return []

    shaped_by_dim = defaultdict(list)   # (w, h) -> list
    shapeless_by_len = defaultdict(list) # len -> list
    cooking_list = []                    # (station, ing_code, out_id, xp_x100, cook_ticks, expanded_items)
    stonecutting_list = []               # (ing_code, out_id, out_cnt, expanded_items)
    smithing_list = []                   # (template, base, addition, out_id)

    for rec in recipes_raw:
        rtype = rec.get("type", "")
        res = rec.get("result", {})
        out_id = item_name_to_id.get(strip_ns(res.get("id", "")), 0) if isinstance(res, dict) else 0
        out_cnt = int(res.get("count", 1)) if isinstance(res, dict) else 1

        if rtype == "minecraft:crafting_shaped" and out_id > 0:
            pat = rec.get("pattern", [])
            key = rec.get("key", {})
            h = len(pat)
            w = max((len(row) for row in pat), default=0)
            if 1 <= w <= 3 and 1 <= h <= 3:
                raw_grid = []
                valid = True
                min_x, max_x, min_y, max_y = w, -1, h, -1
                for ry, row in enumerate(pat):
                    r_cells = []
                    for cx in range(w):
                        ch = row[cx] if cx < len(row) else " "
                        if ch == " ":
                            r_cells.append("Ing::Empty")
                        else:
                            code = encode_ing(key.get(ch))
                            if code == "Ing::Empty":
                                valid = False
                            r_cells.append(code)
                            min_x = min(min_x, cx)
                            max_x = max(max_x, cx)
                            min_y = min(min_y, ry)
                            max_y = max(max_y, ry)
                    raw_grid.append(r_cells)
                if valid and max_x >= min_x and max_y >= min_y:
                    tw = max_x - min_x + 1
                    th = max_y - min_y + 1
                    cells = [raw_grid[ry][cx] for ry in range(min_y, max_y + 1) for cx in range(min_x, max_x + 1)]
                    shaped_by_dim[(tw, th)].append((tw, th, cells, out_id, min(64, out_cnt)))

        elif rtype == "minecraft:crafting_shapeless" and out_id > 0:
            ings = rec.get("ingredients", [])
            if 1 <= len(ings) <= 9:
                codes = [encode_ing(x) for x in ings]
                if all(c != "Ing::Empty" for c in codes):
                    shapeless_by_len[len(codes)].append((codes, out_id, min(64, out_cnt)))

        elif rtype in ("minecraft:smelting", "minecraft:blasting", "minecraft:smoking", "minecraft:campfire_cooking") and out_id > 0:
            st_idx = {
                "minecraft:smelting": 0,
                "minecraft:blasting": 1,
                "minecraft:smoking": 2,
                "minecraft:campfire_cooking": 3,
            }[rtype]
            ing = rec.get("ingredient")
            code = encode_ing(ing)
            xp100 = int(round(float(rec.get("experience", 0.0)) * 100.0))
            ticks = int(rec.get("cookingtime", 200 if st_idx == 0 else (100 if st_idx in (1, 2) else 600)))
            if code != "Ing::Empty":
                cooking_list.append((st_idx, code, out_id, xp100, ticks, expand_ing_items(ing)))

        elif rtype == "minecraft:stonecutting" and out_id > 0:
            ing = rec.get("ingredient")
            code = encode_ing(ing)
            if code != "Ing::Empty":
                stonecutting_list.append((code, out_id, min(64, out_cnt), expand_ing_items(ing)))

        elif rtype == "minecraft:smithing_transform" and out_id > 0:
            t_code = encode_ing(rec.get("template"))
            b_code = encode_ing(rec.get("base"))
            a_code = encode_ing(rec.get("addition"))
            if b_code != "Ing::Empty":
                smithing_list.append((t_code, b_code, a_code, out_id))

    # Flatten shaped recipes ordered by (w-1)*3 + (h-1) -> O(1) bucket slice!
    shaped_flat = []
    shaped_buckets = [(0, 0)] * 9
    for h in range(1, 4):
        for w in range(1, 4):
            bidx = (h - 1) * 3 + (w - 1)
            start = len(shaped_flat)
            shaped_flat.extend(shaped_by_dim[(w, h)])
            shaped_buckets[bidx] = (start, len(shaped_flat) - start)

    # Flatten shapeless recipes ordered by ingredient count 1..=9!
    shapeless_flat = []
    shapeless_buckets = [(0, 0)] * 10
    for cnt in range(1, 10):
        start = len(shapeless_flat)
        shapeless_flat.extend(shapeless_by_len[cnt])
        shapeless_buckets[cnt] = (start, len(shapeless_flat) - start)

    # Build O(1) inverted index for Cooking (4 stations x NUM_ITEMS -> u16 recipe_idx, 0xFFFF = none)
    cooking_index = [[65535] * num_items for _ in range(4)]
    for ridx, (st_idx, _, _, _, _, exp_items) in enumerate(cooking_list):
        for iid in exp_items:
            if 0 <= iid < num_items and cooking_index[st_idx][iid] == 65535:
                cooking_index[st_idx][iid] = ridx

    # Build O(1) inverted index for Stonecutting (item_id -> (start, len) into flat u16 array)
    sc_by_item = defaultdict(list)
    for ridx, (_, _, _, exp_items) in enumerate(stonecutting_list):
        for iid in exp_items:
            sc_by_item[iid].append(ridx)
    sc_flat_idx = []
    sc_ranges = [(0, 0)] * num_items
    for iid in range(num_items):
        lst = sc_by_item.get(iid)
        if lst:
            start = len(sc_flat_idx)
            sc_flat_idx.extend(lst)
            sc_ranges[iid] = (start, len(lst))

    with open(os.path.join(OUT_DIR, "recipes.rs"), "w", encoding="utf-8") as f:
        f.write("// AUTO-GENERATED by tools/gen_vanilla_data.py from ALL 1,407 official MC 1.21.8 recipes.\n\n")
        f.write("use crate::{CookingRecipeDef, Ing, ShapedRecipeDef, ShapelessRecipeDef, SmithingRecipeDef, StonecuttingRecipeDef};\n\n")
        f.write(f"pub static ONEOF_ITEMS: [u16; {len(oneof_pool)}] = [\n")
        for i in range(0, len(oneof_pool), 20):
            f.write("    " + ", ".join(str(x) for x in oneof_pool[i : i + 20]) + ",\n")
        f.write("];\n\n")

        f.write("pub static SHAPED_BUCKETS: [(u16, u16); 9] = [\n")
        for s, l in shaped_buckets:
            f.write(f"    ({s}, {l}),\n")
        f.write("];\n\n")

        f.write(f"pub static SHAPED_RECIPES: [ShapedRecipeDef; {len(shaped_flat)}] = [\n")
        for (w, h, cells, oid, ocnt) in shaped_flat:
            padded = cells + ["Ing::Empty"] * (9 - len(cells))
            f.write(
                f"    ShapedRecipeDef {{ width: {w}, height: {h}, pattern: [{', '.join(padded)}], "
                f"output_id: {oid}, output_count: {ocnt} }},\n"
            )
        f.write("];\n\n")

        f.write("pub static SHAPELESS_BUCKETS: [(u16, u16); 10] = [\n")
        for s, l in shapeless_buckets:
            f.write(f"    ({s}, {l}),\n")
        f.write("];\n\n")

        f.write(f"pub static SHAPELESS_RECIPES: [ShapelessRecipeDef; {len(shapeless_flat)}] = [\n")
        for (codes, oid, ocnt) in shapeless_flat:
            padded = codes + ["Ing::Empty"] * (9 - len(codes))
            f.write(
                f"    ShapelessRecipeDef {{ len: {len(codes)}, inputs: [{', '.join(padded)}], "
                f"output_id: {oid}, output_count: {ocnt} }},\n"
            )
        f.write("];\n\n")

        f.write(f"pub static COOKING_RECIPES: [CookingRecipeDef; {len(cooking_list)}] = [\n")
        for (st, code, oid, xp100, ticks, _) in cooking_list:
            f.write(f"    CookingRecipeDef {{ station: {st}, input: {code}, output_id: {oid}, xp_x100: {xp100}, cook_ticks: {ticks} }},\n")
        f.write("];\n\n")

        f.write(f"pub static COOKING_INDEX: [[u16; {num_items}]; 4] = [\n")
        for st in range(4):
            f.write("    [\n")
            row = cooking_index[st]
            for i in range(0, len(row), 20):
                f.write("        " + ", ".join(str(x) for x in row[i : i + 20]) + ",\n")
            f.write("    ],\n")
        f.write("];\n\n")

        f.write(f"pub static STONECUTTING_RECIPES: [StonecuttingRecipeDef; {len(stonecutting_list)}] = [\n")
        for (code, oid, ocnt, _) in stonecutting_list:
            f.write(f"    StonecuttingRecipeDef {{ input: {code}, output_id: {oid}, output_count: {ocnt} }},\n")
        f.write("];\n\n")

        f.write(f"pub static STONECUTTING_INDEX_POOL: [u16; {len(sc_flat_idx)}] = [\n")
        for i in range(0, len(sc_flat_idx), 20):
            f.write("    " + ", ".join(str(x) for x in sc_flat_idx[i : i + 20]) + ",\n")
        f.write("];\n\n")

        f.write(f"pub static STONECUTTING_RANGES: [(u16, u16); {num_items}] = [\n")
        for i in range(0, len(sc_ranges), 12):
            f.write("    " + ", ".join(f"({s}, {l})" for s, l in sc_ranges[i : i + 12]) + ",\n")
        f.write("];\n\n")

        f.write(f"pub static SMITHING_RECIPES: [SmithingRecipeDef; {len(smithing_list)}] = [\n")
        for (t_c, b_c, a_c, oid) in smithing_list:
            f.write(f"    SmithingRecipeDef {{ template: {t_c}, base: {b_c}, addition: {a_c}, output_id: {oid} }},\n")
        f.write("];\n")

    # =========================================================================
    # 5. ENTITIES (ALL 151 MC 1.21.8 Entities + Compositional Goals + 102 Loot Tables!)
    # =========================================================================
    undead_set = entity_tag_sets.get("minecraft:undead", set())
    arthropod_set = entity_tag_sets.get("minecraft:arthropod", set())
    aquatic_set = entity_tag_sets.get("minecraft:aquatic", set())
    illager_set = entity_tag_sets.get("minecraft:illager", set())
    fall_immune_set = entity_tag_sets.get("minecraft:fall_damage_immune", set())

    FLYING_MOBS = {
        "bat", "bee", "blaze", "ghast", "happy_ghast", "parrot", "phantom", "vex",
        "wither", "ender_dragon", "allay", "breeze",
    }
    CLIMBER_MOBS = {"spider", "cave_spider"}
    WATER_SENSITIVE_MOBS = {"enderman", "blaze", "strider", "snow_golem"}
    DAYLIGHT_BURN_MOBS = {"zombie", "zombie_villager", "drowned", "skeleton", "stray", "bogged", "phantom"}
    NEUTRAL_MOBS = {
        "bee", "dolphin", "enderman", "fox", "goat", "iron_golem", "llama", "trader_llama",
        "panda", "piglin", "polar_bear", "pufferfish", "spider", "cave_spider", "wolf", "zombified_piglin",
    }
    TAMEABLE_MOBS = {"wolf", "cat", "parrot", "horse", "donkey", "mule", "llama", "camel", "axolotl"}
    AVOID_PLAYER_MOBS = {"ocelot", "cat", "fox", "rabbit"}
    NETHER_MOBS = {
        "blaze", "ghast", "hoglin", "magma_cube", "piglin", "piglin_brute", "strider",
        "wither_skeleton", "zoglin", "zombified_piglin",
    }
    BOW_MOBS = {"skeleton", "stray", "bogged", "illusioner"}
    CROSSBOW_MOBS = {"pillager", "piglin"}
    FIREBALL_MOBS = {"blaze", "ghast"}
    TRIDENT_MOBS = {"drowned"}
    BREED_TAGS = {
        "cow": "minecraft:cow_food", "mooshroom": "minecraft:cow_food",
        "pig": "minecraft:pig_food", "chicken": "minecraft:chicken_food",
        "sheep": "minecraft:sheep_food", "wolf": "minecraft:wolf_food",
        "cat": "minecraft:cat_food", "horse": "minecraft:horse_food",
        "donkey": "minecraft:horse_food", "bee": "minecraft:bee_food",
        "rabbit": "minecraft:rabbit_food", "goat": "minecraft:cow_food",
    }
    SPECIAL_HOOKS = {
        "creeper": "SpecialHook::Creeper",
        "enderman": "SpecialHook::Enderman",
        "slime": "SpecialHook::Slime",
        "magma_cube": "SpecialHook::MagmaCube",
        "ghast": "SpecialHook::Ghast",
        "blaze": "SpecialHook::Blaze",
        "iron_golem": "SpecialHook::IronGolem",
        "snow_golem": "SpecialHook::SnowGolem",
        "villager": "SpecialHook::Villager",
        "wandering_trader": "SpecialHook::Villager",
        "wolf": "SpecialHook::Wolf",
        "sheep": "SpecialHook::Sheep",
        "bee": "SpecialHook::Bee",
        "warden": "SpecialHook::Warden",
        "ender_dragon": "SpecialHook::EnderDragon",
        "wither": "SpecialHook::Wither",
        "breeze": "SpecialHook::Breeze",
        "shulker": "SpecialHook::Shulker",
        "phantom": "SpecialHook::Phantom",
    }

    entity_loot_all = []
    entity_defs = []

    for eid in range(num_entities):
        pair = ents_by_id.get(eid)
        if pair is None:
            continue
        name, info = pair
        pe = pumpkin_entities.get(name, {})
        attr_map = {}
        for d in pe.get("attributes", []):
            if isinstance(d, dict):
                for ak, av in d.items():
                    attr_map[ak] = float(av)

        is_mob = bool(info.get("mob", False))
        cat_str = str(info.get("category", "MISC")).upper()
        cat_enum = {
            "MONSTER": "MobCategory::Monster",
            "CREATURE": "MobCategory::Creature",
            "AMBIENT": "MobCategory::Ambient",
            "WATER_CREATURE": "MobCategory::WaterCreature",
            "UNDERGROUND_WATER_CREATURE": "MobCategory::UndergroundWater",
            "WATER_AMBIENT": "MobCategory::WaterAmbient",
            "AXOLOTLS": "MobCategory::Axolotls",
        }.get(cat_str, "MobCategory::Misc")

        hp = float(info.get("max_health") or attr_map.get("max_health") or 20.0)
        dim = info.get("dimension", [0.6, 1.8])
        w = float(dim[0]) if len(dim) > 0 else 0.6
        h = float(dim[1]) if len(dim) > 1 else 1.8
        eye = float(info.get("eye_height", h * 0.85))
        spd = float(attr_map.get("movement_speed", 0.25))
        atk = float(attr_map.get("attack_damage", 0.0))
        armor = float(attr_map.get("armor", 0.0))
        follow = float(attr_map.get("follow_range", 16.0))
        kb_res = float(attr_map.get("knockback_resistance", 0.0))
        xp = int(pe.get("experience_reward", 5 if cat_str == "MONSTER" else (2 if is_mob else 0)))
        if name == "ender_dragon":
            xp = 250
        elif name == "wither":
            xp = 50

        ef = 0
        if is_mob:
            ef |= EF_MOB
        if info.get("attackable", False):
            ef |= EF_ATTACKABLE
        if info.get("summonable", False):
            ef |= EF_SUMMONABLE
        if info.get("fire_immune", False):
            ef |= EF_FIRE_IMMUNE
        if eid in undead_set:
            ef |= EF_UNDEAD
        if eid in arthropod_set:
            ef |= EF_ARTHROPOD
        if eid in aquatic_set or cat_str in ("WATER_CREATURE", "WATER_AMBIENT", "UNDERGROUND_WATER_CREATURE", "AXOLOTLS"):
            ef |= EF_AQUATIC
        if eid in illager_set:
            ef |= EF_ILLAGER
        if eid in fall_immune_set or name in FLYING_MOBS:
            ef |= EF_FALL_IMMUNE
        if name in FLYING_MOBS:
            ef |= EF_FLYING
        if name in CLIMBER_MOBS:
            ef |= EF_CLIMBER
        if name in WATER_SENSITIVE_MOBS:
            ef |= EF_WATER_SENSITIVE
        if name in DAYLIGHT_BURN_MOBS:
            ef |= EF_BURNS_IN_DAYLIGHT
        if name in BREED_TAGS:
            ef |= EF_CAN_BREED
        if name in TAMEABLE_MOBS:
            ef |= EF_TAMEABLE
        if name in NETHER_MOBS:
            ef |= EF_NETHER_NATIVE
        if name in ("ender_dragon", "wither", "warden", "elder_guardian"):
            ef |= EF_BOSS
        if name in NEUTRAL_MOBS:
            ef |= EF_NEUTRAL
        elif is_mob and (cat_str == "MONSTER" or pe.get("is_enemy", False)):
            ef |= EF_HOSTILE
        elif is_mob:
            ef |= EF_PASSIVE
        if name in BOW_MOBS or name in CROSSBOW_MOBS or name in FIREBALL_MOBS or name in TRIDENT_MOBS or name in ("breeze", "shulker", "witch", "snow_golem", "wither", "evoker"):
            ef |= EF_RANGED

        # Compose reusable AI goals purely from traits & families!
        goals = 0
        if is_mob:
            if not (ef & EF_AQUATIC) and not (ef & EF_FLYING):
                goals |= G_FLOAT_SWIM
            goals |= G_LOOK_AT_PLAYER
            if ef & EF_FLYING:
                goals |= G_FLY_WANDER
            elif ef & EF_AQUATIC:
                goals |= G_SWIM_WANDER
            else:
                goals |= G_RANDOM_STROLL

            if ef & EF_PASSIVE:
                goals |= G_PANIC_FLEE
                if ef & EF_CAN_BREED:
                    goals |= G_TEMPT_FOOD
                if name in AVOID_PLAYER_MOBS:
                    goals |= G_AVOID_PLAYER
            if ef & EF_NEUTRAL:
                goals |= G_NEUTRAL_ANGER
                if atk > 0.0:
                    goals |= G_MELEE_ATTACK
            if ef & EF_HOSTILE:
                if name == "creeper":
                    goals |= G_SWELL_EXPLODE
                elif name in BOW_MOBS:
                    goals |= G_RANGED_BOW
                elif name in CROSSBOW_MOBS:
                    goals |= G_RANGED_CROSSBOW
                elif name in FIREBALL_MOBS:
                    goals |= G_RANGED_FIREBALL
                elif name in TRIDENT_MOBS:
                    goals |= G_RANGED_TRIDENT | G_MELEE_ATTACK
                elif name == "breeze":
                    goals |= G_RANGED_WIND
                elif name == "warden":
                    goals |= G_MELEE_ATTACK | G_SONIC_BOOM
                elif name == "wither":
                    goals |= G_BOSS_WITHER | G_RANGED_FIREBALL
                elif name == "ender_dragon":
                    goals |= G_BOSS_DRAGON
                elif name == "phantom":
                    goals |= G_PHANTOM_SWOOP | G_MELEE_ATTACK
                else:
                    goals |= G_MELEE_ATTACK
                if name in CLIMBER_MOBS:
                    goals |= G_SPIDER_LEAP
            if name == "enderman":
                goals |= G_ENDERMAN_TELEPORT
            if name in ("slime", "magma_cube"):
                goals |= G_SLIME_HOP_SPLIT | G_MELEE_ATTACK
            if name == "iron_golem":
                goals |= G_IRON_GOLEM_DEFEND | G_MELEE_ATTACK
            if name in ("villager", "wandering_trader"):
                goals |= G_VILLAGER_SOCIAL

        hook = SPECIAL_HOOKS.get(name, "SpecialHook::None")
        btag_name = BREED_TAGS.get(name)
        btag = item_tag_id[btag_name] if btag_name and btag_name in item_tag_id else 65535

        # Compile official entity loot table from paper-1.21.8.jar (or entities.json)!
        lt_start = len(entity_loot_all)
        lt_json = jar_entity_loots.get(name) or info.get("loot_table")
        entries = extract_loot_entries(lt_json, item_name_to_id)
        entity_loot_all.extend(entries)
        lt_len = len(entries)

        entity_defs.append((
            eid, name, cat_enum, hp, w, h, eye, spd, atk, armor, follow, kb_res,
            ef, goals, hook, btag, min(255, xp), lt_start, lt_len,
        ))

    entity_defs.sort(key=lambda x: x[0])
    with open(os.path.join(OUT_DIR, "entities.rs"), "w", encoding="utf-8") as f:
        f.write("// AUTO-GENERATED by tools/gen_vanilla_data.py from ALL 151 official MC 1.21.8 entities.\n\n")
        f.write("use crate::{EntityTypeDef, LootEntryDef, MobCategory, SpecialHook};\n\n")
        f.write(f"pub const NUM_ENTITIES: usize = {len(entity_defs)};\n\n")
        f.write(f"pub static ENTITY_TYPES: [EntityTypeDef; {len(entity_defs)}] = [\n")
        for row in entity_defs:
            (eid, name, cat, hp, w, h, eye, spd, atk, arm, fol, kbr, ef, goals, hook, btag, xp, ls, ll) = row
            f.write(
                f"    EntityTypeDef {{ id: {eid}, name: {rust_str(name)}, category: {cat}, "
                f"max_health: {hp:.1}_f32, width: {w:.3}_f32, height: {h:.3}_f32, eye_height: {eye:.3}_f32, "
                f"move_speed: {spd:.3}_f32, attack_damage: {atk:.2}_f32, armor: {arm:.1}_f32, "
                f"follow_range: {fol:.1}_f32, knockback_res: {kbr:.2}_f32, flags: 0x{ef:08x}, "
                f"goals: 0x{goals:08x}, special_hook: {hook}, breed_tag: {btag}, xp_reward: {xp}, "
                f"loot_start: {ls}, loot_len: {ll} }},\n"
            )
        f.write("];\n\n")

        sorted_enames = sorted((row[1], row[0]) for row in entity_defs)
        f.write(f"pub static ENTITY_NAMES: [(&str, u16); {len(sorted_enames)}] = [\n")
        for name, eid in sorted_enames:
            f.write(f"    ({rust_str(name)}, {eid}),\n")
        f.write("];\n\n")

        f.write(f"pub static ENTITY_LOOT_ENTRIES: [LootEntryDef; {len(entity_loot_all)}] = [\n")
        for (iid, mn, mx, ch, fl) in entity_loot_all:
            f.write(f"    LootEntryDef {{ item_id: {iid}, min_count: {mn}, max_count: {mx}, chance_x1000: {ch}, flags: {fl} }},\n")
        f.write("];\n")

    # =========================================================================
    # 6. ENCHANTMENTS (42), STATUS EFFECTS (39), POTIONS & BREWING, DAMAGE TYPES
    # =========================================================================
    ench_list = sorted(enchants_raw.items(), key=lambda kv: kv[0])
    potion_list = sorted(potions_raw.items(), key=lambda kv: int(kv[1]["id"]))
    potion_name_to_id = {k: int(v["id"]) for k, v in potion_list}

    # Build damage type tag masks
    DMG_TAG_BITS = [
        ("minecraft:bypasses_armor", 0),
        ("minecraft:bypasses_shield", 1),
        ("minecraft:bypasses_invulnerability", 2),
        ("minecraft:bypasses_effects", 3),
        ("minecraft:bypasses_enchantments", 4),
        ("minecraft:is_fire", 5),
        ("minecraft:is_explosion", 6),
        ("minecraft:is_fall", 7),
        ("minecraft:is_drowning", 8),
        ("minecraft:is_projectile", 9),
        ("minecraft:is_freezing", 10),
        ("minecraft:no_knockback", 11),
        ("minecraft:is_player_attack", 12),
    ]
    dmg_list = sorted(damage_raw.items(), key=lambda kv: int(kv[1]["id"]))

    potion_effs_pool = []
    potion_defs = []
    for pname, pinfo in potion_list:
        pid = int(pinfo["id"])
        pstart = len(potion_effs_pool)
        for pe in pinfo.get("effects", []):
            en = strip_ns(pe.get("effect_type", ""))
            if en in effect_name_to_id:
                potion_effs_pool.append((
                    effect_name_to_id[en],
                    int(pe.get("duration", 0)),
                    int(pe.get("amplifier", 0)),
                ))
        potion_defs.append((pid, pname, pstart, len(potion_effs_pool) - pstart))

    brew_defs = []
    for br in brewing_raw.get("potion_recipes", []):
        fr = potion_name_to_id.get(strip_ns(br.get("from", "")))
        to = potion_name_to_id.get(strip_ns(br.get("to", "")))
        for ing in br.get("ingredient", []):
            iid = item_name_to_id.get(strip_ns(ing))
            if fr is not None and to is not None and iid:
                brew_defs.append((fr, iid, to))

    with open(os.path.join(OUT_DIR, "combat_data.rs"), "w", encoding="utf-8") as f:
        f.write("// AUTO-GENERATED by tools/gen_vanilla_data.py from official MC 1.21.8 combat/magic data.\n\n")
        f.write("use crate::{BrewingRecipeDef, DamageTypeDef, EnchantmentDef, PotionDef, PotionEffectDef, StatusEffectDef};\n\n")

        # Enchantments
        f.write(f"pub static ENCHANTMENTS: [EnchantmentDef; {len(ench_list)}] = [\n")
        for idx, (ename, einfo) in enumerate(ench_list):
            cname = strip_ns(ename)
            sup = einfo.get("supported_items", "")
            sup_tag = item_tag_id[sup[1:]] if isinstance(sup, str) and sup.startswith("#") and sup[1:] in item_tag_id else 65535
            slot_mask = 0
            for sl in einfo.get("slots", []):
                slot_mask |= {
                    "any": 0x3F, "mainhand": 1, "offhand": 2, "hand": 3,
                    "feet": 4, "legs": 8, "chest": 16, "head": 32, "armor": 60,
                }.get(sl, 0)
            f.write(
                f"    EnchantmentDef {{ id: {idx}, name: {rust_str(cname)}, "
                f"max_level: {int(einfo.get('max_level', 1))}, weight: {int(einfo.get('weight', 1))}, "
                f"anvil_cost: {int(einfo.get('anvil_cost', 1))}, "
                f"min_cost_base: {int(einfo.get('min_cost', {}).get('base', 1))}, "
                f"min_cost_per_lvl: {int(einfo.get('min_cost', {}).get('per_level_above_first', 10))}, "
                f"supported_items_tag: {sup_tag}, slots_mask: {slot_mask} }},\n"
            )
        f.write("];\n\n")

        # Status Effects (ALL 39!)
        f.write(f"pub static STATUS_EFFECTS: [StatusEffectDef; {num_effects}] = [\n")
        for eid in range(num_effects):
            ename, einfo = effects_by_id[eid]
            cat_n = {"BENEFICIAL": 0, "HARMFUL": 1, "NEUTRAL": 2}.get(einfo.get("category", "NEUTRAL"), 2)
            spd_mod, dmg_mod, aspd_mod, hp_mod = 0.0, 0.0, 0.0, 0.0
            for am in einfo.get("attribute_modifiers", []):
                at = strip_ns(am.get("attribute", ""))
                bv = float(am.get("baseValue", 0.0))
                if at == "movement_speed":
                    spd_mod += bv
                elif at == "attack_damage":
                    dmg_mod += bv
                elif at == "attack_speed":
                    aspd_mod += bv
                elif at == "max_health":
                    hp_mod += bv
            inst = ename in ("instant_health", "instant_damage", "saturation")
            f.write(
                f"    StatusEffectDef {{ id: {eid}, name: {rust_str(ename)}, category: {cat_n}, "
                f"instantaneous: {'true' if inst else 'false'}, color: {int(einfo.get('color', 0))}, "
                f"speed_mult_per_lvl: {spd_mod:.3}_f32, attack_dmg_per_lvl: {dmg_mod:.2}_f32, "
                f"attack_spd_mult_per_lvl: {aspd_mod:.3}_f32, max_health_per_lvl: {hp_mod:.1}_f32 }},\n"
            )
        f.write("];\n\n")

        # Potions & Brewing
        f.write(f"pub static POTION_EFFECTS: [PotionEffectDef; {len(potion_effs_pool)}] = [\n")
        for (eid, dur, amp) in potion_effs_pool:
            f.write(f"    PotionEffectDef {{ effect_id: {eid}, duration_ticks: {dur}, amplifier: {amp} }},\n")
        f.write("];\n\n")

        f.write(f"pub static POTIONS: [PotionDef; {len(potion_defs)}] = [\n")
        for (pid, pname, ps, pl) in potion_defs:
            f.write(f"    PotionDef {{ id: {pid}, name: {rust_str(pname)}, effect_start: {ps}, effect_len: {pl} }},\n")
        f.write("];\n\n")

        f.write(f"pub static BREWING_RECIPES: [BrewingRecipeDef; {len(brew_defs)}] = [\n")
        for (fr, iid, to) in brew_defs:
            f.write(f"    BrewingRecipeDef {{ from_potion: {fr}, ingredient_item: {iid}, to_potion: {to} }},\n")
        f.write("];\n\n")

        # Damage Types
        f.write(f"pub static DAMAGE_TYPES: [DamageTypeDef; {len(dmg_list)}] = [\n")
        for dname, dinfo in dmg_list:
            did = int(dinfo["id"])
            mask = 0
            for tname, bit in DMG_TAG_BITS:
                vals = damage_tags_src.get(tname, [])
                if dname in [strip_ns(v) for v in vals]:
                    mask |= 1 << bit
            exh = float(dinfo.get("components", {}).get("exhaustion", 0.1))
            f.write(
                f"    DamageTypeDef {{ id: {did}, name: {rust_str(dname)}, exhaustion: {exh:.2}_f32, tag_mask: 0x{mask:08x} }},\n"
            )
        f.write("];\n")

    print(
        f"Generated crates/atomic-data/src/generated/ successfully!\n"
        f"  Blocks: {num_blocks} ({num_states} states, {len(block_loot_all)} loot entries)\n"
        f"  Items:  {num_items} ({len(consume_effects)} consume effects, {len(fuels_map)} fuels)\n"
        f"  Tags:   {len(block_tag_names)} block, {len(item_tag_names)} item, {len(entity_tag_names)} entity\n"
        f"  Recipes:{len(shaped_flat)} shaped, {len(shapeless_flat)} shapeless, {len(cooking_list)} cooking, "
        f"{len(stonecutting_list)} stonecutting, {len(smithing_list)} smithing\n"
        f"  Entities:{len(entity_defs)} types ({len(entity_loot_all)} loot entries)\n"
        f"  Magic:  {len(ench_list)} enchantments, {num_effects} effects, {len(potion_defs)} potions, {len(brew_defs)} brewing, {len(dmg_list)} damage types"
    )


if __name__ == "__main__":
    main()
