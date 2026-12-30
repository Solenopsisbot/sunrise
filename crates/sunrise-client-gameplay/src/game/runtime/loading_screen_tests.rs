//! A lightmap the device refuses at startup, settled before any game exists (`Minecraft.rollbackResourcePacks`).
use super::loading_screen::{Handoff, Loading, Rollback};
use super::native_entity_refs::tests::{fixture_root, test_window};
use super::packs::cloud_pack_fixture::{INNER, write_pack_with};
use super::resource_loader::{LoaderFailure, LoaderMsg, PendingWorldEntry};
use super::startup_menu::StartupMenu;
use crate::game::Settings;
use sunrise_gameplay_common::game::{Options, mods, resource_load::Progress, test_fixtures};

const NAME: &str = "game::client_side::loading_screen_tests::a_lightmap_the_device_refuses_loads_the_start_again_without_the_packs";
const CASE: &str = "SUNRISE_LOADING_SCREEN_CASE";

/// A pack's lightmap writing integers: it loads, and the renderer's light texture (`Rgba8Unorm`) can't take it.
const INTEGER_LIGHTMAP: &str = "#version 330\nlayout(std140) uniform LightmapInfo {\n    float SkyFactor;\n} info;\n\
    layout(location = 0) in vec2 texCoord;\nlayout(location = 0) out ivec4 fragColor;\n\
    void main() {\n    fragColor = ivec4(info.SkyFactor * 255.0);\n}\n";

