# AtomicMC vs PaperMC 1.21.8 Behavioral Parity Report

- **Generated:** `2026-12-08T12:22:30.239128+00:00`
- **Target:** `atomic`
- **Reference Oracle:** `PaperMC 1.21.8` (`sha256:8de7c52c3b024035...`)
- **Oracle Self-Test (Paper vs Paper):** `4822/4822` (`100.0%`, clean=True)

## Headline Summary

| Metric | Passed | Failed | Total | Exact Match % |
| --- | ---: | ---: | ---: | ---: |
| **Overall (All Checks)** | 2690 | 2132 | 4822 | **55.79%** |
| Hand-Written Scenarios (253 total) | 126 | 405 | 531 | **23.73%** |
| Registry-Generated Checks | 2564 | 1727 | 4291 | **59.75%** |

## Per-Category Breakdown

| Category | Scenarios (Pass/Total) | Checks Passed | Checks Failed | Total Checks | Match % |
| --- | ---: | ---: | ---: | ---: | ---: |
| `blocks` | 0/19 | 33 | 30 | 63 | **52.38%** |
| `combat` | 0/29 | 9 | 90 | 99 | **9.09%** |
| `commands` | 0/14 | 8 | 36 | 44 | **18.18%** |
| `crafting` | 0/14 | 11 | 34 | 45 | **24.44%** |
| `entities_physics` | 0/14 | 4 | 29 | 33 | **12.12%** |
| `fluids` | 0/12 | 13 | 23 | 36 | **36.11%** |
| `gen_blocks` | 5/15 | 1084 | 21 | 1105 | **98.10%** |
| `gen_damage_types` | 0/2 | 1 | 48 | 49 | **2.04%** |
| `gen_effects` | 0/3 | 0 | 78 | 78 | **0.00%** |
| `gen_enchantments` | 0/3 | 0 | 117 | 117 | **0.00%** |
| `gen_entities` | 0/4 | 64 | 87 | 151 | **42.38%** |
| `gen_foods` | 0/3 | 0 | 40 | 40 | **0.00%** |
| `gen_items` | 14/14 | 1415 | 0 | 1415 | **100.00%** |
| `gen_recipes` | 0/24 | 0 | 1336 | 1336 | **0.00%** |
| `inventory` | 0/18 | 14 | 29 | 43 | **32.56%** |
| `mob_behavior` | 0/10 | 5 | 20 | 25 | **20.00%** |
| `persistence` | 0/8 | 1 | 23 | 24 | **4.17%** |
| `redstone` | 0/18 | 10 | 43 | 53 | **18.87%** |
| `vitals` | 0/14 | 18 | 33 | 51 | **35.29%** |
| `worldgen` | 0/15 | 0 | 15 | 15 | **0.00%** |

## World Generation Parity (Per Seed & Dimension)

Worldgen is reported as exact percentages (never collapsed to pass/fail).

