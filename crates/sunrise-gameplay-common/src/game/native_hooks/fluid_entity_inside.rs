use super::*;

pub(in crate::game) struct FluidInsideLevel<'a>(pub(in crate::game) mod_api::LevelRandomSide<'a>);

impl FluidInsideLevel<'_> {
    pub(in crate::game) fn level_random_side(&mut self) -> mod_api::LevelRandomSide<'_> {
        match &mut self.0 {
            mod_api::LevelRandomSide::Server(level) => mod_api::LevelRandomSide::Server(*level),
            mod_api::LevelRandomSide::Client(level) => mod_api::LevelRandomSide::Client(*level),
        }
    }

    /// `FluidState.entityInside` for a mod fluid: the entity's sweep reached the fluid's cell
    /// and the fluid has a part for it, told mid-sweep on the level host the sweep's hits use.
    /// The part queues effects and owned callbacks into the same collector as the cell's block
    /// parts, which flush at the end of the sweep via `InsideEffects::apply_and_clear`.
    pub(in crate::game) fn native_fluid_entity_inside(
        &mut self,
        call: super::fire::FluidEntityInsideCall<'_>,
    ) {
        self.fire_fluid_entity_inside(call);
    }
}
