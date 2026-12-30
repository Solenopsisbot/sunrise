use sunrise_gameplay_common::game::api_values::{TryIntoApi, TryIntoEngine};
use sunrise_items::items::ItemStack as EngineStack;

impl crate::game::ServerGame<'_> {
    pub(in crate::game) fn api_grindstone_place(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        player: u128,
        entity: i32,
        pos: [i32; 3],
        inputs: [Option<&EngineStack>; 3],
        cancel: &mut bool,
    ) -> sunrise_sim::menu::GrindstonePlaceEdits {
        use mod_api::item::menu::{GrindstonePlaceEdits, GrindstonePlaceInputs};

        let Ok([top, bottom, vanilla_output]) = inputs.try_into_api() else {
            return Default::default();
        };
        let inputs = GrindstonePlaceInputs {
            top: top.as_ref(),
            bottom: bottom.as_ref(),
            vanilla_output: vanilla_output.as_ref(),
        };
        let mut edits = GrindstonePlaceEdits {
            output: None,
            xp: -1,
        };
        let tx_depth = self.common.transactions.len();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.native_grindstone_place(lp, player, entity, pos, &inputs, &mut edits, cancel);
        }))
        .is_err();
        self.abort_abandoned_transactions(lp, tx_depth);
        if panicked {
            log::error!("grindstone_place: listener panicked at {pos:?}");
            *cancel = false;
            return Default::default();
        }
        if *cancel {
            return Default::default();
        }
        let xp = edits.xp.max(-1);
        let output = match edits.output.try_into_engine(self.items()) {
            Ok(output) => output,
            Err(err) => {
                log::warn!(
                    "grindstone_place: ignoring invalid output replacement at {pos:?}: {err:?}"
                );
                None
            }
        };
        sunrise_sim::menu::GrindstonePlaceEdits { output, xp }
    }
    pub(in crate::game) fn api_grindstone_take(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        player: u128,
        entity: i32,
        pos: [i32; 3],
        take: &sunrise_sim::menu::PendingGrindstoneTake,
        cancel: &mut bool,
    ) -> sunrise_sim::menu::GrindstoneTakeEdits {
        use mod_api::item::menu::{GrindstoneTakeEdits, GrindstoneTakeInputs};

        let initial_xp = if take.xp >= 0 {
            take.xp
        } else {
            let amount = take.vanilla_amount(&self.menu_env(
                lp,
                &sunrise_gameplay_common::game::SideGame::at_ref(&*self, lp),
            ));
            self.journal_level_random(lp);
            sunrise_sim::stations::grindstone_xp_roll(amount, lp.common.lv.world.random.get_mut())
                as i32
        };
        let Ok([top, bottom]) = [take.top.as_ref(), take.bottom.as_ref()].try_into_api() else {
            return sunrise_sim::menu::GrindstoneTakeEdits::initial(initial_xp);
        };
        let inputs = GrindstoneTakeInputs {
            top: top.as_ref(),
            bottom: bottom.as_ref(),
        };
        let mut edits = GrindstoneTakeEdits {
            xp: initial_xp,
            new_top: None,
            new_bottom: None,
        };
        let tx_depth = self.common.transactions.len();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.native_grindstone_take(lp, player, entity, pos, &inputs, &mut edits, cancel);
        }))
        .is_err();
        self.abort_abandoned_transactions(lp, tx_depth);
        if panicked {
            log::error!("grindstone_take: listener panicked at {pos:?}");
            *cancel = false;
            return sunrise_sim::menu::GrindstoneTakeEdits::initial(initial_xp);
        }
        if *cancel {
            return sunrise_sim::menu::GrindstoneTakeEdits::initial(initial_xp);
        }
        let new_top = match edits.new_top.try_into_engine(self.items()) {
            Ok(stack) => stack,
            Err(err) => {
                log::warn!("grindstone_take: ignoring invalid top remainder at {pos:?}: {err:?}");
                None
            }
        };
        let new_bottom = match edits.new_bottom.try_into_engine(self.items()) {
            Ok(stack) => stack,
            Err(err) => {
                log::warn!(
                    "grindstone_take: ignoring invalid bottom remainder at {pos:?}: {err:?}"
                );
                None
            }
        };
        sunrise_sim::menu::GrindstoneTakeEdits {
            xp: edits.xp,
            new_top,
            new_bottom,
        }
    }
}

