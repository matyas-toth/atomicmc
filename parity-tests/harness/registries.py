"""MC 1.21.8 official extracted registries loader (read-only reference tables).

Loads `.research/upstreams/ferrumc/assets/extracted/*.json` once per process
to map Protocol 772 numeric IDs <-> canonical `minecraft:*` names and to
drive registry-based parity scenario generation.
"""

from __future__ import annotations

import functools
import json
import os
import sys
from typing import Any

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.join(REPO_ROOT, "tools", "dev"))
from research_dir import RESEARCH  # noqa: E402

EXTRACTED_DIR = os.path.join(RESEARCH, "upstreams", "ferrumc", "assets", "extracted")


def _load_json(filename: str) -> Any:
    path = os.path.join(EXTRACTED_DIR, filename)
    with open(path, "r", encoding="utf-8") as f:
        return json.load(f)


def strip_ns(name: str) -> str:
    return name[10:] if name.startswith("minecraft:") else name


class RegistryCatalog:
    """Immutable MC 1.21.8 registry catalog for decoding and generation."""

    def __init__(self) -> None:
        blocks_raw = _load_json("blocks.json")["blocks"]
        props_raw = _load_json("properties.json")
        props_by_hash = {int(p["hash_key"]): p for p in props_raw}

        self.blocks_by_id: dict[int, dict[str, Any]] = {}
        self.blocks_by_name: dict[str, dict[str, Any]] = {}
        self.state_to_block_name: dict[int, str] = {}
        self.state_to_canonical: dict[int, str] = {}
        self.default_state_by_block: dict[str, int] = {}

        for b in blocks_raw:
            bid = int(b["id"])
            bname = strip_ns(b["name"])
            self.blocks_by_id[bid] = b
            self.blocks_by_name[bname] = b
            self.default_state_by_block[bname] = int(b["default_state_id"])

            # Reconstruct exact Cartesian property strings for every block state
            prop_defs = []
            for h in b.get("properties", []):
                p = props_by_hash[int(h)]
                pname = p["serialized_name"]
                if p.get("type") == "boolean":
                    vals = ["true", "false"]
                elif p.get("type") == "int" or ("min" in p and "max" in p):
                    vals = [str(v) for v in range(int(p["min"]), int(p["max"]) + 1)]
                else:
                    vals = list(p.get("values", []))
                prop_defs.append((pname, vals))

            states = b.get("states", [])
            strides = []
            acc = 1
            for _, vals in reversed(prop_defs):
                strides.append(acc)
                acc *= max(1, len(vals))
            strides.reverse()

            for idx, st in enumerate(states):
                sid = int(st["id"])
                self.state_to_block_name[sid] = bname
                if not prop_defs:
                    self.state_to_canonical[sid] = f"minecraft:{bname}"
                else:
                    parts = []
                    for (pname, vals), stride in zip(prop_defs, strides):
                        v = vals[(idx // stride) % len(vals)] if vals else ""
                        parts.append(f"{pname}={v}")
                    self.state_to_canonical[sid] = f"minecraft:{bname}[{','.join(parts)}]"

        # Items
        items_raw = _load_json("items.json")
        self.items_by_id: dict[int, str] = {}
        self.items_by_name: dict[str, int] = {}
        self.item_defs: dict[str, dict[str, Any]] = {}
        if isinstance(items_raw, dict):
            for k, v in items_raw.items():
                iname = strip_ns(k)
                iid = int(v["id"])
                self.items_by_id[iid] = iname
                self.items_by_name[iname] = iid
                self.item_defs[iname] = v
        else:
            for v in items_raw:
                iname = strip_ns(v["name"])
                iid = int(v["id"])
                self.items_by_id[iid] = iname
                self.items_by_name[iname] = iid
                self.item_defs[iname] = v

        # Entities
        entities_raw = _load_json("entities.json")
        self.entities_by_id: dict[int, str] = {}
        self.entities_by_name: dict[str, int] = {}
        self.entity_defs: dict[str, dict[str, Any]] = {}
        if isinstance(entities_raw, dict):
            for k, v in entities_raw.items():
                ename = strip_ns(k)
                eid = int(v["id"])
                self.entities_by_id[eid] = ename
                self.entities_by_name[ename] = eid
                self.entity_defs[ename] = v
        else:
            for v in entities_raw:
                ename = strip_ns(v["name"])
                eid = int(v["id"])
                self.entities_by_id[eid] = ename
                self.entities_by_name[ename] = eid
                self.entity_defs[ename] = v

        # Data components
        dc_raw = _load_json("data_component.json")
        self.component_by_id: dict[int, str] = {int(v): strip_ns(k) for k, v in dc_raw.items()}

        # Effects
        eff_raw = _load_json("effect.json")
        self.effects_by_id: dict[int, str] = {}
        self.effects_by_name: dict[str, int] = {}
        if isinstance(eff_raw, dict):
            for k, v in eff_raw.items():
                ename = strip_ns(k)
                eid = int(v["id"])
                self.effects_by_id[eid] = ename
                self.effects_by_name[ename] = eid

        # Enchantments
        ench_raw = _load_json("enchantments.json")
        self.enchants: dict[str, dict[str, Any]] = {}
        self.enchants_by_id: dict[int, str] = {}
        if isinstance(ench_raw, dict):
            for idx, (k, v) in enumerate(sorted(ench_raw.items())):
                ename = strip_ns(k)
                eid = int(v.get("id", idx))
                self.enchants[ename] = v
                self.enchants_by_id[eid] = ename

        # Damage types
        dmg_raw = _load_json("damage_type.json")
        self.damage_types_by_id: dict[int, str] = {}
        self.damage_types: dict[str, dict[str, Any]] = {}
        if isinstance(dmg_raw, dict):
            for k, v in dmg_raw.items():
                dname = strip_ns(k)
                did = int(v["id"])
                self.damage_types_by_id[did] = dname
                self.damage_types[dname] = v

        # Attributes
        attr_raw = _load_json("attributes.json")
        self.attributes_by_id: dict[int, str] = {}
        if isinstance(attr_raw, dict):
            for k, v in attr_raw.items():
                aname = strip_ns(k)
                aid = int(v["id"]) if isinstance(v, dict) else int(v)
                self.attributes_by_id[aid] = aname
        elif isinstance(attr_raw, list):
            for idx, v in enumerate(attr_raw):
                if isinstance(v, dict):
                    self.attributes_by_id[int(v.get("id", idx))] = strip_ns(v["name"])
                else:
                    self.attributes_by_id[idx] = strip_ns(str(v))

        # Biomes
        biome_raw = _load_json("biome.json")
        self.biomes_by_id: dict[int, str] = {}
        if isinstance(biome_raw, dict):
            for k, v in biome_raw.items():
                bname = strip_ns(k)
                bid = int(v["id"]) if isinstance(v, dict) else int(v)
                self.biomes_by_id[bid] = bname
        elif isinstance(biome_raw, list):
            for idx, v in enumerate(biome_raw):
                if isinstance(v, dict):
                    self.biomes_by_id[int(v.get("id", idx))] = strip_ns(v["name"])

        # Recipes & Tags & Fuels
        self.recipes_raw = _load_json("recipes.json")
        self.tags_raw = _load_json("tags.json")
        self.fuels_raw = _load_json("fuels.json")
        self.potions_raw = _load_json("potion.json")
        self.brewing_raw = _load_json("potion_brewing.json")

    def state_name(self, state_id: int) -> str:
        return self.state_to_canonical.get(state_id, f"unknown_state:{state_id}")

    @functools.cached_property
    def sounds(self) -> list[str]:
        return _load_json("sounds.json")

    def sound_name(self, shown: str) -> str:
        """The name behind the `sound_<id>` of a sound event."""
        return self.sounds[int(shown[6:])] if shown.startswith("sound_") else strip_ns(shown)

    def item_name(self, item_id: int) -> str:
        return self.items_by_id.get(item_id, f"unknown_item:{item_id}")

    def entity_name(self, entity_type_id: int) -> str:
        return self.entities_by_id.get(entity_type_id, f"unknown_entity:{entity_type_id}")

    def effect_name(self, effect_id: int) -> str:
        return self.effects_by_id.get(effect_id, f"unknown_effect:{effect_id}")

    def damage_type_name(self, dt_id: int) -> str:
        return self.damage_types_by_id.get(dt_id, f"unknown_damage:{dt_id}")

    def attribute_name(self, attr_id: int) -> str:
        return self.attributes_by_id.get(attr_id, f"unknown_attr:{attr_id}")

    def biome_name(self, biome_id: int) -> str:
        return self.biomes_by_id.get(biome_id, f"unknown_biome:{biome_id}")


@functools.lru_cache(maxsize=1)
def get_catalog() -> RegistryCatalog:
    return RegistryCatalog()
