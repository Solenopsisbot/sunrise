//! Regression tests for client fluid ambient ticks and drips (`Fluid.animateTick` / `Fluid.getDripParticle`).
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};
use sunrise_client_lib::{
    animate_tick::{AnimateContext, AnimateTables, EnchantPower, animate_scene, animate_tick},
    biome::Biomes,
    blocks::{BlockFacts, Fluid, RenderShape, StateFacts},
    chunk::Chunk,
    particles::{ParticleEngine, ParticleType as T},
    resource_source::ResourceSource,
    world::World,
};
use sunrise_core::nbt::Tag;
use sunrise_world::{
    DATA_VERSION,
    block_collision::BlockCollisionRegistry,
    chunk::BlockState,
    collision::CachedCollisionRegistry,
    registry::{BlockRegistry, BlockStateId},
};

struct FluidFixture<'a> {
    registry: &'a BlockRegistry,
    collision: BlockCollisionRegistry<'a>,
    facts: BlockFacts,
    biomes: Biomes,
    tables: AnimateTables,
    air: BlockStateId,
    stone: BlockStateId,
    water_source: BlockStateId,
    water_flowing: BlockStateId,
    lava: BlockStateId,
    oil: BlockStateId,
}

fn with_fixture(run: impl FnOnce(&FluidFixture<'_>)) {
    let names = [
        "minecraft:air",
        "minecraft:stone",
        "minecraft:water",
        "minecraft:water",
        "minecraft:lava",
        "example:oil",
    ];
    let nbt_states: Vec<Tag> = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let mut properties = BTreeMap::new();
            if i == 2 || i == 4 {
                properties.insert("level".to_owned(), "0".to_owned());
            } else if i == 3 {
                properties.insert("level".to_owned(), "4".to_owned());
            }
            BlockState {
                name: (*name).to_owned(),
                properties: properties.into(),
            }
            .to_nbt()
        })
        .collect();
    let registry = BlockRegistry::from_nbt(&Tag::compound([
        ("DataVersion", Tag::Int(DATA_VERSION)),
        ("states", Tag::List(nbt_states.clone())),
        (
            "defaults",
            Tag::compound([
                ("minecraft:air", Tag::Int(0)),
                ("minecraft:stone", Tag::Int(1)),
                ("minecraft:water", Tag::Int(2)),
                ("minecraft:lava", Tag::Int(4)),
                ("example:oil", Tag::Int(5)),
            ]),
        ),
    ]))
    .unwrap();
    let empty_shape = Tag::compound([
        ("x", Tag::LongArray(vec![0])),
        ("y", Tag::LongArray(vec![0])),
        ("z", Tag::LongArray(vec![0])),
        ("occupied", Tag::ByteArray(vec![])),
        ("cube", Tag::Byte(0)),
        ("cube_axes", Tag::Byte(0)),
        ("discrete_min", Tag::IntArray(vec![0; 3])),
        ("discrete_max", Tag::IntArray(vec![0; 3])),
    ]);
    let cube_shape = Tag::compound([
        ("canonical", Tag::Byte(0)),
        ("cube", Tag::Byte(1)),
        ("cube_axes", Tag::Byte(7)),
        ("x", Tag::LongArray(vec![0, 1.0f64.to_bits() as i64])),
        ("y", Tag::LongArray(vec![0, 1.0f64.to_bits() as i64])),
        ("z", Tag::LongArray(vec![0, 1.0f64.to_bits() as i64])),
        ("occupied", Tag::ByteArray(vec![1])),
        ("discrete_min", Tag::IntArray(vec![0; 3])),
        ("discrete_max", Tag::IntArray(vec![1; 3])),
    ]);
    let cached = CachedCollisionRegistry::from_nbt(
        &Tag::compound([
            ("DataVersion", Tag::Int(DATA_VERSION)),
            ("states", Tag::List(nbt_states)),
            ("shapes", Tag::List(vec![empty_shape, cube_shape])),
            ("cached_shapes", Tag::IntArray(vec![0, 1, 0, 0, 0, 0])),
        ]),
        &registry,
    )
    .unwrap();
    let collision = BlockCollisionRegistry::new(Arc::new(cached)).unwrap();

    let make_fact = |name: &str, fluid: Fluid, fluid_level: u8, full: bool| -> StateFacts {
        let sound = mod_api::SoundEventKey::parse("").unwrap();
        StateFacts {
            name: Arc::from(name),
            emission: 0,
            dynamic_light: false,
            dampening: 0,
            skylight_down: true,
            shape_occlusion: false,
            can_occlude: false,
            solid_render: full,
            hardness: 1.0,
            requires_tool: false,
            replaceable: false,
            random_ticks: false,
            block_entity: false,
            render_shape: RenderShape::Model,
            spawn_terrain_particles: true,
            destroy_overlay: true,
            full_collision: full,
            friction: 0.6,
            explosion_resistance: 1.0,
            item: Arc::from(name),
            pick_item: Arc::from(name),
            sounds: mod_api::BlockSoundType {
                identity: mod_api::BlockSoundTypeIdentity::Other,
                volume: 1.0,
                pitch: 1.0,
                break_sound: sound.clone(),
                step: sound.clone(),
                place: sound.clone(),
                hit: sound.clone(),
                fall: sound,
            },
            fluid,
            fluid_level,
            fluid_falling: false,
            waterlogged: false,
            random_offset: false,
            offset_limits: None,
            outline_offset: false,
            legacy_solid: full,
            sturdy_full: if full { 0x3f } else { 0 },
            classes: Arc::from([]),
            class_bits: Default::default(),
            outline: Arc::from([]),
            outline_edges: Arc::from([]),
            map_color: 0,
        }
    };
    let (air, stone, water_source, water_flowing, lava, oil) = (
        BlockStateId(0),
        BlockStateId(1),
        BlockStateId(2),
        BlockStateId(3),
        BlockStateId(4),
        BlockStateId(5),
    );
    let facts = BlockFacts {
        states: vec![
            make_fact("minecraft:air", Fluid::None, 0, false),
            make_fact("minecraft:stone", Fluid::None, 0, true),
            make_fact("minecraft:water", Fluid::Water, 8, false),
            make_fact("minecraft:water", Fluid::Water, 4, false),
            make_fact("minecraft:lava", Fluid::Lava, 8, false),
            make_fact("example:oil", Fluid::Modded, 8, false),
        ],
        air,
        woods: Default::default(),
        sign_texts: Default::default(),
    };
    let f = FluidFixture {
        registry: &registry,
        collision,
        facts,
        biomes: Biomes::from_jsons(&[]),
        tables: AnimateTables::default(),
        air,
        stone,
        water_source,
        water_flowing,
        lava,
        oil,
    };
    run(&f);
}

