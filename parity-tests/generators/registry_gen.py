"""Registry-driven MC 1.21.8 parity scenario generators (~4,300+ behavioral checks).

Generates batched, deterministic scenarios directly from the official extracted
MC 1.21.8 registries (`.research/upstreams/ferrumc/assets/extracted/*.json`):
  1. All 1,415 non-air items -> `/give` -> exact wire Slot item, count & components
  2. All concrete recipes (shaped, shapeless, smelting, blasting, smoking,
     smithing_transform, stonecutting) -> real container/block execution -> exact output
  3. All 1,105 blocks -> `/setblock` -> exact canonical block state verification
  4. All 151 entities -> `/summon` -> wire spawn type & base attributes
  5. All 40 food items -> real eating -> food & saturation deltas
  6. All 42 enchantments x levels x valid/invalid targets -> `/enchant` & component check
  7. All 39 status effects x amplifiers (0, 1) -> `/effect give` & attribute/HP delta
  8. All 49 damage types -> `/damage` -> HP delta & `damage_event` wire check
"""

from __future__ import annotations

import os

import re
from typing import Any

from harness.dsl import Scenario, ScenarioContext
from harness.normalize import normalize_slot
from harness.registries import RegistryCatalog, get_catalog, strip_ns


def _resolve_item_spec(spec: Any, cat: RegistryCatalog) -> str | None:
    """Resolve an ingredient spec (item name, `#tag`, list, or dict) to a concrete non-air item name."""
    if spec is None:
        return None
    if isinstance(spec, list):
        for s in spec:
            r = _resolve_item_spec(s, cat)
            if r:
                return r
        return None
    if isinstance(spec, dict):
        if "item" in spec:
            return _resolve_item_spec(spec["item"], cat)
        if "tag" in spec:
            return _resolve_item_spec("#" + strip_ns(spec["tag"]), cat)
        return None
    if isinstance(spec, str):
        if spec.startswith("#"):
            tag_name = spec[1:]
            tag_key = tag_name if ":" in tag_name else f"minecraft:{tag_name}"
            item_tags = cat.tags_raw.get("item", {})
            entries = item_tags.get(tag_key) or item_tags.get(strip_ns(tag_key)) or []
            for e in entries:
                if isinstance(e, str):
                    if e.startswith("#"):
                        sub = _resolve_item_spec(e, cat)
                        if sub:
                            return sub
                    else:
                        clean = strip_ns(e)
                        if clean in cat.items_by_name and clean != "air":
                            return clean
            return None
        clean = strip_ns(spec)
        return clean if (clean in cat.items_by_name and clean != "air") else None
    return None


def _chunk_list(items: list[Any], size: int) -> list[list[Any]]:
    return [items[i : i + size] for i in range(0, len(items), size)]


# ==============================================================================
# 1. ALL ITEMS REGISTRY SWEEP (1,415 items via real `/give`)
# ==============================================================================


def _gen_item_scenarios(cat: RegistryCatalog) -> list[Scenario]:
    all_items = sorted(name for name in cat.items_by_name.keys() if name != "air")
    batches = _chunk_list(all_items, 108)  # 3 full 36-slot inventory sweeps per scenario
    scenarios: list[Scenario] = []

    for bi, batch in enumerate(batches):
        def _make_run(items_batch: list[str]):
            def run(ctx: ScenarioContext) -> None:
                # Process in sub-groups of 36 (fits cleanly in 9 hotbar + 27 main slots)
                for sub in _chunk_list(items_batch, 36):
                    ctx.cmd(f"clear {ctx.bot.username}", wait=0.04)
                    for iname in sub:
                        ctx.bot.send_command(f"give {ctx.bot.username} minecraft:{iname} 1")
                    ctx.step_ticks(2)
                    ctx.bot.drain(0.12)
                    # Build lookup of received slots by item name (order-robust, exact components!)
                    by_item: dict[str, dict[str, Any]] = {}
                    for s in ctx.bot.player_inventory:
                        ns = normalize_slot(s)
                        if ns is not None and ns.get("item"):
                            by_item[ns["item"]] = ns
                    for iname in sub:
                        full = f"minecraft:{iname}"
                        ctx.record_check(f"item_{iname}", by_item.get(full), kind="exact")
            return run

        scenarios.append(
            Scenario(
                id=f"gen_items_batch_{bi:02d}",
                category="gen_items",
                description=f"Registry sweep: /give exact item & components ({len(batch)} items, batch {bi})",
                run_fn=_make_run(batch),
                generated=True,
                meta={"batch_index": bi, "items": batch},
            )
        )
    return scenarios


# ==============================================================================
# 2. ALL RECIPES REGISTRY SWEEP (shaped, shapeless, cooking, smithing, stonecutting)
# ==============================================================================


