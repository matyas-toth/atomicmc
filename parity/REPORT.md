# AtomicMC vs PaperMC 1.21.8 Behavioral Parity Report

- **Generated:** `2027-01-02T11:45:21.408828+00:00`
- **Target:** `atomic`
- **Reference Oracle:** `PaperMC 1.21.8` (`sha256:8de7c52c3b024035...`)
- **Oracle Self-Test (Paper vs Paper):** `14150/14181` (`99.78%`, clean=False)

## Headline Summary

| Metric | Passed | Failed | Total | Exact Match % |
| --- | ---: | ---: | ---: | ---: |
| **Overall (All Checks)** | 14153 | 28 | 14181 | **99.80%** |
| Hand-Written Scenarios (1236 total) | 9862 | 28 | 9890 | **99.72%** |
| Registry-Generated Checks | 4291 | 0 | 4291 | **100.00%** |

## Per-Category Breakdown

| Category | Scenarios (Pass/Total) | Checks Passed | Checks Failed | Total Checks | Match % |
| --- | ---: | ---: | ---: | ---: | ---: |
| `advancements` | 24/24 | 143 | 0 | 143 | **100.00%** |
| `alone` | 8/8 | 59 | 0 | 59 | **100.00%** |
| `beasts` | 42/43 | 184 | 1 | 185 | **99.46%** |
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
| `dragons` | 5/6 | 75 | 1 | 76 | **98.68%** |
| `enchants` | 21/22 | 144 | 2 | 146 | **98.63%** |
| `entities` | 149/149 | 1019 | 0 | 1019 | **100.00%** |
| `entities_physics` | 17/17 | 50 | 0 | 50 | **100.00%** |
| `entity_use` | 120/120 | 516 | 0 | 516 | **100.00%** |
| `fishing` | 8/9 | 27 | 1 | 28 | **96.43%** |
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
| `items` | 4/4 | 50 | 0 | 50 | **100.00%** |
| `light` | 21/21 | 210 | 0 | 210 | **100.00%** |
| `loot` | 10/10 | 132 | 0 | 132 | **100.00%** |
| `lying` | 9/9 | 60 | 0 | 60 | **100.00%** |
| `machines` | 79/79 | 353 | 0 | 353 | **100.00%** |
| `maps` | 4/6 | 35 | 4 | 39 | **89.74%** |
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
| `rules` | 8/8 | 73 | 0 | 73 | **100.00%** |
| `sculk` | 42/43 | 290 | 1 | 291 | **99.66%** |
| `stats` | 14/14 | 104 | 0 | 104 | **100.00%** |
| `trials` | 6/6 | 53 | 0 | 53 | **100.00%** |
| `villagers` | 34/38 | 152 | 5 | 157 | **96.82%** |
| `vitals` | 14/14 | 51 | 0 | 51 | **100.00%** |
| `wardens` | 7/9 | 37 | 5 | 42 | **88.10%** |
| `weather` | 7/7 | 92 | 0 | 92 | **100.00%** |
| `winds` | 10/11 | 58 | 3 | 61 | **95.08%** |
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

### 1. `beasts` / `beast_axolotl_finds_water` -> `swims` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter beast_axolotl_finds_water`

### 2. `command_output` / `cmd_output_world` -> `36_look` (`exact`)
- **Diff:** `$[0]: len mismatch expected=1 actual=5`
- **Expected (Paper 1.21.8):** `[[["Use /plugins to get a list of plugins.", {"click_event": {"action": "suggest_command", "command": "/plugins"}}]]]`
- **Actual (atomic):** `"[[[\"version\", {\"color\": \"#B98AFF\"}], [\"\\u203a\", {\"color\": \"#AFA0C8\"}], [\"This server is not running any plugin by that name.\", {\"color\": \"#E9DEFB\"}], [\"/plugins\", {\"click_event\": {\"action\": \"suggest_command\", \"command\": \"/plugins\"}, \"col..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter cmd_output_world`

