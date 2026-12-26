//! Vanilla 1.21.8 game rules (`net.minecraft.world.level.GameRules`), stored compactly per tenant.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleKind {
    Bool,
    Int,
}

/// `(id, kind, default)` in vanilla registration order.
pub static RULES: [(&str, RuleKind, i32); 56] = [
    ("doFireTick", RuleKind::Bool, 1),
    ("allowFireTicksAwayFromPlayer", RuleKind::Bool, 0),
    ("mobGriefing", RuleKind::Bool, 1),
    ("keepInventory", RuleKind::Bool, 0),
    ("doMobSpawning", RuleKind::Bool, 1),
    ("doMobLoot", RuleKind::Bool, 1),
    ("projectilesCanBreakBlocks", RuleKind::Bool, 1),
    ("doTileDrops", RuleKind::Bool, 1),
    ("doEntityDrops", RuleKind::Bool, 1),
    ("commandBlockOutput", RuleKind::Bool, 1),
    ("naturalRegeneration", RuleKind::Bool, 1),
    ("doDaylightCycle", RuleKind::Bool, 1),
    ("logAdminCommands", RuleKind::Bool, 1),
    ("showDeathMessages", RuleKind::Bool, 1),
    ("randomTickSpeed", RuleKind::Int, 3),
    ("sendCommandFeedback", RuleKind::Bool, 1),
    ("reducedDebugInfo", RuleKind::Bool, 0),
    ("spectatorsGenerateChunks", RuleKind::Bool, 1),
    ("spawnRadius", RuleKind::Int, 10),
    ("disablePlayerMovementCheck", RuleKind::Bool, 0),
    ("disableElytraMovementCheck", RuleKind::Bool, 0),
    ("maxEntityCramming", RuleKind::Int, 24),
    ("doWeatherCycle", RuleKind::Bool, 1),
    ("doLimitedCrafting", RuleKind::Bool, 0),
    ("maxCommandChainLength", RuleKind::Int, 65536),
    ("maxCommandForkCount", RuleKind::Int, 65536),
    ("commandModificationBlockLimit", RuleKind::Int, 32768),
    ("announceAdvancements", RuleKind::Bool, 1),
    ("disableRaids", RuleKind::Bool, 0),
    ("doInsomnia", RuleKind::Bool, 1),
    ("doImmediateRespawn", RuleKind::Bool, 0),
    ("playersNetherPortalDefaultDelay", RuleKind::Int, 80),
    ("playersNetherPortalCreativeDelay", RuleKind::Int, 0),
    ("drowningDamage", RuleKind::Bool, 1),
    ("fallDamage", RuleKind::Bool, 1),
    ("fireDamage", RuleKind::Bool, 1),
    ("freezeDamage", RuleKind::Bool, 1),
    ("doPatrolSpawning", RuleKind::Bool, 1),
    ("doTraderSpawning", RuleKind::Bool, 1),
    ("doWardenSpawning", RuleKind::Bool, 1),
    ("forgiveDeadPlayers", RuleKind::Bool, 1),
    ("universalAnger", RuleKind::Bool, 0),
    ("playersSleepingPercentage", RuleKind::Int, 100),
    ("blockExplosionDropDecay", RuleKind::Bool, 1),
    ("mobExplosionDropDecay", RuleKind::Bool, 1),
    ("tntExplosionDropDecay", RuleKind::Bool, 0),
    ("snowAccumulationHeight", RuleKind::Int, 1),
    ("waterSourceConversion", RuleKind::Bool, 1),
    ("lavaSourceConversion", RuleKind::Bool, 0),
    ("globalSoundEvents", RuleKind::Bool, 1),
    ("doVinesSpread", RuleKind::Bool, 1),
    ("enderPearlsVanishOnDeath", RuleKind::Bool, 1),
    ("minecartMaxSpeed", RuleKind::Int, 8),
    ("spawnChunkRadius", RuleKind::Int, 2),
    ("tntExplodes", RuleKind::Bool, 1),
    ("locatorBar", RuleKind::Bool, 1),
];

/// Typed indices for rules the simulation reads on hot paths.
pub mod rule {
    pub const ANNOUNCE_ADVANCEMENTS: usize = 27;
    pub const DO_FIRE_TICK: usize = 0;
    pub const MOB_GRIEFING: usize = 2;
    pub const KEEP_INVENTORY: usize = 3;
    pub const DO_MOB_SPAWNING: usize = 4;
    pub const DO_MOB_LOOT: usize = 5;
    pub const PROJECTILES_CAN_BREAK_BLOCKS: usize = 6;
    pub const BLOCK_EXPLOSION_DROP_DECAY: usize = 43;
    pub const MOB_EXPLOSION_DROP_DECAY: usize = 44;
    pub const TNT_EXPLOSION_DROP_DECAY: usize = 45;
    pub const DO_TILE_DROPS: usize = 7;
    pub const DO_ENTITY_DROPS: usize = 8;
    pub const NATURAL_REGENERATION: usize = 10;
    pub const DO_DAYLIGHT_CYCLE: usize = 11;
    pub const SHOW_DEATH_MESSAGES: usize = 13;
    pub const RANDOM_TICK_SPEED: usize = 14;
    pub const SEND_COMMAND_FEEDBACK: usize = 15;
    pub const MAX_COMMAND_CHAIN_LENGTH: usize = 24;
    pub const COMMAND_BLOCK_OUTPUT: usize = 9;
    pub const DO_WEATHER_CYCLE: usize = 22;
    pub const SNOW_ACCUMULATION_HEIGHT: usize = 46;
    pub const DO_INSOMNIA: usize = 29;
    pub const DISABLE_RAIDS: usize = 28;
    pub const REDUCED_DEBUG_INFO: usize = 16;
    pub const DO_LIMITED_CRAFTING: usize = 23;
    pub const DO_IMMEDIATE_RESPAWN: usize = 30;
    pub const PLAYERS_NETHER_PORTAL_DEFAULT_DELAY: usize = 31;
    pub const PLAYERS_NETHER_PORTAL_CREATIVE_DELAY: usize = 32;
    pub const PLAYERS_SLEEPING_PERCENTAGE: usize = 42;
    pub const SPAWN_RADIUS: usize = 18;
    pub const MAX_ENTITY_CRAMMING: usize = 21;
    pub const FORGIVE_DEAD_PLAYERS: usize = 40;
    pub const UNIVERSAL_ANGER: usize = 41;
    pub const DROWNING_DAMAGE: usize = 33;
    pub const FALL_DAMAGE: usize = 34;
    pub const FIRE_DAMAGE: usize = 35;
    pub const FREEZE_DAMAGE: usize = 36;
    pub const DO_PATROL_SPAWNING: usize = 37;
    pub const DO_TRADER_SPAWNING: usize = 38;
    pub const WATER_SOURCE_CONVERSION: usize = 47;
    pub const LAVA_SOURCE_CONVERSION: usize = 48;
    pub const DO_VINES_SPREAD: usize = 50;
    pub const TNT_EXPLODES: usize = 54;
    pub const LOCATOR_BAR: usize = 55;
}

