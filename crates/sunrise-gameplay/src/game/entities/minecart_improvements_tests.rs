//! `minecart_improvements` against the old movement: where a moving hopper minecart sucks items in (`MinecartHopper.makeStepAlongTrack`), whether a minecart item goes on a rail another cart stands on (`MinecartItem.useOn`), and where a new cart starts (`AbstractMinecart.createMinecart`).
use super::{
    ServerGame,
    lava_cauldron_contact_tests::with_new_minecarts,
    native_entity_refs::tests::{run_fresh_cases, with_resident_game},
};
use crate::game::server_side::ServerTurn;
use mod_api::EntityId;
use sunrise_core::{
    geometry::Vec3,
    position::{BlockPos, SectionPos},
};
use sunrise_gameplay_common::game::{
    GuestUse, Hit,
    minecarts::{CartKind, Minecart, MinecartRailGameExt as _, cart_key},
};
use sunrise_items::items::ItemStack;
use sunrise_level::containers::BlockEntity;
use sunrise_sim::first_person_sim::Hand;
use sunrise_sim::store::{
    base::{DEFAULT_MAX_AIR, EntityBase},
    cold::ColdBase,
    key::EntityKey,
};

/// Set the block at `pos` to `name`'s default state with `properties` over it.
fn set_block(
    game: &ServerGame<'_>,
    lp: &mut ServerTurn,
    pos: [i32; 3],
    name: &str,
    properties: &[(&str, &str)],
) {
    let registry = &game.pack.assets.registry;
    let mut state = registry
        .state(registry.default_state(name).unwrap())
        .unwrap()
        .clone();
    for (key, value) in properties {
        state.properties.insert((*key).into(), (*value).into());
    }
    let id = registry.id(&state).unwrap();
    lp.common.lv.world.set(pos[0], pos[1], pos[2], id).unwrap();
}

/// Admit `cart` at `at` moving at `velocity`.
fn admit(
    game: &mut ServerGame<'_>,
    lp: &mut ServerTurn,
    cart: Minecart,
    at: Vec3,
    velocity: Vec3,
) -> EntityKey {
    game.server.next_entity += 1;
    let id = game.server.next_entity;
    let mut base = EntityBase::new(
        EntityId::new(id).unwrap(),
        cart_key(cart.kind),
        [0, 0, 0, id as i32],
        at,
        DEFAULT_MAX_AIR,
    );
    base.velocity = velocity;
    game.admit_new_cart(lp, base, ColdBase::new(), cart)
}

/// One tick of a hopper minecart sent south on its own track at `x`, at 3 blocks a tick from z 2.5, under chests of two stones at `chests` and with stacks of five stones lying at `stacks`: what is left in each chest, how many stacks still lie there, and what the cart holds.
fn hopper_tick(
    game: &mut ServerGame<'_>,
    lp: &mut ServerTurn,
    x: i32,
    enabled: bool,
    chests: &[i32],
    stacks: &[f64],
) -> (Vec<u32>, usize, u32) {
    for z in 0..16 {
        set_block(game, lp, [x, 64, z], "minecraft:rail", &[]);
    }
    for &z in chests {
        set_block(game, lp, [x, 65, z], "minecraft:chest", &[]);
        let mut slots = vec![None; 27];
        slots[0] = Some(ItemStack::new("minecraft:stone", 2));
        lp.common
            .lv
            .world
            .block_entities
            .insert((x, 65, z), BlockEntity::Chest(slots));
    }
    let lying = lp.common.lv.bodies.items.iter().count();
    let middle = f64::from(x) + 0.5;
    for &z in stacks {
        game.summon_with_nbt(
            lp,
            "minecraft:item",
            [middle, 64.1, z],
            r#"{Item:{id:"minecraft:stone",count:5}}"#,
        )
        .unwrap()
        .expect("summon the stack");
    }
    let at = Vec3::new(middle, 64.0625, 2.5);
    let mut cart = Minecart::new(CartKind::Hopper, at);
    cart.enabled = enabled;
    let key = admit(game, lp, cart, at, Vec3::new(0.0, 0.0, 3.0));
    game.tick_cart_body(lp, key).unwrap();
    let z = lp.common.lv.store.base(key).unwrap().position().z;
    let end = if game.minecart_improvements() { 5 } else { 2 };
    assert_eq!(z.floor() as i32, end, "the cart ends its move at z {z}");
    let left = chests
        .iter()
        .map(
            |&z| match lp.common.lv.world.block_entities.get(&(x, 65, z)) {
                Some(BlockEntity::Chest(slots)) => slots.iter().flatten().map(|s| s.count).sum(),
                _ => panic!("the chest at z {z} is gone"),
            },
        )
        .collect();
    let held = lp.common.lv.bodies.carts.get(key).unwrap();
    (
        left,
        lp.common.lv.bodies.items.iter().count() - lying,
        held.items.iter().flatten().map(|s| s.count).sum(),
    )
}

