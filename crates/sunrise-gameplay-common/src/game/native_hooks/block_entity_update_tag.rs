//! `BlockEntity.getUpdateTag`: the tag a client's copy of a mod block entity starts from, and
//! the read host of the chunk-send boundary that asks for it.
use super::*;
use sunrise_level::world::World;

/// The scoped read host this hook fires with (see `living_change_target`).
pub(in crate::game) use super::NativeHookHost;

impl NativeHookHost<'_> {
    /// The update tag of the block entity at `pos` in `level`, or none of the mod's
    /// (`BlockEntity.getUpdateTag`). `entity` lends the resident payload only; the hook is
    /// asked while a chunk or a block change is encoded, so `self.host` is the read-only host
    /// of that boundary: it answers `level.in_place`, `level.game_time`, `level.day_time` and
    /// `host.tick_rate_is_frozen`, the load-owned keys, and refuses every read that needs the
    /// level's live host.
    pub fn native_block_entity_update_tag(
        &self,
        pos: [i32; 3],
        entity: mod_api::BlockEntityDataView<'_>,
        level: LevelRef,
        tag: &mut Option<Compound>,
    ) {
        self.fire_block_entity_update_tag(pos, entity, level, tag);
    }
}

/// The read host a hook fired while a level's chunks are encoded gets.
///
/// The chunk encoder writes a level's bodies from that level and its tables, inside a tick
/// that has lent the level's world mutably, so the level's own host (`GameLevel`) cannot stand
/// beside it. What this boundary holds is the level's identity and the values the server keeps
/// of it outside the world: [`LevelRef::in_place`], [`LevelRef::game_time`] and
/// [`LevelRef::day_time`] answer for this level and refuse for any other, and
/// `host.tick_rate_is_frozen()` is the server clock's freeze state (`/tick freeze`). The
/// load-owned registry reads — [`mod_api::ItemsHost::item_key`],
/// [`mod_api::KeysHost::block_key`], [`mod_api::KeysHost::effect_key`],
/// [`mod_api::BlockStatesHost::fluid_key`] and the canonical ids behind them, so
/// `stack.to_nbt(host)` and `key.id(host)` answer — need no level and answer here as they do
/// on any host. Reads that need the live level — its blocks, block entities, light, tickets and
/// rules — refuse or answer their area's unimplemented default, so a listener reads the
/// resident row it is given, the level's time and the item data it builds; read the rest from a
/// tick's own hook.
///
/// Built on the stack at dispatch from the plain `Copy` [`ModSendLevel`](sunrise_sim::lan::chunks::ModSendLevel)
/// values the game refreshes on the encoder before every send pass, so the level, its times
/// and the freeze state are the ones that pass holds with zero upfront allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkSendHost {
    level: LevelRef,
    game_time: i64,
    day_time: i64,
    tick_frozen: bool,
}

