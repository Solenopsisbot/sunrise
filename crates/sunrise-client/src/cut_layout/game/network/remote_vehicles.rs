#![cfg(any(test, feature = "parity-fixtures"))]
#[cfg(test)]
use sunrise_client_gameplay::game::client_side::remote_vehicles::{
    client_moves, mount_move, riding_jump,
};
use sunrise_core::geometry::Vec3;
#[cfg(test)]
use sunrise_protocol::packets::play;
use sunrise_protocol::packets::play::Serverbound as S;
use sunrise_sim::mobs::Mob;
use sunrise_sim::mobs::equine;
use sunrise_sim::sprint::Keys;
#[cfg(test)]
use sunrise_world::stepped_interpolation::PosRot;
#[cfg(feature = "client")]
#[cfg(any(test, feature = "parity-fixtures"))]
pub(crate) mod tests {
    #[test]
    fn local_player_on_block_display_and_interaction() {
        for kind in ["minecraft:block_display", "minecraft:interaction"] {
            let at = glam::DVec3::new(10.5, -59.5, 0.5);
            let before = glam::DVec3::new(10.0, -59.0, 0.5);
            let (seat, previous) =
                sunrise_client_gameplay::game::client_side::remote_vehicles::generic_player_seat(
                    at, before, 1.0,
                );
            assert_eq!(
                seat,
                sunrise_core::geometry::Vec3::new(10.5, -60.1, 0.5),
                "{kind}"
            );
            assert_eq!(
                previous,
                sunrise_core::geometry::Vec3::new(10.0, -59.6, 0.5),
                "{kind}"
            );
            let (scaled, _) =
                sunrise_client_gameplay::game::client_side::remote_vehicles::generic_player_seat(
                    at, before, 2.0,
                );
            assert_eq!(scaled.y, -60.7, "{kind}");
        }
    }

    use super::*;
    use sunrise_sim::mobs::MobTypes;

    /// `AbstractBoat.getControllingPassenger` (#6003): only a boat the player rides first is
    /// the boat this client steers; a ridden minecart is not, though the player rides it first.
    #[test]
    #[ignore = "daily"]
    fn only_a_boat_is_the_driven_boat() {
        sunrise_client_gameplay::game::native_entity_refs::tests::with_client_game(|game| {
            use sunrise_gameplay_common::game::boats_common::Boat;
            use sunrise_gameplay_common::game::minecarts::{CartKind, Minecart};
            game.entities.carts.push(Minecart::new(
                5,
                CartKind::Rideable,
                Vec3::new(0.5, 64.0, 0.5),
            ));
            game.entities
                .boats
                .push(Boat::new(6, "oak".into(), Vec3::new(2.5, 64.0, 0.5), 0.0));
            for (riding, cart, boat) in [
                (None, false, false),
                (Some(5), false, false),
                (Some(6), false, true),
            ] {
                game.riding = riding;
                assert_eq!(game.controls_boat(5), cart, "the cart, riding {riding:?}");
                assert_eq!(game.controls_boat(6), boat, "the boat, riding {riding:?}");
            }
            assert!(game.driven_boat().is_some(), "riding the boat steers it");
            game.riding = Some(5);
            assert!(
                game.driven_boat().is_none(),
                "riding the cart steers no boat"
            );
        });
    }

    /// handleTeleportEntity and handleMoveVehicle for the vehicle this client moves (a saddled pig steered with a
    /// carrot on a stick): a relative teleport counts from where the pig is on this client and eases it there,
    /// reported as the spot it is going to; a server move puts it there and is answered at once with a
    /// ServerboundMoveVehiclePacket from that spot.
    #[test]
    #[ignore = "daily"]
    fn the_driven_vehicle_takes_the_servers_teleports_and_moves() {
        sunrise_client_gameplay::game::native_entity_refs::tests::with_client_game(|game| {
            use sunrise_items::items::ItemStack;
            use sunrise_protocol::packets::play::Clientbound as C;
            use sunrise_sim::motion::PlayerMotion;
            let root =
                std::path::PathBuf::from(std::env::var_os("SUNRISE_TEST_RESOURCES").unwrap());
            let (mut peer, _writer) = crate::game::remote::tests::connect_menu_test(game);
            peer.set_read_timeout(Some(std::time::Duration::from_millis(50)))
                .unwrap();
            game.player = Some(PlayerMotion::new(game.motion, Vec3::new(0.5, 64.0, 0.5)));
            let types = MobTypes::load(&root).unwrap();
            let pig = std::sync::Arc::new(types.types["minecraft:pig"].clone());
            let mut m = Mob::new(7, pig, Vec3::new(3.5, 64.0, 2.5), 0.0);
            m.set_saddle(Some(ItemStack::new("minecraft:saddle", 1)));
            game.entities.mobs.clear();
            game.entities.mobs.push(m);
            game.common.inventory[game.common.selected] =
                Some(ItemStack::new("minecraft:carrot_on_a_stick", 1));
            game.riding = Some(7);
            game.client.remote.as_mut().unwrap().first_passenger = true;
            assert!(game.driven_mount().is_some());
            use sunrise_protocol::packets::play::relative as rel;
            game.apply_packet(C::TeleportEntity(play::TeleportEntity {
                id: 7,
                position: [0.0, 0.0, 4.0],
                delta: [0.0; 3],
                yaw: 0.0,
                pitch: 0.0,
                relatives: rel::X | rel::Y | rel::Z | rel::Y_ROT | rel::X_ROT,
                on_ground: false,
            }))
            .unwrap();
            // The pig eases there (its SteppedInterpolationHandler) and reports the spot
            // it is going to.
            assert_eq!(
                game.entities.mobs[0].core.position,
                Vec3::new(3.5, 64.0, 2.5)
            );
            match game.remote_vehicle_packets().first() {
                Some(play::Serverbound::MoveVehicle(p)) => assert_eq!(p.position, [3.5, 64.0, 6.5]),
                other => panic!("{other:?}"),
            }
            while peer.recv().is_ok() {}
            game.apply_packet(C::MoveVehicle(play::MoveVehicle {
                position: [1.5, 64.0, 1.5],
                yaw: 90.0,
                pitch: 0.0,
            }))
            .unwrap();
            assert_eq!(
                game.entities.mobs[0].core.position,
                Vec3::new(1.5, 64.0, 1.5)
            );
            let mut answers = Vec::new();
            while let Ok((id, bytes)) = peer.recv() {
                if let Ok(play::Serverbound::MoveVehicle(p)) = play::Serverbound::decode(id, &bytes)
                {
                    answers.push(p.position);
                }
            }
            assert_eq!(answers, [[1.5, 64.0, 1.5]]);
        });
    }