/// The new movement sucks in after every track step until one takes something: a chest or a stack the cart passes within its tick counts, once a tick, and never for a disabled cart. The old movement sucks in once, where the cart ends.
#[test]
#[ignore = "daily"]
fn a_hopper_minecart_sucks_in_at_each_track_step() {
    with_resident_game(|game| {
        game.with_turn(|game, lp| {
            let old = hopper_tick(game, lp, 0, true, &[2, 3], &[]);
            assert_eq!(old, (vec![1, 2], 0, 1));
            let old = hopper_tick(game, lp, 2, true, &[3], &[]);
            assert_eq!(old, (vec![2], 0, 0));

            with_new_minecarts(game);
            assert!(game.ui.rules.set_string("max_minecart_speed", "60"));
            let passed = hopper_tick(game, lp, 4, true, &[4], &[]);
            assert_eq!(passed, (vec![1], 0, 1), "a chest passed within the tick");
            let row = hopper_tick(game, lp, 6, true, &[3, 4, 5], &[]);
            assert_eq!(row, (vec![1, 2, 2], 0, 1), "the first step's chest only");
            let stack = hopper_tick(game, lp, 8, true, &[], &[3.5]);
            assert_eq!(stack, (vec![], 0, 5), "a stack passed within the tick");
            let both = hopper_tick(game, lp, 10, true, &[4], &[3.5]);
            assert_eq!(both, (vec![2], 0, 5), "the stack ends the tick's tries");
            let disabled = hopper_tick(game, lp, 12, false, &[4], &[3.5]);
            assert_eq!(disabled, (vec![2], 1, 0));
            let last = hopper_tick(game, lp, 14, true, &[5], &[]);
            assert_eq!(last, (vec![1], 0, 1), "the end of the tick adds none");
        });
    });
}

/// What using three minecarts on a rail did.
#[derive(Debug, PartialEq)]
struct Placed {
    carts: usize,
    left: u32,
    failed: bool,
    swung: bool,
}

const PLACED: Placed = Placed {
    carts: 1,
    left: 2,
    failed: false,
    swung: true,
};
const PLACED_IN_CREATIVE: Placed = Placed { left: 3, ..PLACED };
const BLOCKED: Placed = Placed {
    carts: 0,
    left: 3,
    failed: true,
    swung: false,
};

/// Use three minecarts on a rail of `shape` at (`x`, 64, `z`) with another cart at that block's corner plus `other`.
fn use_minecart(
    game: &mut ServerGame<'_>,
    lp: &mut ServerTurn,
    at: [i32; 2],
    creative: bool,
    shape: &str,
    other: Vec3,
) -> Placed {
    let stack = ItemStack::new("minecraft:minecart", 3);
    use_minecart_stack(game, lp, at, creative, shape, other, stack)
}

/// [`use_minecart`] with `stack` in the hand.
fn use_minecart_stack(
    game: &mut ServerGame<'_>,
    lp: &mut ServerTurn,
    [x, z]: [i32; 2],
    creative: bool,
    shape: &str,
    other: Vec3,
    stack: ItemStack,
) -> Placed {
    let pos = [x, 64, z];
    set_block(game, lp, pos, "minecraft:rail", &[("shape", shape)]);
    let corner = Vec3::new(f64::from(x), 64.0, f64::from(z));
    let at = corner.add_vector(other);
    admit(game, lp, Minecart::new(CartKind::Chest, at), at, Vec3::ZERO);
    let carts = lp.common.lv.bodies.carts.iter().count();
    lp.common.pl.creative = creative;
    *game.held_mut(&mut lp.common) = Some(stack);
    let hit = Hit {
        pos,
        face: [0, 1, 0],
        point: [corner.x + 0.5, 64.125, corner.z + 0.5],
        inside: false,
    };
    game.server.forced_hit = Some(hit);
    game.server.guest_use = Some(GuestUse::on_block(Hand::Main));
    let swings = lp.common.pl.swings_started;
    let ended = game
        .with_player_actor(lp, |g, lp| g.use_hand(lp, Some(&hit)))
        .unwrap();
    assert!(ended, "the use ends the click either way");
    Placed {
        carts: lp.common.lv.bodies.carts.iter().count() - carts,
        left: game.held(&lp.common).map_or(0, |stack| stack.count),
        failed: game.server.use_failed,
        swung: lp.common.pl.swings_started != swings,
    }
}

