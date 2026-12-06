//! A filled lava cauldron's `LavaCauldronBlock.entityInside` (`LAVA_IGNITE`, then `Entity.lavaHurt`) reaching the entities that check lava on their own: experience orbs, falling blocks, boats and minecarts, through their real ticks. Lava fluid, water, powder snow and fire blocks meet them in the same walk, step by step. The expected values are the ones `tools/command_exec_corpus.py`'s `lava cauldron entity contacts` group reads from a vanilla 26.3 server, except the burn and extinguish sounds, which it cannot hear, the experimental minecarts, which its server cannot turn on, and what mods are told.
use super::{
    ServerGame,
    native_entity_refs::tests::{
        prepare_entity_ticking_neighborhood, run_fresh_cases, with_game_at,
    },
};
use sunrise_core::position::ChunkPos;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;

const CASE: &str = "SUNRISE_LAVA_CAULDRON_CONTACT_CASE";
/// The cauldron's cell: inside the forceloaded chunk, away from the origin.
pub(super) const CAULDRON: [i32; 3] = [12, 64, 12];

/// A server level with a filled lava cauldron at [`CAULDRON`] and its chunk entity-ticking. The fixture has no player for an orb to follow.
pub(super) fn with_cauldron(test: impl FnOnce(&mut ServerGame<'_>)) {
    let root = crate::prepared_test_root::prepared_root(&[
        sunrise_core::prepared_test_support::SERVER_INPUTS,
        sunrise_core::prepared_test_support::WORLDGEN_INPUTS,
    ]);
    with_game_at(root, |game| {
        game.options.dedicated = Some(Vec::new());
        prepare_entity_ticking_neighborhood(game, ChunkPos::new(0, 0));
        game.build_registries();
        assert!(game.as_console(|g| g.run_command("forceload add 0 0")));
        game.sync_tick_chunks();
        assert!(game.entity_ticking_area()(CAULDRON[0], CAULDRON[2]));
        assert!(game.player.is_none());
        let [x, y, z] = CAULDRON;
        let command = format!("setblock {x} {y} {z} minecraft:lava_cauldron");
        assert!(game.as_console(|g| g.run_command(&command)));
        game.server.next_entity = 100;
        test(game);
    });
}

/// Host a LAN game with one loaded guest (connection 1) that drives `boat`.
fn drive(game: &mut ServerGame<'_>, boat: u32) {
    use sunrise_gameplay_common::game::server_side::native_item_places::tests::guest;
    host_lan(game);
    let at = game.entities.boats[0].core.position;
    let mut driver = guest(1);
    driver.entity_id = 10_001;
    driver.dimension = game.dim.id().to_owned();
    driver.position = [at.x, at.y, at.z];
    driver.previous_position = driver.position;
    driver.loaded = true;
    driver.loading = false;
    driver.load_timeout = 0;
    (driver.vehicle, driver.vehicle_order) = (Some(boat), 1);
    game.server.lan.as_mut().unwrap().hub.guests.push(driver);
}

/// Open the level to LAN, which a mod's command service needs.
pub(super) fn host_lan(game: &mut ServerGame<'_>) {
    use crate::game::server_side::lan::LanSettings;
    use sunrise_sim::lan::{NetConfig, hub::HubConfig};
    game.lan_host(
        LanSettings {
            port: 0,
            guest_commands: false,
            force_game_mode: false,
        },
        NetConfig {
            listen: false,
            announce: false,
            ..NetConfig::lan(0, String::new(), 1)
        },
        HubConfig {
            default_game_mode: 0,
            guest_commands: false,
            force_game_mode: false,
            hardcore: false,
            view_distance: 2,
            simulation_distance: 2,
            dimension: game.dim.id().to_owned(),
            allow_flight: false,
            seed: 0,
            max_players: 1,
            integrated: false,
            levels: Default::default(),
            level_seeds: Default::default(),
        },
    )
    .unwrap();
}

/// A `NoGravity` boat in the cauldron that a guest's packet lifts clear of it.
fn lift_driven_boat(game: &mut ServerGame<'_>) {
    summon(game, "minecraft:oak_boat", 64.5, "{NoGravity:1b}");
    let boat = game.entities.boats[0].core.id;
    drive(game, boat);
    let at = game.entities.boats[0].core.position;
    game.guest_move_vehicle(
        1,
        &sunrise_protocol::packets::play::MoveVehicleRequest {
            position: [at.x, 65.2, at.z],
            yaw: 0.0,
            pitch: 0.0,
            on_ground: false,
        },
    );
    let b = &game.entities.boats[0];
    assert!(b.bounds().min_position().y > 65.0, "{:?}", b.core.position);
}

/// Summon `kind` at `y` in the middle of the cauldron's cell.
pub(super) fn summon(game: &mut ServerGame<'_>, kind: &str, y: f64, nbt: &str) {
    let [x, _, z] = CAULDRON.map(f64::from);
    game.summon_with_nbt(kind, [x + 0.5, y, z + 0.5], nbt)
        .unwrap()
        .unwrap_or_else(|| panic!("summon {kind}"));
}

/// Rain over chunk (0, 0), whose biome is made plains, so `Level.isRainingAt` holds under the open sky.
fn rain_over_the_level(game: &mut ServerGame<'_>) {
    game.install_live_features();
    let plains = world_biomes!(game).id("minecraft:plains");
    let quarts = game.world.layout().height() / 4;
    let chunk = std::sync::Arc::make_mut(game.world.chunks.get_mut(&(0, 0)).unwrap());
    for (qx, qy, qz) in (0..4)
        .flat_map(|x| (0..quarts).map(move |y| (x, y)))
        .flat_map(|(x, y)| (0..4).map(move |z| (x, y, z)))
    {
        chunk.set_biome_cell(qx, qy, qz, plains);
    }
    game.world.weather.raining = true;
    game.world.weather.rain_level = (1.0, 1.0);
}

/// Run `tick` with the server's sounds captured; how many `event` sounds it played.
fn heard(game: &mut ServerGame<'_>, event: &str, tick: impl FnOnce(&mut ServerGame<'_>)) -> usize {
    game.start_audio_capture();
    tick(game);
    let sounds = std::mem::take(&mut game.server.pending_sounds);
    game.stop_audio_capture();
    sounds.iter().filter(|sound| sound.event == event).count()
}

