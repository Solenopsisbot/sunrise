//! Common passenger attachment and seating helpers shared by server and client.
use crate::game::tnt_common::tnt_seat;
use mod_api::{__private::entity_types as vt, EntityTypeKey};
use sunrise_core::{geometry::Vec3, mth::wrap_degrees_f32};
use sunrise_sim::{
    minecart_types::behavior_spec,
    mobs::{Mob, riders},
    store::{family::Family, riding_authority::is_boat_kind},
};

/// Primed TNT's box is 0.98 wide.
const TNT_BOX_WIDTH: f32 = 0.98;
/// A cushion's box is 1 wide.
const CUSHION_BOX_WIDTH: f32 = 1.0;
/// `AbstractBoat`'s box is 1.375 wide.
const BOAT_BOX_WIDTH: f32 = 1.375;
/// A cushion seats its rider a quarter block above its base.
const CUSHION_SEAT_HEIGHT: f64 = 0.25;

impl crate::game::CommonGame<'_> {
    /// The vehicle's attachment for this passenger's actual place in `getPassengers`.
    pub fn mob_passenger_attachment(
        vehicle: &sunrise_sim::mobs::Mob,
        vehicle_base: &sunrise_sim::store::base::EntityBase,
        rider_is_animal: bool,
        seat: usize,
        count: usize,
    ) -> [f64; 3] {
        if sunrise_sim::mobs::camel::is_camel(vehicle.species()) {
            sunrise_sim::mobs::camel::passenger_attachment_at(
                vehicle,
                vehicle_base,
                seat,
                count,
                rider_is_animal,
            )
        } else {
            riders::passenger_attachment_at(vehicle, vehicle_base, seat)
        }
    }
}

/// Whether `kind` is one of the minecart entity types, a content mod's included.
pub fn is_minecart_kind(kind: EntityTypeKey) -> bool {
    behavior_spec(kind).is_some_and(|spec| spec.family == Family::Cart)
}

/// Whether the vehicle's own turn places its riders: boats, minecarts, cushions and primed TNT.
pub fn is_self_seating_vehicle_kind(kind: EntityTypeKey) -> bool {
    is_boat_kind(kind) || is_minecart_kind(kind) || matches!(kind, vt::CUSHION | vt::TNT)
}

/// The vehicle box width a rider's vehicle attachment is taken against, for the vehicles that seat their own riders.
pub fn vehicle_box_width(kind: EntityTypeKey) -> Option<f32> {
    if is_boat_kind(kind) {
        Some(BOAT_BOX_WIDTH)
    } else if is_minecart_kind(kind) || matches!(kind, vt::TNT) {
        Some(TNT_BOX_WIDTH)
    } else if matches!(kind, vt::CUSHION) {
        Some(CUSHION_BOX_WIDTH)
    } else {
        None
    }
}

/// Where a rider sits on a vehicle whose seat depends only on its position: a cushion or primed TNT.
pub fn seat_offset_for_vehicle(
    kind: EntityTypeKey,
    vehicle_pos: Vec3,
    rider_offset: f64,
) -> Option<Vec3> {
    match kind {
        vt::CUSHION => Some(seat_position_on_cushion(vehicle_pos, rider_offset)),
        vt::TNT => Some(seat_position_on_tnt(vehicle_pos, rider_offset)),
        _ => None,
    }
}

/// `Entity.positionRider` for a rider on primed TNT.
pub fn seat_position_on_tnt(tnt: Vec3, rider_offset: f64) -> Vec3 {
    tnt_seat(tnt, rider_offset)
}

/// `Entity.positionRider` for a rider on a cushion.
pub fn seat_position_on_cushion(cushion: Vec3, rider_offset: f64) -> Vec3 {
    Vec3::new(
        cushion.x,
        cushion.y + CUSHION_SEAT_HEIGHT - rider_offset,
        cushion.z,
    )
}

/// A mob rider's body and previous body yaw in a boat: turned a quarter when an animal fills the boat, by its id's parity.
pub fn boat_seat_facing(
    boat_yaw: f32,
    boat_previous_yaw: f32,
    animal: bool,
    boat_full: bool,
    rider_id: u32,
) -> (f32, f32) {
    let turn = match (animal && boat_full, rider_id.is_multiple_of(2)) {
        (false, _) => 0.0,
        (true, true) => 90.0,
        (true, false) => 270.0,
    };
    (boat_yaw + turn, boat_previous_yaw + turn)
}

