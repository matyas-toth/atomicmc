"""Pack the loot tables, enchantments and their tags of the vanilla datapack into the archive embedded
by `atomic-world` (`vdata.rs`): zlib of `u16 path length, path, u32 length, bytes` records, minified
JSON without `minecraft:` prefixes.

Usage: python tools/gen_vanilla_pack.py
"""
import json
import os
import zlib

import gen_advancements
import gen_trades
from gen_worldgen_pack import DATA, files, records

DIRS = ["loot_table", "enchantment", "enchantment_provider", "instrument", "tags/enchantment", "tags/instrument", "tags/item", "tags/banner_pattern", "tags/damage_type", "trial_spawner", "jukebox_song", "painting_variant", "tags/painting_variant"]


def strip(v):
    """Drop the `minecraft:` prefix of ids, in keys too."""
    if isinstance(v, dict):
        return {strip(k): strip(x) for k, x in v.items()}
    if isinstance(v, list):
        return [strip(x) for x in v]
    return v.replace("minecraft:", "") if isinstance(v, str) and v.startswith(("minecraft:", "#minecraft:")) else v


OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "crates", "atomic-world", "src", "data", "vanilla.bin")

if __name__ == "__main__":
    entries = []
    for d in DIRS:
        for path, p in files(os.path.join(DATA, *d.split("/")), ".json"):
            with open(p, encoding="utf8") as f:
                entries.append((path, json.dumps(strip(json.load(f)), separators=(",", ":")).encode()))
    # Attribute modifiers of items: [attribute, amount, operation, id, slot]
    with open(os.path.join(DATA, "..", "..", "..", "paper-reports", "gen", "reports", "items.json"), encoding="utf8") as f:
        items = json.load(f)
    mods = {}
    for name, d in items.items():
        l = d["components"].get("minecraft:attribute_modifiers")
        if l:
            mods[strip(name)] = [[strip(m["type"]), m["amount"], m["operation"], m["id"], m["slot"]] for m in l]
    entries.append(("item_attributes", json.dumps(mods, separators=(",", ":")).encode()))
    def tag_values(ref, reg="item"):
        with open(os.path.join(DATA, "tags", *reg.split("/"), strip(ref.lstrip("#")) + ".json"), encoding="utf8") as f:
            vals = [v if isinstance(v, str) else v["id"] for v in json.load(f)["values"]]
        return [x for v in vals for x in (tag_values(v, reg) if v.startswith("#") else [strip(v)])]

    # What an anvil accepts, patterns for the loom, armor trims and the English names items have on a server.
    repair, patterns, trims = {}, {}, {}
    for name, d in items.items():
        c = d["components"]
        if r := c.get("minecraft:repairable"):
            r = r["items"]
            repair[strip(name)] = tag_values(r) if isinstance(r, str) and r.startswith("#") else [strip(x) for x in ([r] if isinstance(r, str) else r)]
        if p := c.get("minecraft:provides_banner_patterns"):
            patterns[strip(name)] = strip(p.lstrip("#"))
        if m := c.get("minecraft:provides_trim_material"):
            trims[strip(name)] = strip(m)
    with open(os.path.join(DATA, "..", "..", "assets", "minecraft", "lang", "en_us.json"), encoding="utf8") as f:
        lang = json.load(f)
    names = {strip(n): lang.get(d["components"]["minecraft:item_name"].get("translate", ""), "") for n, d in items.items() if isinstance(d["components"].get("minecraft:item_name"), dict)}
    for k, v in (("item_repair", repair), ("item_patterns", patterns), ("trim_materials", trims), ("item_names", names)):
        entries.append((k, json.dumps(v, separators=(",", ":")).encode()))
    # Cooking recipes by name: the item each kind of furnace takes.
    cooking = {}
    for path, p in files(os.path.join(DATA, "recipe"), ".json"):
        with open(p, encoding="utf8") as f:
            r = strip(json.load(f))
        if r["type"] in ("smelting", "blasting", "smoking"):
            v = r["ingredient"]
            v = tag_values(v)[0] if isinstance(v, str) and v.startswith("#") else v[0] if isinstance(v, list) else v
            row = [None, None, None]
            row[("smelting", "blasting", "smoking").index(r["type"])] = v
            cooking[path.split("/")[-1]] = row
    entries.append(("cooking_recipes", json.dumps(cooking, separators=(",", ":")).encode()))
    equip, rarity = {}, {}
    for name, d in items.items():
        c = d["components"]
        if e := c.get("minecraft:equippable"):
            # slot, sound, who may wear it, can be sheared, sound of that, put on by using it on a mob
            who = e.get("allowed_entities")
            if isinstance(who, str):
                who = tag_values(who, "entity_type") if who.startswith("#") else [who]
            equip[strip(name)] = [e["slot"], strip(e.get("equip_sound", "minecraft:item.armor.equip_generic")), who and strip(who),
                                  e.get("can_be_sheared", False), strip(e.get("shearing_sound", "minecraft:item.shears.snip")), e.get("equip_on_interact", False)]
        if c.get("minecraft:rarity", "common") != "common":
            rarity[strip(name)] = c["minecraft:rarity"]
    entries.append(("item_equip", json.dumps(equip, separators=(",", ":")).encode()))
    # What items are by themselves, without what every item has, and how they are called and look
    plain = {"max_stack_size": 64, "repair_cost": 0, "rarity": "common", "lore": [], "enchantments": {}, "attribute_modifiers": [], "tooltip_display": {},
             "break_sound": "minecraft:entity.item.break"}
    own = {}
    for name, d in items.items():
        c = {k[10:]: v for k, v in d["components"].items()}
        own[strip(name)] = {k: v for k, v in c.items() if k not in ("item_model", "item_name") and (k not in plain or v != plain[k])}
    entries.append(("item_components", json.dumps(own, separators=(",", ":")).encode()))
    # Durability an attack costs
    weapon = {strip(n): d["components"]["minecraft:weapon"].get("item_damage_per_attack", 1) for n, d in items.items() if "minecraft:weapon" in d["components"]}
    entries.append(("item_weapon", json.dumps(weapon, separators=(",", ":")).encode()))
    entries.append(("villager_trades", json.dumps(gen_trades.trades(), separators=(",", ":")).encode()))
    recipes = []
    for path, p in files(os.path.join(DATA, "recipe"), ".json"):
        with open(p, encoding="utf8") as f:
            recipes.append([path.split("/")[-1], strip(json.load(f))])
    entries.append(("recipes", json.dumps(sorted(recipes, key=lambda r: r[0]), separators=(",", ":")).encode()))
    entries.append(("advancements", json.dumps(gen_advancements.table(DATA, strip), separators=(",", ":")).encode()))
    entries.append(("item_rarity", json.dumps(rarity, separators=(",", ":")).encode()))
    raw = records(entries)
    body = zlib.compress(raw, 9)
    with open(OUT, "wb") as f:
        f.write(body)
    print(len(entries), "files", len(raw), "bytes,", len(body), "packed")
