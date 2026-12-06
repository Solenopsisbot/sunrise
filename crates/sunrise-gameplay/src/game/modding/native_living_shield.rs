//! Blocking-item preview (`BlocksAttacks.resolveBlockedDamage`) and wear (`hurtBlockingItem`) for `LivingRef`.
use super::{Dim, commands::Target};
use crate::game::ServerGame;
use mod_api::{BlockedHit, EntityRef, LivingRef};

impl ServerGame<'_> {
    /// Whether `target` in the current level is an `AbstractArrow` with signed pierce level > 0.
    pub(in crate::game::server_side) fn direct_target_pierces(&self, target: Target) -> bool {
        let Target::Projectile(id) = target else {
            return false;
        };
        Self::projectile_list_pierces(&self.common.entities.projectiles, id)
    }

    fn projectile_list_pierces(
        projectiles: &[sunrise_sim::projectiles::Projectile],
        id: u32,
    ) -> bool {
        projectiles
            .iter()
            .find(|p| p.core.id == id)
            .and_then(|p| p.arrow.as_ref())
            .is_some_and(|a| (a.pierce as i8) > 0)
    }

    fn direct_entity_pierces_in(&self, direct: EntityRef, victim_dim: Dim) -> bool {
        let Ok((Target::Projectile(id), _)) =
            self.resolve_server_entity_in(direct, victim_dim.key())
        else {
            return false;
        };
        if victim_dim == self.common.dim {
            Self::projectile_list_pierces(&self.common.entities.projectiles, id)
        } else {
            self.server
                .levels
                .0
                .parked
                .get(&victim_dim)
                .is_some_and(|parked| {
                    Self::projectile_list_pierces(&parked.entities.projectiles, id)
                })
        }
    }

    /// Authoritative yaw matching live blocking (`self.common.yaw` for players, `head_yaw` for mobs).
    fn blocking_yaw(&self, target: Target) -> Option<f32> {
        match target {
            Target::Player => Some(self.common.yaw),
            Target::Guest(conn) => Some(self.command_guest(conn)?.yaw),
            Target::Mob(id) => Some(
                self.common
                    .entities
                    .mobs
                    .iter()
                    .find(|m| m.core.id == id)?
                    .head_yaw,
            ),
            _ => None,
        }
    }

    /// `LivingEntity.applyItemBlocking` + `BlocksAttacks.resolveBlockedDamage` without mutating state.
    pub(in crate::game) fn living_resolve_blocked_damage(
        &self,
        living: LivingRef,
        damage_type: &str,
        damage: f32,
        direct: Option<EntityRef>,
        from: Option<[f64; 3]>,
    ) -> Option<BlockedHit> {
        if !self.common.is_logical_server() || !damage.is_finite() || damage <= 0.0 {
            return None;
        }
        let target = self.native_living_target(living)?;
        let victim_dim = self.target_level(target);
        // `applyItemBlocking` skips wear when the direct entity is a piercing `AbstractArrow`.
        if direct.is_some_and(|direct| self.direct_entity_pierces_in(direct, victim_dim)) {
            return None;
        }
        let yaw = self.blocking_yaw(target)?;
        let [x, y, z] = self.entity_position(living.entity())?;
        let is_player = matches!(target, Target::Player | Target::Guest(_));
        self.with_blocking_item(living, |component, _| {
            let (blocked, item_damage) = self.resolve_blocking_component(
                component,
                damage_type,
                damage,
                sunrise_core::geometry::Vec3::new(x, y, z),
                yaw,
                from,
                false,
            )?;
            Some(BlockedHit {
                blocked,
                damage: damage - blocked,
                // Vanilla `BlocksAttacks.hurtBlockingItem` only wears a `Player`'s item.
                shield_damage: if is_player { item_damage } else { 0 },
            })
        })?
    }

    /// `BlocksAttacks.hurtBlockingItem`: player-only `ITEM_USED` stat and positive durability wear.
    pub(in crate::game) fn living_hurt_blocking_item(
        &mut self,
        living: LivingRef,
        blocked: f32,
        shield_damage: i32,
    ) -> bool {
        if !self.common.is_logical_server() {
            return false;
        }
        let Some(target) = self.native_living_target(living) else {
            return false;
        };
        match target {
            // Resolve the raised stack inside `for_player` so a level-open hook cannot be bypassed.
            Target::Player | Target::Guest(_) => self
                .for_player(target, |game| {
                    let Some((slot, ticks)) = game.common.using else {
                        return false;
                    };
                    let item_damage = {
                        let Some(stack) = game.common.stack_in(slot) else {
                            return false;
                        };
                        let Some(component) = game.raised_blocking_component(stack, ticks) else {
                            return false;
                        };
                        if shield_damage < 0 {
                            game.item_damage_function(&component).apply(blocked)
                        } else {
                            shield_damage
                        }
                    };
                    let Some(stack) = game.common.stack_in(slot).cloned() else {
                        return false;
                    };
                    game.hurt_blocking_item(slot, &stack, item_damage);
                    true
                })
                .unwrap_or(false),
            // Vanilla `BlocksAttacks.hurtBlockingItem` is a no-op outside `entity instanceof Player`.
            _ => false,
        }
    }
}

use sunrise_gameplay_common::game::commands_common::CommandsCommonGameExt2 as _;

use sunrise_gameplay_common::game::held_items::HeldItemsGameExt1 as _;

use sunrise_gameplay_common::game::native_living_blocking::NativeLivingBlockingGameExt1 as _;

use sunrise_gameplay_common::game::native_entity_refs_common::{
    NativeEntityRefsCommonGameExt1 as _, NativeEntityRefsCommonGameExt5 as _,
};
