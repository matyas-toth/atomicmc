# AtomicMC vs PaperMC 1.21.8 Behavioral Parity Report

- **Generated:** `2026-12-08T14:15:43.653114+00:00`
- **Target:** `atomic`
- **Reference Oracle:** `PaperMC 1.21.8` (`sha256:8de7c52c3b024035...`)
- **Oracle Self-Test (Paper vs Paper):** `4822/4822` (`100.0%`, clean=True)

## Headline Summary

| Metric | Passed | Failed | Total | Exact Match % |
| --- | ---: | ---: | ---: | ---: |
| **Overall (All Checks)** | 4577 | 245 | 4822 | **94.92%** |
| Hand-Written Scenarios (253 total) | 398 | 133 | 531 | **74.95%** |
| Registry-Generated Checks | 4179 | 112 | 4291 | **97.39%** |

## Per-Category Breakdown

| Category | Scenarios (Pass/Total) | Checks Passed | Checks Failed | Total Checks | Match % |
| --- | ---: | ---: | ---: | ---: | ---: |
| `blocks` | 10/19 | 52 | 11 | 63 | **82.54%** |
| `combat` | 12/29 | 69 | 30 | 99 | **69.70%** |
| `commands` | 13/14 | 43 | 1 | 44 | **97.73%** |
| `crafting` | 6/14 | 36 | 9 | 45 | **80.00%** |
| `entities_physics` | 4/14 | 21 | 12 | 33 | **63.64%** |
| `fluids` | 7/12 | 28 | 8 | 36 | **77.78%** |
| `gen_blocks` | 5/15 | 1084 | 21 | 1105 | **98.10%** |
| `gen_damage_types` | 0/2 | 37 | 12 | 49 | **75.51%** |
| `gen_effects` | 0/3 | 67 | 11 | 78 | **85.90%** |
| `gen_enchantments` | 3/3 | 117 | 0 | 117 | **100.00%** |
| `gen_entities` | 0/4 | 127 | 24 | 151 | **84.11%** |
| `gen_foods` | 2/3 | 39 | 1 | 40 | **97.50%** |
| `gen_items` | 14/14 | 1415 | 0 | 1415 | **100.00%** |
| `gen_recipes` | 19/24 | 1293 | 43 | 1336 | **96.78%** |
| `inventory` | 8/18 | 33 | 10 | 43 | **76.74%** |
| `mob_behavior` | 8/10 | 23 | 2 | 25 | **92.00%** |
| `persistence` | 8/8 | 24 | 0 | 24 | **100.00%** |
| `redstone` | 3/18 | 30 | 23 | 53 | **56.60%** |
| `vitals` | 6/14 | 39 | 12 | 51 | **76.47%** |
| `worldgen` | 0/15 | 0 | 15 | 15 | **0.00%** |

## World Generation Parity (Per Seed & Dimension)

Worldgen is reported as exact percentages (never collapsed to pass/fail).

