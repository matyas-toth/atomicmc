# AtomicMC vs PaperMC 1.21.8 Behavioral Parity Report

- **Generated:** `2026-12-25T08:50:59.920688+00:00`
- **Target:** `atomic`
- **Reference Oracle:** `PaperMC 1.21.8` (`sha256:8de7c52c3b024035...`)
- **Oracle Self-Test (Paper vs Paper):** `129/129` (`100.0%`, clean=True)

## Headline Summary

| Metric | Passed | Failed | Total | Exact Match % |
| --- | ---: | ---: | ---: | ---: |
| **Overall (All Checks)** | 5380 | 10 | 5390 | **99.81%** |
| Hand-Written Scenarios (309 total) | 1089 | 10 | 1099 | **99.09%** |
| Registry-Generated Checks | 4291 | 0 | 4291 | **100.00%** |

## Per-Category Breakdown

| Category | Scenarios (Pass/Total) | Checks Passed | Checks Failed | Total Checks | Match % |
| --- | ---: | ---: | ---: | ---: | ---: |
| `blocks` | 18/19 | 62 | 1 | 63 | **98.41%** |
| `client_view` | 7/9 | 122 | 8 | 130 | **93.85%** |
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
| `42` | `minecraft:overworld` | 4/4 | **99.96%** (393049/393216) | **100.00%** | **100.00%** | 0.00b | 3/4 |
| `42` | `minecraft:the_nether` | 4/4 | **99.98%** (262079/262144) | **100.00%** | **100.00%** | 0.00b | 1/2 |
| `42` | `minecraft:the_end` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 1/1 |
| `1337` | `minecraft:overworld` | 4/4 | **99.97%** (393091/393216) | **100.00%** | **99.90%** | 0.00b | 3/4 |
| `1337` | `minecraft:the_nether` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 1/2 |
| `1337` | `minecraft:the_end` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 1/1 |
| `42424242` | `minecraft:overworld` | 4/4 | **99.98%** (393145/393216) | **100.00%** | **99.41%** | 0.01b | 4/4 |
| `42424242` | `minecraft:the_nether` | 4/4 | **99.99%** (262114/262144) | **100.00%** | **100.00%** | 0.00b | 2/2 |
| `42424242` | `minecraft:the_end` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 0/1 |
| `-123456789` | `minecraft:overworld` | 4/4 | **100.00%** (393211/393216) | **100.00%** | **100.00%** | 0.00b | 3/4 |
| `-123456789` | `minecraft:the_nether` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 1/2 |
| `-123456789` | `minecraft:the_end` | 4/4 | **100.00%** (262144/262144) | **100.00%** | **100.00%** | 0.00b | 0/1 |

## Unsupported Commands & Missing Oracle Capabilities

Scenarios that depend on these commands fail honestly on AtomicMC (never skipped or worked around):

_None detected._

## Top 50 Mismatches (Distributed Across Categories)

### 1. `blocks` / `block_break_dirt_hand` -> `broken_at_expected_time` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter block_break_dirt_hand`

### 2. `client_view` / `client_view_equipment` -> `enchanted` (`exact`)
- **Diff:** `$.self.events: len mismatch expected=1 actual=2`
- **Expected (Paper 1.21.8):** `"{\"self\": {\"attributes\": {\"B\": {\"20\": [0.0, [[\"minecraft:enchantment.efficiency/mainhand\", 10.0, 0]]], \"4\": [4.0, [[\"minecraft:base_attack_speed\", -2.8, 0]]]}}, \"events\": [[\"chat\", {\"color\": \"gray\", \"italic\": \"1\", \"translate\": \"chat.type...."`
- **Actual (atomic):** `"{\"self\": {\"attributes\": {\"B\": {\"20\": [0.0, [[\"minecraft:enchantment.efficiency/mainhand\", 10.0, 0]]], \"4\": [4.0, [[\"minecraft:base_attack_speed\", -2.8, 0]]]}}, \"events\": [[\"chat\", {\"color\": \"gray\", \"italic\": \"1\", \"translate\": \"chat.type...."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter client_view_equipment`

### 3. `worldgen` / `worldgen_seed_42424242_overworld` -> `worldgen_snapshot` (`worldgen`)
- **Diff:** `blocks=99.98% biomes=100.00% heightmap=99.41% (MAE=0.01b)`
- **Expected (Paper 1.21.8):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14,..."`
- **Actual (atomic):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14,..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter worldgen_seed_42424242_overworld`

### 4. `client_view` / `client_view_equipment` -> `helmet` (`exact`)
- **Diff:** `$.self.events: len mismatch expected=3 actual=2`
- **Expected (Paper 1.21.8):** `"{\"self\": {\"attributes\": {\"B\": {\"0\": [0.0, [[\"minecraft:armor.helmet\", 3.0, 0]]], \"1\": [0.0, [[\"minecraft:armor.helmet\", 2.0, 0]]]}}, \"events\": [[\"chat\", {\"color\": \"gray\", \"italic\": \"1\", \"translate\": \"chat.type.admin\", \"with\": [{\"click_ev..."`
- **Actual (atomic):** `"{\"self\": {\"attributes\": {\"B\": {\"0\": [0.0, [[\"minecraft:armor.helmet\", 3.0, 0]]], \"1\": [0.0, [[\"minecraft:armor.helmet\", 2.0, 0]]]}}, \"events\": [[\"chat\", {\"color\": \"gray\", \"italic\": \"1\", \"translate\": \"chat.type.admin\", \"with\": [{\"click_ev..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter client_view_equipment`

