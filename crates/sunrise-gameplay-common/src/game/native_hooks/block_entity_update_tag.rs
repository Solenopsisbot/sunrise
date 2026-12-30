//! `BlockEntity.getUpdateTag`: update-tag dispatch and the chunk-send boundary read host.
use super::*;

use sunrise_sim::lan::chunks::{ModSendBoundary, ModSendLevel, ModSettingLookup};

/// The scoped read host this hook fires with (see `living_change_target`).
pub(in crate::game) use super::NativeHookHost;

impl NativeHookHost<'_> {
    /// Ask `block_entity_update_tag` (`BlockEntity.getUpdateTag`) with the chunk-send read host.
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

/// Shared setting store adapter carried across the chunk-send boundary.
pub struct SendSettingsLookup(pub crate::game::native_hooks::mod_settings::SharedSettings);

impl ModSettingLookup for SendSettingsLookup {
    fn setting(
        &self,
        key: mod_api::SettingKey,
    ) -> Result<mod_api::SettingValue, mod_api::SettingAccessError> {
        let (owner, spec) = mod_api::__private::setting_entry(key)
            .ok_or(mod_api::SettingAccessError::UnknownKey)?;
        let store = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(store.value(owner, spec))
    }
}

#[derive(Clone, Debug)]
enum ConfigDir<'a> {
    Borrowed(&'a std::path::Path),
    Owned(std::sync::Arc<std::path::Path>),
}

impl ConfigDir<'_> {
    fn as_path(&self) -> &std::path::Path {
        match self {
            Self::Borrowed(path) => path,
            Self::Owned(path) => path,
        }
    }
}

/// Stack-allocated read host at the chunk-send boundary for `block_entity_update_tag`.
pub struct ChunkSendHost<'a> {
    level: LevelRef,
    game_time: i64,
    day_time: i64,
    tick_frozen: bool,
    server_tick_deadline: Option<std::time::Instant>,
    dist: mod_api::Dist,
    config_dir: ConfigDir<'a>,
    disabled_mods: &'a [Box<str>],
    settings: Option<&'a dyn ModSettingLookup>,
}

impl ChunkSendHost<'static> {
    /// Build a standalone send-boundary host from pass values without a server config view.
    pub fn from_send_level(send: ModSendLevel) -> Self {
        Self::from_send_boundary(ModSendBoundary {
            pass: send,
            config: None,
        })
    }
}

