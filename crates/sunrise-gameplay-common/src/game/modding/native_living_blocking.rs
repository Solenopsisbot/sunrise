//! `LivingEntity.isBlocking` for native mods through a `LivingRef`: a player or a mob holding up
//! an item that blocks attacks, past the item's block delay.
use mod_api::{EquipmentSlot, Hand, LivingRef};

pub trait NativeLivingBlockingGameExt1<'__sg>: crate::game::SideGame<'__sg> {
    /// The item the entity raises (`LivingEntity.getItemBlockingWith`): `read` gets its
    /// `blocks_attacks` and the hand it is held in, once the component's block delay passed
    /// and while the entity still holds it. None when it raises no item, for a stale handle
    /// and on a client.
    fn with_blocking_item<R>(
        &self,
        living: LivingRef,
        read: impl FnOnce(&sunrise_items::items::BlocksAttacks, Hand) -> R,
    ) -> Option<R> {
        let ticks = self.side_living_use_ticks(living)??;
        let hand = self.side_living_used_item_hand(living)?;
        let slot = match hand {
            Hand::Main => EquipmentSlot::MainHand,
            Hand::Off => EquipmentSlot::OffHand,
        };
        let stack = self.living_equipment_stack(living, slot)?;
        let component = self.raised_blocking_component(&stack.project(), ticks)?;
        Some(read(&component, hand))
    }

    /// `LivingEntity.isBlocking` (`getItemBlockingWith` is not null): the entity uses an item
    /// that blocks attacks, from either hand, and has used it for the component's block delay.
    /// False while it uses nothing or another item. None for armor stands, the dragon and a
    /// stale handle.
    fn living_is_blocking(&self, living: LivingRef) -> Option<bool> {
        self.side_living_use_ticks(living)?;
        Some(self.with_blocking_item(living, |_, _| ()).is_some())
    }
}
impl<'__sg, G: crate::game::SideGame<'__sg>> NativeLivingBlockingGameExt1<'__sg> for G {}

use crate::game::side_ops::modapi_modding::ModapiModdingSideGameExt as _;

use crate::game::held_items::HeldItemsGameExt1 as _;

use crate::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;