    /// A mount whose angles all differ, so only its view (`yHeadRotO`, `xRotO` past 90) passes.
    fn distinct_mount_view(game: &mut sunrise_client_gameplay::game::ClientGame<'_>, id: u32) {
        let m = game
            .common
            .entities
            .mobs
            .iter_mut()
            .find(|m| m.core.id == id)
            .unwrap();
        (m.yaw, m.previous_yaw, m.body_yaw) = (10.0, 10.0, 20.0);
        (m.head_yaw, m.previous_head_yaw) = (30.0, -170.5);
        (m.head_pitch, m.previous_head_pitch) = (5.0, 95.0);
    }

    /// `AbstractHorse.addPassenger` snaps the local player and its old look to the horse's view.
    #[test]
    #[ignore = "daily"]
    fn a_rider_turns_to_its_horses_view_on_the_passenger_list() {
        mod_platform::testing::with_mods(Vec::new().into(), || {
            sunrise_client_gameplay::game::native_entity_refs::tests::with_client_game(|game| {
                let (client, _server) = sunrise_protocol::connection::Pipe::pair();
                game.connect_local(client, "HorseRider").unwrap();
                game.client.remote.as_mut().unwrap().entity_id = 7;
                game.client.remote.as_mut().unwrap().logged_in = true;
                game.common.player = Some(sunrise_client::motion::PlayerMotion::new(
                    game.motion,
                    Vec3::new(0.5, 64.0, 0.5),
                ));
                game.tick_player_model();
                game.spawn_entity(8, "minecraft:horse", [0.5, 64.0, 2.5], [0.0; 3]);
                distinct_mount_view(game, 8);
                (game.yaw, game.pitch) = (0.0, 25.0);
                game.remote_set_passengers(8, vec![7]);
                assert_eq!((game.yaw, game.pitch), (-170.5, 90.0));
                assert_eq!(game.client.rope_rot_old, (-170.5, 90.0));
                let model = game.client.player_model.as_ref().unwrap();
                assert_eq!((model.previous_head_pitch, model.head_pitch), (90.0, 90.0));
                // A second list snaps again, to the view the horse reports now.
                let mount = game
                    .common
                    .entities
                    .mobs
                    .iter_mut()
                    .find(|m| m.core.id == 8)
                    .unwrap();
                (mount.head_yaw, mount.previous_head_yaw) = (30.0, 30.0);
                (mount.head_pitch, mount.previous_head_pitch) = (-40.0, -40.0);
                (game.yaw, game.pitch) = (0.0, 25.0);
                game.remote_set_passengers(8, vec![7]);
                assert_eq!((game.yaw, game.pitch), (30.0, -40.0));
            });
        });
    }

    /// `AbstractHorse.addPassenger` snaps every listed rider (including a camel's second mob rider).
    #[test]
    #[ignore = "daily"]
    fn every_rider_on_the_list_turns_to_its_camels_view() {
        mod_platform::testing::with_mods(Vec::new().into(), || {
            sunrise_client_gameplay::game::native_entity_refs::tests::with_client_game(|game| {
                let (client, _server) = sunrise_protocol::connection::Pipe::pair();
                game.connect_local(client, "CamelRiders").unwrap();
                game.client.remote.as_mut().unwrap().entity_id = 7;
                game.client.remote.as_mut().unwrap().logged_in = true;
                game.spawn_entity(8, "minecraft:camel", [0.5, 64.0, 2.5], [0.0; 3]);
                game.spawn_entity(9, "minecraft:zombie", [0.5, 65.0, 2.5], [0.0; 3]);
                // The packet path: `spawn_entity` tracks, `spawn_remote_object` builds the body.
                for (id, kind) in [
                    (10, "minecraft:armor_stand"),
                    (11, "minecraft:text_display"),
                    (12, "minecraft:interaction"),
                ] {
                    game.spawn_entity(id, kind, [0.5, 65.0, 2.5], [0.0; 3]);
                    game.spawn_remote_object(id, kind, [0.5, 65.0, 2.5], [0.0; 3], 0);
                }
                // An orb lives in its own store and the camera reads its tracked angles.
                game.spawn_entity(13, "minecraft:experience_orb", [0.5, 65.0, 2.5], [3.0; 3]);
                // Distinct previous position and rotation: a full snap-to would reset them.
                let display = game.client.text_displays.0.get_mut(&11).unwrap();
                display.previous.x += 9.0;
                display.old_rotation = [7.0, 8.0];
                let display_previous_x = display.previous.x;
                let interaction = game.client.interactions.get_mut(&12).unwrap();
                interaction.previous.x += 9.0;
                let interaction_previous_x = interaction.previous.x;
                (interaction.previous_yaw, interaction.previous_pitch) = (7.0, 8.0);
                distinct_mount_view(game, 8);
                let rider = game
                    .common
                    .entities
                    .mobs
                    .iter_mut()
                    .find(|m| m.core.id == 9)
                    .unwrap();
                (rider.head_pitch, rider.previous_head_pitch) = (-40.0, -40.0);
                (game.yaw, game.pitch) = (0.0, 25.0);
                game.remote_set_passengers(8, vec![7, 9, 10, 11, 12, 13]);
                assert_eq!((game.yaw, game.pitch), (-170.5, 90.0));
                let rider = game
                    .common
                    .entities
                    .mobs
                    .iter()
                    .find(|m| m.core.id == 9)
                    .unwrap();
                assert_eq!(
                    (
                        rider.yaw,
                        rider.previous_yaw,
                        rider.head_pitch,
                        rider.previous_head_pitch
                    ),
                    (-170.5, -170.5, 90.0, 90.0)
                );
                let stand = game
                    .common
                    .entities
                    .armor_stands
                    .iter()
                    .find(|a| a.core.id == 10)
                    .unwrap();
                assert_eq!((stand.yaw, stand.pitch), (-170.5, 90.0));
                let orb = game
                    .client
                    .remote
                    .as_ref()
                    .unwrap()
                    .entities
                    .get(&13)
                    .unwrap();
                assert_eq!((orb.yaw, orb.previous_yaw), (-170.5, -170.5));
                assert_eq!((orb.pitch, orb.previous_pitch), (90.0, 90.0));
                // Displays and interactions take the rotation only; the old position stays.
                let display = game.client.text_displays.0.get(&11).unwrap();
                assert_eq!(display.rotation, [-170.5, 90.0]);
                assert_eq!(display.old_rotation, [-170.5, 90.0]);
                assert_eq!(display.previous.x, display_previous_x);
                let interaction = game.client.interactions.get(&12).unwrap();
                assert_eq!((interaction.yaw, interaction.pitch), (-170.5, 90.0));
                assert_eq!(
                    (interaction.previous_yaw, interaction.previous_pitch),
                    (-170.5, 90.0)
                );
                assert_eq!(interaction.previous.x, interaction_previous_x);
            });
        });
    }

