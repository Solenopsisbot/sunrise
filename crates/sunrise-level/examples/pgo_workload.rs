//! The resource-free PGO training and benchmark workload: docs/pgo.md.
#![forbid(unsafe_code)]

use mod_api::{BlockSoundType, BlockSoundTypeIdentity, SoundEventKey};
use serde_json::{Value, json};
use std::{collections::HashMap, error::Error, hint::black_box, sync::Arc, time::Instant};
use sunrise_core::{
    biome::BiomeZoom,
    density::{
        BinaryOp, BinarySampler, BlendedNoise, DensitySampler, IntervalSelectSampler,
        SamplerContext, UnaryOp, UnarySampler,
    },
    geometry::{
        Aabb, Axis, Vec3, VoxelShape,
        oriented::{ColliderBoxes, Frame, OrientedCollider},
    },
    jmath,
    nbt::{self, Limits, NamedTag, Tag},
    noise::{DensityVolume, Noise, NormalNoise, SimplexNoise},
    paletted::{PalettedContainer, Strategy},
    position::{BlockPos, ChunkPos},
    random::XoroshiroRandom,
    vanilla_bytes::write_varint,
};
use sunrise_items::blocks::{BlockFacts, Fluid, RenderShape, StateFacts};
use sunrise_level::{
    chunk::{Chunk, block_strategy},
    light::{self, LightChanges, LightTables},
};
use sunrise_protocol::{
    crypto::Cfb8,
    frame::{self, Body, Inflater},
};
use sunrise_world::registry::BlockStateId;
use sunrise_world::{
    DATA_VERSION,
    compression::Compression,
    region::{ChunkRecord, RegionFile},
};

const ALL_WORKLOADS: [&str; 6] = [
    "noise",
    "paletted",
    "light",
    "nbt_region",
    "protocol",
    "collision",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Train,
    Bench,
}

struct Config {
    mode: Mode,
    workloads: Vec<String>,
    warmup: usize,
    iterations: usize,
    json_output: bool,
}

fn parse_args() -> Result<Config, Box<dyn Error>> {
    let mut mode = Mode::Bench;
    let mut workloads: Vec<String> = ALL_WORKLOADS.iter().map(|s| (*s).to_owned()).collect();
    let mut warmup = 1usize;
    let mut iterations = 5usize;
    let mut json_output = false;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--mode" => {
                i += 1;
                let value = args.get(i).ok_or("--mode requires train or bench")?;
                mode = match value.as_str() {
                    "train" => Mode::Train,
                    "bench" => Mode::Bench,
                    other => return Err(format!("unknown --mode: {other}").into()),
                };
            }
            "--workloads" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or("--workloads requires a comma-separated list")?;
                if value == "all" {
                    workloads = ALL_WORKLOADS.iter().map(|s| (*s).to_owned()).collect();
                } else {
                    workloads = value
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect();
                    for name in &workloads {
                        if !ALL_WORKLOADS.contains(&name.as_str()) {
                            return Err(format!(
                                "unknown workload {name:?}; expected one of: {}",
                                ALL_WORKLOADS.join(", ")
                            )
                            .into());
                        }
                    }
                    if workloads.is_empty() {
                        return Err("--workloads must select at least one workload".into());
                    }
                }
            }
            "--warmup" => {
                i += 1;
                warmup = args.get(i).ok_or("--warmup requires an integer")?.parse()?;
            }
            "--iterations" => {
                i += 1;
                iterations = args
                    .get(i)
                    .ok_or("--iterations requires an integer")?
                    .parse()?;
                if iterations == 0 {
                    return Err("--iterations must be >= 1".into());
                }
            }
            "--json" => json_output = true,
            "--list" => {
                println!("{}", ALL_WORKLOADS.join("\n"));
                std::process::exit(0);
            }
            "--help" | "-h" => {
                println!(
                    "Usage: pgo_workload [--mode train|bench] [--workloads all|{}] [--warmup N] [--iterations N] [--json] [--list]",
                    ALL_WORKLOADS.join(",")
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument: {other}").into()),
        }
        i += 1;
    }

    Ok(Config {
        mode,
        workloads,
        warmup,
        iterations,
        json_output,
    })
}

#[inline]
fn mix64(mut h: u64, value: u64) -> u64 {
    h ^= value.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    h = h.rotate_left(27).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^ (h >> 31)
}

