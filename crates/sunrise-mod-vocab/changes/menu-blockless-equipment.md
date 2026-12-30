# A `player_equipment` menu opens without a block

A menu type declaring player_equipment now opens with player.open_mod_menu, with no block, as it does from a block (#7838). The engine already built the five slots from the type and read them over the opening player's inventory: four ArmorSlots head to feet over Inventory 39 to 36, then the off hand over 40, after the container's slots and the 36 player slots. A blockless menu still moves nothing by default, so the gear shows but does not change until the menu backs its slots; a type declaring player_equipment still declares player_inventory, because content validation refuses the pair without it.

`OpenMenuError::PlayerEquipmentWithoutBlock` stays, deprecated, and is never returned: no open is refused for that reason any more. No signature changes: nothing to rebuild for.