impl ChunkSendHost {
    /// The host of `level`'s send boundary, with the times `world` holds for it and the server
    /// clock's freeze state (`TickRateManager.isFrozen`).
    pub fn new(level: LevelRef, world: &World, tick_frozen: bool) -> Self {
        Self::from_send_level(sunrise_sim::lan::chunks::ModSendLevel {
            level,
            game_time: world.game_time,
            day_time: world.day_time,
            tick_frozen,
        })
    }
    /// Build the read-only host on the stack from the encoder's `Copy` pass values at dispatch.
    pub fn from_send_level(send: sunrise_sim::lan::chunks::ModSendLevel) -> Self {
        Self {
            level: send.level,
            game_time: send.game_time,
            day_time: send.day_time,
            tick_frozen: send.tick_frozen,
        }
    }
    /// The level this boundary sends.
    pub fn level(&self) -> LevelRef {
        self.level
    }
    fn level_in_place(&self, level: LevelRef) -> bool {
        level == self.level
    }
    fn level_game_time(&self, level: LevelRef) -> Option<i64> {
        self.level_in_place(level).then_some(self.game_time)
    }
    fn level_day_time(&self, level: LevelRef) -> Option<i64> {
        self.level_in_place(level).then_some(self.day_time)
    }
    fn item_key_id(&self, key: mod_api::ItemKey) -> Option<&str> {
        mod_api::__private::item_key_id(key)
    }
    fn block_key_id(&self, key: mod_api::BlockKey) -> Option<&str> {
        mod_api::__private::block_key_id(key)
    }
    fn effect_key_id(&self, key: mod_api::EffectKey) -> Option<&str> {
        mod_api::__private::effect_key_id(key)
    }
    fn fluid_key_id(&self, key: mod_api::FluidKey) -> Option<&str> {
        mod_api::__private::fluid_id(key)
    }
    fn block_entity_type_key_id(&self, key: mod_api::BlockEntityTypeKey) -> Option<&str> {
        mod_api::__private::block_entity_type_name(key)
    }
    fn entity_type_key_id(&self, key: mod_api::EntityTypeKey) -> Option<mod_api::RegistryName> {
        mod_api::__private::entity_type_key_id(key)
    }
    fn menu_key_id(&self, key: mod_api::MenuKey) -> Option<mod_api::RegistryName> {
        mod_api::__private::menu_key_id(key)
    }
    fn enchantment_key_id(&self, key: mod_api::EnchantmentKey) -> Option<mod_api::RegistryName> {
        mod_api::__private::enchantment_key_id(key)
    }
}

impl mod_api::Host for ChunkSendHost {
    fn backend(&self) -> Option<mod_api::BackendRef<'_>> {
        use mod_api::__private::game::BackendRefOf as _;
        Some(mod_api::BackendRef::of(self))
    }
}
mod_api::impl_backend_areas!(
    ChunkSendHost,
    partial(
        level_in_place,
        level_game_time,
        level_day_time,
        item_key_id,
        block_key_id,
        effect_key_id,
        fluid_key_id,
        block_entity_type_key_id,
        entity_type_key_id,
        menu_key_id,
        enchantment_key_id
    )
);
impl mod_api::Backend for ChunkSendHost {}
mod_api::impl_host_areas!(ChunkSendHost, except(block_states, config, items, keys));
impl mod_api::prelude::ConfigHost for ChunkSendHost {
    fn dist(&self) -> mod_api::Dist {
        sunrise_level::runtime_env::runtime_environment::get().dist()
    }
    fn game_version(&self) -> &'static str {
        sunrise_level::runtime_env::runtime_environment::get().game_version()
    }
    fn server_data_version(&self) -> i32 {
        sunrise_core::version::DATA_VERSION
    }
    fn sunrise_version(&self) -> &'static str {
        sunrise_level::runtime_env::runtime_environment::get().sunrise_version()
    }
    fn dimension(&self) -> &'static str {
        self.level.dimension_id()
    }
    fn tick_rate_is_frozen(&self) -> Option<bool> {
        Some(self.tick_frozen)
    }
}
/// The load-owned keys, which need no level: a tag that names an item, a block or an effect
/// resolves the name here as it does on the game's own host.
impl mod_api::prelude::ItemsHost for ChunkSendHost {
    fn item_key(&self, id: &mod_api::Identifier) -> Option<mod_api::ItemKey> {
        mod_api::__private::item_key_by_identifier(id)
    }
}
impl mod_api::prelude::KeysHost for ChunkSendHost {
    fn block_key(&self, id: &str) -> Option<mod_api::BlockKey> {
        mod_api::__private::block_key(id)
    }
    fn effect_key(&self, id: &str) -> Option<mod_api::EffectKey> {
        mod_api::__private::effect_key(id)
    }
}
impl mod_api::prelude::BlockStatesHost for ChunkSendHost {
    fn fluid_key(&self, id: &str) -> Option<mod_api::FluidKey> {
        mod_api::__private::fluid_key(id)
    }
}