### 3. `dragons` / `dragons_end` -> `bar` (`exact`)
- **Diff:** `$: len mismatch expected=1 actual=0`
- **Expected (Paper 1.21.8):** `[{"action": 0, "flags": 6, "look": [0, 0], "name": "entity.minecraft.ender_dragon", "progress": 1.0, "tick": 0}]`
- **Actual (atomic):** `[]`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter dragons_end`

### 4. `enchants` / `enchants_leaves` -> `bites` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter enchants_leaves`

### 5. `fishing` / `fishing_hooks_pig` -> `pulled` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter fishing_hooks_pig`

### 6. `habits` / `habits_johnny` -> `johnny` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter habits_johnny`

### 7. `maps` / `map_drawing` -> `wide` (`exact`)
- **Diff:** `$: expected='11d311324a90f027c828a1c289b965555f97ccd1' actual='9bbb5bc59c0324c3c46ed3bf970e4dc1391e7851'`
- **Expected (Paper 1.21.8):** `"11d311324a90f027c828a1c289b965555f97ccd1"`
- **Actual (atomic):** `"9bbb5bc59c0324c3c46ed3bf970e4dc1391e7851"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter map_drawing`

### 8. `sculk` / `sculk_stepped_on` -> `sneaking` (`exact`)
- **Diff:** `$[1]: expected='15' actual='0'`
- **Expected (Paper 1.21.8):** `["1", "15"]`
- **Actual (atomic):** `["1", "0"]`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter sculk_stepped_on`

### 9. `villagers` / `villager_children` -> `bread_left` (`exact`)
- **Diff:** `$: expected='commands.data.entity.query(entity.minecraft.villager.none, [{id: "minecraft:bread", count: 3}])' actual='commands.data.entity.query(entity.minecraft.villager.none, [])'`
- **Expected (Paper 1.21.8):** `"commands.data.entity.query(entity.minecraft.villager.none, [{id: \"minecraft:bread\", count: 3}])"`
- **Actual (atomic):** `"commands.data.entity.query(entity.minecraft.villager.none, [])"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter villager_children`

### 10. `wardens` / `warden_smells` -> `suspects` (`exact`)
- **Diff:** `$: expected=0 actual=1`
- **Expected (Paper 1.21.8):** `0`
- **Actual (atomic):** `1`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter warden_smells`

### 11. `winds` / `winds_heart_wakes` -> `death` (`exact`)
- **Diff:** `$: len mismatch expected=1 actual=0`
- **Expected (Paper 1.21.8):** `["entity.creaking.death"]`
- **Actual (atomic):** `[]`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter winds_heart_wakes`

### 12. `worldgen` / `worldgen_seed_42424242_overworld` -> `worldgen_snapshot` (`worldgen`)
- **Diff:** `blocks=99.99% biomes=100.00% heightmap=99.41% (MAE=0.01b)`
- **Expected (Paper 1.21.8):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14,..."`
- **Actual (atomic):** `"{\"chunks\": {\"-1,-1\": {\"biomes\": [14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 0, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14,..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter worldgen_seed_42424242_overworld`

### 13. `command_output` / `cmd_output_world` -> `36_version nonsense` (`exact`)
- **Diff:** `$[0]: expected='This server is not running any plugin by that name.\nUse /plugins to get a list of plugins.' actual='version › This server is not running any plugin by that name. /plugins lists them'`
- **Expected (Paper 1.21.8):** `["This server is not running any plugin by that name.\nUse /plugins to get a list of plugins."]`
- **Actual (atomic):** `["version \u203a This server is not running any plugin by that name. /plugins lists them"]`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter cmd_output_world`

### 14. `enchants` / `enchants_leaves` -> `through` (`exact`)
- **Diff:** `$: expected=True actual=False`
- **Expected (Paper 1.21.8):** `true`
- **Actual (atomic):** `false`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter enchants_leaves`

