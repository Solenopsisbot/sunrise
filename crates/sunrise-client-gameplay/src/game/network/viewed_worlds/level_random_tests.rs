use super::super::worlds::ViewedWorld;
use crate::game::ClientGame;
use crate::game::client_side::remote_client::RemoteDimensionEntry;
use crate::game::native_entity_refs::tests::with_client_game;
use sunrise_client::level_loading::Reason;
use sunrise_level::world::World;
use sunrise_protocol::{connection::Pipe, packets::play};

const OVERWORLD: &str = "minecraft:overworld";
const NETHER: &str = "minecraft:the_nether";

fn spawn(dimension: &str) -> play::SpawnInfo {
    play::SpawnInfo {
        dimension_type: 0,
        dimension: dimension.into(),
        seed: 0,
        game_type: 0,
        previous_game_type: None,
        debug: false,
        flat: true,
        last_death: None,
        portal_cooldown: 0,
        sea_level: 63,
    }
}

fn level_random(game: &mut ClientGame<'_>) -> u64 {
    game.client.particles.0.level_random().state()
}

fn respawn(game: &mut ClientGame<'_>, lp: &mut crate::game::ClientTurn, dimension: &str) {
    let packet = play::Respawn {
        spawn: spawn(dimension),
        keep: super::KEEP_ALL_DATA,
    };
    game.enter_respawn_level(lp, &packet, RemoteDimensionEntry::Respawn, Reason::Other);
}

/// `ClientLevel`'s own `Level.random` starts afresh with each level and lives as long as it does.
#[test]
#[ignore = "daily"]
fn each_client_level_starts_its_own_level_random() {
    with_client_game(|game| {
        game.with_here(|game, lp| {
            let (client, _server) = Pipe::pair();
            game.connect_local(lp, client, "LevelRandom").unwrap();
            let mut states = vec![level_random(game)];
            let login = spawn(OVERWORLD);
            for _ in 0..2 {
                game.enter_remote_dimension(lp, &login, RemoteDimensionEntry::Login, Reason::Other);
                states.push(level_random(game));
            }
            respawn(game, lp, OVERWORLD);
            assert_eq!(
                states.last(),
                Some(&level_random(game)),
                "a same-level respawn keeps the level"
            );
            respawn(game, lp, NETHER);
            states.push(level_random(game));

            let air = game.common.res.facts().air;
            let remote = game.client.remote.as_mut().unwrap();
            let format = remote.level_format(&login);
            let mut world = World::new(air, 0);
            world.shape = format.shape;
            let viewed = ViewedWorld::new(OVERWORLD.into(), format.chunk_format, None, world, 16);
            remote.viewed.insert(1, 1, viewed);
            respawn(game, lp, OVERWORLD);
            let remote = game.client.remote.as_ref().unwrap();
            assert_eq!(remote.level, OVERWORLD);
            assert!(
                remote.viewed.get(1).is_none(),
                "the view was travelled into"
            );
            states.push(level_random(game));

            let distinct: std::collections::HashSet<u64> = states.iter().copied().collect();
            assert_eq!(distinct.len(), states.len(), "{states:?}");
        });
    });
}