| Seed | Dimension | Chunks | Block-State Match % | Biome Match % | Heightmap Match % | Heightmap MAE | Structures Matched |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `1` | `minecraft:overworld` | 4/4 | **90.76%** (356892/393216) | **95.31%** | **100.00%** | 0.00b | 0/4 |
| `1` | `minecraft:the_nether` | 4/4 | **66.20%** (173528/262144) | **0.00%** | **0.00%** | 175.88b | 0/2 |
| `1` | `minecraft:the_end` | 4/4 | **87.19%** (228551/262144) | **15.62%** | **0.00%** | 110.65b | 0/1 |
| `42` | `minecraft:overworld` | 4/4 | **87.83%** (345374/393216) | **50.16%** | **68.65%** | 3.59b | 0/4 |
| `42` | `minecraft:the_nether` | 4/4 | **67.15%** (176028/262144) | **0.00%** | **0.00%** | 175.88b | 0/2 |
| `42` | `minecraft:the_end` | 4/4 | **87.02%** (228116/262144) | **14.06%** | **1.07%** | 126.63b | 0/1 |
| `1337` | `minecraft:overworld` | 4/4 | **87.40%** (343690/393216) | **81.32%** | **28.03%** | 1.28b | 0/4 |
| `1337` | `minecraft:the_nether` | 4/4 | **57.42%** (150514/262144) | **0.00%** | **0.00%** | 175.88b | 0/2 |
| `1337` | `minecraft:the_end` | 4/4 | **86.52%** (226794/262144) | **14.06%** | **29.00%** | 47.83b | 0/1 |
| `42424242` | `minecraft:overworld` | 4/4 | **87.91%** (345680/393216) | **87.50%** | **32.71%** | 2.57b | 0/4 |
| `42424242` | `minecraft:the_nether` | 4/4 | **70.03%** (183574/262144) | **11.72%** | **0.00%** | 175.88b | 0/2 |
| `42424242` | `minecraft:the_end` | 4/4 | **86.34%** (226339/262144) | **17.19%** | **20.61%** | 79.12b | 0/1 |
| `-123456789` | `minecraft:overworld` | 4/4 | **90.04%** (354041/393216) | **100.00%** | **6.84%** | 5.40b | 0/4 |
| `-123456789` | `minecraft:the_nether` | 4/4 | **83.49%** (218854/262144) | **38.87%** | **0.00%** | 175.81b | 0/2 |
| `-123456789` | `minecraft:the_end` | 4/4 | **86.84%** (227633/262144) | **15.62%** | **0.00%** | 103.28b | 0/1 |

## Unsupported Commands & Missing Oracle Capabilities

Scenarios that depend on these commands fail honestly on AtomicMC (never skipped or worked around):

_None detected._

## Top 50 Mismatches (Distributed Across Categories)

### 1. `blocks` / `block_place_stairs_corners` -> `stair_b` (`exact`)
- **Diff:** `$: expected='minecraft:oak_stairs[facing=south,half=bottom,shape=inner_left,waterlogged=false]' actual='minecraft:oak_stairs[facing=south,half=bottom,shape=straight,waterlogged=false]'`
- **Expected (Paper 1.21.8):** `"minecraft:oak_stairs[facing=south,half=bottom,shape=inner_left,waterlogged=false]"`
- **Actual (atomic):** `"minecraft:oak_stairs[facing=south,half=bottom,shape=straight,waterlogged=false]"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter block_place_stairs_corners`

### 2. `combat` / `combat_melee_diamond_sword_spider_bane_of_arthropods5` -> `damage_dealt` (`tolerance`)
- **Diff:** `$: type mismatch expected=None actual=19.5`
- **Expected (Paper 1.21.8):** `null`
- **Actual (atomic):** `19.5`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter combat_melee_diamond_sword_spider_bane_of_arthropods5`

### 3. `commands` / `cmd_xp_set_add_query` -> `xp_state` (`exact`)
- **Diff:** `$.total: expected=10 actual=130`
- **Expected (Paper 1.21.8):** `{"level": 5, "total": 10}`
- **Actual (atomic):** `{"level": 5, "total": 130}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter cmd_xp_set_add_query`

### 4. `crafting` / `craft_2x2_planks` -> `inv_after_2x2_planks` (`exact`)
- **Diff:** `$.slots: key mismatch missing=['44'] extra=['9']`
- **Expected (Paper 1.21.8):** `{"cursor": null, "slots": {"36": {"count": 1, "item": "minecraft:oak_log"}, "44": {"count": 4, "item": "minecraft:oak_planks"}}}`
- **Actual (atomic):** `{"cursor": null, "slots": {"36": {"item": "minecraft:oak_log", "count": 1}, "9": {"item": "minecraft:oak_planks", "count": 4}}}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter craft_2x2_planks`

### 5. `entities_physics` / `phys_item_gravity_drag` -> `item_fall_trajectory` (`tolerance`)
- **Diff:** `$[0].pos[1]: |4.8808 - 5.0| = 0.1192 > eps=0.05`
- **Expected (Paper 1.21.8):** `[{"pos": [2.5, 4.8808, 0.5], "t": 1}, {"pos": [2.5, 4.7632, 0.5], "t": 2}, {"pos": [2.5, 4.1874, 0.5], "t": 5}, {"pos": [2.5, 2.5283, 0.5], "t": 10}, {"pos": [2.5, 0.0, 0.5], "t": 20}]`
- **Actual (atomic):** `[{"pos": [2.5, 5.0, 0.5], "t": 1}, {"pos": [2.5, 5.0, 0.5], "t": 2}, {"pos": [2.5, 5.0, 0.5], "t": 5}, {"pos": [2.5, 5.0, 0.5], "t": 10}, {"pos": [2.5, 5.0, 0.5], "t": 20}]`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter phys_item_gravity_drag`

