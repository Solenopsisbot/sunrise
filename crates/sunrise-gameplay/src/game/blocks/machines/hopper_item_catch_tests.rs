//! `HopperBlock.entityInside` and `HopperBlockEntity.suckInItems` over item entities: an item with
//! `noPhysics` is not affected by blocks (`Entity.isAffectedByBlocks`), while the suck area takes any live item.
use super::*;
use crate::game::native_entity_refs::tests::{prepare_entity_ticking_neighborhood, with_game_at};
use crate::game::server_side::ServerTurn;
use sunrise_core::{
    position::ChunkPos,
    random::{EntityRandom, LegacyRandom},
};
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;

const LOWER: Pos = (8, 199, 8);
const COAL: &str = r#"{Item:{id:"minecraft:coal",count:9},PickupDelay:0s}"#;

/// A server level that ticks entities in chunk (0, 0), with no player.
fn with_level(test: impl FnOnce(&mut ServerGame<'_>, &mut ServerTurn)) {
    let root = crate::prepared_test_root::prepared_root(&[
        sunrise_core::prepared_test_support::SERVER_INPUTS,
        sunrise_core::prepared_test_support::WORLDGEN_INPUTS,
    ]);
    with_game_at(root, |game| {
        game.options.dedicated = Some(Vec::new());
        game.with_turn(|game, lp| {
            prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
            game.build_registries();
            run(game, lp, "forceload add 0 0");
            game.sync_tick_chunks(lp);
            assert!(game.entity_ticking_area(lp)(8, 8));
            test(game, lp);
        });
    });
}

fn run(game: &mut ServerGame<'_>, lp: &mut ServerTurn, command: &str) {
    assert!(
        game.as_console(lp, |g, lp| g.run_command(lp, command)),
        "{command}"
    );
}

/// Summon nine coal at `at`; its store key.
fn summon_coal(game: &mut ServerGame<'_>, lp: &mut ServerTurn, at: [f64; 3]) -> EntityKey {
    let before: Vec<EntityKey> = lp.common.lv.bodies.items.iter().map(|(k, _)| k).collect();
    game.summon_with_nbt(lp, "minecraft:item", at, COAL)
        .unwrap()
        .expect("the summoned item");
    let mut keys = lp.common.lv.bodies.items.iter().map(|(k, _)| k);
    keys.find(|k| !before.contains(k)).expect("a new item")
}

/// Seed the item's random so that its first `moveTowardsClosestSpace` lifts it only 0.12 blocks,
/// which leaves its box in the lower hopper's bowl when `entityInside` would run.
fn seed_slow_escape(lp: &mut ServerTurn, item: EntityKey) {
    *lp.common.lv.store.random_mut(item).unwrap() = EntityRandom::own(LegacyRandom::new(4096));
}

/// One tick of the entities, then of the block entities.
fn tick(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
    tick_entities(game, lp);
    game.level_data.game_time += 1;
    game.tick_block_entities(lp).unwrap();
}

/// The entity phase alone: the items' ticks and their `entityInside`.
fn tick_entities(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
    game.server.ticked_entities_through = u32::MAX;
    game.tick_entities_walk(lp, true).unwrap();
    game.hoppers_catch_items(lp);
}

fn no_physics(lp: &ServerTurn, item: EntityKey) -> bool {
    let base = lp.common.lv.store.base(item).expect("the item is live");
    base.flags.contains(BaseFlags::NO_PHYSICS)
}

fn count(lp: &ServerTurn, pos: Pos, item: &str) -> u32 {
    match lp.common.lv.world.block_entities.get(&pos) {
        Some(BlockEntity::Chest(items)) => items
            .iter()
            .flatten()
            .filter(|stack| &*stack.item == item)
            .map(|stack| stack.count)
            .sum(),
        _ => panic!("no container at {pos:?}"),
    }
}

/// The item's top is in the upper hopper's spout, so it has `noPhysics` from its first tick and rises
/// through both blocks. Its seeded climb never ends a tick wholly inside the upper hopper's bowl,
/// where vanilla catches it too.
#[test]
#[ignore = "daily"]
fn an_item_stuck_between_two_hoppers_is_not_caught() {
    with_level(|game, lp| {
        run(game, lp, "setblock 8 199 8 hopper[facing=down]");
        run(game, lp, "setblock 8 200 8 hopper[facing=down]");
        run(
            game,
            lp,
            "setblock 8 201 8 chest{Items:[{Slot:0b,id:\"minecraft:stone\",count:3}]}",
        );
        let coal = summon_coal(game, lp, [8.5, 199.8, 8.5]);
        seed_slow_escape(lp, coal);
        tick(game, lp);
        assert_eq!(count(lp, LOWER, "minecraft:coal"), 0);
        assert!(no_physics(lp, coal), "the item is in the upper spout");
        let feet = lp.common.lv.store.base(coal).unwrap().position().y;
        assert!(feet < 200.0, "still in the lower bowl: {feet}");
        for _ in 0..60 {
            tick(game, lp);
        }
        assert_eq!(count(lp, LOWER, "minecraft:stone"), 3);
        assert_eq!(count(lp, LOWER, "minecraft:coal"), 0);
        assert_eq!(count(lp, (8, 200, 8), "minecraft:coal"), 0);
        assert_eq!(lp.common.lv.bodies.items.get(coal).unwrap().stack.count, 9);
        assert!(!no_physics(lp, coal), "it came to rest on the chest");
    });
}

/// `HopperBlock.entityInside`: an item clear of the bowl's floor, its walls and the chest above is
/// caught in the entity phase, though the container above stops `suckInItems` from taking items.
#[test]
#[ignore = "daily"]
fn an_item_free_in_the_bowl_is_caught_under_a_container() {
    with_level(|game, lp| {
        run(game, lp, "setblock 8 199 8 hopper[facing=down]");
        run(game, lp, "setblock 8 200 8 chest");
        let coal = summon_coal(game, lp, [8.5, 199.7, 8.5]);
        game.tick_hopper(lp, LOWER);
        assert_eq!(
            count(lp, LOWER, "minecraft:coal"),
            0,
            "nothing is sucked in"
        );
        tick_entities(game, lp);
        assert_eq!(count(lp, LOWER, "minecraft:coal"), 9);
        let gone = lp.common.lv.store.base(coal);
        assert!(gone.is_none_or(|base| base.is_removed()));
    });
}

/// `HopperBlockEntity.suckInItems` asks only for a live item in the suck area: one stuck in the
/// hopper's rim is passed over by `entityInside` and taken by the hopper's own tick.
#[test]
#[ignore = "daily"]
fn an_open_hopper_sucks_in_an_item_stuck_in_its_rim() {
    with_level(|game, lp| {
        run(game, lp, "setblock 8 199 8 hopper[facing=down]");
        let coal = summon_coal(game, lp, [8.2, 199.8, 8.5]);
        seed_slow_escape(lp, coal);
        tick_entities(game, lp);
        assert_eq!(count(lp, LOWER, "minecraft:coal"), 0);
        assert!(no_physics(lp, coal), "the item is in the rim");
        game.tick_hopper(lp, LOWER);
        assert_eq!(count(lp, LOWER, "minecraft:coal"), 9);
    });
}

/// `entityInside` runs in the item's own tick: an item that has not ticked yet is never caught,
/// whatever its id (four in a row cover the resting cadence).
#[test]
#[ignore = "daily"]
fn an_item_is_not_caught_before_its_first_tick() {
    with_level(|game, lp| {
        for x in [2, 5, 8, 11] {
            run(game, lp, &format!("setblock {x} 199 8 hopper[facing=down]"));
            run(game, lp, &format!("setblock {x} 200 8 chest"));
            summon_coal(game, lp, [f64::from(x) + 0.5, 199.7, 8.5]);
        }
        game.hoppers_catch_items(lp);
        for x in [2, 5, 8, 11] {
            assert_eq!(count(lp, (x, 199, 8), "minecraft:coal"), 0, "x = {x}");
        }
        tick_entities(game, lp);
        for x in [2, 5, 8, 11] {
            assert_eq!(count(lp, (x, 199, 8), "minecraft:coal"), 9, "x = {x}");
        }
    });
}