    /// `AbstractHorse.addPassenger` snaps dragon, armor-stand, and arrow bodies while living cameras keep head yaw.
    #[test]
    #[ignore = "daily"]
    fn a_rider_whose_camera_reads_its_own_body_turns_with_it() {
        mod_platform::testing::with_mods(Vec::new().into(), || {
            sunrise_client_gameplay::game::native_entity_refs::tests::with_client_game(|game| {
                let (client, _server) = sunrise_protocol::connection::Pipe::pair();
                game.connect_local(client, "DragonRider").unwrap();
                game.client.remote.as_mut().unwrap().entity_id = 7;
                game.client.remote.as_mut().unwrap().logged_in = true;
                game.spawn_entity(8, "minecraft:horse", [0.5, 64.0, 2.5], [0.0; 3]);
                game.spawn_entity(
                    9,
                    "minecraft:ender_dragon",
                    [0.5, 65.0, 2.5],
                    [25.0, 15.0, 40.0],
                );
                game.spawn_entity(10, "minecraft:arrow", [0.5, 65.0, 2.5], [40.0; 3]);
                assert!(game.spawn_remote_projectile(
                    "minecraft:arrow",
                    &play::AddEntity {
                        id: 10,
                        uuid: 10,
                        kind: 0,
                        position: [0.5, 65.0, 2.5],
                        velocity: [0.0; 3],
                        pitch: 0,
                        yaw: 0,
                        head_yaw: 0,
                        data: 0,
                    },
                    (40.0, 20.0),
                ));
                game.spawn_entity(
                    11,
                    "minecraft:armor_stand",
                    [0.5, 65.0, 2.5],
                    [25.0, 15.0, 40.0],
                );
                assert!(game.spawn_remote_object(
                    11,
                    "minecraft:armor_stand",
                    [0.5, 65.0, 2.5],
                    [25.0, 15.0, 40.0],
                    0,
                ));
                distinct_mount_view(game, 8);
                game.remote_set_passengers(8, vec![9, 10, 11]);
                let dragon = game.common.entities.dragon.as_ref().unwrap();
                assert_eq!(
                    (dragon.yaw, dragon.previous_yaw, dragon.pitch),
                    (-170.5, -170.5, 90.0)
                );
                let arrow = game
                    .common
                    .entities
                    .projectiles
                    .iter()
                    .find(|p| p.core.id == 10)
                    .unwrap();
                assert_eq!(
                    (
                        arrow.yaw,
                        arrow.previous_yaw,
                        arrow.pitch,
                        arrow.previous_pitch
                    ),
                    (-170.5, -170.5, 90.0, 90.0)
                );
                let stand = game
                    .common
                    .entities
                    .armor_stands
                    .iter()
                    .find(|a| a.core.id == 11)
                    .unwrap();
                assert_eq!(
                    (
                        stand.yaw,
                        stand.previous_yaw,
                        stand.pitch,
                        stand.previous_pitch
                    ),
                    (-170.5, -170.5, 90.0, 90.0)
                );
                // Living riders (dragon and armor stand) keep head yaw in Camera.getViewYRot; arrow uses entity yaw.
                for id in [9, 11] {
                    game.remote_set_camera(id);
                    let camera = game.camera_subject().unwrap().camera;
                    assert_eq!(
                        (camera.y_rot, camera.y_rot_o, camera.x_rot, camera.x_rot_o),
                        (40.0, 40.0, 90.0, 90.0),
                        "{id}"
                    );
                }
                game.remote_set_camera(10);
                let camera = game.camera_subject().unwrap().camera;
                assert_eq!(
                    (camera.y_rot, camera.y_rot_o, camera.x_rot, camera.x_rot_o),
                    (-170.5, -170.5, 90.0, 90.0)
                );
            });
        });
    }