#[inline]
fn xorshift64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

/// Workload 1: Worldgen noise, density volumes, biome zoom, and Java-parity math.
fn run_noise(mode: Mode) -> Result<u64, Box<dyn Error>> {
    let mut rng = XoroshiroRandom::new(0x51a7_3c9d_1234_5678);
    let blended = BlendedNoise {
        xz_scale: 0.25,
        y_scale: 0.125,
        xz_factor: 80.0,
        y_factor: 160.0,
        smear_scale_multiplier: 8.0,
    }
    .compile(&mut rng)?;

    let continentalness =
        NormalNoise::create_parity(-9, &[1.0, 1.0, 2.0, 2.0, 2.0, 1.0, 1.0, 1.0, 1.0])?
            .create(&mut rng)?;
    let erosion = NormalNoise::create_parity(-9, &[1.0, 1.0, 0.0, 1.0, 1.0])?.create(&mut rng)?;
    let simplex = SimplexNoise::new(&mut rng);

    let blended_arc: Arc<dyn DensitySampler> = Arc::new(blended);
    let scaled: Arc<dyn DensitySampler> = Arc::new(UnarySampler {
        input: blended_arc.clone(),
        operation: UnaryOp::Squeeze,
    });
    let combined: Arc<dyn DensitySampler> = Arc::new(BinarySampler {
        operation: BinaryOp::Add,
        left: blended_arc.clone(),
        right: scaled.clone(),
    });
    let selector = IntervalSelectSampler::new(
        combined.clone(),
        vec![-0.25, 0.25],
        vec![blended_arc, scaled, combined],
    )?;

    let chunk_count = match mode {
        Mode::Train => 24,
        Mode::Bench => 16,
    };
    let mut ctx = SamplerContext::default();
    let mut buf = vec![0.0f32; 5 * 33 * 5];
    let mut hash = 0x1010_2020_3030_4040u64;

    for idx in 0..chunk_count {
        let cx = (idx % 6) - 3;
        let cz = (idx / 6) - 2;
        let volume = DensityVolume::new([5, 33, 5], [cx * 16, -64, cz * 16], [4, 8, 4])?;
        ctx.reset();
        selector.sample_volume(&mut ctx, &mut buf, volume)?;
        for (i, &v) in buf.iter().enumerate() {
            if i & 3 == 0 {
                hash = mix64(hash, u64::from(v.to_bits()));
            }
        }
        // Sample multi-octave normal + simplex noise + Java-exact trig over the column.
        for z in 0..16 {
            for x in 0..16 {
                let wx = f64::from(cx * 16 + x);
                let wz = f64::from(cz * 16 + z);
                let c = continentalness.get3(wx * 0.25, 0.0, wz * 0.25);
                let e = erosion.get3(wx * 0.25, 64.0, wz * 0.25);
                let s = simplex.get3(wx * 0.05, f64::from(x + z) * 0.02, wz * 0.05);
                let trig = jmath::sin(f64::from(c)) + jmath::cos(f64::from(e)) + f64::from(s);
                hash = mix64(hash, trig.to_bits());
            }
        }
    }

    // Exercise BiomeZoom over a 3D slice of blocks.
    let zoom = BiomeZoom::new(0x1234_5678_9abc_def0);
    let zoom_cols = match mode {
        Mode::Train => 256,
        Mode::Bench => 192,
    };
    for idx in 0..zoom_cols {
        let pos = BlockPos::new(
            (idx % 32) * 3 - 48,
            (idx % 16) * 8 - 32,
            (idx / 32) * 5 - 20,
        );
        let q = zoom.quart_at_block(pos);
        hash = mix64(
            hash,
            (q[0] as u64).wrapping_mul(31) ^ ((q[1] as u64) << 16) ^ ((q[2] as u64) << 32),
        );
    }

    Ok(black_box(hash))
}