/// `AbstractBoat.positionRider`'s turn of the mob `m`: its head turns `delta` with the boat where the mob is `isLocalInstanceAuthoritative` (None elsewhere), its body faces `body` and `Mob.clampHeadRotationToBody` keeps the head near it.
pub fn turn_mob_in_boat(m: &mut Mob, delta: Option<f32>, body: f32) {
    if let Some(delta) = delta {
        m.set_head_yaw(m.head_yaw + delta);
    }
    m.body_yaw = body;
    let head = m.head_yaw;
    let limit = m.kind.max_head_y_rot;
    let off = wrap_degrees_f32(body - head);
    m.set_head_yaw(head + off - off.clamp(-limit, limit));
}

/// `Player`'s passenger attachment for synced pose `pose` (the `Pose` id): the top of its box in `Avatar.POSES`, at the player's scale; the sleeping and dying boxes are `EntityDimensions.fixed` and ignore it.
pub fn player_box_top(pose: u8, scale: f64) -> f64 {
    let height: f32 = match pose {
        // FALL_FLYING, SWIMMING, SPIN_ATTACK: 0.6 x 0.6.
        1 | 3 | 4 => 0.6,
        // SLEEPING and DYING: 0.2 x 0.2, whatever the scale.
        2 | 7 => return f64::from(0.2_f32),
        // CROUCHING: 0.6 x 1.5.
        5 => 1.5,
        _ => 1.8,
    };
    // `EntityAttachments.scale`: the attachment is a double before the scale multiplies it.
    f64::from(height) * scale
}

#[cfg(test)]
mod tests {
    use super::turn_mob_in_boat;
    use crate::game::creatures::render_fixture;
    use sunrise_sim::mobs::Species;

    /// `Mob.clampHeadRotationToBody` returns `head + off - clamped`, left to right in floats: the head can move by a last digit though nothing is clamped. Each expected head is what Java prints for it.
    #[test]
    fn a_boat_clamps_a_seated_head_in_javas_float_order() {
        for (head, body, expected) in [
            (0.1, 30.0, 0.100_000_38),
            (12.3, 47.9, 12.299_999),
            (0.3, 120.0, 45.0),
            (10.7, -120.0, -45.0),
        ] {
            let mut mob = render_fixture::mob("minecraft:pig", Species::Pig, 0.9, 0.9);
            mob.head_yaw = head;
            turn_mob_in_boat(&mut mob, None, body);
            assert_eq!(mob.body_yaw, body);
            assert_eq!(mob.head_yaw, expected, "head {head} over body {body}");
        }
    }

    fn turned(species: Species, start: [f32; 2], delta: Option<f32>, body: f32) -> f32 {
        let mut mob = render_fixture::mob("minecraft:goat", species, 0.9, 1.3);
        let mut kind = (*mob.kind).clone();
        kind.max_head_y_rot = 15.0;
        mob.kind = std::sync::Arc::new(kind);
        [mob.head_yaw, mob.body_yaw] = start;
        turn_mob_in_boat(&mut mob, delta, body);
        mob.head_yaw
    }

    /// `Goat.setYHeadRot` rebuilds the head from the body, so a head a hair under 0 on a body at 360 goes out as byte 0, not -1.
    #[test]
    fn a_boat_turns_a_goats_head_through_its_own_setter() {
        use sunrise_protocol::buf::pack_degrees;
        let goat = turned(Species::Goat, [-0.000_001, 0.0], None, 360.0);
        assert_eq!((goat, pack_degrees(goat)), (360.0, 0));
        let pig = turned(Species::Pig, [-0.000_001, 0.0], None, 360.0);
        assert_eq!((pig, pack_degrees(pig)), (-0.000_001, -1));
        // The boat's own turn is held to the old body before the body moves.
        let start = [10.0, 0.0];
        assert_eq!(turned(Species::Goat, start, Some(20.0), 20.0), 15.0);
        assert_eq!(turned(Species::Pig, start, Some(20.0), 20.0), 30.0);
    }
}