### 15. `habits` / `habits_flaps` -> `parrot` (`exact`)
- **Diff:** `$: len mismatch expected=0 actual=1`
- **Expected (Paper 1.21.8):** `[]`
- **Actual (atomic):** `["2"]`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter habits_flaps`

### 16. `maps` / `map_larger` -> `near_1` (`exact`)
- **Diff:** `$[14]: expected='0505050505050505050505052d2d2d2d2d2d2d2d2d0505050505050505050505' actual='0505050505050505050505052d2d2d2d2d2d2d2d2e2e2e2e0505050505050505'`
- **Expected (Paper 1.21.8):** `"[\"0505050505050505050505050505050505050505050505050505050505050505\", \"0505050505050505050505050505050505050505050505050505050505050505\", \"0505050505050505050505050505050505050505050505050505050505050505\", \"0505050505050505050505050505050..."`
- **Actual (atomic):** `"[\"0505050505050505050505050505050505050505050505050505050505050505\", \"0505050505050505050505050505050505050505050505050505050505050505\", \"0505050505050505050505050505050505050505050505050505050505050505\", \"0505050505050505050505050505050..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter map_larger`

### 17. `villagers` / `villager_restock` -> `offer` (`exact`)
- **Diff:** `$: expected='commands.data.entity.query(entity.minecraft.villager.librarian, {buy: {id: "minecraft:paper", count: 24}, sell: {id: "minecraft:emerald", count: 1}, demand: -2, priceMultiplier: 0.05f, maxUses: 16})' actual='commands.data.entity.query(entity.minecraft.villager.librarian, {buy: {id: "minecraft:paper", count: 24}, sell: {id: "minecraft:emerald", count: 1}, demand: -32, priceMultiplier: 0.05f, maxUses: 16})'`
- **Expected (Paper 1.21.8):** `"commands.data.entity.query(entity.minecraft.villager.librarian, {buy: {id: \"minecraft:paper\", count: 24}, sell: {id: \"minecraft:emerald\", count: 1}, demand: -2, priceMultiplier: 0.05f, maxUses: 16})"`
- **Actual (atomic):** `"commands.data.entity.query(entity.minecraft.villager.librarian, {buy: {id: \"minecraft:paper\", count: 24}, sell: {id: \"minecraft:emerald\", count: 1}, demand: -32, priceMultiplier: 0.05f, maxUses: 16})"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter villager_restock`

### 18. `wardens` / `warden_comes_up` -> `can_be_hurt` (`exact`)
- **Diff:** `$: expected='commands.data.entity.query(entity.minecraft.warden, 450.0f)' actual='commands.data.entity.query(entity.minecraft.warden, 243.0f)'`
- **Expected (Paper 1.21.8):** `"commands.data.entity.query(entity.minecraft.warden, 450.0f)"`
- **Actual (atomic):** `"commands.data.entity.query(entity.minecraft.warden, 243.0f)"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter warden_comes_up`

### 19. `winds` / `winds_heart_wakes` -> `sounds` (`exact`)
- **Diff:** `$: len mismatch expected=2 actual=1`
- **Expected (Paper 1.21.8):** `["block.creaking_heart.spawn", "entity.creaking.spawn"]`
- **Actual (atomic):** `["block.creaking_heart.spawn"]`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter winds_heart_wakes`

### 20. `maps` / `map_larger` -> `near_2` (`exact`)
- **Diff:** `$[7]: expected='0505050505052d2d2d2d050505050505' actual='0505050505052d2d2d2d2e2e05050505'`
- **Expected (Paper 1.21.8):** `"[\"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"0505050505052e2e2e2..."`
- **Actual (atomic):** `"[\"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"05050505050505050505050505050505\", \"0505050505052e2e2e2..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter map_larger`

### 21. `villagers` / `villager_restock` -> `restocks` (`exact`)
- **Diff:** `$: expected='commands.data.entity.query(entity.minecraft.villager.librarian, 1)' actual='commands.data.entity.query(entity.minecraft.villager.librarian, 0)'`
- **Expected (Paper 1.21.8):** `"commands.data.entity.query(entity.minecraft.villager.librarian, 1)"`
- **Actual (atomic):** `"commands.data.entity.query(entity.minecraft.villager.librarian, 0)"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter villager_restock`