### 5. `client_view` / `client_view_effects` -> `glowing` (`exact`)
- **Diff:** `$.self: key mismatch missing=[] extra=['blocks']`
- **Expected (Paper 1.21.8):** `"{\"self\": {\"data\": {\"B\": {\"0\": \"0:40\", \"11\": \"8:01\"}}, \"events\": [[\"chat\", {\"color\": \"gray\", \"italic\": \"1\", \"translate\": \"chat.type.admin\", \"with\": [{\"click_event\": {\"action\": \"suggest_command\", \"command\": \"/tell OracleA\"}, \"hover_event\`
- **Actual (atomic):** `"{\"self\": {\"blocks\": {\"169,58,3\": 0}, \"data\": {\"B\": {\"0\": \"0:40\", \"11\": \"8:01\"}}, \"events\": [[\"chat\", {\"color\": \"gray\", \"italic\": \"1\", \"translate\": \"chat.type.admin\", \"with\": [{\"click_event\": {\"action\": \"suggest_command\", \"command\": \"/`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter client_view_effects`

### 6. `client_view` / `client_view_effects` -> `health_boost` (`exact`)
- **Diff:** `$.self: key mismatch missing=[] extra=['blocks']`
- **Expected (Paper 1.21.8):** `"{\"self\": {\"attributes\": {\"B\": {\"19\": [28.0, []]}}, \"data\": {\"B\": {\"10\": \"18:[(20, -14331227), (20, -492253)]\"}}, \"events\": [[\"chat\", {\"color\": \"gray\", \"italic\": \"1\", \"translate\": \"chat.type.admin\", \"with\": [{\"click_event\": {\"action\": \"su...`
- **Actual (atomic):** `"{\"self\": {\"attributes\": {\"B\": {\"19\": [28.0, []]}}, \"blocks\": {\"169,57,2\": 88}, \"data\": {\"B\": {\"10\": \"18:[(20, -14331227), (20, -492253)]\"}}, \"events\": [[\"chat\", {\"color\": \"gray\", \"italic\": \"1\", \"translate\": \"chat.type.admin\", \"with\": [{\"...`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter client_view_effects`

### 7. `client_view` / `client_view_effects` -> `hidden_particles` (`exact`)
- **Diff:** `$.self: key mismatch missing=[] extra=['blocks']`
- **Expected (Paper 1.21.8):** `"{\"self\": {\"events\": [[\"chat\", {\"color\": \"gray\", \"italic\": \"1\", \"translate\": \"chat.type.admin\", \"with\": [{\"click_event\": {\"action\": \"suggest_command\", \"command\": \"/tell OracleA\"}, \"hover_event\": {\"action\": \"show_entity\", \"id\": \"minecraft:...`
- **Actual (atomic):** `"{\"self\": {\"blocks\": {\"169,58,2\": 93}, \"events\": [[\"chat\", {\"color\": \"gray\", \"italic\": \"1\", \"translate\": \"chat.type.admin\", \"with\": [{\"click_event\": {\"action\": \"suggest_command\", \"command\": \"/tell OracleA\"}, \"hover_event\": {\"action\": \"sho...`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter client_view_effects`

### 8. `client_view` / `client_view_effects` -> `invisible` (`exact`)
- **Diff:** `$.self: key mismatch missing=[] extra=['blocks']`
- **Expected (Paper 1.21.8):** `"{\"self\": {\"data\": {\"B\": {\"0\": \"0:60\"}}, \"events\": [[\"chat\", {\"color\": \"gray\", \"italic\": \"1\", \"translate\": \"chat.type.admin\", \"with\": [{\"click_event\": {\"action\": \"suggest_command\", \"command\": \"/tell OracleA\"}, \"hover_event\": {\"action\": \"`
- **Actual (atomic):** `"{\"self\": {\"blocks\": {\"169,57,3\": 87, \"169,58,2\": 0}, \"data\": {\"B\": {\"0\": \"0:60\"}}, \"events\": [[\"chat\", {\"color\": \"gray\", \"italic\": \"1\", \"translate\": \"chat.type.admin\", \"with\": [{\"click_event\": {\"action\": \"suggest_command\", \"command\": \"/`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter client_view_effects`

### 9. `client_view` / `client_view_effects` -> `speed` (`exact`)
- **Diff:** `$.self: key mismatch missing=[] extra=['blocks']`
- **Expected (Paper 1.21.8):** `"{\"self\": {\"attributes\": {\"B\": {\"22\": [0.1, [[\"minecraft:effect.speed\", 0.4, 2]]]}}, \"data\": {\"B\": {\"10\": \"18:[(20, -13374465)]\"}}, \"events\": [[\"chat\", {\"color\": \"gray\", \"italic\": \"1\", \"translate\": \"chat.type.admin\", \"with\": [{\"click_even..."`
- **Actual (atomic):** `"{\"self\": {\"attributes\": {\"B\": {\"22\": [0.1, [[\"minecraft:effect.speed\", 0.4, 2]]]}}, \"blocks\": {\"169,58,2\": 91}, \"data\": {\"B\": {\"10\": \"18:[(20, -13374465)]\"}}, \"events\": [[\"chat\", {\"color\": \"gray\", \"italic\": \"1\", \"translate\": \"chat.type.a..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter client_view_effects`

### 10. `client_view` / `client_view_effects` -> `weaker_but_longer` (`exact`)
- **Diff:** `$.self: key mismatch missing=[] extra=['blocks']`
- **Expected (Paper 1.21.8):** `{"self": {"events": []}, "watcher": {"events": [["chat", {"color": "red", "extra": [{"translate": "commands.effect.give.failed"}], "text": ""}, false]]}}`
- **Actual (atomic):** `{"self": {"blocks": {"169,58,3": 92}, "events": []}, "watcher": {"blocks": {"169,58,3": 92}, "events": [["chat", {"color": "red", "extra": [{"translate": "commands.effect.give.failed"}], "text": ""}, false]]}}`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter client_view_effects`