#[derive(Debug, Clone)]
pub struct GameRules {
    values: [i32; 56],
}

impl Default for GameRules {
    fn default() -> Self {
        let mut values = [0i32; 56];
        for (i, r) in RULES.iter().enumerate() {
            values[i] = r.2;
        }
        Self { values }
    }
}

impl GameRules {
    #[inline]
    pub fn get_bool(&self, idx: usize) -> bool {
        self.values[idx] != 0
    }

    #[inline]
    pub fn get_int(&self, idx: usize) -> i32 {
        self.values[idx]
    }

    pub fn index_of(name: &str) -> Option<usize> {
        RULES.iter().position(|r| r.0 == name)
    }

    /// Vanilla `Value.toString()`.
    pub fn display(&self, idx: usize) -> String {
        match RULES[idx].1 {
            RuleKind::Bool => (self.values[idx] != 0).to_string(),
            RuleKind::Int => self.values[idx].to_string(),
        }
    }

    /// Parse and set from command text. Bool accepts only `true`/`false` (Brigadier `bool`).
    pub fn set_from_str(&mut self, idx: usize, raw: &str) -> Result<(), ()> {
        match RULES[idx].1 {
            RuleKind::Bool => match raw {
                "true" => self.values[idx] = 1,
                "false" => self.values[idx] = 0,
                _ => return Err(()),
            },
            RuleKind::Int => self.values[idx] = raw.parse::<i32>().map_err(|_| ())?,
        }
        Ok(())
    }

    /// Non-default rules as `(name, value)` for persistence.
    pub fn non_default(&self) -> Vec<(String, i32)> {
        RULES
            .iter()
            .enumerate()
            .filter(|(i, r)| self.values[*i] != r.2)
            .map(|(i, r)| (r.0.to_string(), self.values[i]))
            .collect()
    }

    pub fn apply_saved(&mut self, saved: &[(String, i32)]) {
        for (n, v) in saved {
            if let Some(i) = Self::index_of(n) {
                self.values[i] = *v;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_indices_match_names() {
        use rule::*;
        let checks = [
            (DO_FIRE_TICK, "doFireTick"),
            (MOB_GRIEFING, "mobGriefing"),
            (KEEP_INVENTORY, "keepInventory"),
            (DO_MOB_SPAWNING, "doMobSpawning"),
            (DO_MOB_LOOT, "doMobLoot"),
            (DO_TILE_DROPS, "doTileDrops"),
            (DO_ENTITY_DROPS, "doEntityDrops"),
            (NATURAL_REGENERATION, "naturalRegeneration"),
            (DO_DAYLIGHT_CYCLE, "doDaylightCycle"),
            (SHOW_DEATH_MESSAGES, "showDeathMessages"),
            (RANDOM_TICK_SPEED, "randomTickSpeed"),
            (SEND_COMMAND_FEEDBACK, "sendCommandFeedback"),
            (MAX_COMMAND_CHAIN_LENGTH, "maxCommandChainLength"),
            (COMMAND_BLOCK_OUTPUT, "commandBlockOutput"),
            (DO_WEATHER_CYCLE, "doWeatherCycle"),
            (DO_INSOMNIA, "doInsomnia"),
            (DISABLE_RAIDS, "disableRaids"),
            (DO_IMMEDIATE_RESPAWN, "doImmediateRespawn"),
            (PLAYERS_NETHER_PORTAL_DEFAULT_DELAY, "playersNetherPortalDefaultDelay"),
            (PLAYERS_NETHER_PORTAL_CREATIVE_DELAY, "playersNetherPortalCreativeDelay"),
            (SNOW_ACCUMULATION_HEIGHT, "snowAccumulationHeight"),
            (DROWNING_DAMAGE, "drowningDamage"),
            (FALL_DAMAGE, "fallDamage"),
            (FIRE_DAMAGE, "fireDamage"),
            (FREEZE_DAMAGE, "freezeDamage"),
            (DO_PATROL_SPAWNING, "doPatrolSpawning"),
            (DO_TRADER_SPAWNING, "doTraderSpawning"),
            (WATER_SOURCE_CONVERSION, "waterSourceConversion"),
            (LAVA_SOURCE_CONVERSION, "lavaSourceConversion"),
            (TNT_EXPLODES, "tntExplodes"),
        ];
        for (i, n) in checks {
            assert_eq!(RULES[i].0, n);
        }
    }
}