### 22. `wardens` / `warden_comes_up` -> `cannot_be_hurt` (`exact`)
- **Diff:** `$: expected='commands.data.entity.query(entity.minecraft.warden, 500.0f)' actual='commands.data.entity.query(entity.minecraft.warden, 345.0f)'`
- **Expected (Paper 1.21.8):** `"commands.data.entity.query(entity.minecraft.warden, 500.0f)"`
- **Actual (atomic):** `"commands.data.entity.query(entity.minecraft.warden, 345.0f)"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter warden_comes_up`

### 23. `winds` / `winds_heart_wakes` -> `sways` (`exact`)
- **Diff:** `$[2]: len mismatch expected=3 actual=1`
- **Expected (Paper 1.21.8):** `[1, [66], ["block.creaking_heart.hurt", "block.resin.place", "entity.creaking.sway"]]`
- **Actual (atomic):** `[1, [66], ["block.resin.place"]]`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter winds_heart_wakes`

### 24. `maps` / `map_larger` -> `near_3` (`exact`)
- **Diff:** `$[5]: expected='05050505052e2e0605050505' actual='05050505052e2e2e05050505'`
- **Expected (Paper 1.21.8):** `"[\"050505050505050505050505\", \"050505050505050505050505\", \"050505050505050505050505\", \"050505050505050505050505\", \"050505050505050505050505\", \"05050505052e2e0605050505\", \"05050505052d2d0505050505\", \"050505050504040405050505\", \"05050505050..."`
- **Actual (atomic):** `"[\"050505050505050505050505\", \"050505050505050505050505\", \"050505050505050505050505\", \"050505050505050505050505\", \"050505050505050505050505\", \"05050505052e2e2e05050505\", \"05050505062d2d2e05050505\", \"050505050404040405050505\", \"05050505050..."`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter map_larger`

### 25. `villagers` / `villager_gossip` -> `witness` (`exact`)
- **Diff:** `$: expected='commands.data.entity.query(entity.minecraft.villager.none, [{Type: "major_negative", Target: <uuid>, Value: 25}])' actual='commands.data.entity.query(entity.minecraft.villager.none, [{Type: "major_negative", Target: <uuid>, Value: 25}, {Type: "minor_negative", Target: <uuid>, Value: 5}])'`
- **Expected (Paper 1.21.8):** `"commands.data.entity.query(entity.minecraft.villager.none, [{Type: \"major_negative\", Target: <uuid>, Value: 25}])"`
- **Actual (atomic):** `"commands.data.entity.query(entity.minecraft.villager.none, [{Type: \"major_negative\", Target: <uuid>, Value: 25}, {Type: \"minor_negative\", Target: <uuid>, Value: 5}])"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter villager_gossip`

### 26. `wardens` / `warden_comes_up` -> `health` (`exact`)
- **Diff:** `$: expected='commands.data.entity.query(entity.minecraft.warden, 500.0f)' actual='commands.data.entity.query(entity.minecraft.warden, 391.0f)'`
- **Expected (Paper 1.21.8):** `"commands.data.entity.query(entity.minecraft.warden, 500.0f)"`
- **Actual (atomic):** `"commands.data.entity.query(entity.minecraft.warden, 391.0f)"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter warden_comes_up`

### 27. `villagers` / `villager_hears` -> `told` (`exact`)
- **Diff:** `$: expected='commands.data.entity.query(entity.minecraft.villager.none, [{Type: "major_negative", Target: [I; 1, 2, 3, 4], Value: 90}])' actual='commands.data.entity.query(entity.minecraft.villager.none, [])'`
- **Expected (Paper 1.21.8):** `"commands.data.entity.query(entity.minecraft.villager.none, [{Type: \"major_negative\", Target: [I; 1, 2, 3, 4], Value: 90}])"`
- **Actual (atomic):** `"commands.data.entity.query(entity.minecraft.villager.none, [])"`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter villager_hears`

### 28. `wardens` / `warden_comes_up` -> `memories` (`exact`)
- **Diff:** `$: len mismatch expected=2 actual=1`
- **Expected (Paper 1.21.8):** `["dig_cooldown", "is_emerging"]`
- **Actual (atomic):** `["dig_cooldown"]`
- **Repro:** `python parity-tests/run.py --target atomic --compare --filter warden_comes_up`