### 6. `fluids` / `fluid_waterlogging_slab` -> `adjacent_water_flow` (`exact`)
- **Diff:** `$: expected='minecraft:air' actual='minecraft:water[level=1]'`
- **Expected (Paper 1.21.8):** `"minecraft:air"`
- **Actual (atomic):** `"minecraft:water[level=1]"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter fluid_waterlogging_slab`

### 7. `gen_blocks` / `gen_blocks_batch_00` -> `block_bamboo` (`exact`)
- **Diff:** `$: expected='minecraft:air' actual='minecraft:bamboo[age=0,leaves=none,stage=0]'`
- **Expected (Paper 1.21.8):** `"minecraft:air"`
- **Actual (atomic):** `"minecraft:bamboo[age=0,leaves=none,stage=0]"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_blocks_batch_00`

### 8. `gen_damage_types` / `gen_damage_types_batch_00` -> `damage_type_arrow` (`tolerance`)
- **Diff:** `$.hp_delta: |4.0 - 2.0| = 2 > eps=0.05`
- **Expected (Paper 1.21.8):** `{"damage_events": ["minecraft:arrow"], "hp_delta": 4.0}`
- **Actual (atomic):** `{"damage_events": ["minecraft:arrow"], "hp_delta": 2.0}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_damage_types_batch_00`

### 9. `gen_effects` / `gen_effects_batch_00` -> `effect_health_boost_amp0` (`tolerance`)
- **Diff:** `$.max_health: |24.0 - 20.0| = 4 > eps=0.001`
- **Expected (Paper 1.21.8):** `{"amplifier": 0, "hp_delta": 0.0, "max_health": 24.0, "present": true, "speed": 0.1}`
- **Actual (atomic):** `{"amplifier": 0, "hp_delta": 0.0, "max_health": 20.0, "present": true, "speed": 0.1}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_effects_batch_00`

### 10. `gen_entities` / `gen_entities_batch_00` -> `entity_armadillo` (`tolerance`)
- **Diff:** `$.max_health: |12.0 - 10.0| = 2 > eps=0.0001`
- **Expected (Paper 1.21.8):** `{"max_health": 12.0, "spawned": true, "summonable": true}`
- **Actual (atomic):** `{"max_health": 10.0, "spawned": true, "summonable": true}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_entities_batch_00`

### 11. `gen_foods` / `gen_foods_batch_02` -> `food_rabbit_stew` (`tolerance`)
- **Diff:** `$.sat_delta: |9.0 - 6.0| = 3 > eps=0.35`
- **Expected (Paper 1.21.8):** `{"food_delta": 10, "precondition_ok": true, "sat_delta": 9.0}`
- **Actual (atomic):** `{"food_delta": 10, "precondition_ok": true, "sat_delta": 6.0}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_foods_batch_02`

### 12. `gen_recipes` / `gen_recipes_craft_batch_12` -> `recipe_shapeless_suspicious_stew` (`exact`)
- **Diff:** `$: key mismatch missing=['components'] extra=[]`
- **Expected (Paper 1.21.8):** `{"components": {"suspicious_stew_effects": "<unparsed_component>"}, "count": 1, "item": "minecraft:suspicious_stew"}`
- **Actual (atomic):** `{"item": "minecraft:suspicious_stew", "count": 1}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_recipes_craft_batch_12`