def _gen_recipe_scenarios(cat: RegistryCatalog) -> list[Scenario]:
    shaped_and_shapeless: list[tuple[str, dict[int, str], str]] = []
    cooking: list[tuple[str, str, str, int, str]] = []  # (key, block_type, ing, cook_time, expected_res)
    smithing: list[tuple[str, str, str, str]] = []  # (key, template, base, addition)
    stonecutting: list[tuple[str, str, str]] = []  # (key, ing, expected_res)

    seen_keys: dict[str, int] = {}

    def _uniq(base: str) -> str:
        c = seen_keys.get(base, 0)
        seen_keys[base] = c + 1
        return base if c == 0 else f"{base}_{c}"

    for r in cat.recipes_raw:
        rtype = r.get("type", "")
        res_obj = r.get("result")
        res_id = strip_ns(res_obj["id"]) if isinstance(res_obj, dict) and "id" in res_obj else strip_ns(str(res_obj or ""))

        if rtype == "minecraft:crafting_shaped":
            pattern = r.get("pattern", [])
            key_map = r.get("key", {})
            grid: dict[int, str] = {}
            ok = True
            for row_i, row_s in enumerate(pattern[:3]):
                for col_i, ch in enumerate(row_s[:3]):
                    if ch == " ":
                        continue
                    ing = _resolve_item_spec(key_map.get(ch), cat)
                    if not ing:
                        ok = False
                        break
                    grid[row_i * 3 + col_i + 1] = ing  # CraftingMenu grid slots are 1..9!
                if not ok:
                    break
            if ok and grid:
                shaped_and_shapeless.append((_uniq(f"shaped_{res_id}"), grid, res_id))

        elif rtype == "minecraft:crafting_shapeless":
            ings = r.get("ingredients", [])
            grid = {}
            ok = True
            for idx, spec in enumerate(ings[:9]):
                ing = _resolve_item_spec(spec, cat)
                if not ing:
                    ok = False
                    break
                grid[idx + 1] = ing
            if ok and grid:
                shaped_and_shapeless.append((_uniq(f"shapeless_{res_id}"), grid, res_id))

        elif rtype in ("minecraft:smelting", "minecraft:blasting", "minecraft:smoking"):
            ing = _resolve_item_spec(r.get("ingredient"), cat)
            if ing:
                blk = {"minecraft:smelting": "furnace", "minecraft:blasting": "blast_furnace", "minecraft:smoking": "smoker"}[rtype]
                ct = int(r.get("cookingtime", 200 if blk == "furnace" else 100))
                cooking.append((_uniq(f"{blk}_{ing}_to_{res_id}"), blk, ing, ct, res_id))

        elif rtype == "minecraft:smithing_transform":
            tmpl = _resolve_item_spec(r.get("template"), cat)
            base = _resolve_item_spec(r.get("base"), cat)
            add = _resolve_item_spec(r.get("addition"), cat)
            if tmpl and base and add:
                smithing.append((_uniq(f"smith_{res_id}"), tmpl, base, add))

        elif rtype == "minecraft:stonecutting":
            ing = _resolve_item_spec(r.get("ingredient"), cat)
            if ing:
                stonecutting.append((_uniq(f"cut_{ing}_to_{res_id}"), ing, res_id))

    scenarios: list[Scenario] = []

    # 2A. Crafting table recipes (shaped + shapeless) via real container swap clicks!
    for bi, batch in enumerate(_chunk_list(shaped_and_shapeless, 65)):
        def _make_craft_run(rec_batch: list[tuple[str, dict[int, str], str]]):
            def run(ctx: ScenarioContext) -> None:
                tx, ty, tz = ctx.setblock(2, 0, 0, "crafting_table")
                ctx.step_ticks(2)
                for rkey, grid, _expected in rec_batch:
                    ctx.cmd(f"clear {ctx.bot.username}", wait=0.02)
                    # Place required ingredients into hotbar slots 0..8 matching grid slots 1..9!
                    for gslot, iname in grid.items():
                        hb = gslot - 1
                        ctx.bot.player_inventory[36 + hb] = None
                        ctx.bot.send_command(
                            f"item replace entity {ctx.bot.username} hotbar.{hb} with minecraft:{iname} 1"
                        )
                    # FIFO barrier: wait until ALL required hotbar slots are confirmed synced by server!
                    ctx.step_ticks(1)
                    ctx.bot.drain_until(
                        lambda c, g=grid: all(
                            c.player_inventory[36 + gs - 1] is not None
                            and c.player_inventory[36 + gs - 1].get("item") == f"minecraft:{inm}"
                            for gs, inm in g.items()
                        ),
                        timeout=1.5,
                    )
                    out_slot = None
                    for _attempt in range(2):
                        # Open crafting table (retry once if previous close was still settling)
                        ctx.bot.open_window_id = 0
                        ctx.bot.open_window_slots = []
                        ctx.bot.send_place(tx, ty, tz, face=1)
                        ctx.step_ticks(1)
                        if not ctx.bot.drain_until(lambda c: c.open_window_id != 0 and len(c.open_window_slots) > 0, timeout=1.5):
                            ctx.bot.send_place(tx, ty, tz, face=1)
                            ctx.step_ticks(1)
                            ctx.bot.drain_until(lambda c: c.open_window_id != 0 and len(c.open_window_slots) > 0, timeout=1.5)
                        wid = ctx.bot.open_window_id
                        if wid != 0:
                            for gslot in sorted(grid.keys()):
                                hb = gslot - 1
                                ctx.bot.send_container_click(wid, slot=gslot, button=hb, mode=2)  # SWAP hotbar->grid
                                ctx.bot.drain(0.005)
                            ctx.step_ticks(1)
                            if not ctx.bot.drain_until(
                                lambda c: bool(c.open_window_slots) and c.open_window_slots[0] is not None,
                                timeout=1.2,
                            ):
                                ctx.step_ticks(2)
                                ctx.bot.drain_until(
                                    lambda c: bool(c.open_window_slots) and c.open_window_slots[0] is not None,
                                    timeout=1.0,
                                )
                            out_slot = normalize_slot(ctx.bot.open_window_slots[0]) if ctx.bot.open_window_slots else None
                            ctx.bot.send_container_close(wid)
                            ctx.step_ticks(1)
                        if out_slot is not None:
                            break
                        # Re-sync hotbar before single retry
                        for gslot, iname in grid.items():
                            hb = gslot - 1
                            ctx.bot.player_inventory[36 + hb] = None
                            ctx.bot.send_command(
                                f"item replace entity {ctx.bot.username} hotbar.{hb} with minecraft:{iname} 1"
                            )
                        ctx.step_ticks(1)
                        ctx.bot.drain_until(
                            lambda c, g=grid: all(
                                c.player_inventory[36 + gs - 1] is not None
                                and c.player_inventory[36 + gs - 1].get("item") == f"minecraft:{inm}"
                                for gs, inm in g.items()
                            ),
                            timeout=1.5,
                        )
                    ctx.record_check(f"recipe_{rkey}", out_slot, kind="exact")
            return run

        scenarios.append(
            Scenario(
                id=f"gen_recipes_craft_batch_{bi:02d}",
                category="gen_recipes",
                description=f"Registry sweep: crafting table recipes via container clicks ({len(batch)} recipes, batch {bi})",
                run_fn=_make_craft_run(batch),
                generated=True,
                meta={"batch_index": bi, "keys": [x[0] for x in batch]},
            )
        )

    # 2B. Smelting / Blasting / Smoking recipes in parallel rows of 10 furnaces!
    for bi, batch in enumerate(_chunk_list(cooking, 30)):
        def _make_cook_run(rec_batch: list[tuple[str, str, str, int, str]]):
            def run(ctx: ScenarioContext) -> None:
                for sub in _chunk_list(rec_batch, 10):
                    max_t = max(x[3] for x in sub) + 25
                    coords: list[tuple[str, int, int, int]] = []
                    for i, (rkey, blk, ing, _ct, _res) in enumerate(sub):
                        dx = -4 + i
                        fx, fy, fz = ctx.setblock(dx, 0, 2, blk)
                        ctx.bot.send_command(f"item replace block {fx} {fy} {fz} container.0 with minecraft:{ing} 1")
                        ctx.bot.send_command(f"item replace block {fx} {fy} {fz} container.1 with minecraft:coal 2")
                        coords.append((rkey, fx, fy, fz))
                    ctx.step_ticks(max_t)
                    for rkey, fx, fy, fz in coords:
                        out_txt = ctx.query_data_get(f"block {fx} {fy} {fz}", "Items")
                        # Extract slot 2 item id if present
                        ctx.record_check(f"recipe_{rkey}", out_txt, kind="exact")
            return run

        scenarios.append(
            Scenario(
                id=f"gen_recipes_cook_batch_{bi:02d}",
                category="gen_recipes",
                description=f"Registry sweep: furnace/blast/smoker recipes ({len(batch)} recipes, batch {bi})",
                run_fn=_make_cook_run(batch),
                generated=True,
                meta={"batch_index": bi, "keys": [x[0] for x in batch]},
            )
        )

    # 2C. Smithing Transform recipes
    if smithing:
        def _run_smithing(ctx: ScenarioContext) -> None:
            sx, sy, sz = ctx.setblock(2, 0, 0, "smithing_table")
            ctx.step_ticks(2)
            for rkey, tmpl, base, add in smithing:
                ctx.cmd(f"clear {ctx.bot.username}", wait=0.02)
                ctx.bot.send_command(f"item replace entity {ctx.bot.username} hotbar.0 with minecraft:{tmpl} 1")
                ctx.bot.send_command(f"item replace entity {ctx.bot.username} hotbar.1 with minecraft:{base} 1")
                ctx.bot.send_command(f"item replace entity {ctx.bot.username} hotbar.2 with minecraft:{add} 1")
                ctx.step_ticks(1)
                ctx.bot.open_window_id = 0
                ctx.bot.open_window_slots = []
                ctx.bot.send_place(sx, sy, sz, face=1)
                ctx.bot.drain_until(lambda c: c.open_window_id != 0 and len(c.open_window_slots) >= 4, timeout=0.6)
                wid = ctx.bot.open_window_id
                if wid != 0:
                    ctx.bot.send_container_click(wid, slot=0, button=0, mode=2)
                    ctx.bot.send_container_click(wid, slot=1, button=1, mode=2)
                    ctx.bot.send_container_click(wid, slot=2, button=2, mode=2)
                    ctx.step_ticks(1)
                    ctx.bot.drain_until(
                        lambda c: len(c.open_window_slots) > 3 and c.open_window_slots[3] is not None,
                        timeout=0.35,
                    )
                    out_slot = normalize_slot(ctx.bot.open_window_slots[3]) if len(ctx.bot.open_window_slots) > 3 else None
                    ctx.bot.send_container_close(wid)
                    ctx.step_ticks(1)
                else:
                    out_slot = None
                ctx.record_check(f"recipe_{rkey}", out_slot, kind="exact")

        scenarios.append(
            Scenario(
                id="gen_recipes_smithing",
                category="gen_recipes",
                description=f"Registry sweep: smithing transform recipes ({len(smithing)} recipes)",
                run_fn=_run_smithing,
                generated=True,
                meta={"keys": [x[0] for x in smithing]},
            )
        )

    # 2D. Stonecutting recipes (grouped by input block so each stonecutter input is tested cleanly)
    by_input: dict[str, list[tuple[str, str]]] = {}
    for rkey, ing, res_id in stonecutting:
        by_input.setdefault(ing, []).append((rkey, res_id))
    ing_groups = sorted(by_input.items())

    for bi, batch in enumerate(_chunk_list(ing_groups, 18)):
        def _make_cut_run(g_batch: list[tuple[str, list[tuple[str, str]]]]):
            def run(ctx: ScenarioContext) -> None:
                cx, cy, cz = ctx.setblock(2, 0, 0, "stonecutter")
                ctx.step_ticks(2)
                for ing, outs in g_batch:
                    ctx.cmd(f"clear {ctx.bot.username}", wait=0.02)
                    ctx.bot.player_inventory[36] = None
                    ctx.bot.send_command(f"item replace entity {ctx.bot.username} hotbar.0 with minecraft:{ing} 1")
                    ctx.step_ticks(1)
                    ctx.bot.drain_until(
                        lambda c, fn=f"minecraft:{ing}": c.player_inventory[36] is not None
                        and c.player_inventory[36].get("item") == fn,
                        timeout=1.5,
                    )
                    ctx.bot.open_window_id = 0
                    ctx.bot.open_window_slots = []
                    ctx.bot.send_place(cx, cy, cz, face=1)
                    ctx.step_ticks(1)
                    if not ctx.bot.drain_until(lambda c: c.open_window_id != 0 and len(c.open_window_slots) >= 2, timeout=1.5):
                        ctx.bot.send_place(cx, cy, cz, face=1)
                        ctx.step_ticks(1)
                        ctx.bot.drain_until(lambda c: c.open_window_id != 0 and len(c.open_window_slots) >= 2, timeout=1.5)
                    wid = ctx.bot.open_window_id
                    if wid != 0:
                        ctx.bot.send_container_click(wid, slot=0, button=0, mode=2)
                        ctx.step_ticks(1)
                        ctx.bot.drain_until(
                            lambda c: bool(c.open_window_slots) and c.open_window_slots[0] is not None,
                            timeout=1.2,
                        )
                        # Click button index 0..len(outs)-1 and inspect output slot 1
                        produced: dict[str, Any] = {}
                        for btn_i in range(len(outs)):
                            ctx.bot.open_window_slots[1] = None
                            ctx.bot.send_container_button_click(wid, btn_i)
                            ctx.step_ticks(1)
                            ctx.bot.drain_until(
                                lambda c: len(c.open_window_slots) > 1 and c.open_window_slots[1] is not None,
                                timeout=1.0,
                            )
                            s1 = normalize_slot(ctx.bot.open_window_slots[1]) if len(ctx.bot.open_window_slots) > 1 else None
                            if s1 is not None and s1.get("item"):
                                produced[strip_ns(s1["item"])] = s1
                        ctx.bot.send_container_close(wid)
                        ctx.step_ticks(1)
                    else:
                        produced = {}
                    for rkey, expected_res in outs:
                        ctx.record_check(f"recipe_{rkey}", produced.get(expected_res), kind="exact")
            return run

        scenarios.append(
            Scenario(
                id=f"gen_recipes_stonecut_batch_{bi:02d}",
                category="gen_recipes",
                description=f"Registry sweep: stonecutting recipes ({sum(len(v) for _, v in batch)} recipes, batch {bi})",
                run_fn=_make_cut_run(batch),
                generated=True,
                meta={"batch_index": bi, "inputs": [k for k, _ in batch]},
            )
        )

    return scenarios