/// Cached send-boundary config so steady-state send passes refresh with zero allocations.
pub(in crate::game) struct SendConfigCache {
    config: sunrise_sim::lan::chunks::ModSendConfig,
    settings_raw: sunrise_gameplay_common::game::native_hooks::mod_settings::SharedSettings,
    wanted_disabled: Vec<String>,
    code_switches: Option<std::sync::Arc<sunrise_gameplay_common::game::mods::CodeSwitches>>,
    required_builtins: Vec<String>,
    restart_bound_hosts: Vec<String>,
}

fn set_matches_slice(set: &std::collections::BTreeSet<String>, cached: &[String]) -> bool {
    set.len() == cached.len() && set.iter().zip(cached.iter()).all(|(a, b)| a == b)
}

fn opt_arc_eq<T>(a: &Option<std::sync::Arc<T>>, b: &Option<std::sync::Arc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

impl crate::game::ServerGame<'_> {
    /// Dispatch `block_entity_update_tag` (`BlockEntity.getUpdateTag`) with a stack `ChunkSendHost`.
    pub(in crate::game::server_side) fn api_block_entity_update_tag(
        pos: [i32; 3],
        entity: &sunrise_level::containers::ModBlockEntity,
        boundary: sunrise_sim::lan::chunks::ModSendBoundary<'_>,
        tag: &mut Option<sunrise_core::nbt::Compound>,
    ) {
        if !mod_api::__private::has_part_hook(mod_api::HookId::BlockEntityUpdateTag) {
            return;
        }
        let data =
            sunrise_gameplay_common::game::native_hooks::ResidentReadBlockEntity::stored(entity);
        let host = sunrise_gameplay_common::game::native_hooks::ChunkSendHost::from_send_boundary(
            boundary,
        );
        sunrise_gameplay_common::game::native_hooks::NativeHookHost { host: &host }
            .native_block_entity_update_tag(
                pos,
                mod_api::BlockEntityDataView::new(&data),
                boundary.pass.level,
                tag,
            );
    }

    /// Plain `Copy` pass state for `block_entity_update_tag` in the active turn, or `None` if unsubscribed.
    pub(in crate::game) fn encoder_send_level(
        &self,
        lp: &crate::game::server_side::ServerTurn,
    ) -> Option<sunrise_sim::lan::chunks::ModSendLevel> {
        if !mod_api::__private::has_part_hook(mod_api::HookId::BlockEntityUpdateTag) {
            return None;
        }
        let epoch = self.common.native_lifecycle.epoch()?;
        let level = self.level_ref(epoch, lp.common.lv.dim().key());
        Some(sunrise_sim::lan::chunks::ModSendLevel {
            level,
            game_time: self.common.level_data.game_time,
            day_time: self.common.day_time(&lp.common.lv),
            tick_frozen: self.common.clock.frozen(),
            server_tick_deadline: self.server.server_tick_deadline,
        })
    }

    /// Refresh the cached read-only host config only when config, settings, or mod switches changed.
    fn refresh_send_config_cache(&mut self) {
        let wanted = &self.server.settings.mods.disabled;
        let mods = &self.common.mods;
        let dist = sunrise_level::runtime_env::runtime_environment::try_get().map_or_else(
            || {
                if self.common.options.execution_role
                    == sunrise_gameplay_common::execution_role::ExecutionRole::DedicatedServer
                {
                    mod_api::Dist::DedicatedServer
                } else {
                    mod_api::Dist::Client
                }
            },
            |env| env.dist(),
        );
        if let Some(cache) = self.server.mod_send_config.as_mut() {
            cache.config.dist = dist;
            if !std::sync::Arc::ptr_eq(&cache.config.config_dir, &self.common.config_root) {
                cache.config.config_dir = self.common.config_root.clone();
            }
            if !std::sync::Arc::ptr_eq(&cache.settings_raw, &self.common.native_settings) {
                cache.settings_raw = self.common.native_settings.clone();
                cache.config.settings = Some(std::sync::Arc::new(
                    sunrise_gameplay_common::game::native_hooks::SendSettingsLookup(
                        self.common.native_settings.clone(),
                    ),
                ));
            }
            let switches_same = set_matches_slice(wanted, &cache.wanted_disabled)
                && opt_arc_eq(&mods.code_switches, &cache.code_switches)
                && set_matches_slice(&mods.required_builtins, &cache.required_builtins)
                && set_matches_slice(&mods.restart_bound_hosts, &cache.restart_bound_hosts);
            if !switches_same {
                let (effective, _) = mods.reconcile_code_switches(wanted);
                cache.config.disabled_mods =
                    effective.into_iter().map(String::into_boxed_str).collect();
                cache.wanted_disabled = wanted.iter().cloned().collect();
                cache.code_switches = mods.code_switches.clone();
                cache.required_builtins = mods.required_builtins.iter().cloned().collect();
                cache.restart_bound_hosts = mods.restart_bound_hosts.iter().cloned().collect();
            }
            return;
        }
        let (effective, _) = mods.reconcile_code_switches(wanted);
        let settings: std::sync::Arc<dyn sunrise_sim::lan::chunks::ModSettingLookup> =
            std::sync::Arc::new(
                sunrise_gameplay_common::game::native_hooks::SendSettingsLookup(
                    self.common.native_settings.clone(),
                ),
            );
        self.server.mod_send_config = Some(SendConfigCache {
            config: sunrise_sim::lan::chunks::ModSendConfig {
                dist,
                config_dir: self.common.config_root.clone(),
                disabled_mods: effective.into_iter().map(String::into_boxed_str).collect(),
                settings: Some(settings),
            },
            settings_raw: self.common.native_settings.clone(),
            wanted_disabled: wanted.iter().cloned().collect(),
            code_switches: mods.code_switches.clone(),
            required_builtins: mods.required_builtins.iter().cloned().collect(),
            restart_bound_hosts: mods.restart_bound_hosts.iter().cloned().collect(),
        });
    }

    /// Refresh a detached/borrowed encoder's send level and shared host config before encoding.
    pub(in crate::game) fn sync_chunk_encoder_send_level(
        &mut self,
        lp: &crate::game::server_side::ServerTurn,
        encoder: &mut sunrise_sim::lan::chunks::ChunkEncoder,
    ) {
        let Some(send) = self.encoder_send_level(lp) else {
            return;
        };
        self.refresh_send_config_cache();
        encoder.set_send_level(send);
        if let Some(cache) = self.server.mod_send_config.as_ref() {
            encoder.sync_send_config(&cache.config);
        }
    }

    /// Refresh the LAN encoder's send level and shared host config before a send pass.
    pub fn sync_encoder_send_level(&mut self, lp: &crate::game::server_side::ServerTurn) {
        if self.server.lan.is_none() {
            return;
        }
        let Some(send) = self.encoder_send_level(lp) else {
            return;
        };
        self.refresh_send_config_cache();
        if let Some(host) = self.server.lan.as_mut() {
            host.hub.encoder.set_send_level(send);
            if let Some(cache) = self.server.mod_send_config.as_ref() {
                host.hub.encoder.sync_send_config(&cache.config);
            }
        }
    }
}

use sunrise_gameplay_common::game::tables::GameItems as _;

use sunrise_gameplay_common::game::tables::WorldTablesExt as _;

use sunrise_gameplay_common::game::transactions::TransactionsGameExt as _;
