//! Fishing-hook handles for native server mods. A cast hook lives with the
//! player who cast it, not in a level list, so a handle finds it through them.
use super::commands::Target;
use mod_api::{EntityRef, FishingHookRef, PlayerRef};
use sunrise_items::items::ItemStack;

impl crate::game::ServerGame<'_> {
    /// Narrows an entity to a cast fishing hook. None for another kind, a
    /// stale handle, a client, or a hook taken out for its tick.
    pub fn fishing_hook(&self, entity: EntityRef) -> Option<FishingHookRef> {
        matches!(self.native_entity_target(entity)?, Target::Hook(_))
            .then(|| FishingHookRef::new(entity))
    }

    /// `FishingHook.getPlayerOwner`: the player who cast it. None for a stale
    /// handle.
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

    /// `FishingHook.getHookedIn`: what it holds. None when it holds nothing,
    /// what it holds is gone, or for a stale handle.
    pub(in crate::game) fn fishing_hook_hooked_in(
        &self,
        hook: FishingHookRef,
    ) -> Option<EntityRef> {
        self.fishing_hook(hook.entity())?;
        let (found, _) = self.fishing_hook_by_id(hook.entity().id())?;
        self.entity(found.hooked_in()?)
    }

    /// `FishingHook.isOpenWaterFishing`, which the `fishing` loot's
    /// `in_open_water` predicate reads. None for a stale handle.
    pub(in crate::game) fn fishing_hook_open_water(&self, hook: FishingHookRef) -> Option<bool> {
        self.fishing_hook(hook.entity())?;
        let (found, _) = self.fishing_hook_by_id(hook.entity().id())?;
        Some(found.open_water())
    }

    /// `Player.fishing`: the player's current cast hook. None when they have
    /// none, for a stale player handle, or for a client.
    pub fn player_fishing_hook(&self, player: PlayerRef) -> Option<FishingHookRef> {
        use sunrise_gameplay_common::game::native_server::PlayerRead;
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
        Some(FishingHookRef::new(EntityRef::new(
            player.entity().epoch(),
            id,
        )))
    }

    /// `FishingRodItem.use`'s cast for a rod a mod drives: the acting player's
    /// hook, with `luck` and `lure` clamped to at least zero (`Math.max(0, ...)`
    /// as in vanilla's `FishingHook` constructor), joined through
    /// `entity_join_level` and set as their `fishing`. None for a client, a
    /// stale, dead or non-player owner, one already holding a hook, or a
    /// canceled join; nothing is cast then.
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

    /// `FishingHook.retrieve(rod)` for a rod a mod drives: reels the player's
    /// current hook in, pulling what it holds, rolling a bite's catch with
    /// `item_fished` and `fishing_rod_hooked`, and taking the hook out of the
    /// level. Returns the rod damage vanilla would apply; None for a stale
    /// handle, a hook that is not the player's current one, or a client.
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
