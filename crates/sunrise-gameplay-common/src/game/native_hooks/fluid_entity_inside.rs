use super::*;

pub(in crate::game) struct FluidInsideLevel<'a>(pub(in crate::game) mod_api::LevelRandomSide<'a>);

impl FluidInsideLevel<'_> {
    pub(in crate::game) fn level_random_side(&mut self) -> mod_api::LevelRandomSide<'_> {
        match &mut self.0 {
            mod_api::LevelRandomSide::Server(level) => mod_api::LevelRandomSide::Server(*level),
            mod_api::LevelRandomSide::Client(level) => mod_api::LevelRandomSide::Client(*level),
        }
    }

    /// Tell a mod fluid's parts that an entity is inside it, mid-sweep into the same `InsideEffects` collector as the cell's block parts.
    pub(in crate::game) fn native_fluid_entity_inside(
        &mut self,
        call: super::fire::FluidEntityInsideCall<'_>,
    ) {
        self.fire_fluid_entity_inside(call);
    }
}
