//! An item a mod raised to 500 per stack through `modify_default_components` keeps 500 in the
//! player's inventory, chests, barrels and hoppers and across a world save, close and reopen;
//! the one-item containers still take one, and the other items keep vanilla's `1..=99`.
use mod_api::{DataLoadContext, Hooks, ModEntry, ModifyDefaultComponentsEvent, Mods};
use std::path::Path;
use std::time::{Duration, Instant};
use sunrise_core::{geometry::Vec3, nbt::Tag};
use sunrise_gameplay::game::{
    ServerGame,
    native_entity_refs::tests::{run_fresh_cases, with_game_at},
    server_side::ServerTurn,
    world_loading::WorldRequest,
};
use sunrise_gameplay_common::game::native_data_bound::tests::install_default_component_loads;
use sunrise_items::items::ItemStack;
use sunrise_level::containers::BlockEntity;
use sunrise_sim::motion::PlayerMotion;

const SEEDS: &str = "minecraft:wheat_seeds";
const RAISED: [&str; 3] = [SEEDS, "minecraft:book", "minecraft:music_disc_13"];

type Pos = (i32, i32, i32);
const CHEST: Pos = (6, 100, 8);
/// Pulls from [`ABOVE`] and pushes nowhere.
const PULLER: Pos = (8, 100, 8);
const ABOVE: Pos = (8, 101, 8);
/// Pushes east into [`BARREL`].
const PUSHER: Pos = (10, 100, 8);
const BARREL: Pos = (11, 100, 8);

struct Raise;
#[mod_api::__subscriptions]
impl Hooks for Raise {
    fn modify_default_components(
        &self,
        _: &dyn DataLoadContext,
        event: &mut ModifyDefaultComponentsEvent<'_>,
    ) {
        if RAISED.contains(&event.item) {
            event
                .components
                .insert("minecraft:max_stack_size".into(), serde_json::json!(500));
        }
    }
}

fn request(world: &Path, create: bool) -> WorldRequest {
    let rules = std::sync::Arc::new(sunrise_game_data::gamerules::RuleRegistry::vanilla());
    let options = sunrise_sim::world_options::WorldOptions {
        world_type: sunrise_sim::save::WorldPreset::Flat,
        rules: sunrise_game_data::gamerules::GameRules::with_registry(rules.clone(), &[]),
        ..Default::default()
    };
    let mut request = WorldRequest::new(
        "raised",
        Some("raised"),
        Some(1),
        true,
        create.then_some(&options),
        rules,
    )
    .unwrap();
    request.save_root = world.to_owned();
    request
}

fn load_chunk(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
    if !lp.common.lv.world.chunks.contains_key(&(0, 0)) {
        assert!(
            game.run_command(lp, "forceload add 8 8")
                || game.run_command(lp, "forceload query 8 8")
        );
    }
    let deadline = Instant::now() + Duration::from_secs(120);
    while !lp.common.lv.world.chunks.contains_key(&(0, 0)) {
        assert!(Instant::now() < deadline, "chunk (0, 0) did not load");
        lp.lv.streaming.wait(Duration::from_millis(5));
        game.server_update_world(lp);
    }
}

/// The items and counts of the first two slots at `pos`.
fn held(lp: &ServerTurn, pos: Pos) -> [Option<(String, u32)>; 2] {
    let Some(BlockEntity::Chest(slots)) = lp.common.lv.world.block_entities.get(&pos) else {
        panic!("no plain inventory at {pos:?}");
    };
    [0, 1].map(|slot| counted(slots[slot].as_ref()))
}

fn counted(stack: Option<&ItemStack>) -> Option<(String, u32)> {
    stack.map(|s| (s.item.to_string(), s.count))
}

fn seeds(count: u32) -> Option<(String, u32)> {
    Some((SEEDS.into(), count))
}

fn assert_stored(lp: &ServerTurn) {
    assert_eq!(
        held(lp, CHEST),
        [seeds(500), Some(("minecraft:stone".into(), 1))],
        "a vanilla item's count of 100 is out of range and reads as one"
    );
    assert_eq!(held(lp, PULLER), [seeds(500), seeds(1)]);
    assert_eq!(held(lp, BARREL), [seeds(500), seeds(1)]);
    assert_eq!(counted(lp.common.pl.inventory[0].as_ref()), seeds(500));
    assert_eq!(counted(lp.common.pl.inventory[1].as_ref()), seeds(100));
}

