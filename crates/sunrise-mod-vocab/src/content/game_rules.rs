//! Vanilla's game rules: every rule 26.3 registers without experimental features, with the
//! category it is listed under, its kind, its default and the range `/gamerule` accepts. The
//! engine's rule registry builds from this table and the test host seeds its rules from it, so
//! both answer a default world's values.
use crate::GameRuleValue;

// no wire: a static table of vanilla rule metadata, not a mod boundary payload.
/// One vanilla game rule, as 26.3's `GameRules` registers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VanillaGameRule {
    /// Its `minecraft:` id (`minecraft:keep_inventory`).
    pub id: &'static str,
    /// The `minecraft:` id of the category `/gamerule list` shows it under
    /// (`minecraft:player`).
    pub category: &'static str,
    /// Its value in a new world.
    pub default: GameRuleValue,
    /// The smallest value it accepts; a boolean rule keeps vanilla's `0..=0`.
    pub min: i32,
    /// The largest value it accepts.
    pub max: i32,
}

impl VanillaGameRule {
    /// Whether `rule` names this rule: its `minecraft:` id or the bare form without the
    /// namespace.
    #[cfg(any(test, feature = "testing"))]
    pub fn matches(&self, rule: &str) -> bool {
        self.id == rule || (!rule.contains(':') && self.id.strip_prefix("minecraft:") == Some(rule))
    }
}

const fn b(id: &'static str, category: &'static str, default: bool) -> VanillaGameRule {
    VanillaGameRule {
        id,
        category,
        default: GameRuleValue::Bool(default),
        min: 0,
        max: 0,
    }
}

const fn i(
    id: &'static str,
    category: &'static str,
    default: i32,
    min: i32,
    max: i32,
) -> VanillaGameRule {
    VanillaGameRule {
        id,
        category,
        default: GameRuleValue::Int(default),
        min,
        max,
    }
}