# ==============================================================================
# 3. ALL BLOCKS REGISTRY SWEEP (1,105 blocks via `/setblock` + state observation)
# ==============================================================================


def _gen_block_scenarios(cat: RegistryCatalog) -> list[Scenario]:
    all_blocks = sorted(cat.blocks_by_name.keys())
    batches = _chunk_list(all_blocks, 75)  # 3 grids of 25 blocks per scenario
    scenarios: list[Scenario] = []

    for bi, batch in enumerate(batches):
        def _make_run(b_batch: list[str]):
            def run(ctx: ScenarioContext) -> None:
                # 5x5 spaced grid (stride 2) on stone pedestals so neighbors never touch
                coords = [(-4 + ix * 2, 1, -4 + iz * 2) for ix in range(5) for iz in range(5)]
                # Build stone pedestal under each cell
                for dx, dy, dz in coords:
                    ctx.setblock(dx, dy - 1, dz, "stone")
                ctx.step_ticks(1)

                sent_pos = ctx.abs_pos(6, 1, 6)
                for sub_i, sub in enumerate(_chunk_list(b_batch, 25)):
                    # Clear previous cells + clear sentinel to stone
                    ctx.bot.blocks_seen.pop(sent_pos, None)
                    for dx, dy, dz in coords:
                        ax, ay, az = ctx.abs_pos(dx, dy, dz)
                        ctx.bot.send_command(f"setblock {ax} {ay} {az} minecraft:air replace")
                    ctx.bot.send_command(f"setblock {sent_pos[0]} {sent_pos[1]} {sent_pos[2]} minecraft:stone replace")
                    ctx.step_ticks(2)
                    ctx.bot.drain_until(lambda c, sp=sent_pos: c.blocks_seen.get(sp) == "minecraft:stone", timeout=3.0)
                    # Place all 25 blocks + sentinel block (`gold_block`/`emerald_block`) as FIFO barrier!
                    ctx.bot.blocks_seen.pop(sent_pos, None)
                    sent_blk = "gold_block" if sub_i % 2 == 0 else "emerald_block"
                    for (dx, dy, dz), bname in zip(coords, sub):
                        ax, ay, az = ctx.abs_pos(dx, dy, dz)
                        ctx.bot.send_command(f"setblock {ax} {ay} {az} minecraft:{bname} replace")
                    ctx.bot.send_command(f"setblock {sent_pos[0]} {sent_pos[1]} {sent_pos[2]} minecraft:{sent_blk} replace")
                    # daylight_detector updates its sky-light power every 20 game ticks (`gameTime % 20 == 0`)
                    ctx.step_ticks(21 if "daylight_detector" in sub else 3)
                    ctx.bot.drain_until(
                        lambda c, sp=sent_pos, sb=f"minecraft:{sent_blk}": c.blocks_seen.get(sp) == sb,
                        timeout=4.0,
                    )
                    ctx.bot.drain(0.08)
                    # Growing plant-stem blocks convert into tips with randomized `age=random.nextInt(25)` on placement.
                    _RAND_AGE_PLANTS = {"kelp_plant", "twisting_vines_plant", "weeping_vines_plant", "cave_vines_plant"}
                    for (dx, dy, dz), bname in zip(coords, sub):
                        st = ctx.get_block(dx, dy, dz)
                        if bname in _RAND_AGE_PLANTS and isinstance(st, str):
                            st = re.sub(r"age=\d+", "age=<rand>", st)
                        ctx.record_check(f"block_{bname}", st, kind="exact")
            return run

        scenarios.append(
            Scenario(
                id=f"gen_blocks_batch_{bi:02d}",
                category="gen_blocks",
                description=f"Registry sweep: /setblock exact default block state ({len(batch)} blocks, batch {bi})",
                run_fn=_make_run(batch),
                generated=True,
                meta={"batch_index": bi, "blocks": batch},
            )
        )
    return scenarios