    /// `AbstractHorse.addPassenger` turns hanging riders' tracked rotation without changing their facing.
    #[test]
    #[ignore = "daily"]
    fn a_hanging_rider_turns_with_its_horse() {
        mod_platform::testing::with_mods(Vec::new().into(), || {
            sunrise_client_gameplay::game::native_entity_refs::tests::with_client_game(|game| {
                let (client, _server) = sunrise_protocol::connection::Pipe::pair();
                game.connect_local(client, "FrameRider").unwrap();
                game.client.remote.as_mut().unwrap().entity_id = 7;
                game.client.remote.as_mut().unwrap().logged_in = true;
                game.spawn_entity(8, "minecraft:horse", [0.5, 64.0, 2.5], [0.0; 3]);
                for (id, kind) in [(9, "minecraft:item_frame"), (10, "minecraft:painting")] {
                    game.spawn_entity(id, kind, [0.5, 65.0, 2.5], [40.0, 20.0, 0.0]);
                    // Direction 4: west, 90 degrees.
                    assert!(game.spawn_remote_object(
                        id,
                        kind,
                        [0.5, 65.0, 2.5],
                        [40.0, 20.0, 0.0],
                        4
                    ));
                }
                game.remote_set_camera(9);
                let camera = game.camera_subject().unwrap().camera;
                assert_eq!((camera.y_rot, camera.x_rot), (90.0, 0.0));
                distinct_mount_view(game, 8);
                game.remote_set_passengers(8, vec![9, 10]);
                for id in [9, 10] {
                    game.remote_set_camera(id);
                    let camera = game.camera_subject().unwrap().camera;
                    assert_eq!(
                        (camera.y_rot, camera.y_rot_o, camera.x_rot, camera.x_rot_o),
                        (-170.5, -170.5, 90.0, 90.0),
                        "{id}"
                    );
                }
            });
        });
    }

    /// `Entity.setXRot` discards a non-finite mount pitch so the rider keeps a finite angle.
    #[test]
    #[ignore = "daily"]
    fn a_non_finite_mount_pitch_is_not_passed_to_the_rider() {
        mod_platform::testing::with_mods(Vec::new().into(), || {
            sunrise_client_gameplay::game::native_entity_refs::tests::with_client_game(|game| {
                let (client, _server) = sunrise_protocol::connection::Pipe::pair();
                game.connect_local(client, "NaNRider").unwrap();
                game.client.remote.as_mut().unwrap().entity_id = 7;
                game.client.remote.as_mut().unwrap().logged_in = true;
                game.spawn_entity(8, "minecraft:horse", [0.5, 64.0, 2.5], [0.0; 3]);
                game.spawn_entity(9, "minecraft:zombie", [0.5, 65.0, 2.5], [0.0; 3]);
                distinct_mount_view(game, 8);
                game.handle_packet(play::Clientbound::EntityPositionSync(
                    play::EntityPositionSync {
                        id: 8,
                        path: play::PositionPath::Linear([0.5, 64.0, 2.5]),
                        yaw: 60.0,
                        pitch: f32::NAN,
                        on_ground: false,
                    },
                ))
                .unwrap();
                let mount = game
                    .common
                    .entities
                    .mobs
                    .iter_mut()
                    .find(|m| m.core.id == 8)
                    .unwrap();
                assert_eq!((mount.yaw, mount.head_pitch), (60.0, 5.0));
                (mount.head_yaw, mount.previous_head_yaw) = (60.0, 60.0);
                (game.yaw, game.pitch) = (0.0, 25.0);
                game.remote_set_passengers(8, vec![7, 9]);
                assert_eq!((game.yaw, game.pitch), (60.0, 5.0));
                // `setOldRot` keeps a non-finite old pitch, so `absSnapRotationTo` keeps each rider's pitch.
                let mount = game
                    .common
                    .entities
                    .mobs
                    .iter_mut()
                    .find(|m| m.core.id == 8)
                    .unwrap();
                mount.previous_head_pitch = f32::NAN;
                game.pitch = 25.0;
                game.remote_set_passengers(8, vec![7, 9]);
                assert_eq!((game.yaw, game.pitch), (60.0, 25.0));
                assert_eq!(game.client.rope_rot_old, (60.0, 25.0));
                let rider = game
                    .common
                    .entities
                    .mobs
                    .iter()
                    .find(|m| m.core.id == 9)
                    .unwrap();
                assert_eq!(
                    (
                        rider.yaw,
                        rider.previous_yaw,
                        rider.head_pitch,
                        rider.previous_head_pitch
                    ),
                    (60.0, 60.0, 5.0, 5.0)
                );
            });
        });
    }

    /// First boat boarding copies finite live boat yaw into local look once; repeats keep player look.
    #[test]
    #[ignore = "daily"]
    fn boarding_a_boat_faces_its_way_once() {
        mod_platform::testing::with_mods(Vec::new().into(), || {
            sunrise_client_gameplay::game::native_entity_refs::tests::with_client_game(|game| {
                let (client, _server) = sunrise_protocol::connection::Pipe::pair();
                game.connect_local(client, "BoatRider").unwrap();
                game.client.remote.as_mut().unwrap().entity_id = 7;
                game.client.remote.as_mut().unwrap().logged_in = true;
                game.spawn_entity(8, "minecraft:oak_boat", [0.5, 64.0, 2.5], [200.0; 3]);
                // The headless client has no boat models, so seed the boat body itself.
                game.common.entities.boats.push(
                    sunrise_gameplay_common::game::boats_common::Boat::new(
                        8,
                        "oak".into(),
                        Vec3::new(0.5, 64.0, 2.5),
                        200.0,
                    ),
                );
                (game.yaw, game.pitch) = (40.0, 25.0);
                game.remote_set_passengers(8, vec![7]);
                // Yaw only, raw: the pitch is not the boat's.
                assert_eq!((game.yaw, game.client.rope_rot_old.0), (200.0, 200.0));
                assert_eq!(game.pitch, 25.0);
                game.yaw = 40.0;
                game.remote_set_passengers(8, vec![7]);
                assert_eq!(game.yaw, 40.0);
                // A rider already on the boat through another vehicle keeps its yaw.
                game.client
                    .remote
                    .as_mut()
                    .unwrap()
                    .passenger_vehicles
                    .insert(
                        9,
                        sunrise_gameplay_common::game::remote::passengers::PassengerSeat {
                            vehicle: 8,
                            index: 0,
                        },
                    );
                game.common.riding = Some(9);
                game.yaw = 40.0;
                game.remote_set_passengers(8, vec![7]);
                assert_eq!(game.yaw, 40.0);
                // A chain longer than any fixed depth is still indirect.
                let remote = game.client.remote.as_mut().unwrap();
                for hop in 0..20 {
                    remote.passenger_vehicles.insert(
                        100 + hop,
                        sunrise_gameplay_common::game::remote::passengers::PassengerSeat {
                            vehicle: 101 + hop,
                            index: 0,
                        },
                    );
                }
                remote.passenger_vehicles.insert(
                    120,
                    sunrise_gameplay_common::game::remote::passengers::PassengerSeat {
                        vehicle: 8,
                        index: 0,
                    },
                );
                game.common.riding = Some(100);
                game.yaw = 40.0;
                game.remote_set_passengers(8, vec![7]);
                assert_eq!(game.yaw, 40.0);
                game.common.riding = None;
                // A non-finite boat position sync cannot poison the live boat or first-boarding local yaw.
                game.handle_packet(play::Clientbound::EntityPositionSync(
                    play::EntityPositionSync {
                        id: 8,
                        path: play::PositionPath::Linear([0.5, 64.0, 2.5]),
                        yaw: f32::NAN,
                        pitch: 0.0,
                        on_ground: true,
                    },
                ))
                .unwrap();
                for _ in 0..3 {
                    game.tick_remote_entities(true);
                }
                assert_eq!(game.common.entities.boats[0].yaw, 200.0);
                game.common.entities.boats.update(0, |b| b.yaw = f32::NAN);
                game.yaw = 40.0;
                game.client.rope_rot_old.0 = 40.0;
                game.remote_set_passengers(8, vec![7]);
                assert_eq!((game.yaw, game.client.rope_rot_old.0), (40.0, 40.0));
                game.common.riding = None;
            });
        });
    }