#[test]
#[ignore = "daily"]
fn a_lightmap_the_device_refuses_loads_the_start_again_without_the_packs() {
    if test_fixtures::run_fresh_cases_with_env(
        NAME,
        CASE,
        &[
            "startup",
            "recovery",
            "no_packs",
            "worker",
            "worker_ui",
            "worker_first",
            "worker_gpu",
        ],
        1,
        &[("WGPU_BACKEND", "vulkan")],
    ) {
        return;
    }
    let case = std::env::var(CASE).unwrap();
    // The loader and the handoff run on a game thread's stack, as the game's own loader does.
    test_fixtures::run_with_game_stack(move || {
        let _gpu = sunrise_client_render::gfx::lock_test_gpu();
        let root = fixture_root();
        mod_platform::__private::test_platform::install();
        test_fixtures::prepare_game_boot(
            &root,
            mod_api::testing::engine_platform::register_game_keys,
        );
        write_pack_with(
            "refused",
            INNER,
            &[(
                "assets/minecraft/shaders/core/lightmap.fsh",
                INTEGER_LIGHTMAP,
            )],
        );
        let mut settings = Settings {
            resource_packs: vec!["file/refused".into()],
            ..Settings::default()
        };
        settings.sunrise.api = sunrise_client::graphics::GraphicsApi::Vulkan;
        // `Minecraft.<init>`: this start is not clean until the game load finishes.
        settings.file.set(
            "startedCleanly",
            sunrise_client::options_file::V::Bool(false),
        );
        let sources = mods::ModsState::default();
        let roots =
            super::packs::startup_root(&root, &settings.resource_packs, &[], &sources).unwrap();
        let context = super::resource_load_client::StartupLoadContext {
            vanilla_root: &root,
            launch_world: None,
            started: std::time::Instant::now(),
        };
        let role = sunrise_gameplay_common::game::execution_role::ExecutionRole::Client;
        let mut loaded = super::resource_load_client::load_resources_sync(
            roots,
            Vec::new(),
            context,
            &mut settings,
            role,
            &Progress::new(),
            &sources,
        )
        .unwrap();
        // The load takes the pack: only the device refuses its lightmap.
        assert_eq!(loaded.pack_error, None);
        assert_eq!(settings.resource_packs, ["file/refused"]);
        // The others: the same refused generation with no pack left to drop; the `worker` cases learn of the recovery from the loader.
        let rollback = match case.as_str() {
            "recovery" => Rollback::Recovering,
            "startup" | "no_packs" | "worker" | "worker_ui" | "worker_first" | "worker_gpu" => {
                Rollback::None
            }
            other => panic!("unknown case {other}"),
        };
        // The loader's `clearResourcePacksOnError` drops them in the `worker` cases.
        if case == "recovery" || case == "no_packs" {
            settings.resource_packs.clear();
        }
        let gui = loaded.gui.take().unwrap();
        assert_eq!(
            gui.atlas.lightmap_origin,
            sunrise_client::gfx::ShaderOrigin::Pack
        );
        // `worker_ui`: the loader's load without the packs publishes the menu bundle; `worker_first`: none was ever published.
        let (gui, published) = match case.as_str() {
            "worker_ui" => (None, Some(gui)),
            "worker_first" => (None, None),
            _ => (Some(gui), None),
        };
        let (_event_loop, window) = test_window([160, 120]);
        let mut options = Options::parse(std::iter::empty()).unwrap().unwrap();
        options.resources = root.clone();
        options.offscreen = true;
        let mut menu = StartupMenu::default();
        menu.pending = Some(PendingWorldEntry::Local {
            folder: "queued".into(),
            name: None,
            seed: Some(1),
            creative: true,
            create: None,
        });
        let mut loading = Loading {
            serve_integrated: |_, _, _, _, _, _, _, _, _| {
                Err("no integrated server before a game exists".into())
            },
            run_component_harness: |_, _, _, _, _, _| {
                Err("no component harness before a game exists".into())
            },
            profile_resolver: test_fixtures::offline_profiles,
            session_verifier: std::sync::Arc::new(|_, _, _| {
                Err(sunrise_sim::lan::SessionVerifyError::Unavailable)
            }),
            window: Some(window),
            renderer: None,
            max_atlas_size: std::sync::Arc::new(std::sync::atomic::AtomicU32::new(
                sunrise_client::hud::MAX_ATLAS_SIZE,
            )),
            boot: sunrise_client::hud::HudAtlas::boot(),
            gui,
            settings,
            fullscreen: sunrise_client::window::FullscreenState::new(false),
            video_modes: Default::default(),
            options: Some(options),
            vanilla_root: root,
            pack_error: None,
            rollback,
            started: std::time::Instant::now(),
            panorama_rotation: Default::default(),
            progress: Progress::new(),
            bar: Default::default(),
            receiver: std::sync::mpsc::channel::<LoaderMsg>().1,
            loaded: None,
            delivered: true,
            handle: None,
            shown: true,
            ui_at: None,
            title_drawn: true,
            menu,
            error: None,
        };
        match case.as_str() {
            "worker" | "worker_ui" | "worker_first" => {
                return worker_failure_in_a_recovery_shows_the_title(&mut loading, published);
            }
            "recovery" => open_a_screen_over_the_title(&mut loading),
            "worker_gpu" => {
                open_a_screen_over_the_title(&mut loading);
                run_the_loader(&mut loading, None, Ok(loaded));
                assert_eq!(loading.rollback, Rollback::Recovering);
                let loaded = loading.take_worker_result().unwrap().unwrap();
                let handoff = loading.finish(loaded);
                recovery_shows_the_title(&mut loading, handoff);
                return a_pick_waits_for_a_new_load(&mut loading);
            }
            _ => {}
        }
        let handoff = loading.finish(loaded);
        if let Ok(Handoff::Game(_)) = handoff {
            panic!("a game started on a renderer without its lightmap");
        }
        match case.as_str() {
            "recovery" => {
                recovery_shows_the_title(&mut loading, handoff);
                return a_pick_waits_for_a_new_load(&mut loading);
            }
            "no_packs" => return no_packs_fails_the_start(&loading, handoff),
            _ => {}
        }
        match handoff {
            Ok(Handoff::Reload) => {}
            Ok(Handoff::Title) => panic!("the title stayed with packs left to drop"),
            Ok(Handoff::Game(_)) => unreachable!(),
            Ok(Handoff::Done) => panic!("the start ended"),
            Err(error) => panic!("the start failed: {error}"),
        }
        assert_eq!(loading.rollback, Rollback::Recovering);
        // `clearResourcePacksOnError`: the selection is cleared and saved, and the same generation loads again without it.
        assert!(loading.settings.resource_packs.is_empty());
        let saved = std::fs::read_to_string(sunrise_gameplay_common::game::options_path()).unwrap();
        let line = |key: &str| {
            saved
                .lines()
                .find(|l| l.starts_with(key))
                .map(str::to_owned)
        };
        let packs = line("resourcePacks:");
        assert!(!saved.contains("file/refused"), "{packs:?}");
        assert_eq!(
            line("startedCleanly:").as_deref(),
            Some("startedCleanly:false")
        );
        assert!(loading.menu.reload_packs);
        assert!(
            loading.loaded.is_some(),
            "the replaced generation waits for its rest to finish"
        );
        let error = loading.pack_error.as_deref().unwrap();
        assert!(
            error.starts_with("minecraft:pipeline/lightmap: "),
            "{error}"
        );
        // Nothing was handed over: the queued world and the menu bundle wait for the next load.
        assert!(
            matches!(loading.menu.pending, Some(PendingWorldEntry::Local { ref folder, .. }) if folder == "queued")
        );
        assert!(loading.options.is_some() && loading.gui.is_some());
        recovery_starts_the_game(&mut loading);
    });
}

