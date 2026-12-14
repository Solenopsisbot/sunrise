use super::mod_api_host::world_attachments;
use crate::game::ServerGame;
use mod_api::AttachmentAccess;
use sunrise_mod_runtime::attachments::{ATTACHMENTS_KEY, attachment_compound};

/// The entity families whose saved maps bind an owning lifetime
/// (`bind_saved_entity_attachments`), so a first store publishes index rows for them.
///
/// Every other family stays unindexed on a first store until its saved binding lands: the value
/// is kept and saved, but no query visits it. Cushions, hooks, TNT, fangs, crystals, falling
/// blocks, rockets, tridents, spawners, area-effect clouds, fence knots, the dragon itself and
/// `Other` (markers, displays) are unindexed today (#995).
fn saved_binding_target(target: super::commands::Target) -> bool {
    use super::commands::Target;
    matches!(
        target,
        Target::Mob(_)
            | Target::Item(_)
            | Target::Orb(_)
            | Target::Projectile(_)
            | Target::Stand(_)
            | Target::Frame(_)
            | Target::Painting(_)
            | Target::Boat(_)
            | Target::Cart(_)
            | Target::DragonPart(_)
            | Target::General(_)
    )
}

impl ServerGame<'_> {
    /// Attachment membership uses physical presence (except removed mobs), not the
    /// command resolver's pending-removal masks. Limit resolution to this level.
    pub fn attachment_entity_exists(&self, id: u32) -> bool {
        use sunrise_sim::join_seq::residency::table::EntityLookup;
        matches!(
            self.resident_entities
                .table
                .borrow_mut()
                .entity_lookup(&self.dim.key(), id, |at| {
                    use sunrise_sim::join_seq::residency::Kind;
                    match at.owner.kind {
                        Kind::Hook | Kind::Player => self
                            .locate_specialized_resident_owner(at)
                            .map(|mut source| {
                                // Hooks were counted by physical presence, regardless of pending
                                // removals. Players were not, but must still validate their row.
                                source.value.1 = at.owner.kind == Kind::Hook;
                                source
                            }),
                        _ => self.locate_resident_attachment_owner(at),
                    }
                }),
            EntityLookup::Found {
                value: (_, true),
                ..
            }
        )
    }

    /// Object ownership for persistence cleanup, never a level-query membership set.
    pub(in crate::game::server_side) fn retained_entity_ids(
        &self,
    ) -> std::collections::HashSet<u32> {
        let mut retained = self.live_entity_ids();
        retained.extend(self.common.persist.off_level.keys().copied());
        retained
    }

    /// The attachments of entities that left the level, dropped: each tick
    /// while any entity has some. Only those entities are looked at, and
    /// nothing else of the entities' memory changes.
    pub fn prune_entity_attachments(&mut self) {
        let alive = self.retained_entity_ids();
        let gone: Vec<u32> = self
            .common
            .persist
            .uuids
            .keys()
            .copied()
            .filter(|id| self.common.entity_attachments.contains_key(id) && !alive.contains(id))
            .collect();
        for id in gone {
            self.common
                .forget_entity_initialization(mod_api::Holder::Entity(id));
            self.common.entity_attachments.remove(&id);
        }
    }

    pub(in crate::game) fn native_authoritative(&self) -> bool {
        self.common.is_logical_server()
    }

    /// Access a holder's attachment map, to lend to a mod: a server's, whose
    /// synced changes are sent at the pass's end, or a client's copy of what
    /// its server synced.
    #[allow(dead_code)]
    pub(in crate::game::server_side) fn attachment_map(
        &mut self,
        holder: mod_api::Holder,
        access: AttachmentAccess,
    ) -> Result<&mut mod_api::Attachments, mod_api::AttachmentError> {
        self.side_attachment_map(holder, access)
    }

    pub(in crate::game) fn attachment_map_read(
        &mut self,
        holder: mod_api::Holder,
    ) -> Result<Option<&mod_api::Attachments>, mod_api::AttachmentError> {
        if !self.native_authoritative() {
            return Err(mod_api::AttachmentError::MissingHolder);
        }
        let slot = self.resolve_attachment_slot(holder)?;
        self.attachment_map_for_slot(holder, slot)
    }

    /// Borrowed equivalent of [`Self::attachment_map_read`]: runs no `entity_constructing` hook and binds no player map, refusing uninitialized entities with `NeedsMutableHost`.
    pub(in crate::game) fn attachment_map_lent(
        &self,
        holder: mod_api::Holder,
    ) -> Result<Option<&mod_api::Attachments>, mod_api::AttachmentError> {
        if !self.native_authoritative() {
            return Err(mod_api::AttachmentError::MissingHolder);
        }
        let slot = self.lent_attachment_slot(holder)?;
        self.attachment_map_for_slot(holder, slot)
    }

    fn attachment_map_for_slot(
        &self,
        holder: mod_api::Holder,
        slot: LocalAttachmentSlot,
    ) -> Result<Option<&mod_api::Attachments>, mod_api::AttachmentError> {
        use mod_api::AttachmentError;
        match slot {
            LocalAttachmentSlot::Entity(id) => Ok(self.common.entity_attachments.get(&id)),
            LocalAttachmentSlot::ActingPlayer => Ok(Some(&self.common.player_state.attachments)),
            LocalAttachmentSlot::Guest(conn) => {
                let guests = &self
                    .server
                    .lan
                    .as_ref()
                    .ok_or(AttachmentError::MissingHolder)?
                    .hub
                    .guests;
                let index = guests
                    .connection_index(conn)
                    .ok_or(AttachmentError::MissingHolder)?;
                Ok(Some(&guests[index].attachments))
            }
            LocalAttachmentSlot::World => {
                super::mod_api_host::world_attachment_ref(&self.common.world, holder)
            }
        }
    }

    fn lent_attachment_slot(
        &self,
        holder: mod_api::Holder,
    ) -> Result<LocalAttachmentSlot, mod_api::AttachmentError> {
        match holder {
            mod_api::Holder::Entity(id) => {
                self.validate_entity_attachment_residency(id)?;
                self.validate_entity_attachment_compound(id)?;
                if self.owes_entity_construction(id) {
                    return Err(mod_api::AttachmentError::NeedsMutableHost);
                }
                Ok(LocalAttachmentSlot::Entity(id))
            }
            mod_api::Holder::Player(uuid) => self.resolve_player_attachment_slot(uuid),
            _ => Ok(LocalAttachmentSlot::World),
        }
    }

    /// Whether [`Self::resolve_attachment_slot`] would fire `entity_constructing` for entity `id` on access.
    fn owes_entity_construction(&self, id: u32) -> bool {
        let holder = mod_api::Holder::Entity(id);
        mod_api::__private::listened(mod_api::HookId::EntityConstructing)
            && !self.common.entity_initialization.is_constructing(holder)
            && !self
                .common
                .entity_initialization
                .initialized
                .contains(&holder)
            && self
                .entity(id)
                .and_then(|entity| self.entity_kind(entity)?.id(self))
                .is_some()
    }

    /// Read-only attachment view (`AttachmentKey::read`) over [`mod_api::AttachmentStoreRead`].
    pub fn attachments_read(&self) -> &dyn mod_api::AttachmentStoreRead {
        self
    }

    /// `attachment_map` without recording the holder for the sync. Inside a transaction, the
    /// map is kept as it was on its first access, so an abort puts it back.
    pub fn attachment_map_quiet(
        &mut self,
        holder: mod_api::Holder,
        access: AttachmentAccess,
    ) -> Result<&mut mod_api::Attachments, mod_api::AttachmentError> {
        if !self.native_authoritative() {
            return Err(mod_api::AttachmentError::MissingHolder);
        }
        self.journal_attachments(holder);
        self.attachment_slot(holder, access)
    }

    /// Bind first-store contents to their real owner, including writes made before
    /// insertion by EntityConstructing listeners. Never invent a temporary owner.
    pub fn bind_resident_entity_attachments(
        &mut self,
        id: u32,
    ) -> Result<(), mod_api::AttachmentError> {
        use mod_api::AttachmentError;
        let id = std::num::NonZeroU32::new(id).ok_or(AttachmentError::MissingHolder)?;
        if matches!(
            self.with_resident_slot(&self.dim.key(), id, |slot| slot.is_bound()),
            super::entity_residency::SlotAccess::Done(true)
        ) {
            return Ok(());
        }
        if !matches!(
            self.server_resident_entity(id.get()),
            sunrise_sim::join_seq::residency::table::EntityLookup::Found {
                value,
                ..
            } if saved_binding_target(value)
        ) {
            return Ok(());
        }
        if !self.common.entity_attachments.contains_key(&id.get()) {
            return Ok(());
        }
        // Cleanup owns per-level UUID metadata, while attachment maps are global.
        // Record the actual part identity so its level alone retires its map.
        if self.level_dragon_part(id.get()).is_some() {
            let uuid = self.uuid_for(id.get());
            self.common.persist.uuids.insert(id.get(), uuid);
        }
        let level = self
            .level(self.common.dim.id())
            .ok_or(AttachmentError::MissingHolder)?;
        let holder =
            mod_api::AttachmentHolder::Entity(mod_api::EntityRef::new(level.epoch(), id.get()));
        let index = self
            .common
            .attachment_indexes
            .entry(self.common.dim)
            .or_default()
            .clone();
        let mut map = self.common.entity_attachments.remove(&id.get()).unwrap();
        self.with_resident_slot(&self.common.dim.key(), id, |slot| {
            if !slot.is_bound() {
                slot.bind(&mut map, &index, holder);
            }
        });
        self.common.entity_attachments.insert(id.get(), map);
        Ok(())
    }

    /// The exact parked player addressed by a holder, including before placement. Shared
    /// with the journal so rollback restores the map used by the attachment operation.
    pub(in crate::game) fn attachment_player_connection(&self, uuid: u128) -> Option<u32> {
        let conn = self
            .common
            .entity_initialization
            .constructing_player_connection(uuid)
            .or_else(|| self.cloning_guest(uuid).map(|guest| guest.conn))
            .or_else(|| {
                let host = self.server.lan.as_ref()?;
                Some(host.hub.holder_guest(uuid, self.common.dim.id())?.conn)
            })?;
        (!self.server.lan_guest_swaps.contains(&conn)).then_some(conn)
    }
}