    #[test]
    #[ignore = "requires prepared resources and the vanilla mount-control reference"]
    fn steering_mount_control_matches_vanilla() {
        run_steering_mount_control_matches_vanilla();
    }

    pub(crate) fn run_steering_mount_control_matches_vanilla() {
        use crate::game::load_resources;
        use crate::settings::Settings;
        use sunrise_client_lib::audio::Audio;
        use sunrise_gameplay_common::game::{Options, Progress, execution_role::ExecutionRole};
        use sunrise_items::items::ItemStack;
        use sunrise_protocol::connection::Pipe;
        use sunrise_sim::motion::PlayerMotion;
        let root = std::path::PathBuf::from(std::env::var_os("SUNRISE_TEST_RESOURCES").unwrap());
        let reference = std::env::var_os("SUNRISE_MOUNT_CONTROL_REFERENCE").unwrap();
        let rows: Vec<serde_json::Value> =
            serde_json::from_slice(&std::fs::read(reference).unwrap()).unwrap();
        assert_eq!(rows.len(), 32, "missing vanilla control cases");
        let settings = Settings::default();
        let loaded = load_resources(
            sunrise_assets::resource_source::ResourceRoot::directory(root.clone()),
            Vec::new(),
            None,
            &root,
            &settings,
            std::time::Instant::now(),
            false,
            sunrise_gameplay_common::game::execution_role::ExecutionRole::Client,
            &Progress::new(),
            &mut |_, _| unreachable!("no menu handoff"),
        )
        .unwrap();
        let mut options = Options::parse(std::iter::empty()).unwrap().unwrap();
        options.resources = root.clone();
        options.execution_role = ExecutionRole::Client;
        let mut game = sunrise_client_gameplay::game::ClientGame::new(
            &loaded.resources,
            loaded.client_res.unwrap(),
            loaded.pack,
            loaded.client_pack.unwrap(),
            loaded.gui.unwrap(),
            options,
            settings,
            Audio::silent(&sunrise_assets::resource_source::ResourceSource::directory(
                root.clone(),
            )),
            None,
            sunrise_gameplay::game::server_side::integrated::serve,
            sunrise_gameplay::game::server_side::integrated::run_component_harness_on_server,
            crate::game::session_verifier(),
            crate::game::profile_resolver,
        )
        .unwrap();
        let (client, _server) = Pipe::pair();
        game.connect_local(client, "SteeringTest").unwrap();
        game.client.remote.as_mut().unwrap().joined = true;
        game.player = Some(PlayerMotion::new(game.motion, Vec3::new(0.5, 300.0, 0.5)));
        let types = MobTypes::load(&root).unwrap();
        for row in &rows {
            let kind = row["kind"].as_str().unwrap();
            let t = std::sync::Arc::new(types.types[&format!("minecraft:{kind}")].clone());
            let mut m = Mob::new(7, t, Vec3::new(0.5, 300.0, 0.5), 0.0);
            if row["saddled"].as_bool().unwrap() {
                m.set_saddle(Some(ItemStack::new("minecraft:saddle", 1)));
            }
            let stick = if kind == "pig" {
                "minecraft:carrot_on_a_stick"
            } else {
                "minecraft:warped_fungus_on_a_stick"
            };
            let wrong = if kind == "pig" {
                "minecraft:warped_fungus_on_a_stick"
            } else {
                "minecraft:carrot_on_a_stick"
            };
            let hand = row["hand"].as_str().unwrap();
            game.common.inventory[game.common.selected] = match hand {
                "main" => Some(ItemStack::new(stick, 1)),
                "wrong" => Some(ItemStack::new(wrong, 1)),
                _ => None,
            };
            game.offhand = (hand == "off").then(|| ItemStack::new(stick, 1));
            game.entities.mobs.clear();
            game.entities.mobs.push(m);
            game.riding = Some(7);
            game.client.remote.as_mut().unwrap().first_passenger = row["first"].as_bool().unwrap();
            let controlled = row["controlled"].as_bool().unwrap();
            assert_eq!(game.driven_mount().is_some(), controlled, "{row}");
            let packets = game.remote_vehicle_packets();
            assert_eq!(packets.len(), usize::from(controlled), "{row}");
            if controlled {
                assert!(matches!(packets[0], S::MoveVehicle(_)), "{row}");
                let before = game.entities.mobs[0].core.position;
                assert!(game.remote_ride(Keys::default()));
                let m = &game.entities.mobs[0];
                assert_eq!(
                    f64::from(m.ai.zza),
                    row["forward"].as_f64().unwrap(),
                    "{row}"
                );
                assert!(
                    m.core.position.z > before.z,
                    "{row}: mount did not move forward"
                );
                match &game.remote_vehicle_packets()[0] {
                    S::MoveVehicle(p) => assert_eq!(
                        p.position,
                        [m.core.position.x, m.core.position.y, m.core.position.z],
                        "{row}"
                    ),
                    packet => panic!("wrong movement packet: {packet:?}"),
                }
            }
        }
        drop(game);
        let settings = Settings::default();
        let loaded = load_resources(
            sunrise_assets::resource_source::ResourceRoot::directory(root.clone()),
            Vec::new(),
            None,
            &root,
            &settings,
            std::time::Instant::now(),
            false,
            ExecutionRole::IntegratedServer,
            &Progress::new(),
            &mut |_, _| unreachable!("no menu handoff"),
        )
        .unwrap();
        let mut options = Options::parse(std::iter::empty()).unwrap().unwrap();
        options.resources = root.clone();
        options.execution_role = ExecutionRole::IntegratedServer;
        let mut server = sunrise_gameplay::game::ServerGame::new(
            &loaded.resources,
            loaded.pack,
            options,
            settings.sim_settings(),
            None,
            crate::game::profile_resolver,
        )
        .unwrap();
        server.player = Some(PlayerMotion::new(server.motion, Vec3::new(0.5, 300.0, 0.5)));
        for row in &rows {
            let kind = row["kind"].as_str().unwrap();
            let t = std::sync::Arc::new(types.types[&format!("minecraft:{kind}")].clone());
            let mut m = Mob::new(7, t, Vec3::new(0.5, 300.0, 0.5), 0.0);
            if row["saddled"].as_bool().unwrap() {
                m.set_saddle(Some(ItemStack::new("minecraft:saddle", 1)));
            }
            let stick = if kind == "pig" {
                "minecraft:carrot_on_a_stick"
            } else {
                "minecraft:warped_fungus_on_a_stick"
            };
            let wrong = if kind == "pig" {
                "minecraft:warped_fungus_on_a_stick"
            } else {
                "minecraft:carrot_on_a_stick"
            };
            let hand = row["hand"].as_str().unwrap();
            server.common.inventory[server.common.selected] = match hand {
                "main" => Some(ItemStack::new(stick, 1)),
                "wrong" => Some(ItemStack::new(wrong, 1)),
                _ => None,
            };
            server.offhand = (hand == "off").then(|| ItemStack::new(stick, 1));
            server.entities.mobs.clear();
            server.entities.mobs.push(m);
            server.riding = Some(7);
            let controlled = row["controlled"].as_bool().unwrap();
            // The server reads the same held-item requirement, then waits for
            // this controlling client's MoveVehicle rather than traveling twice.
            if row["first"].as_bool().unwrap() {
                assert!(server.tick_mount_riding(Keys::default()));
                server.entities.mobs[0].rider.as_mut().unwrap().client = true;
            } else {
                server.entities.mobs[0].rider = None;
            }
            assert_eq!(
                equine::moved_by_client(&server.entities.mobs[0]),
                !row["server_simulates"].as_bool().unwrap(),
                "{row}"
            );
            if controlled {
                let mut server_mount = server.entities.mobs[0].clone();
                let before = server_mount.core.position;
                let mut test_level = sunrise_sim::health::TestLevel::new(0);
                *test_level.random() = (*server.world.random).clone();
                let mut events = Vec::new();
                server_mount.tick(
                    &server.mob_world_base(&[]),
                    &mut test_level.level(),
                    &mut events,
                );
                assert_eq!(
                    server_mount.core.position, before,
                    "server traveled twice: {row}"
                );
            }
        }
    }

