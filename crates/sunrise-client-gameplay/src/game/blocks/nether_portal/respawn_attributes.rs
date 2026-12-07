//! What a respawn's new player takes from the old one, and the server's attributes sent before its position.
use sunrise_protocol::packets::play::AttributeSnapshot;
use sunrise_world::attributes::Instance;

/// The respawn in progress (`Game::portals`).
#[derive(Default)]
pub(in crate::game) struct RespawnAttributes {
    /// A respawn packet came: whether it keeps the modifiers.
    pub(in crate::game) keep_modifiers: Option<bool>,
    pub(in crate::game) carried: Option<Carried>,
}

pub(in crate::game) struct Carried {
    pub(in crate::game) keep_modifiers: bool,
    /// A respawn dropped the modifiers, so the instances' ones are gone for good.
    pub(in crate::game) modifiers_lost: bool,
    /// The old player's instances: none after a login.
    pub(in crate::game) instances: Vec<(String, Instance)>,
    /// `UpdateAttributes` of the player's own entity that came before its new player.
    pub(in crate::game) early: Vec<Vec<AttributeSnapshot>>,
}