enum LocalAttachmentSlot {
    Entity(u32),
    ActingPlayer,
    Guest(u32),
    World,
}

impl crate::game::ServerGame<'_> {
    /// Where `holder`'s attachment map lives now: an entity's by its object ID, a player's where
    /// their state is (swapped in for a guest's turn, or kept beside), the world's others.
    pub fn attachment_slot(
        &mut self,
        holder: mod_api::Holder,
        access: AttachmentAccess,
    ) -> Result<&mut mod_api::Attachments, mod_api::AttachmentError> {
        use mod_api::AttachmentError;
        match self.resolve_attachment_slot(holder)? {
            LocalAttachmentSlot::Entity(id) => {
                if access == AttachmentAccess::Store {
                    if self
                        .common
                        .persist
                        .removals
                        .contains(&super::commands::Target::Painting(id))
                    {
                        return Err(AttachmentError::MissingHolder);
                    }
                    if !self.common.entity_initialization.is_constructing(holder) {
                        self.common.entity_attachments.entry(id).or_default();
                        self.bind_resident_entity_attachments(id)?;
                    }
                }
                Ok(self.common.entity_attachments.entry(id).or_default())
            }
            LocalAttachmentSlot::ActingPlayer => {
                if access == AttachmentAccess::Store
                    && let Some(conn) = self.server.lan_acting
                {
                    self.bind_player_attachments(conn, true);
                }
                Ok(&mut self.common.player_state.attachments)
            }
            LocalAttachmentSlot::Guest(conn) => {
                if access == AttachmentAccess::Store {
                    self.bind_player_attachments(conn, true);
                }
                self.server
                    .lan
                    .as_mut()
                    .and_then(|host| host.hub.guests.attachments_mut(conn))
                    .map(|attachments| &mut **attachments)
                    .ok_or(AttachmentError::MissingHolder)
            }
            LocalAttachmentSlot::World => world_attachments(&mut self.common.world, holder),
        }
    }

    fn validate_entity_attachment_residency(
        &self,
        id: u32,
    ) -> Result<(), mod_api::AttachmentError> {
        use mod_api::AttachmentError;
        if self
            .common
            .entity_initialization
            .is_constructing(mod_api::Holder::Entity(id))
        {
            return Ok(());
        }
        let nz = std::num::NonZeroU32::new(id).ok_or(AttachmentError::MissingHolder)?;
        check_slot_access(self.check_resident_slot(&self.common.dim.key(), nz))?;
        if !self.attachment_entity_exists(id) {
            return Err(AttachmentError::MissingHolder);
        }
        Ok(())
    }

    fn validate_entity_attachment_compound(&self, id: u32) -> Result<(), mod_api::AttachmentError> {
        attachment_compound(
            self.common
                .persist
                .raw
                .get(&id)
                .and_then(|tag| tag.get(ATTACHMENTS_KEY)),
        )?;
        Ok(())
    }

    fn resolve_player_attachment_slot(
        &self,
        uuid: u128,
    ) -> Result<LocalAttachmentSlot, mod_api::AttachmentError> {
        use mod_api::AttachmentError;
        if self.server.lan_acting_uuid == Some(uuid) {
            return Ok(LocalAttachmentSlot::ActingPlayer);
        }
        let conn = self
            .attachment_player_connection(uuid)
            .ok_or(AttachmentError::MissingHolder)?;
        Ok(LocalAttachmentSlot::Guest(conn))
    }

    fn resolve_attachment_slot(
        &mut self,
        holder: mod_api::Holder,
    ) -> Result<LocalAttachmentSlot, mod_api::AttachmentError> {
        match holder {
            mod_api::Holder::Entity(id) => {
                self.validate_entity_attachment_residency(id)?;
                self.initialize_entity_on_access(holder);
                self.validate_entity_attachment_compound(id)?;
                Ok(LocalAttachmentSlot::Entity(id))
            }
            mod_api::Holder::Player(uuid) => self.resolve_player_attachment_slot(uuid),
            _ => Ok(LocalAttachmentSlot::World),
        }
    }
}

