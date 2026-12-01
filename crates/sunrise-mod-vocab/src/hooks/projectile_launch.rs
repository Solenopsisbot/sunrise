//! The `projectile_launch` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A shot or throw actually launched a projectile and it has joined the
    /// server level: a bow loosed its arrows, a crossbow fired its charged
    /// arrows or a firework, a player threw a snowball, egg, ender pearl,
    /// experience bottle, splash or lingering potion or wind charge, a player
    /// threw a trident, a dispenser fired, a mob shot an arrow, trident,
    /// snowball, fireball, skull, potion or another projectile, or a mod's
    /// thrown projectile was made. NeoForge has no such event: it reports a
    /// projectile only when it joins, through `EntityJoinLevelEvent`, with no
    /// shooter and no force, so this is Sunrise's own moment. `arrow_loose`
    /// remains the earlier bow and crossbow veto, before ammunition is spent
    /// and before any projectile exists.
    ///
    /// `shooter` is the entity the projectile was shot by: the player (the
    /// server's own player, or the LAN guest whose turn releases it), a mob, or
    /// `None` for a dispenser or another anonymous launch. Narrow it on the
    /// host with `ServerHost::living`, or read `entity_uuid` and ask
    /// `ServerHost::player`. `projectile` is the new projectile's handle: an
    /// arrow, a thrown item, a potion, a firework rocket a crossbow or
    /// dispenser fired or a trident a player threw, read as a `ProjectileRef`
    /// through `ServerHost::projectile`. `weapon` is the stack the shot came from: a
    /// bow, a crossbow, a trident or the thrown item, or `None` for a mob's
    /// shot that carried no weapon stack. The projectile is already in the
    /// level and its `entity_join_level` decision already accepted it: if a
    /// listener vetoed that join, this hook does not fire.
    ///
    /// `force` is the launch speed vanilla shot the projectile at: the value it
    /// passed to `Projectile.shoot` or `shootFromRotation`, before the shooter's
    /// own known movement is folded in. It is not the projectile's `velocity`
    /// afterwards, which also carries the shooter's movement. A bow's arrows
    /// carry `power * 3.0` (so a fully drawn bow's arrow is `3.0`), a crossbow
    /// `3.15` for an arrow and `1.6` for a firework rocket, a thrown trident
    /// `2.5`, a snowball, egg, ender pearl or wind charge `1.5`, a splash or
    /// lingering potion `0.5`, an experience bottle `0.7`, a dispensed
    /// projectile the dispenser's own power, and a mob or another AI launch the
    /// speed it aimed. Server-side.
    #[hook(
        target = "sunrise_gameplay::game::native_hooks::base::ServerGame<'_>::native_projectile_launch",
        dispatch = "flat",
        side = "server",
        contract = "listen",
        neoforge = "none (NeoForge has no such event; the projectile joins with EntityJoinLevelEvent, which names neither shooter nor force)"
    )]
    fn projectile_launch(
        shooter: Option<EntityRef>,
        projectile: EntityRef,
        weapon: Option<&ItemStack>,
        force: f32,
    );
}
