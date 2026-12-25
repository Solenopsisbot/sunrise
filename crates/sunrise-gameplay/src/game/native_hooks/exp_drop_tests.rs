//! `exp_drop` lends a block part the level's live random at the accepted drop phase (#7747, prepared resources).
use crate::game::native_entity_refs::tests::with_game_at;
use mod_api::{
    BlockPart, BreakBlockEvent, ExpDropEvent, Flow, Hooks, LevelHost, ModEntry, Mods, Registrar,
    ServerHost,
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use sunrise_core::geometry::Vec3;
use sunrise_core::position::{BlockPos, ChunkPos};
use sunrise_core::prepared_test_support::{SERVER_INPUTS, WORLDGEN_INPUTS};
use sunrise_core::random::{LegacyRandom, LevelRandom, RandomSource};
use sunrise_gameplay_common::game::GameGameExt1;
use sunrise_items::items::ItemStack;
use sunrise_level::chunk::Chunk;
use sunrise_sim::entities::ExperienceOrb;
use sunrise_sim::motion::PlayerMotion;

/// Samples two `nextInt(4)` draws from the level's random and records every emitted value.
#[derive(Clone, Default)]
struct Draw(Arc<Mutex<Vec<u32>>>);
#[mod_api::sunrise_part]
impl BlockPart for Draw {
    fn exp_drop(&self, _: &dyn LevelHost, event: &mut ExpDropEvent<'_>) -> Option<i32> {
        let first = event.random.next_int_bound(4);
        let second = event.random.next_int_bound(4);
        let value = first.wrapping_mul(10).wrapping_add(second);
        self.0.lock().unwrap().push(value.max(0) as u32);
        Some(value)
    }
}

struct Sample {
    draw: Draw,
    cancel: Arc<AtomicBool>,
}
#[mod_api::__subscriptions]
impl Hooks for Sample {
    fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        let ore = r.block_key("minecraft:diamond_ore");
        r.block_part(ore, self.draw.clone());
    }
    fn break_block(&self, _: &mut dyn ServerHost, _: &mut BreakBlockEvent<'_>) -> Flow {
        if self.cancel.load(Ordering::Relaxed) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }
}

/// The next sample a part makes: the two draws in order, from any stream.
fn sample(random: &mut impl RandomSource) -> u32 {
    let first = random.next_int_bound(4).unwrap();
    let second = random.next_int_bound(4).unwrap();
    first.wrapping_mul(10).wrapping_add(second) as u32
}

/// Vanilla `Block.popResource` item position around `pos` using three `next_double` draws.
fn vanilla_pop_position(random: &mut impl RandomSource, pos: [i32; 3]) -> Vec3 {
    let mut offset = || -0.25 + random.next_double() * 0.5;
    let half_height = f64::from(0.25f32) / 2.0;
    Vec3::new(
        f64::from(pos[0]) + 0.5 + offset(),
        f64::from(pos[1]) + 0.5 + offset() - half_height,
        f64::from(pos[2]) + 0.5 + offset(),
    )
}

#[test]
#[ignore = "daily"]
fn a_part_samples_experience_from_the_levels_own_stream() {
    let draw = Draw::default();
    let cancel = Arc::new(AtomicBool::new(false));
    let mods: Mods = vec![ModEntry::new(
        "exp_drop_random",
        Box::new(Sample { draw, cancel }),
    )]
    .into();
    let root = crate::prepared_test_root::prepared_root(&[SERVER_INPUTS, WORLDGEN_INPUTS]);
    mod_platform::testing::with_mods(mods.clone(), || {
        sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
        with_game_at(root, |game| {
            game.with_turn(|game, lp| {
                game.options.dedicated = Some(Vec::new());
                lp.common
                    .lv
                    .world
                    .chunks
                    .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                let ore = game
                    .pack
                    .assets
                    .registry
                    .default_state("minecraft:diamond_ore")
                    .unwrap();
                let pos = BlockPos::new(1, 64, 1);
                // One break's experience through `Block.dropResources` with no stacks to draw offsets.
                let break_experience =
                    |game: &mut crate::game::ServerGame<'_>,
                     lp: &mut crate::game::server_side::ServerTurn| {
                        game.with_level(lp, |_, level, _| {
                            let block_entity = level.resident_block_entity(pos);
                            level.block_dropped(
                                pos,
                                ore,
                                None,
                                None,
                                block_entity,
                                Vec::new(),
                                Default::default(),
                            )
                        })
                        .experience
                    };
                *lp.common.lv.world.random.get_mut() = LevelRandom::for_level(LegacyRandom::new(7));
                // Independent expected answers from `LegacyRandom::new(7)` across two consecutive breaks.
                let mut vanilla = LegacyRandom::new(7);
                let first = sample(&mut vanilla);
                let second = sample(&mut vanilla);
                assert_eq!(break_experience(game, lp), first);
                assert_eq!(break_experience(game, lp), second);
                // Both breaks left their draws on the stream the game keeps, and nothing else drew.
                assert_eq!(
                    lp.common
                        .lv
                        .world
                        .random
                        .get_mut()
                        .next_int_bound(4)
                        .unwrap(),
                    vanilla.next_int_bound(4).unwrap()
                );
            })
        });
    });
}

