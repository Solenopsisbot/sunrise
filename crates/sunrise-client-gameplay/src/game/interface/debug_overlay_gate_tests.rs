//! F3's debug overlay outside a world (#3422): the overlay belongs to the level HUD, so it
//! only draws while a level exists. F3 still toggles the setting on the title, its world and
//! server lists, its options and a join before the server's `Login`; the overlay shows up
//! once the level is there.
use crate::game::native_entity_refs::tests::with_client_game;
use sunrise_client::debug_entries::Status;
use sunrise_client::debug_keys::KeyAction;
use sunrise_client::hud::HudBatch;
use sunrise_gameplay_common::game::Screen;
use sunrise_protocol::packets::play::{self, Clientbound as C};
use winit::keyboard::KeyCode;

/// F3 pressed and released: the ordinary debug overlay toggle.
fn f3(game: &mut crate::game::ClientGame<'_>) {
    game.debug_key(KeyCode::F3, KeyAction::Press);
    game.debug_key(KeyCode::F3, KeyAction::Release);
}

/// One `draw_debug_overlay_under` frame at 1280x720.
fn overlay_frame(game: &crate::game::ClientGame<'_>) -> HudBatch {
    let mut batch = HudBatch::new([1280, 720], game.client.settings.gui_scale_inputs());
    game.draw_debug_overlay_under(&mut batch, [1280, 720]);
    batch
}

fn spawn() -> play::SpawnInfo {
    play::SpawnInfo {
        dimension_type: 0,
        dimension: "minecraft:overworld".into(),
        seed: 1,
        game_type: 0,
        previous_game_type: None,
        debug: false,
        flat: false,
        last_death: None,
        portal_cooldown: 0,
        sea_level: 63,
    }
}

/// Log in over the pair's pipe and take a position, so the client holds a level and a player.
fn log_in(game: &mut crate::game::ClientGame<'_>) {
    game.handle_packet(C::Login(play::Login {
        player_id: 7,
        hardcore: false,
        levels: vec!["minecraft:overworld".into()],
        max_players: 20,
        chunk_radius: 8,
        simulation_distance: 8,
        reduced_debug_info: false,
        show_death_screen: true,
        limited_crafting: false,
        spawn: spawn(),
        online_mode: false,
        enforces_secure_chat: false,
    }))
    .unwrap();
    game.handle_packet(C::PlayerPosition(play::PlayerPosition {
        teleport: 1,
        position: [0.5, 65.0, 0.5],
        delta: [0.0; 3],
        yaw: 0.0,
        pitch: 0.0,
        relatives: 0,
    }))
    .unwrap();
    assert!(game.common.player.is_some(), "in a world");
    assert!(game.client.remote.as_ref().unwrap().has_level());
}

#[test]
#[ignore = "daily"]
fn the_debug_overlay_draws_only_with_a_level() {
    with_client_game(|game| {
        game.client.title.0 = Some(game.new_title(std::path::PathBuf::from("saves")));
        // An always-on entry would draw the overlay with F3 off; a level is still required.
        game.client
            .debug_entries
            .0
            .set_status("fps", Status::AlwaysOn);
        game.client.screen = Screen::Options;
        assert!(
            !game.debug_overlay_visible(),
            "options opened from the title show no overlay"
        );
        assert!(overlay_frame(game).vertices.is_empty());
        game.client.title.0.as_mut().unwrap().mode = sunrise_client::title::Mode::Select {
            worlds: Vec::new(),
            selected: None,
        };
        assert!(!game.debug_overlay_visible(), "the world list");
        game.client.screen = Screen::Playing;
        f3(game);
        assert!(
            game.client.debug,
            "F3 still toggles the setting outside a world"
        );
        assert!(!game.debug_overlay_visible(), "the title");
        assert!(
            overlay_frame(game).vertices.is_empty(),
            "nothing may paint without a level"
        );
        // Joining a server: the connection exists, the Login that makes the level has not come.
        game.client.title.0 = None;
        let (pipe, server) = sunrise_protocol::connection::Pipe::pair();
        game.connect_local(pipe, "OverlayGate").unwrap();
        assert!(!game.client.remote.as_ref().unwrap().has_level());
        assert!(!game.debug_overlay_visible(), "the joining screen");
        assert!(overlay_frame(game).vertices.is_empty());
        // Login: the level is there, and the overlay toggled on at the title shows.
        log_in(game);
        assert!(game.debug_overlay_visible());
        assert!(
            !overlay_frame(game).vertices.is_empty(),
            "the overlay draws in a world"
        );
        // F1 hides it with no screen open, and an open screen keeps it.
        game.client.chat_ui.hide_gui = true;
        assert!(!game.debug_overlay_visible());
        game.client.screen = Screen::Paused;
        assert!(game.debug_overlay_visible());
        game.client.chat_ui.hide_gui = false;
        game.client.screen = Screen::Playing;
        // F3 off: the always-on entry keeps it drawn.
        f3(game);
        assert!(!game.client.debug);
        assert!(game.debug_overlay_visible());
        // Reconfiguration clears the client level: the overlay hides until the next Login.
        game.client.remote.as_mut().unwrap().reconfiguring = Some(0);
        assert!(!game.debug_overlay_visible(), "reconfiguring has no level");
        assert!(overlay_frame(game).vertices.is_empty());
        // Returning to the title clears the remote connection completely.
        game.client.remote = None;
        assert!(!game.debug_overlay_visible(), "disconnected has no level");
        drop(server);
    });
}
