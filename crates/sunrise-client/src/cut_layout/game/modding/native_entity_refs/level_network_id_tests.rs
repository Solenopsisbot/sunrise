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
        game.with_turn(|game,lp| {
        game.options.dedicated = Some(Vec::new());
        game.build_registries();
        for (x, last) in [(8.5, 1), (9.5, 2)] {
            assert!(game.as_console(lp, |game,lp| game.run_command(lp, &format!(
                "summon zombie {x} 70 8.5 {{UUID:[I;7,0,0,{last}],NoAI:1b}}"
            ))));
        }
        // One more, in the Nether the Overworld's tick parks.
        assert!(game.as_console(lp, |game,lp| game.run_command(lp,
            "execute in minecraft:the_nether run summon zombie 8.5 70 8.5 {UUID:[I;7,0,0,3],NoAI:1b}"
        )));
        let here = game.level(lp, lp.common.lv.dim().id()).unwrap();
        let parked = game.level(lp, "minecraft:the_nether").unwrap();
        let id = |lp: &sunrise_gameplay::game::server_side::ServerTurn, last: i32| {
            lp.common.lv.store.iter_live_bases().find(|(_,b)| b.uuid==[7,0,0,last]).unwrap().1.id.get()
        };
        let first = game
            .entity(lp,id(lp, 1))
            .expect("the first zombie is resident");
        let second = game
            .entity(lp,id(lp, 2))
            .expect("the second zombie is resident");
        for entity in [first, second] {
            assert_eq!(
                here.entity_by_network_id(&sunrise_gameplay::game::server_side::ServerAtRef {g:game,lp}, entity.id().get()),
                Some(entity),
                "the id an entity carries reads back to the same handle"
            );
        }

        // The Nether's zombie is the Nether's, while that level is parked; its id means nothing
        // to the level in place.
        game.set_root_dim(lp, Dim::Nether).unwrap();
        let far = game
            .entity(lp,id(lp, 3))
            .expect("the Nether zombie is resident");
        game.set_root_dim(lp, Dim::Overworld).unwrap();
        assert_eq!(
            parked.entity_by_network_id(&sunrise_gameplay::game::server_side::ServerAtRef {g:game,lp}, far.id().get()),
            Some(far),
            "a parked level answers its own entity"
        );
        assert_eq!(
            here.entity_by_network_id(&sunrise_gameplay::game::server_side::ServerAtRef {g:game,lp}, far.id().get()),
            None,
            "an id is level-scoped"
        );

        // A removed entity's id stops answering at once; the other one still reads.
        assert!(first.discard(&mut sunrise_gameplay::game::server_side::ServerAt {g:game,lp}));
        assert_eq!(here.entity_by_network_id(&sunrise_gameplay::game::server_side::ServerAtRef {g:game,lp}, first.id().get()), None);
        assert_eq!(here.entity_by_network_id(&sunrise_gameplay::game::server_side::ServerAtRef {g:game,lp}, second.id().get()), Some(second));
        assert_eq!(here.entity_by_network_id(&sunrise_gameplay::game::server_side::ServerAtRef {g:game,lp}, u32::MAX), None);
        assert_eq!(here.entity_by_network_id(&sunrise_gameplay::game::server_side::ServerAtRef {g:game,lp}, 0), None);
    })
    });
}