/// Workload 2: Bit-packed PalettedContainer operations, wire roundtrips, and Chunk updates.
fn run_paletted(mode: Mode) -> Result<u64, Box<dyn Error>> {
    let strategy = block_strategy();
    let rounds = match mode {
        Mode::Train => 18,
        Mode::Bench => 12,
    };
    let mut hash = 0x2222_3333_4444_5555u64;
    let mut unpacked = [0u32; 4096];
    let mut run_buf = [0u32; 64];
    let mut bits_buf = [0u64; 64];
    let palette_sizes = [1usize, 4, 15, 32, 96, 260];

    for round in 0..rounds {
        let mut chunk = Chunk::empty(round as i32 - 8, (round as i32) * 3 - 12);
        for (s_idx, &distinct) in palette_sizes.iter().enumerate() {
            let values: [u32; 4096] = std::array::from_fn(|i| {
                let raw = ((i * 17 + round * 13 + s_idx * 7) ^ (i >> 4)) % distinct;
                raw as u32
            });
            let mut container = PalettedContainer::from_values(strategy, &values);

            // Targeted mutations that force palette growth & bit-width transitions.
            for k in 0..128 {
                let cell = (k * 31 + round * 7) & 4095;
                let prev = container.set(cell, ((k + round) % (distinct + 5)) as u32);
                hash = mix64(hash, u64::from(prev));
            }

            container.unpack(&mut unpacked);
            container.get_run((round * 37) & 3968, &mut run_buf);
            container.candidate_bits(&mut bits_buf, |id| id & 3 == 1);

            let packed = container.pack();
            let roundtrip =
                PalettedContainer::from_packed(strategy, packed.palette, packed.data.as_deref())?;

            let (bits, wire_palette, wire_data) = roundtrip.to_wire();
            let decoded =
                PalettedContainer::from_wire(strategy, bits, wire_palette, wire_data.to_vec())?;

            hash = mix64(
                hash,
                u64::from(decoded.get((round * 131 + s_idx * 17) & 4095))
                    ^ u64::from(unpacked[(round * 97) & 4095])
                    ^ u64::from(run_buf[round & 63])
                    ^ bits_buf[round & 63],
            );

            // Install into chunk and perform block reads/writes that maintain heightmaps.
            let target_sec = s_idx + 4;
            Arc::make_mut(&mut chunk.sections[target_sec]).blocks = decoded;
        }

        for k in 0..512 {
            let x = ((k * 7 + round) & 15) as i32;
            let z = ((k * 13 + round * 3) & 15) as i32;
            let y = -4 + ((k * 5) % 96) as i32;
            let old = chunk.set(x, y, z, ((k + round) % 24) as u32);
            let now = chunk.get(x, y, z);
            hash = mix64(hash, (u64::from(old) << 16) | u64::from(now));
        }

        // Also exercise biome palette strategy (4x4x4 = 64 entries).
        let biome_strategy = Strategy::biomes(6);
        let biome_vals: [u32; 64] = std::array::from_fn(|i| ((i + round * 3) % 12) as u32);
        let biomes = PalettedContainer::from_values(biome_strategy, &biome_vals);
        hash = mix64(hash, u64::from(biomes.get(round & 63)));
    }

    Ok(black_box(hash))
}

fn synthetic_state(name: &str, dampening: u8, emission: u8, solid: bool) -> StateFacts {
    let text = |s: &str| -> Arc<str> { s.into() };
    let sound = SoundEventKey::parse("").unwrap();
    StateFacts {
        name: text(name),
        emission,
        dynamic_light: false,
        dampening,
        skylight_down: dampening == 0,
        shape_occlusion: false,
        can_occlude: solid,
        solid_render: solid,
        hardness: if solid { 1.5 } else { 0.0 },
        requires_tool: solid,
        replaceable: !solid && emission == 0,
        random_ticks: false,
        block_entity: false,
        render_shape: if name == "minecraft:air" {
            RenderShape::Invisible
        } else {
            RenderShape::Model
        },
        spawn_terrain_particles: solid,
        destroy_overlay: true,
        full_collision: solid,
        friction: 0.6,
        explosion_resistance: if solid { 6.0 } else { 0.0 },
        item: text(name),
        pick_item: text(name),
        sounds: BlockSoundType {
            identity: BlockSoundTypeIdentity::Other,
            volume: 1.0,
            pitch: 1.0,
            break_sound: sound.clone(),
            step: sound.clone(),
            place: sound.clone(),
            hit: sound.clone(),
            fall: sound,
        },
        fluid: if name == "minecraft:water" {
            Fluid::Water
        } else {
            Fluid::None
        },
        fluid_level: if name == "minecraft:water" { 8 } else { 0 },
        fluid_falling: false,
        waterlogged: false,
        random_offset: false,
        offset_limits: None,
        outline_offset: false,
        legacy_solid: solid,
        sturdy_full: if solid { 0x3f } else { 0 },
        classes: Arc::from([]),
        outline: Arc::from([]),
        outline_edges: Arc::from([]),
        map_color: 0,
    }
}

