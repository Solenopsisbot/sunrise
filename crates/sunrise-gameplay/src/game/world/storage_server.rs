use crate::game::ServerGame;
use sunrise_core::nbt::Tag;
use sunrise_core::random::RandomSource;
use sunrise_game_data::text::Text;
use sunrise_gameplay_common::chests::facing_step;
use sunrise_gameplay_common::chests::is_shulker_box;
use sunrise_gameplay_common::game::LevelEntities;
use sunrise_gameplay_common::game::api_values::{TryIntoApi, TryIntoEngine};
use sunrise_gameplay_common::game::block_items::BlockItemsGameExt1;
use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1;
use sunrise_gameplay_common::game::native_level_signals::ReadLevel;
use sunrise_level::containers::{BlockEntity, is_chest_block};
use sunrise_sim::{lan::data::component_nbt, save};

/// `close_ender_chest` for a player's own box, which a turn closes while another player's boxes are in place.
pub(in crate::game) fn close_ender_chest_of(
    _world: &mut sunrise_level::world::World,
    player: &mut crate::game::server_side::ServerPlayer,
) {
    player.ender_open = None;
}

impl ServerGame<'_> {
    /// Bind the menu to the entities it opened, with the clicked half first.
    pub fn record_open_container(
        &self,
        lp: &mut crate::game::server_side::ServerTurn,
        key: (i32, i32, i32),
    ) -> Option<u64> {
        lp.common.pl.container = Some(key);
        let parts = self.common.container_parts(&lp.common);
        let mut openers = [None; 2];
        for &(part, _) in &parts {
            openers[usize::from(part != key)] = lp
                .common
                .lv
                .world
                .block_entities
                .generation(&part)
                .map(|generation| (part, generation));
        }
        lp.pl.open_container_slots = Some(crate::game::server_side::OpenContainer {
            key,
            slots: parts.iter().map(|p| p.1).sum(),
            openers,
        });
        openers[0].map(|(_, generation)| generation)
    }

    pub(in crate::game) fn host_container_holds(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        pos: (i32, i32, i32),
        generation: u64,
    ) -> bool {
        lp.pl.open_container_slots.is_some_and(|open| {
            lp.common.pl.container == Some(open.key)
                && open.openers.contains(&Some((pos, generation)))
        })
    }

    /// Closing it keeps the block entity, as vanilla's `EnderChestBlockEntity` persists across
    /// open/close; the items never leave the player's record.
    pub fn close_ender_chest(&mut self, lp: &mut crate::game::server_side::ServerTurn) {
        close_ender_chest_of(&mut lp.common.lv.world, &mut lp.pl);
    }
    /// Opening an ender chest shows the player's ender inventory in its place; the open is pinned before any open hook runs.
    pub fn open_ender_chest(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        key: (i32, i32, i32),
    ) {
        let blocks = &mut lp.common.lv.world.block_entities;
        if blocks.get(&key).is_none() {
            blocks.insert(key, BlockEntity::Chest(vec![None; 27]));
        }
        lp.pl.ender_open =
            crate::game::server_side::lan_actions_server::ender_open::PendingEnderOpen::capture(
                &lp.common.lv,
                key,
            );
        self.record_open_container(lp, key);
    }
    /// `ServerPlayerGameMode.useItemOn` for a spectator: the block's menu
    /// (`BlockState.getMenuProvider`) opens, and nothing else happens. The
    /// lid, its sound and the `container_open` game event come from
    /// `ContainerOpenersCounter`, which spectators never join
    /// (`ChestBlockEntity.startOpen`); the stat, the piglins' anger and the
    /// shulker box's room check are `useWithoutItem`'s, which is not called.
    /// `handleContainerClick` takes a spectator's clicks back.
    pub fn spectator_open_menu(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        pos: [i32; 3],
    ) {
        if self.fake_blocks(lp, mod_api::FakeEffect::Menu) {
            return;
        }
        let key = (pos[0], pos[1], pos[2]);
        let name = self
            .common
            .res
            .facts()
            .get(lp.common.lv.world.block(pos[0], pos[1], pos[2]))
            .name
            .clone();
        if self.spectator_open_station(lp, pos, &name) {
            return;
        }
        let container = is_shulker_box(&name)
            || is_chest_block(&name)
            || matches!(
                name.trim_start_matches("minecraft:"),
                "barrel"
                    | "hopper"
                    | "dispenser"
                    | "dropper"
                    | "furnace"
                    | "blast_furnace"
                    | "smoker"
                    | "brewing_stand"
                    | "crafter"
            );
        // BaseEntityBlock.getMenuProvider: a mod block's entity provides a menu
        // only when its container declares one.
        let mod_container = !container
            && self.common.mod_menu_at(&lp.common, key).is_some()
            && matches!(
                lp.common.lv.world.block_entities.get(&key),
                Some(BlockEntity::Mod(_))
            );
        // ChestBlock.getMenuProvider: none while either half is blocked.
        if !(container || mod_container) || self.chest_menu_blocked(lp, key, &name) {
            return;
        }
        // BaseContainerBlockEntity.canOpen: a spectator opens no container that still
        // has a loot table to unpack (it clears while it rolls, on first open), nor a
        // double chest of which either half has one.
        // ServerPlayer.openMenu sends the refused spectator a red action bar.
        let half = self.common.chest_other_half(&lp.common, key);
        if self.block_loot_pending(lp, key)
            || half.is_some_and(|half| self.block_loot_pending(lp, half))
        {
            if let Some(conn) = self.server.players.actor_conn() {
                self.guest_close_before_menu(lp, conn);
            }
            self.server_send_overlay_message(
                lp,
                Text::translate("container.spectatorCantOpen", &[])
                    .with_color(sunrise_game_data::text::RED),
            );
            return;
        }
        if mod_container {
            self.record_open_container(lp, key);
            self.server_set_acting_use(lp, false);
            return;
        }
        let Some(entity) = BlockEntity::for_block(&name) else {
            return;
        };
        lp.common
            .lv
            .world
            .block_entities
            .get_or_insert_with(key, || entity);
        self.record_open_container(lp, key);

        self.server_set_acting_use(lp, false);
    }
    /// The crafting table, the workstations and a lectern with a book, for a spectator;
    /// false for any other block.
    fn spectator_open_station(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        pos: [i32; 3],
        name: &str,
    ) -> bool {
        match name {
            "minecraft:crafting_table" => {
                lp.common.pl.craft_size = 3;
                lp.pl.craft_table = Some(pos);
            }
            "minecraft:lectern" => {
                self.request_lectern_menu(lp, pos);
                return true;
            }
            _ if !self.show_station(lp, pos, name) => return false,
            // Station menus whose block has a block entity, not a container.
            "minecraft:beacon" | "minecraft:enchanting_table" => {
                let blocks = &mut lp.common.lv.world.block_entities;
                blocks.get_or_insert_with(pos.into(), || {
                    BlockEntity::for_block(name).unwrap_or(BlockEntity::Chest(Vec::new()))
                });
            }
            _ => {}
        }
        self.server_set_acting_use(lp, false);
        true
    }
    /// What a spectator's click on an entity does: an entity that provides a menu, a chest boat or a
    /// container minecart, shows it. Nothing else of its use happens.
    pub(in crate::game) fn spectator_open_vehicle(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        id: i32,
    ) {
        let Some(key) = u32::try_from(id)
            .ok()
            .and_then(|id| crate::game::commands::entity_key_of(&lp.common.lv.store, id))
        else {
            return;
        };
        let bodies = &lp.common.lv.bodies;
        if bodies.boats.get(key).is_some_and(|boat| boat.chest) {
            self.show_chest_boat_container(lp, key);
        } else if bodies.carts.get(key).is_some_and(|cart| {
            use sunrise_gameplay_common::game::minecarts::CartKind;
            matches!(cart.kind, CartKind::Chest | CartKind::Hopper)
        }) {
            self.show_cart_container(lp, key);
        }
    }
    /// `Container.stillValidBlockEntity`: the open block container closes once
    /// the player's eyes are out of reach of any of its blocks (a 4-block buffer).
    pub fn tick_container_reach(&mut self, lp: &mut crate::game::server_side::ServerTurn) {
        // A server's menu ends when the server closes it.
        if !self.common.is_logical_server() {
            return;
        }
        let Some(eye) = self.common.eye_position(&lp.common) else {
            return;
        };
        if lp
            .common
            .pl
            .container
            .is_none_or(|k| k.1 == super::minecarts::CART_KEY_Y)
        {
            return;
        }
        // `Container.stillValidBlockEntity`: the menu holds a block entity per
        // part, and a part that went away (`getBlockEntity(pos) != this`) ends
        // it. A double chest whose other half broke would otherwise show a
        // shorter container.
        if let Some(open) = lp.pl.open_container_slots
            && lp.common.pl.container == Some(open.key)
            && (self.common.open_container_size(&lp.common) < open.slots
                || open.openers.into_iter().flatten().any(|(pos, generation)| {
                    lp.common.lv.world.block_entities.generation(&pos) != Some(generation)
                }))
        {
            self.close_container_server(lp);
            return;
        }
        // `Player.blockInteractionRange()` is read live: a mid-tick attribute
        // edit must reach the host's container check, not wait for the tick's
        // cached `block_reach` refresh (#6828).
        let range = self.common.interaction_range(
            &mut lp.common,
            "minecraft:block_interaction_range",
            4.5,
            5.0,
        ) + 4.0;
        let near = self
            .common
            .container_parts(&lp.common)
            .iter()
            .all(|&((x, y, z), _)| {
                let within = sunrise_sim::lan::guest::within_block_range(eye, range, [x, y, z]);
                self.host_within_interaction_range([x, y, z], within)
            });
        if !near {
            self.close_container_server(lp);
        }
    }

    /// A menu's `stillValid` reach (`isWithinBlockInteractionRange(pos, 4)`) for the
    /// world's own player: `within` is the game's answer, then a mod's
    /// `block_interaction_range`.
    pub(in crate::game) fn host_within_interaction_range(
        &self,
        pos: [i32; 3],
        within: bool,
    ) -> bool {
        let player = self
            .common
            .level
            .player_uuid
            .map(sunrise_sim::lan::playerdata::ints_uuid);
        self.within_interaction_range_of(player, pos, 4.0, within)
    }
    /// Applies the player's block interaction range hook to the game's answer.
    pub(in crate::game) fn within_interaction_range_of(
        &self,
        player: Option<u128>,
        pos: [i32; 3],
        buffer: f64,
        within: bool,
    ) -> bool {
        let Some(player) = player else {
            return within;
        };
        let mut within = within;
        sunrise_sim::lan::guest::native_block_interaction_range(
            &self.common.loop_context,
            player,
            sunrise_core::position::BlockPos::new(pos[0], pos[1], pos[2]),
            buffer,
            &mut within,
        );
        within
    }
    /// `CraftingMenu.stillValid`: the open crafting table closes once its
    /// block is no longer a crafting table or the player's eyes are out of
    /// reach (a 4-block buffer).
    pub(in crate::game) fn tick_craft_table(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
    ) {
        // A server's menu ends when the server closes it.
        if !self.common.is_logical_server() || lp.common.pl.craft_size != 3 {
            return;
        }
        let (Some(pos), Some(eye)) = (lp.pl.craft_table, self.common.eye_position(&lp.common))
        else {
            return;
        };
        let state = lp.common.lv.world.block(pos[0], pos[1], pos[2]);
        let table = &*self.common.res.facts().get(state).name == "minecraft:crafting_table";
        // `CraftingMenu.stillValid` asks the live block interaction range too (#6828).
        let range = self.common.interaction_range(
            &mut lp.common,
            "minecraft:block_interaction_range",
            4.5,
            5.0,
        ) + 4.0;
        let within = sunrise_sim::lan::guest::within_block_range(eye, range, pos);
        if !(table && self.host_within_interaction_range(pos, within)) {
            self.close_container_server(lp);
        }
    }

    /// A carrier transfer fence holds this container's cell, or its double
    /// chest partner's: the block entity's container does not open while the
    /// operation runs, with no notice and no statistic.
    pub fn container_fenced(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        key: (i32, i32, i32),
    ) -> bool {
        let fences = &lp.common.lv.world.carrier_fences;
        fences.locks_cell(&[key.0, key.1, key.2])
            || self
                .common
                .chest_partner(&lp.common, key)
                .is_some_and(|(other, _)| fences.locks_cell(&[other.0, other.1, other.2]))
    }

    /// The key of `getDefaultName` for the block entity menu at `key`: a mod block's
    /// container is named after its block (`Block.getDescriptionId`). None without a menu.
    pub(in crate::game) fn default_menu_name_key(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        key: (i32, i32, i32),
        name: &str,
    ) -> Option<String> {
        match sunrise_level::containers::default_name_key(name) {
            Some(key) => Some(key.to_owned()),
            None => self
                .common
                .mod_menu_at(&lp.common, key)
                .map(|_| format!("block.{}", name.replace(':', "."))),
        }
    }

    /// `MenuProvider.getDisplayName` of a mod block entity whose type names its own menu
    /// (`BlockEntityTypeBuilder::menu_title`). None keeps the default title.
    pub(in crate::game) fn mod_menu_title(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        key: (i32, i32, i32),
    ) -> Option<Tag> {
        let world = &lp.common.lv.world;
        let state = world.block(key.0, key.1, key.2);
        let block = &self.common.res.facts().get(state).name;
        let id = save::block_entity_id(world.block_entities.get(&key)?, block);
        let registration = mod_api::__private::block_entity_menu_title(id)?;
        let refused = |error: &dyn std::fmt::Display| {
            log::warn!("block entity {id} at {key:?}: naming its menu failed: {error}");
        };
        let kind = mod_api::__private::block_entity_type_key(id)?;
        let state = state
            .try_into_api()
            .inspect_err(|error| refused(&format_args!("{error:?}")))
            .ok()?;
        let Some(Tag::Compound(data)) = self.saved_block_entity(lp, key, true) else {
            return None;
        };
        let custom_name = world
            .block_names
            .get(&key)
            .map(|name| sunrise_game_data::component::name_text(name).try_into_api())
            .transpose()
            .inspect_err(|error| refused(error))
            .ok()?;
        let level = self.level(lp, lp.common.lv.dim().id())?;
        let host = ReadLevel::new(lp, self, level, world);
        let event = mod_api::BlockEntityMenuTitleEvent::new(
            [key.0, key.1, key.2],
            state,
            kind,
            &data,
            custom_name.as_ref(),
        );
        let title = registration
            .owner
            .call("block entity menu title", "title", || {
                registration.title.title(&host, &event)
            })
            .inspect_err(|error| refused(error))
            .ok()?;
        let title = title
            .try_into_engine(self)
            .inspect_err(|error| refused(error))
            .ok()?;
        let title = component_nbt(&title.component());
        sunrise_protocol::buf::check_network_nbt(&title)
            .inspect_err(|error| refused(error))
            .ok()?;
        Some(title)
    }

    /// `BaseContainerBlockEntity.createMenu` (and `ChestBlock`'s provider for
    /// a double chest, which asks both halves' `canOpen`): a `lock` the opener
    /// cannot unlock refuses the menu with `sendChestLockedNotifications` -
    /// the action bar names the container and one chest-locked sound plays.
    /// True when the open is refused.
    pub fn refuse_locked_container(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        key: (i32, i32, i32),
        name: &str,
    ) -> bool {
        let Some(default_key) = self.default_menu_name_key(lp, key, name) else {
            return false;
        };
        // `LockCode.canUnlock` reads `Player.getMainHandItem`, whichever
        // hand the click came from.
        let hand = self
            .common
            .stack_in(&lp.common, lp.common.pl.selected)
            .cloned();
        let spectator = self.common.spectator(&lp.common);
        // The halves in `DoubleBlockCombiner` order: the right half first.
        let halves = match self.common.chest_partner(&lp.common, key) {
            Some((other, true)) => [Some(key), Some(other)],
            Some((other, false)) => [Some(other), Some(key)],
            None => [Some(key), None],
        };
        if !halves
            .iter()
            .flatten()
            .any(|&half| self.container_locked_for(lp, half, spectator, hand.as_ref()))
        {
            return false;
        }
        let title = match (halves[0], halves[1]) {
            (Some(first), Some(second)) => sunrise_level::containers::double_chest_name(
                self.common.block_name_plain(&lp.common, first).as_deref(),
                self.common.block_name_plain(&lp.common, second).as_deref(),
            ),
            (Some(one), None) => self.mod_menu_title(lp, one).unwrap_or_else(|| {
                sunrise_level::containers::display_name(
                    self.common.block_name_plain(&lp.common, one).as_deref(),
                    &default_key,
                )
            }),
            _ => sunrise_level::containers::display_name(None, &default_key),
        };
        let title = sunrise_game_data::component::name_text(&title);
        self.server_send_overlay_message(lp, Text::translate("container.isLocked", &[title]));
        let at = match (halves[0], halves[1]) {
            (Some(first), Some(second)) => [
                f64::from(first.0 + second.0) / 2.0 + 0.5,
                f64::from(first.1) + 0.5,
                f64::from(first.2 + second.2) / 2.0 + 0.5,
            ],
            (Some(one), None) => [
                f64::from(one.0) + 0.5,
                f64::from(one.1) + 0.5,
                f64::from(one.2) + 0.5,
            ],
            _ => [0.0; 3],
        };
        self.server_play_sound("minecraft:block.chest.locked", at, 1.0, 1.0);
        true
    }

    /// The block above `key` is a redstone conductor.
    pub(in crate::game::server_side) fn conductor_above(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        key: (i32, i32, i32),
    ) -> bool {
        let above = lp.common.lv.world.block(key.0, key.1 + 1, key.2);
        self.common.res.behaviours().facts(above).flags
            & sunrise_world::level::data::state_flags::CONDUCTOR
            != 0
    }

    /// `ChestBlock.isChestBlockedAt`: a redstone conductor above the chest or
    /// a cat sitting on it.
    pub(in crate::game::server_side) fn chest_blocked_at(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        key: (i32, i32, i32),
    ) -> bool {
        self.conductor_above(lp, key)
            || super::machines::cat_sitting_above(
                LevelEntities::Server(&lp.common.lv.store),
                &lp.common.lv.bodies,
                key,
            )
    }

    /// `ChestBlock.getMenuProvider` (`combine(.., false)`) and
    /// `EnderChestBlock.useWithoutItem`: a blocked chest, or a double chest
    /// with either half blocked, opens no menu.
    pub fn chest_menu_blocked(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        key: (i32, i32, i32),
        name: &str,
    ) -> bool {
        match name {
            n if is_chest_block(n) => {
                self.chest_blocked_at(lp, key)
                    || self
                        .common
                        .chest_partner(&lp.common, key)
                        .is_some_and(|(other, _)| self.chest_blocked_at(lp, other))
            }
            "minecraft:ender_chest" => self.conductor_above(lp, key),
            _ => false,
        }
    }

    /// `ChestBlockEntity.playSound`: resolve the sound for the first or last opener.
    pub(in crate::game) fn resolve_container_sound(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        key: (i32, i32, i32),
        name: &str,
        open: bool,
    ) -> Option<(&'static str, [f64; 3])> {
        let chest = is_chest_block(name);
        let sound = if is_shulker_box(name) {
            if open {
                "minecraft:block.shulker_box.open"
            } else {
                "minecraft:block.shulker_box.close"
            }
        } else if name == "minecraft:ender_chest" {
            if open {
                "minecraft:block.ender_chest.open"
            } else {
                "minecraft:block.ender_chest.close"
            }
        } else if chest {
            sunrise_sim::mobs::transport_items::chest_hinge_sound(name, open)
        } else if name == "minecraft:barrel" {
            if open {
                "minecraft:block.barrel.open"
            } else {
                "minecraft:block.barrel.close"
            }
        } else {
            return None;
        };
        let mut at = [
            f64::from(key.0) + 0.5,
            f64::from(key.1) + 0.5,
            f64::from(key.2) + 0.5,
        ];
        if chest && let Some((other, _)) = self.common.chest_partner(&lp.common, key) {
            at[0] = f64::from(key.0 + other.0) / 2.0 + 0.5;
            at[2] = f64::from(key.2 + other.2) / 2.0 + 0.5;
        } else if name == "minecraft:barrel"
            && let Some(state) = self
                .common
                .pack
                .assets
                .registry
                .state(lp.common.lv.world.block(key.0, key.1, key.2))
            && let Some(facing) = state.properties.get("facing")
        {
            let (dx, dy, dz) = match facing.as_str() {
                "up" => (0.0, 0.5, 0.0),
                "down" => (0.0, -0.5, 0.0),
                f => {
                    let (x, z) = facing_step(f);
                    (f64::from(x) / 2.0, 0.0, f64::from(z) / 2.0)
                }
            };
            at = [at[0] + dx, at[1] + dy, at[2] + dz];
        }
        Some((sound, at))
    }

    pub(in crate::game) fn play_container_sound(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        sound: &str,
        at: [f64; 3],
    ) {
        let pitch = lp.common.lv.world.random.get_mut().next_float() * 0.1 + 0.9;
        self.server_play_sound(sound, at, 0.5, pitch);
    }

    /// Play the current block's sound when its opener count crosses zero
    /// (`ContainerOpenersCounter.onOpen` / `onClose`).
    pub fn container_edge_sound(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        key: (i32, i32, i32),
        open: bool,
    ) {
        let state = lp.common.lv.world.block(key.0, key.1, key.2);
        let name = &self.common.res.facts().get(state).name;
        if let Some((sound, at)) = self.resolve_container_sound(lp, key, name, open) {
            self.play_container_sound(lp, sound, at);
        }
    }
}
