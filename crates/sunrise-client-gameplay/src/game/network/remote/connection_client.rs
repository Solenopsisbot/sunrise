//! The window's connection to a server, as the engine sees it: its record of the last server, the
//! hooks it calls as a connection starts, lets the player in and closes (`sunrise_hooks::connection`),
//! and the Disconnected screen's offer to connect again, which a crate above asks for
//! (`Hooks::retry`). With nothing asking, the screen is vanilla's `DisconnectedScreen`.
//!
//! A connection over the network is one session, from `connection_starts` until it closes, once,
//! in `connection_left` or `connection_ended`, whichever way: the player leaving, the game closing,
//! a transfer, the server, the connection or this client ending it. A world the window plays
//! itself never opens one.
use super::*;
use sunrise_client_lib::{multiplayer, title::Mode};
use sunrise_hooks::connection::{By, Ended, Left, Retry, Server, classify_key, classify_text};

/// Refusal returned when staging a configuration publication fails before commit.
pub(in crate::game) enum ConfigurationRefusal {
    Registry(String),
    DatapackVanillaValues(String),
}

/// The Disconnected screen's line about connecting again, while that screen shows.
pub(in crate::game) fn retry_slot(
    title: &mut Option<sunrise_client_lib::title::Title>,
) -> Option<&mut Option<String>> {
    match &mut title.as_mut()?.mode {
        Mode::Multiplayer(multiplayer::Screen::Disconnected { retry, .. }) => Some(retry),
        _ => None,
    }
}