### 13. `inventory` / `inv_click_pickup_split` -> `inventory_state` (`exact`)
- **Diff:** `$.cursor: type mismatch expected=None actual={'item': 'minecraft:cobblestone', 'count': 4}`
- **Expected (Paper 1.21.8):** `{"cursor": null, "slots": {"36": {"count": 4, "item": "minecraft:cobblestone"}, "37": {"count": 1, "item": "minecraft:cobblestone"}, "38": {"count": 1, "item": "minecraft:cobblestone"}}}`
- **Actual (atomic):** `{"cursor": {"item": "minecraft:cobblestone", "count": 4}, "slots": {"36": {"item": "minecraft:cobblestone", "count": 4}, "37": {"item": "minecraft:cobblestone", "count": 1}, "38": {"item": "minecraft:cobblestone", "count": 1}}}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter inv_click_pickup_split`

### 14. `mob_behavior` / `mob_hostile_despawn_128` -> `zombie_despawned_beyond_128` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter mob_hostile_despawn_128`

### 15. `redstone` / `redstone_wire_signal_decay` -> `wire_decay_states` (`exact`)
- **Diff:** `$.15: expected='minecraft:redstone_wire[east=side,north=none,power=1,south=none,west=side]' actual='minecraft:redstone_wire[east=none,north=none,power=1,south=none,west=side]'`
- **Expected (Paper 1.21.8):** `"{\"1\": \"minecraft:redstone_wire[east=side,north=none,power=15,south=none,west=side]\", \"10\": \"minecraft:redstone_wire[east=side,north=none,power=6,south=none,west=side]\", \"11\": \"minecraft:redstone_wire[east=side,north=none,power=5,south=no..."`
- **Actual (atomic):** `"{\"1\": \"minecraft:redstone_wire[east=side,north=none,power=15,south=none,west=side]\", \"10\": \"minecraft:redstone_wire[east=side,north=none,power=6,south=none,west=side]\", \"11\": \"minecraft:redstone_wire[east=side,north=none,power=5,south=no..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter redstone_wire_signal_decay`

### 16. `vitals` / `vitals_food_golden_apple` -> `saturation_delta` (`tolerance`)
- **Diff:** `$: |0.0 - 2.0| = 2 > eps=0.1`
- **Expected (Paper 1.21.8):** `0.0`
- **Actual (atomic):** `2.0`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter vitals_food_golden_apple`

### 17. `worldgen` / `worldgen_seed_1_overworld` -> `worldgen_snapshot` (`worldgen`)
- **Diff:** `blocks=90.76% biomes=95.31% heightmap=100.00% (MAE=0.00b)`
- **Expected (Paper 1.21.8):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, ..."`
- **Actual (atomic):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, ..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter worldgen_seed_1_overworld`

### 18. `blocks` / `block_break_stone_wooden_pickaxe` -> `broken_at_expected_time` (`exact`)
- **Diff:** `$: expected=False actual=True`
- **Expected (Paper 1.21.8):** `false`
- **Actual (atomic):** `true`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter block_break_stone_wooden_pickaxe`

