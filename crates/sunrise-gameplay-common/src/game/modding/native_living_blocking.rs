//! `LivingEntity.isBlocking` for native mods through a `LivingRef`: a player or a mob holding up
//! an item that blocks attacks, past the item's block delay.
use mod_api::{EquipmentSlot, Hand, LivingRef};

pub trait NativeLivingBlockingGameExt1<'__sg>: crate::game::SideGame<'__sg> {
    /// Calls `read` with the raised item's `blocks_attacks` component and hand once its block delay has passed.
    fn with_blocking_item<R>(
        &self,
        lp: &crate::game::Turn<Self::TurnSide>,
        living: LivingRef,
        read: impl FnOnce(&sunrise_items::items::BlocksAttacks, Hand) -> R,
    ) -> Option<R> {
        let ticks = self.side_living_use_ticks(lp, living)??;
        let hand = self.side_living_used_item_hand(lp, living)?;
        let slot = match hand {
            Hand::Main => EquipmentSlot::MainHand,
            Hand::Off => EquipmentSlot::OffHand,
        };
        let stack = self.living_equipment_stack(lp, living, slot)?;
        let component = self.raised_blocking_component(lp, &stack.project(), ticks)?;
        Some(read(&component, hand))
    }

    /// `LivingEntity.isBlocking` (`getItemBlockingWith` is not null): the entity uses an item
    /// that blocks attacks, from either hand, and has used it for the component's block delay.
    /// False while it uses nothing or another item. None for armor stands, the dragon and a
    /// stale handle.
    fn living_is_blocking(
        &self,
        lp: &crate::game::Turn<Self::TurnSide>,
        living: LivingRef,
    ) -> Option<bool> {
        self.side_living_use_ticks(lp, living)?;
        Some(self.with_blocking_item(lp, living, |_, _| ()).is_some())
    }
}
impl<'__sg, G: crate::game::SideGame<'__sg>> NativeLivingBlockingGameExt1<'__sg> for G {}

use crate::game::side_ops::modapi_modding::ModapiModdingSideGameExt as _;

use crate::game::held_items::HeldItemsGameExt1 as _;

use crate::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;