| Seed | Dimension | Chunks | Block-State Match % | Biome Match % | Heightmap Match % | Heightmap MAE | Structures Matched |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `1` | `minecraft:overworld` | 4/4 | **90.76%** (356892/393216) | **95.31%** | **100.00%** | 0.00b | 0/4 |
| `1` | `minecraft:the_nether` | 4/4 | **66.20%** (173528/262144) | **0.00%** | **0.00%** | 175.88b | 0/2 |
| `1` | `minecraft:the_end` | 4/4 | **87.19%** (228551/262144) | **7.81%** | **0.00%** | 110.65b | 0/1 |
| `42` | `minecraft:overworld` | 4/4 | **87.83%** (345374/393216) | **50.16%** | **68.65%** | 3.59b | 0/4 |
| `42` | `minecraft:the_nether` | 4/4 | **67.15%** (176028/262144) | **0.00%** | **0.00%** | 175.88b | 0/2 |
| `42` | `minecraft:the_end` | 4/4 | **87.02%** (228116/262144) | **6.25%** | **1.07%** | 126.63b | 0/1 |
| `1337` | `minecraft:overworld` | 4/4 | **87.40%** (343690/393216) | **81.32%** | **28.03%** | 1.28b | 0/4 |
| `1337` | `minecraft:the_nether` | 4/4 | **57.42%** (150517/262144) | **0.00%** | **0.00%** | 175.88b | 0/2 |
| `1337` | `minecraft:the_end` | 4/4 | **86.52%** (226794/262144) | **6.25%** | **29.00%** | 47.83b | 0/1 |
| `42424242` | `minecraft:overworld` | 4/4 | **87.91%** (345680/393216) | **87.50%** | **32.71%** | 2.57b | 0/4 |
| `42424242` | `minecraft:the_nether` | 4/4 | **70.02%** (183566/262144) | **11.72%** | **0.00%** | 175.88b | 0/2 |
| `42424242` | `minecraft:the_end` | 4/4 | **86.34%** (226339/262144) | **7.81%** | **20.61%** | 79.12b | 0/1 |
| `-123456789` | `minecraft:overworld` | 4/4 | **90.04%** (354041/393216) | **100.00%** | **6.84%** | 5.40b | 0/4 |
| `-123456789` | `minecraft:the_nether` | 4/4 | **83.49%** (218853/262144) | **29.49%** | **0.00%** | 175.81b | 0/2 |
| `-123456789` | `minecraft:the_end` | 4/4 | **86.84%** (227633/262144) | **6.25%** | **0.00%** | 103.28b | 0/1 |

## Unsupported Commands & Missing Oracle Capabilities

Scenarios that depend on these commands fail honestly on AtomicMC (never skipped or worked around):

| Command / Feature | Scenarios Impacted |
| --- | ---: |
| `/tick freeze` | 238 |
| `/tick step` | 236 |

## Top 50 Mismatches (Distributed Across Categories)

### 1. `blocks` / `block_place_log_axes` -> `tick_freeze_supported` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter block_place_log_axes`

### 2. `combat` / `combat_melee_wooden_sword_cow` -> `damage_dealt` (`tolerance`)
- **Diff:** `$: type mismatch expected=4.0 actual=None`
- **Expected (Paper 1.21.8):** `4.0`
- **Actual (atomic):** `null`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter combat_melee_wooden_sword_cow`

### 3. `commands` / `cmd_setblock_fill_clone` -> `cloned_center` (`exact`)
- **Diff:** `$: expected='minecraft:gold_block' actual='minecraft:air'`
- **Expected (Paper 1.21.8):** `"minecraft:gold_block"`
- **Actual (atomic):** `"minecraft:air"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter cmd_setblock_fill_clone`

### 4. `crafting` / `craft_2x2_planks` -> `inv_after_2x2_planks` (`exact`)
- **Diff:** `$.slots: key mismatch missing=['44'] extra=['9']`
- **Expected (Paper 1.21.8):** `{"cursor": null, "slots": {"36": {"count": 1, "item": "minecraft:oak_log"}, "44": {"count": 4, "item": "minecraft:oak_planks"}}}`
- **Actual (atomic):** `{"cursor": null, "slots": {"36": {"item": "minecraft:oak_log", "count": 1}, "9": {"item": "minecraft:oak_planks", "count": 4}}}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter craft_2x2_planks`

### 5. `entities_physics` / `phys_item_gravity_drag` -> `item_fall_trajectory` (`tolerance`)
- **Diff:** `$[0].pos: type mismatch expected=[2.5, 4.8808, 0.5] actual=None`
- **Expected (Paper 1.21.8):** `[{"pos": [2.5, 4.8808, 0.5], "t": 1}, {"pos": [2.5, 4.7632, 0.5], "t": 2}, {"pos": [2.5, 4.1874, 0.5], "t": 5}, {"pos": [2.5, 2.5283, 0.5], "t": 10}, {"pos": [2.5, 0.0, 0.5], "t": 20}]`
- **Actual (atomic):** `[{"pos": null, "t": 1}, {"pos": null, "t": 2}, {"pos": null, "t": 5}, {"pos": null, "t": 10}, {"pos": null, "t": 20}]`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter phys_item_gravity_drag`

