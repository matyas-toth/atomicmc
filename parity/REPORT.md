# AtomicMC vs PaperMC 1.21.8 Behavioral Parity Report

- **Generated:** `2027-01-01T17:39:52.504569+00:00`
- **Target:** `atomic`
- **Reference Oracle:** `PaperMC 1.21.8` (`sha256:8de7c52c3b024035...`)
- **Oracle Self-Test (Paper vs Paper):** `13514/13537` (`99.83%`, clean=False)

## Headline Summary

| Metric | Passed | Failed | Total | Exact Match % |
| --- | ---: | ---: | ---: | ---: |
| **Overall (All Checks)** | 13515 | 22 | 13537 | **99.84%** |
| Hand-Written Scenarios (1211 total) | 9224 | 22 | 9246 | **99.76%** |
| Registry-Generated Checks | 4291 | 0 | 4291 | **100.00%** |

## Per-Category Breakdown

| Category | Scenarios (Pass/Total) | Checks Passed | Checks Failed | Total Checks | Match % |
| --- | ---: | ---: | ---: | ---: | ---: |
| `advancements` | 24/24 | 143 | 0 | 143 | **100.00%** |
| `alone` | 8/8 | 59 | 0 | 59 | **100.00%** |
| `beasts` | 41/42 | 177 | 1 | 178 | **99.44%** |
| `bees` | 9/9 | 56 | 0 | 56 | **100.00%** |
| `births` | 11/11 | 346 | 0 | 346 | **100.00%** |
| `blocks` | 19/19 | 63 | 0 | 63 | **100.00%** |
| `bundles` | 9/9 | 96 | 0 | 96 | **100.00%** |
| `cheats` | 2/2 | 27 | 0 | 27 | **100.00%** |
| `client_view` | 17/17 | 177 | 0 | 177 | **100.00%** |
| `combat` | 29/29 | 99 | 0 | 99 | **100.00%** |
| `command_blocks` | 6/7 | 121 | 1 | 122 | **99.18%** |
| `command_output` | 37/38 | 1794 | 2 | 1796 | **99.89%** |
| `commands` | 15/15 | 80 | 0 | 80 | **100.00%** |
| `completion` | 5/5 | 570 | 0 | 570 | **100.00%** |
| `components` | 26/26 | 128 | 0 | 128 | **100.00%** |
| `crafting` | 14/14 | 46 | 0 | 46 | **100.00%** |
| `dragons` | 6/6 | 76 | 0 | 76 | **100.00%** |
| `enchants` | 21/22 | 145 | 1 | 146 | **99.32%** |
| `entities` | 148/148 | 1015 | 0 | 1015 | **100.00%** |
| `entities_physics` | 17/17 | 50 | 0 | 50 | **100.00%** |
| `entity_use` | 120/120 | 516 | 0 | 516 | **100.00%** |
| `fishing` | 9/9 | 28 | 0 | 28 | **100.00%** |
| `fluids` | 12/12 | 36 | 0 | 36 | **100.00%** |
| `flying` | 19/19 | 89 | 0 | 89 | **100.00%** |
| `gen_blocks` | 15/15 | 1105 | 0 | 1105 | **100.00%** |
| `gen_damage_types` | 2/2 | 49 | 0 | 49 | **100.00%** |
| `gen_effects` | 3/3 | 78 | 0 | 78 | **100.00%** |
| `gen_enchantments` | 3/3 | 117 | 0 | 117 | **100.00%** |
| `gen_entities` | 4/4 | 151 | 0 | 151 | **100.00%** |
| `gen_foods` | 3/3 | 40 | 0 | 40 | **100.00%** |
| `gen_items` | 14/14 | 1415 | 0 | 1415 | **100.00%** |
| `gen_recipes` | 24/24 | 1336 | 0 | 1336 | **100.00%** |
| `habits` | 25/27 | 123 | 2 | 125 | **98.40%** |
| `hurting` | 19/19 | 424 | 0 | 424 | **100.00%** |
| `illagers` | 10/10 | 77 | 0 | 77 | **100.00%** |
| `inventory` | 18/18 | 43 | 0 | 43 | **100.00%** |
| `item_uses` | 7/7 | 69 | 0 | 69 | **100.00%** |
| `light` | 19/19 | 190 | 0 | 190 | **100.00%** |
| `loot` | 10/10 | 132 | 0 | 132 | **100.00%** |
| `lying` | 9/9 | 60 | 0 | 60 | **100.00%** |
| `machines` | 78/79 | 351 | 2 | 353 | **99.43%** |
| `maps` | 4/6 | 35 | 4 | 39 | **89.74%** |
| `minecarts` | 20/20 | 91 | 0 | 91 | **100.00%** |
| `mishaps` | 5/5 | 51 | 0 | 51 | **100.00%** |
| `mob_behavior` | 10/10 | 25 | 0 | 25 | **100.00%** |
| `mob_physics` | 22/22 | 66 | 0 | 66 | **100.00%** |
| `nether` | 26/26 | 135 | 0 | 135 | **100.00%** |
| `persistence` | 10/10 | 29 | 0 | 29 | **100.00%** |
| `pistons` | 6/6 | 117 | 0 | 117 | **100.00%** |
| `portals` | 8/8 | 52 | 0 | 52 | **100.00%** |
| `protection` | 2/2 | 63 | 0 | 63 | **100.00%** |
| `recipes` | 10/10 | 81 | 0 | 81 | **100.00%** |
| `redstone` | 18/18 | 53 | 0 | 53 | **100.00%** |
| `requests` | 9/9 | 90 | 0 | 90 | **100.00%** |
| `rules` | 8/8 | 73 | 0 | 73 | **100.00%** |
| `sculk` | 43/43 | 291 | 0 | 291 | **100.00%** |
| `stats` | 14/14 | 104 | 0 | 104 | **100.00%** |
| `trials` | 6/6 | 53 | 0 | 53 | **100.00%** |
| `villagers` | 36/38 | 154 | 3 | 157 | **98.09%** |
| `vitals` | 14/14 | 51 | 0 | 51 | **100.00%** |
| `wardens` | 7/9 | 37 | 5 | 42 | **88.10%** |
| `weather` | 7/7 | 92 | 0 | 92 | **100.00%** |
| `winds` | 11/11 | 61 | 0 | 61 | **100.00%** |
| `worldgen` | 14/15 | 14 | 1 | 15 | **93.33%** |

