//! Native fishing handles resolve through the current level's store and hook column.
use super::commands::Target;
use crate::game::server_side::ServerTurn;
use mod_api::PlayerRef;
use mod_api::{EntityRef, FishingHookRef};
use sunrise_items::items::ItemStack;

impl crate::game::ServerGame<'_> {
    /// Narrows an entity to a cast fishing hook. None for another kind, a
    /// stale handle, a client, or a hook taken out for its tick.
    pub fn fishing_hook(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        entity: EntityRef,
    ) -> Option<FishingHookRef> {
        self.fishing_hook_by_id(lp, entity.id().get())?;
        matches!(self.native_entity_target(lp, entity)?, Target::Hook(_))
            .then(|| FishingHookRef::new(entity))
    }

    pub fn player_fishing_hook(
        &self,
        lp: &ServerTurn,
        player: PlayerRef,
    ) -> Option<FishingHookRef> {
        if !self.common.is_logical_server() {
            return None;
        }
        self.player_handle_view(lp, player)?;
        let (key, _) = self.common.own_hook(&lp.common, player.uuid())?;
        let id = lp.common.lv.store.base(key)?.id.get();
        self.fishing_hook(lp, self.entity(lp, id)?)
    }
    pub fn spawn_fishing_hook(
        &mut self,
        lp: &mut ServerTurn,
        player: PlayerRef,
        luck: i32,
        lure: i32,
    ) -> Option<FishingHookRef> {
        self.native_living_player_turn(lp, player)
            .ok()?
            .run(lp, self, |game, lp| {
                let key = game.cast_fishing_hook(lp, luck, lure)?;
                let id = lp.common.lv.store.base(key)?.id.get();
                game.fishing_hook(lp, game.entity(lp, id)?)
            })?
    }
    pub fn fishing_hook_retrieve(
        &mut self,
        lp: &mut ServerTurn,
        hook: FishingHookRef,
        rod: &ItemStack,
    ) -> Option<i32> {
        self.fishing_hook(lp, hook.entity())?;
        let (key, _, owner) = self.fishing_hook_by_id(lp, hook.entity().id().get())?;
        let target = self.target_by_uuid(lp, owner)?;
        self.for_player(lp, target, |game, lp| {
            game.fishing_hook(lp, hook.entity())?;
            game.retrieve_hook_damage(lp, key, rod)
        })?
    }
    /// `FishingHook.getPlayerOwner`: the player who cast it. None for a stale
    /// handle.
    pub(in crate::game) fn fishing_hook_player_owner(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        hook: FishingHookRef,
    ) -> Option<EntityRef> {
        self.fishing_hook(lp, hook.entity())?;
        let (_, _, owner) = self.fishing_hook_by_id(lp, hook.entity().id().get())?;
        let owner = self.target_by_uuid(lp, owner)?;
        let id = match owner {
            // The one whose turn it is: their handle is the acting entity.
            Target::Player => self.server.players.actor_entity()?,
            guest => sunrise_gameplay_common::game::entity_ids::entity_id_bits(
                self.network_entity_id(lp, guest)?,
            ),
        };
        self.entity(lp, id)
    }

    /// `FishingHook.getHookedIn`: what it holds. None when it holds nothing,
    /// what it holds is gone, or for a stale handle.
    pub(in crate::game) fn fishing_hook_hooked_in(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        hook: FishingHookRef,
    ) -> Option<EntityRef> {
        self.fishing_hook(lp, hook.entity())?;
        let (_, found, _) = self.fishing_hook_by_id(lp, hook.entity().id().get())?;
        self.entity(lp, found.hooked_in()?)
    }

    /// `FishingHook.isOpenWaterFishing`, which the `fishing` loot's
    /// `in_open_water` predicate reads. None for a stale handle.
    pub(in crate::game) fn fishing_hook_open_water(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        hook: FishingHookRef,
    ) -> Option<bool> {
        self.fishing_hook(lp, hook.entity())?;
        let (_, found, _) = self.fishing_hook_by_id(lp, hook.entity().id().get())?;
        Some(found.open_water())
    }
}

use sunrise_gameplay_common::game::commands_common::CommandsCommonGameExt2 as _;
use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;

use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt5 as _;
