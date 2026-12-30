//! Mobs riding mobs: the seat positions read off the level's riding graph, and the skeleton horse trap.
use super::ride_transitions::RideCause;
use super::seats::has_static_seat;
use crate::game::ServerGame;
use sunrise_core::{
    geometry::Vec3,
    random::{LegacyRandom, RandomSource},
};
use sunrise_gameplay_common::game::CommonGame;
use sunrise_gameplay_common::game::minecarts::cart_seat;
use sunrise_gameplay_common::game::native_entity_refs_common::store_family;
use sunrise_gameplay_common::game::passengers_common::{
    player_box_top, seat_offset_for_vehicle, vehicle_box_width,
};
use sunrise_gameplay_common::minecart_seat::{PASSENGER_Y, cart_attachment};
use sunrise_sim::mobs::{Species, drops::is_animal, riders};
use sunrise_sim::pose::Dimensions;
use sunrise_sim::store::family::Family;
use sunrise_sim::store::key::EntityKey;
use sunrise_sim::store::occupant::ServerOccupant;

/// The seconds a skeleton horse trap waits for a player: 15 minutes.
pub(in crate::game) const TRAP_LIFETIME: i32 = 18000;
/// `SkeletonTrapGoal`: a player this close springs the trap.
pub(in crate::game) const TRAP_RANGE: f64 = 10.0;
/// Ticks of invulnerability the trap's riders and horses start with.
pub(in crate::game) const TRAP_INVULNERABLE: i32 = 60;

pub fn trap_horse_scatter(random: &mut LegacyRandom) -> (f64, f64) {
    (random.triangle(0.0, 1.1485), random.triangle(0.0, 1.1485))
}

