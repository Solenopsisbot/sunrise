//! A client mod's reads of the levels the server opened for viewing (#3981, gap 10), as Immersive
//! Portals' `ClientWorldLoader.getWorld(dim)` hands out the far `ClientLevel`: on a client,
//! `host.level(dim)` also names each level the server keeps open on `sunrise:levels`, and
//! `block_state`, `brightness`, `clip`, `visit_block_collision(s)` and `has_collisions` read its world
//! (`viewed_worlds`), as do the reads built on `level_block_state`: `block`, `block_property`
//! and the both-sided fluid reads (`fluid_shape`, `fluid_height`, `fluid_height_for_camera`,
//! `fluid_can_be_replaced_with`). `get_enchant_power_bonus` uses the viewed level as context.
//! A read never writes and never loads a column: direct block reads return None for missing
//! columns, `clip` reads missing columns and out-of-height cells as air
//! (`ClientChunkCache.getChunk(..., true)`), and the collision scan skips missing columns.
//! The handle answers None after the server closes the level or a Login, Respawn or new
//! configuration phase drops every viewed world. A `LevelRef` names a level and the client
//! level's epoch, not one open of the view. A close and a later open within the same epoch make
//! the old handle read again. A Login, reconfiguration or Respawn into another level starts a
//! new epoch, so the old handle stays stale and a mod asks `host.level` again (a same-level
//! Respawn keeps the epoch). Writes, server-only reads, the other reads and the entity reads
//! (until step 9d) refuse it.
use crate::game::ClientGame;
use mod_api::{DimensionKey, LevelReadError, LevelRef};
use sunrise_gameplay_common::game::side_ops::modapi::ModapiSideGameExt as _;
use sunrise_level::world::World;

impl ClientGame<'_> {
    /// Resolve the constructor's level by name during Load; otherwise the installed level or
    /// a view the server opened. The constructor and installed level have distinct epochs.
    pub(in crate::game) fn client_level_by_name(&self, dimension: &str) -> Option<LevelRef> {
        let remote = self.client.remote.as_ref().filter(|r| r.logged_in)?;
        if let Some(level) = &remote.constructing_level
            && level.handle.dimension_id() == dimension
        {
            return Some(level.handle);
        }
        let key: DimensionKey = if remote.level == dimension {
            remote.level_key
        } else {
            remote.viewed.key_of(dimension)?
        };
        Some(LevelRef::new(self.common.native_lifecycle.epoch()?, key))
    }
    /// On a client, the world a handle names now: the player's own, or a viewed level's while
    /// the server keeps it open. None before login, for a stale handle and for any other level.
    pub(in crate::game) fn client_view_world<'a>(
        &'a self,
        lp: &'a crate::game::ClientTurn,
        level: LevelRef,
    ) -> Option<&'a World> {
        self.client_view_world_result(lp, level).ok()
    }

    pub(in crate::game) fn client_view_world_result<'a>(
        &'a self,
        lp: &'a crate::game::ClientTurn,
        level: LevelRef,
    ) -> Result<&'a World, LevelReadError> {
        let remote = self
            .client
            .remote
            .as_ref()
            .filter(|r| r.logged_in)
            .ok_or(LevelReadError::Unavailable)?;
        if let Some(constructing) = remote.constructing(level) {
            return Ok(&constructing.world);
        }
        if self.common.native_lifecycle.epoch() != Some(level.epoch()) {
            return Err(LevelReadError::Stale);
        }
        if level.dimension() == remote.level_key {
            return Ok(&lp.common.lv.world);
        }
        remote
            .viewed
            .world_of(level.dimension())
            .ok_or(LevelReadError::Stale)
    }
    /// The shown level's own attachment map, for `LevelRef`'s attachment methods. A mod names
    /// the level it shows; any other handle, one it only views included, and a call before
    /// login refuse with `MissingHolder`.
    pub fn level_attachments(
        &mut self,
        lp: &mut crate::game::ClientTurn,
        level: LevelRef,
        visit: &mut dyn FnMut(&mut dyn mod_api::AttachmentStore),
    ) -> Result<(), mod_api::AttachmentError> {
        use mod_api::AttachmentError;
        if self.client_level_handle() != Some(level) {
            return Err(AttachmentError::MissingHolder);
        }
        let mut target = ClientLevelAttachmentTarget { game: self, lp };
        let mut store =
            sunrise_gameplay_common::game::level_attachments::LevelAttachments::new(&mut target);
        visit(&mut store);
        Ok(())
    }
    /// On a client, the handle the player's own level answers to now (its key and the client
    /// level's epoch): what a world view naming a level is compared with, resolved with the
    /// same rules as `client_view_world`. None before login.
    pub(super) fn client_own_level(&self) -> Option<LevelRef> {
        let remote = self.client.remote.as_ref().filter(|r| r.logged_in)?;
        Some(LevelRef::new(
            self.common.native_lifecycle.epoch()?,
            remote.level_key,
        ))
    }
    /// The frusta of the frame's camera `[fov_degrees, yaw, pitch]` and its world views, which are
    /// asked for here: each view's level handle is resolved once, first, against the player's own.
    pub(in crate::game::client_side) fn world_view_frustum(
        &mut self,
        camera: glam::DVec3,
        [fov_degrees, yaw, pitch, roll]: [f32; 4],
        view_transform: glam::Mat4,
        depth_far: f32,
    ) -> Option<sunrise_client::gfx::JoinedFrusta> {
        let own_level = self.client_own_level();
        let renderer = self.client.renderer.0.as_mut()?;
        renderer.set_world_view_own_level(own_level);
        Some(renderer.camera_frustum(
            camera,
            fov_degrees,
            yaw,
            pitch,
            roll,
            view_transform,
            depth_far,
        ))
    }
    pub(in crate::game) fn client_level_view_world<'a>(
        &'a self,
        lp: &'a crate::game::ClientTurn,
        level: LevelRef,
    ) -> Option<&'a World> {
        self.client_view_world(lp, level)
    }

    pub(in crate::game) fn client_collision_scan_world<'a>(
        &'a self,
        lp: &'a crate::game::ClientTurn,
        level: LevelRef,
    ) -> Option<(&'a World, bool)> {
        self.client_view_world(lp, level).map(|w| (w, true))
    }

    pub(in crate::game) fn client_level_handle_current(&self, level: LevelRef) -> bool {
        self.common.native_lifecycle.epoch() == Some(level.epoch()) && level.generation() == 0
    }

    pub(in crate::game) fn client_level_datapack_set(
        &self,
        level: LevelRef,
    ) -> Option<std::sync::Arc<mod_api::DatapackRegistrySet>> {
        let remote = self.client.remote.as_ref()?;
        if self.client_own_level() != Some(level) {
            remote.constructing(level)?;
        }
        remote.datapacks.received().cloned()
    }
}