/// `Fluid.animateTick` is empty and `Fluid.getDripParticle` returns `null` on base `Fluid`,
/// so `Fluid::Modded` emits no lava embers, no lava sounds, no drips, and draws no extra RNG,
/// while `Fluid::Water` and `Fluid::Lava` keep their vanilla ambient and drip effects.
#[test]
fn modded_fluid_animate_tick_emits_no_lava_effects_or_drips() {
    with_fixture(|f| {
        let run_scene = |fluid_state: BlockStateId| {
            let mut world = World::new(f.air, 0);
            world.chunks.insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            // Fluid at y=65 with air above (y=66), stone below (y=64), and air beneath (y=63)
            // so both fluid animateTick and drip-through-block paths are reachable.
            world.set(0, 64, 0, f.stone).unwrap();
            world.set(0, 65, 0, fluid_state).unwrap();
            let enchant_power = EnchantPower::default();
            let ctx = AnimateContext {
                enchant_power: &enchant_power,
                world: &world,
                facts: &f.facts,
                collision: &f.collision,
                biomes: &f.biomes,
                registry: f.registry,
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
                game_time: 0,
                ultrawarm: false,
                block_parts: None,
            };
            let mut engine = ParticleEngine::new(
                &ResourceSource::indexed(Default::default()),
                &HashMap::new(),
                &HashSet::new(),
            );
            engine.seed_randoms(17, 29, 0);
            engine.requested = Some(Vec::new());
            engine.camera = [0.5, 65.5, 0.5];
            animate_scene(&f.tables, &mut engine, &ctx, &[[0, 65, 0]], 1000);
            let particles: Vec<T> = engine
                .requested
                .take()
                .unwrap()
                .into_iter()
                .map(|(opts, ..)| opts.ty)
                .collect();
            let sounds: Vec<&'static str> = engine.sounds.iter().map(|s| s.0).collect();
            let rng = (engine.random().state(), engine.level_random().state());
            (particles, sounds, rng)
        };

        let (_, _, air_rng) = run_scene(f.air);
        let (oil_particles, oil_sounds, oil_rng) = run_scene(f.oil);
        assert!(
            oil_particles.is_empty(),
            "modded fluid should emit no particles, got: {oil_particles:?}"
        );
        assert!(
            oil_sounds.is_empty(),
            "modded fluid should emit no sounds, got: {oil_sounds:?}"
        );
        assert_eq!(
            oil_rng, air_rng,
            "modded fluid should draw no more RNG than air when animateTick is empty and drip particle is None"
        );

        let (lava_particles, lava_sounds, _) = run_scene(f.lava);
        assert!(lava_particles.contains(&T::Lava));
        assert!(lava_particles.contains(&T::DrippingLava));
        assert!(lava_sounds.contains(&"minecraft:block.lava.pop"));
        assert!(lava_sounds.contains(&"minecraft:block.lava.ambient"));

        let (water_particles, water_sounds, _) = run_scene(f.water_source);
        assert!(water_particles.contains(&T::Underwater));
        assert!(water_particles.contains(&T::DrippingWater));
        assert!(!water_particles.contains(&T::Lava));
        assert!(!water_particles.contains(&T::DrippingLava));
        assert!(water_sounds.is_empty());

        let (flowing_particles, flowing_sounds, _) = run_scene(f.water_flowing);
        assert!(flowing_particles.contains(&T::DrippingWater));
        assert!(flowing_sounds.contains(&"minecraft:block.water.ambient"));
        assert!(!flowing_particles.contains(&T::Lava));
        assert!(!flowing_particles.contains(&T::DrippingLava));
    });
}