impl ServerGame<'_> {
    /// `Entity.startRiding` for two mobs.
    pub(in crate::game::server_side) fn mount_mob(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        rider: u32,
        vehicle: u32,
    ) {
        self.try_mount_mob(lp, rider, vehicle);
    }

    /// `Entity.startRiding` for two mobs: false when a mod canceled it.
    pub fn try_mount_mob(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        rider: u32,
        vehicle: u32,
    ) -> bool {
        self.mount_with_cause(lp, rider, vehicle, RideCause::MobGoal)
    }

    /// A forced ride between two entities of this level, raised for `cause`.
    pub(in crate::game) fn mount_with_cause(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        rider: u32,
        vehicle: u32,
        cause: RideCause,
    ) -> bool {
        let (Some(rider), Some(vehicle)) = (
            self.mint_wire_actor(lp, rider),
            self.mint_wire_actor(lp, vehicle),
        ) else {
            return false;
        };
        self.start_riding_actor(lp, rider, vehicle, true, cause)
            .is_ok()
    }

    /// The passengers of `vehicle` in `getPassengers` order on the server.
    pub(in crate::game::server_side) fn passenger_order(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        vehicle: u32,
    ) -> Vec<u32> {
        let Some(v) = self.level_occupant(lp, vehicle) else {
            return Vec::new();
        };
        lp.common
            .lv
            .store
            .riding()
            .passengers_of(v)
            .iter()
            .filter_map(|&rider| self.occupant_wire(lp, rider))
            .collect()
    }

    /// `rider`'s seat index and the passenger count on `vehicle`.
    #[allow(dead_code)]
    pub(in crate::game) fn passenger_place(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        vehicle: u32,
        rider: u32,
    ) -> (usize, usize) {
        let (Some(v), Some(r)) = (
            self.level_occupant(lp, vehicle),
            self.level_occupant(lp, rider),
        ) else {
            return (0, 1);
        };
        let riding = lp.common.lv.store.riding();
        let index = riding.seat_of(r).map_or(0, usize::from);
        (index, riding.seat_count(v).max(1))
    }

    /// The general catalog slot of the mod-declared row at `key`: the only vehicles a `rider_position` part answers for.
    pub(in crate::game) fn general_type_slot(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        key: EntityKey,
    ) -> Option<usize> {
        lp.common
            .lv
            .bodies
            .general
            .get(key)
            .map(|row| row.type_slot)
    }

    /// Server-side `Entity.positionRider` for a general passenger, with the vehicle type's mod override first.
    pub(in crate::game) fn server_general_passenger_position(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        vehicle: u32,
        rider: u32,
    ) -> Option<Vec3> {
        use sunrise_gameplay_common::game::native_hooks::rider_position::GameHooks as _;
        let vehicle_at = self.level_occupant(lp, vehicle)?;
        let rider_at = self.level_occupant(lp, rider)?;
        if let Some(slot) = vehicle_at
            .entity_key()
            .and_then(|key| self.general_type_slot(lp, key))
            && let Some(at) = self.rider_position_override(lp, slot, vehicle, rider)
        {
            return Some(at);
        }
        let at = self.server_passenger_riding_position(lp, vehicle_at, rider_at)?;
        Some(Vec3::new(at.x, at.y, at.z))
    }

    /// Server-side `Entity.positionRider` target of `rider` on `vehicle`: the vehicle family's passenger point for the rider's seat, less the rider's own vehicle attachment.
    pub(in crate::game) fn server_passenger_riding_position(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        vehicle: ServerOccupant,
        rider: ServerOccupant,
    ) -> Option<glam::DVec3> {
        let view = lp.common.lv.store.view();
        let riding = view.riding();
        if riding.vehicle_of(rider) != Some(vehicle) {
            return None;
        }
        let bodies = &lp.common.lv.bodies;
        let rider_mob = rider.entity_key().and_then(|key| bodies.mobs.get(key));
        let offset = |vehicle_width: f32| match (rider, rider_mob) {
            (ServerOccupant::Player(body), _) => {
                Dimensions::avatar_vehicle_attachment(self.live_player_scale(lp, body))
            }
            (_, Some(m)) => riders::vehicle_attachment(m, vehicle_width),
            // `EntityAttachments`' default: an entity that is not living has no vehicle attachment.
            _ => 0.0,
        };
        let key = match vehicle {
            ServerOccupant::Player(body) => {
                let player = view.player_body(body)?;
                let (position, yaw, pose) = self
                    .live_player_pose(lp, body)
                    .map(|(pos, [yaw, _], pose)| (pos, yaw, pose))
                    .unwrap_or_else(|| {
                        (
                            player.position(),
                            player.yaw(),
                            player.synced_base().pose as u8,
                        )
                    });
                let scale = self.live_player_scale(lp, body);
                let top = player_box_top(pose, f64::from(scale));
                // `getBbWidth`, which a spider rider's own seat rule reads.
                let width =
                    Dimensions::avatar(mod_api::Pose::from_id(i32::from(pose)), scale).width;
                let at = riders::seat([0.0, top, 0.0], offset(width), position, yaw);
                return Some(glam::DVec3::new(at.x, at.y, at.z));
            }
            ServerOccupant::Entity(key) => key,
        };
        let base = view.base(key).filter(|b| !b.is_removed())?;
        let (pos, kind) = (base.position(), base.kind);
        let animal = rider_mob.is_some_and(|m| is_animal(m.species()));
        let place = riding.seat_of(rider).map_or(0, usize::from);
        let count = riding.seat_count(vehicle);
        let at = match store_family(kind)? {
            Family::Mob => {
                let v = bodies.mobs.get(key)?;
                let attachment =
                    CommonGame::mob_passenger_attachment(v, base, animal, place, count);
                riders::seat(attachment, offset(v.width()), pos, base.yaw)
            }
            Family::Boat => bodies.boats.get(key)?.seat(
                pos,
                place,
                count,
                animal,
                offset(vehicle_box_width(kind)?),
                false,
            ),
            Family::Cart => {
                let attachment = rider_mob.map_or(PASSENGER_Y, |m| cart_attachment(m.species()));
                let at = cart_seat(pos, attachment);
                Vec3::new(at.x, at.y - offset(vehicle_box_width(kind)?), at.z)
            }
            Family::Tnt | Family::Cushion => {
                seat_offset_for_vehicle(kind, pos, offset(vehicle_box_width(kind)?))?
            }
            _ => {
                let seat = self.static_seat(lp, key, has_static_seat)?;
                seat.passenger_position(offset(seat.width))
            }
        };
        Some(glam::DVec3::new(at.x, at.y, at.z))
    }

    /// Server-side `Entity.positionRider` for the entities riding `vehicle`, in seat order; run in the vehicle's own turn.
    pub fn server_position_riders(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        vehicle: ServerOccupant,
    ) {
        if !lp.common.lv.store.riding().has_passengers(vehicle) {
            return;
        }
        let placements: Vec<(ServerOccupant, Vec3)> = lp
            .common
            .lv
            .store
            .riding()
            .passengers_of(vehicle)
            .iter()
            .copied()
            .filter(|rider| rider.player().is_none())
            .filter_map(|rider| {
                let at = self.server_passenger_riding_position(lp, vehicle, rider)?;
                Some((rider, Vec3::new(at.x, at.y, at.z)))
            })
            .collect();
        self.place_riders(lp, &placements);
    }

    /// Writes each seated entity's position and clears its motion through one store edit.
    pub(in crate::game) fn place_riders(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        placements: &[(ServerOccupant, Vec3)],
    ) {
        if placements.is_empty() {
            return;
        }
        self.ensure_host_store_scope(lp);
        let Some(pin) = self.pin_level(lp.common.lv.store.instance()) else {
            return;
        };
        let mut edit = lp
            .common
            .lv
            .store
            .edit_server_direct(self.server.levels.0.directory_mut(), pin);
        for &(rider, at) in placements {
            let _ = edit.set_position(rider, at);
            if let ServerOccupant::Entity(key) = rider
                && let Some((mut actor, _)) = edit.turn_view(key)
            {
                actor.set_velocity(Vec3::ZERO);
                actor.set_fall_distance(0.0);
                actor.set_on_ground(false);
            }
        }
        drop(edit);
        for &(rider, at) in placements {
            let ServerOccupant::Entity(key) = rider else {
                continue;
            };
            if self.attach_to_block(lp, key, at).is_some() {
                continue;
            }
            let bodies = &mut lp.common.lv.bodies;
            if let Some(other) = bodies.others.get_mut(key) {
                other.position = at;
            } else if let Some(crystal) = bodies.crystals.get_mut(key) {
                crystal.position = at;
            } else if let Some(cloud) = bodies.clouds.get_mut(key) {
                cloud.at = [at.x, at.y, at.z];
            } else if let Some(dragon) = bodies.dragons.get_mut(key) {
                dragon.position = at;
            }
        }
    }

    /// `SkeletonHorse.customServerAiStep` and `SkeletonTrapGoal`: a trap horse lasts fifteen minutes and a player within ten blocks springs it.
    pub(in crate::game::server_side) fn tick_skeleton_traps(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
    ) {
        // `Level.hasNearbyAlivePlayer`: alive, not a spectator, in the level.
        let mut players = self.server.level_players_scratch.take();
        self.fill_level_players(lp, &mut players);
        players.retain(|p| p.alive && !p.spectator);
        let mut sprung = Vec::new();
        let mut expired = Vec::new();
        let lv = &mut lp.common.lv;
        let store = &lv.store;
        lv.bodies
            .mobs
            .for_each_species_mut(Species::SkeletonHorse, |key, m| {
                let Some(base) = store.base(key) else {
                    return;
                };
                let alive =
                    sunrise_sim::mobs::mob_synced_ref(store, key).is_some_and(|s| s.alive());
                if !m.extra.trap || !alive {
                    return;
                }
                if !m.persistent {
                    m.extra.trap_time += 1;
                    if m.extra.trap_time > TRAP_LIFETIME {
                        expired.push(key);
                        return;
                    }
                }
                if players
                    .iter()
                    .any(|p| m.distance_sqr(base, p.position) < TRAP_RANGE * TRAP_RANGE)
                {
                    sprung.push(base.id.get());
                }
            });
        players.clear();
        self.server.level_players_scratch.set(players);
        for key in expired {
            self.remove_mob_row(lp, key, sunrise_sim::store::base::RemovalReason::Discarded);
        }
        for id in sprung {
            self.spring_skeleton_trap(lp, id);
        }
    }

    /// The entity key of the mob with wire id `id` in this turn's level.
    fn mob_entity_key(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        id: u32,
    ) -> Option<EntityKey> {
        self.level_occupant(lp, id)?.entity_key()
    }

    pub fn spring_skeleton_trap(&mut self, lp: &mut crate::game::server_side::ServerTurn, id: u32) {
        let Some(key) = self.mob_entity_key(lp, id) else {
            return;
        };
        let Some(horse) = lp.common.lv.bodies.mobs.get_mut(key) else {
            return;
        };
        horse.extra.trap = false;
        horse.extra.tame = true;
        horse.extra.age = 0;
        let Some(base) = lp.common.lv.store.base(key) else {
            return;
        };
        let position = base.position();
        let at = [position.x, position.y, position.z];
        self.spawn_bolt(lp, at, true);
        let mut keys = Vec::new();
        let Some(skeleton) = self.trap_skeleton(lp, at, &mut keys) else {
            self.lan_add_joined_batch(lp, &keys);
            return;
        };
        self.mount_with_cause(lp, skeleton, id, RideCause::Trap);
        for _ in 0..3 {
            let Some(other) = self
                .create_mob_reason(
                    lp,
                    "minecraft:skeleton_horse",
                    at,
                    true,
                    sunrise_gameplay_common::game::creatures::SpawnSite::Finalizing(
                        sunrise_sim::mobs::spawn_rules::Reason::Triggered,
                    ),
                    None,
                )
                .and_then(|mob| self.insert_spawned_mob(lp, mob))
            else {
                continue;
            };
            keys.extend_from_slice(&other.keys);
            let other = other.id;
            if let Some(other_key) = self.mob_entity_key(lp, other)
                && let Some(h) = lp.common.lv.bodies.mobs.get_mut(other_key)
            {
                h.invulnerable_time = TRAP_INVULNERABLE;
                h.extra.tame = true;
                h.extra.age = 0;
            }
            if let Some(rider) = self.trap_skeleton(lp, at, &mut keys) {
                self.mount_with_cause(lp, rider, other, RideCause::Trap);
                let Some(horse_key) = self.mob_entity_key(lp, id) else {
                    continue;
                };
                let Some(horse) = lp.common.lv.bodies.mobs.get_mut(horse_key) else {
                    continue;
                };
                let (dx, dz) = trap_horse_scatter(&mut horse.random);
                if let Some(other_key) = self.mob_entity_key(lp, other)
                    && let Some(v) = lp.common.lv.store.base(other_key).map(|b| b.velocity)
                {
                    self.ensure_host_store_scope(lp);
                    if let Some(pin) = self.pin_level(lp.common.lv.store.instance()) {
                        let mut edit = lp
                            .common
                            .lv
                            .store
                            .edit_server_direct(self.server.levels.0.directory_mut(), pin);
                        if let Some((mut actor, _)) = edit.turn_view(other_key) {
                            actor.set_velocity(Vec3::new(v.x + dx, v.y, v.z + dz));
                        }
                    }
                }
            }
        }
        // `addFreshEntityWithPassengers` of the first skeleton and of each horse tree, after their equipment, seats and push.
        self.lan_add_joined_batch(lp, &keys);
    }

    /// `SkeletonTrapGoal.createSkeleton`: an iron helmet unless it already has a helm; its tree's keys go to `keys` for the caller's add point.
    pub(in crate::game::server_side) fn trap_skeleton(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        at: [f64; 3],
        keys: &mut Vec<EntityKey>,
    ) -> Option<u32> {
        let mob = self.create_mob_reason(
            lp,
            "minecraft:skeleton",
            at,
            true,
            sunrise_gameplay_common::game::creatures::SpawnSite::Finalizing(
                sunrise_sim::mobs::spawn_rules::Reason::Triggered,
            ),
            None,
        )?;
        let joined = self.insert_spawned_mob(lp, mob)?;
        keys.extend_from_slice(&joined.keys);
        let id = joined.id;
        let key = self.mob_entity_key(lp, id)?;
        let m = lp.common.lv.bodies.mobs.get_mut(key)?;
        m.invulnerable = TRAP_INVULNERABLE;
        if m.extra.head_id().is_none() {
            m.extra.set_slot_id(
                sunrise_items::equipment::HEAD,
                Some("minecraft:iron_helmet".into()),
            );
        }
        let special = self.common.local_difficulty(&lp.common, at).special();
        // `SkeletonTrapGoal.enchant`: clear existing enchantments on the weapon and the helmet, then apply `mob_spawn_equipment`, always.
        for slot in [
            sunrise_sim::mobs::finalize::MAINHAND,
            sunrise_sim::mobs::finalize::HEAD,
        ] {
            if let Some(key) = self.mob_entity_key(lp, id)
                && let Some(m) = lp.common.lv.bodies.mobs.get_mut(key)
            {
                sunrise_sim::mobs::finalize::set_slot_enchantments(m, slot, Vec::new());
            }
            self.enchant_item(lp, id, slot, special);
        }
        Some(id)
    }
}

