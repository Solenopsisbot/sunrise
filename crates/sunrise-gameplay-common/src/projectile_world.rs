//! What a flying projectile asks of the world (`ProjectileWorld` for `ProjWorld`): block
//! contacts, collisions, fluids and the world border.
use sunrise_core::{
    geometry::{Aabb, Vec3, traverse_blocks},
    position::BlockPos,
};
use sunrise_game_data::who::Who;
use sunrise_level::collisions::SceneCollisions;
use sunrise_sim::{
    mobs::MobWorld,
    projectiles::{ProjectileWorld, clip_including_border},
};
use sunrise_world::entity_obstruction::EntityIdentity;

pub struct ProjWorld<'a, 'w> {
    pub w: &'a MobWorld<'w>,
    pub targets: &'a [(Who, Aabb)],
    /// The world border's [minX, minZ, maxX, maxZ], which stops the ray as a
    /// block would (`clipIncludingBorder`); None: no border.
    pub border: Option<[f64; 4]>,
    /// The projectile whose path this is (`ClipContext` holds the entity it clips for).
    pub projectile: EntityIdentity,
}

/// Clips a projectile's flight segment against block collision shapes (and optional world border) using `CollisionContext::projectile`.
pub fn clip_projectile_blocks(
    world: &sunrise_level::world::World,
    facts: &sunrise_items::blocks::BlockFacts,
    collision: &sunrise_world::block_collision::BlockCollisionRegistry<'_>,
    projectile: EntityIdentity,
    from: Vec3,
    to: Vec3,
    border: Option<[f64; 4]>,
) -> Option<(Vec3, [i32; 3], [i32; 3])> {
    let mut scene = SceneCollisions {
        world,
        binding: collision,
        subject: None,
    };
    let context =
        sunrise_world::collision_context::CollisionContext::projectile(projectile, from.y);
    let r = traverse_blocks(from, to, usize::MAX, |p: BlockPos| {
        let state = world.block(p.x, p.y, p.z);
        if facts.is_air(state) {
            return None;
        }
        // ClipContext hands CollisionContext.of(projectile): scaffolding is open for a projectile below it.
        let shape = collision
            .collision_shape_with_context(&mut scene, state, p, &context)
            .ok()?;
        shape.clip(from, to, p)
    });
    let hit = r.ok().flatten().map(|hit| {
        (
            hit.location,
            [hit.block.x, hit.block.y, hit.block.z],
            hit.direction.normal(),
        )
    });
    match border {
        Some(bounds) => clip_including_border(hit, from, to, bounds),
        None => hit,
    }
}

impl ProjectileWorld for ProjWorld<'_, '_> {
    #[inline]
    fn below_world_y(&self) -> f64 {
        self.w.world.below_world_y()
    }
    #[inline]
    fn clip(&self, from: Vec3, to: Vec3) -> Option<(Vec3, [i32; 3], [i32; 3])> {
        clip_projectile_blocks(
            self.w.world,
            self.w.facts,
            self.w.collision,
            self.projectile,
            from,
            to,
            self.border,
        )
    }
    /// Entity.updateFluidInteraction over the projectile's box, not the
    /// block at its feet (#3072).
    #[inline]
    fn in_water(&self, bounds: Aabb) -> bool {
        self.w.fluids(bounds, bounds.max_position().y).in_water
    }
    #[inline]
    fn in_lava_box(&self, bounds: Aabb) -> bool {
        self.w.fluids(bounds, bounds.max_position().y).in_lava
    }
    #[inline]
    fn pushed_by_currents(&self, bounds: Aabb, velocity: Vec3) -> Vec3 {
        self.w.pushed_by_currents(bounds, velocity)
    }
    #[inline]
    fn targets(&self) -> &[(Who, Aabb)] {
        self.targets
    }
    #[inline]
    fn empty(&self, p: [i32; 3]) -> bool {
        self.w.facts.is_air(self.w.world.block(p[0], p[1], p[2]))
    }
    /// `WebBlock.entityInside` and `PowderSnowBlock.entityInside`.
    #[inline]
    fn stuck_speed(&self, p: [i32; 3]) -> Option<Vec3> {
        sunrise_sim::projectiles::stuck_speed_of(
            &self.w.facts.get(self.w.world.block(p[0], p[1], p[2])).name,
        )
    }
    #[inline]
    fn bubble_column(&self, p: [i32; 3]) -> Option<(bool, bool)> {
        sunrise_sim::motion::bubble_column_at(
            self.w.world,
            self.w.registry,
            self.w.facts,
            self.w.collision,
            BlockPos::new(p[0], p[1], p[2]),
        )
        .map(|c| (c.drag, c.surface))
    }
    #[inline]
    fn can_stand_on(&self, p: [i32; 3], entity_y: f64) -> bool {
        sunrise_level::collisions::projectile_can_stand_on(
            self.w.world,
            self.w.collision,
            BlockPos::new(p[0], p[1], p[2]),
            self.projectile,
            entity_y,
        )
    }
}