### 19. `combat` / `combat_melee_diamond_sword_spider_bane_of_arthropods5` -> `hp_after` (`tolerance`)
- **Diff:** `$: type mismatch expected=None actual=0.5`
- **Expected (Paper 1.21.8):** `null`
- **Actual (atomic):** `0.5`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter combat_melee_diamond_sword_spider_bane_of_arthropods5`

### 20. `crafting` / `craft_3x3_iron_pickaxe` -> `inv_after_iron_pickaxe` (`exact`)
- **Diff:** `$.slots: key mismatch missing=['36', '37'] extra=['9']`
- **Expected (Paper 1.21.8):** `{"cursor": null, "slots": {"36": {"count": 3, "item": "minecraft:iron_ingot"}, "37": {"count": 2, "item": "minecraft:stick"}}}`
- **Actual (atomic):** `{"cursor": null, "slots": {"9": {"item": "minecraft:iron_pickaxe", "count": 1}}}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter craft_3x3_iron_pickaxe`

### 21. `entities_physics` / `phys_falling_sand` -> `falling_sand_trajectory` (`tolerance`)
- **Diff:** `$[0].pos: type mismatch expected=[2.5, 5.96, 0.5] actual=None`
- **Expected (Paper 1.21.8):** `"[{\"landed\": \"minecraft:air\", \"pos\": [2.5, 5.96, 0.5], \"t\": 2}, {\"landed\": \"minecraft:air\", \"pos\": [2.5, 5.6079, 0.5], \"t\": 5}, {\"landed\": \"minecraft:air\", \"pos\": [2.5, 4.2927, 0.5], \"t\": 10}, {\"landed\": \"minecraft:air\", \"pos\": [2.5, 2.14..."`
- **Actual (atomic):** `"[{\"landed\": \"minecraft:air\", \"pos\": null, \"t\": 2}, {\"landed\": \"minecraft:air\", \"pos\": null, \"t\": 5}, {\"landed\": \"minecraft:air\", \"pos\": null, \"t\": 10}, {\"landed\": \"minecraft:sand\", \"pos\": null, \"t\": 15}, {\"landed\": \"minecraft:sand\", \"pos..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter phys_falling_sand`

### 22. `fluids` / `fluid_waterlogging_slab` -> `slab_waterlogged` (`exact`)
- **Diff:** `$: expected='minecraft:oak_slab[type=bottom,waterlogged=false]' actual='minecraft:oak_slab[type=bottom,waterlogged=true]'`
- **Expected (Paper 1.21.8):** `"minecraft:oak_slab[type=bottom,waterlogged=false]"`
- **Actual (atomic):** `"minecraft:oak_slab[type=bottom,waterlogged=true]"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter fluid_waterlogging_slab`

### 23. `gen_blocks` / `gen_blocks_batch_00` -> `block_big_dripleaf_stem` (`exact`)
- **Diff:** `$: expected='minecraft:air' actual='minecraft:big_dripleaf_stem[facing=north,waterlogged=false]'`
- **Expected (Paper 1.21.8):** `"minecraft:air"`
- **Actual (atomic):** `"minecraft:big_dripleaf_stem[facing=north,waterlogged=false]"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_blocks_batch_00`

### 24. `gen_damage_types` / `gen_damage_types_batch_00` -> `damage_type_bad_respawn_point` (`tolerance`)
- **Diff:** `$.hp_delta: |4.0 - 2.0| = 2 > eps=0.05`
- **Expected (Paper 1.21.8):** `{"damage_events": ["minecraft:bad_respawn_point"], "hp_delta": 4.0}`
- **Actual (atomic):** `{"damage_events": ["minecraft:bad_respawn_point"], "hp_delta": 2.0}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_damage_types_batch_00`

### 25. `gen_effects` / `gen_effects_batch_00` -> `effect_health_boost_amp1` (`tolerance`)
- **Diff:** `$.max_health: |28.0 - 20.0| = 8 > eps=0.001`
- **Expected (Paper 1.21.8):** `{"amplifier": 1, "hp_delta": 0.0, "max_health": 28.0, "present": true, "speed": 0.1}`
- **Actual (atomic):** `{"amplifier": 1, "hp_delta": 0.0, "max_health": 20.0, "present": true, "speed": 0.1}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_effects_batch_00`

### 26. `gen_entities` / `gen_entities_batch_00` -> `entity_axolotl` (`tolerance`)
- **Diff:** `$.max_health: |14.0 - 10.0| = 4 > eps=0.0001`
- **Expected (Paper 1.21.8):** `{"max_health": 14.0, "spawned": true, "summonable": true}`
- **Actual (atomic):** `{"max_health": 10.0, "spawned": true, "summonable": true}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_entities_batch_00`