#[cfg(test)]
pub(in crate::game) mod player_seat_tests {
    // Player.POSES heights as floats widened to doubles: standing 1.8, crouching 1.5, swimming 0.6.
    #[test]
    fn another_players_passengers_sit_on_its_box_for_its_pose() {
        assert_eq!(super::player_box_top(0, 1.0), 1.7999999523162842);
        assert_eq!(super::player_box_top(5, 1.0), 1.5);
        assert_eq!(super::player_box_top(3, 1.0), 0.6000000238418579);
        assert_eq!(super::player_box_top(1, 1.0), 0.6000000238418579, "gliding");
        assert_eq!(super::player_box_top(4, 1.0), 0.6000000238418579, "riptide");
        assert_eq!(
            super::player_box_top(2, 1.0),
            0.20000000298023224,
            "sleeping"
        );
        assert_eq!(
            super::player_box_top(12, 1.0),
            1.7999999523162842,
            "a pose with no box stands"
        );
        assert_eq!(super::player_box_top(5, 2.0), 3.0, "scaled with the player");
        // `EntityAttachments.scale` multiplies the widened height by the widened scale.
        assert_eq!(
            super::player_box_top(0, f64::from(1.1_f32)),
            f64::from(1.8_f32) * f64::from(1.1_f32)
        );
        for fixed in [2, 7] {
            assert_eq!(
                super::player_box_top(fixed, 2.0),
                0.20000000298023224,
                "sleeping and dying boxes are fixed"
            );
        }
    }
}

