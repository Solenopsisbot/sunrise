# `block_sprites` has no answers while the blocks atlas is stitched

While `texture_atlas_stitched` runs for the blocks atlas during a client resource load or reload, `block_sprites` now returns None for every requested state, and `block_sprites_version` stays on the published model generation (#8721). Before, it paired the staged atlas with the previous models and already reported the new generation. Both advance together when the new model store is published, before `client_resources_reloaded` runs.

## Migration

- Read `block_sprites` in `client_resources_reloaded`.