## World Generation Parity (Per Seed & Dimension)

Worldgen is reported as exact percentages (never collapsed to pass/fail).

| Seed | Dimension | Chunks | Block-State Match % | Biome Match % | Heightmap Match % | Heightmap MAE | Structures Matched |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `1` | `minecraft:overworld` | 4/4 | **99.97%** (393083/393216) | **100.00%** | **100.00%** | 0.00b | 4/4 |
| `1` | `minecraft:the_nether` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 2/2 |
| `1` | `minecraft:the_end` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 1/1 |
| `42` | `minecraft:overworld` | 4/4 | **99.96%** (393050/393216) | **100.00%** | **100.00%** | 0.00b | 4/4 |
| `42` | `minecraft:the_nether` | 4/4 | **99.96%** (262037/262144) | **100.00%** | **100.00%** | 0.00b | 2/2 |
| `42` | `minecraft:the_end` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 1/1 |
| `1337` | `minecraft:overworld` | 4/4 | **99.97%** (393106/393216) | **100.00%** | **100.00%** | 0.00b | 4/4 |
| `1337` | `minecraft:the_nether` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 2/2 |
| `1337` | `minecraft:the_end` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 1/1 |
| `42424242` | `minecraft:overworld` | 4/4 | **99.99%** (393187/393216) | **100.00%** | **99.41%** | 0.01b | 4/4 |
| `42424242` | `minecraft:the_nether` | 4/4 | **99.99%** (262123/262144) | **100.00%** | **100.00%** | 0.00b | 2/2 |
| `42424242` | `minecraft:the_end` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 1/1 |
| `-123456789` | `minecraft:overworld` | 4/4 | **100.00%** (393212/393216) | **100.00%** | **100.00%** | 0.00b | 4/4 |
| `-123456789` | `minecraft:the_nether` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 2/2 |
| `-123456789` | `minecraft:the_end` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 1/1 |