/// A player's `minecraft:scale` in the seats the server places: its own vehicle attachment, and the box its riders sit on.
#[cfg(test)]
pub(in crate::game) mod scaled_player_seat_tests {
    use crate::game::ServerGame;
    use crate::game::native_guest_turn_tests::{with_guests, with_resident_guests};
    use crate::game::server_side::ServerTurn;
    use sunrise_core::geometry::Vec3;
    use sunrise_gameplay_common::game::boats_common::Boat;
    use sunrise_gameplay_common::game::minecarts::{CartKind, Minecart, cart_key};
    use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;
    use sunrise_sim::entities::ArmorStand;
    use sunrise_sim::mobs::Mob;
    use sunrise_sim::store::{
        base::{DEFAULT_MAX_AIR, EntityBase},
        cold::ColdBase,
    };

    const RIDER: u32 = 12;
    const OTHER: u32 = 13;
    const VEHICLE: u32 = 850;
    const AT: Vec3 = Vec3::new(0.5, 200.0, 0.5);

    fn base(game: &mut ServerGame<'_>, id: u32, kind: mod_api::EntityTypeKey) -> EntityBase {
        game.server.next_entity = game.server.next_entity.max(id);
        EntityBase::new(
            mod_api::EntityId::new(id).unwrap(),
            kind,
            [0, 0, 0, id as i32],
            AT,
            DEFAULT_MAX_AIR,
        )
    }