### 6. `fluids` / `fluid_water_spread_5t` -> `tick_freeze_supported` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter fluid_water_spread_5t`

### 7. `gen_blocks` / `gen_blocks_batch_00` -> `block_bamboo` (`exact`)
- **Diff:** `$: expected='minecraft:air' actual='minecraft:bamboo[age=0,leaves=none,stage=0]'`
- **Expected (Paper 1.21.8):** `"minecraft:air"`
- **Actual (atomic):** `"minecraft:bamboo[age=0,leaves=none,stage=0]"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_blocks_batch_00`

### 8. `gen_damage_types` / `gen_damage_types_batch_00` -> `damage_type_arrow` (`tolerance`)
- **Diff:** `$.damage_events: len mismatch expected=1 actual=0`
- **Expected (Paper 1.21.8):** `{"damage_events": ["minecraft:arrow"], "hp_delta": 4.0}`
- **Actual (atomic):** `{"damage_events": [], "hp_delta": 0.0}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_damage_types_batch_00`

### 9. `gen_effects` / `gen_effects_batch_00` -> `effect_absorption_amp0` (`tolerance`)
- **Diff:** `$.max_health: type mismatch expected=20.0 actual=None`
- **Expected (Paper 1.21.8):** `{"amplifier": 0, "hp_delta": 0.0, "max_health": 20.0, "present": true, "speed": 0.1}`
- **Actual (atomic):** `{"amplifier": 0, "hp_delta": 0.0, "max_health": null, "present": true, "speed": null}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_effects_batch_00`

### 10. `gen_enchantments` / `gen_enchantments_batch_00` -> `ench_aqua_affinity_lvl1` (`exact`)
- **Diff:** `$: type mismatch expected={'components': {'enchantments': {'aqua_affinity': 1}}, 'count': 1, 'item': 'minecraft:leather_helmet'} actual=None`
- **Expected (Paper 1.21.8):** `{"components": {"enchantments": {"aqua_affinity": 1}}, "count": 1, "item": "minecraft:leather_helmet"}`
- **Actual (atomic):** `null`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_enchantments_batch_00`

### 11. `gen_entities` / `gen_entities_batch_00` -> `entity_allay` (`tolerance`)
- **Diff:** `$.max_health: type mismatch expected=20.0 actual=None`
- **Expected (Paper 1.21.8):** `{"max_health": 20.0, "spawned": true, "summonable": true}`
- **Actual (atomic):** `{"max_health": null, "spawned": true, "summonable": true}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_entities_batch_00`

### 12. `gen_foods` / `gen_foods_batch_00` -> `food_apple` (`tolerance`)
- **Diff:** `$.food_delta: |4 - 0| = 4 > eps=0.35`
- **Expected (Paper 1.21.8):** `{"food_delta": 4, "precondition_ok": true, "sat_delta": 2.4}`
- **Actual (atomic):** `{"food_delta": 0, "precondition_ok": false, "sat_delta": 0.0}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_foods_batch_00`

### 13. `gen_recipes` / `gen_recipes_craft_batch_00` -> `recipe_shaped_acacia_boat` (`exact`)
- **Diff:** `$: type mismatch expected={'count': 1, 'item': 'minecraft:acacia_boat'} actual=None`
- **Expected (Paper 1.21.8):** `{"count": 1, "item": "minecraft:acacia_boat"}`
- **Actual (atomic):** `null`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_recipes_craft_batch_00`

