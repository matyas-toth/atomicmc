# AtomicMC vs PaperMC 1.21.8 Behavioral Parity Report

- **Generated:** `2026-12-25T10:27:18.006276+00:00`
- **Target:** `atomic`
- **Reference Oracle:** `PaperMC 1.21.8` (`sha256:8de7c52c3b024035...`)
- **Oracle Self-Test (Paper vs Paper):** `129/129` (`100.0%`, clean=True)

## Headline Summary

| Metric | Passed | Failed | Total | Exact Match % |
| --- | ---: | ---: | ---: | ---: |
| **Overall (All Checks)** | 5731 | 12 | 5743 | **99.79%** |
| Hand-Written Scenarios (388 total) | 1440 | 12 | 1452 | **99.17%** |
| Registry-Generated Checks | 4291 | 0 | 4291 | **100.00%** |

## Per-Category Breakdown

| Category | Scenarios (Pass/Total) | Checks Passed | Checks Failed | Total Checks | Match % |
| --- | ---: | ---: | ---: | ---: | ---: |
| `blocks` | 19/19 | 63 | 0 | 63 | **100.00%** |
| `client_view` | 8/9 | 129 | 1 | 130 | **99.23%** |
| `combat` | 29/29 | 99 | 0 | 99 | **100.00%** |
| `command_output` | 15/15 | 240 | 0 | 240 | **100.00%** |
| `commands` | 14/14 | 44 | 0 | 44 | **100.00%** |
| `crafting` | 14/14 | 45 | 0 | 45 | **100.00%** |
| `entities_physics` | 14/14 | 33 | 0 | 33 | **100.00%** |
| `fluids` | 12/12 | 36 | 0 | 36 | **100.00%** |
| `gen_blocks` | 15/15 | 1105 | 0 | 1105 | **100.00%** |
| `gen_damage_types` | 2/2 | 49 | 0 | 49 | **100.00%** |
| `gen_effects` | 3/3 | 78 | 0 | 78 | **100.00%** |
| `gen_enchantments` | 3/3 | 117 | 0 | 117 | **100.00%** |
| `gen_entities` | 4/4 | 151 | 0 | 151 | **100.00%** |
| `gen_foods` | 3/3 | 40 | 0 | 40 | **100.00%** |
| `gen_items` | 14/14 | 1415 | 0 | 1415 | **100.00%** |
| `gen_recipes` | 24/24 | 1336 | 0 | 1336 | **100.00%** |
| `inventory` | 18/18 | 43 | 0 | 43 | **100.00%** |
| `loot` | 10/10 | 132 | 0 | 132 | **100.00%** |
| `machines` | 75/79 | 343 | 10 | 353 | **97.17%** |
| `mob_behavior` | 10/10 | 25 | 0 | 25 | **100.00%** |
| `mob_physics` | 22/22 | 66 | 0 | 66 | **100.00%** |
| `persistence` | 8/8 | 24 | 0 | 24 | **100.00%** |
| `redstone` | 18/18 | 53 | 0 | 53 | **100.00%** |
| `vitals` | 14/14 | 51 | 0 | 51 | **100.00%** |
| `worldgen` | 14/15 | 14 | 1 | 15 | **93.33%** |

## World Generation Parity (Per Seed & Dimension)

Worldgen is reported as exact percentages (never collapsed to pass/fail).

| Seed | Dimension | Chunks | Block-State Match % | Biome Match % | Heightmap Match % | Heightmap MAE | Structures Matched |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `1` | `minecraft:overworld` | 4/4 | **99.97%** (393083/393216) | **100.00%** | **100.00%** | 0.00b | 4/4 |
| `1` | `minecraft:the_nether` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 2/2 |
| `1` | `minecraft:the_end` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 1/1 |
| `42` | `minecraft:overworld` | 4/4 | **99.96%** (393049/393216) | **100.00%** | **100.00%** | 0.00b | 2/4 |
| `42` | `minecraft:the_nether` | 4/4 | **99.98%** (262079/262144) | **100.00%** | **100.00%** | 0.00b | 1/2 |
| `42` | `minecraft:the_end` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 1/1 |
| `1337` | `minecraft:overworld` | 4/4 | **99.97%** (393091/393216) | **100.00%** | **99.90%** | 0.00b | 2/4 |
| `1337` | `minecraft:the_nether` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 1/2 |
| `1337` | `minecraft:the_end` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 1/1 |
| `42424242` | `minecraft:overworld` | 4/4 | **99.98%** (393145/393216) | **100.00%** | **99.41%** | 0.01b | 4/4 |
| `42424242` | `minecraft:the_nether` | 4/4 | **99.99%** (262114/262144) | **100.00%** | **100.00%** | 0.00b | 2/2 |
| `42424242` | `minecraft:the_end` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 0/1 |
| `-123456789` | `minecraft:overworld` | 4/4 | **100.00%** (393211/393216) | **100.00%** | **100.00%** | 0.00b | 2/4 |
| `-123456789` | `minecraft:the_nether` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 1/2 |
| `-123456789` | `minecraft:the_end` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 0/1 |