/// Run `tick` with the server's sounds captured; the burn sounds it played.
fn burns(game: &mut ServerGame<'_>, tick: impl FnOnce(&mut ServerGame<'_>)) -> usize {
    heard(game, "minecraft:entity.generic.burn", tick)
}

/// Run `tick` with the server's sounds captured; how many burn and extinguish sounds it played.
fn burns_and_extinguishes(
    game: &mut ServerGame<'_>,
    tick: impl FnOnce(&mut ServerGame<'_>),
) -> (usize, usize) {
    game.start_audio_capture();
    tick(game);
    let sounds = std::mem::take(&mut game.server.pending_sounds);
    game.stop_audio_capture();
    let count = |event: &str| sounds.iter().filter(|sound| sound.event == event).count();
    (
        count("minecraft:entity.generic.burn"),
        count("minecraft:entity.generic.extinguish_fire"),
    )
}

/// Put `block` where the cauldron is.
fn replace_cauldron(game: &mut ServerGame<'_>, block: &str) {
    let [x, y, z] = CAULDRON;
    let command = format!("setblock {x} {y} {z} {block}");
    assert!(game.as_console(|g| g.run_command(&command)));
}

/// A minecart saved burning (`Fire:300s`) on the floor where the cauldron was, in `block`; then one tick: its fire and the extinguish sounds.
fn burning_cart_in(game: &mut ServerGame<'_>, block: &str) -> (i32, usize) {
    replace_cauldron(game, block);
    summon(game, "minecraft:minecart", 64.0, "{Fire:300s}");
    assert_eq!(game.entities.carts[0].fire_ticks, 300);
    let extinguished = heard(game, "minecraft:entity.generic.extinguish_fire", |game| {
        game.tick_carts()
    });
    (game.entities.carts[0].fire_ticks, extinguished)
}

/// Turn on the `minecart_improvements` experiment (`NewMinecartBehavior`).
pub(super) fn with_new_minecarts(game: &mut ServerGame<'_>) {
    let mut features = game.level.enabled_features.to_vec();
    features.push("minecraft:minecart_improvements".into());
    game.level.enabled_features = features.into();
    game.ui.rules =
        sunrise_game_data::gamerules::GameRules::with_features(&game.level.enabled_features);
}

/// A mod that cancels every vehicle's damage (`native_vehicle_damage`).
struct CancelVehicleDamage;

#[mod_api::__subscriptions]
impl mod_api::Hooks for CancelVehicleDamage {
    fn vehicle_damage(
        &self,
        _: &mut dyn mod_api::ServerHost,
        _: &mut mod_api::VehicleDamageEvent<'_>,
    ) -> mod_api::Flow {
        mod_api::Flow::Cancel
    }
}

/// Whether [`KillBirchBoats`] has run its command.
static BIRCH_BOATS_KILLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// A mod whose first `vehicle_damage` kills every birch boat; `cancel` cancels every vehicle's damage.
struct KillBirchBoats {
    cancel: bool,
}

#[mod_api::__subscriptions]
impl mod_api::Hooks for KillBirchBoats {
    fn vehicle_damage(
        &self,
        host: &mut dyn mod_api::ServerHost,
        _: &mut mod_api::VehicleDamageEvent<'_>,
    ) -> mod_api::Flow {
        if !BIRCH_BOATS_KILLED.swap(true, std::sync::atomic::Ordering::SeqCst) {
            assert!(
                host.commands()
                    .run_command("kill @e[type=minecraft:birch_boat]")
            );
        }
        if self.cancel {
            mod_api::Flow::Cancel
        } else {
            mod_api::Flow::Continue
        }
    }
}

/// A mod that cancels every `entity_move`, which skips the move.
struct CancelEntityMoves;

#[mod_api::__subscriptions]
impl mod_api::Hooks for CancelEntityMoves {
    fn entity_move(
        &self,
        _: &dyn mod_api::LoopContext,
        _: &mut mod_api::EntityMoveEvent<'_>,
    ) -> mod_api::Flow {
        mod_api::Flow::Cancel
    }
}

/// A mod that kills every birch boat at the first `block_destroy` game event it hears.
struct KillBirchBoatsOnBlockDestroy;

#[mod_api::__subscriptions]
impl mod_api::Hooks for KillBirchBoatsOnBlockDestroy {
    fn vanilla_game_event(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::VanillaGameEventEvent<'_>,
    ) -> mod_api::Flow {
        let heard: &str = event.event;
        if heard == "minecraft:block_destroy"
            && !BIRCH_BOATS_KILLED.swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            assert!(
                host.commands()
                    .run_command("kill @e[type=minecraft:birch_boat]")
            );
        }
        mod_api::Flow::Continue
    }
}

/// Summon a birch boat away from the cauldron, for [`KillBirchBoats`] to kill.
fn summon_birch_boat(game: &mut ServerGame<'_>) {
    let [x, _, z] = CAULDRON.map(f64::from);
    let birch = [x - 4.5, 64.0, z + 0.5];
    game.summon_with_nbt("minecraft:birch_boat", birch, "{NoGravity:1b}")
        .unwrap()
        .expect("summon the birch boat");
}

/// A boat saved burning on a burn tick (`Fire:20s`), drifting east away from the cauldron.
fn summon_burning_boat(game: &mut ServerGame<'_>) -> f64 {
    let [x, _, z] = CAULDRON.map(f64::from);
    let nbt = "{Fire:20s,NoGravity:1b,Motion:[0.5d,0.0d,0.0d]}";
    game.summon_with_nbt("minecraft:oak_boat", [x + 4.5, 64.0, z + 0.5], nbt)
        .unwrap()
        .expect("summon the burning boat");
    let b = game.entities.boats.last().unwrap();
    assert_eq!(b.fire_ticks, 20);
    b.core.position.x
}