/// With the experiment on, a minecart item fails where the new cart's box, already snapped to the rail, meets another cart's, in creative too, and stays in the hand. Without it, carts stack.
#[test]
#[ignore = "daily"]
fn a_minecart_item_fails_on_a_rail_another_cart_is_on() {
    with_resident_game(|game| {
        game.with_turn(|game, lp| {
            let on_rail = Vec3::new(0.5, 0.0625, 0.5);
            let flat = "north_south";
            let old = use_minecart(game, lp, [1, 1], false, flat, on_rail);
            assert_eq!(old, PLACED);
            let old = use_minecart(game, lp, [5, 1], true, flat, on_rail);
            assert_eq!(old, PLACED_IN_CREATIVE);

            with_new_minecarts(game);
            let survival = use_minecart(game, lp, [9, 1], false, flat, on_rail);
            assert_eq!(survival, BLOCKED);
            let creative = use_minecart(game, lp, [13, 1], true, flat, on_rail);
            assert_eq!(creative, BLOCKED);
            let next_rail = Vec3::new(0.5, 0.0625, 1.5);
            let beside = use_minecart(game, lp, [1, 5], false, flat, next_rail);
            assert_eq!(beside, PLACED);
            // The flat rail's box is 0.1 to 0.8 above the block, the slope's 0.6 to 1.3, and the curve's is centered at 0.75.
            for (x, shape, blocked, free) in [
                (1, flat, [0.5, 0.78, 0.5], [0.5, 0.81, 0.5]),
                (5, "ascending_east", [0.5, 1.28, 0.5], [0.5, 1.31, 0.5]),
                (9, "south_east", [1.7, 0.1, 0.75], [1.75, 0.1, 0.75]),
            ] {
                for (z, [dx, dy, dz], expected) in [(9, blocked, BLOCKED), (13, free, PLACED)] {
                    let other = Vec3::new(dx, dy, dz);
                    let placed = use_minecart(game, lp, [x, z], false, shape, other);
                    assert_eq!(placed, expected, "{shape} with a cart at {other:?}");
                }
            }
        });
    });
}

/// The overlap test is on the cart the item's `minecraft:entity_data` configured: data that moves it into another cart refuses the use and leaves no entity, data that moves it clear of the one on the clicked rail places it.
#[test]
#[ignore = "daily"]
fn a_minecart_items_entity_data_decides_what_the_new_cart_overlaps() {
    with_resident_game(|game| {
        game.with_turn(|game, lp| {
            with_new_minecarts(game);
            let on_rail = Vec3::new(0.5, 0.0625, 0.5);
            let away = Vec3::new(4.5, 0.0625, 0.5);
            for (z, other, dx, expected) in [
                (1, away, 4.5, BLOCKED),
                (5, on_rail, 4.5, PLACED),
                (9, away, 0.5, PLACED),
            ] {
                let mut stack = ItemStack::new("minecraft:minecart", 3);
                let data = format!(
                    r#"{{id:"minecraft:minecart",Pos:[{}d,64.0625d,{}d]}}"#,
                    1.0 + dx,
                    f64::from(z) + 0.5
                );
                let data = sunrise_core::nbt::parse_snbt(&data).unwrap().0;
                stack
                    .data_mut()
                    .set_other("minecraft:entity_data", Some(data));
                let before = game.server.next_entity;
                let placed =
                    use_minecart_stack(game, lp, [1, z], false, "north_south", other, stack);
                assert_eq!(placed, expected, "moved to {dx} with a cart at {other:?}");
                // One id for the other cart, one for the candidate, refused or not.
                assert_eq!(game.server.next_entity, before + 2);
                let id = EntityId::new(before + 2).unwrap();
                assert_eq!(lp.common.lv.store.by_id(id).is_some(), expected == PLACED);
            }
        });
    });
}

/// The entities [`CartWatch`] heard cross into a section, and the joins it heard with where each entity stood.
static HEARD: std::sync::Mutex<(Vec<u32>, Vec<(u32, [f64; 3])>)> =
    std::sync::Mutex::new((Vec::new(), Vec::new()));

/// Hears section crossings and joins.
struct CartWatch;

