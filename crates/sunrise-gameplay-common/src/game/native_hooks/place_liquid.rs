use super::*;

/// `LiquidBlockContainer.canPlaceLiquid`'s part answer for `state` at `pos`, asked through the
/// read-only level view the live level and a handle query both answer from. None where no part
/// listens to the state.
pub(in crate::game) fn part_can_place_liquid(
    level: &dyn super::super::mod_api_host::SidedLevel,
    world: &sunrise_level::world::World,
    api_level: Option<mod_api::LevelRef>,
    pos: BlockPos,
    state: BlockStateId,
    fluid: sunrise_world::fluid::FluidKind,
    user: sunrise_world::level::LiquidUser,
) -> Option<bool> {
    if !super::super::api_values::block_state::block_listens(mod_api::HookId::CanPlaceLiquid, state)
    {
        return None;
    }
    let fluid = crate::game::native_world_read_common::api_fluid_state(
        sunrise_world::fluid::FluidState::new(fluid, 8, false),
    )?
    .fluid;
    let user = api_level.zip(user.entity_id).and_then(|(level, id)| {
        Some(mod_api::LivingRef::new(mod_api::EntityRef::new(
            level.epoch(),
            mod_api::EntityId::new(id)?,
            mod_api::Incarnation::ENTITY,
        )))
    });
    let mut answer = None;
    LevelView::new(level, world).native_can_place_liquid(pos, state, fluid, user, &mut answer);
    answer
}

impl LevelView<'_> {
    /// `LiquidBlockContainer.canPlaceLiquid` for the block at `pos`, asked of its parts.
    pub(in crate::game) fn native_can_place_liquid(
        &self,
        pos: BlockPos,
        state: BlockStateId,
        fluid: mod_api::FluidKey,
        user: Option<mod_api::LivingRef>,
        answer: &mut Option<bool>,
    ) {
        self.fire_can_place_liquid(pos, state, fluid, user, answer);
    }
}

impl GameLevel<'_> {
    pub(in crate::game) fn native_place_liquid(
        &mut self,
        ticks: &mut Ticks,
        pos: BlockPos,
        state: BlockStateId,
        fluid: mod_api::FluidState,
        answer: &mut Option<bool>,
    ) {
        self.fire_place_liquid(ticks, pos, state, fluid, answer);
    }
}