## Unsupported Commands & Missing Oracle Capabilities

Scenarios that depend on these commands fail honestly on AtomicMC (never skipped or worked around):

_None detected._

## Top 50 Mismatches (Distributed Across Categories)

### 1. `client_view` / `client_view_equipment` -> `helmet` (`exact`)
- **Diff:** `$.self.events: len mismatch expected=3 actual=2`
- **Expected (Paper 1.21.8):** `"{\"self\": {\"attributes\": {\"B\": {\"0\": [0.0, [[\"minecraft:armor.helmet\", 3.0, 0]]], \"1\": [0.0, [[\"minecraft:armor.helmet\", 2.0, 0]]]}}, \"events\": [[\"chat\", {\"color\": \"gray\", \"italic\": \"1\", \"translate\": \"chat.type.admin\", \"with\": [{\"click_ev..."`
- **Actual (atomic):** `"{\"self\": {\"attributes\": {\"B\": {\"0\": [0.0, [[\"minecraft:armor.helmet\", 3.0, 0]]], \"1\": [0.0, [[\"minecraft:armor.helmet\", 2.0, 0]]]}}, \"events\": [[\"chat\", {\"color\": \"gray\", \"italic\": \"1\", \"translate\": \"chat.type.admin\", \"with\": [{\"click_ev..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter client_view_equipment`

### 2. `machines` / `machine_beacon` -> `after_1_1t` (`exact`)
- **Diff:** `$.execute as @a run data get entity @s active_effects[0].id: len mismatch expected=1 actual=0`
- **Expected (Paper 1.21.8):** `"{\"blocks\": {}, \"data get block ~0 ~2 ~0\": [\"commands.data.block.query(160, 122, 0, {Paper.Range: -1.0d, z: 0, y: 122, id: \\\"minecraft:beacon\\\", x: 160, primary_effect: \\\"minecraft:speed\\\", components: {}, Levels: 2})\"], \"events\": [[\"soun..."`
- **Actual (atomic):** `"{\"blocks\": {}, \"data get block ~0 ~2 ~0\": [\"commands.data.block.query(160, 122, 0, {Paper.Range: -1.0d, z: 0, y: 122, id: \\\"minecraft:beacon\\\", x: 160, primary_effect: \\\"minecraft:speed\\\", components: {}, Levels: 2})\"], \"events\": [[\"soun..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter machine_beacon`

### 3. `worldgen` / `worldgen_seed_42424242_overworld` -> `worldgen_snapshot` (`worldgen`)
- **Diff:** `blocks=99.98% biomes=100.00% heightmap=99.41% (MAE=0.01b)`
- **Expected (Paper 1.21.8):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14,..."`
- **Actual (atomic):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14,..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter worldgen_seed_42424242_overworld`

### 4. `machines` / `machine_beacon` -> `after_2_80t` (`exact`)
- **Diff:** `$.execute as @a run data get entity @s active_effects[0].id: len mismatch expected=1 actual=0`
- **Expected (Paper 1.21.8):** `"{\"blocks\": {}, \"data get block ~0 ~2 ~0\": [\"commands.data.block.query(160, 122, 0, {Paper.Range: -1.0d, z: 0, y: 122, id: \\\"minecraft:beacon\\\", x: 160, primary_effect: \\\"minecraft:speed\\\", components: {}, Levels: 2})\"], \"events\": [[\"soun..."`
- **Actual (atomic):** `"{\"blocks\": {}, \"data get block ~0 ~2 ~0\": [\"commands.data.block.query(160, 122, 0, {Paper.Range: -1.0d, z: 0, y: 122, id: \\\"minecraft:beacon\\\", x: 160, primary_effect: \\\"minecraft:speed\\\", components: {}, Levels: 2})\"], \"events\": [[\"soun..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter machine_beacon`