/// A guest's boat at a stone face, 100 moves logged, asked a block into it: its log and start.
fn full_log_boat_moved_into_stone(
    game: &mut ServerGame<'_>,
) -> (
    Vec<sunrise_sim::entities::Movement>,
    sunrise_core::geometry::Vec3,
) {
    use sunrise_core::geometry::Vec3;
    let [x, y, z] = CAULDRON;
    replace_cauldron(game, "minecraft:air");
    set_block(game, [x + 1, y + 1, z], "minecraft:stone");
    let [fx, _, fz] = CAULDRON.map(f64::from);
    game.summon_with_nbt(
        "minecraft:oak_boat",
        [fx + 0.3125, 64.5, fz + 0.5],
        "{NoGravity:1b}",
    )
    .unwrap()
    .expect("summon the boat");
    let boat = game.entities.boats[0].core.id;
    drive(game, boat);
    let log: Vec<_> = (0..100)
        .map(|k| {
            let from = Vec3::new(f64::from(k), 70.0, 0.0);
            sunrise_sim::entities::Movement {
                from,
                to: from.add_vector(Vec3::new(1.0, 0.0, 0.0)),
                wanted: Some(Vec3::new(1.0, 0.0, 0.0)),
            }
        })
        .collect();
    game.entities
        .boats
        .update(0, |b| b.recorded_moves = log.clone());
    let at = game.entities.boats[0].core.position;
    game.guest_move_vehicle(
        1,
        &sunrise_protocol::packets::play::MoveVehicleRequest {
            position: [at.x + 1.0, 65.2, at.z],
            yaw: 0.0,
            pitch: 0.0,
            on_ground: false,
        },
    );
    assert_eq!(
        game.entities.boats[0].core.position, at,
        "the move is put back"
    );
    (log, at)
}

/// The entities a mod was told `entity_tick_post` for, in order.
static TOLD_POST: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

/// A mod that writes down each `entity_tick_post` it is told.
struct ToldPost;

#[mod_api::__subscriptions]
impl mod_api::Hooks for ToldPost {
    fn entity_tick_post(
        &self,
        _: mod_api::HostSide<'_>,
        event: &mut mod_api::EntityTickPostEvent<'_>,
    ) {
        TOLD_POST.lock().unwrap().push(event.entity);
    }
}

/// Put `block` at `at`.
fn set_block(game: &mut ServerGame<'_>, [x, y, z]: [i32; 3], block: &str) {
    let command = format!("setblock {x} {y} {z} {block}");
    assert!(game.as_console(|g| g.run_command(&command)));
}

/// A half-block cube standing at `at`, for walks over hand-placed cells.
fn half_block(at: sunrise_core::geometry::Vec3) -> sunrise_core::geometry::Aabb {
    use sunrise_core::geometry::Vec3;
    sunrise_core::geometry::Aabb::new(
        at.subtract(Vec3::new(0.25, 0.0, 0.25)),
        at.add_vector(Vec3::new(0.25, 0.5, 0.25)),
    )
}

/// The level tick's ordered passes, where orbs and falling blocks tick: the early one, then the late one for those not yet announced to players.
fn ordered_tick(game: &mut ServerGame<'_>) {
    use sunrise_sim::join_seq::JoinSeq;
    game.begin_ordered_ticks();
    game.run_ordered_ticks(JoinSeq::MAX, false).unwrap();
    game.run_ordered_ticks(JoinSeq::MAX, true).unwrap();
}

