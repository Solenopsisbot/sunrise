use crate::prelude::BlockEntitiesHost;
use crate::testing::FakeHost;

#[test]
fn abort_restores_the_fake_resident_without_reusing_its_replacements_handle() {
    let mut host = FakeHost::new();
    let level = host.level.level();
    let pos = [0, 64, 0];
    host.level.block_entity(pos);
    let original = host.block_entity(level, pos).unwrap();

    let discarded = host.with_test_transaction(|host, _| {
        host.level.remove_block_entity(pos).unwrap();
        host.level.block_entity(pos);
        let tentative = host.block_entity(level, pos).unwrap();
        assert_ne!(tentative, original);
        (false, tentative)
    });
    assert_eq!(host.block_entity(level, pos), Some(original));

    host.level.remove_block_entity(pos).unwrap();
    host.level.block_entity(pos);
    let replacement = host.block_entity(level, pos).unwrap();
    assert_ne!(replacement, original);
    assert_ne!(replacement, discarded);
}

#[test]
fn fake_level_declines_to_lend_a_random_stream() {
    let mut host = FakeHost::new();
    let level = host.level.level();
    assert_eq!(level.with_random(&mut host, |_| true), None);
}

#[test]
fn fake_host_refuses_block_entity_set_ticking_as_stale() {
    let mut host = FakeHost::new();
    let level = host.level.level();
    let pos = [0, 64, 0];
    host.level.block_entity(pos);
    let entity = host.block_entity(level, pos).unwrap();
    assert_eq!(
        entity.set_ticking(&mut host, false),
        Err(crate::BlockEntityError::Stale)
    );
    assert_eq!(
        entity.set_ticking(&mut host, true),
        Err(crate::BlockEntityError::Stale)
    );
}

#[test]
fn player_level_and_dimension_reads() {
    use crate::host::entities::EntitiesHost;
    use crate::host::players::PlayersHost;
    let mut host = FakeHost::new();
    let overworld = host.level("minecraft:overworld").unwrap();
    let nether = crate::LevelRef::new(overworld.epoch(), crate::DimensionKey::NETHER);
    host.join(1, 10);
    host.join(2, 20).level = nether;
    let p1 = host.player(1).unwrap();
    let p2 = host.player(2).unwrap();
    let unknown = crate::__private::game::player_ref(p1.epoch(), p1.record(), 99);
    let stale = crate::__private::game::player_ref(
        crate::WorldEpoch::new(p1.epoch().get() + 1),
        p1.record(),
        p1.uuid(),
    );
    let replaced = crate::__private::game::player_ref(p2.epoch(), p2.record(), p1.uuid());
    for invalid in [unknown, stale, replaced] {
        assert_eq!(invalid.level(&host), None);
        assert_eq!(invalid.dimension(&host), None);
    }
    assert_eq!(p1.level(&host), Some(overworld));
    assert_eq!(
        p1.dimension(&host),
        Some(crate::Identifier::parse("minecraft:overworld").unwrap())
    );
    assert_eq!(p2.level(&host), Some(nether));
    assert_eq!(
        p2.dimension(&host),
        Some(crate::Identifier::parse("minecraft:the_nether").unwrap())
    );
    host.players = Default::default();
    for disconnected in [p1, p2] {
        assert_eq!(disconnected.level(&host), None);
        assert_eq!(disconnected.dimension(&host), None);
    }
}

#[test]
fn fresh_fake_player_kind_has_player_id() {
    use crate::host::players::PlayersHost;
    let mut host = FakeHost::new();
    host.join(1, 10);
    host.resolve_entity_types().unwrap();
    host.level.entity(20, "minecraft:player");
    let player = host.player(1).unwrap();
    let entity = crate::prelude::EntitiesBackend::player_body(&host, player)
        .unwrap()
        .entity();
    let kind = entity.kind(&host).unwrap();
    assert_eq!(kind.id(&host).as_deref(), Some("minecraft:player"));
}

#[test]
#[should_panic(
    expected = "fake entity kind test:late was not declared before entity-type resolution"
)]
fn an_undeclared_fake_entity_kind_after_resolution_is_a_setup_error() {
    crate::parts::install_input(crate::__private::parts_installation::InstalledInput::default());
    let mut host = FakeHost::new();
    host.level.entity(20, "test:declared");
    host.resolve_entity_types().unwrap();
    host.level.entity(21, "test:declared");
    // An existing id keeps its kind; the unused argument does not declare a new one.
    assert_eq!(host.level.entity(20, "test:unused").kind, "test:declared");
    host.level.entity(22, "test:late");
}

#[test]
fn fake_host_resolves_block_entity_part_holder_and_rejects_stale_or_other_level() {
    let mut host = FakeHost::new();
    let level = host.level.level();
    let pos = [1, 64, 2];
    host.level.block_entity(pos);
    let entity = host.block_entity(level, pos).unwrap();

    assert_eq!(
        crate::LevelHost::block_entity_part_holder(&host, entity),
        Ok(sunrise_mod_runtime::attachments::Holder::BlockEntity(pos))
    );
    let other_level = crate::BlockEntityRef {
        level: crate::LevelRef::new(level.epoch(), crate::DimensionKey::NETHER),
        ..entity
    };
    assert_eq!(
        crate::LevelHost::block_entity_part_holder(&host, other_level),
        Err(crate::PartStateError::OtherLevel)
    );
    host.level.remove_block_entity(pos).unwrap();
    assert_eq!(
        crate::LevelHost::block_entity_part_holder(&host, entity),
        Err(crate::PartStateError::Stale)
    );
}

#[test]
fn fake_living_declines_broadcast_item_break() {
    use crate::prelude::ItemsHost;
    let mut host = FakeHost::new();
    let id = crate::Identifier::parse("minecraft:diamond_pickaxe").unwrap();
    host.registries.resolve_items([id.clone()]).unwrap();
    let stack = crate::ItemStack::new(host.item_key(&id).unwrap(), 1).unwrap();
    let living = crate::LivingRef::new(crate::EntityRef::new(
        host.level.level().epoch(),
        crate::EntityId::new(7).unwrap(),
        crate::Incarnation::ENTITY,
    ));
    assert!(!living.broadcast_item_break(&mut host, crate::EquipmentSlot::MainHand, &stack));
}

#[test]
fn known_uuid_reads_current_and_refuses_stale_zero_and_unavailable() {
    use crate::host::entities::EntitiesHost;
    let mut host = FakeHost::new();
    host.join(111, 10);
    host.join(0, 11);
    host.level.entity(20, "minecraft:pig").uuid = 222;
    host.level.entity(21, "minecraft:pig").uuid = 0;
    let player = host.entity(10).unwrap();
    assert_eq!(player.known_uuid(&host), Some(111));
    let stale_incarnation = crate::EntityRef::new(
        player.epoch(),
        player.id(),
        crate::Incarnation::new(2).unwrap(),
    );
    assert_eq!(stale_incarnation.known_uuid(&host), None);
    let stale_epoch = crate::EntityRef::new(
        crate::WorldEpoch::new(player.epoch().get() + 1),
        player.id(),
        player.incarnation(),
    );
    assert_eq!(stale_epoch.known_uuid(&host), None);
    assert_eq!(host.entity(11).unwrap().known_uuid(&host), None);
    assert_eq!(host.entity(20).unwrap().known_uuid(&host), Some(222));
    assert_eq!(host.entity(21).unwrap().known_uuid(&host), None);
    struct Bare;
    impl crate::Host for Bare {}
    crate::impl_host_areas!(Bare);
    assert_eq!(player.known_uuid(&Bare), None);
}