### 5. `machines` / `machine_beacon` -> `after_3_80t` (`exact`)
- **Diff:** `$.execute as @a run data get entity @s active_effects[0].id: len mismatch expected=1 actual=0`
- **Expected (Paper 1.21.8):** `"{\"blocks\": {}, \"data get block ~0 ~2 ~0\": [\"commands.data.block.query(160, 122, 0, {Paper.Range: -1.0d, z: 0, y: 122, id: \\\"minecraft:beacon\\\", x: 160, primary_effect: \\\"minecraft:speed\\\", components: {}, Levels: 2})\"], \"events\": [[\"soun..."`
- **Actual (atomic):** `"{\"blocks\": {}, \"data get block ~0 ~2 ~0\": [\"commands.data.block.query(160, 122, 0, {Paper.Range: -1.0d, z: 0, y: 122, id: \\\"minecraft:beacon\\\", x: 160, primary_effect: \\\"minecraft:speed\\\", components: {}, Levels: 2})\"], \"events\": [[\"soun..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter machine_beacon`

### 6. `machines` / `machine_beacon` -> `after_4_30t` (`exact`)
- **Diff:** `$.execute as @a run data get entity @s active_effects[0].id: len mismatch expected=1 actual=0`
- **Expected (Paper 1.21.8):** `"{\"blocks\": {\"160,125,0\": 1}, \"data get block ~0 ~2 ~0\": [\"commands.data.block.query(160, 122, 0, {Paper.Range: -1.0d, z: 0, y: 122, id: \\\"minecraft:beacon\\\", x: 160, primary_effect: \\\"minecraft:speed\\\", components: {}, Levels: 2})\"], \"ev..."`
- **Actual (atomic):** `"{\"blocks\": {\"160,125,0\": 1}, \"data get block ~0 ~2 ~0\": [\"commands.data.block.query(160, 122, 0, {Paper.Range: -1.0d, z: 0, y: 122, id: \\\"minecraft:beacon\\\", x: 160, primary_effect: \\\"minecraft:speed\\\", components: {}, Levels: 2})\"], \"ev..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter machine_beacon`

### 7. `machines` / `machine_beacon` -> `after_7_80t` (`exact`)
- **Diff:** `$.execute as @a run data get entity @s active_effects[0].id: len mismatch expected=1 actual=0`
- **Expected (Paper 1.21.8):** `"{\"blocks\": {}, \"data get block ~0 ~2 ~0\": [\"commands.data.block.query(160, 122, 0, {Paper.Range: -1.0d, z: 0, y: 122, id: \\\"minecraft:beacon\\\", x: 160, primary_effect: \\\"minecraft:speed\\\", components: {}, Levels: 2})\"], \"events\": [[\"soun..."`
- **Actual (atomic):** `"{\"blocks\": {}, \"data get block ~0 ~2 ~0\": [\"commands.data.block.query(160, 122, 0, {Paper.Range: -1.0d, z: 0, y: 122, id: \\\"minecraft:beacon\\\", x: 160, primary_effect: \\\"minecraft:speed\\\", components: {}, Levels: 2})\"], \"events\": [[\"soun..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter machine_beacon`

### 8. `machines` / `machine_dispenser_firework` -> `after_1_1t` (`exact`)
- **Diff:** `$.events: len mismatch expected=3 actual=2`
- **Expected (Paper 1.21.8):** `"{\"blocks\": {}, \"data get block ~0 ~0 ~0 Items\": [\"commands.data.block.query(160, 120, 0, [])\"], \"events\": [[\"level_event\", \"000003ec00002800000000780000000000\"], [\"level_event\", \"000007d000002800000000780000000500\"], [\"sound\", 549, 8, [1..."`
- **Actual (atomic):** `"{\"blocks\": {}, \"data get block ~0 ~0 ~0 Items\": [\"commands.data.block.query(160, 120, 0, [])\"], \"events\": [[\"level_event\", \"000003ec00002800000000780000000000\"], [\"level_event\", \"000007d000002800000000780000000500\"]], \"execute as @e[type..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter machine_dispenser_firework`

