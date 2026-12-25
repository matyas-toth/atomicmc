"""Pack the loot tables, enchantments and their tags of the vanilla datapack into the archive embedded
by `atomic-world` (`vdata.rs`): zlib of `u16 path length, path, u32 length, bytes` records, minified
JSON without `minecraft:` prefixes.

Usage: python tools/gen_vanilla_pack.py
"""
import json
import os
import zlib

from gen_worldgen_pack import DATA, files, records

DIRS = ["loot_table", "enchantment", "enchantment_provider", "instrument", "tags/enchantment", "tags/instrument", "tags/item", "trial_spawner"]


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
    equip, rarity = {}, {}
    for name, d in items.items():
        c = d["components"]
        if e := c.get("minecraft:equippable"):
            equip[strip(name)] = [e["slot"], strip(e.get("equip_sound", "minecraft:item.armor.equip_generic"))]
        if c.get("minecraft:rarity", "common") != "common":
            rarity[strip(name)] = c["minecraft:rarity"]
    entries.append(("item_equip", json.dumps(equip, separators=(",", ":")).encode()))
    entries.append(("item_rarity", json.dumps(rarity, separators=(",", ":")).encode()))
    raw = records(entries)
    body = zlib.compress(raw, 9)
    with open(OUT, "wb") as f:
        f.write(body)
    print(len(entries), "files", len(raw), "bytes,", len(body), "packed")