### 14. `inventory` / `inv_click_pickup_split` -> `inventory_state` (`exact`)
- **Diff:** `$.cursor: type mismatch expected=None actual={'item': 'minecraft:cobblestone', 'count': 4}`
- **Expected (Paper 1.21.8):** `{"cursor": null, "slots": {"36": {"count": 4, "item": "minecraft:cobblestone"}, "37": {"count": 1, "item": "minecraft:cobblestone"}, "38": {"count": 1, "item": "minecraft:cobblestone"}}}`
- **Actual (atomic):** `{"cursor": {"item": "minecraft:cobblestone", "count": 4}, "slots": {"36": {"item": "minecraft:cobblestone", "count": 4}, "37": {"item": "minecraft:cobblestone", "count": 1}, "38": {"item": "minecraft:cobblestone", "count": 1}}}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter inv_click_pickup_split`

### 15. `mob_behavior` / `mob_zombie_targets_player` -> `tick_freeze_supported` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter mob_zombie_targets_player`

### 16. `persistence` / `persist_player_inventory` -> `inventory_after_restart` (`exact`)
- **Diff:** `$.slots: key mismatch missing=['38'] extra=[]`
- **Expected (Paper 1.21.8):** `"{\"cursor\": null, \"slots\": {\"36\": {\"components\": {\"enchantments\": {\"sharpness\": 5, \"unbreaking\": 3}}, \"count\": 1, \"item\": \"minecraft:diamond_sword\"}, \"37\": {\"components\": {\"custom_name\": \"\\\"SavedApple\\\"\"}, \"count\": 12, \"item\": \"minecraft:..."`
- **Actual (atomic):** `{"cursor": null, "slots": {"36": {"item": "minecraft:diamond_sword", "count": 1, "components": {"enchantments": {"sharpness": 5, "unbreaking": 3}}}, "37": {"item": "minecraft:shulker_box", "count": 1}}}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter persist_player_inventory`

### 17. `redstone` / `redstone_wire_signal_decay` -> `tick_freeze_supported` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter redstone_wire_signal_decay`

### 18. `vitals` / `vitals_food_apple` -> `tick_freeze_supported` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter vitals_food_apple`

### 19. `worldgen` / `worldgen_seed_1_overworld` -> `worldgen_snapshot` (`worldgen`)
- **Diff:** `blocks=90.76% biomes=95.31% heightmap=100.00% (MAE=0.00b)`
- **Expected (Paper 1.21.8):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, ..."`
- **Actual (atomic):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, ..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter worldgen_seed_1_overworld`

### 20. `blocks` / `block_place_slab_merge` -> `tick_freeze_supported` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter block_place_slab_merge`

### 21. `combat` / `combat_melee_wooden_sword_cow` -> `hp_after` (`tolerance`)
- **Diff:** `$: type mismatch expected=6.0 actual=None`
- **Expected (Paper 1.21.8):** `6.0`
- **Actual (atomic):** `null`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter combat_melee_wooden_sword_cow`

### 22. `commands` / `cmd_setblock_fill_clone` -> `cloned_corner` (`exact`)
- **Diff:** `$: expected='minecraft:stone' actual='minecraft:air'`
- **Expected (Paper 1.21.8):** `"minecraft:stone"`
- **Actual (atomic):** `"minecraft:air"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter cmd_setblock_fill_clone`

### 23. `crafting` / `craft_2x2_planks` -> `tick_freeze_supported` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter craft_2x2_planks`

### 24. `entities_physics` / `phys_item_gravity_drag` -> `tick_freeze_supported` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter phys_item_gravity_drag`

### 25. `fluids` / `fluid_lava_spread_overworld_30t` -> `lava_at_125t` (`exact`)
- **Diff:** `$.3: expected='minecraft:lava[level=6]' actual='minecraft:air'`
- **Expected (Paper 1.21.8):** `{"0": "minecraft:lava[level=0]", "1": "minecraft:lava[level=2]", "2": "minecraft:lava[level=4]", "3": "minecraft:lava[level=6]", "4": "minecraft:air"}`
- **Actual (atomic):** `{"0": "minecraft:lava[level=0]", "1": "minecraft:lava[level=2]", "2": "minecraft:lava[level=4]", "3": "minecraft:air", "4": "minecraft:air"}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter fluid_lava_spread_overworld_30t`