struct ClientLevelAttachmentTarget<'a, 'g> {
    game: &'a mut ClientGame<'g>,
    lp: &'a mut crate::game::ClientTurn,
}

impl sunrise_gameplay_common::game::level_attachments::LevelAttachmentTarget
    for ClientLevelAttachmentTarget<'_, '_>
{
    fn read_level_attachments(
        &self,
    ) -> Result<Option<&mod_api::Attachments>, mod_api::AttachmentError> {
        let remote = self
            .game
            .client
            .remote
            .as_ref()
            .ok_or(mod_api::AttachmentError::MissingHolder)?;
        Ok(remote
            .attachments
            .get(&mod_api::Holder::Level)
            .map(std::ops::Deref::deref))
    }

    fn level_attachments_mut(
        &mut self,
        access: mod_api::AttachmentAccess,
    ) -> Result<&mut mod_api::Attachments, mod_api::AttachmentError> {
        self.game
            .client_attachment_map(self.lp, mod_api::Holder::Level, access)
    }

    fn level_attachment_changed(&mut self, _persist: bool, _sync: bool) {}

    fn level_attachment_decode_context(
        &self,
    ) -> sunrise_mod_runtime::attachments::SharedCodecContext {
        self.game.side_attachment_codec_context(self.lp)
    }
}

#[cfg(test)]
mod tests {
    use crate::game::client_side::native_entity_refs::tests::with_client_game;
    use crate::game::client_side::remote_client::session_state::RemoteDimensionEntry;
    use mod_api::{
        AttachmentCodec, AttachmentDescriptor, AttachmentError, AttachmentKey, AttachmentSyncCodec,
        ClientHost, DimensionKey, Holder, Host, LevelRef, Tag, WorldEpoch,
    };
    use std::sync::{Arc, Mutex};
    use sunrise_mod_runtime::attachments::AttachmentSync;
    use sunrise_protocol::attachment_sync::Message;

    const VALUE_CODEC: AttachmentCodec<i32> = AttachmentCodec {
        encode: |n, _| Ok(Some([("n".into(), Tag::Int(*n))].into())),
        decode: |c, _| match c.get(&"n".into()) {
            Some(Tag::Int(n)) => Ok(*n),
            _ => Err(AttachmentError::Decode),
        },
    };

    const VALUE_SYNC_CODEC: AttachmentSyncCodec<i32> = AttachmentSyncCodec {
        encode: |n, _, _| Ok(Some([("n".into(), Tag::Int(*n))].into())),
        decode: |c, _| match c.get(&"n".into()) {
            Some(Tag::Int(n)) => Ok(*n),
            _ => Err(AttachmentError::Decode),
        },
    };

