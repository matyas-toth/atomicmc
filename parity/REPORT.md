# AtomicMC vs PaperMC 1.21.8 Behavioral Parity Report

- **Generated:** `2027-01-02T17:31:48.229301+00:00`
- **Target:** `atomic`
- **Reference Oracle:** `PaperMC 1.21.8` (`sha256:8de7c52c3b024035...`)
- **Oracle Self-Test (Paper vs Paper):** `14167/14194` (`99.81%`, clean=False)

## Headline Summary

| Metric | Passed | Failed | Total | Exact Match % |
| --- | ---: | ---: | ---: | ---: |
| **Overall (All Checks)** | 14188 | 6 | 14194 | **99.96%** |
| Hand-Written Scenarios (1238 total) | 9897 | 6 | 9903 | **99.94%** |
| Registry-Generated Checks | 4291 | 0 | 4291 | **100.00%** |

## Per-Category Breakdown

| Category | Scenarios (Pass/Total) | Checks Passed | Checks Failed | Total Checks | Match % |
| --- | ---: | ---: | ---: | ---: | ---: |
| `advancements` | 24/24 | 143 | 0 | 143 | **100.00%** |
| `alone` | 8/8 | 59 | 0 | 59 | **100.00%** |
| `beasts` | 43/43 | 185 | 0 | 185 | **100.00%** |
| `bees` | 9/9 | 56 | 0 | 56 | **100.00%** |
| `births` | 11/11 | 346 | 0 | 346 | **100.00%** |
| `blocks` | 27/27 | 126 | 0 | 126 | **100.00%** |
| `books` | 2/2 | 63 | 0 | 63 | **100.00%** |
| `bundles` | 9/9 | 96 | 0 | 96 | **100.00%** |
| `cheats` | 2/2 | 27 | 0 | 27 | **100.00%** |
| `client_view` | 17/17 | 177 | 0 | 177 | **100.00%** |
| `combat` | 29/29 | 99 | 0 | 99 | **100.00%** |
| `command_blocks` | 7/7 | 122 | 0 | 122 | **100.00%** |
| `command_output` | 39/40 | 2073 | 2 | 2075 | **99.90%** |
| `commands` | 15/15 | 80 | 0 | 80 | **100.00%** |
| `completion` | 5/5 | 570 | 0 | 570 | **100.00%** |
| `components` | 26/26 | 128 | 0 | 128 | **100.00%** |
| `crafting` | 14/14 | 46 | 0 | 46 | **100.00%** |
| `dragons` | 6/6 | 76 | 0 | 76 | **100.00%** |
| `enchants` | 22/22 | 146 | 0 | 146 | **100.00%** |
| `entities` | 149/149 | 1019 | 0 | 1019 | **100.00%** |
| `entities_physics` | 17/17 | 50 | 0 | 50 | **100.00%** |
| `entity_use` | 120/120 | 516 | 0 | 516 | **100.00%** |
| `fishing` | 10/10 | 38 | 0 | 38 | **100.00%** |
| `fluids` | 12/12 | 36 | 0 | 36 | **100.00%** |
| `flying` | 18/19 | 88 | 1 | 89 | **98.88%** |
| `gen_blocks` | 15/15 | 1105 | 0 | 1105 | **100.00%** |
| `gen_damage_types` | 2/2 | 49 | 0 | 49 | **100.00%** |
| `gen_effects` | 3/3 | 78 | 0 | 78 | **100.00%** |
| `gen_enchantments` | 3/3 | 117 | 0 | 117 | **100.00%** |
| `gen_entities` | 4/4 | 151 | 0 | 151 | **100.00%** |
| `gen_foods` | 3/3 | 40 | 0 | 40 | **100.00%** |
| `gen_items` | 14/14 | 1415 | 0 | 1415 | **100.00%** |
| `gen_recipes` | 24/24 | 1336 | 0 | 1336 | **100.00%** |
| `habits` | 26/27 | 124 | 1 | 125 | **99.20%** |
| `hurting` | 19/19 | 424 | 0 | 424 | **100.00%** |
| `illagers` | 10/10 | 77 | 0 | 77 | **100.00%** |
| `inventory` | 18/18 | 43 | 0 | 43 | **100.00%** |
| `item_uses` | 7/7 | 69 | 0 | 69 | **100.00%** |
| `items` | 4/4 | 50 | 0 | 50 | **100.00%** |
| `light` | 21/21 | 210 | 0 | 210 | **100.00%** |
| `loot` | 10/10 | 132 | 0 | 132 | **100.00%** |
| `lying` | 9/9 | 60 | 0 | 60 | **100.00%** |
| `machines` | 79/79 | 353 | 0 | 353 | **100.00%** |
| `maps` | 6/6 | 39 | 0 | 39 | **100.00%** |
| `minecarts` | 20/20 | 91 | 0 | 91 | **100.00%** |
| `mishaps` | 10/10 | 209 | 0 | 209 | **100.00%** |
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
| `rules` | 7/8 | 72 | 1 | 73 | **98.63%** |
| `sculk` | 44/44 | 294 | 0 | 294 | **100.00%** |
| `stats` | 14/14 | 104 | 0 | 104 | **100.00%** |
| `trials` | 6/6 | 53 | 0 | 53 | **100.00%** |
| `villagers` | 38/38 | 157 | 0 | 157 | **100.00%** |
| `vitals` | 14/14 | 51 | 0 | 51 | **100.00%** |
| `wardens` | 9/9 | 42 | 0 | 42 | **100.00%** |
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