fn build_synthetic_light_tables() -> LightTables {
    // 0: air, 1: stone, 2: water (damp=1), 3: leaves (damp=1), 4: torch (emit=14), 5: glowstone (emit=15, damp=15)
    let facts = BlockFacts {
        states: vec![
            synthetic_state("minecraft:air", 0, 0, false),
            synthetic_state("minecraft:stone", 15, 0, true),
            synthetic_state("minecraft:water", 1, 0, false),
            synthetic_state("minecraft:oak_leaves", 1, 0, false),
            synthetic_state("minecraft:torch", 0, 14, false),
            synthetic_state("minecraft:glowstone", 15, 15, true),
        ],
        air: BlockStateId(0),
        woods: HashMap::new(),
        sign_texts: HashMap::new(),
    };
    LightTables::new(&facts)
}

fn make_terrain_chunk(cx: i32, cz: i32, seed: u64) -> Chunk {
    let mut chunk = Chunk::empty(cx, cz);
    for z in 0..16 {
        for x in 0..16 {
            let wx = cx * 16 + x;
            let wz = cz * 16 + z;
            let wave = ((wx.wrapping_mul(37) ^ wz.wrapping_mul(91) ^ seed as i32) & 15) - 4;
            let height = 64 + wave;
            // Fill stone floor, carve a cave band around y=32..46, add overhangs & scattered lights.
            for y in 0..=height {
                let in_cave = (28..=46).contains(&y) && ((wx * 3 + y * 5 + wz * 7) & 15) < 9;
                if !in_cave {
                    chunk.set(x, y, z, 1);
                }
            }
            // Water pool in low basins.
            if height < 62 {
                for y in (height + 1)..=62 {
                    chunk.set(x, y, z, 2);
                }
            }
            // Canopy leaves overhang casting dappled sky shadows.
            if (wx & 7) < 5 && (wz & 7) < 5 {
                chunk.set(x, height + 5, z, 3);
            }
            // Cave torches and glowstone pillars.
            if (wx & 7) == 2 && (wz & 7) == 3 {
                chunk.set(x, 30, z, 4);
            }
            if (wx & 15) == 8 && (wz & 15) == 8 {
                chunk.set(x, height + 1, z, 5);
            }
        }
    }
    chunk
}

/// Workload 3: 3x3 chunk sky/block lighting flood fill and incremental relight updates.
fn run_light(mode: Mode) -> Result<u64, Box<dyn Error>> {
    let tables = build_synthetic_light_tables();
    let worlds = match mode {
        Mode::Train => 4,
        Mode::Bench => 3,
    };
    let mut hash = 0x3333_4444_5555_6666u64;

    for w in 0..worlds {
        let seed = 0x7777u64.wrapping_add(w as u64 * 101);
        let mut grid: Vec<Vec<Chunk>> = (-1..=1)
            .map(|dz| {
                (-1..=1)
                    .map(|dx| make_terrain_chunk(dx, dz, seed))
                    .collect()
            })
            .collect();

        // Full 3x3 Overworld skylight + blocklight pass, plus a Nether pass (sky_light = false).
        let region = [
            [Some(&grid[0][0]), Some(&grid[0][1]), Some(&grid[0][2])],
            [Some(&grid[1][0]), Some(&grid[1][1]), Some(&grid[1][2])],
            [Some(&grid[2][0]), Some(&grid[2][1]), Some(&grid[2][2])],
        ];
        let overworld_lights = light::light_chunk(&region, &tables, true);
        let nether_lights = light::light_chunk(&region, &tables, false);

        for (sec_idx, (ow, ne)) in overworld_lights.iter().zip(&nether_lights).enumerate() {
            for sample in (0..4096).step_by(29) {
                hash = mix64(
                    hash,
                    ((sec_idx as u64) << 16)
                        | (u64::from(ow.get(sample)) << 8)
                        | u64::from(ne.get(sample)),
                );
            }
        }

        // Apply lighting to all 9 chunks and run incremental relighting edits.
        let mut world_map: HashMap<(i32, i32), Arc<Chunk>> = HashMap::new();
        for dz in -1..=1 {
            for dx in -1..=1 {
                let mut c = std::mem::replace(
                    &mut grid[(dz + 1) as usize][(dx + 1) as usize],
                    Chunk::empty(dx, dz),
                );
                light::apply_lighting(&mut c, overworld_lights.clone());
                c.lit = true;
                world_map.insert((dx, dz), Arc::new(c));
            }
        }

        let mut changed = LightChanges::default();
        let edit_positions = [
            (4, 34, 4),
            (11, 38, 12),
            (7, 66, 7),
            (2, 30, 3),
            (8, 65, 8),
            (14, 40, 14),
        ];
        for (step, &(x, y, z)) in edit_positions.iter().enumerate() {
            let new_state = match step % 3 {
                0 => 4, // place torch
                1 => 0, // clear block (open skylight / remove torch)
                _ => 1, // place stone occluder
            };
            if let Some(chunk) = world_map.get_mut(&(0, 0)) {
                Arc::make_mut(chunk).set(x, y, z, new_state);
            }
            light::relight(
                &mut world_map,
                &tables,
                true,
                &[(x, y, z)],
                false,
                &mut changed,
            );
        }
        let mut dirty_count = 0u64;
        changed.dirty_sections(|(cx, sy, cz)| {
            dirty_count += 1;
            hash = mix64(
                hash,
                ((cx as u64) << 32) ^ ((sy as u64) << 16) ^ (cz as u64),
            );
        });
        hash = mix64(hash, dirty_count);
    }

    Ok(black_box(hash))
}