    fn cart(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
        let base = base(game, VEHICLE, cart_key(CartKind::Rideable));
        let cart = Minecart::new(CartKind::Rideable, AT);
        game.admit_new_cart(lp, base, ColdBase::new(), cart);
    }

    fn boat(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
        let base = base(game, VEHICLE, mod_api::__private::entity_types::OAK_BOAT);
        let boat = Boat::new("oak".into(), AT, 0.0);
        game.admit_new_boat(lp, base, ColdBase::new(), boat);
    }

    fn mob(game: &mut ServerGame<'_>, lp: &mut ServerTurn, kind: &str, id: u32) {
        let kind = game.common.res.mob_types().get(kind).unwrap().clone();
        let mob = Mob::new(kind, 0.0);
        let base = base(game, id, mob.kind.type_key);
        game.admit_new_mob(lp, base, ColdBase::new(), mob);
    }

    fn pig(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
        mob(game, lp, "minecraft:pig", VEHICLE);
    }

    fn stand(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
        let base = base(game, VEHICLE, mod_api::__private::entity_types::ARMOR_STAND);
        let stand = ArmorStand::new(AT, 0.0);
        let mut edit = game.edit_server_tx(lp);
        let key = edit
            .spawn(base, ColdBase::new(), stand.bounds_at(AT), true)
            .expect("the fixture id is free");
        edit.commit().expect("the fixture spawn commits");
        lp.common.lv.bodies.armor_stands.insert(key, stand);
    }

