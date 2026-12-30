//! A mob's position writes inside its tick that are not its walk: `Entity.teleportTo`
//! (`snapTo`: an enderman's, a pet's to its owner, a cat's morning gift, a shulker's, a dismount)
//! and `setPos` (a villager laid in its bed or standing up from it, a size change's nudge). Each
//! is one position update of its own (`setPosRaw`, then `EntityInLevelCallback.onMove`), which
//! `entity_entering_section` tells, so a mob that teleports twice and then walks has made three.
//! Mob code moves the mob with [`snap_to`] or [`set_pos`]; each write is captured by the
//! thread-local section-write collector while the game ticks mobs with the hook listened to.

use super::super::Mob;
use crate::store::base::EntityBase;
use crate::store::entity_store::SyncBits;
use sunrise_core::geometry::Vec3;

/// `snapTo`: the position and the old position (`xo`) move together, and the motion stays.
pub fn snap_to(m: &mut Mob, base: &mut EntityBase, at: Vec3) -> SyncBits {
    snap_to_with(m, base, at, None)
}

/// `snapTo` with a live section observer supplied by the owning mob tick.
pub fn snap_to_with(
    m: &mut Mob,
    base: &mut EntityBase,
    at: Vec3,
    observer: Option<super::section_writes::Observer>,
) -> SyncBits {
    m.previous = at;
    set_pos_with(m, base, at, observer)
}

/// `Entity.snapTo(x, y, z, yRot, xRot)` with a live section observer: moves
/// the position and old position (`xo/yo/zo`) together through [`snap_to_with`],
/// sets `yRot` directly (`Entity.setYRot`) and `xRot` to `(pitch % 360.0).clamp(-90.0, 90.0)`
/// (`Entity.setXRot`), and updates `yRotO`/`xRotO` (`previous_yaw`/`previous_head_pitch`)
/// while preserving live `body_yaw`/`head_yaw` and their previous values.
pub fn snap_to_rot_with(
    m: &mut Mob,
    base: &mut EntityBase,
    at: Vec3,
    yaw: f32,
    pitch: f32,
    observer: Option<super::section_writes::Observer>,
) -> SyncBits {
    let sync = snap_to_with(m, base, at, observer);
    let pitch = (pitch % 360.0).clamp(-90.0, 90.0);
    base.yaw = yaw;
    base.pitch = pitch;
    m.previous_yaw = yaw;
    m.previous_head_pitch = pitch;
    sync | SyncBits::NEEDS
}

/// `Entity.clearMovementThisTick`: what a teleport leaves a mob and a dimension change (a new entity) starts it with.
pub fn forget_moves(m: &mut Mob) {
    m.moves.clear();
}

/// A teleport's move: `snapTo`, then `clearMovementThisTick`.
pub fn teleport_set_position(m: &mut Mob, base: &mut EntityBase, at: Vec3) -> SyncBits {
    forget_moves(m);
    snap_to(m, base, at)
}

/// `setPos`: the position moves, the old position (`xo`) stays.
pub fn set_pos(m: &mut Mob, base: &mut EntityBase, at: Vec3) -> SyncBits {
    set_pos_with(m, base, at, None)
}

/// `setPos` with a live section observer supplied by the owning mob tick.
pub fn set_pos_with(
    m: &mut Mob,
    base: &mut EntityBase,
    at: Vec3,
    observer: Option<super::section_writes::Observer>,
) -> SyncBits {
    let from = base.position();
    let sync = if m.species() == super::super::Species::Shulker {
        let peek = m.extra.counter;
        super::super::shulker::set_pos(m, base, at);
        if m.extra.counter != peek {
            SyncBits::NEEDS
        } else {
            SyncBits::EMPTY
        }
    } else {
        super::super::set_base_position(base, at);
        SyncBits::EMPTY
    };
    let at = base.position();
    if let Some(emission) = &mut m.movement_emission {
        // Exclude only this write's displacement. A walk earlier in this
        // tick still contributes its distance and landing state.
        emission.last = [
            at.x - (from.x - emission.last[0]),
            at.y - (from.y - emission.last[1]),
            at.z - (from.z - emission.last[2]),
        ];
    }
    super::section_writes::record_with(base.id.get(), base.key(), from, at, observer);
    sync
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mobs::TestMob;

    #[test]
    fn snap_to_rot_matches_vanilla_entity_snap_to() {
        let mut t = TestMob::new(
            7,
            crate::mobs::sensor_scan_tests::kind(),
            Vec3::new(1.0, 64.0, 2.0),
            15.0,
        );
        t.mob.body_yaw = 33.0;
        t.mob.head_yaw = 44.0;
        t.mob.previous_body_yaw = 11.0;
        t.mob.previous_head_yaw = 22.0;

        let target = Vec3::new(10.5, 70.0, -3.25);
        let sync = snap_to_rot_with(&mut t.mob, &mut t.base, target, 450.0, 370.0, None);

        assert!(sync.contains(SyncBits::NEEDS));
        assert_eq!(t.base.position(), target);
        assert_eq!(t.mob.previous, target);
        // Vanilla Entity.setYRot keeps 450.0 as 450.0; setXRot does (370.0 % 360.0).clamp(-90, 90) == 10.0.
        assert_eq!(t.base.yaw, 450.0);
        assert_eq!(t.mob.previous_yaw, 450.0);
        assert_eq!(t.base.pitch, 10.0);
        assert_eq!(t.mob.previous_head_pitch, 10.0);
        // Live body/head yaw and their previous values are preserved untouched.
        assert_eq!(t.mob.body_yaw, 33.0);
        assert_eq!(t.mob.head_yaw, 44.0);
        assert_eq!(t.mob.previous_body_yaw, 11.0);
        assert_eq!(t.mob.previous_head_yaw, 22.0);

        // Pitch clamping after modulo: 120 -> 90, -370 -> -10.
        snap_to_rot_with(&mut t.mob, &mut t.base, target, -90.0, 120.0, None);
        assert_eq!(t.base.yaw, -90.0);
        assert_eq!(t.base.pitch, 90.0);
        snap_to_rot_with(&mut t.mob, &mut t.base, target, 0.0, -370.0, None);
        assert_eq!(t.base.pitch, -10.0);
    }
}
