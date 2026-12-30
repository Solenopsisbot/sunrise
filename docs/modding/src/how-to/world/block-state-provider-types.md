# Block state provider types

Register a `BlockStateProviderType` in `Hooks::register` so a provider JSON named by
`"type"` decodes through your code. For example, a disk or tree that places
`{"type": "mymod:altitude", "threshold": 64, "above": "minecraft:snow_block", "below": "minecraft:stone"}`
uses your registered `mymod:altitude` implementation:

```rust,ignore
{{#include ../../../examples/src/worldgen.rs:provider}}
```

This is vanilla's block-state-provider type registry (NeoForge's
`BLOCK_STATE_PROVIDER_TYPE`). Named providers live in
`minecraft:worldgen/block_state_provider`; that registry holds provider entries, not types.

A bare name uses your mod's namespace; an explicit valid `namespace:path` keeps its namespace.
These stop startup with a message naming your mod: a duplicate ID, a built-in `minecraft:`
provider type ID, or a malformed or empty name. Vanilla's provider-type list is not in the
startup snapshot, so every `minecraft:` id is refused as built-in.

## Decode

`BlockStateProviderType::decode` receives the provider JSON converted to NBT, with `type`
included, and a `BlockStateProviderDecodeContext`. Resolve blocks once here:
`context.block("minecraft:stone")` is `None` for an undeclared id, so a config that names one
can refuse at decode, naming the provider type and the config path. `context.provider(config)`
decodes a nested provider of any type, vanilla's or a mod's.

A typed error fails that entry's decode. The rest of the data pack loads on.

## Evaluation

`BlockStateProvider::get_state(&self, context, random, pos)` matches vanilla's
`BlockStateProvider.getOptionalState`: return the state to place, or `None` when this provider
places nothing. `context.apply_provider` evaluates a nested decoded provider.

Your type must be `Send + Sync`, stateless, and deterministic. `get_state` is a pure function
of `pos` and the supplied random: no interior state changing between calls. It runs on worldgen
worker threads, may read the level through `context`, and may not write. The same position and
the same random sequence must give the same result.