fn check_slot_access(
    access: super::entity_residency::SlotAccess<()>,
) -> Result<(), mod_api::AttachmentError> {
    use super::entity_residency::SlotAccess;
    use mod_api::AttachmentError;
    use sunrise_sim::join_seq::residency::Kind;
    match access {
        SlotAccess::Done(()) => Ok(()),
        SlotAccess::Taken => Err(AttachmentError::HolderBusy),
        SlotAccess::Missing => Err(AttachmentError::MissingHolder),
        SlotAccess::UnsupportedKind(kind) => {
            let name = match kind {
                Kind::Mob => "mob",
                Kind::Item => "item",
                Kind::Orb => "orb",
                Kind::Projectile => "projectile",
                Kind::Stand => "armorstand",
                Kind::Frame => "itemframe",
                Kind::Painting => "painting",
                Kind::Boat => "boat",
                Kind::Cart => "minecart",
                Kind::Other => "other",
                Kind::Fangs => "fangs",
                Kind::Crystal => "crystal",
                Kind::Dragon => "dragon",
                Kind::Tnt => "tnt",
                Kind::Falling => "falling",
                Kind::Rocket => "rocket",
                Kind::Trident => "trident",
                Kind::Spawner => "spawner",
                Kind::Cloud => "cloud",
                Kind::Bolt => "bolt",
                Kind::Cushion => "cushion",
                Kind::Knot => "knot",
                Kind::Player => "player",
                Kind::Hook => "hook",
                Kind::General => "general",
                Kind::DragonPart => "dragonpart",
            };
            Err(AttachmentError::UnsupportedHolder(name))
        }
    }
}