/// `clearResourcePacksOnError`: the load without the packs starts the game, then `addResourcePackLoadFailToast(null)`.
fn recovery_starts_the_game(loading: &mut Loading) {
    let mut game = load_again_and_start(loading);
    let id = crate::game::toast_manager::SystemToastId::PackLoadFailure;
    let toast = game
        .client
        .toast_manager
        .system_mut(id)
        .expect("the load-failure toast");
    let title = sunrise_game_data::text::Text::translate("resourcePack.load_fail", &[]);
    assert!(toast.title == title && toast.message.is_none());
    // The title, with no packs screen over it, and the queued world still on its way.
    assert!(!game.client.chat_ui.options.resource_packs_open());
    assert_eq!(game.client.chat_ui.options.resource_error, None);
    assert!(
        matches!(game.client.pending_entry.0, Some(PendingWorldEntry::Local { ref folder, .. }) if folder == "queued")
    );
    assert!(matches!(
        game.client.settings.file.get("startedCleanly"),
        Some(sunrise_client::options_file::V::Bool(true))
    ));
}

/// The event loop's own steps: the restart keeps the load a recovery, the loader runs it, and the game starts on it.
fn load_again_and_start(loading: &mut Loading) -> Box<crate::game::ClientGame<'static>> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(600);
    while loading.menu.reload_packs || !loading.delivered {
        loading.poll_menu_resources().unwrap();
        assert_eq!(loading.rollback, Rollback::Recovering);
        assert!(
            std::time::Instant::now() < deadline,
            "the load without the packs never finished"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    if let Some(error) = &loading.error {
        panic!("the loading screen failed: {error}");
    }
    assert!(loading.ready_for_handoff());
    let loaded = loading.take_worker_result().unwrap().unwrap();
    assert_eq!(loaded.pack_error, None);
    match loading.finish(loaded) {
        Ok(Handoff::Game(game)) => game,
        Ok(_) => panic!("the load without the packs started no game"),
        Err(error) => panic!("the load without the packs failed: {error}"),
    }
}

/// A world picked on the title after `abortResourcePackRecovery` never takes the aborted generation: it opens on a new load without the packs.
fn a_pick_waits_for_a_new_load(loading: &mut Loading) {
    let play = sunrise_client::title::Action::Play {
        folder: "picked".into(),
    };
    loading.menu.queue_entry(play, "Player".into());
    assert!(!loading.ready_for_handoff());
    assert!(loading.loaded.is_some());
    // The event loop's next poll starts the new load.
    loading.poll_menu_resources().unwrap();
    assert_eq!(loading.rollback, Rollback::Recovering);
    let game = load_again_and_start(loading);
    assert!(
        matches!(game.client.pending_entry.0, Some(PendingWorldEntry::Local { ref folder, .. }) if folder == "picked")
    );
}

/// `abortResourcePackRecovery`: the queued world is dropped and the title screen shows the load-failure toast; the generation waits for a new selection.
fn recovery_shows_the_title(loading: &mut Loading, handoff: super::Result<Handoff>) {
    match handoff {
        Ok(Handoff::Title) => {}
        Ok(Handoff::Reload) => panic!("loaded again with no pack left to drop"),
        Ok(Handoff::Game(_) | Handoff::Done) => unreachable!(),
        Err(error) => panic!("the start failed: {error}"),
    }
    assert_eq!(loading.rollback, Rollback::Aborted);
    assert!(loading.menu.pending.is_none());
    assert!(!loading.menu.reload_packs);
    assert_a_fresh_title(loading);
    // `addResourcePackLoadFailToast(null)`: the title alone, queued for the next frame's update.
    let id = crate::game::toast_manager::SystemToastId::PackLoadFailure;
    let toast = loading
        .menu
        .toasts
        .system_mut(id)
        .expect("the load-failure toast");
    let title = sunrise_game_data::text::Text::translate("resourcePack.load_fail", &[]);
    assert!(toast.title == title && toast.message.is_none());
    // The title screen's next frame shows it.
    let mut batch =
        sunrise_client::hud::HudBatch::new([160, 120], loading.settings.gui_scale_inputs());
    loading.draw_menu(&mut batch);
    assert_eq!(loading.menu.toasts.visible.len(), 1);
    assert!(loading.loaded.is_some() && !loading.ready_for_handoff());
    assert!(matches!(
        loading.settings.file.get("startedCleanly"),
        Some(sunrise_client::options_file::V::Bool(false))
    ));
}

/// `Util.throwAsRuntime`: with no pack to drop and no recovery under way, the start fails.
fn no_packs_fails_the_start(loading: &Loading, handoff: super::Result<Handoff>) {
    match handoff {
        Err(error) => assert!(
            error
                .to_string()
                .starts_with("minecraft:pipeline/lightmap: "),
            "{error}"
        ),
        Ok(Handoff::Title) => panic!("the title stayed with no recovery under way"),
        Ok(Handoff::Reload) => panic!("loaded again with no pack to drop"),
        Ok(Handoff::Game(_) | Handoff::Done) => unreachable!(),
    }
    assert_eq!(loading.rollback, Rollback::None);
}

/// The loader's side of a load: `clearResourcePacksOnError` (waiting for the menu's answer), then the menu bundle if any, then `result`.
fn run_the_loader(
    loading: &mut Loading,
    ui: Option<crate::game::client_side::resource_tables_client::UiResources>,
    result: std::result::Result<super::resource_loader::Loaded, LoaderFailure>,
) {
    let (sender, receiver) = std::sync::mpsc::channel();
    let revision = loading.menu.pack_selection_revision;
    let root = loading.vanilla_root.clone();
    let worker = std::thread::spawn(move || {
        let (ack, answered) = std::sync::mpsc::channel();
        sender
            .send(LoaderMsg::ClearPackSelection { revision, ack })
            .unwrap();
        answered.recv().unwrap();
        if let Some(ui) = ui {
            let source = sunrise_assets::resource_source::ResourceSource::directory(root.clone());
            sender.send(LoaderMsg::Ui(ui, root, source)).unwrap();
        }
        sender.send(LoaderMsg::Done(result)).unwrap();
    });
    loading.receiver = receiver;
    loading.handle = Some(worker);
    loading.loaded = None;
    loading.delivered = false;
    while !loading.delivered {
        loading.poll_menu_resources().unwrap();
        std::thread::yield_now();
    }
    assert!(loading.error.is_none() && loading.settings.resource_packs.is_empty());
}

/// The loader's load without the packs failing ends as a refused renderer does, whether it published the menu bundle or one was up before; with none ever, the start fails.
fn worker_failure_in_a_recovery_shows_the_title(
    loading: &mut Loading,
    ui: Option<crate::game::client_side::resource_tables_client::UiResources>,
) {
    let id = crate::game::toast_manager::SystemToastId::PackLoadFailure;
    let failure = || LoaderFailure::Other("minecraft:core/lightmap: a malformed stage".into());
    if loading.gui.is_some() {
        // Not a recovery: the failure waits for the handoff, which fails the start.
        loading.receiver = {
            let (sender, receiver) = std::sync::mpsc::channel();
            sender.send(LoaderMsg::Done(Err(failure()))).unwrap();
            receiver
        };
        loading.delivered = false;
        loading.poll_menu_resources().unwrap();
        assert!(matches!(loading.loaded, Some(Err(_))) && loading.delivered);
        assert_eq!(loading.rollback, Rollback::None);
        assert!(loading.menu.pending.is_some() && loading.menu.toasts.system_mut(id).is_none());
        open_a_screen_over_the_title(loading);
    }
    let first = loading.gui.is_none() && ui.is_none();
    run_the_loader(loading, ui, Err(failure()));
    assert!(matches!(loading.loaded, Some(Err(_))));
    if first {
        // No title to go back to: the handoff takes the failure, which fails the start.
        assert_eq!(loading.rollback, Rollback::Recovering);
        assert!(loading.menu.pending.is_some() && loading.ready_for_handoff());
        assert!(loading.take_worker_result().unwrap().is_err());
        return;
    }
    // `abortResourcePackRecovery`.
    assert_eq!(loading.rollback, Rollback::Aborted);
    assert!(loading.menu.pending.is_none());
    assert_a_fresh_title(loading);
    let toast = loading
        .menu
        .toasts
        .system_mut(id)
        .expect("the load-failure toast");
    let title = sunrise_game_data::text::Text::translate("resourcePack.load_fail", &[]);
    assert!(toast.title == title && toast.message.is_none());
    assert!(!loading.ready_for_handoff());
    a_pick_waits_for_a_new_load(loading);
}

/// The title with the world list open, and the options over it.
fn open_a_screen_over_the_title(loading: &mut Loading) {
    let settings = loading.settings.clone();
    let root = loading.vanilla_root.clone();
    let source = sunrise_assets::resource_source::ResourceSource::directory(root.clone());
    loading
        .menu
        .set_root(root, source, &settings, Vec::new().into(), "");
    loading
        .menu
        .title
        .as_mut()
        .unwrap()
        .open_by_id("world_select");
    loading.menu.options_open = true;
}

/// `setScreen(new TitleScreen())`: nothing in front of a new title screen.
fn assert_a_fresh_title(loading: &Loading) {
    assert!(!loading.menu.options_open);
    let title = loading.menu.title.as_ref().expect("a title screen");
    assert!(matches!(title.mode, sunrise_client::title::Mode::Main));
}
