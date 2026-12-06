use super::*;

pub(in crate::game) fn tick(
    game: &mut crate::game::ServerGame<'_>,
    id: u32,
    i: usize,
    index: &mut CartIndex,
) -> Option<(Vec3, Vec3)> {
    // The loot and the move log go to the copy instead of being cloned; the store gives them back.
    let (loot, moves) = game.entities.carts.update(i, |c| {
        (c.loot.take(), std::mem::take(&mut c.recorded_moves))
    });
    let mut cart = game.entities.carts[i].clone();
    let from = cart.core.position;
    (cart.loot, cart.recorded_moves) = (loot, moves);
    let alive = game.tick_cart(&mut cart, [0.0; 2], i, index);
    game.hopper_cart_tick(&mut cart, alive);
    let i = cart_at(&game.entities.carts, id, i)?;
    if !alive {
        return None;
    }
    let to = cart.core.position;
    index.moved(i, cart.bounds());
    let stored = game.store_cart_back(i, cart);
    stored.then_some((from, to))
}

pub(in crate::game) fn tick_riding(
    game: &mut crate::game::ServerGame<'_>,
    id: u32,
    i: usize,
    intent: [f64; 2],
) -> Option<(usize, bool, Option<(Vec3, Vec3)>, Option<(Vec3, Vec3)>)> {
    // The move log goes to the copy instead of being cloned; the store gives it back.
    let moves = game
        .entities
        .carts
        .update(i, |c| std::mem::take(&mut c.recorded_moves));
    let mut cart = game.entities.carts[i].clone();
    cart.recorded_moves = moves;
    let from = cart.core.position;
    let alive = game.tick_cart(&mut cart, intent, i, &mut CartIndex::default());
    // `MinecartHopper.tick`'s `tryConsumeItems` runs in the rider's turn too.
    game.hopper_cart_tick(&mut cart, alive);
    let mut player_step = None;
    if alive
        && game.riding == Some(cart.core.id)
        && let Some(player) = game.common.player.as_mut()
    {
        let player_from = player.position;
        game.common.previous_position = player.position;
        player.position = player_cart_seat(cart.core.position);
        player.velocity = Vec3::ZERO;
        player.fall_distance = 0.0;
        player_step = Some((player_from, player.position));
    }
    let Some(i) = game
        .entities
        .carts
        .iter()
        .position(|x| x.core.id == cart.core.id)
    else {
        if alive && game.riding == Some(id) && !game.persist.removed_vehicles.contains_key(&id) {
            game.riding = None;
        }
        return None;
    };
    if !alive {
        return Some((i, false, None, player_step));
    }
    let to = cart.core.position;
    let stored = game.store_cart_back(i, cart);
    Some((i, true, stored.then_some((from, to)), player_step))
}

pub(in crate::game) fn tell(
    game: &mut crate::game::ServerGame<'_>,
    id: u32,
    step: Option<(Vec3, Vec3)>,
) {
    if let Some((from, to)) = step {
        game.entity_section_step(id, [from.x, from.y, from.z], [to.x, to.y, to.z]);
    }
}

pub(in crate::game) fn tell_player(
    game: &mut crate::game::ServerGame<'_>,
    step: Option<(Vec3, Vec3)>,
) {
    if let Some((from, to)) = step
        && let Ok(id) = u32::try_from(game.own_entity_id())
    {
        game.entity_section_step(id, [from.x, from.y, from.z], [to.x, to.y, to.z]);
    }
}

use sunrise_gameplay_common::game::entity_sections::EntitySectionsGameExt1 as _;

use sunrise_gameplay_common::game::player_identity::PlayerIdentityGameExt1 as _;
