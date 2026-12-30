use super::ServerTurn;
use super::native_console::Output;
use super::native_guest_turn_tests::{
    add_fixture_guest_listening, admit_fixture_guests, open_fixture_hub, with_guest_body,
};
use crate::game::ServerGame;
use crate::game::commands::Target;
use crate::game::commands::execute::Source;
use std::sync::{Arc, mpsc::Receiver};
use sunrise_gameplay_common::game::Dim;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
use sunrise_level::chunk::Chunk;
use sunrise_protocol::packets::play::Clientbound;
use sunrise_sim::lan::{Out, PlayerBodies as _};

fn damage_events(rx: &Receiver<Out>) -> usize {
    rx.try_iter()
        .filter(|out| {
            let Out::Packet(body) = out else {
                return false;
            };
            let mut reader = sunrise_protocol::buf::Reader::new(body);
            let id = reader.varint().unwrap();
            matches!(
                Clientbound::decode(id, reader.rest()).unwrap(),
                Clientbound::DamageEvent(_)
            )
        })
        .count()
}

fn health(game: &ServerGame<'_>, conn: u32) -> f32 {
    let host = game.server.lan.as_ref().unwrap();
    let key = game.server.players.locate(host, conn).unwrap();
    game.server.players.body_view(key).unwrap().body.health()
}

/// Past the window, so the next hit is a full one, which is what broadcasts.
fn end_hurt_window(game: &mut ServerGame<'_>) {
    with_guest_body(game, 12, |parts| {
        parts.body.motion_mut().unwrap().health.hurt.cooldown = 0;
    });
}

fn console(game: &mut ServerGame<'_>, lp: &mut ServerTurn, line: &str) {
    for conn in [12, 13] {
        let host = game.server.lan.as_mut().unwrap();
        host.hub.update_guest(conn, |g| g.loaded = true).unwrap();
    }
    let result = game.run_console_command(lp, line, Some(Output::Plain));
    assert!(result.success, "{line}");
}

#[test]
#[ignore = "daily"]
fn damage_from_another_dimension_sends_no_damage_event() {
    sunrise_gameplay_common::game::in_own_process(
        concat!(
            module_path!(),
            "::damage_from_another_dimension_sends_no_damage_event"
        )
        .split_once("::")
        .unwrap()
        .1,
        || {
            super::native_entity_refs::tests::with_game_role(
                super::native_entity_refs::tests::fixture_root(),
                sunrise_gameplay_common::game::execution_role::ExecutionRole::IntegratedServer,
                |game| {
                    game.with_turn(|game, lp| {
                        open_fixture_hub(game, lp);
                        let victim = add_fixture_guest_listening(game, 12);
                        let watcher = add_fixture_guest_listening(game, 13);
                        game.ensure_datapacks(lp);
                        game.build_registries();
                        lp.common
                            .lv
                            .world
                            .chunks
                            .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                        admit_fixture_guests(game, lp, &[12, 13]);
                        for conn in [12, 13] {
                            game.server
                                .lan
                                .as_mut()
                                .unwrap()
                                .hub
                                .update_guest(conn, |g| {
                                    g.loaded = true;
                                    g.load_timeout = 0;
                                })
                                .unwrap();
                        }
                        victim.try_iter().for_each(drop);
                        watcher.try_iter().for_each(drop);

                        let full = health(game, 12);
                        console(game, lp, "damage guest12 1");
                        assert_eq!(health(game, 12), full - 1.0);
                        assert_eq!(damage_events(&victim), 1, "same dimension");
                        assert_eq!(damage_events(&watcher), 1, "same dimension");

                        // A bystander in the source's level, which tracks nobody in the Overworld.
                        let host = game.server.lan.as_mut().unwrap();
                        host.hub
                            .update_guest(13, |g| g.dimension = "minecraft:the_nether".into())
                            .unwrap();

                        end_hurt_window(game);
                        console(
                            game,
                            lp,
                            "execute in minecraft:the_nether run damage guest12 1",
                        );
                        assert_eq!(health(game, 12), full - 2.0);
                        assert_eq!(damage_events(&victim), 0, "other dimension");
                        assert_eq!(damage_events(&watcher), 0, "other dimension");

                        end_hurt_window(game);
                        game.as_player(lp, 12, |game, lp| {
                            game.common.ui.registries.permission = 4;
                            let nether = Source {
                                entity: Some(Target::Player),
                                ..game.server_source_in(lp, Dim::Nether)
                            };
                            assert_eq!(game.execute_line(lp, "damage @s 1", nether), Ok(1));
                        })
                        .unwrap();
                        // The turn publishes what it queued as it ends.
                        assert_eq!(health(game, 12), full - 3.0);
                        assert_eq!(damage_events(&victim), 0, "own hit from elsewhere");
                        assert_eq!(damage_events(&watcher), 0, "own hit from elsewhere");
                    });
                },
            );
        },
    );
}
