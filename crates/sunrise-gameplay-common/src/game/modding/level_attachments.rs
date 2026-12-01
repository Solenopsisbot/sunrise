//! A level's own attachment map as a store, for a mod that names that level from another one
//! (`LevelRef`'s attachment methods).
use mod_api::{
    AttachmentAccess, AttachmentError, AttachmentHost, AttachmentStoreKey, Attachments, Holder,
};
use sunrise_mod_runtime::attachments::SharedCodecContext;

/// One level's attachment storage, exposed through [`LevelAttachments`] as a
/// [`Holder::Level`]-only [`AttachmentHost`].
///
/// Server targets journal mutable access through the dimension-keyed attachment journal and mark
/// the addressed level's `World::attachment_syncs`; client targets read and write the synced
/// `remote.attachments` replica. Decode contexts are constructed lazily so decoded reads and
/// writes do not allocate a registry snapshot.
pub trait LevelAttachmentTarget {
    /// Inspect this level's attachment map without journaling or creating storage.
    fn read_level_attachments(&self) -> Result<Option<&Attachments>, AttachmentError>;

    /// Borrow this level's attachment map for mutation, journaling first on the server.
    fn level_attachments_mut(
        &mut self,
        access: AttachmentAccess,
    ) -> Result<&mut Attachments, AttachmentError>;

    /// Record side effects of an accepted write or sync on this level.
    fn level_attachment_changed(&mut self, persist: bool, sync: bool);

    /// Lazily build the read-only registry lookup context when decoding a saved or synced entry.
    fn level_attachment_decode_context(&self) -> SharedCodecContext;
}

/// The map one level keeps for itself, whichever level the game has in place: the map
/// `Holder::Level` names while that level is in place. Every other holder belongs to the level
/// in place and is refused, so a mod can only reach the level it named.
pub struct LevelAttachments<'a, T: ?Sized> {
    target: &'a mut T,
}

impl<'a, T: ?Sized> LevelAttachments<'a, T> {
    /// Wrap `target` as a [`Holder::Level`]-only [`AttachmentHost`].
    pub fn new(target: &'a mut T) -> Self {
        Self { target }
    }
}

