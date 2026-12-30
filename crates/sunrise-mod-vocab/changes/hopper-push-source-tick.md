# A vanilla hopper tells a mod's item handler when it last ticked

A vanilla hopper pushing into a mod's `ITEMS` or `ENTITY_AUTOMATION` handler now calls `ResourceHandler::insert_from_hopper` with its last ticked game time (`HopperBlockEntity.tickedGameTime`) instead of `insert`. A mod's own hopper can compare that time with its own last tick when it was empty, and choose the 7-or-8-tick cooldown of `HopperBlockEntity.tryMoveInItem`. Droppers and crafters still call `insert`.

A handler that does not override `insert_from_hopper` answers through its `insert` as before. A mod hopper whose slots are a `Registrar::block_container` registers its handler with `block_entity_capability_before_game`; without one, the hopper fills those slots directly and nothing is told the time.
