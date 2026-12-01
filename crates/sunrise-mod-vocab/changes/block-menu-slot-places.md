A block menu names where each slot lives (#7868). Its content's `block_slots` array gives one
container slot index, or `null`, per menu slot, so the menu's `slots` may differ from its
container's; a menu that names none keeps today's count and mapping. The slots it leaves `null`
are backed with `MenuRef::back_slots`, as a blockless menu's are, and a new
`MenuSlotPlace::Mod` backs one with a `PlaceProvider` entry (`MenuPlaceProvider`), not only a
held item or an entity handler. An `ItemPlace::MenuSlot` write to a block menu's own slot now
writes the block entity's container slot, the storage its read uses, instead of a mod's shadow
`ITEMS` handler.

Existing `MenuSlotPlace` matches keep their non_exhaustive fallback. To back a slot with a
provider, pass `MenuSlotPlace::Mod { provider: MenuPlaceProvider::new("mymod:places"), key }`
to `back_slots`. To lay a block menu out differently from its container, add `block_slots` to its
menu file.