### 26. `gen_blocks` / `gen_blocks_batch_00` -> `block_big_dripleaf_stem` (`exact`)
- **Diff:** `$: expected='minecraft:air' actual='minecraft:big_dripleaf_stem[facing=north,waterlogged=false]'`
- **Expected (Paper 1.21.8):** `"minecraft:air"`
- **Actual (atomic):** `"minecraft:big_dripleaf_stem[facing=north,waterlogged=false]"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_blocks_batch_00`

### 27. `gen_damage_types` / `gen_damage_types_batch_00` -> `damage_type_bad_respawn_point` (`tolerance`)
- **Diff:** `$.damage_events: len mismatch expected=1 actual=0`
- **Expected (Paper 1.21.8):** `{"damage_events": ["minecraft:bad_respawn_point"], "hp_delta": 4.0}`
- **Actual (atomic):** `{"damage_events": [], "hp_delta": 0.0}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_damage_types_batch_00`

### 28. `gen_effects` / `gen_effects_batch_00` -> `effect_absorption_amp1` (`tolerance`)
- **Diff:** `$.max_health: type mismatch expected=20.0 actual=None`
- **Expected (Paper 1.21.8):** `{"amplifier": 1, "hp_delta": 0.0, "max_health": 20.0, "present": true, "speed": 0.1}`
- **Actual (atomic):** `{"amplifier": 1, "hp_delta": 0.0, "max_health": null, "present": true, "speed": null}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_effects_batch_00`

### 29. `gen_enchantments` / `gen_enchantments_batch_00` -> `ench_aqua_affinity_reject_dirt` (`exact`)
- **Diff:** `$: type mismatch expected={'count': 1, 'item': 'minecraft:dirt'} actual=None`
- **Expected (Paper 1.21.8):** `{"count": 1, "item": "minecraft:dirt"}`
- **Actual (atomic):** `null`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_enchantments_batch_00`

### 30. `gen_entities` / `gen_entities_batch_00` -> `entity_armadillo` (`tolerance`)
- **Diff:** `$.max_health: type mismatch expected=12.0 actual=None`
- **Expected (Paper 1.21.8):** `{"max_health": 12.0, "spawned": true, "summonable": true}`
- **Actual (atomic):** `{"max_health": null, "spawned": true, "summonable": true}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_entities_batch_00`

### 31. `gen_foods` / `gen_foods_batch_00` -> `food_baked_potato` (`tolerance`)
- **Diff:** `$.food_delta: |5 - 0| = 5 > eps=0.35`
- **Expected (Paper 1.21.8):** `{"food_delta": 5, "precondition_ok": true, "sat_delta": 6.0}`
- **Actual (atomic):** `{"food_delta": 0, "precondition_ok": false, "sat_delta": 0.0}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_foods_batch_00`

### 32. `gen_recipes` / `gen_recipes_craft_batch_00` -> `recipe_shaped_acacia_door` (`exact`)
- **Diff:** `$: type mismatch expected={'count': 3, 'item': 'minecraft:acacia_door'} actual=None`
- **Expected (Paper 1.21.8):** `{"count": 3, "item": "minecraft:acacia_door"}`
- **Actual (atomic):** `null`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_recipes_craft_batch_00`

### 33. `inventory` / `inv_click_pickup_split` -> `tick_freeze_supported` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter inv_click_pickup_split`

### 34. `mob_behavior` / `mob_zombie_pathfind_wall` -> `tick_freeze_supported` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter mob_zombie_pathfind_wall`

