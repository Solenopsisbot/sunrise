//! `InventoryCarrier`: the item slots a mob carries besides its equipment.
use super::{Mob, Species};
use crate::items::ItemStack;

/// `InventoryCarrier.getInventory().getContainerSize()` of the mobs whose `getSlot` answers
/// `mob.inventory.N`; 0 for every other mob, the allay included.
pub const fn inventory_slots(species: Species) -> usize {
    match species {
        Species::Villager | Species::WanderingTrader | Species::Piglin => 8,
        Species::Pillager => 5,
        _ => 0,
    }
}

/// The inventory `mob.inventory.N` addresses on `m`, if it has one.
pub fn inventory(m: &Mob) -> Option<&CarrierInventory> {
    match m.species() {
        Species::Villager => super::villager::ext(m).map(|e| &e.inventory),
        species => (inventory_slots(species) > 0).then_some(&m.extra.inventory),
    }
}

/// [`inventory`] for a write.
pub fn inventory_mut(m: &mut Mob) -> Option<&mut CarrierInventory> {
    match m.species() {
        Species::Villager => Some(&mut super::villager::ext_mut(m).inventory),
        species => (inventory_slots(species) > 0).then_some(&mut m.extra.inventory),
    }
}

/// A carrier's `SimpleContainer`: an emptied slot stays where it is, and the slots after the last
/// stack are not stored.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CarrierInventory(Vec<Option<ItemStack>>);

impl CarrierInventory {
    /// `SimpleContainer.getItem`.
    pub fn get(&self, slot: usize) -> Option<&ItemStack> {
        self.0.get(slot)?.as_ref()
    }
    /// `SimpleContainer.setItem`, without the stack size limit.
    pub fn set(&mut self, slot: usize, stack: Option<ItemStack>) {
        if self.0.len() <= slot {
            self.0.resize(slot + 1, None);
        }
        self.0[slot] = stack.filter(|s| s.count > 0);
        let kept = self
            .0
            .iter()
            .rposition(Option::is_some)
            .map_or(0, |i| i + 1);
        self.0.truncate(kept);
    }
    /// `SimpleContainer.removeItem`: `count` items leave `slot`.
    pub fn shrink(&mut self, slot: usize, count: u32) {
        if let Some(stack) = self.get(slot) {
            let left = stack.count.saturating_sub(count);
            let stack = ItemStack {
                count: left,
                ..stack.clone()
            };
            self.set(slot, Some(stack));
        }
    }
    /// The slots up to the last stack.
    pub fn slots(&self) -> &[Option<ItemStack>] {
        &self.0
    }
    /// The stacks with their slots, in slot order.
    pub fn stacks(&self) -> impl Iterator<Item = (usize, &ItemStack)> {
        self.0
            .iter()
            .enumerate()
            .filter_map(|(slot, stack)| Some((slot, stack.as_ref()?)))
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// `SimpleContainer.canAddItem` on a container of `size` slots.
    pub fn can_add(&self, stack: &ItemStack, max_stack: u32, size: usize) -> bool {
        self.stacks().count() < size
            || self
                .stacks()
                .any(|(_, s)| s.same_item_same_components(stack) && s.count < max_stack)
    }
    /// `SimpleContainer.addItem` on a container of `size` slots: fill the stacks of the same item
    /// and components below `max_stack`, then the empty slots; the part that did not fit is
    /// returned.
    pub fn add(&mut self, mut stack: ItemStack, max_stack: u32, size: usize) -> Option<ItemStack> {
        for held in self.0.iter_mut().flatten() {
            if stack.count > 0 && held.same_item_same_components(&stack) && held.count < max_stack {
                let n = (max_stack - held.count).min(stack.count);
                held.count += n;
                stack.count -= n;
            }
        }
        for slot in 0..size {
            if stack.count == 0 {
                break;
            }
            if self.get(slot).is_none() {
                let n = stack.count.min(max_stack);
                let placed = ItemStack {
                    count: n,
                    ..stack.clone()
                };
                self.set(slot, Some(placed));
                stack.count -= n;
            }
        }
        (stack.count > 0).then_some(stack)
    }
    /// `SimpleContainer.removeAllItems`.
    pub fn take_all(&mut self) -> Vec<ItemStack> {
        std::mem::take(&mut self.0).into_iter().flatten().collect()
    }
}

/// The stacks in the first slots, in order.
impl FromIterator<ItemStack> for CarrierInventory {
    fn from_iter<T: IntoIterator<Item = ItemStack>>(stacks: T) -> Self {
        let mut out = Self::default();
        for (slot, stack) in stacks.into_iter().enumerate() {
            out.set(slot, Some(stack));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(item: &str, count: u32) -> ItemStack {
        ItemStack::new(item, count)
    }

    #[test]
    fn an_emptied_slot_stays_and_the_next_item_fills_it() {
        let mut held: CarrierInventory = [stack("minecraft:bread", 2), stack("minecraft:dirt", 1)]
            .into_iter()
            .collect();
        held.shrink(0, 2);
        assert_eq!(held.get(0), None);
        assert_eq!(held.get(1), Some(&stack("minecraft:dirt", 1)));
        assert_eq!(held.add(stack("minecraft:stone", 1), 64, 8), None);
        assert_eq!(held.get(0), Some(&stack("minecraft:stone", 1)));
        held.set(5, Some(stack("minecraft:stick", 1)));
        assert_eq!(held.slots().len(), 6);
        held.set(5, None);
        assert_eq!(held.slots().len(), 2);
    }

    #[test]
    fn a_full_inventory_takes_only_what_tops_up_a_stack() {
        let mut held: CarrierInventory = (0..5)
            .map(|i| stack(&format!("minecraft:item_{i}"), 60))
            .collect();
        assert!(!held.can_add(&stack("minecraft:dirt", 1), 64, 5));
        assert!(held.can_add(&stack("minecraft:dirt", 1), 64, 8));
        assert!(held.can_add(&stack("minecraft:item_3", 1), 64, 5));
        assert_eq!(
            held.add(stack("minecraft:item_3", 10), 64, 5),
            Some(stack("minecraft:item_3", 6))
        );
        assert_eq!(held.take_all().len(), 5);
        assert!(held.is_empty());
    }
}