#[mod_api::__subscriptions]
impl mod_api::Hooks for CartWatch {
    fn entity_entering_section(
        &self,
        _: mod_api::HostSide<'_>,
        event: &mut mod_api::EntityEnteringSectionEvent,
    ) {
        HEARD.lock().unwrap().0.push(event.entity.id().get());
    }
    fn entity_join_level(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::EntityJoinLevelEvent<'_>,
    ) -> mod_api::Flow {
        let at = event.subject.position(host).expect("a joining entity");
        HEARD.lock().unwrap().1.push((event.subject.id().get(), at));
        mod_api::Flow::Continue
    }
}

/// The cases of [`a_minecart_items_data_crosses_no_section_before_the_cart_joins`].
fn place_carts_a_section_up(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
    with_new_minecarts(game);
    let occupants = |lp: &ServerTurn| {
        let (low, high) = (SectionPos::new(0, 4, 0), SectionPos::new(0, 5, 0));
        lp.common
            .lv
            .store
            .sections()
            .iter_sections_in_box(low, high)
            .len()
    };
    let above = Vec3::new(0.5, 20.0, 0.5);
    for (z, other, expected) in [
        (1, above, BLOCKED),
        (5, Vec3::new(4.5, 0.0625, 0.5), PLACED),
    ] {
        let mut stack = ItemStack::new("minecraft:minecart", 3);
        let to = [1.5, 84.0, f64::from(z) + 0.5];
        let data = format!("{{id:\"minecraft:minecart\",Pos:{to:?}}}");
        let data = sunrise_core::nbt::parse_snbt(&data).unwrap().0;
        stack
            .data_mut()
            .set_other("minecraft:entity_data", Some(data));
        game.native_joins_skip(lp);
        *HEARD.lock().unwrap() = Default::default();
        let before = occupants(lp);
        let placed = use_minecart_stack(game, lp, [1, z], false, "north_south", other, stack);
        assert_eq!(placed, expected);
        let id = game.server.next_entity;
        assert_eq!(occupants(lp), before + 1 + placed.carts, "the other cart's");
        let filed = &game.native_lifecycle.entity_sections.filed;
        assert!(placed == PLACED || !filed.contains_key(&id));
        game.native_joins_flush(lp, false, 0);
        let (crossed, mut joined) = std::mem::take(&mut *HEARD.lock().unwrap());
        assert!(!crossed.contains(&id), "{crossed:?}");
        joined.retain(|(joining, _)| *joining == id);
        let joins = if placed == PLACED {
            vec![(id, to)]
        } else {
            vec![]
        };
        assert_eq!(joined, joins);
    }
}

/// `AbstractMinecart.createMinecart` configures and snaps a cart no level holds: item data that puts it in the section above is no crossing. A refused cart leaves the section index as it was, a placed one joins once, where it ends up.
#[test]
#[ignore = "daily"]
fn a_minecart_items_data_crosses_no_section_before_the_cart_joins() {
    const NAME: &str = "game::minecart_improvements_tests::a_minecart_items_data_crosses_no_section_before_the_cart_joins";
    if run_fresh_cases(NAME, "SUNRISE_NEW_CART_SECTION_CHILD", &["placed"]) {
        return;
    }
    let mods: mod_api::Mods =
        vec![mod_api::ModEntry::new("cart_watch", Box::new(CartWatch))].into();
    mod_platform::testing::with_mods(mods, || {
        with_resident_game(|game| game.with_turn(place_carts_a_section_up));
    });
}

/// Put a dispenser at `pos` facing south, holding a minecart.
fn set_minecart_dispenser(game: &ServerGame<'_>, lp: &mut ServerTurn, pos: [i32; 3]) {
    let facing = [("facing", "south")];
    set_block(game, lp, pos, "minecraft:dispenser", &facing);
    let mut slots = vec![None; 9];
    slots[0] = Some(ItemStack::new("minecraft:minecart", 1));
    lp.common
        .lv
        .world
        .block_entities
        .insert(pos.into(), BlockEntity::Chest(slots));
}

/// The newest cart stands at `expected.0` from the corner of the rail at `rail`, with the yaw and pitch `expected.1`.
fn assert_new_cart(
    game: &ServerGame<'_>,
    lp: &ServerTurn,
    rail: [i32; 3],
    expected: ([f64; 3], [f32; 2]),
    shape: &str,
) {
    let store = &lp.common.lv.store;
    let carts = lp.common.lv.bodies.carts.iter();
    let base = carts
        .filter_map(|(key, _)| store.base(key))
        .find(|base| base.id.get() == game.server.next_entity)
        .expect("a new cart");
    let [x, y, z] = expected.0;
    let at = Vec3::new(
        f64::from(rail[0]) + x,
        f64::from(rail[1]) + y,
        f64::from(rail[2]) + z,
    );
    assert!(
        base.position().distance(at) < 1.0e-9,
        "{shape}: {:?} is not {at:?}",
        base.position()
    );
    assert_eq!([base.yaw, base.pitch], expected.1, "{shape}");
}