impl<T: LevelAttachmentTarget + ?Sized> AttachmentHost for LevelAttachments<'_, T> {
    fn validate_attachment(
        &self,
        namespace: &str,
        name: &str,
        sync: bool,
    ) -> Result<(), AttachmentError> {
        mod_api::__private::validate_attachment_use(namespace, name, sync)
    }
    fn validate_attachment_key(&self, key: &AttachmentStoreKey<'_>) -> Result<(), AttachmentError> {
        mod_api::__private::validate_attachment_key(key)
    }
    fn read_attachments(
        &mut self,
        holder: Holder,
    ) -> Result<Option<&Attachments>, AttachmentError> {
        if holder != Holder::Level {
            return Err(AttachmentError::MissingHolder);
        }
        self.target.read_level_attachments()
    }
    fn attachment_decode_context(&self) -> SharedCodecContext {
        self.target.level_attachment_decode_context()
    }
    fn attachment_changed(&mut self, holder: Holder, persist: bool, sync: bool) {
        if holder == Holder::Level {
            self.target.level_attachment_changed(persist, sync);
        }
    }
    fn attachments(
        &mut self,
        holder: Holder,
        access: AttachmentAccess,
    ) -> Result<&mut Attachments, AttachmentError> {
        if holder != Holder::Level {
            return Err(AttachmentError::MissingHolder);
        }
        self.target.level_attachments_mut(access)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{AttachmentCodec, AttachmentDescriptor, AttachmentSyncCodec, LevelRef, Tag};
    use std::cell::Cell;
    use sunrise_level::world::World;
    use sunrise_world::registry::BlockStateId;

    struct WorldTarget<'a> {
        world: &'a mut World,
        decode_calls: &'a Cell<usize>,
    }

    impl LevelAttachmentTarget for WorldTarget<'_> {
        fn read_level_attachments(&self) -> Result<Option<&Attachments>, AttachmentError> {
            Ok(Some(&self.world.attachments))
        }
        fn level_attachments_mut(
            &mut self,
            _access: AttachmentAccess,
        ) -> Result<&mut Attachments, AttachmentError> {
            Ok(&mut self.world.attachments)
        }
        fn level_attachment_changed(&mut self, persist: bool, sync: bool) {
            crate::game::mod_api_host::world_attachment_changed(
                self.world,
                Holder::Level,
                persist,
                sync,
            );
        }
        fn level_attachment_decode_context(&self) -> SharedCodecContext {
            self.decode_calls.set(self.decode_calls.get() + 1);
            SharedCodecContext::empty()
        }
    }

    /// A server that keeps two levels open, one in place and one parked, so a write through
    /// `LevelRef`'s attachment methods lands in the named level's map whichever is in place.
    struct TwoLevels {
        here: LevelRef,
        parked: LevelRef,
        here_world: World,
        parked_world: World,
        decode_calls: Cell<usize>,
    }

    impl TwoLevels {
        fn new() -> Self {
            let here = LevelRef::new(
                mod_api::WorldEpoch::new(1),
                mod_api::DimensionKey::OVERWORLD,
            );
            let parked = LevelRef::new(mod_api::WorldEpoch::new(1), mod_api::DimensionKey::NETHER);
            Self {
                here,
                parked,
                here_world: World::new(BlockStateId(0), 0),
                parked_world: World::new(BlockStateId(0), 1),
                decode_calls: Cell::new(0),
            }
        }
    }

    impl mod_api::Host for TwoLevels {}
    mod_api::impl_host_areas!(TwoLevels);
    impl mod_api::ServerHost for TwoLevels {
        fn backend_mut(&mut self) -> Option<mod_api::BackendMutRef<'_>> {
            Some(mod_api::__private::parts_installation::backend_mut_ref(
                self,
            ))
        }
    }
    mod_api::impl_server_host_areas!(TwoLevels);
    impl mod_api::BackendMut for TwoLevels {}
    mod_api::impl_backend_mut_areas!(TwoLevels, except(mod_state));
    impl mod_api::prelude::ModStateBackendMut for TwoLevels {
        fn level_attachments(
            &mut self,
            level: LevelRef,
            visit: &mut dyn FnMut(&mut dyn mod_api::AttachmentStore),
        ) -> Result<(), AttachmentError> {
            let world = if level == self.here {
                &mut self.here_world
            } else if level == self.parked {
                &mut self.parked_world
            } else {
                return Err(AttachmentError::MissingHolder);
            };
            let mut target = WorldTarget {
                world,
                decode_calls: &self.decode_calls,
            };
            visit(&mut LevelAttachments::new(&mut target));
            Ok(())
        }
    }

    #[test]
    fn a_named_levels_attachment_lands_in_that_levels_map() {
        let codec = AttachmentCodec {
            encode: |value: &i32, _| Ok(Some([("v".into(), Tag::Int(*value))].into())),
            decode: |tag, _| match tag.get(&"v".into()) {
                Some(Tag::Int(value)) => Ok(*value),
                _ => Err(AttachmentError::Decode),
            },
        };
        let sync_codec = AttachmentSyncCodec {
            encode: |value: &i32, _, _| Ok(Some([("v".into(), Tag::Int(*value))].into())),
            decode: |tag, _| match tag.get(&"v".into()) {
                Some(Tag::Int(value)) => Ok(*value),
                _ => Err(AttachmentError::Decode),
            },
        };
        let key = mod_api::testing::install_attachment_fixture(
            "fixture",
            AttachmentDescriptor::new("fixture:radiation", || 0i32)
                .serialize(codec)
                .sync(sync_codec),
        );
        let mut game = TwoLevels::new();
        let (here, parked) = (game.here, game.parked);

        parked.set_attachment(&mut game, &key, 7).unwrap();

        // Sync queues on the named level only, and decoded accesses never build a decode context.
        assert!(game.parked_world.attachment_syncs.contains(&Holder::Level));
        assert!(game.here_world.attachment_syncs.is_empty());
        assert_eq!(game.decode_calls.get(), 0);

        // The same key holds each level's own value, and the level in place kept its default.
        assert_eq!(parked.get_attachment(&mut game, &key, Clone::clone), Ok(7));
        assert_eq!(here.get_attachment(&mut game, &key, Clone::clone), Ok(0));
        assert_eq!(
            parked.get_existing_attachment(&mut game, &key, |value| value.copied()),
            Ok(Some(7))
        );
        assert_eq!(parked.has_attachment(&mut game, &key), Ok(true));
        assert_eq!(parked.sync_attachment(&mut game, &key), Ok(()));
        assert_eq!(parked.remove_attachment(&mut game, &key), Ok(Some(7)));
        assert_eq!(parked.has_attachment(&mut game, &key), Ok(false));
        assert_eq!(game.decode_calls.get(), 0);

        // A raw saved entry decodes lazily and requests the codec context once.
        parked.set_attachment(&mut game, &key, 19).unwrap();
        let saved_nbt = game
            .parked_world
            .attachments
            .try_to_nbt(sunrise_mod_runtime::attachments::CodecContext::empty())
            .unwrap();
        game.parked_world.attachments = Attachments::from_nbt(saved_nbt);
        assert_eq!(game.decode_calls.get(), 0);
        assert_eq!(
            parked.get_existing_attachment(&mut game, &key, |value| value.copied()),
            Ok(Some(19))
        );
        assert_eq!(game.decode_calls.get(), 1);
    }
}
