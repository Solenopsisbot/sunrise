//! A fake host answers an item's creator mod, a player's profile and the client's input.
use crate::Players;
use crate::prelude::{ClientInputClientHost, ItemsHost};
use crate::testing::FakeHost;
use crate::{ClientModifiers, Identifier, ItemResource, ItemStack};

#[test]
fn a_fake_host_answers_an_items_creator_mod_from_its_namespace() {
    let mut host = FakeHost::new();
    host.registries
        .resolve_items([
            Identifier::parse("test:osmium").unwrap(),
            Identifier::parse("minecraft:stone").unwrap(),
        ])
        .unwrap();
    let creator = |host: &FakeHost, id: &str| {
        let id = Identifier::parse(id).unwrap();
        let stack = ItemStack::new(host.item_key(&id).unwrap(), 1).unwrap();
        ItemResource::of(&stack).creator_mod_id(host)
    };

    // A mod's item names its mod; vanilla's item names `minecraft`, as the game answers before
    // any item Part answers another.
    assert_eq!(creator(&host, "test:osmium").as_deref(), Some("test"));
    assert_eq!(
        creator(&host, "minecraft:stone").as_deref(),
        Some("minecraft")
    );
}

#[test]
fn a_fake_host_answers_a_players_profile_from_the_players_and_the_user_cache() {
    let mut host = FakeHost::new();
    host.join(1, 10).name = "Solenopsisbot".to_owned();
    host.players.set_profile(2, "Notch");

    let by_uuid = |host: &FakeHost, uuid| {
        Players::profile_by_uuid(&host.players, uuid)
            .map(|profile| (profile.uuid, profile.name.to_owned()))
    };
    assert_eq!(by_uuid(&host, 1), Some((1, "Solenopsisbot".to_owned())));
    assert_eq!(by_uuid(&host, 2), Some((2, "Notch".to_owned())));
    assert_eq!(by_uuid(&host, 3), None);

    // A name finds an account any case, online or cached.
    let by_name = |host: &FakeHost, name: &str| {
        Players::profile_by_name(&host.players, name).map(|profile| profile.uuid)
    };
    assert_eq!(by_name(&host, "solenopsisbot"), Some(1));
    assert_eq!(by_name(&host, "NOTCH"), Some(2));
    assert_eq!(by_name(&host, "Steve"), None);

    // A user-cache entry has no login properties, as the game lends it.
    let cached = Players::profile_by_uuid(&host.players, 2).unwrap();
    assert_eq!(cached.properties().len(), 0);
}

#[test]
fn a_fake_host_answers_the_input_a_screen_reads() {
    let mut host = FakeHost::new();
    // Nothing set: the state before any input, not a panic.
    assert_eq!(host.cursor(), [0.0, 0.0]);
    assert_eq!(host.millis(), 0);
    assert_eq!(host.modifiers(), ClientModifiers::default());

    host.client
        .set_cursor([12.0, 34.0])
        .set_millis(1_500)
        .set_modifiers(ClientModifiers::new(1));
    assert_eq!(host.cursor(), [12.0, 34.0]);
    assert_eq!(host.millis(), 1_500);
    assert!(host.modifiers().shift());
    assert!(!host.modifiers().control());
}