### 1. `command_output` / `cmd_output_world` -> `36_look` (`exact`)
- **Diff:** `$[0]: len mismatch expected=1 actual=5`
- **Expected (Paper 1.21.8):** `[[["Use /plugins to get a list of plugins.", {"click_event": {"action": "suggest_command", "command": "/plugins"}}]]]`
- **Actual (atomic):** `"[[[\"version\", {\"color\": \"#B98AFF\"}], [\"\\u203a\", {\"color\": \"#AFA0C8\"}], [\"This server is not running any plugin by that name.\", {\"color\": \"#E9DEFB\"}], [\"/plugins\", {\"click_event\": {\"action\": \"suggest_command\", \"command\": \"/plugins\"}, \"col..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter cmd_output_world`

### 2. `flying` / `flying_wills` -> `weaving` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter flying_wills`

### 3. `habits` / `habits_johnny` -> `johnny` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter habits_johnny`

### 4. `rules` / `rules_wither` -> `exploded` (`exact`)
- **Diff:** `$[0]: expected='commands.execute.conditional.pass' actual='commands.execute.conditional.fail'`
- **Expected (Paper 1.21.8):** `["commands.execute.conditional.pass"]`
- **Actual (atomic):** `["commands.execute.conditional.fail"]`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter rules_wither`

### 5. `worldgen` / `worldgen_seed_42424242_overworld` -> `worldgen_snapshot` (`worldgen`)
- **Diff:** `blocks=99.99% biomes=100.00% heightmap=99.41% (MAE=0.01b)`
- **Expected (Paper 1.21.8):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14,..."`
- **Actual (atomic):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14,..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter worldgen_seed_42424242_overworld`

### 6. `command_output` / `cmd_output_world` -> `36_version nonsense` (`exact`)
- **Diff:** `$[0]: expected='This server is not running any plugin by that name.\nUse /plugins to get a list of plugins.' actual='version › This server is not running any plugin by that name. /plugins lists them'`
- **Expected (Paper 1.21.8):** `["This server is not running any plugin by that name.\nUse /plugins to get a list of plugins."]`
- **Actual (atomic):** `["version \u203a This server is not running any plugin by that name. /plugins lists them"]`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter cmd_output_world`