### 27. `gen_recipes` / `gen_recipes_craft_batch_12` -> `recipe_shapeless_suspicious_stew_1` (`exact`)
- **Diff:** `$: key mismatch missing=['components'] extra=[]`
- **Expected (Paper 1.21.8):** `{"components": {"suspicious_stew_effects": "<unparsed_component>"}, "count": 1, "item": "minecraft:suspicious_stew"}`
- **Actual (atomic):** `{"item": "minecraft:suspicious_stew", "count": 1}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_recipes_craft_batch_12`

### 28. `inventory` / `inv_click_creative_clone` -> `after_creative_clone` (`exact`)
- **Diff:** `$.slots: key mismatch missing=['37'] extra=[]`
- **Expected (Paper 1.21.8):** `{"cursor": null, "slots": {"36": {"count": 1, "item": "minecraft:diamond"}, "37": {"count": 64, "item": "minecraft:diamond"}}}`
- **Actual (atomic):** `{"cursor": null, "slots": {"36": {"item": "minecraft:diamond", "count": 1}}}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter inv_click_creative_clone`

### 29. `mob_behavior` / `mob_undead_daylight_burn` -> `open_sky_zombie_burning` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter mob_undead_daylight_burn`

### 30. `redstone` / `redstone_repeater_delay_1_2t` -> `repeater_timeline` (`exact`)
- **Diff:** `$.t1.out: expected='minecraft:redstone_wire[east=side,north=none,power=0,south=none,west=side]' actual='minecraft:redstone_wire[east=none,north=none,power=0,south=none,west=side]'`
- **Expected (Paper 1.21.8):** `"{\"t1\": {\"out\": \"minecraft:redstone_wire[east=side,north=none,power=0,south=none,west=side]\", \"rep\": \"minecraft:repeater[delay=1,facing=west,locked=false,powered=false]\"}, \"t2\": {\"out\": \"minecraft:redstone_wire[east=side,north=none,power=..."`
- **Actual (atomic):** `"{\"t1\": {\"out\": \"minecraft:redstone_wire[east=none,north=none,power=0,south=none,west=side]\", \"rep\": \"minecraft:repeater[delay=1,facing=west,locked=false,powered=false]\"}, \"t2\": {\"out\": \"minecraft:redstone_wire[east=none,north=none,power=..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter redstone_repeater_delay_1_2t`

### 31. `vitals` / `vitals_exhaustion_actions` -> `exhaustion_after_attack` (`tolerance`)
- **Diff:** `$: |2.7 - 0.5| = 2.2 > eps=0.2`
- **Expected (Paper 1.21.8):** `2.7`
- **Actual (atomic):** `0.5`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter vitals_exhaustion_actions`

### 32. `worldgen` / `worldgen_seed_1_the_nether` -> `worldgen_snapshot` (`worldgen`)
- **Diff:** `blocks=66.20% biomes=0.00% heightmap=0.00% (MAE=175.88b)`
- **Expected (Paper 1.21.8):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, 34, ..."`
- **Actual (atomic):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, 49, ..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter worldgen_seed_1_the_nether`

### 33. `blocks` / `block_break_stone_wooden_pickaxe` -> `still_intact_early` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter block_break_stone_wooden_pickaxe`