fn build_chunk_nbt(cx: i32, cz: i32, seed: u64) -> NamedTag {
    let mut state = seed ^ ((cx as u64) << 32) ^ (cz as u64 & 0xffff_ffff);
    let mut sections = Vec::with_capacity(16);
    for sy in -4i8..12i8 {
        let palette = Tag::List(vec![
            Tag::compound([("Name", Tag::String("minecraft:air".into()))]),
            Tag::compound([("Name", Tag::String("minecraft:stone".into()))]),
            Tag::compound([
                ("Name", Tag::String("minecraft:oak_stairs".into())),
                (
                    "Properties",
                    Tag::compound([
                        ("facing", Tag::String("north".into())),
                        ("half", Tag::String("bottom".into())),
                        ("shape", Tag::String("straight".into())),
                    ]),
                ),
            ]),
            Tag::compound([("Name", Tag::String("minecraft:deepslate".into()))]),
        ]);
        let packed_longs: Vec<i64> = (0..256).map(|_| xorshift64(&mut state) as i64).collect();
        let sky_light: Vec<u8> = (0..2048)
            .map(|i| (((i + sy as usize) * 17) & 0xff) as u8)
            .collect();
        let block_light: Vec<u8> = (0..2048)
            .map(|i| (((i * 7 + cx as usize) ^ (cz as usize)) & 0x0f) as u8)
            .collect();

        sections.push(Tag::compound([
            ("Y", Tag::Byte(sy)),
            (
                "block_states",
                Tag::compound([("palette", palette), ("data", Tag::LongArray(packed_longs))]),
            ),
            (
                "biomes",
                Tag::compound([(
                    "palette",
                    Tag::List(vec![Tag::String("minecraft:plains".into())]),
                )]),
            ),
            ("SkyLight", Tag::ByteArray(sky_light)),
            ("BlockLight", Tag::ByteArray(block_light)),
        ]));
    }

    let mut block_entities = Vec::with_capacity(12);
    for idx in 0..12 {
        let items: Vec<Tag> = (0..6)
            .map(|slot| {
                Tag::compound([
                    ("Slot", Tag::Byte(slot)),
                    ("id", Tag::String("minecraft:cobblestone".into())),
                    ("count", Tag::Int(16 + (idx % 48))),
                ])
            })
            .collect();
        block_entities.push(Tag::compound([
            ("id", Tag::String("minecraft:chest".into())),
            ("x", Tag::Int(cx * 16 + (idx & 15))),
            ("y", Tag::Int(64 + (idx / 4))),
            ("z", Tag::Int(cz * 16 + ((idx * 3) & 15))),
            ("Items", Tag::List(items)),
        ]));
    }

    let root = Tag::compound([
        ("DataVersion", Tag::Int(DATA_VERSION)),
        ("xPos", Tag::Int(cx)),
        ("yPos", Tag::Int(-4)),
        ("zPos", Tag::Int(cz)),
        ("Status", Tag::String("minecraft:full".into())),
        ("LastUpdate", Tag::Long(123_456)),
        ("InhabitedTime", Tag::Long(9_876)),
        ("sections", Tag::List(sections)),
        ("block_entities", Tag::List(block_entities)),
        (
            "Heightmaps",
            Tag::compound([(
                "MOTION_BLOCKING",
                Tag::LongArray((0..37).map(|i| (i as i64) * 0x1010_2021).collect()),
            )]),
        ),
    ]);
    NamedTag {
        name: "".into(),
        tag: root,
    }
}