## Unsupported Commands & Missing Oracle Capabilities

Scenarios that depend on these commands fail honestly on AtomicMC (never skipped or worked around):

_None detected._

## Top 50 Mismatches (Distributed Across Categories)

### 1. `beasts` / `beast_allay_note` -> `one` (`exact`)
- **Diff:** `$: expected='commands.data.entity.query(block.minecraft.stone, {id: "minecraft:stone", count: 2})' actual='commands.data.entity.query(block.minecraft.stone, {id: "minecraft:stone", count: 1})'`
- **Expected (Paper 1.21.8):** `"commands.data.entity.query(block.minecraft.stone, {id: \"minecraft:stone\", count: 2})"`
- **Actual (atomic):** `"commands.data.entity.query(block.minecraft.stone, {id: \"minecraft:stone\", count: 1})"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter beast_allay_note`

### 2. `command_blocks` / `cblock_answers` -> `00_scoreboard players set a cb 5_count` (`exact`)
- **Diff:** `$[1]: expected='minecraft:comparator[facing=north,mode=compare,powered=true]' actual='minecraft:comparator[facing=north,mode=compare,powered=false]'`
- **Expected (Paper 1.21.8):** `[["commands.data.block.query(160, 120, 2, 1)"], "minecraft:comparator[facing=north,mode=compare,powered=true]"]`
- **Actual (atomic):** `[["commands.data.block.query(160, 120, 2, 1)"], "minecraft:comparator[facing=north,mode=compare,powered=false]"]`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter cblock_answers`

### 3. `command_output` / `cmd_output_world` -> `36_look` (`exact`)
- **Diff:** `$[0]: len mismatch expected=1 actual=5`
- **Expected (Paper 1.21.8):** `[[["Use /plugins to get a list of plugins.", {"click_event": {"action": "suggest_command", "command": "/plugins"}}]]]`
- **Actual (atomic):** `"[[[\"version\", {\"color\": \"#B98AFF\"}], [\"\\u203a\", {\"color\": \"#AFA0C8\"}], [\"This server is not running any plugin by that name.\", {\"color\": \"#E9DEFB\"}], [\"/plugins\", {\"click_event\": {\"action\": \"suggest_command\", \"command\": \"/plugins\"}, \"col..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter cmd_output_world`

### 4. `enchants` / `enchants_leaves` -> `bites` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter enchants_leaves`

### 5. `habits` / `habits_rabbit_garden` -> `raids` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter habits_rabbit_garden`

### 6. `machines` / `machine_hopper_pot_and_shulker` -> `after_0_10t` (`exact`)
- **Diff:** `$.blocks: key mismatch missing=['161,120,0'] extra=[]`
- **Expected (Paper 1.21.8):** `"{\"blocks\": {\"161,120,0\": 9992}, \"data get block ~0 ~-1 ~0 Items\": [\"commands.data.block.invalid\"], \"data get block ~0 ~0 ~0\": [\"commands.data.block.query(160, 120, 0, {z: 0, y: 120, id: \\\"minecraft:decorated_pot\\\", x: 160, item: {id: \\\"m..."`
- **Actual (atomic):** `"{\"blocks\": {}, \"data get block ~0 ~-1 ~0 Items\": [\"commands.data.block.invalid\"], \"data get block ~0 ~0 ~0\": [\"commands.data.block.query(160, 120, 0, {z: 0, y: 120, id: \\\"minecraft:decorated_pot\\\", x: 160, item: {id: \\\"minecraft:dirt\\\", ..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter machine_hopper_pot_and_shulker`

### 7. `maps` / `map_drawing` -> `wide` (`exact`)
- **Diff:** `$: expected='11d311324a90f027c828a1c289b965555f97ccd1' actual='9bbb5bc59c0324c3c46ed3bf970e4dc1391e7851'`
- **Expected (Paper 1.21.8):** `"11d311324a90f027c828a1c289b965555f97ccd1"`
- **Actual (atomic):** `"9bbb5bc59c0324c3c46ed3bf970e4dc1391e7851"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter map_drawing`