    /// `minecraft:scale` set on guest `id`, its box refreshed as `onAttributeUpdated` does; where it stands.
    fn rescale(game: &mut ServerGame<'_>, lp: &mut ServerTurn, id: u32, scale: f64) -> Vec3 {
        game.as_player(lp, id, |_, lp| {
            let player = lp.common.pl.player.as_mut().expect("a guest body");
            let key = player.attributes.key("minecraft:scale").unwrap();
            let handle = player.attributes.get_instance(Some(key)).unwrap().unwrap();
            player
                .attributes
                .edit(&handle, |value, observer| {
                    value.set_base_value(scale, observer)
                })
                .unwrap();
            player.refresh_dimensions().unwrap();
            assert_eq!(player.scale, scale as f32);
            player.position
        })
        .expect("the guest takes a turn")
    }

    /// Where the rider guest is once its vehicle positioned it, in its own turn or from another's.
    fn seated(game: &mut ServerGame<'_>, lp: &mut ServerTurn, own_turn: bool) -> Vec3 {
        let vehicle = game.level_occupant(lp, VEHICLE).expect("a live vehicle");
        let rider = game.level_occupant(lp, RIDER).expect("a live rider");
        if !own_turn {
            game.position_passenger(lp, vehicle, rider);
        }
        game.as_player(lp, RIDER, |game, lp| {
            if own_turn {
                game.position_passenger(lp, vehicle, rider);
            }
            lp.common.pl.player.as_ref().expect("a guest body").position
        })
        .expect("the guest takes a turn")
    }