/// Workload 4: NBT serialize/deserialize, zlib/LZ4 compression (`sunrise-deflate`), and Anvil RegionFile I/O.
fn run_nbt_region(mode: Mode) -> Result<u64, Box<dyn Error>> {
    let chunk_count = match mode {
        Mode::Train => 24,
        Mode::Bench => 16,
    };
    let dir = tempfile::tempdir()?;
    let mca_path = dir.path().join("r.0.0.mca");
    let mut region = RegionFile::open_writable(&mca_path, true)?;
    let limits = Limits::default();
    let mut hash = 0x4444_5555_6666_7777u64;

    for i in 0..chunk_count {
        let pos = ChunkPos::new(i % 8, i / 8);
        let nbt_chunk = build_chunk_nbt(pos.x, pos.z, 0x9999_aaaa_bbbb_cccc);

        // Exercise raw NBT write + read.
        let raw_bytes = nbt::write_named(&nbt_chunk, limits)?;
        let (parsed, consumed) = nbt::read_named(&raw_bytes, limits)?;
        hash = mix64(hash, (raw_bytes.len() as u64) ^ (consumed as u64));

        // Alternate Zlib (sunrise-deflate) and LZ4 codecs through ChunkRecord + RegionFile.
        let codec = if i % 4 == 3 {
            Compression::Lz4
        } else {
            Compression::Zlib
        };
        let record = ChunkRecord::from_nbt(&parsed, codec, 1_700_000_000 + i as u32, limits)?;
        hash = mix64(hash, record.compressed.len() as u64);
        region.write(pos, &record)?;
    }

    for i in 0..chunk_count {
        let pos = ChunkPos::new(i % 8, i / 8);
        let loaded = region.read(pos)?.ok_or("missing chunk written to region")?;
        let decoded = loaded.nbt(limits)?;
        let roundtrip = nbt::write_named(&decoded, limits)?;
        hash = mix64(hash, roundtrip.len() as u64);
        for &b in roundtrip.iter().step_by(257) {
            hash = mix64(hash, u64::from(b));
        }
    }

    region.close()?;
    Ok(black_box(hash))
}

/// Workload 5: Protocol 777 VarInt21 packet framing, zlib compression/inflation, and AES-128-CFB8 crypto.
fn run_protocol(mode: Mode) -> Result<u64, Box<dyn Error>> {
    let key = [
        0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6, 0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf, 0x4f,
        0x3c,
    ];
    let mut enc = Cfb8::new(&key, &key);
    let mut dec = Cfb8::new(&key, &key);
    let mut inflater = Inflater::default();
    let threshold = Some(256usize);

    let packet_batches = match mode {
        Mode::Train => 24,
        Mode::Bench => 16,
    };
    let sizes = [24usize, 48, 128, 320, 1024, 4096, 16384, 49152];
    let mut hash = 0x5555_6666_7777_8888u64;

    for batch in 0..packet_batches {
        for (idx, &payload_len) in sizes.iter().enumerate() {
            let mut body = Vec::with_capacity(payload_len + 4);
            write_varint(&mut body, (idx as i32) + 1);
            let mut rng = 0x1234_5678_u64
                .wrapping_add((batch as u64) << 16)
                .wrapping_add(idx as u64);
            for j in 0..payload_len {
                // Mix repetitive block-like runs with pseudo-random entropy (realistic chunk/entity traffic).
                let byte = if (j & 63) < 42 {
                    ((j / 16 + idx + batch) & 31) as u8
                } else {
                    (xorshift64(&mut rng) & 0xff) as u8
                };
                body.push(byte);
            }

            let mut wire = frame::encode(&body, threshold)?;
            enc.encrypt(&mut wire);
            // Hash ciphertext before decrypting.
            hash = mix64(
                hash,
                (wire.len() as u64)
                    ^ u64::from(wire[0])
                    ^ (u64::from(*wire.last().unwrap_or(&0)) << 8),
            );
            dec.decrypt(&mut wire);

            let (hdr_len, frame_len) =
                frame::header(&wire)?.ok_or("incomplete framed packet header")?;
            let frame_slice = &wire[hdr_len..hdr_len + frame_len];
            let decoded_slice: Vec<u8> = match frame::body(frame_slice, threshold, &mut inflater)? {
                Body::Plain(offset) => frame_slice[offset..].to_vec(),
                Body::Inflated(v) => v,
            };
            if decoded_slice != body {
                return Err("protocol frame/crypto roundtrip mismatch".into());
            }
            hash = mix64(hash, decoded_slice.len() as u64);
        }
    }

    Ok(black_box(hash))
}