#[test]
#[ignore = "daily"]
fn a_lava_cauldron_burns_orbs_falling_blocks_boats_and_minecarts() {
    if run_fresh_cases(
        "game::lava_cauldron_contact_tests::a_lava_cauldron_burns_orbs_falling_blocks_boats_and_minecarts",
        CASE,
        &[
            "orb",
            "falling_block",
            "boat",
            "minecart",
            "invulnerable_orb",
            "invulnerable_boat",
            "invulnerable_minecart",
            "rising_boat",
            "rising_invulnerable_boat",
            "driven_boat_leaving_the_cauldron",
            "driven_boat_teleported_after_its_move",
            "boat_left_by_its_driver_after_its_move",
            "driven_boat_blocked_after_its_move",
            "boat_after_a_hook_removes_an_earlier_one",
            "later_boat_after_a_hook_removes_two_before_it",
            "burning_boat_spared_after_a_hook_removes_an_earlier_one",
            "driven_burning_boat_spared_after_a_hook_removes_an_earlier_one",
            "burning_boat_put_out_after_a_melt_hook_removes_an_earlier_one",
            "driven_boat_full_log_blocked_move",
            "driven_boat_full_log_cancelled_move",
            "ridden_boat",
            "rising_minecart",
            "rising_new_minecart",
            "silent_orb",
            "silent_boat",
            "silent_minecart",
            "burning_minecart",
            "burning_minecart_in_water",
            "burning_minecart_in_powder_snow",
            "cancelled_boat",
            "cancelled_minecart",
            "frozen_boat_between_cauldrons",
            "frozen_boat_on_fire",
            "told_minecart",
            "boat_from_water_into_lava",
            "new_minecart_from_water_into_lava",
            "minecart_relit_by_its_own_lava_check",
            "burning_boats_and_minecarts_in_rain",
            "minecarts_lit_and_hurt_by_fire_blocks",
            "minecart_broken_in_lava_still_burns",
            "tnt_minecart_draws_from_its_own_random",
            "walk_steps_across_axes",
            "walk_keeps_a_visited_cell",
        ],
    ) {
        return;
    }
    let case = std::env::var(CASE).unwrap_or_default();
    let run = || {
        with_cauldron(|game| match case.as_str() {
            // An orb on the floor: lit and hurt 4, then the next `baseTick` burn discards it.
            "orb" => {
                summon(game, "minecraft:experience_orb", 64.25, "{Value:1}");
                assert_eq!(burns(game, ordered_tick), 1);
                let orb = &game.entities.orbs[0];
                assert_eq!((orb.health, orb.fire_ticks), (1, 300));
                assert_eq!(burns(game, ordered_tick), 0);
                assert!(game.entities.orbs.is_empty(), "the burn discards the orb");
            }
            // A hanging falling block: lit for 300; `hurtServer` only marks it hurt.
            "falling_block" => {
                let nbt = r#"{BlockState:{Name:"minecraft:sand"},Time:1,NoGravity:1b}"#;
                summon(game, "minecraft:falling_block", 64.5, nbt);
                assert!(!game.entities.falling[0].sync_velocity);
                assert_eq!(burns(game, ordered_tick), 0);
                assert_eq!(game.entities.falling.len(), 1);
                let block = &game.entities.falling[0];
                assert_eq!((block.fire_ticks, block.sync_velocity), (300, true));
            }
            // A boat's two passes each hurt it for 40, with the burn sound; the second breaks it.
            "boat" => {
                summon(game, "minecraft:oak_boat", 64.25, "{}");
                assert_eq!(burns(game, |game| game.tick_boats()), 2);
                assert!(game.entities.boats.is_empty(), "the lava breaks the boat");
            }
            // A cart's two passes a tick (after `move`, then in its tick): the second breaks it.
            "minecart" => {
                summon(game, "minecraft:minecart", 64.25, "{}");
                assert_eq!(burns(game, |game| game.tick_carts()), 2);
                assert!(game.entities.carts.is_empty(), "the lava breaks the cart");
            }
            // `Invulnerable` orb: no hurt or sound, but lit; burnt to 299, then relit to 300.
            "invulnerable_orb" => {
                summon(
                    game,
                    "minecraft:experience_orb",
                    64.25,
                    "{Value:1,Invulnerable:1b}",
                );
                for _ in 0..2 {
                    assert_eq!(burns(game, ordered_tick), 0);
                    let orb = &game.entities.orbs[0];
                    assert_eq!((orb.health, orb.fire_ticks), (5, 300));
                }
            }
            // Invulnerable boat: lit, no burn sound; the first pass thaws it, with its sound.
            "invulnerable_boat" => {
                summon(
                    game,
                    "minecraft:oak_boat",
                    64.25,
                    "{Invulnerable:1b,TicksFrozen:100}",
                );
                assert_eq!(game.entities.boats[0].ticks_frozen, 100);
                for thaws in [1, 0] {
                    let heard = burns_and_extinguishes(game, |game| game.tick_boats());
                    assert_eq!(heard, (0, thaws));
                    let boat = &game.entities.boats[0];
                    assert_eq!((boat.damage, boat.fire_ticks), (0.0, 300));
                    assert_eq!(boat.ticks_frozen, 0);
                }
            }
            // A cart has no `baseTick`: its fire stays at 300.
            "invulnerable_minecart" => {
                summon(
                    game,
                    "minecraft:minecart",
                    64.25,
                    "{Invulnerable:1b,TicksFrozen:100}",
                );
                assert_eq!(game.entities.carts[0].ticks_frozen, 100);
                for thaws in [1, 0] {
                    let heard = burns_and_extinguishes(game, |game| game.tick_carts());
                    assert_eq!(heard, (0, thaws));
                    let cart = &game.entities.carts[0];
                    assert_eq!((cart.damage, cart.fire_ticks), (0.0, 300));
                    assert_eq!(cart.ticks_frozen, 0);
                }
            }
            // A boat rising out ends above the cauldron, but both passes sweep from inside it.
            "rising_boat" => {
                let nbt = "{NoGravity:1b,Motion:[0.0d,0.6d,0.0d]}";
                summon(game, "minecraft:oak_boat", 64.5, nbt);
                assert_eq!(burns(game, |game| game.tick_boats()), 2);
                assert!(
                    game.entities.boats.is_empty(),
                    "the swept lava breaks the boat"
                );
            }
            // The same move, hurts refused: the box ends clear (top at 65), the sweep still lit it.
            "rising_invulnerable_boat" => {
                let nbt = "{NoGravity:1b,Invulnerable:1b,Motion:[0.0d,0.6d,0.0d]}";
                summon(game, "minecraft:oak_boat", 64.5, nbt);
                assert_eq!(burns(game, |game| game.tick_boats()), 0);
                let boat = &game.entities.boats[0];
                assert!(
                    boat.bounds().min_position().y > 65.0,
                    "{:?}",
                    boat.core.position
                );
                assert_eq!(boat.fire_ticks, 300);
            }
            // A guest's packet lifts its boat out: the first pass sweeps that move, one hurt.
            "driven_boat_leaving_the_cauldron" => {
                lift_driven_boat(game);
                assert_eq!(burns(game, |game| game.tick_boats()), 1);
                let b = &game.entities.boats[0];
                assert_eq!(b.fire_ticks, 300);
            }
            // A teleport after that move drops it (`clearMovementThisTick`): no contact.
            "driven_boat_teleported_after_its_move" => {
                lift_driven_boat(game);
                let [x, _, z] = CAULDRON;
                let command = format!("tp @e[type=minecraft:oak_boat] {} 66 {}", x + 3, z);
                assert!(game.as_console(|g| g.run_command(&command)));
                assert_eq!(burns(game, |game| game.tick_boats()), 0);
                assert_eq!(game.entities.boats[0].fire_ticks, 0);
            }
            // A driver who gets out leaves the move recorded for the boat's own pass.
            "boat_left_by_its_driver_after_its_move" => {
                lift_driven_boat(game);
                let host = game.server.lan.as_mut().unwrap();
                host.hub.guests.update(0, |g| g.vehicle = None);
                assert_eq!(burns(game, |game| game.tick_boats()), 1);
                assert_eq!(game.entities.boats[0].fire_ticks, 300);
            }
            // A rejected move blocked outright drops the accepted one (`removeLatestMovementRecording`).
            "driven_boat_blocked_after_its_move" => {
                let [x, y, z] = CAULDRON;
                set_block(game, [x + 1, y + 1, z], "minecraft:stone");
                let [fx, _, fz] = CAULDRON.map(f64::from);
                // The boat's box (1.375 wide) ends at the stone's face, x + 1.
                game.summon_with_nbt(
                    "minecraft:oak_boat",
                    [fx + 0.3125, 64.5, fz + 0.5],
                    "{NoGravity:1b}",
                )
                .unwrap()
                .expect("summon the boat");
                let boat = game.entities.boats[0].core.id;
                drive(game, boat);
                let at = game.entities.boats[0].core.position;
                let request = |x: f64| sunrise_protocol::packets::play::MoveVehicleRequest {
                    position: [x, 65.2, at.z],
                    yaw: 0.0,
                    pitch: 0.0,
                    on_ground: false,
                };
                game.guest_move_vehicle(1, &request(at.x));
                assert_eq!(game.entities.boats[0].recorded_moves.len(), 1);
                game.guest_move_vehicle(1, &request(at.x + 1.0));
                let b = &game.entities.boats[0];
                let back = sunrise_core::geometry::Vec3::new(at.x, 65.2, at.z);
                assert_eq!(b.core.position, back, "the move is put back");
                assert!(b.recorded_moves.is_empty(), "{:?}", b.recorded_moves);
                assert_eq!(burns(game, |game| game.tick_boats()), 0);
                assert_eq!(game.entities.boats[0].fire_ticks, 0);
            }
            // A hook in the first hurt kills an earlier boat: the passes find the burning one again.
            "boat_after_a_hook_removes_an_earlier_one" => {
                host_lan(game);
                summon_birch_boat(game);
                summon(game, "minecraft:oak_boat", 64.25, "{}");
                assert_eq!(game.entities.boats.len(), 2);
                assert_eq!(burns(game, |game| game.tick_boats()), 2);
                assert!(BIRCH_BOATS_KILLED.load(std::sync::atomic::Ordering::SeqCst));
                assert!(
                    game.entities.boats.is_empty(),
                    "{:?}",
                    game.entities.boats.len()
                );
            }
            // The hook kills the first boat and the lava breaks the second: the third still ticks.
            "later_boat_after_a_hook_removes_two_before_it" => {
                host_lan(game);
                summon_birch_boat(game);
                summon(game, "minecraft:oak_boat", 64.25, "{}");
                let from = summon_burning_boat(game);
                assert_eq!(game.entities.boats.len(), 3);
                assert_eq!(burns(game, |game| game.tick_boats()), 2);
                assert!(BIRCH_BOATS_KILLED.load(std::sync::atomic::Ordering::SeqCst));
                assert_eq!(game.entities.boats.len(), 1);
                let b = &game.entities.boats[0];
                assert_eq!(b.entity_type(), "minecraft:oak_boat");
                assert_eq!(b.fire_ticks, 19, "its fire burns down");
                assert!(b.core.position.x > from, "it moves: {:?}", b.core.position);
            }
            // The fire's hurt: the hook kills the earlier boat and cancels it; the tick goes on.
            "burning_boat_spared_after_a_hook_removes_an_earlier_one" => {
                host_lan(game);
                summon_birch_boat(game);
                let from = summon_burning_boat(game);
                game.tick_boats();
                assert!(BIRCH_BOATS_KILLED.load(std::sync::atomic::Ordering::SeqCst));
                assert_eq!(game.entities.boats.len(), 1);
                let b = &game.entities.boats[0];
                assert_eq!((b.damage, b.fire_ticks), (0.0, 19));
                assert!(b.core.position.x > from, "it moves: {:?}", b.core.position);
            }
            // The same for a guest's boat: it stays where its driver left it, burning down.
            "driven_burning_boat_spared_after_a_hook_removes_an_earlier_one" => {
                summon_birch_boat(game);
                let from = summon_burning_boat(game);
                let boat = game.entities.boats[1].core.id;
                drive(game, boat);
                game.tick_boats();
                assert!(BIRCH_BOATS_KILLED.load(std::sync::atomic::Ordering::SeqCst));
                assert_eq!(game.entities.boats.len(), 1);
                let b = &game.entities.boats[0];
                assert_eq!((b.core.id, b.damage, b.fire_ticks), (boat, 0.0, 19));
                assert_eq!(b.core.position.x, from);
            }
            // `vehicle rain`: rain puts a burning boat and minecart out under the open sky, not under a roof.
            "burning_boats_and_minecarts_in_rain" => {
                rain_over_the_level(game);
                let at =
                    |n: usize, roofed: bool| (2.0 + 3.0 * n as f64, if roofed { 8.5 } else { 2.5 });
                for (n, kind) in ["minecraft:oak_boat", "minecraft:minecart"]
                    .into_iter()
                    .enumerate()
                {
                    for roofed in [false, true] {
                        let (x, z) = at(n, roofed);
                        if roofed {
                            set_block(game, [x as i32, 202, z as i32], "minecraft:stone");
                        }
                        let nbt = "{Fire:300s,Invulnerable:1b,NoGravity:1b}";
                        game.summon_with_nbt(kind, [x, 200.0, z], nbt)
                            .unwrap()
                            .expect("summon the vehicle");
                    }
                }
                game.tick_boats();
                game.tick_carts();
                let fire = |game: &ServerGame<'_>, roofed: bool| {
                    let z = at(0, roofed).1;
                    let boat = game.entities.boats.iter().find(|b| b.core.position.z == z);
                    let cart = game.entities.carts.iter().find(|c| c.core.position.z == z);
                    (boat.unwrap().fire_ticks, cart.unwrap().fire_ticks)
                };
                assert_eq!(fire(game, false), (0, 0), "the rain puts both out");
                assert_eq!(fire(game, true), (299, 300), "the roof keeps both burning");
            }
            // `cart fire block`: a fire block lights a cart (a cooldown counts up), thaws it and burns it to breaking.
            "minecarts_lit_and_hurt_by_fire_blocks" => {
                let nbt = [
                    "{}",
                    "{Fire:-5s}",
                    "{Invulnerable:1b,TicksFrozen:100}",
                    "{Fire:0s}",
                ];
                for (n, nbt) in nbt.into_iter().enumerate() {
                    let x = 2 + 3 * n as i32;
                    set_block(game, [x, 199, 2], "minecraft:stone");
                    set_block(game, [x, 200, 2], "minecraft:fire");
                    game.summon_with_nbt(
                        "minecraft:minecart",
                        [f64::from(x) + 0.5, 200.0, 2.5],
                        nbt,
                    )
                    .unwrap()
                    .expect("summon the minecart");
                }
                let state = |game: &ServerGame<'_>| {
                    let mut carts: Vec<_> = game
                        .entities
                        .carts
                        .iter()
                        .map(|c| (c.core.position.x, c.fire_ticks, c.ticks_frozen))
                        .collect();
                    carts.sort_by(|a, b| a.0.total_cmp(&b.0));
                    carts
                        .into_iter()
                        .map(|(_, fire, frozen)| (fire, frozen))
                        .collect::<Vec<_>>()
                };
                game.tick_carts();
                assert_eq!(
                    state(game),
                    [(160, 0), (-3, 0), (160, 0), (160, 0)],
                    "lit, counted up, thawed"
                );
                game.tick_carts();
                assert_eq!(state(game), [(160, 0), (-1, 0), (160, 0), (160, 0)]);
                game.tick_carts();
                assert_eq!(
                    state(game),
                    [(160, 0)],
                    "the fire hurts broke the vulnerable carts"
                );
            }
            // The burning boat melts powder snow; a hook kills the earlier boat; the snow still puts it out.
            "burning_boat_put_out_after_a_melt_hook_removes_an_earlier_one" => {
                host_lan(game);
                summon_birch_boat(game);
                replace_cauldron(game, "minecraft:powder_snow");
                summon(
                    game,
                    "minecraft:oak_boat",
                    64.0,
                    "{Fire:100s,Invulnerable:1b,NoGravity:1b}",
                );
                let oak = game.entities.boats[1].core.id;
                let put_out = heard(game, "minecraft:entity.generic.extinguish_fire", |game| {
                    game.tick_boats()
                });
                assert!(BIRCH_BOATS_KILLED.load(std::sync::atomic::Ordering::SeqCst));
                assert_eq!(game.entities.boats.len(), 1);
                let b = &game.entities.boats[0];
                assert_eq!((b.core.id, b.fire_ticks), (oak, 0));
                assert_eq!(put_out, 1);
                let [x, y, z] = CAULDRON;
                let state = game.world.block(x, y, z);
                assert_eq!(&*game.res.facts().get(state).name, "minecraft:air");
            }
            // A move `vehicle.move` made, put back: logged (the first two merge at cap), dropped.
            "driven_boat_full_log_blocked_move" => {
                let (before, _) = full_log_boat_moved_into_stone(game);
                let log = &game.entities.boats[0].recorded_moves;
                assert_eq!(log.len(), 99);
                let merged = sunrise_sim::entities::Movement {
                    from: before[0].from,
                    to: before[1].to,
                    wanted: None,
                };
                assert_eq!(log[0], merged);
                assert_eq!(log[1..], before[2..]);
            }
            // A move a mod cancels skips `vehicle.move`: the full log stays as it was.
            "driven_boat_full_log_cancelled_move" => {
                let (before, _) = full_log_boat_moved_into_stone(game);
                assert_eq!(game.entities.boats[0].recorded_moves, before);
            }
            // The host player's boat meets the lava too: two passes break it, the player gets off.
            "ridden_boat" => {
                summon(game, "minecraft:oak_boat", 64.25, "{}");
                let boat = &game.entities.boats[0];
                let (id, at) = (boat.core.id, boat.core.position);
                let mut player = sunrise_sim::motion::PlayerMotion::new(game.motion, at);
                player.entity_id = 511;
                game.common.player = Some(player);
                game.common.riding = Some(id);
                assert_eq!(burns(game, |game| game.tick_boats()), 2);
                assert!(game.entities.boats.is_empty(), "the lava breaks the boat");
                assert_eq!(game.common.riding, None);
            }
            // `OldMinecartBehavior` looks only where the cart is: rising out, it never meets it.
            "rising_minecart" => {
                let nbt = "{NoGravity:1b,Motion:[0.0d,0.6d,0.0d]}";
                summon(game, "minecraft:minecart", 64.5, nbt);
                assert_eq!(burns(game, |game| game.tick_carts()), 0);
                let cart = &game.entities.carts[0];
                assert!(
                    cart.bounds().min_position().y > 65.0,
                    "{:?}",
                    cart.core.position
                );
                assert_eq!((cart.damage, cart.fire_ticks), (0.0, 0));
            }
            // `NewMinecartBehavior` sweeps twice from inside the cauldron: two hurts break it.
            "rising_new_minecart" => {
                with_new_minecarts(game);
                let nbt = "{NoGravity:1b,Motion:[0.0d,0.6d,0.0d]}";
                summon(game, "minecraft:minecart", 64.5, nbt);
                assert_eq!(burns(game, |game| game.tick_carts()), 2);
                assert!(
                    game.entities.carts.is_empty(),
                    "the swept lava breaks the cart"
                );
            }
            // `Silent`: `lavaHurt` plays nothing, but the hurts land.
            "silent_orb" => {
                summon(
                    game,
                    "minecraft:experience_orb",
                    64.25,
                    "{Value:1,Silent:1b}",
                );
                assert_eq!(burns(game, ordered_tick), 0);
                let orb = &game.entities.orbs[0];
                assert_eq!((orb.health, orb.fire_ticks), (1, 300));
            }
            // The thaw's extinguish sound has no `Silent` check.
            "silent_boat" => {
                summon(
                    game,
                    "minecraft:oak_boat",
                    64.25,
                    "{Silent:1b,TicksFrozen:100}",
                );
                let heard = burns_and_extinguishes(game, |game| game.tick_boats());
                assert_eq!(heard, (0, 1));
                assert!(game.entities.boats.is_empty(), "the lava breaks the boat");
            }
            "silent_minecart" => {
                summon(
                    game,
                    "minecraft:minecart",
                    64.25,
                    "{Silent:1b,TicksFrozen:100}",
                );
                let heard = burns_and_extinguishes(game, |game| game.tick_carts());
                assert_eq!(heard, (0, 1));
                assert!(game.entities.carts.is_empty(), "the lava breaks the cart");
            }
            // A cart runs no `Entity.baseTick`: nothing burns its fire down.
            "burning_minecart" => {
                for _ in 0..2 {
                    let (fire, extinguished) = if game.entities.carts.is_empty() {
                        burning_cart_in(game, "minecraft:air")
                    } else {
                        let extinguished =
                            heard(game, "minecraft:entity.generic.extinguish_fire", |game| {
                                game.tick_carts()
                            });
                        (game.entities.carts[0].fire_ticks, extinguished)
                    };
                    assert_eq!((fire, extinguished), (300, 0));
                }
            }
            // `WaterFluid.entityInside`'s `EXTINGUISH` puts it out, with the sound.
            "burning_minecart_in_water" => {
                assert_eq!(burning_cart_in(game, "minecraft:water"), (0, 1));
            }
            // A burning cart melts the powder snow (`mob_griefing`), then EXTINGUISH puts it out.
            "burning_minecart_in_powder_snow" => {
                assert_eq!(burning_cart_in(game, "minecraft:powder_snow"), (0, 1));
                let [x, y, z] = CAULDRON;
                let state = game.world.block(x, y, z);
                assert_eq!(&*game.res.facts().get(state).name, "minecraft:air");
            }
            // A mod cancels each hurt: no burn sound, but LAVA_IGNITE still lights the boat.
            "cancelled_boat" => {
                summon(game, "minecraft:oak_boat", 64.25, "{}");
                assert_eq!(burns(game, |game| game.tick_boats()), 0);
                let boat = &game.entities.boats[0];
                assert_eq!((boat.damage, boat.fire_ticks), (0.0, 300));
            }
            "cancelled_minecart" => {
                summon(game, "minecraft:minecart", 64.25, "{}");
                assert_eq!(burns(game, |game| game.tick_carts()), 0);
                let cart = &game.entities.carts[0];
                assert_eq!((cart.damage, cart.fire_ticks), (0.0, 300));
            }
            // A frozen boat between two cauldrons: thawed, broken, then the extinguish sound.
            "frozen_boat_between_cauldrons" => {
                let [x, y, z] = CAULDRON;
                let command = format!("setblock {} {y} {z} minecraft:lava_cauldron", x + 1);
                assert!(game.as_console(|g| g.run_command(&command)));
                let at = [f64::from(x + 1), 64.25, f64::from(z) + 0.5];
                game.summon_with_nbt("minecraft:oak_boat", at, "{TicksFrozen:100}")
                    .unwrap()
                    .expect("summon the boat");
                let heard = burns_and_extinguishes(game, |game| game.tick_boats());
                assert_eq!(heard, (2, 1));
                assert!(game.entities.boats.is_empty(), "the lava breaks the boat");
            }
            // Fire thaws it too (CLEAR_FREEZE) with the extinguish sound; `inFire` is refused.
            "frozen_boat_on_fire" => {
                // Fire needs a floor to stay; the fixture's chunks are empty.
                let [x, y, z] = CAULDRON;
                let command = format!("setblock {x} {} {z} minecraft:stone", y - 1);
                assert!(game.as_console(|g| g.run_command(&command)));
                replace_cauldron(game, "minecraft:fire");
                let state = game.world.block(x, y, z);
                assert_eq!(&*game.res.facts().get(state).name, "minecraft:fire");
                summon(
                    game,
                    "minecraft:oak_boat",
                    64.0,
                    "{Invulnerable:1b,TicksFrozen:100}",
                );
                let heard = burns_and_extinguishes(game, |game| game.tick_boats());
                assert_eq!(heard, (0, 1));
                let boat = &game.entities.boats[0];
                assert_eq!((boat.damage, boat.ticks_frozen), (0.0, 0));
                assert_eq!(boat.fire_ticks, 160);
            }
            // A cart the lava breaks still reaches `entity_tick_post`, as removed entities do.
            "told_minecart" => {
                summon(game, "minecraft:minecart", 64.25, "{}");
                let id = game.entities.carts[0].core.id;
                game.tick_carts();
                assert!(game.entities.carts.is_empty(), "the lava breaks the cart");
                assert_eq!(*TOLD_POST.lock().unwrap(), [id]);
            }
            // Steps apply in order: water's EXTINGUISH, then lava's LAVA_IGNITE, so it ends lit.
            "boat_from_water_into_lava" => {
                let [x, y, z] = CAULDRON;
                set_block(game, [x, y, z], "minecraft:water");
                set_block(game, [x + 2, y, z], "minecraft:lava");
                let nbt = "{Invulnerable:1b,NoGravity:1b,Motion:[1.5d,0.0d,0.0d]}";
                summon(game, "minecraft:oak_boat", 64.0, nbt);
                for fire in [0, 300] {
                    game.tick_boats();
                    assert_eq!(game.entities.boats[0].fire_ticks, fire);
                }
                let boat = &game.entities.boats[0];
                assert!(
                    boat.bounds().max_position().x > f64::from(x + 2),
                    "{:?}",
                    boat.core.position
                );
            }
            // The same order for a `NewMinecartBehavior` cart falling from water into lava.
            "new_minecart_from_water_into_lava" => {
                with_new_minecarts(game);
                let [x, y, z] = CAULDRON;
                set_block(game, [x, y - 1, z], "minecraft:stone");
                set_block(game, [x, y, z], "minecraft:lava");
                set_block(game, [x, y + 2, z], "minecraft:water");
                let nbt = "{Invulnerable:1b,Motion:[0.0d,-1.5d,0.0d]}";
                summon(game, "minecraft:minecart", 66.0, nbt);
                game.tick_carts();
                let cart = &game.entities.carts[0];
                assert!(
                    cart.core.position.y < f64::from(y) + 0.888,
                    "{:?}",
                    cart.core.position
                );
                assert_eq!(cart.fire_ticks, 300);
            }
            // Between powder snow and lava: each pass lights, then douses; its own check relights.
            "minecart_relit_by_its_own_lava_check" => {
                let [x, y, z] = CAULDRON;
                replace_cauldron(game, "minecraft:air");
                set_block(game, [x, y - 1, z], "minecraft:stone");
                set_block(game, [x + 1, y - 1, z], "minecraft:stone");
                let at = [f64::from(x + 1), f64::from(y), f64::from(z) + 0.5];
                game.summon_with_nbt("minecraft:minecart", at, "{Invulnerable:1b}")
                    .unwrap()
                    .unwrap();
                game.tick_carts();
                assert_eq!(game.entities.carts[0].fire_ticks, 0);
                assert!(game.as_console(|g| g.run_command("gamerule mob_griefing false")));
                set_block(game, [x, y, z], "minecraft:powder_snow");
                set_block(game, [x + 1, y, z], "minecraft:lava");
                game.tick_carts();
                let cart = &game.entities.carts[0];
                assert_eq!((cart.fire_ticks, cart.ticks_frozen), (300, 0));
            }
            // Lava breaks the cart in its second pass; its own check still burns: three sounds.
            "minecart_broken_in_lava_still_burns" => {
                let [x, y, z] = CAULDRON;
                replace_cauldron(game, "minecraft:air");
                set_block(game, [x, y - 1, z], "minecraft:stone");
                summon(game, "minecraft:minecart", f64::from(y), "{}");
                game.tick_carts();
                set_block(game, [x, y, z], "minecraft:lava");
                assert_eq!(burns(game, |game| game.tick_carts()), 3);
                assert!(game.entities.carts.is_empty());
            }
            // A TNT cart's first `lavaHurt` primes its fuse from its random; its tick counts it down.
            "tnt_minecart_draws_from_its_own_random" => {
                use sunrise_core::random::RandomSource as _;
                summon(
                    game,
                    "minecraft:tnt_minecart",
                    f64::from(CAULDRON[1]) + 0.25,
                    "{}",
                );
                // A seed for fuse 25 (`nextInt(20) + nextInt(20)`); fuse 0 explodes on priming.
                game.entities.carts.update(0, |cart| {
                    cart.random = sunrise_core::random::LegacyRandom::new(7643);
                });
                let mut random = game.entities.carts[0].random.clone();
                assert_eq!(burns(game, |game| game.tick_carts()), 2);
                let fuse = random.next_int_bound(20).unwrap() + random.next_int_bound(20).unwrap();
                assert_eq!(fuse, 25);
                let _ = random.next_float();
                let _ = random.next_float();
                let cart = &game.entities.carts[0];
                assert_eq!(cart.fuse, fuse - 1);
                assert_eq!(cart.random.clone().next_int(), random.next_int());
            }
            // Up through snow and stone, then east into lava: snow and lava stay in separate steps.
            "walk_steps_across_axes" => {
                let [x, y, z] = CAULDRON;
                replace_cauldron(game, "minecraft:air");
                set_block(game, [x, y + 1, z], "minecraft:powder_snow");
                set_block(game, [x, y + 2, z], "minecraft:stone");
                set_block(game, [x + 1, y + 2, z], "minecraft:lava");
                let from = sunrise_core::geometry::Vec3::new(
                    f64::from(x) + 0.5,
                    f64::from(y) + 0.25,
                    f64::from(z) + 0.5,
                );
                let delta = sunrise_core::geometry::Vec3::new(1.0, 2.0, 0.0);
                let movement = sunrise_sim::entities::Movement {
                    from,
                    to: from.add_vector(delta),
                    wanted: Some(delta),
                };
                let steps = game.vehicle_inside_steps(&[movement], half_block, 0.0, true, true);
                let met: Vec<_> = steps.iter().map(|s| (s.snow.len(), s.lava)).collect();
                assert_eq!(met, [(1, 0), (0, 1)]);
            }
            // A cell a move entered stays visited: the next move down into that water misses it.
            "walk_keeps_a_visited_cell" => {
                let [x, y, z] = CAULDRON;
                replace_cauldron(game, "minecraft:water");
                let at = |up: f64| {
                    sunrise_core::geometry::Vec3::new(
                        f64::from(x) + 0.5,
                        f64::from(y) + up,
                        f64::from(z) + 0.5,
                    )
                };
                let moves =
                    [(1.2, 0.95), (0.95, 0.5)].map(|(from, to)| sunrise_sim::entities::Movement {
                        from: at(from),
                        to: at(to),
                        wanted: None,
                    });
                let steps = game.vehicle_inside_steps(&moves, half_block, 0.0, true, true);
                assert!(steps.iter().all(|s| !s.water), "{steps:?}");
                // The second move alone does meet it.
                let steps = game.vehicle_inside_steps(&moves[1..], half_block, 0.0, true, true);
                assert!(steps.iter().any(|s| s.water), "{steps:?}");
            }
            case => panic!("unknown case {case:?}"),
        })
    };
    if case.starts_with("cancelled_") {
        let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
            "cancel_vehicle_damage",
            Box::new(CancelVehicleDamage),
        )]
        .into();
        mod_platform::testing::with_mods(mods, run);
    } else if matches!(
        case.as_str(),
        "boat_after_a_hook_removes_an_earlier_one"
            | "later_boat_after_a_hook_removes_two_before_it"
    ) || case.ends_with("_spared_after_a_hook_removes_an_earlier_one")
    {
        let cancel = case.contains("_spared_");
        let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
            "kill_birch_boats",
            Box::new(KillBirchBoats { cancel }),
        )]
        .into();
        mod_platform::testing::with_mods(mods, run);
    } else if case == "burning_boat_put_out_after_a_melt_hook_removes_an_earlier_one" {
        let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
            "kill_birch_boats_on_block_destroy",
            Box::new(KillBirchBoatsOnBlockDestroy),
        )]
        .into();
        mod_platform::testing::with_mods(mods, run);
    } else if case == "driven_boat_full_log_cancelled_move" {
        let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
            "cancel_entity_moves",
            Box::new(CancelEntityMoves),
        )]
        .into();
        mod_platform::testing::with_mods(mods, run);
    } else if case == "told_minecart" {
        let mods: mod_api::Mods =
            vec![mod_api::ModEntry::new("told_post", Box::new(ToldPost))].into();
        mod_platform::testing::with_mods(mods, run);
    } else {
        run();
    }
}