    struct MirrorMod(Arc<Mutex<Option<AttachmentKey<i32>>>>);
    #[mod_api::__subscriptions]
    impl mod_api::Hooks for MirrorMod {
        fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
            let key = r
                .register_attachment_type(
                    AttachmentDescriptor::new("mirror:value", || 73i32)
                        .serialize(VALUE_CODEC)
                        .sync(VALUE_SYNC_CODEC),
                )
                .unwrap();
            *self.0.lock().unwrap() = Some(key);
        }
    }

    #[test]
    #[ignore = "daily"]
    fn level_handle_attachments_read_synced_remote_replica() {
        let key_slot = Arc::new(Mutex::new(None));
        let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
            "mirror",
            Box::new(MirrorMod(key_slot.clone())),
        )]
        .into();
        mod_platform::testing::with_mods(mods, || {
            with_client_game(|game| {
                game.with_here(|game, lp| {
                    let key = key_slot
                        .lock()
                        .unwrap()
                        .clone()
                        .expect("MirrorMod registered");
                    let (pipe, _server) = sunrise_protocol::connection::Pipe::pair();
                    game.connect_local(lp, pipe, "ReplicaReader").unwrap();

                    // Before entering a level, any handle refuses with MissingHolder.
                    let pre_login = LevelRef::new(WorldEpoch::new(1), DimensionKey::OVERWORLD);
                    let client_host: &mut dyn ClientHost =
                        &mut crate::game::client_side::ClientAt { g: game, lp };
                    assert_eq!(
                        pre_login.has_attachment(client_host, &key),
                        Err(AttachmentError::MissingHolder)
                    );

                    let spawn = sunrise_protocol::packets::play::SpawnInfo {
                        dimension_type: 0,
                        dimension: "minecraft:overworld".into(),
                        seed: 0,
                        game_type: 1,
                        previous_game_type: None,
                        debug: false,
                        flat: true,
                        last_death: None,
                        portal_cooldown: 0,
                        sea_level: 63,
                    };
                    game.enter_remote_dimension(
                        lp,
                        &spawn,
                        RemoteDimensionEntry::Login,
                        sunrise_client_render::level_loading::Reason::Other,
                    );
                    game.client.remote.as_mut().unwrap().logged_in = true;
                    let shown = game.client_level_handle().unwrap();

                    // Packet receipt populates `remote.attachments`, which `LevelRef` must read.
                    game.remote_attachment_sync(
                        lp,
                        Message {
                            holder: Holder::Level,
                            replace: true,
                            changes: vec![AttachmentSync {
                                namespace: "mirror".into(),
                                name: "value".into(),
                                value: Some([("n".into(), Tag::Int(41))].into()),
                            }],
                        },
                    );
                    let client_host: &mut dyn ClientHost =
                        &mut crate::game::client_side::ClientAt { g: game, lp };
                    assert_eq!(shown.has_attachment(client_host, &key), Ok(true));
                    assert_eq!(
                        shown.get_existing_attachment(client_host, &key, |v| v.copied()),
                        Ok(Some(41))
                    );
                    assert_eq!(
                        shown.get_attachment(client_host, &key, Clone::clone),
                        Ok(41)
                    );
                    assert!(lp.common.lv.world.attachments.is_empty());

                    // Writes through `LevelRef` update the same `remote.attachments` replica `Holder::Level` reads.
                    let client_host: &mut dyn ClientHost =
                        &mut crate::game::client_side::ClientAt { g: game, lp };
                    shown.set_attachment(client_host, &key, 88).unwrap();
                    let host: &mut dyn Host =
                        &mut crate::game::client_side::ClientAt { g: game, lp };
                    assert_eq!(key.get(host, Holder::Level, Clone::clone), Ok(88));
                    assert!(lp.common.lv.world.attachments.is_empty());
                    let client_host: &mut dyn ClientHost =
                        &mut crate::game::client_side::ClientAt { g: game, lp };
                    assert_eq!(shown.remove_attachment(client_host, &key), Ok(Some(88)));
                    let host: &mut dyn Host =
                        &mut crate::game::client_side::ClientAt { g: game, lp };
                    assert_eq!(key.has(host, Holder::Level), Ok(false));

                    // Unshown dimensions and stale epochs refuse with MissingHolder.
                    let client_host: &mut dyn ClientHost =
                        &mut crate::game::client_side::ClientAt { g: game, lp };
                    let other_dim = LevelRef::new(shown.epoch(), DimensionKey::NETHER);
                    assert_eq!(
                        other_dim.get_attachment(client_host, &key, Clone::clone),
                        Err(AttachmentError::MissingHolder)
                    );
                    let stale =
                        LevelRef::new(WorldEpoch::new(shown.epoch().get() + 1), shown.dimension());
                    assert_eq!(
                        stale.get_attachment(client_host, &key, Clone::clone),
                        Err(AttachmentError::MissingHolder)
                    );
                })
            });
        });
    }
}