/// Workload 6: 32,768-box OrientedCollider sweeps, step-height queries, and VoxelShape collisions.
fn run_collision(mode: Mode) -> Result<u64, Box<dyn Error>> {
    let mut boxes = Vec::with_capacity(32_768);
    for block in 0..2048usize {
        let x = (block % 13) as f64;
        let y = ((block / 13) % 13) as f64;
        let z = (block / 169) as f64;
        for k in 0..16 {
            let dx = f64::from(k % 2) * 0.5;
            let dy = f64::from((k / 2) % 2) * 0.5;
            let dz = f64::from(k / 4) * 0.25;
            boxes.push(Aabb::new(
                Vec3::new(x + dx, y + dy, z + dz),
                Vec3::new(x + dx + 0.5, y + dy + 0.5, z + dz + 0.25),
            ));
        }
    }

    let grid = Arc::new(ColliderBoxes::new(boxes));
    let half = 20.0_f64.to_radians() / 2.0;
    let frame = Frame::from_quaternion(
        Vec3::new(0.0, 64.0, 0.0),
        [half.sin() * 0.3, half.sin(), 0.0, half.cos()],
    );
    let collider = OrientedCollider::new(frame, grid);

    let mut seed = 0x1234_5678_9abc_def0u64;
    let movers: Vec<Aabb> = (0..160)
        .map(|_| {
            let rx = (xorshift64(&mut seed) >> 11) as f64 / (1u64 << 53) as f64;
            let rz = (xorshift64(&mut seed) >> 11) as f64 / (1u64 << 53) as f64;
            let at = frame.to_world(Vec3::new(1.0 + rx * 11.0, 13.0, 1.0 + rz * 10.0));
            Aabb::new(
                Vec3::new(at.x - 0.3, at.y, at.z - 0.3),
                Vec3::new(at.x + 0.3, at.y + 1.8, at.z + 0.3),
            )
        })
        .collect();

    let ticks = match mode {
        Mode::Train => 120,
        Mode::Bench => 80,
    };
    let mut hash = 0x6666_7777_8888_9999u64;
    let mut heights = Vec::new();

    for _ in 0..ticks {
        for mover in &movers {
            let step = Vec3::new(0.1, -0.08, 0.1);
            let mut at = *mover;
            for axis in [Axis::Y, Axis::X, Axis::Z] {
                let moved = collider.collide(at, axis, step.component(axis));
                hash = mix64(hash, moved.to_bits());
                at = at.move_by(Vec3::ZERO.with_component(axis, moved));
            }
            heights.clear();
            collider.step_heights(*mover, Vec3::new(0.1, 0.0, 0.1), 0.6, &mut heights);
            hash = mix64(hash, heights.len() as u64);
        }
    }

    // Exercise VoxelShape grid collisions (stairs/slabs-like non-full shapes).
    let occupied = [true, true, true, true, true, false, true, false];
    let stairs = VoxelShape::from_cube([2, 2, 2], &occupied)?;
    let block_shape = VoxelShape::block();
    let shapes = [&stairs, &block_shape];
    for i in 0..8000 {
        let off = (i as f64) * 0.0001;
        let mover = Aabb::new(
            Vec3::new(0.2 + off, 0.4, 0.2),
            Vec3::new(0.8 + off, 2.2, 0.8),
        );
        let dy = VoxelShape::collide_all(Axis::Y, mover, shapes, -0.25);
        let dx = VoxelShape::collide_all(Axis::X, mover, shapes, 0.15);
        hash = mix64(hash, dy.to_bits() ^ dx.to_bits());
    }

    Ok(black_box(hash))
}