    /// A mob of the prepared resources' type `kind` (None without them).
    #[cfg(test)]
    fn mob(kind: &str) -> Option<Mob> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.local/sunrise-client")
            .join(sunrise_core::VANILLA_VERSION);
        let types = MobTypes::load(&root).ok()?;
        let t = std::sync::Arc::new(types.types.get(kind)?.clone());
        Some(Mob::new(7, t, Vec3::new(1.5, 64.0, -2.5), 0.0))
    }

    /// #2920: on a vanilla server the rider's client moves a saddled horse,
    /// donkey, mule or camel; a pig without its stick, a llama, an unsaddled horse or a second
    /// passenger's ride is the server's.
    #[test]
    fn the_rider_moves_a_saddled_horse_on_its_client() {
        for kind in ["horse", "donkey", "mule", "camel", "pig", "llama"] {
            let Some(mut m) = mob(&format!("minecraft:{kind}")) else {
                return;
            };
            assert!(!client_moves(&m, true, false), "{kind} without a saddle");
            m.set_saddle(Some(sunrise_items::items::ItemStack::new(
                "minecraft:saddle",
                1,
            )));
            let horse = matches!(kind, "horse" | "donkey" | "mule" | "camel");
            assert_eq!(client_moves(&m, true, false), horse, "{kind}");
            assert!(
                !client_moves(&m, false, false),
                "{kind} behind another rider"
            );
        }
    }

    /// #4107: on a vanilla server the rider's client moves a harnessed adult
    /// Happy Ghast (`getControllingPassenger`); an unharnessed one, a baby
    /// or a second passenger's ride is the server's.
    #[test]
    fn the_rider_moves_a_harnessed_ghast_on_its_client() {
        let Some(mut m) = mob("minecraft:happy_ghast") else {
            return;
        };
        assert!(!client_moves(&m, true, false), "ghast without a harness");
        m.extra
            .set_body(Some("minecraft:white_happy_ghast_harness".into()));
        assert!(client_moves(&m, true, false), "harnessed adult");
        assert!(!client_moves(&m, false, false), "behind another rider");
        m.extra.age = -1;
        assert!(!client_moves(&m, true, false), "baby ghast");
    }

    /// The mount ticks before its rider (`ClientLevel.tickNonPassenger`): it
    /// moves on the input the rider's previous tick applied (`zza`, the key
    /// ×0.98 through `LocalPlayer.modifyInput`), so a press reaches it a tick
    /// late and a release a tick late too, as the server's anticheats expect.
    #[test]
    #[ignore = "daily"]
    fn a_driven_horse_moves_on_the_riders_last_tick_input() {
        use crate::game::load_resources;
        use crate::settings::Settings;
        use sunrise_client_lib::audio::Audio;
        use sunrise_gameplay_common::game::{Options, Progress, execution_role::ExecutionRole};
        use sunrise_items::items::ItemStack;
        use sunrise_protocol::connection::Pipe;
        use sunrise_sim::motion::PlayerMotion;
        let root = std::path::PathBuf::from(std::env::var_os("SUNRISE_TEST_RESOURCES").unwrap());
        let settings = Settings::default();
        let loaded = load_resources(
            sunrise_assets::resource_source::ResourceRoot::directory(root.clone()),
            Vec::new(),
            None,
            &root,
            &settings,
            std::time::Instant::now(),
            false,
            ExecutionRole::Client,
            &Progress::new(),
            &mut |_, _| unreachable!("no menu handoff"),
        )
        .unwrap();
        let mut options = Options::parse(std::iter::empty()).unwrap().unwrap();
        options.resources = root.clone();
        options.execution_role = ExecutionRole::Client;
        let mut game = sunrise_client_gameplay::game::ClientGame::new(
            &loaded.resources,
            loaded.client_res.unwrap(),
            loaded.pack,
            loaded.client_pack.unwrap(),
            loaded.gui.unwrap(),
            options,
            settings,
            Audio::silent(&sunrise_assets::resource_source::ResourceSource::directory(
                root.clone(),
            )),
            None,
            sunrise_gameplay::game::server_side::integrated::serve,
            sunrise_gameplay::game::server_side::integrated::run_component_harness_on_server,
            crate::game::session_verifier(),
            crate::game::profile_resolver,
        )
        .unwrap();
        let (client, _server) = Pipe::pair();
        game.connect_local(client, "RiderTest").unwrap();
        game.client.remote.as_mut().unwrap().joined = true;
        game.client.remote.as_mut().unwrap().first_passenger = true;
        game.player = Some(PlayerMotion::new(game.motion, Vec3::new(0.5, 300.0, 0.5)));
        let types = MobTypes::load(&root).unwrap();
        let t = std::sync::Arc::new(types.types["minecraft:horse"].clone());
        let mut horse = Mob::new(7, t, Vec3::new(0.5, 300.0, 0.5), 0.0);
        horse.set_saddle(Some(ItemStack::new("minecraft:saddle", 1)));
        game.entities.mobs.push(horse);
        game.riding = Some(7);
        let forward = Keys {
            forward: true,
            ..Keys::default()
        };
        let zza = |game: &mut sunrise_client_gameplay::game::ClientGame<'_>, keys| {
            assert!(game.remote_ride(keys));
            game.entities.mobs[0].ai.zza
        };
        assert_eq!(zza(&mut game, forward), 0.0, "the press waits a tick");
        assert_eq!(zza(&mut game, forward), 0.98, "modifyInput's 0.98");
        assert_eq!(
            zza(&mut game, Keys::default()),
            0.98,
            "the release waits a tick"
        );
        assert_eq!(zza(&mut game, Keys::default()), 0.0);
    }

    #[test]
    #[ignore = "daily"]
    fn a_sprinting_rider_boards_a_camel_at_sprint_speed() {
        sunrise_gameplay_common::game::in_own_process(
            "cut_layout::game::client_side::remote_vehicles::tests::a_sprinting_rider_boards_a_camel_at_sprint_speed",
            || {
                use sunrise_items::items::ItemStack;
                use sunrise_sim::{mobs::camel, motion::PlayerMotion};
                sunrise_client_gameplay::game::native_entity_refs::tests::with_client_game(
                    |game| {
                        let (client, _server) = sunrise_protocol::connection::Pipe::pair();
                        game.connect_local(client, "CamelRider").unwrap();
                        let remote = game.client.remote.as_mut().unwrap();
                        remote.joined = true;
                        remote.entity_id = 42;
                        game.world.game_time = 1_000;
                        let at = Vec3::new(4.5, 80.0, 4.5);
                        let mut player = PlayerMotion::new(game.motion, at);
                        player.entity_id = 42;
                        player.applied_input = [0.0, 0.98];
                        player.set_sprinting(true).unwrap();
                        game.player = Some(player);
                        let root =
                            sunrise_gameplay::game::native_entity_refs::tests::fixture_root();
                        let types = MobTypes::load(&root).unwrap();
                        let kind = std::sync::Arc::new(types.types["minecraft:camel"].clone());
                        let mut mount = Mob::new(7, kind, at, 0.0);
                        mount.set_saddle(Some(ItemStack::new("minecraft:saddle", 1)));
                        camel::finish_load(&mut mount, game.world.game_time);
                        assert!(!camel::refuse_to_move(&mount));
                        assert_eq!(mount.extra.anim_ticks, 0);
                        let expected = mount.movement_speed() as f32 + 0.1_f32;
                        game.entities.mobs.push(mount);
                        game.apply_remote_passengers(7, &[42]);
                        assert!(
                            game.entities.mobs[0].rider.is_none(),
                            "before the first driven tick"
                        );
                        assert!(game.remote_ride(Keys::default()));
                        assert_eq!(game.entities.mobs[0].ai.speed.to_bits(), expected.to_bits());
                        assert_eq!(game.entities.mobs[0].ai.zza, 0.98, "the last walking input");
                        assert!(game.player.as_ref().unwrap().sprinting);
                    },
                );
            },
        );
    }

    /// #2920: the client reports where it moved the mount, and a released
    /// jump with the bar's percentage (`sendRidingJump`).
    #[test]
    fn the_rider_sends_its_mounts_moves_and_jumps() {
        let Some(mut m) = mob("minecraft:horse") else {
            return;
        };
        (m.yaw, m.head_pitch, m.ground.on_ground) = (90.0, 10.0, true);
        let at = PosRot {
            position: [m.core.position.x, m.core.position.y, m.core.position.z],
            yaw: m.yaw,
            pitch: m.head_pitch,
        };
        match mount_move(&m, at) {
            S::MoveVehicle(p) => {
                assert_eq!(p.position, [1.5, 64.0, -2.5]);
                assert_eq!((p.yaw, p.pitch, p.on_ground), (90.0, 10.0, true));
            }
            other => panic!("{other:?}"),
        }
        match riding_jump(42, 0.75) {
            S::PlayerCommand(p) => assert_eq!((p.id, p.action, p.data), (42, 3, 75)),
            other => panic!("{other:?}"),
        }
    }
}