### 34. `combat` / `combat_melee_diamond_sword_spider_bane_of_arthropods5` -> `hp_before` (`tolerance`)
- **Diff:** `$: |16.0 - 20.0| = 4 > eps=0.001`
- **Expected (Paper 1.21.8):** `16.0`
- **Actual (atomic):** `20.0`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter combat_melee_diamond_sword_spider_bane_of_arthropods5`

### 35. `crafting` / `craft_cake_bucket_remainder` -> `cake_and_empty_bucket_remainders` (`exact`)
- **Diff:** `$.slots: key mismatch missing=['45'] extra=['10']`
- **Expected (Paper 1.21.8):** `"{\"cursor\": null, \"menu_type\": 12, \"properties\": {}, \"slots\": {\"1\": {\"count\": 1, \"item\": \"minecraft:bucket\"}, \"2\": {\"count\": 1, \"item\": \"minecraft:bucket\"}, \"3\": {\"count\": 1, \"item\": \"minecraft:bucket\"}, \"45\": {\"count\": 1, \"item\": \"minecr...`
- **Actual (atomic):** `"{\"cursor\": null, \"menu_type\": 12, \"properties\": {}, \"slots\": {\"1\": {\"count\": 1, \"item\": \"minecraft:bucket\"}, \"10\": {\"count\": 1, \"item\": \"minecraft:cake\"}, \"2\": {\"count\": 1, \"item\": \"minecraft:bucket\"}, \"3\": {\"count\": 1, \"item\": \"minecraf...`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter craft_cake_bucket_remainder`

### 36. `entities_physics` / `phys_tnt_80t_explosion` -> `explode_packet_sent` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter phys_tnt_80t_explosion`

### 37. `fluids` / `fluid_bubble_column_soul_sand` -> `bubble_column_state` (`exact`)
- **Diff:** `$: expected='minecraft:water[level=0]' actual='minecraft:water[level=8]'`
- **Expected (Paper 1.21.8):** `"minecraft:water[level=0]"`
- **Actual (atomic):** `"minecraft:water[level=8]"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter fluid_bubble_column_soul_sand`

### 38. `gen_blocks` / `gen_blocks_batch_01` -> `block_bubble_column` (`exact`)
- **Diff:** `$: expected='minecraft:bubble_column[drag=true]' actual='minecraft:water[level=0]'`
- **Expected (Paper 1.21.8):** `"minecraft:bubble_column[drag=true]"`
- **Actual (atomic):** `"minecraft:water[level=0]"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_blocks_batch_01`

### 39. `gen_damage_types` / `gen_damage_types_batch_00` -> `damage_type_cactus` (`tolerance`)
- **Diff:** `$.hp_delta: |4.0 - 1.0| = 3 > eps=0.05`
- **Expected (Paper 1.21.8):** `{"damage_events": ["minecraft:cactus"], "hp_delta": 4.0}`
- **Actual (atomic):** `{"damage_events": ["minecraft:cactus"], "hp_delta": 1.0}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_damage_types_batch_00`

### 40. `gen_effects` / `gen_effects_batch_01` -> `effect_instant_damage_amp0` (`tolerance`)
- **Diff:** `$.hp_delta: |-6.0 - -2.0| = 4 > eps=0.001`
- **Expected (Paper 1.21.8):** `{"amplifier": null, "hp_delta": -6.0, "max_health": 20.0, "present": false, "speed": 0.1}`
- **Actual (atomic):** `{"amplifier": null, "hp_delta": -2.0, "max_health": 20.0, "present": false, "speed": 0.1}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_effects_batch_01`

### 41. `gen_entities` / `gen_entities_batch_00` -> `entity_bogged` (`tolerance`)
- **Diff:** `$.max_health: |16.0 - 20.0| = 4 > eps=0.0001`
- **Expected (Paper 1.21.8):** `{"max_health": 16.0, "spawned": true, "summonable": true}`
- **Actual (atomic):** `{"max_health": 20.0, "spawned": true, "summonable": true}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_entities_batch_00`

### 42. `gen_recipes` / `gen_recipes_craft_batch_12` -> `recipe_shapeless_suspicious_stew_10` (`exact`)
- **Diff:** `$: key mismatch missing=['components'] extra=[]`
- **Expected (Paper 1.21.8):** `{"components": {"suspicious_stew_effects": "<unparsed_component>"}, "count": 1, "item": "minecraft:suspicious_stew"}`
- **Actual (atomic):** `{"item": "minecraft:suspicious_stew", "count": 1}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter gen_recipes_craft_batch_12`

