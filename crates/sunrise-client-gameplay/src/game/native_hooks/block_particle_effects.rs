use sunrise_core::{geometry::Direction, position::BlockPos};
use sunrise_gameplay_common::game::api_values::block_state::block_listens;
use sunrise_gameplay_common::game::native_hooks::base::GameHooks as _;
use sunrise_world::registry::BlockStateId;

#[cfg(feature = "client")]
impl crate::game::ClientGame<'_> {
    pub(in crate::game) fn mod_add_hit_effects(
        &mut self,
        lp: &mut crate::game::ClientTurn,
        state: BlockStateId,
        pos: [i32; 3],
        face: Direction,
    ) -> Option<bool> {
        if !block_listens(mod_api::HookId::AddHitEffects, state) {
            return None;
        }
        let level = self.native_client_level()?;
        let mut cancel = false;
        self.lend_client_level_random(|game, random| {
            game.native_add_hit_effects(
                lp,
                super::fire::AddHitEffectsCall {
                    level,
                    state,
                    pos: BlockPos::new(pos[0], pos[1], pos[2]),
                    face,
                    random,
                    cancel: &mut cancel,
                },
            );
        });
        Some(cancel)
    }

    pub(in crate::game) fn mod_add_destroy_effects(
        &mut self,
        lp: &mut crate::game::ClientTurn,
        state: BlockStateId,
        pos: [i32; 3],
    ) -> Option<bool> {
        if !block_listens(mod_api::HookId::AddDestroyEffects, state) {
            return None;
        }
        let level = self.native_client_level()?;
        let mut cancel = false;
        self.lend_client_level_random(|game, random| {
            game.native_add_destroy_effects(
                lp,
                super::fire::AddDestroyEffectsCall {
                    level,
                    state,
                    pos: BlockPos::new(pos[0], pos[1], pos[2]),
                    random,
                    cancel: &mut cancel,
                },
            );
        });
        Some(cancel)
    }

    /// Ask `add_running_effects` before the invisible check; `Some(true)` suppresses vanilla's crumb.
    pub(in crate::game) fn mod_add_running_effects(
        &mut self,
        lp: &mut crate::game::ClientTurn,
        state: BlockStateId,
        pos: [i32; 3],
        entity: Option<mod_api::EntityRef>,
    ) -> Option<bool> {
        if self.client.sprint_hook_active {
            return None;
        }
        if !block_listens(mod_api::HookId::AddRunningEffects, state) {
            return None;
        }
        let Some(entity) = entity else {
            log::warn!(
                "Sunrise: the sprint particle at {pos:?} has no entity handle, so add_running_effects was not asked"
            );
            return None;
        };
        let level = self.native_client_level()?;
        let mut cancel = false;
        struct InHook<'g, 'a>(&'g mut crate::game::ClientGame<'a>);
        impl Drop for InHook<'_, '_> {
            fn drop(&mut self) {
                self.0.client.sprint_hook_active = false;
            }
        }
        let in_hook = InHook(self);
        in_hook.0.client.sprint_hook_active = true;
        in_hook.0.native_add_running_effects(
            lp,
            level,
            state,
            BlockPos::new(pos[0], pos[1], pos[2]),
            entity,
            &mut cancel,
        );
        Some(cancel)
    }

    pub(in crate::game) fn native_add_hit_effects(
        &mut self,
        lp: &mut crate::game::ClientTurn,
        call: super::fire::AddHitEffectsCall<'_>,
    ) {
        self.fire_add_hit_effects(lp, call);
    }

    pub(in crate::game) fn native_add_destroy_effects(
        &mut self,
        lp: &mut crate::game::ClientTurn,
        call: super::fire::AddDestroyEffectsCall<'_>,
    ) {
        self.fire_add_destroy_effects(lp, call);
    }
}
use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;
