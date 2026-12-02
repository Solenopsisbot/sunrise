//! `LevelRef::entity_by_network_id` (`Level.getEntity(int)`) on the server: the level answers an
//! entity by the network id a payload carries, from its own id index.
use sunrise_gameplay_common::game::Dim;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;

/// The two zombies of the level in place read back through their own ids, a parked level answers
/// its own entity and never another level's, and a removed entity's id answers `None` at once.
#[test]
#[ignore = "daily"]
fn a_level_reads_its_entity_by_network_id_and_only_its_own() {
    use super::tests::with_resident_game;

    with_resident_game(|game| {
        game.options.dedicated = Some(Vec::new());
        game.build_registries();
        for (x, last) in [(8.5, 1), (9.5, 2)] {
            assert!(game.as_console(|game| game.run_command(&format!(
                "summon zombie {x} 70 8.5 {{UUID:[I;7,0,0,{last}],NoAI:1b}}"
            ))));
        }
        // One more, in the Nether the Overworld's tick parks.
        assert!(game.as_console(|game| game.run_command(
            "execute in minecraft:the_nether run summon zombie 8.5 70 8.5 {UUID:[I;7,0,0,3],NoAI:1b}"
        )));
        let here = game.level(game.dim.id()).unwrap();
        let parked = game.level("minecraft:the_nether").unwrap();
        let id = |game: &sunrise_gameplay::game::ServerGame<'_>, last: i32| {
            let (&id, _) = game
                .persist
                .uuids
                .iter()
                .find(|(_, words)| **words == [7, 0, 0, last])
                .unwrap();
            id
        };
        let first = game
            .entity(id(game, 1))
            .expect("the first zombie is resident");
        let second = game
            .entity(id(game, 2))
            .expect("the second zombie is resident");
        for entity in [first, second] {
            assert_eq!(
                here.entity_by_network_id(game, entity.id()),
                Some(entity),
                "the id an entity carries reads back to the same handle"
            );
        }

        // The Nether's zombie is the Nether's, while that level is parked; its id means nothing
        // to the level in place.
        game.enter_level(Dim::Nether).unwrap();
        let far = game
            .entity(id(game, 3))
            .expect("the Nether zombie is resident");
        game.enter_level(Dim::Overworld).unwrap();
        assert_eq!(
            parked.entity_by_network_id(game, far.id()),
            Some(far),
            "a parked level answers its own entity"
        );
        assert_eq!(
            here.entity_by_network_id(game, far.id()),
            None,
            "an id is level-scoped"
        );

        // A removed entity's id stops answering at once; the other one still reads.
        assert!(first.discard(game));
        assert_eq!(here.entity_by_network_id(game, first.id()), None);
        assert_eq!(here.entity_by_network_id(game, second.id()), Some(second));
        assert_eq!(here.entity_by_network_id(game, u32::MAX), None);
        assert_eq!(here.entity_by_network_id(game, 0), None);
    });
}