fn assert_capacities(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
    let capacity = |pos: Pos, stack: &ItemStack| {
        let containers = game.containers(lp);
        containers.capacity(&containers.view(pos, false).unwrap(), 0, stack)
    };
    for (x, item) in [
        (2, SEEDS),
        (3, "minecraft:book"),
        (4, "minecraft:music_disc_13"),
    ] {
        assert_eq!(
            capacity((x, 100, 8), &ItemStack::new(item, 500)),
            1,
            "{item}"
        );
    }
    assert_eq!(capacity(CHEST, &ItemStack::new(SEEDS, 500)), 500);
    let sized = |item: &str, size: i32| {
        let mut stack = ItemStack::new(item, 1);
        stack
            .data_mut()
            .set_other("minecraft:max_stack_size", Some(Tag::Int(size)));
        stack
    };
    assert_eq!(capacity(CHEST, &sized(SEEDS, 200)), 200);
    assert_eq!(capacity(CHEST, &sized("minecraft:stone", 99)), 99);
}

#[test]
#[ignore = "daily"]
fn a_raised_stack_survives_containers_and_a_world_reopen() {
    if run_fresh_cases(
        "cut_layout::game::server_side::machines::raised_stack_size_tests::a_raised_stack_survives_containers_and_a_world_reopen",
        "SUNRISE_RAISED_STACK_CHILD",
        &["game"],
    ) {
        return;
    }
    install_default_component_loads();
    let mods: Mods = vec![ModEntry::new("raised_stack", Box::new(Raise))].into();
    mod_platform::__private::install(mods);
    let root = crate::prepared_test_root::prepared_root(&[]);
    let saves = tempfile::tempdir().unwrap();

    with_game_at(root.clone(), |game| {
        game.with_turn(|game, lp| {
            game.load_world(lp, request(saves.path(), true)).unwrap();
            game.set_allow_commands(true);
            load_chunk(game, lp);
            game.hold_console_body(
                lp,
                Box::new(PlayerMotion::new(game.motion, Vec3::new(8.5, 110.0, 8.5))),
            );
            lp.common.pl.inventory.fill(None);
            assert!(game.run_command(lp, &format!("give @s {SEEDS} 600")));

            let slot = |slot: u8, id: &str, count: u32| {
                format!("{{Slot:{slot}b,id:\"{id}\",count:{count}}}")
            };
            for ((x, y, z), block) in [
                ((2, 100, 8), "composter".to_owned()),
                ((3, 100, 8), "chiseled_bookshelf".to_owned()),
                ((4, 100, 8), "jukebox".to_owned()),
                (
                    CHEST,
                    format!(
                        "chest{{Items:[{},{}]}}",
                        slot(0, SEEDS, 500),
                        slot(1, "minecraft:stone", 100)
                    ),
                ),
                (ABOVE, format!("barrel{{Items:[{}]}}", slot(0, SEEDS, 2))),
                (
                    PULLER,
                    format!("hopper[facing=down]{{Items:[{}]}}", slot(0, SEEDS, 499)),
                ),
                (BARREL, format!("barrel{{Items:[{}]}}", slot(0, SEEDS, 499))),
                (
                    PUSHER,
                    format!("hopper[facing=east]{{Items:[{}]}}", slot(0, SEEDS, 2)),
                ),
            ] {
                assert!(game.run_command(lp, &format!("setblock {x} {y} {z} {block}")));
            }
            let start = game.level_data.game_time;
            for elapsed in 1..=9 {
                game.level_data.game_time = start + elapsed;
                game.tick_hopper(lp, PULLER);
                game.tick_hopper(lp, PUSHER);
            }
            assert_stored(lp);
            assert_capacities(game, lp);
            game.save_game(lp).unwrap();
        });
    });

    // A new game on the same folder: nothing of the first one is in memory.
    with_game_at(root, |game| {
        game.with_turn(|game, lp| {
            game.load_world(lp, request(saves.path(), false)).unwrap();
            game.set_allow_commands(true);
            load_chunk(game, lp);
            assert_stored(lp);
        });
    });
}