# ==============================================================================
# 4. ALL ENTITIES REGISTRY SWEEP (151 entities via `/summon` + attributes)
# ==============================================================================


def _gen_entity_scenarios(cat: RegistryCatalog) -> list[Scenario]:
    all_entities = sorted(cat.entities_by_name.keys())
    batches = _chunk_list(all_entities, 38)
    scenarios: list[Scenario] = []

    for bi, batch in enumerate(batches):
        def _make_run(e_batch: list[str]):
            def run(ctx: ScenarioContext) -> None:
                for ename in e_batch:
                    edef = cat.entity_defs.get(ename, {})
                    is_mob = bool(edef.get("mob", False))
                    summonable = bool(edef.get("summonable", True))
                    # Avoid destructive explosions/dragon griefing with safe NBT while staying identical across servers
                    if ename == "tnt":
                        nbt = "{fuse:200}"
                    elif ename == "creeper":
                        nbt = "{NoAI:1b,Fuse:200}"
                    elif ename == "item":
                        nbt = '{Item:{id:"minecraft:stone",count:1}}'
                    elif ename in ("slime", "magma_cube"):
                        nbt = "{NoAI:1b,Size:1}"
                    elif is_mob:
                        nbt = "{NoAI:1b}"
                    else:
                        nbt = ""

                    ctx.bot.send_command(f"kill @e[type=!player,x={ctx.ox},y={ctx.oy},z={ctx.oz},distance=..20]")
                    ctx.step_ticks(1)
                    eid = ctx.summon(ename, 3.5, 0.5, 0.5, nbt)
                    ctx.step_ticks(1)
                    if eid is not None and is_mob:
                        mh = ctx.query_attribute_get(f"@e[type={ename},limit=1,sort=nearest]", "minecraft:max_health")
                        ctx.record_check(
                            f"entity_{ename}",
                            {"spawned": True, "summonable": summonable, "max_health": mh},
                            kind="tolerance",
                            eps=1e-4,
                        )
                    else:
                        ctx.record_check(
                            f"entity_{ename}",
                            {"spawned": eid is not None, "summonable": summonable},
                            kind="exact",
                        )
                    # Clean up immediately
                    ctx.bot.send_command(f"kill @e[type=!player,x={ctx.ox},y={ctx.oy},z={ctx.oz},distance=..20]")
            return run

        scenarios.append(
            Scenario(
                id=f"gen_entities_batch_{bi:02d}",
                category="gen_entities",
                description=f"Registry sweep: /summon & base attributes ({len(batch)} entities, batch {bi})",
                run_fn=_make_run(batch),
                generated=True,
                meta={"batch_index": bi, "entities": batch},
            )
        )
    return scenarios


