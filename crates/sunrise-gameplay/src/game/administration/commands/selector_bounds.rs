//! The physical bounds already kept for selector targets. This is not a
//! rendered box or a new source of entity dimensions.
use super::Target;
use crate::game::server_side::commands_server::targets::with_server_entity_projection;
use sunrise_core::geometry::{Aabb, Vec3};
use sunrise_gameplay_common::game::entity::knot_bounds;

fn extents((lo, hi): ([f64; 3], [f64; 3])) -> Aabb {
    Aabb::new(
        Vec3::new(lo[0], lo[1], lo[2]),
        Vec3::new(hi[0], hi[1], hi[2]),
    )
}

/// `EntitySelectorParser.createAabb`, moved by the selector origin.
pub(in crate::game) fn selector_box(origin: [f64; 3], delta: [f64; 3]) -> Aabb {
    let lo = std::array::from_fn(|i| origin[i] + delta[i].min(0.0));
    let hi = std::array::from_fn(|i| origin[i] + (delta[i].max(0.0) + 1.0));
    extents((lo, hi))
}

impl crate::game::ServerGame<'_> {
    /// `Entity.getBoundingBox`: use each simulated kind's existing physical
    /// box, for the kinds with no projection the one their store row holds.
    pub(in crate::game) fn selector_target_bounds(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        target: Target,
    ) -> Option<Aabb> {
        let store = &lp.common.lv.store;
        let stored = |id| store.bounds(super::entity_key_of(store, id)?);
        match target {
            Target::Other(id)
            | Target::Fangs(id)
            | Target::Dragon(id)
            | Target::Spawner(id)
            | Target::Cloud(id) => stored(id),
            Target::Frame(_) | Target::Painting(_) | Target::Cushion(_) => {
                with_server_entity_projection(lp, self, target, |entity| {
                    entity.projected_raw_bounds()
                })
                .flatten()
                .map(extents)
            }
            Target::Knot(id) => self.natural_knot(lp, id).map(knot_bounds),
            other => {
                with_server_entity_projection(lp, self, other, |entity| entity.projected_bounds())
                    .flatten()
                    .or_else(|| stored(super::target_id(other)?))
            }
        }
    }
}