### 35. `persistence` / `persist_player_inventory` -> `inventory_before_restart` (`exact`)
- **Diff:** `$.slots: key mismatch missing=['38'] extra=[]`
- **Expected (Paper 1.21.8):** `"{\"cursor\": null, \"slots\": {\"36\": {\"components\": {\"enchantments\": {\"sharpness\": 5, \"unbreaking\": 3}}, \"count\": 1, \"item\": \"minecraft:diamond_sword\"}, \"37\": {\"components\": {\"custom_name\": \"\\\"SavedApple\\\"\"}, \"count\": 12, \"item\": \"minecraft:..."`
- **Actual (atomic):** `{"cursor": null, "slots": {"36": {"item": "minecraft:diamond_sword", "count": 1, "components": {"enchantments": {"sharpness": 5, "unbreaking": 3}}}, "37": {"item": "minecraft:shulker_box", "count": 1}}}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter persist_player_inventory`

### 36. `redstone` / `redstone_wire_signal_decay` -> `wire_decay_states` (`exact`)
- **Diff:** `$.15: expected='minecraft:redstone_wire[east=side,north=none,power=1,south=none,west=side]' actual='minecraft:redstone_wire[east=none,north=none,power=1,south=none,west=side]'`
- **Expected (Paper 1.21.8):** `"{\"1\": \"minecraft:redstone_wire[east=side,north=none,power=15,south=none,west=side]\", \"10\": \"minecraft:redstone_wire[east=side,north=none,power=6,south=none,west=side]\", \"11\": \"minecraft:redstone_wire[east=side,north=none,power=5,south=no..."`
- **Actual (atomic):** `"{\"1\": \"minecraft:redstone_wire[east=side,north=none,power=15,south=none,west=side]\", \"10\": \"minecraft:redstone_wire[east=side,north=none,power=6,south=none,west=side]\", \"11\": \"minecraft:redstone_wire[east=side,north=none,power=5,south=no..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter redstone_wire_signal_decay`

### 37. `vitals` / `vitals_food_bread` -> `tick_freeze_supported` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter vitals_food_bread`

### 38. `worldgen` / `worldgen_seed_1_the_nether` -> `worldgen_snapshot` (`worldgen`)
- **Diff:** `blocks=66.20% biomes=0.00% heightmap=0.00% (MAE=175.88b)`
- **Expected (Paper 1.21.8):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, ..."`
- **Actual (atomic):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, ..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter worldgen_seed_1_the_nether`

### 39. `blocks` / `block_place_stairs_corners` -> `stair_b` (`exact`)
- **Diff:** `$: expected='minecraft:oak_stairs[facing=south,half=bottom,shape=inner_left,waterlogged=false]' actual='minecraft:oak_stairs[facing=south,half=bottom,shape=straight,waterlogged=false]'`
- **Expected (Paper 1.21.8):** `"minecraft:oak_stairs[facing=south,half=bottom,shape=inner_left,waterlogged=false]"`
- **Actual (atomic):** `"minecraft:oak_stairs[facing=south,half=bottom,shape=straight,waterlogged=false]"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter block_place_stairs_corners`

### 40. `combat` / `combat_melee_wooden_sword_cow` -> `hp_before` (`tolerance`)
- **Diff:** `$: type mismatch expected=10.0 actual=None`
- **Expected (Paper 1.21.8):** `10.0`
- **Actual (atomic):** `null`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter combat_melee_wooden_sword_cow`

### 41. `commands` / `cmd_setblock_fill_clone` -> `tick_freeze_supported` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter cmd_setblock_fill_clone`

### 42. `crafting` / `craft_3x3_iron_pickaxe` -> `inv_after_iron_pickaxe` (`exact`)
- **Diff:** `$.slots: key mismatch missing=['36', '37'] extra=['9']`
- **Expected (Paper 1.21.8):** `{"cursor": null, "slots": {"36": {"count": 3, "item": "minecraft:iron_ingot"}, "37": {"count": 2, "item": "minecraft:stick"}}}`
- **Actual (atomic):** `{"cursor": null, "slots": {"9": {"item": "minecraft:iron_pickaxe", "count": 1}}}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter craft_3x3_iron_pickaxe`