# ==============================================================================
# 5. ALL FOODS REGISTRY SWEEP (40 food items -> eat -> food & saturation delta)
# ==============================================================================


def _gen_food_scenarios(cat: RegistryCatalog) -> list[Scenario]:
    foods = sorted(
        name for name, d in cat.item_defs.items() if "minecraft:food" in d.get("components", {})
    )
    batches = _chunk_list(foods, 14)
    scenarios: list[Scenario] = []

    for bi, batch in enumerate(batches):
        def _make_run(f_batch: list[str]):
            def run(ctx: ScenarioContext) -> None:
                for fname in f_batch:
                    # Ensure any prior item-use state is cleanly released before replacing item
                    ctx.bot.send_dig(0, 0, 0, status=5)  # RELEASE_USE_ITEM
                    ctx.cmd(f"clear {ctx.bot.username}", wait=0.02)
                    ctx.cmd(f"effect clear {ctx.bot.username}", wait=0.02)
                    ctx.step_ticks(1)
                    # Target food_before=10..11 (9..10 for rabbit_stew, the only +10 food) and sat_before=0.0
                    # using gentle Hunger 30 so 200-TPS player ticks during `effect clear` never overshoot!
                    target_food = 10 if fname == "rabbit_stew" else 11
                    if ctx.bot.food < target_food + 2:
                        ctx.cmd(f"effect give {ctx.bot.username} saturation 1 4 true", wait=0.02)
                        ctx.step_ticks(2)
                        ctx.cmd(f"effect clear {ctx.bot.username}", wait=0.02)
                        ctx.step_ticks(1)
                    # Players keep ticking under `/tick freeze` (at `tick rate 200`), so a fixed-duration
                    # Hunger effect can expire in wall-clock time before the drive-down loop finishes.
                    # Re-apply it periodically so the precondition is reached deterministically.
                    for it in range(240):
                        if ctx.bot.food <= target_food and ctx.bot.saturation <= 0.01:
                            break
                        if it % 8 == 0:
                            ctx.cmd(f"effect give {ctx.bot.username} hunger 60 30 true", wait=0.02)
                        ctx.step_ticks(12 if ctx.bot.saturation > 2.0 or ctx.bot.food > target_food + 2 else 4)
                    ctx.cmd(f"effect clear {ctx.bot.username}", wait=0.02)
                    # Earlier foods can poison: a hurt player spends the new saturation on healing.
                    ctx.cmd(f"effect give {ctx.bot.username} instant_health 1 10 true", wait=0.02)
                    ctx.step_ticks(2)
                    food_before = ctx.bot.food
                    sat_before = ctx.bot.saturation
                    # Precondition guard: a failed setup must never be recorded as a "0 delta" golden.
                    precondition_ok = (
                        target_food - 2 <= food_before <= target_food
                        and sat_before <= 0.01
                        and ctx.bot.health > 0
                    )
                    if not precondition_ok and ctx.server.target == "paper":
                        raise RuntimeError(
                            f"gen_foods precondition not reached on reference for {fname}: "
                            f"food={food_before} sat={sat_before:.2f} health={ctx.bot.health}"
                        )
                    ctx.bot.player_inventory[36] = None
                    ctx.bot.send_command(
                        f"item replace entity {ctx.bot.username} hotbar.0 with minecraft:{fname} 1"
                    )
                    ctx.bot.send_set_held_slot(0)
                    ctx.step_ticks(1)
                    ctx.bot.drain_until(
                        lambda c, fn=f"minecraft:{fname}": c.player_inventory[36] is not None
                        and c.player_inventory[36].get("item") == fn,
                        timeout=1.5,
                    )
                    ctx.step_ticks(1)
                    ctx.bot.send_use_item(hand=0)
                    ctx.step_ticks(42)
                    food_delta = ctx.bot.food - food_before
                    sat_delta = round(ctx.bot.saturation - sat_before, 2)
                    if os.environ.get("PARITY_DEBUG_FOODS"):
                        print(
                            f"[foods-debug] {fname}: before=({food_before},{sat_before:.2f}) "
                            f"after=({ctx.bot.food},{ctx.bot.saturation:.2f}) health={getattr(ctx.bot, 'health', '?')} "
                            f"slot36={ctx.bot.player_inventory[36]}",
                            flush=True,
                        )
                    if fname == "chorus_fruit":
                        ctx.cmd(f"tp {ctx.bot.username} {ctx.ox + 0.5} {ctx.oy} {ctx.oz + 0.5} 0 0", wait=0.04)
                        ctx.bot.send_move(ctx.ox + 0.5, float(ctx.oy), ctx.oz + 0.5, 0.0, 0.0, True)
                        ctx.step_ticks(1)
                    ctx.record_check(
                        f"food_{fname}",
                        {"precondition_ok": precondition_ok, "food_delta": food_delta, "sat_delta": sat_delta},
                        kind="tolerance",
                        eps=0.35,
                    )
            return run

        scenarios.append(
            Scenario(
                id=f"gen_foods_batch_{bi:02d}",
                category="gen_foods",
                description=f"Registry sweep: eat food items & verify food/saturation deltas ({len(batch)} foods, batch {bi})",
                run_fn=_make_run(batch),
                generated=True,
                meta={"batch_index": bi, "foods": batch},
            )
        )
    return scenarios