/// Also cover `animate_tick` (`level = true` path of `animate_rest`): a pool of modded fluid
/// over stone emits no lava embers, no lava sounds, no drips, and draws the same RNG as air.
#[test]
fn modded_fluid_level_animate_tick_emits_no_effects_or_extra_rng() {
    with_fixture(|f| {
        let run_level = |fluid_state: BlockStateId| {
            let mut world = World::new(f.air, 0);
            world.chunks.insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            for x in 0..16 {
                for z in 0..16 {
                    world.set(x, 64, z, f.stone).unwrap();
                    world.set(x, 65, z, fluid_state).unwrap();
                }
            }
            let enchant_power = EnchantPower::default();
            let ctx = AnimateContext {
                enchant_power: &enchant_power,
                world: &world,
                facts: &f.facts,
                collision: &f.collision,
                biomes: &f.biomes,
                registry: f.registry,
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
                game_time: 0,
                ultrawarm: false,
                block_parts: None,
            };
            let mut engine = ParticleEngine::new(
                &ResourceSource::indexed(Default::default()),
                &HashMap::new(),
                &HashSet::new(),
            );
            engine.seed_randoms(31, 47, 0);
            engine.requested = Some(Vec::new());
            engine.camera = [8.5, 66.0, 8.5];
            for _ in 0..20 {
                animate_tick(&f.tables, &mut engine, &ctx, [8, 65, 8]);
            }
            let particles: Vec<T> = engine
                .requested
                .take()
                .unwrap()
                .into_iter()
                .map(|(opts, ..)| opts.ty)
                .collect();
            let sounds: Vec<&'static str> = engine.sounds.iter().map(|s| s.0).collect();
            let rng = (engine.random().state(), engine.level_random().state());
            (particles, sounds, rng)
        };

        let (_, _, air_rng) = run_level(f.air);
        let (oil_particles, oil_sounds, oil_rng) = run_level(f.oil);
        assert!(
            oil_particles.is_empty(),
            "modded fluid pool should emit no particles, got: {oil_particles:?}"
        );
        assert!(
            oil_sounds.is_empty(),
            "modded fluid pool should emit no sounds, got: {oil_sounds:?}"
        );
        assert_eq!(
            oil_rng, air_rng,
            "modded fluid pool should not consume level_random or random draws"
        );

        let (lava_particles, lava_sounds, _) = run_level(f.lava);
        assert!(lava_particles.contains(&T::Lava));
        assert!(lava_particles.contains(&T::DrippingLava));
        assert!(lava_sounds.contains(&"minecraft:block.lava.pop"));
        assert!(lava_sounds.contains(&"minecraft:block.lava.ambient"));
    });
}