#[cfg(feature = "client")]
impl crate::game::ClientGame<'_> {
    /// A stack to the server (`SetCreativeModeSlot`): the same component
    /// patch a Sunrise server sends its clients, with the registries' ids, so
    /// the server's echo doesn't hand back a bare item.
    pub fn to_network(&self, s: &Option<ItemStack>) -> Option<Stack> {
        self.to_network_projecting(s, &|_| ())
    }

    /// `ConnectScreen`'s Cancel: a server's (single player's server isn't
    /// joined through `ConnectScreen`), until the login is done.
    pub fn connect_cancel(
        &self,
        lp: &crate::game::ClientTurn,
        (w, h): (f32, f32),
    ) -> Option<(f32, f32)> {
        let r = self.client.remote.as_ref()?;
        (lp.common.pl.player.is_none() && !r.joined && self.client.integrated.is_none())
            .then(|| sunrise_client::level_loading::connect_cancel(w, h))
    }
    pub(in crate::game) fn connect_screen_press_child(
        &mut self,
        lp: &mut crate::game::ClientTurn,
        tag: u64,
    ) -> Result<bool> {
        if let Some(since) = self.client.remote.as_ref().and_then(|r| r.reconfiguring) {
            if tag == 0 && self.common.ticks.saturating_sub(since) >= 600 {
                self.play_audio_button_click(lp);
                self.leave_server(lp, None)?;
                return Ok(true);
            }
            return Ok(false);
        }
        if tag == 1 && self.connect_cancel(lp, self.gui_size()).is_some() {
            self.play_audio_button_click(lp);
            self.finish_leave_server(lp, None)?;
            return Ok(true);
        }
        Ok(false)
    }
    /// A click on `ConnectScreen`: Cancel aborts the connection
    /// (`connect.aborted`) and goes back. Escape does nothing there
    /// (`shouldCloseOnEsc` is false).
    pub fn connect_screen_click(&mut self, lp: &mut crate::game::ClientTurn) -> Result<bool> {
        // ServerReconfigScreen's Disconnect, once it is active.
        if let Some(since) = self.client.remote.as_ref().and_then(|r| r.reconfiguring) {
            let (_, (x, y)) = self.reconfigure_layout(self.gui_size());
            if self.common.ticks.saturating_sub(since) >= 600
                && sunrise_client::ui::hovered(self.client.cursor, x, y, 150.0, 20.0)
            {
                self.play_audio_button_click(lp);
                self.leave_server(lp, None)?;
                return Ok(true);
            }
            return Ok(false);
        }
        let Some((x, y)) = self.connect_cancel(lp, self.gui_size()) else {
            return Ok(false);
        };
        if sunrise_client::ui::hovered(self.client.cursor, x, y, 200.0, 20.0) {
            self.play_audio_button_click(lp);
            // ConnectScreen Cancel aborts the pending connection and returns to
            // its parent screen without calling Minecraft.disconnect.
            self.finish_leave_server(lp, None)?;
            return Ok(true);
        }
        Ok(false)
    }
    /// Leave the title for a server (ConnectScreen): an empty world fed by the connection.
    pub(in crate::game) fn connect_server(
        &mut self,
        lp: &mut crate::game::ClientTurn,
        address: &str,
        name: &str,
    ) -> Result<()> {
        self.connect_server_with_options(lp, address, name, None, false, false, None)
    }
    /// `ConnectScreen.startConnecting`: keep LAN discovery's server kind through loading.
    pub fn connect_server_with_options(
        &mut self,
        lp: &mut crate::game::ClientTurn,
        address: &str,
        name: &str,
        cookies: Option<sunrise_client_lib::net::Cookies>,
        lan: bool,
        realm: bool,
        list_name: Option<&str>,
    ) -> Result<()> {
        sunrise_gameplay_common::game::world_preload::world_data_used();
        if self.defer_world_entry(
            lp,
            crate::game::PendingWorldEntry::Server {
                address: address.to_owned(),
                name: name.to_owned(),
                list_name: list_name.map(str::to_owned),
                cookies: cookies.clone(),
                lan,
                realm,
            },
        )? {
            return Ok(());
        }
        self.common.join_world_rest()?;
        self.client_logging_out(lp);
        if let Err(error) =
            self.join_server(lp, address, name, None, cookies, lan, realm, list_name)
        {
            log::warn!("Sunrise: could not join server: {error}");
            let skip = self.client.settings.file.bool("skipMultiplayerWarning");
            match &mut self.client.title.0 {
                Some(title) => {
                    title.skip_multiplayer_warning = skip;
                    title.failed(error);
                }
                None => {
                    let mut title = self
                        .new_title(std::env::current_dir()?.join("saves"))
                        .with_user(|| self.common.options.player_name());
                    title.skip_multiplayer_warning = skip;
                    title.failed(error);
                    self.show_title(lp, title);
                }
            }
            self.capture(lp, false);
        }
        Ok(())
    }
    /// The open network connection ended without the player leaving (`Hooks::ended`), before
    /// the Disconnected screen shows; nothing when none is open. The crates are asked once
    /// whether to connect again (`Hooks::retry`), and that screen acts on the answer
    /// (`offer_retry`); the last server is forgotten unless something will connect there again.
    pub(in crate::game::client_side) fn connection_ended(
        &mut self,
        reason: &str,
        key: Option<&str>,
        by: By,
    ) {
        if !std::mem::take(&mut self.client.connection_open) {
            return;
        }
        let kind = disconnect_kind(key, reason, by);
        let due = self.reconnect_due(kind);
        self.client.pending_disconnect = Some(crate::game::client_side::PendingDisconnect {
            server: self.client.last_connection.clone(),
            kind,
            transfer: self.client.connection_transfer,
            due,
        });
        self.client.disconnect_owner = None;
        sunrise_hooks::engine::ended(&Ended::new(reason, key, by));
        self.client.pending_retry = sunrise_hooks::engine::retry();
        if self.client.pending_retry.is_none() {
            self.client.last_connection = None;
        }
    }
    /// The server let the player in (`Hooks::joined`); nothing for a world the window plays
    /// itself, whose session joins the same way.
    pub(in crate::game::client_side) fn connection_joined(&mut self) {
        if !self.client.connection_open {
            return;
        }
        self.client.reconnect_attempts.2 = Some(std::time::Instant::now());
        sunrise_hooks::engine::joined();
    }
    /// The open network connection closes without being lost (`Hooks::left`). Nothing when
    /// none is open: it closed already, or the window plays its own world.
    pub(in crate::game) fn connection_left(&mut self, how: Left) {
        if !std::mem::take(&mut self.client.connection_open) {
            return;
        }
        // Leaving shows no Disconnected screen, so no owner binds and any stale one dies.
        self.client.pending_disconnect = None;
        self.client.disconnect_owner = None;
        self.client.connection_transfer = false;
        self.client.last_connection = None;
        sunrise_hooks::engine::left(how);
    }
    /// A connection to `address` as `name` starts over the network (`Hooks::connecting`). One
    /// still open closes first, as the player leaving it.
    pub fn connection_starts(&mut self, address: &str, name: &str, lan: bool) {
        self.connection_left(Left::Disconnected);
        self.client.pending_disconnect = None;
        self.client.disconnect_owner = None;
        self.client.connection_transfer = false;
        self.client.pending_retry = None;
        self.client.retry_due = None;
        let server = Server::new(address, name, lan);
        sunrise_hooks::engine::connecting(&server);
        self.client.last_connection = Some(server);
        self.client.connection_open = true;
    }
    /// Once a frame while the Disconnected screen offers to connect again: the connection due
    /// from the last answer, else the crates' answer now (its line, the connection, or nothing
    /// any more). Cancelled or left, the offer and its due connection go. An online-mode server
    /// gets the signed-in account again: `connect_server` takes it from `auth::current()`, held
    /// in memory for the whole run (the launcher's session file is gone after the first read).
    pub(in crate::game::client_side) fn follow_retry(
        &mut self,
        lp: &mut crate::game::ClientTurn,
    ) -> Result<()> {
        // Zero work unsubscribed: no owner or nothing queued returns before any clone.
        let queued = self
            .client
            .disconnect_owner
            .as_ref()
            .is_some_and(|owner| owner.queued.get());
        if queued {
            let owner = self.client.disconnect_owner.as_ref().unwrap();
            owner.queued.set(false);
            if let (Some(slot), Some(server)) =
                (retry_slot(&mut self.client.title.0), owner.server.clone())
                && slot.is_none()
            {
                *slot = Some(String::new());
                self.client.retry_due = Some(server);
            }
        }
        if retry_slot(&mut self.client.title.0).is_none_or(|slot| slot.is_none()) {
            self.client.retry_due = None;
            return Ok(());
        }
        let answer = match self.client.retry_due.take() {
            Some(server) => Some(Retry::Now(server)),
            None => sunrise_hooks::engine::retry(),
        };
        let Some(slot) = retry_slot(&mut self.client.title.0) else {
            return Ok(());
        };
        let server = match answer {
            Some(Retry::Wait(line)) => {
                *slot = Some(line);
                return Ok(());
            }
            Some(Retry::Now(server)) => server,
            // Nothing asks any more.
            _ => {
                *slot = None;
                return Ok(());
            }
        };
        *slot = None;
        let realm =
            self.client.realm_session && self.server_address() == Some(server.address.as_str());
        self.connect_server_with_options(
            lp,
            &server.address,
            &server.name,
            None,
            server.lan,
            realm,
            None,
        )
    }
    // handle_command_suggestions: remote/commands.rs
    /// The Disconnected screen just shown offers to connect again when the answer to the
    /// connection's end asked to: its line, or the connection on the next frame (`follow_retry`)
    /// when it is due at once.
    pub(in crate::game::client_side) fn offer_retry(&mut self) {
        let Some(answer) = self.client.pending_retry.take() else {
            return;
        };
        if retry_slot(&mut self.client.title.0).is_none() {
            return;
        }
        let line = match answer {
            Retry::Wait(line) => line,
            Retry::Now(server) => {
                self.client.retry_due = Some(server);
                String::new()
            }
            // An answer this engine doesn't know: no offer.
            _ => return,
        };
        if let Some(server) = &self.client.last_connection {
            let address = sunrise_client_lib::net::shown_address(&server.address);
            log::info!("Sunrise: offering to connect to {address} again: {line}");
        }
        if let Some(slot) = retry_slot(&mut self.client.title.0) {
            *slot = Some(line);
        }
    }
    /// The server this window connected to last over the network: while connected, and after a
    /// lost connection while the Disconnected screen may connect there again.
    pub(in crate::game::client_side) fn server_address(&self) -> Option<&str> {
        let server = self.client.last_connection.as_ref();
        server.map(|server| server.address.as_str())
    }
    /// That server was found on the local network.
    pub(in crate::game::client_side) fn server_is_lan(&self) -> bool {
        self.client
            .last_connection
            .as_ref()
            .is_some_and(|server| server.lan)
    }
    /// Build the client enchantment table in the server's registry order, using local definitions
    /// only for known-pack entries without data. Bind holder sets against server-synchronized
    /// registries and tags, including when `UpdateTags` updates membership.
    pub(in crate::game) fn bind_remote_enchantments(
        &self,
        registries: &Dynamic,
        builtin: Option<&sunrise_protocol::registry::Builtin>,
    ) -> Result<Option<Arc<sunrise_items::enchant::Enchantments>>> {
        let Some(registry_entries) = registries.registries.get("minecraft:enchantment") else {
            return Ok(None);
        };
        let mut entries: Vec<(String, Option<serde_json::Value>)> = registry_entries
            .iter()
            .map(|(name, data)| {
                (
                    name.clone(),
                    data.as_ref()
                        .map(sunrise_game_data::scoreboard::tag_to_json),
                )
            })
            .collect();
        let enchantment_tags: std::collections::HashMap<String, Vec<String>> = registries
            .tags
            .get("minecraft:enchantment")
            .map(|tags| {
                tags.iter()
                    .map(|(tag, members)| {
                        let resolved = members
                            .iter()
                            .filter_map(|&id| {
                                usize::try_from(id)
                                    .ok()
                                    .and_then(|idx| registry_entries.get(idx))
                                    .map(|(name, _)| name.clone())
                            })
                            .collect();
                        (tag.clone(), resolved)
                    })
                    .collect()
            })
            .unwrap_or_default();
        if entries
            .iter()
            .filter_map(|(_, value)| value.as_ref())
            .any(sunrise_items::enchant::HolderSetBinding::needed)
        {
            let items: Vec<String> = builtin
                .and_then(|b| b.get("minecraft:item"))
                .map(|ids| ids.names.clone())
                .unwrap_or_default();
            let enchantments: Vec<String> = registry_entries
                .iter()
                .map(|(name, _)| name.clone())
                .collect();
            let item_tags: std::collections::HashMap<String, Vec<String>> = builtin
                .and_then(|b| b.get("minecraft:item"))
                .zip(registries.tags.get("minecraft:item"))
                .map(|(ids, tags)| {
                    tags.iter()
                        .map(|(tag, members)| {
                            let resolved = members
                                .iter()
                                .filter_map(|&id| ids.name(id).map(str::to_owned))
                                .collect();
                            (tag.clone(), resolved)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let binding = sunrise_items::enchant::HolderSetBinding::from_synced(
                items,
                enchantments,
                item_tags,
                enchantment_tags.clone(),
            );
            for (id, value) in &mut entries {
                if let Some(value) = value
                    && sunrise_items::enchant::HolderSetBinding::needed(value)
                {
                    binding
                        .bind(id, value)
                        .map_err(|error| format!("refused enchantment registry: {error}"))?;
                }
            }
        }
        let table = self
            .stations()
            .enchantments
            .with_synced_registry(entries, enchantment_tags.into_iter().collect::<Vec<_>>())
            .map_err(|error| format!("refused enchantment registry: {error}"))?;
        Ok(Some(Arc::new(table)))
    }

    pub fn set_registries(
        &mut self,
        lp: &mut crate::game::ClientTurn,
        registries: Arc<Dynamic>,
    ) -> Result<()> {
        let builtin = self.client.remote.as_ref().map(|r| r.builtin.as_ref());
        let enchantments = self.bind_remote_enchantments(&registries, builtin)?;
        let world_biomes = if self.client.integrated.is_none() {
            Some(
                registries
                    .registries
                    .get(BIOME_REGISTRY)
                    .map(|list| client_biomes(self.common.res.biomes(), list))
                    .transpose()
                    .map_err(|error| format!("refused biome registry: {error}"))?
                    .flatten()
                    .map(Arc::new)
                    .unwrap_or_else(|| self.common.res.biomes().clone()),
            )
        } else {
            None
        };
        // The trims render from the registries the server sent, in its sync order.
        self.client
            .armor_stand_assets
            .0
            .trims
            .set_synced(&registries)
            .map_err(|error| format!("refused trim registry: {error}"))?;
        // Bind a per-session biome pair so client biome-color mods never mutate `pack.context`.
        if let Some(table) = world_biomes {
            self.common.world_biomes_base = Some(table.clone());
            self.common.world_biomes = Some(table);
            let context = self.worker_context();
            self.client
                .streaming
                .reload_resources(&mut lp.common.lv.world, context);
        }
        let biomes: Vec<u16> = registries
            .registries
            .get(BIOME_REGISTRY)
            .map(|list| {
                list.iter()
                    .map(|(name, _)| world_biomes!(self).id(name))
                    .collect()
            })
            .unwrap_or_default();
        let variants = Arc::new(
            sunrise_sim::mobs::variants::VariantTables::from_synced(
                &registries,
                self.common.res.variants(),
            )
            .map_err(|error| format!("refused variant registries: {error}"))?,
        );
        let biome_keys = registries.registries.get(BIOME_REGISTRY).map(|list| {
            let keys = list
                .iter()
                .filter_map(|(name, _)| mod_api::__private::parse_registered_biome_key(name).ok());
            Arc::new(mod_api::__private::BiomeKeys::new(
                sunrise_gameplay_common::game::world_entry::next_biome_keys_session(),
                keys,
            ))
        });
        if let Some(r) = self.client.remote.as_mut() {
            r.enchantments = enchantments;
            let bits = ceil_log2(biomes.len());
            let column = r.chunk_format.layout();
            r.chunk_format =
                Arc::new(ChunkFormat::new(&r.dimension, biomes, bits).in_column(column));
            r.registries = registries;
            r.refresh_fire_damage();
            r.variants = variants;
            r.biome_keys = biome_keys;
            r.resolve_clocks();
            r.level_environments.clear();
            self.install_server_items();
            self.reset_creative_contents();
            self.refresh_creative_search_tags();
        }
        Ok(())
    }

    /// Stage registries, tag generation, mod tag tables, parts, trims and datapack values before one atomic commit.
    pub(in crate::game) fn publish_configured_registries(
        &mut self,
        lp: &mut crate::game::ClientTurn,
        registries: Arc<Dynamic>,
        mut datapacks: sunrise_sim::datapack_net::Receiver,
        custom_registries: sunrise_sim::custom_registry_net::SyncedCustomRegistries,
    ) -> std::result::Result<(), ConfigurationRefusal> {
        let Some(builtin) = self.client.remote.as_ref().map(|r| Arc::clone(&r.builtin)) else {
            return Ok(());
        };
        let enchantments = self
            .bind_remote_enchantments(&registries, Some(&builtin))
            .map_err(|error| ConfigurationRefusal::Registry(error.to_string()))?;
        let world_biomes = if self.client.integrated.is_none() {
            Some(
                registries
                    .registries
                    .get(BIOME_REGISTRY)
                    .map(|list| client_biomes(self.common.res.biomes(), list))
                    .transpose()
                    .map_err(|error| {
                        ConfigurationRefusal::Registry(format!("refused biome registry: {error}"))
                    })?
                    .flatten()
                    .map(Arc::new)
                    .unwrap_or_else(|| self.common.res.biomes().clone()),
            )
        } else {
            None
        };
        let biome_table = world_biomes.as_ref().unwrap_or_else(|| world_biomes!(self));
        let biomes: Vec<u16> = registries
            .registries
            .get(BIOME_REGISTRY)
            .map(|list| list.iter().map(|(name, _)| biome_table.id(name)).collect())
            .unwrap_or_default();
        let variants = Arc::new(
            sunrise_sim::mobs::variants::VariantTables::from_synced(
                &registries,
                self.common.res.variants(),
            )
            .map_err(|error| {
                ConfigurationRefusal::Registry(format!("refused variant registries: {error}"))
            })?,
        );
        let biome_keys = registries.registries.get(BIOME_REGISTRY).map(|list| {
            let keys = list
                .iter()
                .filter_map(|(name, _)| mod_api::__private::parse_registered_biome_key(name).ok());
            Arc::new(mod_api::__private::BiomeKeys::new(
                sunrise_gameplay_common::game::world_entry::next_biome_keys_session(),
                keys,
            ))
        });
        let generation =
            crate::game::client_side::remote_tags::bind_valid_generation(&builtin, &registries)
                .map_err(ConfigurationRefusal::Registry)?;
        let tables = self
            .stage_remote_tag_tables(&builtin, &registries)
            .map_err(ConfigurationRefusal::Registry)?;
        let fallback_parts = match &tables {
            crate::game::client_side::remote_tags::StagedTables::Bound { .. } => None,
            _ => Some(
                self.prepare_parts(self.items())
                    .map_err(|error| ConfigurationRefusal::Registry(error.to_string()))?,
            ),
        };
        let bound_datapacks = if let Some(received) = datapacks.received().cloned() {
            let previous_registries = self
                .client
                .remote
                .as_mut()
                .map(|r| std::mem::replace(&mut r.registries, Arc::clone(&registries)));
            let previous_biomes = world_biomes
                .as_ref()
                .map(|table| self.common.world_biomes.replace(table.clone()));
            let bound = self.bind_client_datapack_set(&received);
            if let Some(previous) = previous_biomes {
                self.common.world_biomes = previous;
            }
            if let (Some(r), Some(previous)) = (self.client.remote.as_mut(), previous_registries) {
                r.registries = previous;
            }
            Some(
                bound.map_err(|error| {
                    ConfigurationRefusal::DatapackVanillaValues(error.to_string())
                })?,
            )
        } else {
            None
        };
        self.client
            .armor_stand_assets
            .0
            .trims
            .set_synced(&registries)
            .map_err(|error| {
                ConfigurationRefusal::Registry(format!("refused trim registry: {error}"))
            })?;
        if let Some(table) = world_biomes {
            self.common.world_biomes_base = Some(table.clone());
            self.common.world_biomes = Some(table);
            let context = self.worker_context();
            self.client
                .streaming
                .reload_resources(&mut lp.common.lv.world, context);
        }
        if let Some(r) = self.client.remote.as_mut() {
            r.custom_registries = custom_registries;
            r.enchantments = enchantments;
            let bits = ceil_log2(biomes.len());
            let column = r.chunk_format.layout();
            r.chunk_format =
                Arc::new(ChunkFormat::new(&r.dimension, biomes, bits).in_column(column));
            r.registries = registries;
            r.refresh_fire_damage();
            r.variants = variants;
            r.biome_keys = biome_keys;
            r.resolve_clocks();
            r.level_environments.clear();
            r.tag_generation = Some(generation);
            r.configured_tags_published = true;
            if let Some((set, values)) = bound_datapacks {
                datapacks.replace_received(set);
                r.datapacks = datapacks;
                r.datapack_vanilla_values = values;
            } else {
                r.datapacks = datapacks;
                r.datapack_vanilla_values = None;
            }
        }
        self.install_server_items();
        self.reset_creative_contents();
        self.refresh_creative_search_tags();
        if let Some(parts) = fallback_parts {
            self.install_parts(lp, parts);
        }
        self.publish_remote_tag_tables(lp, tables);
        self.refresh_tag_meshing(lp);
        Ok(())
    }
}

use sunrise_gameplay_common::game::tables::GameItems as _;

use sunrise_gameplay_common::game::tables::WorldTablesExt as _;

use sunrise_gameplay_common::game::native_hooks::build_creative_mode_tab_contents::GameHooks as _;

/// The shared Extras backoff delays in seconds, capped at five attempts.
pub(in crate::game) const RECONNECT_DELAYS: [u64; 5] = [5, 10, 20, 40, 60];
/// Staying connected this long counts the next drop as fresh, as Extras does.
const RECONNECT_STABLE: std::time::Duration = std::time::Duration::from_secs(60);

impl crate::game::ClientGame<'_> {
    /// When a mod reconnect may queue for this disconnect, under the shared policy.
    fn reconnect_due(&mut self, kind: mod_api::ClientDisconnectKind) -> Option<std::time::Instant> {
        use mod_api::ClientDisconnectKind as Kind;
        if !matches!(kind, Kind::ServerClosed | Kind::NetworkError)
            || self.client.connection_transfer
        {
            return None;
        }
        let address = self.client.last_connection.as_ref()?.address.clone();
        let (tracked, attempts, joined) = &mut self.client.reconnect_attempts;
        if tracked.as_deref() != Some(address.as_str()) {
            *tracked = Some(address);
            *attempts = 0;
        }
        if joined
            .take()
            .is_some_and(|t| t.elapsed() >= RECONNECT_STABLE)
        {
            *attempts = 0;
        }
        let delay = RECONNECT_DELAYS.get(*attempts)?;
        *attempts += 1;
        Some(std::time::Instant::now() + std::time::Duration::from_secs(*delay))
    }
}

/// Why a connection ended, aligned with the retry policy classification.
fn disconnect_kind(key: Option<&str>, reason: &str, by: By) -> mod_api::ClientDisconnectKind {
    use mod_api::ClientDisconnectKind as Kind;
    match key.and_then(classify_key) {
        Some(kind) if kind.may_retry() => return Kind::ServerClosed,
        Some(_) => return Kind::Kicked,
        None => {}
    }
    match (by, classify_text(reason)) {
        (By::Connection | By::Server, Some(kind)) if !kind.may_retry() => Kind::Kicked,
        (By::Connection, _) => Kind::NetworkError,
        (By::Server, Some(_)) => Kind::ServerClosed,
        _ => Kind::Other,
    }
}

#[cfg(test)]
mod disconnect_kind_tests {
    use super::{By, disconnect_kind};
    use mod_api::ClientDisconnectKind as Kind;

    #[test]
    fn a_refusal_in_plain_words_is_kicked_whoever_reports_it() {
        for reason in [
            "You logged in from another location",
            "This server is in online mode.",
            "Sign in with your Microsoft account",
            "Invalid server address",
            "Failed to log in: Invalid session (Try restarting your game)",
            "Multiplayer is disabled.",
            "Failed to verify username!",
        ] {
            for by in [By::Connection, By::Server] {
                assert_eq!(disconnect_kind(None, reason, by), Kind::Kicked, "{reason}");
            }
        }
    }

    #[test]
    fn every_shared_rule_decides_the_kind() {
        use sunrise_hooks::connection::END_RULES;
        for rule in END_RULES {
            let (keyed, lost) = if rule.kind.may_retry() {
                (Kind::ServerClosed, Kind::NetworkError)
            } else {
                (Kind::Kicked, Kind::Kicked)
            };
            if let Some(key) = rule.key {
                for by in [By::Connection, By::Server, By::Client] {
                    assert_eq!(disconnect_kind(Some(key), "x", by), keyed, "{key}");
                }
            }
            if let Some(phrase) = rule.phrase {
                assert_eq!(disconnect_kind(None, phrase, By::Server), keyed, "{phrase}");
                assert_eq!(
                    disconnect_kind(None, phrase, By::Connection),
                    lost,
                    "{phrase}"
                );
                assert_eq!(disconnect_kind(None, phrase, By::Client), Kind::Other);
            }
        }
    }

    #[test]
    fn disconnect_kind_classifies() {
        assert_eq!(
            disconnect_kind(Some("multiplayer.disconnect.kicked"), "x", By::Server),
            Kind::Kicked
        );
        assert_eq!(
            disconnect_kind(None, "You are banned", By::Server),
            Kind::Kicked
        );
        assert_eq!(
            disconnect_kind(
                Some("multiplayer.disconnect.server_shutdown"),
                "x",
                By::Server
            ),
            Kind::ServerClosed
        );
        assert_eq!(
            disconnect_kind(Some("multiplayer.disconnect.server_full"), "x", By::Server),
            Kind::ServerClosed
        );
        assert_eq!(
            disconnect_kind(None, "The server is full!", By::Server),
            Kind::ServerClosed
        );
        assert_eq!(disconnect_kind(None, "Go away", By::Server), Kind::Other);
        assert_eq!(
            disconnect_kind(None, "timed out", By::Connection),
            Kind::NetworkError
        );
        assert_eq!(disconnect_kind(None, "declined", By::Client), Kind::Other);
    }
}
