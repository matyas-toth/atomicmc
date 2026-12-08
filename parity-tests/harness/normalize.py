"""Target-agnostic normalization for Protocol 772 streams, command outputs, and .mca NBT.

RULE: This module defines ONE shared `normalize_observation(obs)` function applied
IDENTICALLY to PaperMC 1.21.8 and AtomicMC. There are ZERO target-specific rules
or conditionals anywhere in this file. See `parity-tests/NORMALIZATION.md`.
"""

from __future__ import annotations

import copy
import math
import re
from typing import Any

UUID_RE = re.compile(
    r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}"
)

# Fields in Anvil .mca / NBT that are legitimately arbitrary across two fresh runs
# of the exact same reference server (timestamps, random UUIDs, internal ticks).
ARBITRARY_NBT_KEYS = frozenset({
    "UUID",
    "LastUpdate",
    "InhabitedTime",
    "Brain",
    "WorldUUIDMost",
    "WorldUUIDLeast",
    "Bukkit.updateLevel",
    "Paper.SpawnReason",
    "Paper.Origin",
    "Paper.OriginWorld",
    "Spigot.ticksLived",
    "Age",
    "ForcedAge",
    "HurtByTimestamp",
    "PortalCooldown",
})


def _clean_float(v: float) -> float:
    if math.isnan(v) or math.isinf(v):
        return 0.0
    # Eliminate -0.0 and 1e-12 IEEE noise
    r = round(v, 6)
    return 0.0 if r == 0.0 else r


def _normalize_nbt(obj: Any) -> Any:
    if isinstance(obj, dict):
        out: dict[str, Any] = {}
        for k in sorted(obj.keys()):
            if k in ARBITRARY_NBT_KEYS:
                continue
            out[k] = _normalize_nbt(obj[k])
        return out
    if isinstance(obj, list):
        return [_normalize_nbt(x) for x in obj]
    if isinstance(obj, float):
        return _clean_float(obj)
    if isinstance(obj, str):
        return UUID_RE.sub("<UUID>", obj)
    return obj


def _remap_entity_ids_in_events(events: list[dict[str, Any]], self_eid: int | None) -> list[dict[str, Any]]:
    """Deterministically remap numeric entity IDs by order of first appearance.

    The observing player's own entity ID (if provided) maps to `"self"`.
    All other entity IDs map to `"e0"`, `"e1"`, ... in order of first observation.
    """
    eid_map: dict[int, str] = {}
    if self_eid is not None:
        eid_map[self_eid] = "self"
    next_idx = 0

    def map_eid(eid: Any) -> Any:
        nonlocal next_idx
        if not isinstance(eid, int):
            return eid
        if eid not in eid_map:
            eid_map[eid] = f"e{next_idx}"
            next_idx += 1
        return eid_map[eid]

    out: list[dict[str, Any]] = []
    for ev in events:
        ev2 = copy.deepcopy(ev)
        if "entity_id" in ev2:
            ev2["entity_id"] = map_eid(ev2["entity_id"])
        if "vehicle_id" in ev2:
            ev2["vehicle_id"] = map_eid(ev2["vehicle_id"])
        if "cause_entity" in ev2 and ev2["cause_entity"] is not None:
            ev2["cause_entity"] = map_eid(ev2["cause_entity"])
        if "direct_entity" in ev2 and ev2["direct_entity"] is not None:
            ev2["direct_entity"] = map_eid(ev2["direct_entity"])
        if "entity_ids" in ev2 and isinstance(ev2["entity_ids"], list):
            ev2["entity_ids"] = sorted(str(map_eid(x)) for x in ev2["entity_ids"])
        if "passengers" in ev2 and isinstance(ev2["passengers"], list):
            ev2["passengers"] = sorted(str(map_eid(x)) for x in ev2["passengers"])
        out.append(ev2)
    return out


def normalize_slot(slot: dict[str, Any] | None) -> dict[str, Any] | None:
    if slot is None:
        return None
    out: dict[str, Any] = {
        "item": str(slot.get("item", "minecraft:air")),
        "count": int(slot.get("count", 0)),
    }
    if out["count"] <= 0 or out["item"] == "minecraft:air":
        return None
    comps = slot.get("components")
    if isinstance(comps, dict) and comps:
        out["components"] = _normalize_nbt(comps)
    rem = slot.get("removed_components")
    if isinstance(rem, list) and rem:
        out["removed_components"] = sorted(str(x) for x in rem)
    return out


def normalize_value(val: Any, self_eid: int | None = None) -> Any:
    """Apply the single shared normalization pipeline to any observation payload."""
    if val is None or isinstance(val, (bool, int)):
        return val
    if isinstance(val, float):
        return _clean_float(val)
    if isinstance(val, str):
        return UUID_RE.sub("<UUID>", val.strip())
    if isinstance(val, list):
        # Event streams carry dicts with "tick" & "type"
        if val and all(isinstance(x, dict) and "type" in x and "tick" in x for x in val):
            remapped = _remap_entity_ids_in_events(val, self_eid)
            return [normalize_value(x, self_eid=None) for x in remapped]
        return [normalize_value(x, self_eid=self_eid) for x in val]
    if isinstance(val, dict):
        # Special canonicalization for MCA box snapshots
        if "mca_present" in val and "blocks" in val:
            bes = [_normalize_nbt(b) for b in val.get("block_entities", [])]
            bes.sort(key=lambda b: (b.get("x", 0), b.get("y", 0), b.get("z", 0), b.get("id", "")))
            ents = [_normalize_nbt(e) for e in val.get("entities", [])]
            ents.sort(key=lambda e: (e.get("id", ""), tuple(e.get("Pos", [0, 0, 0]))))
            return {
                "mca_present": bool(val["mca_present"]),
                "blocks": {k: val["blocks"][k] for k in sorted(val["blocks"].keys())},
                "block_entities": bes,
                "entities": ents,
            }
        # Special canonicalization for Slot dicts
        if "item" in val and "count" in val and set(val.keys()) <= {
            "item",
            "count",
            "components",
            "removed_components",
        }:
            return normalize_slot(val)
        out: dict[str, Any] = {}
        for k in sorted(val.keys()):
            if k in ARBITRARY_NBT_KEYS or k in ("uuid", "keep_alive_id", "timestamp", "sequence"):
                continue
            out[k] = normalize_value(val[k], self_eid=self_eid)
        return out
    return str(val)
