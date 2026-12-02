use super::*;

/// The hook points. Each does nothing in Sunrise.
impl HitLevel<'_> {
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
