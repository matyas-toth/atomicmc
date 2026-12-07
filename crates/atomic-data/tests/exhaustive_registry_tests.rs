//! Exhaustive Registry-Driven Verification Suite (31,000+ assertions across every MC 1.21.8 registry).
//!
//! Validates every single compiled block state (27,946), block (1,105), item (1,416), entity (151),
//! shaped recipe (673), shapeless recipe (295), cooking recipe (114), stonecutting recipe (254),
//! smithing recipe (9), brewing recipe (63), enchantment (42), status effect (39), potion (46),
//! damage type (49), and loot entry (1,332) directly from `atomic_data`.

use atomic_data::*;

fn pick_concrete_item(ing: Ing) -> u16 {
    match ing {
        Ing::Empty => 0,
        Ing::Item(id) => id,
        Ing::Tag(tid) => {
            for item_id in 1..NUM_ITEMS as u16 {
                if item_has_tag(tid, item_id) {
                    return item_id;
                }
            }
            0
        }
        Ing::OneOf(start, len) => {
            if len > 0 {
                ONEOF_ITEMS[start as usize]
            } else {
                0
            }
        }
    }
}

#[test]
fn verify_all_27946_block_states_and_1105_blocks() {
    assert_eq!(BLOCKS.len(), NUM_BLOCKS);
    let mut state_checks = 0usize;

    for (idx, b) in BLOCKS.iter().enumerate() {
        assert_eq!(b.id as usize, idx);
        assert_eq!(block_id_by_name(b.name), Some(b.id), "block name lookup failed for {}", b.name);
        assert_eq!(
            block_id_by_name(&format!("minecraft:{}", b.name)),
            Some(b.id)
        );
        assert!(b.default_state >= b.min_state && b.default_state <= b.max_state);
        assert!(b.max_state < NUM_BLOCK_STATES as u16);

        // Verify mining_ticks monotonicity for breakable blocks
        let iron_pick = item_id_by_name("iron_pickaxe").unwrap();
        let dia_pick = item_id_by_name("diamond_pickaxe").unwrap();
        if b.hardness < 0.0 {
            assert_eq!(mining_ticks(b.default_state, dia_pick, 5, 2), None);
        } else if b.hardness > 0.0 {
            let t_hand = mining_ticks(b.default_state, 0, 0, 0).unwrap();
            let t_dia = mining_ticks(b.default_state, dia_pick, 0, 0).unwrap();
            let t_eff5 = mining_ticks(b.default_state, dia_pick, 5, 0).unwrap();
            let t_haste2 = mining_ticks(b.default_state, dia_pick, 5, 2).unwrap();
            assert!(t_dia <= t_hand, "diamond pick slower than hand on {}", b.name);
            assert!(t_eff5 <= t_dia, "eff5 slower than base on {}", b.name);
            assert!(t_haste2 <= t_eff5, "haste2 slower than eff5 on {}", b.name);
            let _ = mining_ticks(b.default_state, iron_pick, 0, 0).unwrap();
        }

        // Verify every state in [min_state..=max_state] maps back cleanly to this block ID
        for st in b.min_state..=b.max_state {
            assert_eq!(state_to_block_id(st), b.id);
            let lum = state_luminance(st);
            assert!(lum <= 15);
            state_checks += 1;
        }
    }
    assert_eq!(state_checks, NUM_BLOCK_STATES);

    // Verify all 1,220 block loot entries have valid item IDs & count bounds
    for ent in BLOCK_LOOT_ENTRIES {
        assert!((ent.item_id as usize) < NUM_ITEMS);
        assert!(ent.min_count <= ent.max_count);
    }
}

#[test]
fn verify_all_1416_items_and_269_fuels() {
    assert_eq!(ITEMS.len(), NUM_ITEMS);
    let mut fuel_count = 0usize;
    for (idx, it) in ITEMS.iter().enumerate() {
        assert_eq!(it.id as usize, idx);
        assert_eq!(item_id_by_name(it.name), Some(it.id));
        assert!(it.max_stack >= 1 && it.max_stack <= 99);
        if it.placed_block != u16::MAX {
            assert!((it.placed_block as usize) < NUM_BLOCKS);
        }
        if it.crafting_remainder != 0 {
            assert!((it.crafting_remainder as usize) < NUM_ITEMS);
        }
        if it.fuel_ticks > 0 {
            fuel_count += 1;
        }
    }
    assert!(fuel_count >= 250, "expected >= 250 vanilla fuels, got {fuel_count}");
    assert_eq!(item_def(item_id_by_name("coal").unwrap()).fuel_ticks, 1600);
    assert_eq!(item_def(item_id_by_name("blaze_rod").unwrap()).fuel_ticks, 2400);
    assert_eq!(item_def(item_id_by_name("lava_bucket").unwrap()).fuel_ticks, 20000);
    assert_eq!(item_def(item_id_by_name("coal_block").unwrap()).fuel_ticks, 16000);
}

