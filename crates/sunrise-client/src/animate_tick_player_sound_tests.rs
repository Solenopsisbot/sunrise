//! `ClientLevel.playPlayerSound` from the animate tick: dry grass over desert ground.
use super::*;
use crate::particles::PlayerSound;

#[test]
#[ignore = "daily"]
fn dry_grass_binds_its_sound_to_the_player_with_a_level_random_seed() {
    let root = crate::prepared_test_root::prepared_root(&[]);
    let assets = crate::assets::Assets::load(&root).unwrap();
    let facts = BlockFacts::load(&root, assets.registry).unwrap();
    let collision = crate::collisions::load(&root, assets.registry).unwrap();
    let tables = AnimateTables::load(&root, assets.registry, &assets.block_tags).unwrap();
    let biomes = Biomes::load(&sunrise_assets::resource_source::ResourceRoot::directory(
        root.clone(),
    ))
    .unwrap();
    let state = |name: &str| assets.registry.default_state(name).unwrap();
    let at = [8, 64, 8];
    let run = |grass, ground: [&str; 2], provider: i64| {
        let mut world = World::new(facts.air, 0);
        world
            .chunks
            .insert((0, 0), Arc::new(crate::chunk::Chunk::empty(0, 0)));
        world.set(8, 64, 8, state(grass)).unwrap();
        world.set(8, 63, 8, state(ground[0])).unwrap();
        world.set(8, 62, 8, state(ground[1])).unwrap();
        let ctx = AnimateContext {
            enchant_power: &EnchantPower::default(),
            world: &world,
            facts: &facts,
            collision: &collision,
            biomes: &biomes,
            registry: assets.registry,
            raining_at: &|_| false,
            height_no_leaves: &|_| 0,
            firefly_bush_sounds: false,
            creaking_active: false,
            sky_darken: 0,
            marker: None,
            ambient_particles: None,
            model_offset: &|_, _, _| None,
            gateway_particles: &|_, _| 0,
            thundering: false,
            ultrawarm: false,
            game_time: 0,
            block_parts: None,
        };
        let mut engine = ParticleEngine::new(
            &sunrise_assets::resource_source::ResourceSource::directory(root.clone()),
            &Default::default(),
            &Default::default(),
        );
        engine.seed_randoms(provider, 777, 0);
        // A radius of 1 always picks the centre, after its six draws.
        do_animate_tick(&tables, &mut engine, &ctx, at, 1, true);
        assert!(
            engine.sounds.is_empty(),
            "nothing plays at a fixed position"
        );
        let level = engine.level_random().state();
        (engine.player_sounds, level)
    };
    let rolls = |seed: &i64| LegacyRandom::new(*seed).next_int_bound(200).unwrap() == 0;
    let hit = (0..).find(rolls).unwrap();
    let miss = (0..).find(|seed| !rolls(seed)).unwrap();
    let mut level = LegacyRandom::new(777);
    for _ in 0..6 {
        level.next_int_bound(1).unwrap();
    }
    let silent = (Vec::new(), level.state());
    let sound = PlayerSound {
        event: "minecraft:block.dry_grass.ambient",
        source: AMBIENT,
        volume: 1.0,
        pitch: 1.0,
        seed: level.next_long(),
    };
    let heard = (vec![sound], level.state());
    let sand = ["minecraft:sand"; 2];
    for grass in ["minecraft:short_dry_grass", "minecraft:tall_dry_grass"] {
        assert_eq!(run(grass, sand, hit), heard, "{grass}");
        assert_eq!(run(grass, sand, miss), silent, "{grass}: the roll fails");
        let shallow = ["minecraft:sand", "minecraft:stone"];
        assert_eq!(run(grass, shallow, hit), silent, "{grass}: shallow sand");
    }
}
