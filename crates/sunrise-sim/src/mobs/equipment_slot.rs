//! `EquipmentSlot` and what a mob may wear or holds in each, for both sides: the server's
//! dispenser and commands, and the client's prediction of a player's equip-on-interact click.
use super::Species;
use super::equine::is_equine;
use super::sulfur_cube;
use crate::items::Items;
use crate::mobs::{Mob, MobSyncedRef};
use std::sync::Arc;

/// `EquipmentSlot`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slot {
    MainHand,
    OffHand,
    Feet,
    Legs,
    Chest,
    Head,
    Body,
    Saddle,
}

impl Slot {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "mainhand" => Self::MainHand,
            "offhand" => Self::OffHand,
            "feet" => Self::Feet,
            "legs" => Self::Legs,
            "chest" => Self::Chest,
            "head" => Self::Head,
            "body" => Self::Body,
            "saddle" => Self::Saddle,
            _ => return None,
        })
    }
    /// The player's armour array index (head, chest, legs, feet).
    pub fn armor_index(self) -> Option<usize> {
        match self {
            Self::Head => Some(0),
            Self::Chest => Some(1),
            Self::Legs => Some(2),
            Self::Feet => Some(3),
            _ => None,
        }
    }
    /// `ArmorStand` equipment index (mainhand, offhand, feet, legs, chest, head).
    pub fn stand_index(self) -> Option<usize> {
        match self {
            Self::MainHand => Some(0),
            Self::OffHand => Some(1),
            Self::Feet => Some(2),
            Self::Legs => Some(3),
            Self::Chest => Some(4),
            Self::Head => Some(5),
            _ => None,
        }
    }
}

/// What a mob holds in a slot.
pub fn mob_slot_item(m: &Mob, slot: Slot) -> Option<Arc<str>> {
    let x = &m.extra;
    match slot {
        Slot::MainHand | Slot::OffHand | Slot::Feet | Slot::Legs | Slot::Chest | Slot::Head => {
            super::finalize::item(m, slot as usize)
        }
        Slot::Body => x.body_stack().map(|s| s.item.clone()),
        Slot::Saddle => m.saddle_item().map(|s| s.item),
    }
}

/// `LivingEntity.canUseSlot` and its overrides.
pub fn mob_can_use_slot(m: &Mob, synced: MobSyncedRef<'_>, slot: Slot) -> bool {
    let s = m.species();
    let grown = synced.alive() && !m.is_baby();
    match s {
        Species::Pig | Species::Strider if slot == Slot::Saddle => grown,
        Species::Horse
        | Species::SkeletonHorse
        | Species::ZombieHorse
        | Species::Llama
        | Species::TraderLlama => true,
        _ if is_equine(s) && slot == Slot::Saddle => grown && m.extra.tame,
        _ if super::nautilus::is_nautilus(s) && matches!(slot, Slot::Saddle | Slot::Body) => {
            grown && m.extra.tame
        }
        Species::SulfurCube | Species::HappyGhast if slot == Slot::Body => grown,
        _ => true,
    }
}

/// Whether the mob may wear in `slot` an item whose `equippable` names that slot, and
/// `SulfurCube`'s override: its body takes a swallowable item whatever the `equippable` says.
/// `allowed` is whether that `equippable` allows this mob's type (`equip::Equippable::allows`).
pub fn mob_equippable_in_slot(
    m: &Mob,
    synced: MobSyncedRef<'_>,
    slot: Slot,
    item: &str,
    allowed: bool,
    items: &Items,
) -> bool {
    if slot == Slot::Body && m.species() == Species::SulfurCube {
        return sulfur_cube::swallowable_in(items, item);
    }
    mob_can_use_slot(m, synced, slot) && allowed
}