#[test]
#[ignore = "daily"]
fn a_player_break_samples_after_item_positions_and_skips_aborted_breaks() {
    let draw = Draw::default();
    let cancel = Arc::new(AtomicBool::new(false));
    let mods: Mods = vec![ModEntry::new(
        "exp_drop_player_random",
        Box::new(Sample {
            draw: draw.clone(),
            cancel: cancel.clone(),
        }),
    )]
    .into();
    let root = crate::prepared_test_root::prepared_root(&[SERVER_INPUTS, WORLDGEN_INPUTS]);
    mod_platform::testing::with_mods(mods.clone(), || {
        sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
        with_game_at(root, |game| {
            game.with_turn(|game, lp| {
                game.options.dedicated = Some(Vec::new());
                let mut body = PlayerMotion::new(game.motion, Vec3::new(1.5, 64.0, 2.5));
                body.ground.on_ground = true;
                lp.common.pl.player.set_live(body);
                lp.common.pl.creative = false;
                lp.common
                    .lv
                    .world
                    .chunks
                    .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                lp.common
                    .lv
                    .block_ticks
                    .add_empty_chunk(ChunkPos::new(0, 0))
                    .unwrap();
                let ore = game
                    .pack
                    .assets
                    .registry
                    .default_state("minecraft:diamond_ore")
                    .unwrap();
                let pos = [1, 64, 1];
                let pickaxe = ItemStack::new("minecraft:diamond_pickaxe", 1);

                // Accepted survival break: `popResource` draws item offsets before `exp_drop` samples.
                lp.common.lv.world.set(pos[0], pos[1], pos[2], ore).unwrap();
                *game.held_mut(&mut lp.common) = Some(pickaxe.clone());
                assert!(lp.common.lv.bodies.items.is_empty());
                assert!(lp.common.lv.bodies.orbs.is_empty());
                draw.0.lock().unwrap().clear();
                *lp.common.lv.world.random.get_mut() = LevelRandom::for_level(LegacyRandom::new(7));
                let mut vanilla = LegacyRandom::new(7);
                let expected_pos = vanilla_pop_position(&mut vanilla, pos);
                let expected_xp = sample(&mut vanilla);
                let mut remaining = expected_xp;
                while remaining > 0 {
                    let split = ExperienceOrb::split(remaining);
                    remaining -= split;
                    let _ = vanilla.next_int_bound(40).unwrap();
                }
                assert!(game.player_break_block(lp, pos, None).unwrap());
                assert_eq!(lp.common.lv.bodies.items.iter().len(), 1);
                let (key, item) = lp.common.lv.bodies.items.iter().next().unwrap();
                assert_eq!(&*item.stack.item, "minecraft:diamond");
                assert_eq!(
                    lp.common.lv.store.base(key).unwrap().position(),
                    expected_pos
                );
                assert_eq!(draw.0.lock().unwrap().as_slice(), &[expected_xp]);
                let orb_total: u32 = lp
                    .common
                    .lv
                    .bodies
                    .orbs
                    .iter()
                    .map(|(_, orb)| orb.value.max(0) as u32 * orb.count)
                    .sum();
                assert_eq!(orb_total, expected_xp);
                assert_eq!(
                    lp.common.lv.world.random.get_mut().next_int(),
                    vanilla.next_int()
                );

                // Canceled `break_block` must neither invoke `exp_drop` nor advance the level random.
                lp.common.lv.world.set(pos[0], pos[1], pos[2], ore).unwrap();
                *game.held_mut(&mut lp.common) = Some(pickaxe.clone());
                draw.0.lock().unwrap().clear();
                cancel.store(true, Ordering::Relaxed);
                *lp.common.lv.world.random.get_mut() =
                    LevelRandom::for_level(LegacyRandom::new(11));
                let mut untouched = LegacyRandom::new(11);
                assert!(!game.player_break_block(lp, pos, None).unwrap());
                assert_eq!(lp.common.lv.world.block(pos[0], pos[1], pos[2]), ore);
                assert!(draw.0.lock().unwrap().is_empty());
                assert_eq!(
                    lp.common.lv.world.random.get_mut().next_int(),
                    untouched.next_int()
                );
                cancel.store(false, Ordering::Relaxed);

                // Non-harvesting survival break (bare hand) must leave `exp_drop` and level random untouched.
                lp.common.lv.world.set(pos[0], pos[1], pos[2], ore).unwrap();
                *game.held_mut(&mut lp.common) = None;
                draw.0.lock().unwrap().clear();
                *lp.common.lv.world.random.get_mut() =
                    LevelRandom::for_level(LegacyRandom::new(13));
                let mut untouched = LegacyRandom::new(13);
                assert!(game.player_break_block(lp, pos, None).unwrap());
                assert!(draw.0.lock().unwrap().is_empty());
                assert_eq!(
                    lp.common.lv.world.random.get_mut().next_int(),
                    untouched.next_int()
                );

                // Creative break must leave `exp_drop` and level random untouched.
                lp.common.lv.world.set(pos[0], pos[1], pos[2], ore).unwrap();
                lp.common.pl.creative = true;
                *game.held_mut(&mut lp.common) = Some(pickaxe);
                draw.0.lock().unwrap().clear();
                *lp.common.lv.world.random.get_mut() =
                    LevelRandom::for_level(LegacyRandom::new(17));
                let mut untouched = LegacyRandom::new(17);
                assert!(game.player_break_block(lp, pos, None).unwrap());
                assert!(draw.0.lock().unwrap().is_empty());
                assert_eq!(
                    lp.common.lv.world.random.get_mut().next_int(),
                    untouched.next_int()
                );
            })
        });
    });
}
