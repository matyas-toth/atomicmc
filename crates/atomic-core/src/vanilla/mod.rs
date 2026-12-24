//! Vanilla-faithful subsystems shared by every tenant (tick rate, game rules, commands).

pub mod anvil_export;
pub mod args;
pub mod attributes;
pub mod blast;
pub mod cmd_data;
pub mod cmd_entity;
pub mod cmd_execute;
pub mod cmd_items;
pub mod cmd_misc;
pub mod cmd_world;
pub mod commands;
pub mod damage_data;
pub mod entity_data;
pub mod entity_nbt;
pub mod entity_tick;
pub mod gamerules;
pub mod interact;
pub mod living;
pub mod menu;
pub mod nbt;
pub mod persist;
pub mod projectile;
pub mod selector;
pub mod tick_rate;
pub mod use_item;
pub mod vehicle;