### 43. `inventory` / `inv_chest_container` -> `chest_state` (`exact`)
- **Diff:** `$.slots: key mismatch missing=['0'] extra=['27']`
- **Expected (Paper 1.21.8):** `{"cursor": null, "menu_type": 2, "properties": {}, "slots": {"0": {"count": 12, "item": "minecraft:diamond"}}}`
- **Actual (atomic):** `{"cursor": null, "menu_type": 2, "properties": {}, "slots": {"27": {"item": "minecraft:diamond", "count": 12}}}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter inv_chest_container`

### 44. `redstone` / `redstone_repeater_delay_2_4t` -> `repeater_timeline` (`exact`)
- **Diff:** `$.t1.out: expected='minecraft:redstone_wire[east=side,north=none,power=0,south=none,west=side]' actual='minecraft:redstone_wire[east=none,north=none,power=0,south=none,west=side]'`
- **Expected (Paper 1.21.8):** `"{\"t1\": {\"out\": \"minecraft:redstone_wire[east=side,north=none,power=0,south=none,west=side]\", \"rep\": \"minecraft:repeater[delay=2,facing=west,locked=false,powered=false]\"}, \"t2\": {\"out\": \"minecraft:redstone_wire[east=side,north=none,power=..."`
- **Actual (atomic):** `"{\"t1\": {\"out\": \"minecraft:redstone_wire[east=none,north=none,power=0,south=none,west=side]\", \"rep\": \"minecraft:repeater[delay=2,facing=west,locked=false,powered=false]\"}, \"t2\": {\"out\": \"minecraft:redstone_wire[east=none,north=none,power=..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter redstone_repeater_delay_2_4t`

### 45. `vitals` / `vitals_exhaustion_actions` -> `exhaustion_after_sprint` (`tolerance`)
- **Diff:** `$: |2.6 - 0.4| = 2.2 > eps=0.2`
- **Expected (Paper 1.21.8):** `2.6`
- **Actual (atomic):** `0.4`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter vitals_exhaustion_actions`

### 46. `worldgen` / `worldgen_seed_1_the_end` -> `worldgen_snapshot` (`worldgen`)
- **Diff:** `blocks=87.19% biomes=15.62% heightmap=0.00% (MAE=110.65b)`
- **Expected (Paper 1.21.8):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, 56, ..."`
- **Actual (atomic):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, ..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter worldgen_seed_1_the_end`

### 47. `blocks` / `block_break_stone_stone_pickaxe` -> `still_intact_early` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter block_break_stone_stone_pickaxe`

### 48. `combat` / `combat_armor_leather_dmg10` -> `armor_attribute` (`tolerance`)
- **Diff:** `$: |7.0 - 0.0| = 7 > eps=0.0001`
- **Expected (Paper 1.21.8):** `7.0`
- **Actual (atomic):** `0.0`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter combat_armor_leather_dmg10`

### 49. `crafting` / `craft_campfire_600t` -> `dropped_by_603t` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter craft_campfire_600t`

### 50. `entities_physics` / `phys_arrow_trajectory` -> `arrow_trajectory` (`tolerance`)
- **Diff:** `$[0].pos[0]: |2.49 - 0.5| = 1.99 > eps=0.05`
- **Expected (Paper 1.21.8):** `[{"pos": [2.49, 3.348, 0.5], "t": 1}, {"pos": [4.4404, 3.4901, 0.5], "t": 3}, {"pos": [7.2935, 3.326, 0.5], "t": 6}, {"pos": [10.9662, 2.4241, 0.5], "t": 10}]`
- **Actual (atomic):** `[{"pos": [0.5, 3.0, 0.5], "t": 1}, {"pos": [0.5, 3.0, 0.5], "t": 3}, {"pos": [0.5, 3.0, 0.5], "t": 6}, {"pos": [0.5, 3.0, 0.5], "t": 10}]`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter phys_arrow_trajectory`