#[cfg(feature = "client")]
#[cfg(test)]
mod plugin_seat_tests {
    #[test]
    #[ignore = "daily"]
    fn controlling_client_copies_sneak_press_and_release_into_rider() {
        use sunrise_core::geometry::Vec3;
        use sunrise_items::items::ItemStack;
        use sunrise_sim::{mobs::Mob, sprint::Keys};
        sunrise_client_gameplay::game::native_entity_refs::tests::with_client_game(|game| {
            let kind = game.res.mob_types().get("minecraft:horse").unwrap().clone();
            let mut horse_mob = Mob::new(7, kind, Vec3::new(8.5, 100.0, 8.5), 0.0);
            horse_mob.set_saddle(Some(ItemStack::new("minecraft:saddle", 1)));
            let horse = horse_mob.core.id;
            game.entities.mobs.push(horse_mob);
            game.riding = Some(horse);
            for shift in [true, false] {
                let i = game
                    .entities
                    .mobs
                    .iter()
                    .position(|m| m.core.id == horse)
                    .unwrap();
                // Exercise client prediction itself, not the server input assignment.
                game.drive_mount(
                    i,
                    Keys {
                        shift,
                        ..Keys::default()
                    },
                    0.0,
                );
                let input = game.entities.mobs[i]
                    .rider
                    .expect("prediction stores next tick's input");
                assert_eq!(input.sneak, shift);
                assert!(!input.client, "the controlling client simulates this mount");
            }
        });
    }