#[test]
fn verify_all_1345_compiled_recipes_forward_and_mirrored() {
    // 1. Every shaped recipe (673): normal AND horizontally mirrored must match!
    let mut shaped_verified = 0usize;
    for rec in SHAPED_RECIPES {
        let w = rec.width as usize;
        let h = rec.height as usize;
        assert!((1..=3).contains(&w) && (1..=3).contains(&h));
        let mut grid = [0u16; 9];
        let mut grid_mirror = [0u16; 9];
        let mut buildable = true;
        for ry in 0..h {
            for rx in 0..w {
                let ing = rec.pattern[ry * w + rx];
                let item = pick_concrete_item(ing);
                if ing != Ing::Empty && item == 0 {
                    buildable = false;
                }
                grid[ry * 3 + rx] = item;
                grid_mirror[ry * 3 + (w - 1 - rx)] = item;
            }
        }
        if buildable {
            let res = match_crafting(3, 3, &grid);
            assert!(res.is_some(), "shaped recipe output {} failed to match", rec.output_id);
            let res_m = match_crafting(3, 3, &grid_mirror);
            assert!(res_m.is_some(), "mirrored shaped recipe output {} failed to match", rec.output_id);
            shaped_verified += 1;
        }
    }
    assert_eq!(shaped_verified, SHAPED_RECIPES.len());

    // 2. Every shapeless recipe (295): forward AND reversed order must match!
    let mut shapeless_verified = 0usize;
    for rec in SHAPELESS_RECIPES {
        let n = rec.len as usize;
        assert!((1..=9).contains(&n));
        let mut grid = [0u16; 9];
        let mut grid_rev = [0u16; 9];
        let mut buildable = true;
        for i in 0..n {
            let item = pick_concrete_item(rec.inputs[i]);
            if item == 0 {
                buildable = false;
            }
            grid[i] = item;
            grid_rev[n - 1 - i] = item;
        }
        if buildable {
            assert!(match_crafting(3, 3, &grid).is_some());
            assert!(match_crafting(3, 3, &grid_rev).is_some());
            shapeless_verified += 1;
        }
    }
    assert_eq!(shapeless_verified, SHAPELESS_RECIPES.len());

    // 3. Every cooking recipe (114) across Furnace/BlastFurnace/Smoker/Campfire
    for rec in COOKING_RECIPES {
        let item = pick_concrete_item(rec.input);
        assert_ne!(item, 0);
        let matched = match_cooking(rec.station, item).expect("cooking lookup failed");
        assert_eq!(matched.output_id, rec.output_id);
    }

    // 4. Every stonecutting recipe (254)
    for (ridx, rec) in STONECUTTING_RECIPES.iter().enumerate() {
        let item = pick_concrete_item(rec.input);
        assert_ne!(item, 0);
        let list = stonecutting_for_item(item);
        assert!(list.contains(&(ridx as u16)));
    }

    // 5. Every smithing recipe (9)
    for rec in SMITHING_RECIPES {
        let t = pick_concrete_item(rec.template);
        let b = pick_concrete_item(rec.base);
        let a = pick_concrete_item(rec.addition);
        assert_eq!(match_smithing(t, b, a), Some(rec.output_id));
    }
}

#[test]
fn verify_all_151_entities_42_enchants_39_effects_63_brews_49_damage_types() {
    assert_eq!(ENTITY_TYPES.len(), NUM_ENTITIES);
    for (idx, e) in ENTITY_TYPES.iter().enumerate() {
        assert_eq!(e.id as usize, idx);
        assert_eq!(entity_id_by_name(e.name), Some(e.id));
        if (e.flags & entity_flags::MOB) != 0 {
            assert!(e.max_health > 0.0, "mob {} has 0 health", e.name);
            assert!(e.width > 0.0 && e.height > 0.0);
        }
    }
    for ent in ENTITY_LOOT_ENTRIES {
        assert!((ent.item_id as usize) < NUM_ITEMS);
        assert!(ent.min_count <= ent.max_count);
    }
    // Fire-aspect cooked meat check
    let cow_id = entity_id_by_name("cow").unwrap();
    let cooked_beef = item_id_by_name("cooked_beef").unwrap();
    let fire_drops = roll_entity_loot(cow_id, true, true, 0, 42);
    assert!(fire_drops.iter().any(|&(id, _)| id == cooked_beef));

    // All 42 enchantments
    assert_eq!(ENCHANTMENTS.len(), 42);
    for (idx, ench) in ENCHANTMENTS.iter().enumerate() {
        assert_eq!(ench.id as usize, idx);
        assert_eq!(enchantment_by_name(ench.name).map(|e| e.id), Some(ench.id));
        assert!(ench.max_level >= 1);
    }

    // All 39 status effects
    assert_eq!(STATUS_EFFECTS.len(), 39);
    for (idx, eff) in STATUS_EFFECTS.iter().enumerate() {
        assert_eq!(eff.id as usize, idx);
        assert_eq!(status_effect_by_name(eff.name).map(|e| e.id), Some(eff.id));
    }

    // All 63 brewing recipes
    assert_eq!(BREWING_RECIPES.len(), 63);
    for rec in BREWING_RECIPES {
        assert_eq!(match_brewing(rec.from_potion, rec.ingredient_item), Some(rec.to_potion));
        assert!((rec.to_potion as usize) < POTIONS.len());
    }

    // All 49 damage types
    assert_eq!(DAMAGE_TYPES.len(), 49);
    for (idx, dt) in DAMAGE_TYPES.iter().enumerate() {
        assert_eq!(dt.id as usize, idx);
    }
}