/// Every rule available without experimental features, in `GameRules` registration order.
pub const VANILLA_GAME_RULES: &[VanillaGameRule] = &[
    b("minecraft:advance_time", "minecraft:updates", true),
    b("minecraft:advance_weather", "minecraft:updates", true),
    b(
        "minecraft:allow_entering_nether_using_portals",
        "minecraft:misc",
        true,
    ),
    b("minecraft:block_drops", "minecraft:drops", true),
    b(
        "minecraft:block_explosion_drop_decay",
        "minecraft:drops",
        true,
    ),
    b("minecraft:command_blocks_work", "minecraft:misc", true),
    b("minecraft:command_block_output", "minecraft:chat", true),
    b("minecraft:drowning_damage", "minecraft:player", true),
    b("minecraft:elytra_movement_check", "minecraft:player", true),
    b(
        "minecraft:ender_pearls_vanish_on_death",
        "minecraft:player",
        true,
    ),
    b("minecraft:entity_drops", "minecraft:drops", true),
    b("minecraft:fall_damage", "minecraft:player", true),
    b("minecraft:fire_damage", "minecraft:player", true),
    i(
        "minecraft:fire_spread_radius_around_player",
        "minecraft:updates",
        128,
        -1,
        i32::MAX,
    ),
    b("minecraft:forgive_dead_players", "minecraft:mobs", true),
    b("minecraft:freeze_damage", "minecraft:player", true),
    b("minecraft:global_sound_events", "minecraft:misc", true),
    b("minecraft:immediate_respawn", "minecraft:player", false),
    b("minecraft:keep_inventory", "minecraft:player", false),
    b(
        "minecraft:lava_source_conversion",
        "minecraft:updates",
        false,
    ),
    b("minecraft:limited_crafting", "minecraft:player", false),
    b("minecraft:locator_bar", "minecraft:player", true),
    b("minecraft:log_admin_commands", "minecraft:chat", true),
    i(
        "minecraft:max_block_modifications",
        "minecraft:misc",
        32768,
        1,
        i32::MAX,
    ),
    i(
        "minecraft:max_command_forks",
        "minecraft:misc",
        65536,
        0,
        i32::MAX,
    ),
    i(
        "minecraft:max_command_sequence_length",
        "minecraft:misc",
        65536,
        0,
        i32::MAX,
    ),
    i(
        "minecraft:max_entity_cramming",
        "minecraft:mobs",
        24,
        0,
        i32::MAX,
    ),
    i(
        "minecraft:max_snow_accumulation_height",
        "minecraft:updates",
        1,
        0,
        8,
    ),
    b("minecraft:mob_drops", "minecraft:drops", true),
    b(
        "minecraft:mob_explosion_drop_decay",
        "minecraft:drops",
        true,
    ),
    b("minecraft:mob_griefing", "minecraft:mobs", true),
    b(
        "minecraft:natural_health_regeneration",
        "minecraft:player",
        true,
    ),
    b("minecraft:player_movement_check", "minecraft:player", true),
    i(
        "minecraft:players_nether_portal_creative_delay",
        "minecraft:player",
        0,
        0,
        i32::MAX,
    ),
    i(
        "minecraft:players_nether_portal_default_delay",
        "minecraft:player",
        80,
        0,
        i32::MAX,
    ),
    i(
        "minecraft:players_sleeping_percentage",
        "minecraft:player",
        100,
        0,
        i32::MAX,
    ),
    b(
        "minecraft:projectiles_can_break_blocks",
        "minecraft:drops",
        true,
    ),
    b("minecraft:pvp", "minecraft:player", true),
    b("minecraft:raids", "minecraft:mobs", true),
    i(
        "minecraft:random_tick_speed",
        "minecraft:updates",
        3,
        0,
        i32::MAX,
    ),
    b("minecraft:reduced_debug_info", "minecraft:misc", false),
    i(
        "minecraft:respawn_radius",
        "minecraft:player",
        10,
        0,
        i32::MAX,
    ),
    b("minecraft:send_command_feedback", "minecraft:chat", true),
    b(
        "minecraft:show_advancement_messages",
        "minecraft:chat",
        true,
    ),
    b("minecraft:show_death_messages", "minecraft:chat", true),
    b("minecraft:spawner_blocks_work", "minecraft:misc", true),
    b("minecraft:spawn_mobs", "minecraft:spawning", true),
    b("minecraft:spawn_monsters", "minecraft:spawning", true),
    b("minecraft:spawn_patrols", "minecraft:spawning", true),
    b("minecraft:spawn_phantoms", "minecraft:spawning", true),
    b(
        "minecraft:spawn_wandering_traders",
        "minecraft:spawning",
        true,
    ),
    b("minecraft:spawn_wardens", "minecraft:spawning", true),
    b(
        "minecraft:spectators_generate_chunks",
        "minecraft:player",
        true,
    ),
    b("minecraft:spread_vines", "minecraft:updates", true),
    b("minecraft:tnt_explodes", "minecraft:misc", true),
    b(
        "minecraft:tnt_explosion_drop_decay",
        "minecraft:drops",
        false,
    ),
    b("minecraft:universal_anger", "minecraft:mobs", false),
    b(
        "minecraft:water_source_conversion",
        "minecraft:updates",
        true,
    ),
];

/// `GameRules.MAX_MINECART_SPEED` (26.3), available with minecart improvements.
pub const MAX_MINECART_SPEED: VanillaGameRule =
    i("minecraft:max_minecart_speed", "minecraft:misc", 8, 1, 1000);

/// The feature that makes [`MAX_MINECART_SPEED`] available.
pub const MINECART_IMPROVEMENTS: &str = "minecraft:minecart_improvements";

/// The rule `rule` names (`minecraft:keep_inventory` or `keep_inventory`), if vanilla
/// registers it: the one rule set `level_game_rule` answers without a mod's declaration.
#[cfg(any(test, feature = "testing"))]
pub fn vanilla_rule(rule: &str) -> Option<&'static VanillaGameRule> {
    VANILLA_GAME_RULES.iter().find(|known| known.matches(rule))
}