### 8. `villagers` / `villager_farm` -> `planted` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter villager_farm`

### 9. `wardens` / `warden_smells` -> `suspects` (`exact`)
- **Diff:** `$: expected=0 actual=1`
- **Expected (Paper 1.21.8):** `0`
- **Actual (atomic):** `1`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter warden_smells`

### 10. `worldgen` / `worldgen_seed_42424242_overworld` -> `worldgen_snapshot` (`worldgen`)
- **Diff:** `blocks=99.99% biomes=100.00% heightmap=99.41% (MAE=0.01b)`
- **Expected (Paper 1.21.8):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14,..."`
- **Actual (atomic):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14,..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter worldgen_seed_42424242_overworld`

### 11. `command_output` / `cmd_output_world` -> `36_version nonsense` (`exact`)
- **Diff:** `$[0]: expected='This server is not running any plugin by that name.\nUse /plugins to get a list of plugins.' actual='version › This server is not running any plugin by that name. /plugins lists them'`
- **Expected (Paper 1.21.8):** `["This server is not running any plugin by that name.\nUse /plugins to get a list of plugins."]`
- **Actual (atomic):** `["version \u203a This server is not running any plugin by that name. /plugins lists them"]`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter cmd_output_world`

### 12. `habits` / `habits_johnny` -> `johnny` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter habits_johnny`

### 13. `machines` / `machine_hopper_pot_and_shulker` -> `after_2_20t` (`exact`)
- **Diff:** `$.blocks: key mismatch missing=['161,120,0'] extra=[]`
- **Expected (Paper 1.21.8):** `"{\"blocks\": {\"160,119,0\": 10034, \"161,120,0\": 9993, \"163,119,0\": 10034}, \"data get block ~0 ~-1 ~0 Items\": [\"commands.data.block.query(160, 119, 0, [{Slot: 0b, id: \\\"minecraft:dirt\\\", count: 2}, {Slot: 1b, id: \\\"minecraft:stone\\\", count: ..."`
- **Actual (atomic):** `"{\"blocks\": {\"160,119,0\": 10034, \"163,119,0\": 10034}, \"data get block ~0 ~-1 ~0 Items\": [\"commands.data.block.query(160, 119, 0, [{Slot: 0b, id: \\\"minecraft:dirt\\\", count: 2}, {Slot: 1b, id: \\\"minecraft:stone\\\", count: 1}])\"], \"data get b..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter machine_hopper_pot_and_shulker`

### 14. `maps` / `map_larger` -> `near_1` (`exact`)
- **Diff:** `$[14]: expected='0505050505050505050505052d2d2d2d2d2d2d2d2d0505050505050505050505' actual='0505050505050505050505052d2d2d2d2d2d2d2d2e2e2e2e0505050505050505'`
- **Expected (Paper 1.21.8):** `"[\"0505050505050505050505050505050505050505050505050505050505050505\", \"0505050505050505050505050505050505050505050505050505050505050505\", \"0505050505050505050505050505050505050505050505050505050505050505\", \"0505050505050505050505050505050..."`
- **Actual (atomic):** `"[\"0505050505050505050505050505050505050505050505050505050505050505\", \"0505050505050505050505050505050505050505050505050505050505050505\", \"0505050505050505050505050505050505050505050505050505050505050505\", \"0505050505050505050505050505050..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter map_larger`

### 15. `villagers` / `villager_restock` -> `offer` (`exact`)
- **Diff:** `$: expected='commands.data.entity.query(entity.minecraft.villager.librarian, {buy: {id: "minecraft:paper", count: 24}, sell: {id: "minecraft:emerald", count: 1}, demand: -2, priceMultiplier: 0.05f, maxUses: 16})' actual='commands.data.entity.query(entity.minecraft.villager.librarian, {buy: {id: "minecraft:paper", count: 24}, sell: {id: "minecraft:emerald", count: 1}, demand: -32, priceMultiplier: 0.05f, maxUses: 16})'`
- **Expected (Paper 1.21.8):** `"commands.data.entity.query(entity.minecraft.villager.librarian, {buy: {id: \"minecraft:paper\", count: 24}, sell: {id: \"minecraft:emerald\", count: 1}, demand: -2, priceMultiplier: 0.05f, maxUses: 16})"`
- **Actual (atomic):** `"commands.data.entity.query(entity.minecraft.villager.librarian, {buy: {id: \"minecraft:paper\", count: 24}, sell: {id: \"minecraft:emerald\", count: 1}, demand: -32, priceMultiplier: 0.05f, maxUses: 16})"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter villager_restock`

