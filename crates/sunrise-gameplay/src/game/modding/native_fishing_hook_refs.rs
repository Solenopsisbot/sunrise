//! Fishing-hook handles for native server mods, resolved through the casting player's hook slot.
use super::commands::Target;
use mod_api::{EntityRef, FishingHookRef, PlayerRef};
use sunrise_items::items::ItemStack;

impl crate::game::ServerGame<'_> {
    /// Narrows an entity to a live cast fishing hook in the current level, or `None` when stale, extracted, or on a client.
    pub fn fishing_hook(&self, entity: EntityRef) -> Option<FishingHookRef> {
        matches!(self.native_entity_target(entity)?, Target::Hook(_))
            .then(|| FishingHookRef::new(entity))
    }

    /// `FishingHook.getPlayerOwner`: the player who cast it, or `None` for a stale handle.
    pub(in crate::game) fn fishing_hook_player_owner(
        &self,
        hook: FishingHookRef,
    ) -> Option<EntityRef> {
        self.fishing_hook(hook.entity())?;
        let (_, owner) = self.fishing_hook_by_id(hook.entity().id())?;
        let id = match owner {
            // The one whose turn it is: their handle is the acting entity.
            Target::Player => self.server.lan_acting_entity?,
            guest => sunrise_gameplay_common::game::entity_ids::entity_id_bits(
                self.network_entity_id(guest)?,
            ),
        };
        self.entity(id)
    }

    /// `FishingHook.getHookedIn`: what the hook holds, or `None` when empty, gone, or stale.
    pub(in crate::game) fn fishing_hook_hooked_in(
        &self,
        hook: FishingHookRef,
    ) -> Option<EntityRef> {
        self.fishing_hook(hook.entity())?;
        let (found, _) = self.fishing_hook_by_id(hook.entity().id())?;
        self.entity(found.hooked_in()?)
    }

    /// `FishingHook.isOpenWaterFishing`: whether the hook counts as open-water fishing, or `None` for a stale handle.
    pub(in crate::game) fn fishing_hook_open_water(&self, hook: FishingHookRef) -> Option<bool> {
        self.fishing_hook(hook.entity())?;
        let (found, _) = self.fishing_hook_by_id(hook.entity().id())?;
        Some(found.open_water())
    }

    /// `Player.fishing`: the player's current live cast hook, or `None` when absent, removed/pending-removed, stale, or on a client.
    pub fn player_fishing_hook(&self, player: PlayerRef) -> Option<FishingHookRef> {
        use sunrise_gameplay_common::game::native_server::PlayerRead;
        use sunrise_sim::join_seq::residency::table::EntityLookup;
        if !self.common.is_logical_server() {
            return None;
        }
        let id = match self.player_handle_read(player)? {
            PlayerRead::Acting { .. } => self.common.hook.as_ref()?.id(),
            PlayerRead::Guest(guest) => self
                .server
                .lan
                .as_ref()?
                .play
                .get(&guest.conn)?
                .hook
                .as_ref()?
                .id(),
        };
        if self.server.held_out.contains(&id) {
            return None;
        }
        match self.server_resident_entity(id) {
            EntityLookup::Found {
                value: Target::Hook(_),
                ..
            } => Some(FishingHookRef::new(EntityRef::new(
                player.entity().epoch(),
                id,
            ))),
            _ => None,
        }
    }

    /// Casts a fishing hook for `player` with clamped `luck`/`lure` and joins it through `entity_join_level`, returning `None` on refusal.
    pub fn spawn_fishing_hook(
        &mut self,
        player: PlayerRef,
        luck: i32,
        lure: i32,
    ) -> Option<FishingHookRef> {
        use super::native_server_server::PlayerTurn;
        if !self.common.is_logical_server() {
            return None;
        }
        let target = match self.player_handle_turn(player, true)? {
            PlayerTurn::Acting => self.server.lan_acting.map_or(Target::Player, Target::Guest),
            PlayerTurn::Parked(conn) => Target::Guest(conn),
        };
        let mut hook = None;
        self.for_player(target, |game| {
            hook = game.cast_fishing_hook(luck, lure);
        })?;
        hook
    }

    /// Reels in a current-level cast hook via `FishingHook.retrieve(rod)` with `shouldStopFishing` guards, returning signed rod damage or `None`.
    pub fn fishing_hook_retrieve(&mut self, hook: FishingHookRef, rod: &ItemStack) -> Option<i32> {
        self.fishing_hook(hook.entity())?;
        let id = hook.entity().id();
        let target = self.fishing_hook_by_id(id)?.1;
        let mut damage = None;
        self.for_player(target, |game| {
            if game.common.hook.as_ref().is_some_and(|h| h.id == id) {
                damage = game.retrieve_hook_damage(rod);
            }
        })?;
        damage
    }
}

use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;

use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt5 as _;