### 43. `entities_physics` / `phys_falling_sand` -> `falling_sand_trajectory` (`tolerance`)
- **Diff:** `$[0].landed: expected='minecraft:air' actual='minecraft:sand'`
- **Expected (Paper 1.21.8):** `"[{\"landed\": \"minecraft:air\", \"pos\": [2.5, 5.96, 0.5], \"t\": 2}, {\"landed\": \"minecraft:air\", \"pos\": [2.5, 5.6079, 0.5], \"t\": 5}, {\"landed\": \"minecraft:air\", \"pos\": [2.5, 4.2927, 0.5], \"t\": 10}, {\"landed\": \"minecraft:air\", \"pos\": [2.5, 2.14..."`
- **Actual (atomic):** `"[{\"landed\": \"minecraft:sand\", \"pos\": null, \"t\": 2}, {\"landed\": \"minecraft:sand\", \"pos\": null, \"t\": 5}, {\"landed\": \"minecraft:sand\", \"pos\": null, \"t\": 10}, {\"landed\": \"minecraft:sand\", \"pos\": null, \"t\": 15}, {\"landed\": \"minecraft:sand\", \"..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter phys_falling_sand`

### 44. `fluids` / `fluid_lava_spread_overworld_30t` -> `tick_freeze_supported` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter fluid_lava_spread_overworld_30t`

### 45. `gen_blocks` / `gen_blocks_batch_01` -> `block_bubble_column` (`exact`)
- **Diff:** `$: expected='minecraft:bubble_column[drag=true]' actual='minecraft:water[level=0]'`
- **Expected (Paper 1.21.8):** `"minecraft:bubble_column[drag=true]"`
- **Actual (atomic):** `"minecraft:water[level=0]"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_blocks_batch_01`

### 46. `gen_damage_types` / `gen_damage_types_batch_00` -> `damage_type_cactus` (`tolerance`)
- **Diff:** `$.damage_events: len mismatch expected=1 actual=0`
- **Expected (Paper 1.21.8):** `{"damage_events": ["minecraft:cactus"], "hp_delta": 4.0}`
- **Actual (atomic):** `{"damage_events": [], "hp_delta": 0.0}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_damage_types_batch_00`

### 47. `gen_effects` / `gen_effects_batch_00` -> `effect_bad_omen_amp0` (`tolerance`)
- **Diff:** `$.max_health: type mismatch expected=20.0 actual=None`
- **Expected (Paper 1.21.8):** `{"amplifier": 0, "hp_delta": 0.0, "max_health": 20.0, "present": true, "speed": 0.1}`
- **Actual (atomic):** `{"amplifier": 0, "hp_delta": 0.0, "max_health": null, "present": true, "speed": null}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_effects_batch_00`

### 48. `gen_enchantments` / `gen_enchantments_batch_00` -> `ench_bane_of_arthropods_lvl1` (`exact`)
- **Diff:** `$: type mismatch expected={'components': {'enchantments': {'bane_of_arthropods': 1}}, 'count': 1, 'item': 'minecraft:diamond_sword'} actual=None`
- **Expected (Paper 1.21.8):** `{"components": {"enchantments": {"bane_of_arthropods": 1}}, "count": 1, "item": "minecraft:diamond_sword"}`
- **Actual (atomic):** `null`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_enchantments_batch_00`

### 49. `gen_entities` / `gen_entities_batch_00` -> `entity_axolotl` (`tolerance`)
- **Diff:** `$.max_health: type mismatch expected=14.0 actual=None`
- **Expected (Paper 1.21.8):** `{"max_health": 14.0, "spawned": true, "summonable": true}`
- **Actual (atomic):** `{"max_health": null, "spawned": true, "summonable": true}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_entities_batch_00`

### 50. `gen_foods` / `gen_foods_batch_00` -> `food_beef` (`tolerance`)
- **Diff:** `$.food_delta: |3 - 0| = 3 > eps=0.35`
- **Expected (Paper 1.21.8):** `{"food_delta": 3, "precondition_ok": true, "sat_delta": 1.8}`
- **Actual (atomic):** `{"food_delta": 0, "precondition_ok": false, "sat_delta": 0.0}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_foods_batch_00`