### 16. `wardens` / `warden_comes_up` -> `can_be_hurt` (`exact`)
- **Diff:** `$: expected='commands.data.entity.query(entity.minecraft.warden, 450.0f)' actual='commands.data.entity.query(entity.minecraft.warden, 247.0f)'`
- **Expected (Paper 1.21.8):** `"commands.data.entity.query(entity.minecraft.warden, 450.0f)"`
- **Actual (atomic):** `"commands.data.entity.query(entity.minecraft.warden, 247.0f)"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter warden_comes_up`

### 17. `maps` / `map_larger` -> `near_2` (`exact`)
- **Diff:** `$[7]: expected='0505050505052d2d2d2d050505050505' actual='0505050505052d2d2d2d2e2e05050505'`
- **Expected (Paper 1.21.8):** `"[\"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"0505050505052e2e2e2..."`
- **Actual (atomic):** `"[\"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"0505050505052e2e2e2..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter map_larger`

### 18. `villagers` / `villager_restock` -> `restocks` (`exact`)
- **Diff:** `$: expected='commands.data.entity.query(entity.minecraft.villager.librarian, 1)' actual='commands.data.entity.query(entity.minecraft.villager.librarian, 0)'`
- **Expected (Paper 1.21.8):** `"commands.data.entity.query(entity.minecraft.villager.librarian, 1)"`
- **Actual (atomic):** `"commands.data.entity.query(entity.minecraft.villager.librarian, 0)"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter villager_restock`

### 19. `wardens` / `warden_comes_up` -> `cannot_be_hurt` (`exact`)
- **Diff:** `$: expected='commands.data.entity.query(entity.minecraft.warden, 500.0f)' actual='commands.data.entity.query(entity.minecraft.warden, 349.0f)'`
- **Expected (Paper 1.21.8):** `"commands.data.entity.query(entity.minecraft.warden, 500.0f)"`
- **Actual (atomic):** `"commands.data.entity.query(entity.minecraft.warden, 349.0f)"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter warden_comes_up`

### 20. `maps` / `map_larger` -> `near_3` (`exact`)
- **Diff:** `$[5]: expected='05050505052e2e0605050505' actual='05050505052e2e2e05050505'`
- **Expected (Paper 1.21.8):** `"[\"050505050505050505050505\", \"050505050505050505050505\", \"050505050505050505050505\", \"050505050505050505050505\", \"050505050505050505050505\", \"05050505052e2e0605050505\", \"05050505052d2d0505050505\", \"050505050504040405050505\", \"05050505050..."`
- **Actual (atomic):** `"[\"050505050505050505050505\", \"050505050505050505050505\", \"050505050505050505050505\", \"050505050505050505050505\", \"050505050505050505050505\", \"05050505052e2e2e05050505\", \"05050505062d2d2e05050505\", \"050505050404040405050505\", \"05050505050..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter map_larger`

### 21. `wardens` / `warden_comes_up` -> `health` (`exact`)
- **Diff:** `$: expected='commands.data.entity.query(entity.minecraft.warden, 500.0f)' actual='commands.data.entity.query(entity.minecraft.warden, 395.0f)'`
- **Expected (Paper 1.21.8):** `"commands.data.entity.query(entity.minecraft.warden, 500.0f)"`
- **Actual (atomic):** `"commands.data.entity.query(entity.minecraft.warden, 395.0f)"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter warden_comes_up`

### 22. `wardens` / `warden_comes_up` -> `memories` (`exact`)
- **Diff:** `$: len mismatch expected=2 actual=1`
- **Expected (Paper 1.21.8):** `["dig_cooldown", "is_emerging"]`
- **Actual (atomic):** `["dig_cooldown"]`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter warden_comes_up`
