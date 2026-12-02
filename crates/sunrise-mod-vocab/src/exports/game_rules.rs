//! Exports of `crate::content::game_rules` items.
mod __private {
    // hidden: vanilla rule metadata, read by the engine's rule registry and the test host
    pub use crate::content::game_rules::{
        MAX_MINECART_SPEED, MINECART_IMPROVEMENTS, VANILLA_GAME_RULES, VanillaGameRule,
    };
}