use sunrise_gameplay_common::game::side_ops::modapi::ModapiSideGameExt as _;

use sunrise_gameplay_common::game::entity_initialization_common::EntityInitializationCommonGameExt1 as _;

use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{
        AttachmentDescriptor, AttachmentError, AttachmentKey, EntityConstructingEvent, Holder,
        Hooks, HostSide,
    };
    use sunrise_core::{
        geometry::Vec3,
        nbt::{Compound, Tag},
    };
    use sunrise_sim::{join_seq::Joined, mobs::Mob};

    struct ConstructionListener;
    #[mod_api::__subscriptions]
    impl Hooks for ConstructionListener {
        fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
            r.register_attachment_type(AttachmentDescriptor::new("borrowed_test:mark", || 0i32))
                .unwrap();
        }
        fn entity_constructing(&self, host: HostSide<'_>, event: &mut EntityConstructingEvent) {
            if let (HostSide::Server(host), Holder::Entity(_)) = (host, event.holder) {
                let key: AttachmentKey<i32> =
                    mod_api::testing::attachment_key("borrowed_test", "mark");
                key.set(host, event.holder, 77).unwrap();
            }
        }
    }

    #[test]
    fn check_slot_access_maps_every_residency_outcome() {
        use crate::game::entity_residency::SlotAccess;
        use sunrise_sim::join_seq::residency::Kind;
        assert_eq!(check_slot_access(SlotAccess::Done(())), Ok(()));
        assert_eq!(
            check_slot_access(SlotAccess::Taken),
            Err(AttachmentError::HolderBusy)
        );
        assert_eq!(
            check_slot_access(SlotAccess::Missing),
            Err(AttachmentError::MissingHolder)
        );
        assert_eq!(
            check_slot_access(SlotAccess::UnsupportedKind(Kind::Player)),
            Err(AttachmentError::UnsupportedHolder("player"))
        );
        assert_eq!(
            check_slot_access(SlotAccess::UnsupportedKind(Kind::Hook)),
            Err(AttachmentError::UnsupportedHolder("hook"))
        );
        assert_eq!(
            check_slot_access(SlotAccess::UnsupportedKind(Kind::Mob)),
            Err(AttachmentError::UnsupportedHolder("mob"))
        );
    }

    #[test]
    #[ignore = "daily"]
    fn borrowed_read_preserves_authoritative_holder_validation() {
        let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
            "borrowed_test",
            Box::new(ConstructionListener),
        )]
        .into();
        mod_platform::testing::with_mods(mods, || {
            let root = crate::prepared_test_root::prepared_root(&[
                sunrise_core::prepared_test_support::SERVER_INPUTS,
            ]);
            crate::game::native_entity_refs::tests::with_game_at(root, |game| {
                let key: AttachmentKey<i32> =
                    mod_api::testing::attachment_key("borrowed_test", "mark");
                crate::game::native_entity_refs::tests::fixture_resident_column(
                    &mut game.world,
                    (0, 0),
                );
                let kind = game.res.mob_types().get("minecraft:pig").unwrap().clone();
                game.entities
                    .mobs
                    .push(Mob::new(410, kind, Vec3::ZERO, 0.0));
                let entity = Holder::Entity(410);

                // Unknown player UUID refuses with MissingHolder even when EntityConstructing is listened.
                assert_eq!(
                    key.read(&*game, Holder::Player(0xdead_beef), |v| v.copied()),
                    Err(AttachmentError::MissingHolder)
                );
                assert_eq!(
                    key.get_existing(game, Holder::Player(0xdead_beef), |v| v.copied()),
                    Err(AttachmentError::MissingHolder)
                );

                // Taken entity refuses with HolderBusy on both borrowed and mutable routes.
                let join = game.entities.mobs[0].join_seq();
                let taken = game.entities.mobs.extract(join).unwrap();
                assert_eq!(
                    key.read(&*game, entity, |v| v.copied()),
                    Err(AttachmentError::HolderBusy)
                );
                assert_eq!(
                    key.get_existing(game, entity, |v| v.copied()),
                    Err(AttachmentError::HolderBusy)
                );
                game.entities.mobs.put_back(0, taken);

                // Reject a malformed namespace both before and during construction.
                game.common.persist.raw.insert(
                    410,
                    Tag::Compound(Compound::from([(ATTACHMENTS_KEY.into(), Tag::Int(9))])),
                );
                assert_eq!(
                    key.read(&*game, entity, |v| v.copied()),
                    Err(AttachmentError::InvalidNamespace)
                );
                // Construction marks the holder initialized before dispatching the hook.
                game.common.entity_initialization.initialized.insert(entity);
                game.common.entity_initialization.active = Some(
                    sunrise_gameplay_common::game::entity_initialization_common::Construction::Holder(
                        entity,
                    ),
                );
                assert_eq!(
                    key.read(&*game, entity, |v| v.copied()),
                    Err(AttachmentError::InvalidNamespace)
                );
                assert_eq!(
                    key.get_existing(game, entity, |v| v.copied()),
                    Err(AttachmentError::InvalidNamespace)
                );
                game.common.entity_initialization.active = None;
                game.common
                    .entity_initialization
                    .initialized
                    .remove(&entity);
                game.common.persist.raw.remove(&410);

                // Uninitialized entity refuses borrowed read with NeedsMutableHost until mutable access constructs it.
                assert_eq!(
                    key.read(&*game, entity, |v| v.copied()),
                    Err(AttachmentError::NeedsMutableHost)
                );
                assert_eq!(key.get_existing(game, entity, |v| v.copied()), Ok(Some(77)));
                assert_eq!(key.read(&*game, entity, |v| v.copied()), Ok(Some(77)));
            });
        });
    }

    #[test]
    #[ignore = "daily"]
    fn borrowed_player_read_refuses_swapped_out_guest_during_nested_turn() {
        let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
            "borrowed_test",
            Box::new(ConstructionListener),
        )]
        .into();
        mod_platform::testing::with_mods(mods, || {
            let root = crate::prepared_test_root::prepared_root(&[
                sunrise_core::prepared_test_support::SERVER_INPUTS,
            ]);
            crate::game::native_guest_turn_tests::with_guests_at(root, |game| {
                let key: AttachmentKey<i32> =
                    mod_api::testing::attachment_key("borrowed_test", "mark");
                let outer = Holder::Player(12);
                let inner = Holder::Player(13);
                key.set(game, outer, 10).unwrap();
                key.set(game, inner, 20).unwrap();
                game.as_guest(12, |game| {
                    // Mutate outer guest's active state so it diverges from any inactive backing copy.
                    key.set(game, outer, 15).unwrap();
                    assert_eq!(key.read(&*game, outer, |v| v.copied()), Ok(Some(15)));
                    game.as_guest(13, |game| {
                        assert_eq!(game.server.lan_guest_swaps, [12, 13]);
                        // Outer guest is swapped out: borrowed read refuses MissingHolder just like mutable read.
                        assert_eq!(
                            key.read(&*game, outer, |v| v.copied()),
                            Err(AttachmentError::MissingHolder)
                        );
                        assert_eq!(
                            key.get_existing(game, outer, |v| v.copied()),
                            Err(AttachmentError::MissingHolder)
                        );
                        // Active inner guest reads normally.
                        assert_eq!(key.read(&*game, inner, |v| v.copied()), Ok(Some(20)));
                    })
                    .unwrap();
                    assert_eq!(key.read(&*game, outer, |v| v.copied()), Ok(Some(15)));
                })
                .unwrap();
            });
        });
    }
}