# ==============================================================================
# 6. ALL ENCHANTMENTS x LEVELS x VALID/INVALID TARGETS
# ==============================================================================


def _gen_enchantment_scenarios(cat: RegistryCatalog) -> list[Scenario]:
    ench_list = sorted(cat.enchants.items())
    batches = _chunk_list(ench_list, 14)
    scenarios: list[Scenario] = []

    for bi, batch in enumerate(batches):
        def _make_run(e_batch: list[tuple[str, dict[str, Any]]]):
            def run(ctx: ScenarioContext) -> None:
                for ename, edef in e_batch:
                    max_lvl = int(edef.get("max_level", 1))
                    target_item = _resolve_item_spec(edef.get("supported_items"), cat) or "diamond_sword"
                    levels = [1] if max_lvl == 1 else [1, max_lvl]
                    for lvl in levels:
                        ctx.cmd(f"clear {ctx.bot.username}", wait=0.01)
                        ctx.bot.player_inventory[36] = None
                        ctx.bot.send_command(
                            f"item replace entity {ctx.bot.username} hotbar.0 with minecraft:{target_item} 1"
                        )
                        ctx.bot.send_set_held_slot(0)
                        ctx.step_ticks(1)
                        ctx.bot.drain_until(
                            lambda c, fn=f"minecraft:{target_item}": c.player_inventory[36] is not None
                            and c.player_inventory[36].get("item") == fn,
                            timeout=1.5,
                        )
                        ctx.cmd(f"enchant {ctx.bot.username} minecraft:{ename} {lvl}", wait=0.04)
                        ctx.step_ticks(1)
                        ctx.bot.drain_until(
                            lambda c: c.player_inventory[36] is not None
                            and bool((c.player_inventory[36].get("components") or {}).get("enchantments")),
                            timeout=1.2,
                        )
                        slot = normalize_slot(ctx.bot.player_inventory[36])
                        ctx.record_check(f"ench_{ename}_lvl{lvl}", slot, kind="exact")
                    # Also verify incompatible item (dirt) is rejected
                    ctx.cmd(f"clear {ctx.bot.username}", wait=0.01)
                    ctx.bot.player_inventory[36] = None
                    ctx.bot.send_command(
                        f"item replace entity {ctx.bot.username} hotbar.0 with minecraft:dirt 1"
                    )
                    ctx.bot.send_set_held_slot(0)
                    ctx.step_ticks(1)
                    ctx.bot.drain_until(
                        lambda c: c.player_inventory[36] is not None
                        and c.player_inventory[36].get("item") == "minecraft:dirt",
                        timeout=1.5,
                    )
                    ctx.cmd(f"enchant {ctx.bot.username} minecraft:{ename} 1", wait=0.03)
                    ctx.step_ticks(1)
                    dirt_slot = normalize_slot(ctx.bot.player_inventory[36])
                    ctx.record_check(f"ench_{ename}_reject_dirt", dirt_slot, kind="exact")
            return run

        scenarios.append(
            Scenario(
                id=f"gen_enchantments_batch_{bi:02d}",
                category="gen_enchantments",
                description=f"Registry sweep: /enchant levels & incompatibility ({len(batch)} enchantments, batch {bi})",
                run_fn=_make_run(batch),
                generated=True,
                meta={"batch_index": bi, "enchantments": [k for k, _ in batch]},
            )
        )
    return scenarios