impl<'a> ChunkSendHost<'a> {
    /// Build the read-only host on the stack from the encoder's borrowed boundary view at dispatch.
    pub fn from_send_boundary(boundary: ModSendBoundary<'a>) -> Self {
        let (dist, config_dir, disabled_mods, settings) = match boundary.config {
            Some(config) => (
                config.dist,
                ConfigDir::Borrowed(&config.config_dir),
                &*config.disabled_mods,
                config.settings.as_deref(),
            ),
            None => (
                sunrise_level::runtime_env::runtime_environment::try_get()
                    .map_or(mod_api::Dist::Client, |env| env.dist()),
                ConfigDir::Owned(mod_api::__private::RegistrationData::resolved_config_dir()),
                &[][..],
                None,
            ),
        };
        Self {
            level: boundary.pass.level,
            game_time: boundary.pass.game_time,
            day_time: boundary.pass.day_time,
            tick_frozen: boundary.pass.tick_frozen,
            server_tick_deadline: boundary.pass.server_tick_deadline,
            dist,
            config_dir,
            disabled_mods,
            settings,
        }
    }
    /// The level this boundary sends.
    pub fn level(&self) -> LevelRef {
        self.level
    }
    fn level_game_time(&self, level: LevelRef) -> Option<i64> {
        (level == self.level).then_some(self.game_time)
    }
    fn level_day_time(&self, level: LevelRef) -> Option<i64> {
        (level == self.level).then_some(self.day_time)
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

impl mod_api::Host for ChunkSendHost<'_> {
    fn backend(&self) -> Option<mod_api::BackendRef<'_>> {
        use mod_api::__private::game::BackendRefOf as _;
        Some(mod_api::BackendRef::of(self))
    }
}
mod_api::impl_backend_areas!(
    ChunkSendHost<'_>,
    partial(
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
impl mod_api::Backend for ChunkSendHost<'_> {}
mod_api::impl_host_areas!(
    ChunkSendHost<'_>,
    except(block_states, config, datafix, items, keys, levels, math)
);
impl mod_api::prelude::ConfigHost for ChunkSendHost<'_> {
    fn dist(&self) -> mod_api::Dist {
        sunrise_level::runtime_env::runtime_environment::try_get()
            .map_or(self.dist, |env| env.dist())
    }
    fn game_version(&self) -> &'static str {
        sunrise_level::runtime_env::runtime_environment::try_get()
            .map_or(sunrise_core::VANILLA_VERSION, |env| env.game_version())
    }
    fn server_data_version(&self) -> i32 {
        sunrise_core::version::DATA_VERSION
    }
    fn sunrise_version(&self) -> &'static str {
        sunrise_level::runtime_env::runtime_environment::try_get()
            .map_or("", |env| env.sunrise_version())
    }
    fn on(&self, mod_id: &str) -> bool {
        !self.disabled_mods.iter().any(|id| id.as_ref() == mod_id)
            && mod_api::__private::mod_index(mod_id).is_none_or(mod_api::__private::mod_index_on)
    }
    fn config_dir(&self) -> &std::path::Path {
        self.config_dir.as_path()
    }
    fn dimension(&self) -> &'static str {
        self.level.dimension_id()
    }
    fn tick_rate_is_frozen(&self) -> Option<bool> {
        Some(self.tick_frozen)
    }
    fn server_has_time(&self) -> bool {
        self.server_tick_deadline
            .is_none_or(|end| std::time::Instant::now() < end)
    }
    fn instance_dir(&self) -> std::path::PathBuf {
        crate::game::game_dir()
    }
    fn setting(
        &self,
        key: mod_api::SettingKey,
    ) -> Result<mod_api::SettingValue, mod_api::SettingAccessError> {
        match self.settings {
            Some(lookup) => lookup.setting(key),
            None => Err(mod_api::SettingAccessError::Unavailable),
        }
    }
    fn setting_bool(&self, key: mod_api::SettingKey) -> Result<bool, mod_api::SettingAccessError> {
        match self.setting(key)? {
            mod_api::SettingValue::Toggle(on) => Ok(on),
            _ => Err(mod_api::SettingAccessError::WrongKind),
        }
    }
    fn setting_choice(&self, key: mod_api::SettingKey) -> Result<u32, mod_api::SettingAccessError> {
        match self.setting(key)? {
            mod_api::SettingValue::Choice(index) => {
                u32::try_from(index).map_err(|_| mod_api::SettingAccessError::InvalidValue)
            }
            _ => Err(mod_api::SettingAccessError::WrongKind),
        }
    }
    fn setting_f64(&self, key: mod_api::SettingKey) -> Result<f64, mod_api::SettingAccessError> {
        match self.setting(key)? {
            mod_api::SettingValue::Range(value) => Ok(value),
            _ => Err(mod_api::SettingAccessError::WrongKind),
        }
    }
    fn setting_color(&self, key: mod_api::SettingKey) -> Result<u32, mod_api::SettingAccessError> {
        match self.setting(key)? {
            mod_api::SettingValue::Color(rgb) => Ok(rgb),
            _ => Err(mod_api::SettingAccessError::WrongKind),
        }
    }
}
impl mod_api::prelude::DatafixHost for ChunkSendHost<'_> {
    fn upgrade_nbt(
        &self,
        kind: mod_api::NbtDataType,
        data_version: i32,
        nbt: mod_api::Compound,
    ) -> Result<mod_api::Compound, mod_api::NbtUpgradeError> {
        crate::game::upgrade_nbt(kind, data_version, nbt)
    }
}
impl mod_api::prelude::LevelsHost for ChunkSendHost<'_> {
    fn is_loaded(&self, id: &str) -> bool {
        mod_api::__private::loaded_mods().get(id).is_some()
    }
    fn chunk(&self, _: LevelRef, _: [i32; 2]) -> Option<mod_api::ChunkRef> {
        None
    }
}
impl mod_api::prelude::MathHost for ChunkSendHost<'_> {
    fn math_profile(&self) -> mod_api::MathProfile {
        crate::game::startup_math_profile()
    }
}
// A chunk may be sent off the game thread, without its registries, tags and item tables: a read
// that needs them answers its typed refusal instead of the area default's panic.
/// Load-owned item key reads available without a live level.
impl mod_api::prelude::ItemsHost for ChunkSendHost<'_> {
    fn item_key(&self, id: &mod_api::Identifier) -> Option<mod_api::ItemKey> {
        mod_api::__private::item_key_by_identifier(id)
    }
    fn enchantments(&self) -> Vec<mod_api::EnchantmentInfo> {
        Vec::new()
    }
    fn enchantment_min_cost(&self, _: &str, _: u32) -> Option<i32> {
        None
    }
    fn enchantment_supports(&self, _: &str, _: mod_api::ItemKey) -> bool {
        false
    }
    fn max_stack_size(&self, _: mod_api::ItemKey) -> Option<u32> {
        None
    }
    fn max_damage(&self, _: mod_api::ItemKey) -> Option<u32> {
        None
    }
    fn item_default_component(&self, _: mod_api::ItemKey, _: &str) -> Option<mod_api::Tag> {
        None
    }
    fn hover_name(&self, _: &mod_api::ItemStack) -> Result<mod_api::Text, mod_api::TextFormError> {
        Err(mod_api::TextFormError::Unavailable)
    }
    fn item_burn_time(&self, _: mod_api::ItemKey) -> Option<i32> {
        None
    }
    fn item_compost_chance(&self, _: mod_api::ItemKey) -> Option<f32> {
        None
    }
    fn enchantments_compatible(&self, _: &str, _: &str) -> bool {
        false
    }
    fn item_abilities(&self) -> Vec<String> {
        Vec::new()
    }
    fn entity_type_in_tag(&self, _: &str, _: &str) -> bool {
        false
    }
    fn entity_type_dimensions(&self, _: &str) -> Option<mod_api::EntityTypeDimensions> {
        None
    }
    fn item_from_snbt(&self, _: &str) -> Option<mod_api::ItemStack> {
        None
    }
    fn item_to_json(
        &self,
        _: Option<&mod_api::ItemStack>,
    ) -> Result<String, mod_api::ItemJsonError> {
        Err(mod_api::ItemJsonError::Unavailable)
    }
    fn item_from_json(
        &self,
        _: &str,
    ) -> Result<Option<mod_api::ItemStack>, mod_api::ItemJsonError> {
        Err(mod_api::ItemJsonError::Unavailable)
    }
    fn creative_tabs(
        &mut self,
        _: mod_api::CreativeTabPermissions,
    ) -> Result<std::sync::Arc<mod_api::CreativeModeTabs>, mod_api::CreativeTabReadError> {
        Err(mod_api::CreativeTabReadError::Unavailable)
    }
    fn built_creative_tabs(
        &self,
    ) -> Result<Option<std::sync::Arc<mod_api::CreativeModeTabs>>, mod_api::CreativeTabReadError>
    {
        Err(mod_api::CreativeTabReadError::Unavailable)
    }
}
impl mod_api::prelude::KeysHost for ChunkSendHost<'_> {
    fn block_key(&self, id: &str) -> Option<mod_api::BlockKey> {
        mod_api::__private::block_key(id)
    }
    fn effect_key(&self, id: &str) -> Option<mod_api::EffectKey> {
        mod_api::__private::effect_key(id)
    }
    fn biome(&self, _: &str) -> Result<mod_api::BiomeView<'_>, mod_api::BiomeKeyError> {
        Err(mod_api::BiomeKeyError::Unavailable)
    }
    fn game_event_key(&self, _: &str) -> Option<mod_api::GameEventKey> {
        None
    }
    fn registry_entry(&self, _: &str, _: &str) -> Option<mod_api::RegistryEntry> {
        None
    }
    fn visit_registry_entries(
        &self,
        _: &str,
        _: &mut dyn FnMut(&str) -> core::ops::ControlFlow<()>,
    ) -> Result<core::ops::ControlFlow<()>, mod_api::RegistryReadError> {
        Err(mod_api::RegistryReadError::Unavailable)
    }
    fn registry_entry_in_tag(&self, _: &mod_api::RegistryEntry, _: &str) -> Option<bool> {
        None
    }
    fn block_keys(&self) -> Vec<mod_api::BlockKey> {
        Vec::new()
    }
    fn item_keys(&self) -> Vec<mod_api::ItemKey> {
        Vec::new()
    }
    fn entity_type_keys(&self) -> Vec<mod_api::EntityTypeKey> {
        Vec::new()
    }
    fn menu_keys(&self) -> Vec<mod_api::MenuKey> {
        Vec::new()
    }
    fn enchantment_keys(&self) -> Vec<mod_api::EnchantmentKey> {
        Vec::new()
    }
    fn registry_protocol_id(
        &self,
        _: &mod_api::Identifier,
        _: &mod_api::Identifier,
    ) -> Option<i32> {
        None
    }
}
impl mod_api::prelude::BlockStatesHost for ChunkSendHost<'_> {
    fn fluid_key(&self, id: &str) -> Option<mod_api::FluidKey> {
        mod_api::__private::fluid_key(id)
    }
    fn block_state_id(&self, _: &str) -> Option<mod_api::BlockState> {
        None
    }
    fn block_state_string(&self, _: mod_api::BlockState) -> Option<String> {
        None
    }
    fn block_state_default(&self, _: mod_api::BlockKey) -> Option<mod_api::BlockState> {
        None
    }
    fn item_crafting_remainder(&self, _: &mod_api::ItemStack) -> Option<mod_api::ItemStack> {
        None
    }
    fn block_item(&self, _: mod_api::BlockKey) -> Option<mod_api::ItemKey> {
        None
    }
    fn item_block(&self, _: mod_api::ItemKey) -> Option<mod_api::BlockKey> {
        None
    }
}
