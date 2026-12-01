//! A level's own attachment map as a store, for a mod that names that level from another one
//! (`LevelRef`'s attachment methods).
use mod_api::{
    AttachmentAccess, AttachmentError, AttachmentHost, AttachmentStoreKey, Attachments, Holder,
};
use sunrise_level::world::World;
use sunrise_mod_runtime::attachments::SharedCodecContext;

/// The map one level keeps for itself, whichever level the game has in place: the map
/// `Holder::Level` names while that level is in place. Every other holder belongs to the level
/// in place and is refused, so a mod can only reach the level it named.
///
/// Saving, syncing and the type's own policy are the map's: a write queues its sync on this
/// level (`World::attachment_syncs`) and saves with the level's `attachments.dat`.
pub struct LevelAttachments<'a> {
    world: &'a mut World,
    decode: SharedCodecContext,
}

impl<'a> LevelAttachments<'a> {
    /// The store over `world`'s own map, decoding saved and synced values through `decode`.
    pub fn new(world: &'a mut World, decode: SharedCodecContext) -> Self {
        Self { world, decode }
    }
}

impl AttachmentHost for LevelAttachments<'_> {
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
        Ok((holder == Holder::Level).then_some(&self.world.attachments))
    }
    fn attachment_decode_context(&self) -> SharedCodecContext {
        self.decode.clone()
    }
    fn attachment_changed(&mut self, holder: Holder, persist: bool, sync: bool) {
        if holder == Holder::Level {
            crate::game::mod_api_host::world_attachment_changed(self.world, holder, persist, sync);
        }
    }
    fn attachments(
        &mut self,
        holder: Holder,
        _: AttachmentAccess,
    ) -> Result<&mut Attachments, AttachmentError> {
        if holder != Holder::Level {
            return Err(AttachmentError::MissingHolder);
        }
        Ok(&mut self.world.attachments)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{AttachmentDescriptor, LevelRef};
    use sunrise_world::registry::BlockStateId;

    /// A server that keeps two levels open, one in place and one parked, so a write through
    /// `LevelRef`'s attachment methods lands in the named level's map whichever is in place.
    struct TwoLevels {
        here: LevelRef,
        parked: LevelRef,
        here_world: World,
        parked_world: World,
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
            visit(&mut LevelAttachments::new(
                world,
                SharedCodecContext::empty(),
            ));
            Ok(())
        }
    }

    #[test]
    fn a_named_levels_attachment_lands_in_that_levels_map() {
        let key = mod_api::testing::install_attachment_fixture(
            "fixture",
            AttachmentDescriptor::new("fixture:radiation", || 0i32),
        );
        let mut game = TwoLevels::new();
        let (here, parked) = (game.here, game.parked);

        parked.set_attachment(&mut game, &key, 7).unwrap();

        // The same key holds each level's own value, and the level in place kept its default.
        assert_eq!(parked.get_attachment(&mut game, &key, Clone::clone), Ok(7));
        assert_eq!(here.get_attachment(&mut game, &key, Clone::clone), Ok(0));
        assert_eq!(
            parked.get_existing_attachment(&mut game, &key, |value| value.copied()),
            Ok(Some(7))
        );
        assert_eq!(parked.has_attachment(&mut game, &key), Ok(true));
        assert_eq!(parked.remove_attachment(&mut game, &key), Ok(Some(7)));
        assert_eq!(parked.has_attachment(&mut game, &key), Ok(false));
    }
}