/// With the experiment on, `AbstractMinecart.createMinecart` puts a new cart on its rail, turned along it, before the cart is in the level: no tick is needed. Without it, the cart stays where the item or the dispenser put it, unturned. The dispensers' values are a vanilla 26.3 server's.
#[test]
#[ignore = "daily"]
fn a_new_minecart_starts_on_its_rail_with_the_experiment_on() {
    with_resident_game(|game| {
        game.with_turn(|game, lp| {
            let shapes = [
                ("north_south", 0.1, [0.5, 0.1, 0.625], [270.0, 0.0]),
                ("east_west", 0.1, [0.5, 0.1, 0.5], [0.0, 0.0]),
                ("ascending_east", 0.6, [0.5, 0.6, 0.5], [0.0, -45.0]),
                ("ascending_west", 0.6, [0.5, 0.6, 0.5], [0.0, 45.0]),
                ("ascending_north", 0.6, [0.5, 0.725, 0.625], [90.0, -45.0]),
                ("ascending_south", 0.6, [0.5, 0.475, 0.625], [270.0, -45.0]),
                ("south_east", 0.1, [0.6875, 0.1, 0.8125], [225.0, 0.0]),
                ("south_west", 0.1, [0.3125, 0.1, 0.8125], [315.0, 0.0]),
                ("north_west", 0.1, [0.1875, 0.1, 0.3125], [45.0, 0.0]),
                ("north_east", 0.1, [0.8125, 0.1, 0.3125], [135.0, 0.0]),
            ];
            let placed_shapes = [
                ("north_south", 0.0625, [0.5, 0.1, 0.5], [270.0, 0.0]),
                ("ascending_south", 0.5625, [0.5, 0.6, 0.5], [270.0, -45.0]),
                ("south_east", 0.0625, [0.75, 0.1, 0.75], [225.0, 0.0]),
            ];
            for improved in [false, true] {
                if improved {
                    with_new_minecarts(game);
                }
                let z = if improved { 8 } else { 1 };
                for (x, (shape, y, snapped, turned)) in (0..).zip(shapes) {
                    let rail = [x, 64, z + 1];
                    set_block(game, lp, rail, "minecraft:rail", &[("shape", shape)]);
                    set_minecart_dispenser(game, lp, [x, 64, z]);
                    let state = lp.common.lv.world.block(x, 64, z);
                    game.dispense_from(lp, BlockPos::new(x, 64, z), state)
                        .unwrap();
                    let expected = if improved {
                        (snapped, turned)
                    } else {
                        ([0.5, y, 0.625], [0.0, 0.0])
                    };
                    assert_new_cart(game, lp, rail, expected, shape);
                }
                for (x, (shape, y, snapped, turned)) in (0..).step_by(4).zip(placed_shapes) {
                    let away = Vec3::new(2.5, 0.0625, 0.5);
                    let placed = use_minecart(game, lp, [x, z + 4], false, shape, away);
                    assert_eq!(placed, PLACED);
                    let expected = if improved {
                        (snapped, turned)
                    } else {
                        ([0.5, y, 0.5], [0.0, 0.0])
                    };
                    assert_new_cart(game, lp, [x, 64, z + 4], expected, shape);
                }
            }
        });
    });
}

/// `MinecartDispenseItemBehavior` has no overlap test, with the experiment or without.
#[test]
#[ignore = "daily"]
fn a_dispenser_stacks_minecarts_with_the_experiment_on() {
    with_resident_game(|game| {
        game.with_turn(|game, lp| {
            with_new_minecarts(game);
            set_block(game, lp, [4, 64, 4], "minecraft:rail", &[]);
            let at = Vec3::new(4.5, 64.1, 4.5);
            admit(
                game,
                lp,
                Minecart::new(CartKind::Rideable, at),
                at,
                Vec3::ZERO,
            );
            set_minecart_dispenser(game, lp, [4, 64, 3]);
            let pos = BlockPos::new(4, 64, 3);
            let state = lp.common.lv.world.block(4, 64, 3);
            game.dispense_from(lp, pos, state).unwrap();
            assert_eq!(lp.common.lv.bodies.carts.iter().count(), 2);
        });
    });
}