# ==============================================================================
# 7. ALL STATUS EFFECTS x AMPLIFIERS (39 effects x 2 amps = 78 checks)
# ==============================================================================


def _gen_effect_scenarios(cat: RegistryCatalog) -> list[Scenario]:
    all_effs = sorted(cat.effects_by_name.keys())
    batches = _chunk_list(all_effs, 13)
    scenarios: list[Scenario] = []

    for bi, batch in enumerate(batches):
        def _make_run(eff_batch: list[str]):
            def run(ctx: ScenarioContext) -> None:
                ctx.cmd("gamerule naturalRegeneration false", wait=0.02)
                for eff in eff_batch:
                    for amp in (0, 1):
                        ctx.respawn_if_dead()
                        ctx.cmd(f"effect clear {ctx.bot.username}", wait=0.02)
                        ctx.cmd(f"effect give {ctx.bot.username} instant_health 1 10 true", wait=0.02)
                        ctx.step_ticks(2)
                        ctx.bot.drain_until(lambda c: c.health >= 19.9, timeout=1.2)
                        ctx.cmd(f"effect clear {ctx.bot.username}", wait=0.02)
                        ctx.step_ticks(2)
                        hp_before = ctx.bot.health
                        eff_dur = 1 if eff in ("instant_health", "instant_damage") else 10
                        ctx.cmd(f"effect give {ctx.bot.username} minecraft:{eff} {eff_dur} {amp} true", wait=0.04)
                        ctx.step_ticks(2)
                        if eff not in ("instant_health", "instant_damage"):
                            ctx.bot.drain_until(
                                lambda c, ek=f"minecraft:{eff}": ek in c.active_effects,
                                timeout=1.0,
                            )
                        ctx.bot.drain(0.03)
                        # Snapshot HP BEFORE attribute queries (players keep ticking DoTs like poison even when world is frozen!)
                        hp_delta = round(ctx.bot.health - hp_before, 2)
                        present = f"minecraft:{eff}" in ctx.bot.active_effects
                        eff_info = ctx.bot.active_effects.get(f"minecraft:{eff}")
                        spd = ctx.query_attribute_get(ctx.bot.username, "minecraft:movement_speed")
                        mh = ctx.query_attribute_get(ctx.bot.username, "minecraft:max_health")
                        ctx.record_check(
                            f"effect_{eff}_amp{amp}",
                            {
                                "present": present,
                                "amplifier": eff_info.get("amplifier") if eff_info else None,
                                "hp_delta": hp_delta,
                                "speed": round(spd, 5) if spd is not None else None,
                                "max_health": round(mh, 2) if mh is not None else None,
                            },
                            kind="tolerance",
                            eps=1e-3 if eff not in ("poison", "wither") else 1.5,
                        )
                ctx.cmd("gamerule naturalRegeneration true", wait=0.02)
            return run

        scenarios.append(
            Scenario(
                id=f"gen_effects_batch_{bi:02d}",
                category="gen_effects",
                description=f"Registry sweep: status effects x amplifiers 0 & 1 ({len(batch)} effects, batch {bi})",
                run_fn=_make_run(batch),
                generated=True,
                meta={"batch_index": bi, "effects": batch},
            )
        )
    return scenarios