    /// Checks the seat of a rider at each scale (first of each pair) on the vehicle `put` places at y 200.
    fn check_seats(put: fn(&mut ServerGame<'_>, &mut ServerTurn), want: [(f64, f64); 4]) {
        with_guests(|game| {
            game.with_turn(|game, lp| {
                put(game, lp);
                game.as_player(lp, RIDER, |game, lp| game.start_riding(lp, VEHICLE))
                    .expect("the guest takes a turn");
                for own_turn in [true, false] {
                    for (scale, y) in want {
                        rescale(game, lp, RIDER, scale);
                        let at = seated(game, lp, own_turn).y;
                        assert!(
                            (at - y).abs() < 1e-9,
                            "scale {scale}, own turn {own_turn}: sits at {at}, not {y}"
                        );
                    }
                }
            });
        });
    }

    /// The `Pos` y values Java 26.3 reports for `/ride @s mount` on a minecart at y 200.
    #[test]
    #[ignore = "daily"]
    fn a_scaled_player_hangs_its_scaled_attachment_below_a_minecart_seat() {
        check_seats(
            cart,
            [
                (0.5, 199.8875),
                (1.0, 199.5875),
                (1.5, 199.2875),
                (2.0, 198.9875),
            ],
        );
    }

    #[test]
    #[ignore = "daily"]
    fn a_scaled_player_hangs_its_scaled_attachment_below_a_boat_seat() {
        // `Boat.rideHeight`: a third of the 0.5625 box.
        check_seats(
            boat,
            [
                (0.5, 199.8875),
                (1.0, 199.5875),
                (1.5, 199.2875),
                (2.0, 198.9875),
            ],
        );
    }

    #[test]
    #[ignore = "daily"]
    fn a_scaled_player_hangs_its_scaled_attachment_below_a_pig_seat() {
        let seat = 200.0 + f64::from(0.86875_f32);
        check_seats(
            pig,
            [
                (0.5, seat - 0.3),
                (1.0, seat - 0.6),
                (1.5, seat - 0.9),
                (2.0, seat - 1.2),
            ],
        );
    }

    #[test]
    #[ignore = "daily"]
    fn a_scaled_player_hangs_its_scaled_attachment_below_an_armor_stand_seat() {
        let seat = 200.0 + f64::from(1.975_f32);
        check_seats(
            stand,
            [
                (0.5, seat - 0.3),
                (1.0, seat - 0.6),
                (1.5, seat - 0.9),
                (2.0, seat - 1.2),
            ],
        );
    }

    /// `LivingEntity.getPassengerRidingPosition`: a ridden player's passenger point is the top of its scaled box, and a spider hangs below it only while that box is no wider than its own.
    #[test]
    #[ignore = "daily"]
    fn riders_of_a_scaled_player_sit_on_its_scaled_box() {
        with_resident_guests(|game| {
            game.with_turn(|game, lp| {
                let zombie = f64::from(0.7_f32);
                for (id, kind, ridden, want) in [
                    (
                        860,
                        "minecraft:zombie",
                        RIDER,
                        [(0.5, zombie), (1.0, zombie), (2.0, zombie), (3.0, zombie)],
                    ),
                    (
                        861,
                        "minecraft:spider",
                        OTHER,
                        [(0.5, 0.3125), (1.0, 0.3125), (2.0, 0.3125), (3.0, 0.0)],
                    ),
                ] {
                    mob(game, lp, kind, id);
                    rescale(game, lp, ridden, 1.0);
                    let (mob, player) = (
                        game.entity(lp, id).expect("a live mob"),
                        game.entity(lp, ridden).expect("a live player"),
                    );
                    assert_eq!(game.entity_ride_player(lp, mob, player, true), Ok(()));
                    let vehicle = game.level_occupant(lp, ridden).expect("a live player");
                    let rider = game.level_occupant(lp, id).expect("a live mob");
                    for (scale, hang) in want {
                        let feet = rescale(game, lp, ridden, scale);
                        game.position_passenger(lp, vehicle, rider);
                        let key = rider.entity_key().expect("a mob");
                        let at = lp.common.lv.store.base(key).expect("a row").position();
                        let want = feet.y + f64::from(1.8_f32) * scale - hang;
                        assert!(
                            (at.y - want).abs() < 1e-9,
                            "{kind} on scale {scale}: sits at {}, not {want}",
                            at.y
                        );
                    }
                }
            });
        });
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod nested_vehicle_discard_tests {
    pub fn set_vehicle_test_attachment(
        game: &mut crate::game::ServerGame<'_>,
        lp: &mut crate::game::server_side::ServerTurn,
        key: &mod_api::AttachmentKey<i32>,
    ) {
        use sunrise_gameplay_common::game::SideGame as _;
        // The real store path binds the resident owner's registration; rebinding it manually would replace that lifetime before removal is exercised.
        key.set(&mut game.at(lp), mod_api::Holder::Entity(71), 37)
            .unwrap();
    }
}

#[cfg(test)]
pub(in crate::game) mod trap_scatter_tests {
    use super::*;
    #[test]
    fn trap_horse_scatter_draws_two_triangles_from_original_horse_random() {
        let mut horse_random = LegacyRandom::new(0x5DEECE66D);
        let mut expected = horse_random.clone();
        for _ in 0..3 {
            let (dx, dz) = trap_horse_scatter(&mut horse_random);
            assert_eq!(dx, expected.triangle(0.0, 1.1485));
            assert_eq!(dz, expected.triangle(0.0, 1.1485));
        }
        assert_eq!(horse_random.next_long(), expected.next_long());
    }
}
