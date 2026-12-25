//! Blocking-item preview (`BlocksAttacks.resolveBlockedDamage`) and wear (`hurtBlockingItem`) for `LivingRef`.
use super::{
    ServerTurn,
    commands::{Target, entity_key_of},
};
use crate::game::ServerGame;
use mod_api::{BlockedHit, EntityRef, LivingRef};
use sunrise_gameplay_common::game::{irrevocable_gate::SharedResources, transactions::LevelKey};

impl ServerGame<'_> {
    pub(in crate::game::server_side) fn direct_target_pierces(
        &self,
        lp: &ServerTurn,
        target: Target,
    ) -> bool {
        let (Target::Projectile(id) | Target::Trident(id)) = target else {
            return false;
        };
        entity_key_of(&lp.common.lv.store, id)
            .is_some_and(|key| Self::resident_pierces(&lp.common.lv, key))
    }

    fn resident_pierces(
        level: &sunrise_gameplay_common::game::CommonLevel,
        key: sunrise_sim::store::key::EntityKey,
    ) -> bool {
        // Arrows keep their live pierce byte on the shot. Thrown tridents
        // carry the inherited AbstractArrow data on their store body.
        if let Some(shot) = level.bodies.projectiles.get(key) {
            return Self::pierces(shot);
        }
        level
            .store
            .body(key)
            .and_then(|body| body.trident_body())
            .is_some_and(|t| t.pierce_level() > 0)
    }

    pub(in crate::game::server_side) fn pierces(p: &sunrise_sim::projectiles::Projectile) -> bool {
        p.arrow.as_ref().is_some_and(|a| (a.pierce as i8) > 0)
    }

    fn direct_entity_pierces(&self, lp: &ServerTurn, direct: EntityRef, victim: Target) -> bool {
        let dim = self.target_level(lp, victim);
        let Ok((Target::Projectile(_) | Target::Trident(_), Some(resident))) =
            self.resolve_server_entity_in(lp, direct, dim.key())
        else {
            return false;
        };
        let Some(key) = resident.occupant.entity_key() else {
            return false;
        };
        if resident.level == lp.common.lv.store.instance() {
            Self::resident_pierces(&lp.common.lv, key)
        } else {
            self.server
                .levels
                .0
                .parked_level_by_instance(resident.level)
                .is_some_and(|(level, _)| Self::resident_pierces(level, key))
        }
    }

    /// `LivingEntity.applyItemBlocking` + `BlocksAttacks.resolveBlockedDamage` without mutating state.
    pub fn living_resolve_blocked_damage(
        &self,
        lp: &ServerTurn,
        living: LivingRef,
        damage_type: &str,
        damage: f32,
        direct: Option<EntityRef>,
        from: Option<[f64; 3]>,
    ) -> Option<BlockedHit> {
        if !self.common.is_logical_server() || !damage.is_finite() || damage <= 0.0 {
            return None;
        }
        let (target, resident) = self.native_entity_target_with_location(lp, living.entity())?;
        // `applyItemBlocking` skips wear when the direct entity is a piercing `AbstractArrow`.
        if direct.is_some_and(|direct| self.direct_entity_pierces(lp, direct, target)) {
            return None;
        }
        let yaw = match target {
            Target::Player => lp.common.pl.yaw,
            Target::Guest(conn) => self.command_guest_read(lp, conn)?.body.yaw,
            Target::Mob(_) => {
                lp.common
                    .lv
                    .bodies
                    .mobs
                    .get(resident?.occupant.entity_key()?)?
                    .head_yaw
            }
            _ => return None,
        };
        let [x, y, z] = self.entity_position(lp, living.entity())?;
        let is_player = matches!(target, Target::Player | Target::Guest(_));
        self.with_blocking_item(lp, living, |component, _| {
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
    pub fn living_hurt_blocking_item(
        &mut self,
        lp: &mut ServerTurn,
        living: LivingRef,
        blocked: f32,
        shield_damage: i32,
    ) -> bool {
        if !self.common.is_logical_server()
            || self.common.transactions.has_open_frames()
            || self
                .admit_irrevocable_strict(
                    lp,
                    Some(LevelKey::of(&lp.common.lv)),
                    SharedResources::NONE,
                )
                .is_err()
        {
            return false;
        }
        let Some(target) = self.native_living_target(lp, living) else {
            return false;
        };
        match target {
            // Resolve the raised stack inside `for_player` so a level-open hook cannot be bypassed.
            Target::Player | Target::Guest(_) => self
                .for_player(lp, target, |game, lp| {
                    let Some((slot, ticks)) = lp.common.pl.using else {
                        return false;
                    };
                    let item_damage = {
                        let Some(stack) = game.common.stack_in(&lp.common, slot) else {
                            return false;
                        };
                        let Some(component) = game.raised_blocking_component(lp, stack, ticks)
                        else {
                            return false;
                        };
                        if shield_damage < 0 {
                            game.item_damage_function(&component).apply(blocked)
                        } else {
                            shield_damage
                        }
                    };
                    let Some(stack) = game.common.stack_in(&lp.common, slot).cloned() else {
                        return false;
                    };
                    game.hurt_blocking_item(lp, slot, &stack, item_damage);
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
