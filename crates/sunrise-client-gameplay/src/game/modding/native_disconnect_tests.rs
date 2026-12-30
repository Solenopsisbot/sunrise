//! A client mod leaves the world (#3451). The server half is `native_player_disconnect`.
use super::native_entity_refs::tests::with_client_game;
use mod_api::{ClientDisconnectKind, ClientHost, DisconnectError, Text};
use std::time::{Duration, Instant};
use sunrise_client::title::Mode;
use sunrise_gameplay_common::game::api_values::TryIntoApi;
use sunrise_hooks::connection::By;

fn leave_via_host(
    game: &mut crate::game::ClientGame<'_>,
    lp: &mut crate::game::ClientTurn,
    reason: Option<Text>,
) -> Result<(), DisconnectError> {
    let mut at = crate::game::client_side::ClientAt { g: game, lp };
    let host: &mut dyn ClientHost = &mut at;
    host.disconnect(reason)
}

fn kicked() -> Text {
    Text::translate("mymod.kicked", vec![])
}

/// The client leaves at the end of the frame, not inside the call, and the disconnect screen
/// shows the reason. With no world joined, the call is refused as unavailable.
#[test]
#[ignore = "daily"]
fn a_client_mod_leaves_at_the_end_of_the_frame_with_its_reason() {
    with_client_game(|game| {
        game.with_here(|game, lp| {
        game.client.title.0 = None;
        assert_eq!(
            leave_via_host(game, lp, Some(kicked())),
            Err(DisconnectError::Unavailable)
        );
        game.native_leave_if_asked(lp).unwrap();
        let (pipe, _server) = sunrise_protocol::connection::Pipe::pair();
        game.connect_local(lp, pipe, "Steve").unwrap();
        assert_eq!(leave_via_host(game, lp, Some(kicked())), Ok(()));
        assert!(
            game.client.remote.is_some(),
            "still connected until the frame ends"
        );
        game.native_leave_if_asked(lp).unwrap();
        assert!(game.client.remote.is_none());
        let mode = &game.client.title.0.as_ref().expect("the title screen").mode;
        assert!(
            matches!(
                mode,
                Mode::Multiplayer(sunrise_client::multiplayer::Screen::Disconnected { reason, .. })
                    if reason.plain() == "mymod.kicked"
            ),
            "the disconnect screen with the reason"
        );
    })
    });
}

/// A request made in one world never leaves the next: the world switches before the frame
/// ends, and the client stays in the new one.
#[test]
#[ignore = "daily"]
fn a_leave_request_does_not_follow_a_world_switch() {
    with_client_game(|game| {
        game.with_here(|game, lp| {
            game.client.title.0 = None;
            let (pipe, _server) = sunrise_protocol::connection::Pipe::pair();
            game.connect_local(lp, pipe, "Steve").unwrap();
            assert_eq!(leave_via_host(game, lp, Some(kicked())), Ok(()));
            game.native_lifecycle.begin_open(None);
            game.native_leave_if_asked(lp).unwrap();
            assert!(game.client.remote.is_some(), "the new world is not left");
            assert!(game.client.title.0.is_none());
            // Nothing is left over for a later frame either.
            game.native_leave_if_asked(lp).unwrap();
            assert!(game.client.remote.is_some());
        })
    });
}

/// The disconnect screen renders the reason in the player's language: a translatable reason
/// reads as its translation and a plain-text one is unchanged. Both cross the same fallible
/// text conversion the host call uses.
#[test]
#[ignore = "daily"]
fn a_translatable_reason_reads_in_the_players_language() {
    let language = sunrise_game_data::lang::Language::of(
        "fr_fr",
        [
            ("disconnect.lost".into(), "Connexion perdue".into()),
            ("mymod.kicked".into(), "Expulsé par le mod".into()),
        ],
    );
    let ((), _missed) = sunrise_game_data::lang::scoped(language, || {
        for (sent, expected) in [
            (kicked(), "Expulsé par le mod"),
            (Text::literal("You were kicked"), "You were kicked"),
        ] {
            let mut seen = None;
            // A fresh game per case: the first leave saves the integrated world, and a
            // request made while that save is pending is refused as unavailable.
            with_client_game(|game| {
                game.with_here(|game, lp| {
                    game.client.title.0 = None;
                    let (pipe, _server) = sunrise_protocol::connection::Pipe::pair();
                    game.connect_local(lp, pipe, "Steve").unwrap();
                    assert_eq!(leave_via_host(game, lp, Some(sent)), Ok(()));
                    game.native_leave_if_asked(lp).unwrap();
                    seen = game
                        .client
                        .title
                        .0
                        .as_ref()
                        .and_then(|title| match &title.mode {
                            Mode::Multiplayer(
                                sunrise_client::multiplayer::Screen::Disconnected {
                                    reason, ..
                                },
                            ) => Some(reason.plain()),
                            _ => None,
                        });
                })
            });
            assert_eq!(
                seen.as_deref(),
                Some(expected),
                "the disconnect screen reads the reason in the player's language"
            );
        }
    });
}