### 9. `machines` / `machine_dispenser_armor_stand` -> `after_2_1t` (`exact`)
- **Diff:** `$.execute as @e[type=!item,type=!player,distance=..40] run data get entity @s OnGround[0]: expected='commands.data.entity.query(entity.minecraft.armor_stand, 1b)' actual='commands.data.entity.query(entity.minecraft.armor_stand, 0b)'`
- **Expected (Paper 1.21.8):** `"{\"blocks\": {}, \"data get block ~0 ~0 ~0 Items\": [\"commands.data.block.query(160, 120, 0, [])\"], \"events\": [], \"execute as @e[type=!item,type=!player,distance=..40] run data get entity @s OnGround\": [\"commands.data.entity.query(entity.min..."`
- **Actual (atomic):** `"{\"blocks\": {}, \"data get block ~0 ~0 ~0 Items\": [\"commands.data.block.query(160, 120, 0, [])\"], \"events\": [], \"execute as @e[type=!item,type=!player,distance=..40] run data get entity @s OnGround\": [\"commands.data.entity.query(entity.min..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter machine_dispenser_armor_stand`

### 10. `machines` / `machine_dispenser_helmet_stand` -> `after_0_3t` (`exact`)
- **Diff:** `$.execute as @e[type=!item,type=!player,distance=..40] run data get entity @s OnGround[0]: expected='commands.data.entity.query(entity.minecraft.armor_stand, 1b)' actual='commands.data.entity.query(entity.minecraft.armor_stand, 0b)'`
- **Expected (Paper 1.21.8):** `"{\"blocks\": {\"160,120,0\": 568, \"160,121,0\": 10032}, \"data get block ~0 ~0 ~0 Items\": [\"commands.data.block.query(160, 120, 0, [{Slot: 4b, id: \\\"minecraft:diamond_helmet\\\", count: 1}])\"], \"events\": [], \"execute as @e[type=!item,type=!playe..."`
- **Actual (atomic):** `"{\"blocks\": {\"160,120,0\": 568, \"160,121,0\": 10032}, \"data get block ~0 ~0 ~0 Items\": [\"commands.data.block.query(160, 120, 0, [{Slot: 4b, id: \\\"minecraft:diamond_helmet\\\", count: 1}])\"], \"events\": [], \"execute as @e[type=!item,type=!playe..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter machine_dispenser_helmet_stand`

### 11. `machines` / `machine_dispenser_helmet_stand` -> `after_1_1t` (`exact`)
- **Diff:** `$.events: len mismatch expected=3 actual=2`
- **Expected (Paper 1.21.8):** `"{\"blocks\": {}, \"data get block ~0 ~0 ~0 Items\": [\"commands.data.block.query(160, 120, 0, [])\"], \"events\": [[\"level_event\", \"000003e800002800000000780000000000\"], [\"level_event\", \"000007d000002800000000780000000500\"], [\"sound\", 69, 6, [16..."`
- **Actual (atomic):** `"{\"blocks\": {}, \"data get block ~0 ~0 ~0 Items\": [\"commands.data.block.query(160, 120, 0, [])\"], \"events\": [[\"level_event\", \"000003e800002800000000780000000000\"], [\"level_event\", \"000007d000002800000000780000000500\"]], \"execute as @e[type..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter machine_dispenser_helmet_stand`

### 12. `machines` / `machine_dispenser_helmet_stand` -> `after_2_1t` (`exact`)
- **Diff:** `$.execute as @e[type=!item,type=!player,distance=..40] run data get entity @s OnGround[0]: expected='commands.data.entity.query(entity.minecraft.armor_stand, 1b)' actual='commands.data.entity.query(entity.minecraft.armor_stand, 0b)'`
- **Expected (Paper 1.21.8):** `"{\"blocks\": {}, \"data get block ~0 ~0 ~0 Items\": [\"commands.data.block.query(160, 120, 0, [])\"], \"events\": [], \"execute as @e[type=!item,type=!player,distance=..40] run data get entity @s OnGround\": [\"commands.data.entity.query(entity.min..."`
- **Actual (atomic):** `"{\"blocks\": {}, \"data get block ~0 ~0 ~0 Items\": [\"commands.data.block.query(160, 120, 0, [])\"], \"events\": [], \"execute as @e[type=!item,type=!player,distance=..40] run data get entity @s OnGround\": [\"commands.data.entity.query(entity.min..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter machine_dispenser_helmet_stand`