fn dispatch(name: &str, mode: Mode) -> Result<u64, Box<dyn Error>> {
    match name {
        "noise" => run_noise(mode),
        "paletted" => run_paletted(mode),
        "light" => run_light(mode),
        "nbt_region" => run_nbt_region(mode),
        "protocol" => run_protocol(mode),
        "collision" => run_collision(mode),
        other => Err(format!("unknown workload: {other}").into()),
    }
}

fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        sorted[mid]
    } else {
        0.5 * (sorted[mid - 1] + sorted[mid])
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let config = parse_args()?;
    let mode_label = match config.mode {
        Mode::Train => "train",
        Mode::Bench => "bench",
    };

    if config.mode == Mode::Train {
        let total_start = Instant::now();
        let mut overall = 0u64;
        let mut results = Vec::new();
        for name in &config.workloads {
            let start = Instant::now();
            let checksum = dispatch(name, Mode::Train)?;
            let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
            overall = mix64(overall, checksum);
            results.push(json!({
                "name": name,
                "elapsed_ms": elapsed_ms,
                "checksum": format!("{checksum:016x}"),
            }));
            if !config.json_output {
                println!("train {name:<12} {elapsed_ms:8.2} ms  checksum={checksum:016x}");
            }
        }
        let total_ms = total_start.elapsed().as_secs_f64() * 1000.0;
        if config.json_output {
            let report = json!({
                "mode": mode_label,
                "total_ms": total_ms,
                "overall_checksum": format!("{overall:016x}"),
                "workloads": results,
            });
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            println!("train total        {total_ms:8.2} ms  overall_checksum={overall:016x}");
        }
        return Ok(());
    }

    // Bench mode: warmup + timed iterations per workload, verifying identical checksums.
    let mut workload_reports: Vec<Value> = Vec::new();
    let mut total_median_ms = 0.0f64;
    let mut overall_checksum = 0u64;

    for name in &config.workloads {
        let mut expected_checksum: Option<u64> = None;
        for _ in 0..config.warmup {
            let cs = dispatch(name, Mode::Bench)?;
            if let Some(prev) = expected_checksum {
                if prev != cs {
                    return Err(format!(
                        "nondeterministic checksum in {name}: {prev:016x} != {cs:016x}"
                    )
                    .into());
                }
            } else {
                expected_checksum = Some(cs);
            }
        }

        let mut samples = Vec::with_capacity(config.iterations);
        for _ in 0..config.iterations {
            let start = Instant::now();
            let cs = dispatch(name, Mode::Bench)?;
            let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
            if let Some(prev) = expected_checksum {
                if prev != cs {
                    return Err(format!(
                        "nondeterministic checksum in {name}: {prev:016x} != {cs:016x}"
                    )
                    .into());
                }
            } else {
                expected_checksum = Some(cs);
            }
            samples.push(elapsed_ms);
        }

        let cs = expected_checksum.unwrap_or(0);
        let med = median(&samples);
        let mean = samples.iter().sum::<f64>() / samples.len() as f64;
        let min = samples.iter().copied().fold(f64::INFINITY, f64::min);
        let max = samples.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        total_median_ms += med;
        overall_checksum = mix64(overall_checksum, cs);

        workload_reports.push(json!({
            "name": name,
            "median_ms": med,
            "mean_ms": mean,
            "min_ms": min,
            "max_ms": max,
            "samples_ms": samples,
            "checksum": format!("{cs:016x}"),
        }));

        if !config.json_output {
            println!(
                "bench {name:<12} median={med:8.2} ms  mean={mean:8.2} ms  min={min:8.2} ms  max={max:8.2} ms  checksum={cs:016x}"
            );
        }
    }

    if config.json_output {
        let report = json!({
            "mode": mode_label,
            "warmup": config.warmup,
            "iterations": config.iterations,
            "total_median_ms": total_median_ms,
            "overall_checksum": format!("{overall_checksum:016x}"),
            "workloads": workload_reports,
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "bench total        median={total_median_ms:8.2} ms  overall_checksum={overall_checksum:016x}"
        );
    }

    Ok(())
}
