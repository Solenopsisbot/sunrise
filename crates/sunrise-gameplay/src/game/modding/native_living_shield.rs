//! The item a living entity raises, for native mods before a hit lands: what
//! `BlocksAttacks.resolveBlockedDamage` would stop of it and what `hurtBlockingItem` wears,
//! through a `LivingRef` (`LivingEntity.applyItemBlocking`'s own resolution, so a mod that
//! applies a hit by another path charges the same numbers the hit would).
use super::commands::Target;
use crate::game::ServerGame;
use mod_api::{BlockedHit, EntityRef, LivingRef};
use sunrise_gameplay_common::game::native_equipment_read::hand_slot;

impl ServerGame<'_> {
    /// `BlocksAttacks.resolveBlockedDamage` for a hit of `damage` of `damage_type` arriving
    /// from `from`, over the item the entity raises: the hit's own `applyItemBlocking`
    /// resolution, without the hurt, the durability or `living_shield_block`.
    pub(in crate::game) fn living_resolve_blocked_damage(
        &self,
        living: LivingRef,
        damage_type: &str,
        damage: f32,
        direct: Option<EntityRef>,
        from: Option<[f64; 3]>,
    ) -> Option<BlockedHit> {
        if !self.common.is_logical_server() {
            return None;
        }
        let entity = living.entity();
        // `applyItemBlocking`: a direct entity that is an arrow with piercing passes the item.
        let pierce = direct.is_some_and(|direct| {
            self.common.entities.projectiles.iter().any(|projectile| {
                projectile.core.id == direct.id()
                    && projectile.is_arrow()
                    && projectile
                        .arrow
                        .as_ref()
                        .is_some_and(|arrow| arrow.pierce > 0)
            })
        });
        self.with_blocking_item(living, |component, _| {
            let [x, y, z] = self.entity_position(entity)?;
            let yaw = self.entity_head_yaw(entity)?;
            let blocking = self.blocking_inputs(
                component,
                damage_type,
                sunrise_core::geometry::Vec3::new(x, y, z),
                yaw,
                from,
                pierce,
            );
            let blocked = blocking.blocked(damage);
            Some(BlockedHit {
                blocked,
                damage: damage - blocked,
                shield_damage: blocking.rules.item_damage.apply(blocked),
            })
        })?
    }

    /// `BlocksAttacks.hurtBlockingItem` for the item the entity raises: the use counts and the
    /// stack loses `shield_damage` durability, below 0 the item damage of what it stopped
    /// (`blocked`). This is the wear the hit itself runs, so a mod that applied a hit another
    /// way charges the item once.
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
        let Some((item_damage, hand)) = self.with_blocking_item(living, |component, hand| {
            let item_damage = if shield_damage < 0 {
                self.item_damage_function(component).apply(blocked)
            } else {
                shield_damage
            };
            (item_damage, hand)
        }) else {
            return false;
        };
        match target {
            // A player's own wear: the `ITEM_USED` award, the slot it used and a break that
            // ends the use, as the hit's `hurtBlockingItem` does.
            Target::Player | Target::Guest(_) => self
                .for_player(target, |game| {
                    let Some((slot, _)) = game.common.using else {
                        return false;
                    };
                    game.hurt_blocking_item(slot, item_damage);
                    true
                })
                .unwrap_or(false),
            // A mob, an armor stand, the dragon: the same equipment wear without a stat.
            _ => {
                self.living_hurt_and_break(living, hand_slot(hand), item_damage);
                true
            }
        }
    }
}

use sunrise_gameplay_common::game::held_items::HeldItemsGameExt1 as _;

use sunrise_gameplay_common::game::native_living_blocking::NativeLivingBlockingGameExt1 as _;

use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;