/// The local disconnect screen does not serialize its reason.
#[test]
#[ignore = "daily"]
fn a_deep_local_disconnect_reason_reaches_the_screen() {
    with_client_game(|game| {
        game.with_here(|game, lp| {
            game.client.title.0 = None;
            let (pipe, _server) = sunrise_protocol::connection::Pipe::pair();
            game.connect_local(lp, pipe, "Steve").unwrap();
            let mut deep = Text::literal("leaf");
            for _ in 0..mod_api::text::MAX_TEXT_DEPTH {
                deep = Text::literal("").append(deep);
            }
            leave_via_host(game, lp, Some(deep)).unwrap();
            assert!(
                game.client.remote.is_some(),
                "the call queues the leave until frame end"
            );
            game.native_leave_if_asked(lp).unwrap();
            assert!(game.client.remote.is_none());
            let Mode::Multiplayer(sunrise_client::multiplayer::Screen::Disconnected {
                reason, ..
            }) = &game.client.title.0.as_ref().unwrap().mode
            else {
                panic!("disconnect screen")
            };
            assert_eq!(reason.plain(), "leaf");
        })
    });
}

const TARGET: &str = "play.example.test:25565";

/// Lose an open connection to `TARGET` and show its Disconnected screen with `reason`.
fn lose_connection(
    game: &mut crate::game::ClientGame<'_>,
    lp: &mut crate::game::ClientTurn,
    transfer: bool,
    reason: &sunrise_game_data::text::Text,
) {
    game.client.title.0 = None;
    let (pipe, _server) = sunrise_protocol::connection::Pipe::pair();
    game.connect_local(lp, pipe, "Steve").unwrap();
    game.connection_starts(TARGET, "Steve", false);
    game.client.connection_transfer = transfer;
    game.connection_ended("Connection reset", None, By::Connection);
    game.leave_server(lp, Some(reason.clone())).unwrap();
}

/// Let the bound disconnect's backoff delay pass.
fn pass_delay(game: &mut crate::game::ClientGame<'_>) {
    let owner = game.client.disconnect_owner.as_mut().expect("bound");
    if owner.due.is_some() {
        owner.due = Some(Instant::now());
    }
}

/// The read carries the screen's own component, and a reconnect is refused before the delay has
/// passed, then queued once.
#[test]
#[ignore = "daily"]
fn an_early_reconnect_is_refused_and_a_due_one_queues_once() {
    with_client_game(|game| {
        game.with_here(|game, lp| {
            let shown = sunrise_game_data::text::Text::translate("disconnect.lost", &[]);
            lose_connection(game, lp, false, &shown);
            let read = game.native_client_last_disconnect().unwrap().unwrap();
            assert_eq!(read.reason, shown.try_into_api().unwrap());
            assert_ne!(read.reason, Text::literal(shown.plain()));
            assert_eq!(read.address.as_deref(), Some(TARGET));
            assert_eq!(read.kind, ClientDisconnectKind::NetworkError);
            assert!(!game.native_client_reconnect(), "before the delay");
            pass_delay(game);
            assert!(game.native_client_reconnect(), "after the delay");
            assert!(!game.native_client_reconnect(), "already queued");
        })
    });
}

/// Another screen, even another Disconnected one, ends the binding.
#[test]
#[ignore = "daily"]
fn a_replaced_disconnect_screen_reads_nothing_and_never_reconnects() {
    with_client_game(|game| {
        game.with_here(|game, lp| {
            let shown = sunrise_game_data::text::Text::literal("lost");
            lose_connection(game, lp, false, &shown);
            pass_delay(game);
            let title = game.client.title.0.as_mut().expect("the title screen");
            title.mode = Mode::Multiplayer(sunrise_client::multiplayer::Screen::Disconnected {
                reason: sunrise_game_data::text::Text::literal("another"),
                retry: None,
                lines: std::cell::Cell::new(1),
            });
            assert_eq!(game.native_client_last_disconnect(), Ok(None));
            assert!(!game.native_client_reconnect());
            game.client.title.0 = None;
            assert_eq!(game.native_client_last_disconnect(), Ok(None));
            assert!(!game.native_client_reconnect());
        })
    });
}

/// A host the server's transfer chose is read but never reconnected to, however long it waits.
#[test]
#[ignore = "daily"]
fn a_transfer_target_is_never_reconnected_to() {
    with_client_game(|game| {
        game.with_here(|game, lp| {
            let shown = sunrise_game_data::text::Text::literal("lost");
            lose_connection(game, lp, true, &shown);
            assert!(game.native_client_last_disconnect().unwrap().is_some());
            let owner = game.client.disconnect_owner.as_mut().expect("bound");
            assert!(owner.due.is_none(), "no attempt is planned");
            owner.due = Some(Instant::now());
            assert!(!game.native_client_reconnect());
        })
    });
}

/// Five attempts at one address, then none until a connection stayed up for a minute.
#[test]
#[ignore = "daily"]
fn reconnect_attempts_stop_at_the_cap() {
    with_client_game(|game| {
        game.with_here(|game, lp| {
            let planned = |game: &mut crate::game::ClientGame<'_>| {
                game.connection_starts(TARGET, "Steve", false);
                game.connection_ended("Connection reset", None, By::Connection);
                let pending = game.client.pending_disconnect.take().expect("pending");
                pending.due.is_some()
            };
            for attempt in 1..=5 {
                assert!(planned(game), "attempt {attempt}");
            }
            assert!(!planned(game), "the sixth");
            let shown = sunrise_game_data::text::Text::literal("lost");
            lose_connection(game, lp, false, &shown);
            assert!(!game.native_client_reconnect(), "past the cap");
            game.client.reconnect_attempts.2 = Instant::now().checked_sub(Duration::from_secs(61));
            assert!(game.client.reconnect_attempts.2.is_some());
            assert!(planned(game), "a stable connection starts afresh");
        })
    });
}