    #[test]
    #[ignore = "daily"]
    fn local_rider_uses_attachments_and_follows_a_moving_seat_chain() {
        use sunrise_core::geometry::Vec3;
        use sunrise_sim::{mobs::Mob, motion::PlayerMotion, sprint::Keys};
        use {
            crate::game::load_resources, crate::settings::Settings,
            sunrise_client_lib::audio::Audio, sunrise_gameplay_common::game::Options,
            sunrise_gameplay_common::game::Progress,
        };
        let root = std::path::PathBuf::from(std::env::var_os("SUNRISE_TEST_RESOURCES").unwrap());
        let settings = Settings::default();
        let loaded = load_resources(
            sunrise_assets::resource_source::ResourceRoot::directory(root.clone()),
            Vec::new(),
            None,
            &root,
            &settings,
            std::time::Instant::now(),
            false,
            sunrise_gameplay_common::game::execution_role::ExecutionRole::Client,
            &Progress::new(),
            &mut |_, _| unreachable!(),
        )
        .unwrap();
        let mut options = Options::parse(std::iter::empty()).unwrap().unwrap();
        options.resources = root.clone();
        options.execution_role =
            sunrise_gameplay_common::game::execution_role::ExecutionRole::Client;
        let mut game = sunrise_client_gameplay::game::ClientGame::new(
            &loaded.resources,
            loaded.client_res.unwrap(),
            loaded.pack,
            loaded.client_pack.unwrap(),
            loaded.gui.unwrap(),
            options,
            settings,
            Audio::silent(&sunrise_assets::resource_source::ResourceSource::directory(
                root.clone(),
            )),
            None,
            sunrise_gameplay::game::server_side::integrated::serve,
            sunrise_gameplay::game::server_side::integrated::run_component_harness_on_server,
            crate::game::session_verifier(),
            crate::game::profile_resolver,
        )
        .unwrap();
        game.player = Some(PlayerMotion::new(game.motion, Vec3::ZERO));
        let mut stand = sunrise_sim::entities::ArmorStand::new(42, Vec3::new(2.0, 64.0, 3.0), 0.0);
        stand.marker = true;
        game.entities.armor_stands.push(stand);
        game.riding = Some(42);
        assert!(game.remote_ride(Keys::default()));
        let close = |actual: f64, expected: f64| {
            assert!((actual - expected).abs() < 1e-6, "{actual} != {expected}")
        };
        // EntityAttachments: zero-height marker minus Avatar's 0.6 attachment.
        close(game.player.as_ref().unwrap().position.y, 63.4);
        game.entities.armor_stands[0].marker = false;
        game.entities.armor_stands[0].small = true;
        game.remote_ride(Keys::default());
        close(game.player.as_ref().unwrap().position.y, 64.3875);
        game.entities.armor_stands[0].small = false;
        game.remote_ride(Keys::default());
        close(game.player.as_ref().unwrap().position.y, 65.375);
        let kind = game.client_res().player_type().clone().unwrap();
        game.entities
            .mobs
            .push(Mob::new(43, kind, Vec3::new(5.0, 70.0, 6.0), 0.0));
        game.entities.armor_stands[0].marker = true;
        game.entities.armor_stands[0].vehicle = Some(43);
        for at in [Vec3::new(5.0, 70.0, 6.0), Vec3::new(12.0, 72.0, -4.0)] {
            game.entities.mobs[0].core.position = at;
            // No manual position_riders call: local ride must resolve the chain itself.
            game.remote_ride(Keys::default());
            let p = game.player.as_ref().unwrap().position;
            close(p.x, at.x);
            close(p.z, at.z);
            close(p.y, at.y + 1.2);
        }
        // Direct riding and a scaled avatar share the same attachment calculation.
        game.riding = Some(43);
        game.entities.mobs[0].extra.model_scale = 1.5;
        game.remote_ride(Keys::default());
        close(game.player.as_ref().unwrap().position.y, 74.1);
        game.entities.mobs.clear();
        game.entities.armor_stands.clear();
        assert!(!game.remote_ride(Keys::default()));
        assert_eq!(game.riding, None);
    }
}
