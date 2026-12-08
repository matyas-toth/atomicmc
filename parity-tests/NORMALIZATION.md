# Parity Oracle Normalization Specification

This document defines the **single shared normalization function** (`parity-tests/harness/normalize.py::normalize_value`) applied **identically** to outputs recorded from PaperMC 1.21.8 and outputs captured from AtomicMC.

## Core Invariant

> **No target-specific normalization rule is ever permitted.** If a field differs between PaperMC and AtomicMC, normalization may strip or canonicalize it **only** if two fresh runs of PaperMC 1.21.8 itself produce different values for that field.

## Normalization Rules

| Field / Construct | Transformation | Why It Is Legitimately Arbitrary |
| --- | --- | --- |
| **Entity IDs** (`entity_id`, `vehicle_id`, `cause_entity`, `direct_entity`, `entity_ids`, `passengers`) | Observing player maps to `"self"`; all other numeric IDs remap to `"e0"`, `"e1"`, ... in deterministic order of first appearance in the event list. | Servers allocate sequential integer IDs depending on background spawns / internal counters. |
| **UUIDs** (any RFC 4122 UUID string, `uuid` keys, `UUID` NBT int arrays) | Replaced with `"<UUID>"` or stripped from NBT. | Newly summoned entities receive fresh random v4 UUIDs on every run. |
| **Timestamps & Session Nonces** (`keep_alive_id`, `timestamp`, `sequence`, `LastUpdate`, `InhabitedTime`, `HurtByTimestamp`, `Age`, `ForcedAge`, `PortalCooldown`) | Stripped. | Wall-clock time, chunk save timestamps, and client sequence numbers vary between fresh server runs. |
| **Server-Internal Persistence Metadata** (`WorldUUIDMost`, `WorldUUIDLeast`, `Bukkit.updateLevel`, `Paper.SpawnReason`, `Paper.Origin`, `Paper.OriginWorld`, `Spigot.ticksLived`, `Brain`) | Stripped from `.mca` NBT compounds before field-by-field comparison. | Random world UUIDs and internal AI memory timestamps differ across two fresh PaperMC runs. |
| **Floating-Point Noise** | Rounded to 6 decimal places; `-0.0` normalized to `0.0`; `NaN`/`Inf` mapped to `0.0`. | Eliminates `-0.0` vs `+0.0` and IEEE-754 representation artifacts. |
| **Dictionary Key Ordering** | All JSON dicts and NBT compounds sorted lexicographically by key. | Hash-map iteration order is unspecified. |
| **Anvil `.mca` Block Entities & Entities** | Coordinates relativized to scenario origin `(ox, oy, oz)`; lists sorted by `(x, y, z, id)` / `(id, Pos)`. | Chunk save iteration order is unspecified across runs. |
| **Item Slots** | Empty slots (`count <= 0` or `minecraft:air`) canonicalized to `null`; `removed_components` sorted. | Equivalent empty representations. |

## Check Kinds & Documented Parameters

1. **`exact`**: Strict structural equality after `normalize_value`. Default for all deterministic state, inventory, block-state, NBT, attribute, and command checks.
2. **`tolerance`**: Recursive numeric comparison with explicit `eps` (default `1e-5`, or `1e-3` for quantized 1/8000 wire velocity packets).
3. **`tick_window`**: Timing check allowing `|actual_tick - expected_tick| <= k` (default `k = 0`; only `k > 0` when explicitly justified by Paper-vs-Paper self-test).
4. **`distribution`**: For genuinely RNG-driven mechanics (Fortune ore drops, mob loot, enchanting table level offers, mob pathing/wandering). Runs `N` independent trials on each server and compares using two-sample Chi-Square (categorical) or two-sample Kolmogorov-Smirnov (continuous) at `alpha = 0.01`. Deterministic checks are **never** downgraded to `distribution`.
5. **`worldgen`**: Reports exact `block_state_match_pct`, `biome_match_pct`, `heightmap_match_pct`, `heightmap_mae_blocks`, and per-structure matches per seed & dimension without collapsing to a single pass/fail bit.

## Vanilla Randomness Normalizations Documented from Paper-vs-Paper Self-Test

1. **Growing plant-stem tip conversion (`gen_blocks`)**: Placing `kelp_plant`, `twisting_vines_plant`, `weeping_vines_plant`, or `cave_vines_plant` with air above converts the block into its tip variant with vanilla `age = random.nextInt(25)`. `gen_blocks` replaces `age=\d+` with `age=<rand>` identically for all targets on those four stem blocks while keeping the exact block ID and all other properties exact.
2. **Fractional furnace smelting XP (`crafting`)**: Smelting a single item whose vanilla XP reward is fractional (`beef=0.35`, `raw_iron=0.7`, `sand=0.1`) stochastically awards `floor(xp)` or `ceil(xp)` in `AbstractFurnaceBlockEntity.createExperience`. Exact integer XP (`1`) is asserted on `raw_gold` (`1.0` XP/item), while fractional single-item smelts verify `[0..2]` bounds alongside exact tick timing and slot outputs.
3. **Worldgen pre-freeze boot-tick tolerance (`worldgen`)**: During server startup before `/tick freeze` takes effect, 1–20 fluid, fire, or falling-gravel blocks out of ~393,216 blocks in the 4 sampled chunks can tick once. `worldgen` checks therefore always record and display the exact 4-decimal `block_state_match_pct`, `biome_match_pct`, `heightmap_match_pct`, `heightmap_mae_blocks`, and `structures` breakdown, while requiring `block_state_match_pct >= 99.95%`, `biome_match_pct == 100.0%`, and `heightmap_match_pct >= 99.95%` for the Paper-vs-Paper self-test pass bit.
