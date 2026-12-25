//! Storage that is not a block entity behind a mod menu's slots (arismoko/horizon#3385):
//! NeoForge 26.3's `StackCopySlot` (a stack held inside another item) and `ResourceHandlerSlot`
//! (an index of an item handler). A mod opens its menu type with [`PlayerRef::open_mod_menu`]
//! (#3384) and then backs its container slots with [`crate::MenuRef::back_slots`]; a click
//! or shift-click on such a slot, and an [`ItemPlace::MenuSlot`] write to it, go through that
//! storage's own handler in one journalled transaction, as a block entity's slots do.
use crate::{
    Capability, ENTITY_ITEMS, EntityRef, Hand, ITEM_ITEMS, ItemPlace, ItemResource, PlayerRef,
    ResourceHandler, ServerHost,
};

/// A mod's [`PlaceProvider`](crate::PlaceProvider) name in a menu declaration: the name it
/// registered with [`Registrar::place_provider`](crate::ItemsRegistrar::place_provider), which
/// keeps it for the life of the process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MenuPlaceProvider(&'static str);

impl MenuPlaceProvider {
    /// The provider named `name`, as its mod registered it.
    pub const fn new(name: &'static str) -> Self {
        Self(name)
    }

    /// The name the provider was registered under.
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl From<&'static str> for MenuPlaceProvider {
    fn from(name: &'static str) -> Self {
        Self::new(name)
    }
}

impl crate::wire::Wire for MenuPlaceProvider {
    const MIN: usize = <String as crate::wire::Wire>::MIN;
    fn describe(schema: &mut crate::wire::WireSchema) -> u64 {
        <String as crate::wire::Wire>::describe(schema)
    }
    fn put(&self, out: &mut crate::wire::Writer) {
        out.put_str(self.0);
    }
    fn take(input: &mut crate::wire::Reader<'_>) -> Result<Self, crate::wire::WireError> {
        // Provider names are registered for the process lifetime, so a decoded name is kept
        // the same way; lookups compare the text, not the address.
        let name = <String as crate::wire::Wire>::take(input)?;
        Ok(Self(Box::leak(name.into_boxed_str())))
    }
}

/// The storage one container slot of a mod menu shows
/// ([`MenuSlotBacking::Place`](crate::MenuSlotBacking::Place)).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, sunrise_mod_api_macros::Wire)]
pub enum MenuSlotPlace {
    /// Slot `slot` of the container inside the stack the menu's player holds in `hand`, through
    /// that stack's [`ITEM_ITEMS`] handler: a backpack's contents (`StackCopySlot`). The menu
    /// closes once the hand holds no such container, and the player's inventory
    /// slot that holds it takes no click while the menu is open, so the stack can't go into
    /// itself. The stack is bound when the slots are backed: the menu closes, before the next
    /// click or at the next change notice, once that inventory slot no longer holds it (another
    /// stack put in its place, the selected hotbar slot changed).
    HeldItem {
        /// The hand holding the container.
        hand: Hand,
        /// The slot's index in the container.
        slot: usize,
    },
    /// Slot `slot` of `entity`'s [`ENTITY_ITEMS`] handler, as a mod's provider answers it for that
    /// entity (`ResourceHandlerSlot`). The menu closes once the entity is gone, found before the
    /// next click or at the next change notice.
    EntityItems {
        /// The entity holding the inventory.
        entity: EntityRef,
        /// The slot's index in the handler.
        slot: usize,
    },
    /// The place its [`PlaceProvider`](crate::PlaceProvider) keeps under `key`
    /// ([`ItemPlace::Mod`](crate::ItemPlace::Mod)): a machine component's own window, an
    /// accessory slot. A slot backed by one takes what the provider's `insert` accepts; the
    /// menu's own `menu_slot_rules` decide the rest. The menu stays open while the provider is
    /// registered; a provider entry that names nothing reads empty and takes nothing.
    Mod {
        /// The provider's registered name.
        provider: MenuPlaceProvider,
        /// The provider's own key for the place.
        key: u64,
    },
}

/// Why [`crate::MenuRef::back_slots`] backed nothing; the menu and its slots stay as they
/// were.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, sunrise_mod_api_macros::Wire)]
pub enum MenuSlotBackRefusal {
    /// The player is not online here (also a host with no game behind it), or the menu handle is
    /// stale or no longer the menu they have open.
    NoPlayerOrWindow,
    /// The open menu cannot show another storage: it is not a blockless mod menu, or
    /// its container slots are declared as transient, menu-owned storage.
    UnsupportedMenu,
    /// More places than the menu has container slots.
    TooManyPlaces,
    /// `places[index]` names no storage now (no container in that hand, the entity gone or
    /// without an item handler, a slot past the handler's size).
    PlaceUnresolved {
        /// The place's index in `places`.
        index: usize,
    },
}

impl crate::NoBackend for MenuSlotBackRefusal {
    /// No game behind the host: no player is online there.
    fn no_backend() -> Self {
        Self::NoPlayerOrWindow
    }
}

impl MenuSlotPlace {
    /// The handler this place reads and writes, and the index in it, for the menu of `player`;
    /// None once it no longer resolves or for a [`Mod`](Self::Mod) place, whose provider is not
    /// a [`ResourceHandler`].
    pub(crate) fn handler(
        self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
    ) -> Option<(Capability<dyn ResourceHandler<ItemResource>>, usize)> {
        let (handler, index) = match self {
            Self::HeldItem { hand, slot } => {
                let held = ItemPlace::PlayerHand {
                    player: player.uuid(),
                    hand,
                };
                (held.capability(host, &ITEM_ITEMS)?, slot)
            }
            Self::EntityItems { entity, slot } => {
                (entity.capability(host, &ENTITY_ITEMS, ())?, slot)
            }
            Self::Mod { .. } => return None,
        };
        (index < handler.size(host)).then_some((handler, index))
    }

    /// The place a slot shows, as an [`ItemPlace`] under `player`'s menu: a held container's
    /// slot, an entity's handler slot or the mod's own place. Every variant reads and writes
    /// through it.
    pub(crate) fn item_place(self, player: PlayerRef) -> ItemPlace {
        match self {
            Self::HeldItem { hand, slot } => ItemPlace::Nested {
                parent: Box::new(ItemPlace::PlayerHand {
                    player: player.uuid(),
                    hand,
                }),
                slot,
            },
            Self::EntityItems { entity, slot } => ItemPlace::EntitySlot {
                entity: entity.id().get(),
                slot,
            },
            Self::Mod { provider, key } => ItemPlace::Mod {
                provider: provider.as_str(),
                key,
            },
        }
    }

    /// Whether this place still names storage, for the menu of `player`: false closes the menu.
    /// A [`Mod`](Self::Mod) place resolves while its provider is registered; a provider entry
    /// that no longer names anything reads empty and takes nothing but does not close the menu.
    pub fn resolves(self, host: &mut dyn ServerHost, player: PlayerRef) -> bool {
        match self {
            Self::Mod { provider, .. } => host
                .capability_providers()
                .place_provider(provider.as_str())
                .is_some(),
            _ => self.handler(host, player).is_some(),
        }
    }
}
