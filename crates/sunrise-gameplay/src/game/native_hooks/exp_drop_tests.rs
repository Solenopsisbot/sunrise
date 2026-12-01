//! `exp_drop` hands a part the level's own random (`IBlockExtension.getExpDrop` sampling
//! `level.getRandom()`), so a port's ore experience keeps Java's odds and the draw's place in the
//! tick (#7747).
use crate::game::native_entity_refs::tests::with_game;
use mod_api::{BlockPart, ExpDropEvent, Hooks, LevelHost, ModEntry, Mods, Registrar};
use sunrise_core::position::BlockPos;
use sunrise_core::random::{LegacyRandom, LevelRandom, RandomSource};
use sunrise_gameplay_common::game::GameGameExt1;

/// Samples the block's experience the way Mekanism's `BlockOre` does, two `nextInt(4)` draws that
/// land on the level's stream, and reports both so a misplaced or repeated draw shows.
struct Draw;
#[mod_api::sunrise_part]
impl BlockPart for Draw {
    fn exp_drop(&self, _: &dyn LevelHost, event: &mut ExpDropEvent<'_>) -> Option<i32> {
        let first = event.random.next_int_bound(4);
        let second = event.random.next_int_bound(4);
        Some(first.wrapping_mul(10).wrapping_add(second))
    }
}

struct Sample;
#[mod_api::__subscriptions]
impl Hooks for Sample {
    fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        let ore = r.block_key("minecraft:diamond_ore");
        r.block_part(ore, Draw);
    }
}

/// The next sample a part makes: the two draws in order, from any stream.
fn sample(random: &mut impl RandomSource) -> u32 {
    let first = random.next_int_bound(4).unwrap();
    let second = random.next_int_bound(4).unwrap();
    first.wrapping_mul(10).wrapping_add(second) as u32
}

#[test]
#[ignore = "daily"]
fn a_part_samples_experience_from_the_levels_own_stream() {
    let mods: Mods = vec![ModEntry::new("exp_drop_random", Box::new(Sample))].into();
    mod_platform::testing::with_mods(mods.clone(), || {
        sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
        with_game(|game| {
            game.options.dedicated = Some(Vec::new());
            game.world.chunks.insert(
                (0, 0),
                std::sync::Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)),
            );
            let ore = game
                .pack
                .assets
                .registry
                .default_state("minecraft:diamond_ore")
                .unwrap();
            let pos = BlockPos::new(1, 64, 1);
            // One break's experience: the whole drop path, as `Block.dropResources` runs it after
            // the removal, with no stacks for its positions to draw.
            let break_experience = |game: &mut crate::game::ServerGame<'_>| {
                game.with_level(|_, level, _| {
                    let block_entity = level.resident_block_entity(pos);
                    level.block_dropped(pos, ore, None, None, block_entity, Vec::new(), None)
                })
                .experience
            };
            game.world.random = LevelRandom::for_level(LegacyRandom::new(7));
            // The expected answers come from the level's seed through the engine's own
            // `LegacyRandom`, not from the game: the first break samples the first two draws, the
            // second break continues the same stream.
            let mut vanilla = LegacyRandom::new(7);
            let first = sample(&mut vanilla);
            let second = sample(&mut vanilla);
            assert_eq!(break_experience(game), first);
            assert_eq!(break_experience(game), second);
            // Both breaks left their draws on the stream the game keeps, and nothing else drew.
            assert_eq!(
                game.world.random.clone().next_int_bound(4).unwrap(),
                vanilla.next_int_bound(4).unwrap()
            );
        });
    });
}