# ==============================================================================
# 8. ALL DAMAGE TYPES REGISTRY SWEEP (49 damage types via `/damage`)
# ==============================================================================


def _gen_damage_type_scenarios(cat: RegistryCatalog) -> list[Scenario]:
    all_dts = sorted(cat.damage_types.keys())
    batches = _chunk_list(all_dts, 25)
    scenarios: list[Scenario] = []

    for bi, batch in enumerate(batches):
        def _make_run(dt_batch: list[str]):
            def run(ctx: ScenarioContext) -> None:
                ctx.cmd("gamerule naturalRegeneration false", wait=0.02)
                for dt in dt_batch:
                    ctx.respawn_if_dead()
                    ctx.cmd(f"effect give {ctx.bot.username} instant_health 1 10 true", wait=0.02)
                    ctx.step_ticks(12)  # clear 10-tick hurt invulnerability window cleanly!
                    ctx.bot.clear_capture()
                    hp_before = ctx.bot.health
                    ctx.cmd(f"damage {ctx.bot.username} 4 minecraft:{dt}", wait=0.04)
                    ctx.step_ticks(2)
                    dmg_evs = [
                        ev.get("damage_type")
                        for ev in ctx.bot.events
                        if ev["type"] == "damage_event" and ev.get("entity_id") == ctx.bot.entity_id
                    ]
                    ctx.record_check(
                        f"damage_type_{dt}",
                        {
                            "hp_delta": round(hp_before - ctx.bot.health, 2),
                            "damage_events": dmg_evs,
                        },
                        kind="tolerance",
                        eps=0.05,
                    )
                    ctx.respawn_if_dead()
                ctx.cmd("gamerule naturalRegeneration true", wait=0.02)
            return run

        scenarios.append(
            Scenario(
                id=f"gen_damage_types_batch_{bi:02d}",
                category="gen_damage_types",
                description=f"Registry sweep: /damage types HP delta & damage_event ({len(batch)} types, batch {bi})",
                run_fn=_make_run(batch),
                generated=True,
                meta={"batch_index": bi, "damage_types": batch},
            )
        )
    return scenarios


def get_generated_scenarios() -> list[Scenario]:
    cat = get_catalog()
    out: list[Scenario] = []
    out.extend(_gen_item_scenarios(cat))
    out.extend(_gen_recipe_scenarios(cat))
    out.extend(_gen_block_scenarios(cat))
    out.extend(_gen_entity_scenarios(cat))
    out.extend(_gen_food_scenarios(cat))
    out.extend(_gen_enchantment_scenarios(cat))
    out.extend(_gen_effect_scenarios(cat))
    out.extend(_gen_damage_type_scenarios(cat))
    return out
