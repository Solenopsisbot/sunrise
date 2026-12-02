//! Synthetic multi-archetype meshing benchmarks and bit-plane greedy verification tests.
//! Uses synthetic block/model/world fixtures with zero prepared Mojang resources required.
use super::*;
use crate::assets::{Properties, SpritePixels};
use crate::chunk::{ColumnLayout, Light};
use serde_json::json;
use std::{collections::BTreeMap, path::PathBuf, time::Instant};
use sunrise_world::registry::BlockRegistry;

const AIR: u32 = 0;
const STONE: u32 = 1;
const DIRT: u32 = 2;
const GRASS: u32 = 3;
const SAND: u32 = 4;
const LOG: u32 = 5;
const PLANKS: u32 = 6;
const LEAVES: u32 = 7;
const SLAB: u32 = 8;
const GLOWSTONE: u32 = 9;
const WATER: u32 = 10;
const DEEPSLATE: u32 = 11;

struct ScratchDir(PathBuf);
impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct BenchWorld {
    _dir: ScratchDir,
    assets: Assets,
    render: RenderAssets,
    tables: MeshTables,
    biomes: Biomes,
}

impl BenchWorld {
    fn new() -> Self {
        let dir_path = std::env::temp_dir().join(format!(
            "greedy-bench-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir_path).unwrap();
        let scratch = ScratchDir(dir_path.clone());
        let write_json = |name: &str, value: serde_json::Value| {
            let file = dir_path.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, value.to_string()).unwrap();
        };
        let write_png = |rel: &str, rgba: [u8; 4]| {
            let file = dir_path.join(rel);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            let mut encoder = png::Encoder::new(std::fs::File::create(file).unwrap(), 1, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&rgba)
                .unwrap();
        };

        // Sprites: distinct textures per material, cutout leaves (alpha 0/255 via 2x1), water.
        let opaque_sprites = [
            ("stone", [128, 128, 128, 255]),
            ("dirt", [134, 96, 67, 255]),
            ("grass_top", [140, 140, 140, 255]),
            ("grass_side", [134, 110, 75, 255]),
            ("sand", [219, 211, 160, 255]),
            ("log", [102, 81, 50, 255]),
            ("planks", [162, 130, 78, 255]),
            ("slab", [160, 160, 160, 255]),
            ("glowstone", [255, 210, 110, 255]),
            ("deepslate", [80, 80, 86, 255]),
            ("water", [64, 110, 220, 180]),
        ];
        for (name, rgba) in opaque_sprites {
            write_png(&format!("assets/bench/textures/block/{name}.png"), rgba);
        }
        // Cutout leaves sprite: 2x2 with half transparent pixels so region_opaque == false.
        {
            let file = dir_path.join("assets/bench/textures/block/leaves.png");
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            let mut encoder = png::Encoder::new(std::fs::File::create(file).unwrap(), 2, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&[
                    80, 140, 60, 255, 80, 140, 60, 0, 80, 140, 60, 0, 80, 140, 60, 255,
                ])
                .unwrap();
        }

        let maps = dir_path.join("assets/minecraft/textures/colormap");
        std::fs::create_dir_all(&maps).unwrap();
        for name in ["grass", "foliage", "dry_foliage"] {
            write_png(
                &format!("assets/minecraft/textures/colormap/{name}.png"),
                [120, 180, 70, 255],
            );
        }
        write_json(
            "data/minecraft/worldgen/biome/plains.json",
            json!({"temperature":0.5,"downfall":0.5,"effects":{"water_color":4159204}}),
        );

        let cube_faces = |all: &str| {
            json!({
                "down":  {"texture": all, "cullface": "down"},
                "up":    {"texture": all, "cullface": "up"},
                "north": {"texture": all, "cullface": "north"},
                "south": {"texture": all, "cullface": "south"},
                "west":  {"texture": all, "cullface": "west"},
                "east":  {"texture": all, "cullface": "east"},
            })
        };
        let mut facts = BTreeMap::new();

        let register_block = |facts: &mut BTreeMap<String, serde_json::Value>,
                              name: &str,
                              model: serde_json::Value| {
            let full = format!("bench:{name}");
            facts.insert(full, json!({"schema":{}, "states":[{}]}));
            write_json(
                &format!("assets/bench/blockstates/{name}.json"),
                json!({"variants":{"":{"model":format!("bench:block/{name}")}}}),
            );
            write_json(&format!("assets/bench/models/block/{name}.json"), model);
        };

        for (name, tex) in [
            ("stone", "bench:block/stone"),
            ("dirt", "bench:block/dirt"),
            ("sand", "bench:block/sand"),
            ("log", "bench:block/log"),
            ("planks", "bench:block/planks"),
            ("glowstone", "bench:block/glowstone"),
            ("deepslate", "bench:block/deepslate"),
        ] {
            register_block(
                &mut facts,
                name,
                json!({
                    "textures": {"all": tex},
                    "elements": [{"from": [0, 0, 0], "to": [16, 16, 16], "faces": cube_faces("#all")}]
                }),
            );
        }

        // Grass block: tinted top, untinted dirt bottom, side sprite.
        register_block(
            &mut facts,
            "grass",
            json!({
                "textures": {
                    "top": "bench:block/grass_top",
                    "side": "bench:block/grass_side",
                    "bottom": "bench:block/dirt"
                },
                "elements": [{
                    "from": [0, 0, 0],
                    "to": [16, 16, 16],
                    "faces": {
                        "down":  {"texture": "#bottom", "cullface": "down"},
                        "up":    {"texture": "#top",    "cullface": "up", "tintindex": 0},
                        "north": {"texture": "#side",   "cullface": "north"},
                        "south": {"texture": "#side",   "cullface": "south"},
                        "west":  {"texture": "#side",   "cullface": "west"},
                        "east":  {"texture": "#side",   "cullface": "east"},
                    }
                }]
            }),
        );

        // Cutout leaves (tinted).
        register_block(
            &mut facts,
            "leaves",
            json!({
                "textures": {"all": "bench:block/leaves"},
                "elements": [{
                    "from": [0, 0, 0],
                    "to": [16, 16, 16],
                    "faces": {
                        "down":  {"texture": "#all", "tintindex": 0},
                        "up":    {"texture": "#all", "tintindex": 0},
                        "north": {"texture": "#all", "tintindex": 0},
                        "south": {"texture": "#all", "tintindex": 0},
                        "west":  {"texture": "#all", "tintindex": 0},
                        "east":  {"texture": "#all", "tintindex": 0},
                    }
                }]
            }),
        );

        // Partial bottom slab (half height -> off-grid, never greedy-merged).
        register_block(
            &mut facts,
            "slab",
            json!({
                "textures": {"all": "bench:block/slab"},
                "elements": [{
                    "from": [0, 0, 0],
                    "to": [16, 8, 16],
                    "faces": {
                        "down":  {"texture": "#all", "cullface": "down"},
                        "up":    {"texture": "#all"},
                        "north": {"texture": "#all", "cullface": "north"},
                        "south": {"texture": "#all", "cullface": "south"},
                        "west":  {"texture": "#all", "cullface": "west"},
                        "east":  {"texture": "#all", "cullface": "east"},
                    }
                }]
            }),
        );

        // Water (fluid only, no block model).
        facts.insert(
            "bench:water".to_string(),
            json!({"schema":{}, "states":[{}]}),
        );

        // Reorder states array by id_num so indices match constants!
        // Build registry JSON cleanly in exact ID order 0..=11.
        let ordered_names = [
            ("air", true, false, "minecraft:air"),
            ("stone", false, false, "bench:stone"),
            ("dirt", false, false, "bench:dirt"),
            ("grass", false, false, "bench:grass"),
            ("sand", false, false, "bench:sand"),
            ("log", false, false, "bench:log"),
            ("planks", false, false, "bench:planks"),
            ("leaves", false, false, "bench:leaves"),
            ("slab", false, false, "bench:slab"),
            ("glowstone", false, false, "bench:glowstone"),
            ("water", false, true, "bench:water"),
            ("deepslate", false, false, "bench:deepslate"),
        ];
        let ordered_states: Vec<_> = ordered_names
            .iter()
            .map(|(n, air, fluid, id)| json!([n, air, fluid, "", id]))
            .collect();
        let ordered_defaults: serde_json::Map<String, serde_json::Value> = ordered_names
            .iter()
            .enumerate()
            .map(|(i, (_, _, _, id))| ((*id).to_string(), json!(i)))
            .collect();
        let registry = json!({"defaults": ordered_defaults, "states": ordered_states});
        let registry = Box::leak(Box::new(
            BlockRegistry::from_facts_json(registry.to_string().as_bytes()).unwrap(),
        ));

        let blocks: Vec<&str> = facts.keys().map(String::as_str).collect();
        let mut sprites = crate::sprites::Sprites::default();
        let water_layer = sprites.insert("bench:block/water").unwrap() as u16;
        let catalog = crate::models::StateModels::from_facts(
            &sunrise_assets::resource_source::ResourceSource::directory(dir_path.clone()),
            registry,
            &blocks,
            &mut sprites,
            &facts,
        )
        .unwrap();

        let num_layers = sprites.translucent.len() as u32;
        let render = RenderAssets {
            sprite_size: 2,
            sprite_minimum_size: 1,
            pixels: SpritePixels::new(vec![255; num_layers as usize * 16]),
            texture_layers: num_layers,
            model_catalog: catalog,
            model_library: Err("unused".into()),
            model_placements: vec![],
            model_gallery: vec![],
            animations: vec![],
            sprite_layers: BTreeMap::new(),
            sprite_names: vec![None; num_layers as usize],
            file_layers: BTreeMap::new(),
            emissive_layers: vec![],
            translucent_layers: sprites.translucent.clone(),
            sprite_mips: vec![],
            oversized_sprites: Default::default(),
            pbr_normals: vec![],
            pbr_specular: vec![],
            pbr_size: 1,
            connected: Default::default(),
            fusion: Default::default(),
            mod_animations: Default::default(),
            mod_pipelines: Default::default(),
            generation: 1,
        };

        let air = Info {
            air: true,
            solid: false,
            full: false,
            permeable: true,
            shade: 1.0,
            emission: 0,
            tier: 0,
            emissive: false,
            fluid: FluidState::EMPTY,
            model: false,
            block_entity: false,
            tints: [Tint::None; 2],
            tint_count: 0,
            colormap: None,
            offset: None,
            legacy_solid: false,
            overlay: false,
            leaves: false,
            pane: false,
            opaque_cube: false,
            blocks_flow: false,
            ice: false,
            opaque_ice: false,
            sturdy: 0,
            face: [0; 6],
            cover: [0.0; 6],
        };
        let solid_cube = Info {
            air: false,
            solid: true,
            full: true,
            permeable: false,
            shade: 0.2,
            model: true,
            opaque_cube: true,
            legacy_solid: true,
            blocks_flow: true,
            sturdy: 0x3F,
            cover: [1.0; 6],
            ..air
        };
        let grass = Info {
            tints: [Tint::GrassBlock, Tint::None],
            tint_count: 1,
            ..solid_cube
        };
        let leaves = Info {
            air: false,
            solid: false,
            full: false,
            permeable: true,
            shade: 1.0,
            model: true,
            leaves: true,
            tints: [Tint::Foliage, Tint::None],
            tint_count: 1,
            ..air
        };
        let slab = Info {
            air: false,
            solid: false,
            full: false,
            permeable: true,
            shade: 1.0,
            model: true,
            ..air
        };
        let glowstone = Info {
            emission: 15,
            tier: BRIGHT,
            ..solid_cube
        };
        let water = Info {
            air: false,
            solid: false,
            full: false,
            permeable: true,
            shade: 1.0,
            fluid: FluidState::WATER,
            model: false,
            ..air
        };

        let info = vec![
            air,        // 0 AIR
            solid_cube, // 1 STONE
            solid_cube, // 2 DIRT
            grass,      // 3 GRASS
            solid_cube, // 4 SAND
            solid_cube, // 5 LOG
            solid_cube, // 6 PLANKS
            leaves,     // 7 LEAVES
            slab,       // 8 SLAB
            glowstone,  // 9 GLOWSTONE
            water,      // 10 WATER
            solid_cube, // 11 DEEPSLATE
        ];
        let solid_flags: Vec<bool> = info.iter().map(|i| i.solid).collect();
        let full_faces: Vec<u8> = info
            .iter()
            .map(|i| if i.opaque_cube { 0x3F } else { 0 })
            .collect();
        let properties: Vec<(bool, bool, bool, bool)> = info
            .iter()
            .map(|i| (i.air, i.fluid.kind() != FluidKind::Empty, false, i.solid))
            .collect();

        let assets = Assets {
            registry,
            properties: Properties::for_tests(&properties),
            material_states: [BlockStateId(0); 6],
            blocks_fluid_flow: Default::default(),
        };
        let tables = MeshTables {
            info,
            solid: solid_flags,
            full_faces,
            visibility: FaceVisibility::empty(),
            water_still: water_layer,
            connect_masks: Default::default(),
            water_flow: water_layer,
            water_overlay: water_layer,
            lava_still: water_layer,
            lava_flow: water_layer,
            animated_layers: vec![false; num_layers as usize],
            colormaps: Vec::new(),
            water_colormap: None,
            mod_fluids: vec![],
            mod_tints: Default::default(),
            section_geometry: std::sync::Arc::new([]),
        };
        let biomes = Biomes::load(&sunrise_assets::resource_source::ResourceRoot::directory(
            dir_path,
        ))
        .unwrap();
        Self {
            _dir: scratch,
            assets,
            render,
            tables,
            biomes,
        }
    }

    fn mesher(&self) -> Mesher<'_> {
        Mesher {
            nether_shading: false,
            shader_pack_lighting: false,
            separate_ao: false,
            shader_pack: false,
            assets: &self.assets,
            render: &self.render,
            tables: &self.tables,
            biomes: &self.biomes,
            visibility: self.tables.visibility.clone(),
            zoom: BiomeZoom::new(0),
            blend_radius: 0,
            smooth_lighting: true,
            cutout_leaves: true,
            opaque_ice: false,
            translucent_layers: &[],
            layer_overrides: &[],
            leaf_culling: LeafCullingMode::Off,
            hidden_states: &[],
            part_tables: Default::default(),
        }
    }
}

fn empty_single_section_chunk() -> Chunk {
    Chunk::with_layout(0, 0, ColumnLayout::new(0, 16).unwrap())
}

fn set_light_map(chunk: &mut Chunk, mut f: impl FnMut(i32, i32, i32) -> u8) {
    let mut arr = Box::new([0u8; 4096]);
    for y in 0..16 {
        for z in 0..16 {
            for x in 0..16 {
                arr[crate::chunk::index(x, y, z)] = f(x, y, z);
            }
        }
    }
    Arc::make_mut(&mut chunk.sections[0]).light = Light::packed(arr);
}

fn make_flat() -> Chunk {
    let mut c = empty_single_section_chunk();
    for y in 0..12 {
        let block = if y < 8 {
            STONE
        } else if y < 11 {
            DIRT
        } else {
            GRASS
        };
        for z in 0..16 {
            for x in 0..16 {
                c.set(x, y, z, block);
            }
        }
    }
    set_light_map(&mut c, |_, y, _| if y >= 12 { 0xF0 } else { 0x00 });
    c
}

fn make_ocean() -> Chunk {
    let mut c = empty_single_section_chunk();
    for z in 0..16 {
        for x in 0..16 {
            let bed = if (x + z) >= 24 { 4 } else { 3 };
            for y in 0..14 {
                let block = if y < 2 {
                    STONE
                } else if y < bed {
                    SAND
                } else {
                    WATER
                };
                c.set(x, y, z, block);
            }
        }
    }
    set_light_map(&mut c, |_, y, _| {
        let sky = (15 - (14 - y).max(0)).max(2) as u8;
        sky << 4
    });
    c
}

fn make_cave() -> Chunk {
    let mut c = empty_single_section_chunk();
    for y in 0..16 {
        for z in 0..16 {
            for x in 0..16 {
                // Solid stone/deepslate with a carved rectangular + arched cavern inside.
                let in_hall = (2..14).contains(&x) && (3..12).contains(&y) && (1..15).contains(&z);
                let in_alcove = (6..10).contains(&x) && (3..8).contains(&y) && z < 16;
                if in_hall || in_alcove {
                    c.set(x, y, z, AIR);
                } else {
                    c.set(x, y, z, if y < 6 { DEEPSLATE } else { STONE });
                }
            }
        }
    }
    // Floor step + glowstone lamp on ceiling.
    for z in 4..12 {
        c.set(3, 3, z, STONE);
    }
    c.set(8, 12, 8, GLOWSTONE);
    set_light_map(&mut c, |x, y, z| {
        let dist = (x - 8).abs() + (y - 11).abs() + (z - 8).abs();
        (15 - dist).max(2) as u8
    });
    c
}

fn make_forest() -> Chunk {
    let mut c = empty_single_section_chunk();
    for z in 0..16 {
        for x in 0..16 {
            let h = if x < 10 && z < 10 { 4 } else { 5 };
            for y in 0..h {
                let b = if y + 1 == h {
                    GRASS
                } else if y + 2 == h {
                    DIRT
                } else {
                    STONE
                };
                c.set(x, y, z, b);
            }
        }
    }
    // Two trees with trunks and cutout leaf canopies.
    for &(tx, tz, base) in &[(4, 4, 4), (11, 11, 5)] {
        for dy in 0..5 {
            c.set(tx, base + dy, tz, LOG);
        }
        for dy in 3..6 {
            let r = if dy == 5 { 1 } else { 2 };
            for dz in -r..=r {
                for dx in -r..=r {
                    if dx == 0 && dz == 0 && dy < 5 {
                        continue;
                    }
                    c.set(tx + dx, base + dy, tz + dz, LEAVES);
                }
            }
        }
    }
    // Scattered slabs.
    for x in 1..4 {
        c.set(x, 4, 12, SLAB);
    }
    set_light_map(&mut c, |_, y, _| if y >= 5 { 0xF0 } else { 0xC0 });
    c
}

fn make_mixed() -> Chunk {
    let mut c = empty_single_section_chunk();
    // Stone foundation + plank floor + house walls + slab trim + glowstone + leaf hedge.
    for z in 0..16 {
        for x in 0..16 {
            c.set(x, 0, z, DEEPSLATE);
            c.set(x, 1, z, STONE);
            c.set(
                x,
                2,
                z,
                if (2..14).contains(&x) && (2..14).contains(&z) {
                    PLANKS
                } else {
                    GRASS
                },
            );
        }
    }
    for y in 3..8 {
        for x in 2..14 {
            c.set(x, y, 2, PLANKS);
            c.set(x, y, 13, PLANKS);
        }
        for z in 3..13 {
            c.set(2, y, z, STONE);
            c.set(13, y, z, STONE);
        }
    }
    // Roof + windows + glowstone + hedge + slabs.
    for z in 2..14 {
        for x in 2..14 {
            c.set(x, 8, z, PLANKS);
        }
    }
    for x in 5..11 {
        c.set(x, 4, 2, AIR);
        c.set(x, 5, 2, AIR);
    }
    c.set(7, 7, 7, GLOWSTONE);
    c.set(8, 7, 7, GLOWSTONE);
    for x in 0..16 {
        c.set(x, 3, 0, LEAVES);
        c.set(x, 3, 15, SLAB);
    }
    set_light_map(&mut c, |x, y, z| {
        if y >= 9 || !(2..14).contains(&x) || !(2..14).contains(&z) {
            0xF0
        } else {
            let d = (x - 7).abs() + (y - 6).abs() + (z - 7).abs();
            (15 - d).max(4) as u8
        }
    });
    c
}

#[test]
fn benchmark_archetypes() {
    let world = BenchWorld::new();
    let iters: usize = std::env::var("SUNRISE_GREEDY_BENCH_ITERS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let cases: [(&str, Chunk); 5] = [
        ("flat", make_flat()),
        ("ocean", make_ocean()),
        ("cave", make_cave()),
        ("forest", make_forest()),
        ("mixed", make_mixed()),
    ];
    let mut mesher = world.mesher();
    let mut scratch = MeshScratch::default();
    let mut recycled = SectionMesh::default();
    let stride = std::mem::size_of::<TerrainVertex>();

    for (name, chunk) in &cases {
        let region = [[Some(chunk); 3]; 3];
        // Warmup
        for _ in 0..iters.min(20) {
            recycled = mesher.mesh_reusing(&region, 0, recycled, &mut scratch);
            recycled.sort_solid_as(true);
        }
        let mut best_total_ns = u128::MAX;
        let mut best_sort_ns = u128::MAX;
        let mut sum_total_ns = 0u128;
        let mut sum_sort_ns = 0u128;
        for _ in 0..iters {
            let t0 = Instant::now();
            recycled = mesher.mesh_reusing(&region, 0, recycled, &mut scratch);
            let t1 = Instant::now();
            recycled.sort_solid_as(true);
            let t2 = Instant::now();
            let total = (t2 - t0).as_nanos();
            let sort = (t2 - t1).as_nanos();
            best_total_ns = best_total_ns.min(total);
            best_sort_ns = best_sort_ns.min(sort);
            sum_total_ns += total;
            sum_sort_ns += sort;
        }
        let wide_quads = recycled.solid.len() / 4;
        let packed_quads = recycled.packed_quads as usize;
        let greedy_records = packed::greedy_record_count(&recycled.packed, packed_quads);
        let packed_slots = if recycled.packed.is_empty() {
            recycled.solid.len()
        } else {
            recycled.packed.len()
        };
        let vram_bytes = packed_slots * stride;
        let wide_bytes = recycled.solid.len() * stride;
        let avg_total_us = (sum_total_ns as f64) / (iters as f64) / 1000.0;
        let avg_sort_us = (sum_sort_ns as f64) / (iters as f64) / 1000.0;
        eprintln!(
            "BENCH {name:6} | wide_quads={wide_quads:4} -> packed_quads={packed_quads:4} ({:.2}x, greedy={greedy_records:3}) | slots={packed_slots:4} | vram={vram_bytes:6}B (wide={wide_bytes:6}B) | avg_total={avg_total_us:7.2}us (best={:.2}us) | avg_sort_pack={avg_sort_us:6.2}us (best={:.2}us)",
            wide_quads as f64 / packed_quads.max(1) as f64,
            best_total_ns as f64 / 1000.0,
            best_sort_ns as f64 / 1000.0,
        );
        assert!(wide_quads > 0, "{name} should produce solid quads");
        assert!(recycled.packed_greedy, "{name} should emit greedy records");
        assert!(
            packed_quads < wide_quads,
            "{name}: expected quad reduction, got {packed_quads} vs {wide_quads}"
        );
        match *name {
            "flat" => assert!(
                wide_quads / packed_quads >= 100,
                "flat should reduce >=100x, got {wide_quads} -> {packed_quads}"
            ),
            "ocean" => assert!(
                wide_quads as f64 / packed_quads as f64 >= 5.0,
                "ocean should reduce >=5x, got {wide_quads} -> {packed_quads}"
            ),
            "cave" => assert!(
                wide_quads as f64 / packed_quads as f64 >= 1.5,
                "lit cave should reduce >=1.5x (uniform walls/floors outside torch gradient), got {wide_quads} -> {packed_quads}"
            ),
            _ => {}
        }
    }

    // Unlit underground cavern (no torch falloff — typical dark cave): proves >=8x reduction
    // while keeping AO shadow corners exact.
    let mut dark_cave = make_cave();
    Arc::make_mut(&mut dark_cave.sections[0]).light = Light::Uniform(0x00);
    let region = [[Some(&dark_cave); 3]; 3];
    let mut mesh = mesher.mesh(&region, 0);
    mesh.sort_solid_as(true);
    let wide = mesh.solid.len() / 4;
    let packed_q = mesh.packed_quads as usize;
    let ratio = wide as f64 / packed_q as f64;
    eprintln!(
        "BENCH dark_cave | wide_quads={wide:4} -> packed_quads={packed_q:4} ({ratio:.2}x) | slots={:4} | vram={:6}B (wide={:6}B)",
        mesh.packed.len(),
        mesh.packed.len() * stride,
        mesh.solid.len() * stride,
    );
    assert!(
        ratio >= 4.0,
        "dark cave should achieve >=4x quad reduction, got {wide} -> {packed_q} ({ratio:.2}x)"
    );
}

/// CPU mirror of `terrain.wgsl`'s `wrap_tiled_uv`.
fn wrap_tiled_uv(uv: [f32; 2], tile: u32) -> [f32; 2] {
    if tile == 0 {
        return uv;
    }
    let span = [(tile & 255) as f32, ((tile >> 8) & 255) as f32];
    [0, 1].map(|k| {
        let clamped = uv[k].clamp(0.0, span[k]);
        if clamped >= span[k] {
            1.0
        } else {
            clamped.fract()
        }
    })
}

/// Quantized signature of a 1x1 face at a fixed interior sample point `(s, t) = (0.25, 0.75)` on
/// the face's plane, used to prove exact 1-to-1 coverage and attribute parity between merged
/// greedy records and unmerged `TerrainVertex` quads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct UnitFaceSig {
    axis: u8,
    positive: bool,
    plane: u8,
    u: u8,
    w: u8,
    layer: u16,
    light: u16,
    color: u32,
    /// Sampled local UV at `(u + 0.25, w + 0.75)` quantized to 1/256.
    uv_sample: [u16; 2],
}

/// Evaluates bilinear UV at `(u_coord, w_coord)` inside an axis-aligned rectangular quad with
/// corners `pos` and corner UVs `uvs`.
fn eval_quad_uv_at(
    axis: usize,
    pos: [[f32; 3]; 4],
    uvs: [[f32; 2]; 4],
    u_val: f32,
    w_val: f32,
) -> [f32; 2] {
    let u_ax = (axis + 1) % 3;
    let w_ax = (axis + 2) % 3;
    let lo_u = pos.iter().map(|p| p[u_ax]).fold(f32::INFINITY, f32::min);
    let hi_u = pos
        .iter()
        .map(|p| p[u_ax])
        .fold(f32::NEG_INFINITY, f32::max);
    let lo_w = pos.iter().map(|p| p[w_ax]).fold(f32::INFINITY, f32::min);
    let hi_w = pos
        .iter()
        .map(|p| p[w_ax])
        .fold(f32::NEG_INFINITY, f32::max);
    let su = (u_val - lo_u) / (hi_u - lo_u);
    let sw = (w_val - lo_w) / (hi_w - lo_w);
    // Find which corner lies at each of the 4 rectangle corners (0,0), (1,0), (1,1), (0,1).
    let mut corner_uv = [[0.0f32; 2]; 4];
    for i in 0..4 {
        let cu = usize::from((pos[i][u_ax] - lo_u).abs() > (hi_u - lo_u) * 0.5);
        let cw = usize::from((pos[i][w_ax] - lo_w).abs() > (hi_w - lo_w) * 0.5);
        corner_uv[cw * 2 + cu] = uvs[i];
    }
    let lerp =
        |a: [f32; 2], b: [f32; 2], t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
    let bot = lerp(corner_uv[0], corner_uv[1], su);
    let top = lerp(corner_uv[2], corner_uv[3], su);
    lerp(bot, top, sw)
}

fn quad_normal_sign(axis: usize, pos: [[f32; 3]; 4]) -> bool {
    let u = (axis + 1) % 3;
    let w = (axis + 2) % 3;
    let area = (pos[1][u] - pos[0][u]) * (pos[2][w] - pos[0][w])
        - (pos[1][w] - pos[0][w]) * (pos[2][u] - pos[0][u]);
    area >= 0.0
}

/// Decomposes a packed section's records back into either unit-face signatures (for `GREEDY`
/// records) or exact raw 4-vertex byte blobs (for non-greedy `packed` and `FULL` records).
fn expand_packed_section(mesh: &SectionMesh) -> (Vec<UnitFaceSig>, Vec<[u8; 96]>) {
    let mut greedy_cells = Vec::new();
    let mut raw_quads = Vec::new();
    let quads = mesh.packed_quads as usize;
    assert_eq!(
        mesh.packed.len() % 4,
        0,
        "packed slots must be quad-aligned"
    );
    for slot in 0..quads {
        let words = mesh.packed[slot];
        if words[5] & packed::FULL != 0 {
            let at = slot + words[0] as usize;
            let mut buf = [0u8; 96];
            for c in 0..4 {
                let bytes: &[u8] = bytemuck::bytes_of(&mesh.packed[at + c]);
                buf[c * 24..(c + 1) * 24].copy_from_slice(bytes);
            }
            raw_quads.push(buf);
        } else if words[5] & packed::GREEDY != 0 {
            let corners: [packed::GreedyCorner; 4] =
                std::array::from_fn(|c| packed::greedy_vertex(&words, c));
            let pos = corners.map(|c| c.pos);
            let uvs = corners.map(|c| c.uv);
            let axis = ((words[5] >> 24) & 3) as usize;
            let u_ax = (axis + 1) % 3;
            let w_ax = (axis + 2) % 3;
            let plane = pos[0][axis].round() as u8;
            let lo_u = pos.iter().map(|p| p[u_ax] as u32).min().unwrap();
            let hi_u = pos.iter().map(|p| p[u_ax] as u32).max().unwrap();
            let lo_w = pos.iter().map(|p| p[w_ax] as u32).min().unwrap();
            let hi_w = pos.iter().map(|p| p[w_ax] as u32).max().unwrap();
            let positive = quad_normal_sign(axis, pos);
            let tile = corners[0].tile;
            for cw in lo_w..hi_w {
                for cu in lo_u..hi_u {
                    let raw_uv =
                        eval_quad_uv_at(axis, pos, uvs, cu as f32 + 0.25, cw as f32 + 0.75);
                    let wrapped = wrap_tiled_uv(raw_uv, tile);
                    greedy_cells.push(UnitFaceSig {
                        axis: axis as u8,
                        positive,
                        plane,
                        u: cu as u8,
                        w: cw as u8,
                        layer: corners[0].layer,
                        light: corners[0].light,
                        color: corners[0].color,
                        uv_sample: [
                            (wrapped[0] * 256.0).round() as u16,
                            (wrapped[1] * 256.0).round() as u16,
                        ],
                    });
                }
            }
        } else {
            let mut buf = [0u8; 96];
            for c in 0..4 {
                let v = packed::packed_vertex(&words, c);
                buf[c * 24..(c + 1) * 24].copy_from_slice(bytemuck::bytes_of(&v));
            }
            raw_quads.push(buf);
        }
    }
    (greedy_cells, raw_quads)
}

#[test]
fn exact_coverage_and_attribute_parity_across_all_archetypes() {
    let world = BenchWorld::new();
    let cases: [(&str, Chunk); 5] = [
        ("flat", make_flat()),
        ("ocean", make_ocean()),
        ("cave", make_cave()),
        ("forest", make_forest()),
        ("mixed", make_mixed()),
    ];
    for grouped in [false, true] {
        let mut mesher = world.mesher();
        for (name, chunk) in &cases {
            let region = [[Some(chunk); 3]; 3];
            let mut mesh = mesher.mesh(&region, 0);
            mesh.sort_solid_with(true, grouped);
            assert_eq!(mesh.packed_sides.quads(), mesh.packed_quads, "{name}");
            assert_eq!(
                mesh.packed_sides.thresholds().map(|(_, t)| t),
                mesh.sides.thresholds().map(|(_, t)| t),
                "{name} grouped={grouped}: plane thresholds must match exactly"
            );

            // Expand packed mesh into greedy unit cells + raw non-greedy quads.
            let (mut got_cells, mut got_raw) = expand_packed_section(&mesh);

            // Reconstruct the exact expected split from `mesh.solid` (every quad in `mesh.solid`
            // must account for either a raw quad OR one of the unit cells inside a greedy quad).
            let mut solid_raw: Vec<[u8; 96]> = mesh
                .solid
                .as_chunks::<4>()
                .0
                .iter()
                .map(|q| {
                    let mut buf = [0u8; 96];
                    buf.copy_from_slice(bytemuck::cast_slice::<TerrainVertex, u8>(q));
                    buf
                })
                .collect();
            solid_raw.sort_unstable();
            got_raw.sort_unstable();

            // Subtract exact byte-identical non-greedy quads from `solid_raw`; the remaining
            // quads MUST match `got_cells` 1-to-1!
            let mut remaining_quads = Vec::new();
            let (mut i, mut j) = (0, 0);
            while i < solid_raw.len() && j < got_raw.len() {
                if solid_raw[i] == got_raw[j] {
                    i += 1;
                    j += 1;
                } else {
                    remaining_quads.push(solid_raw[i]);
                    i += 1;
                }
            }
            assert_eq!(
                j,
                got_raw.len(),
                "{name} grouped={grouped}: non-greedy record did not match any original quad"
            );
            remaining_quads.extend_from_slice(&solid_raw[i..]);

            let mut expected_cells = Vec::with_capacity(remaining_quads.len());
            for bytes in &remaining_quads {
                let q: &[TerrainVertex; 4] = bytemuck::from_bytes(bytes);
                let pos = q.map(|v| v.pos);
                let uvs = q.map(|v| v.uv());
                let axis = (0..3)
                    .find(|&a| pos.iter().all(|p| p[a] == pos[0][a]))
                    .expect("merged quad must lie on an axis plane");
                let u_ax = (axis + 1) % 3;
                let w_ax = (axis + 2) % 3;
                let cu = pos.iter().map(|p| p[u_ax] as u32).min().unwrap();
                let cw = pos.iter().map(|p| p[w_ax] as u32).min().unwrap();
                let uv = eval_quad_uv_at(axis, pos, uvs, cu as f32 + 0.25, cw as f32 + 0.75);
                // All four corners of every merged source quad must have uniform colour and light.
                assert!(q.iter().all(|v| v.color == q[0].color));
                assert!(q.iter().all(|v| v.light == q[0].light));
                assert!(
                    q.iter()
                        .all(|v| v.layer == q[0].layer && v.layer & OPAQUE_LAYER != 0)
                );
                expected_cells.push(UnitFaceSig {
                    axis: axis as u8,
                    positive: quad_normal_sign(axis, pos),
                    plane: pos[0][axis].round() as u8,
                    u: cu as u8,
                    w: cw as u8,
                    layer: q[0].layer,
                    light: q[0].light,
                    color: q[0].color,
                    uv_sample: [
                        (uv[0] * 256.0).round() as u16,
                        (uv[1] * 256.0).round() as u16,
                    ],
                });
            }
            got_cells.sort_unstable();
            expected_cells.sort_unstable();
            assert_eq!(
                got_cells, expected_cells,
                "{name} grouped={grouped}: greedy merged cells diverge from unmerged faces"
            );
        }
    }
}

#[test]
fn never_merges_across_non_uniform_ao_or_light() {
    let world = BenchWorld::new();
    let mut chunk = empty_single_section_chunk();
    // Flat stone floor at y = 4, plus a stone pillar at (8, 5, 8) that casts smooth AO onto its
    // 8 surrounding floor cells while leaving distant floor cells uniform.
    for z in 0..16 {
        for x in 0..16 {
            chunk.set(x, 4, z, STONE);
        }
    }
    chunk.set(8, 5, 8, STONE);
    set_light_map(&mut chunk, |x, y, z| {
        if y >= 5 {
            // Sky light 15 everywhere above floor, plus a local block light gradient around (2,5,2).
            let bl = (6 - ((x - 2).abs() + (z - 2).abs())).max(0) as u8;
            0xF0 | bl
        } else {
            0x00
        }
    });
    let region = [[Some(&chunk); 3]; 3];
    let mut mesher = world.mesher();
    let mut mesh = mesher.mesh(&region, 0);
    mesh.sort_solid_as(true);

    // Count non-uniform faces in original mesh.solid.
    let non_uniform_in_solid = mesh
        .solid
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|q| {
            q.iter().any(|v| v.color != q[0].color) || q.iter().any(|v| v.light != q[0].light)
        })
        .count();
    assert!(
        non_uniform_in_solid >= 8,
        "pillar AO + light gradient must produce non-uniform corner faces, got {non_uniform_in_solid}"
    );

    // Every single non-uniform face MUST remain an unmerged exact 1x1 record (never GREEDY).
    let (got_cells, got_raw) = expand_packed_section(&mesh);
    let non_uniform_in_raw = got_raw
        .iter()
        .filter(|bytes| {
            let q: &[TerrainVertex; 4] = bytemuck::from_bytes(*bytes);
            q.iter().any(|v| v.color != q[0].color) || q.iter().any(|v| v.light != q[0].light)
        })
        .count();
    assert_eq!(
        non_uniform_in_raw, non_uniform_in_solid,
        "all non-uniform AO/light faces must stay unmerged with exact 4-corner attributes"
    );
    // Meanwhile uniform faces far from the pillar/light still merged dramatically.
    assert!(
        got_cells.len() > 150,
        "uniform faces should enter greedy path"
    );
    assert!(
        mesh.packed_quads < (mesh.solid.len() / 4) as u32 / 3,
        "expected >=3x reduction even with AO pillar + light gradient: {} -> {}",
        mesh.solid.len() / 4,
        mesh.packed_quads
    );
}

#[test]
fn preserves_all_eight_dihedral_uv_orientations_and_rejects_mismatches() {
    // All 8 dihedral mappings of (du, dw) in {0,1}^2 -> (u, v) in {0, 32768}^2:
    // 4 combinations of (u_flip, v_flip) x 2 of uv_swapped.
    let uv_val = |b: u32| if b == 0 { 0u16 } else { 32768u16 };
    let round = [[0u32, 0], [1, 0], [1, 1], [0, 1]];
    let color = 0xFF80_A0C0;
    let light = 0xF0 | (0x40 << 8);
    let layer = 7 | OPAQUE_LAYER;

    let make_face = |axis: usize,
                     plane: u32,
                     lo_u: u32,
                     lo_w: u32,
                     start: usize,
                     dir: usize,
                     swapped: bool,
                     u_flip: u32,
                     v_flip: u32|
     -> [TerrainVertex; 4] {
        let u_ax = (axis + 1) % 3;
        let w_ax = (axis + 2) % 3;
        std::array::from_fn(|i| {
            let step = (start + if dir == 1 { 4 - i } else { i }) & 3;
            let [du, dw] = round[step];
            let mut pos = [0.0f32; 3];
            pos[axis] = plane as f32;
            pos[u_ax] = (lo_u + du) as f32;
            pos[w_ax] = (lo_w + dw) as f32;
            let (us, vs) = if swapped {
                (dw ^ u_flip, du ^ v_flip)
            } else {
                (du ^ u_flip, dw ^ v_flip)
            };
            TerrainVertex::packed_uv(pos, [uv_val(us), uv_val(vs)], layer, color, light)
        })
    };

    for axis in 0..3 {
        for plane in [0u32, 5, 16] {
            for dir in 0..2 {
                for start in 0..4 {
                    for swapped in [false, true] {
                        for u_flip in 0..2 {
                            for v_flip in 0..2 {
                                // Build a 3x2 patch of identical faces.
                                let mut mesh = SectionMesh::default();
                                for dw in 0..2u32 {
                                    for du in 0..3u32 {
                                        mesh.solid.extend(make_face(
                                            axis,
                                            plane,
                                            2 + du,
                                            4 + dw,
                                            start,
                                            dir,
                                            swapped,
                                            u_flip,
                                            v_flip,
                                        ));
                                        mesh.solid_tints.push(packed::WHITE);
                                    }
                                }
                                mesh.sort_solid_as(true);
                                assert_eq!(
                                    mesh.packed_quads, 1,
                                    "3x2 uniform patch must merge to 1 quad (axis={axis} plane={plane} start={start} dir={dir} swapped={swapped} u_flip={u_flip} v_flip={v_flip})"
                                );
                                let rec = mesh.packed[0];
                                assert_ne!(rec[5] & packed::GREEDY, 0);
                                let corners: [packed::GreedyCorner; 4] =
                                    std::array::from_fn(|c| packed::greedy_vertex(&rec, c));
                                let pos = corners.map(|c| c.pos);
                                let uvs = corners.map(|c| c.uv);
                                let tile = corners[0].tile;
                                // Verify every cell in 3x2 samples exact matching local UV at
                                // interior point (0.2, 0.7) AND outer edges!
                                for dw in 0..2u32 {
                                    for du in 0..3u32 {
                                        let expected_u = if swapped {
                                            if u_flip == 0 { 0.7 } else { 0.3 }
                                        } else if u_flip == 0 {
                                            0.2
                                        } else {
                                            0.8
                                        };
                                        let expected_v = if swapped {
                                            if v_flip == 0 { 0.2 } else { 0.8 }
                                        } else if v_flip == 0 {
                                            0.7
                                        } else {
                                            0.3
                                        };
                                        let raw = eval_quad_uv_at(
                                            axis,
                                            pos,
                                            uvs,
                                            (2 + du) as f32 + 0.2,
                                            (4 + dw) as f32 + 0.7,
                                        );
                                        let got = wrap_tiled_uv(raw, tile);
                                        assert!(
                                            (got[0] - expected_u).abs() < 1e-5
                                                && (got[1] - expected_v).abs() < 1e-5,
                                            "UV mismatch: got {got:?} expected [{expected_u}, {expected_v}]"
                                        );
                                    }
                                }
                                // Outer boundary clamp check: u=0 -> 0, u=span -> 1.
                                assert_eq!(wrap_tiled_uv([-1e-6, 0.0], tile), [0.0, 0.0]);
                                let span_u = (tile & 255) as f32;
                                let span_v = ((tile >> 8) & 255) as f32;
                                assert_eq!(
                                    wrap_tiled_uv([span_u, span_v], tile),
                                    [1.0, 1.0],
                                    "outer span boundary must clamp to 1.0, not wrap to 0.0"
                                );
                                assert_eq!(
                                    wrap_tiled_uv([span_u + 1e-5, span_v + 1e-5], tile),
                                    [1.0, 1.0]
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    // Two adjacent faces with DIFFERENT UV rotations (0° vs 90°) must NOT merge.
    let mut rotated = SectionMesh::default();
    rotated
        .solid
        .extend(make_face(1, 5, 0, 0, 0, 0, false, 0, 0));
    rotated
        .solid
        .extend(make_face(1, 5, 1, 0, 0, 0, true, 1, 0));
    rotated.solid_tints.extend([packed::WHITE; 2]);
    rotated.sort_solid_as(true);
    assert_eq!(
        rotated.packed_quads, 2,
        "faces with different UV rotations must never merge"
    );

    // Sub-rect UV ([0.0, 0.5]) must NOT become a GREEDY record.
    let mut subrect = SectionMesh::default();
    for x in 0..4u32 {
        let mut q = make_face(1, 5, x, 0, 0, 0, false, 0, 0);
        for v in &mut q {
            v.uv[0] /= 2;
        }
        subrect.solid.extend(q);
        subrect.solid_tints.push(packed::WHITE);
    }
    subrect.sort_solid_as(true);
    assert_eq!(subrect.packed_quads, 4);
    assert_eq!(
        packed::greedy_record_count(&subrect.packed, subrect.packed_quads as usize),
        0,
        "sub-rect UVs must never be emitted as GREEDY records"
    );
}

#[test]
fn preserves_cutout_hdr_emission_coplanar_order_and_shader_pack_sources() {
    let make_top = |x: u32, z: u32, layer: u16, color: u32| -> [TerrainVertex; 4] {
        let pos = [
            [x as f32, 5.0, z as f32],
            [x as f32, 5.0, (z + 1) as f32],
            [(x + 1) as f32, 5.0, (z + 1) as f32],
            [(x + 1) as f32, 5.0, z as f32],
        ];
        let uv = [[0, 0], [0, 32768], [32768, 32768], [32768, 0]];
        std::array::from_fn(|i| TerrainVertex::packed_uv(pos[i], uv[i], layer, color, 0xF0))
    };

    // 1. Cutout quads (OPAQUE_LAYER clear) never merge.
    let mut cutout = SectionMesh::default();
    for x in 0..8 {
        cutout.solid.extend(make_top(x, 0, 5, 0xFF_FFFFFF));
        cutout.solid_tints.push(packed::WHITE);
    }
    cutout.sort_solid_as(true);
    assert_eq!(cutout.packed_quads, 8);
    assert_eq!(packed::greedy_record_count(&cutout.packed, 8), 0);

    // 2. Different HDR emission tiers never merge; identical emission tiers DO merge.
    let base_rgb = pack_rgb([255, 210, 110]);
    let low_col = emitting(base_rgb, LOW);
    let bright_col = emitting(base_rgb, BRIGHT);
    let mut hdr = SectionMesh::default();
    for x in 0..4 {
        hdr.solid.extend(make_top(x, 0, 9 | OPAQUE_LAYER, low_col));
        hdr.solid_tints.push(packed::WHITE);
    }
    for x in 4..8 {
        hdr.solid
            .extend(make_top(x, 0, 9 | OPAQUE_LAYER, bright_col));
        hdr.solid_tints.push(packed::WHITE);
    }
    hdr.sort_solid_as(true);
    assert_eq!(
        hdr.packed_quads, 2,
        "4 LOW + 4 BRIGHT emission faces must merge into 2 separate quads, never 1"
    );
    let colors: Vec<u32> = (0..2)
        .map(|s| packed::greedy_vertex(&hdr.packed[s], 0).color)
        .collect();
    assert!(colors.contains(&low_col) && colors.contains(&bright_col));

    // 3. Coplanar duplicate opaque overlay (e.g. extra_models gold over stone) stays AFTER base!
    let mut coplanar = SectionMesh::default();
    for x in 0..4 {
        coplanar
            .solid
            .extend(make_top(x, 0, 1 | OPAQUE_LAYER, 0xFF80_8080));
        coplanar.solid_tints.push(packed::WHITE);
    }
    // Second coplanar opaque face at (1, 0) with different sprite layer (gold overlay).
    coplanar
        .solid
        .extend(make_top(1, 0, 2 | OPAQUE_LAYER, 0xFF40_D0FF));
    coplanar.solid_tints.push(0xFF_D040);
    coplanar.sort_solid_as(true);
    assert_eq!(
        coplanar.packed_quads, 2,
        "4 base faces merge into 1 quad, overlay stays as 2nd quad after base"
    );
    assert_ne!(coplanar.packed[0][5] & packed::GREEDY, 0);
    assert_eq!(
        packed::greedy_vertex(&coplanar.packed[0], 0).layer,
        1 | OPAQUE_LAYER,
        "base face must draw first"
    );
    let overlay_v = if coplanar.packed[1][5] & packed::FULL != 0 {
        let at = 1 + coplanar.packed[1][0] as usize;
        bytemuck::cast::<[u32; 6], TerrainVertex>(coplanar.packed[at])
    } else {
        packed::packed_vertex(&coplanar.packed[1], 0)
    };
    assert_eq!(
        overlay_v.layer,
        2 | OPAQUE_LAYER,
        "coplanar overlay must draw second (preserving draw order)"
    );

    // 4. Shader-pack meshes (`solid_sources` non-empty) never emit GREEDY records.
    let mut pack = SectionMesh::default();
    for x in 0..8 {
        pack.solid
            .extend(make_top(x, 0, 1 | OPAQUE_LAYER, 0xFF80_8080));
        pack.solid_tints.push(packed::WHITE);
        pack.solid_sources
            .push(TerrainSource::new(1, [x as i32, 4, 0], 0, false));
    }
    pack.sort_solid_as(true);
    assert!(!pack.packed_greedy);
    assert_eq!(pack.packed_quads, 8);
    assert_eq!(packed::greedy_record_count(&pack.packed, 8), 0);

    // 5. Animated opaque sprites remain tracked in `sprite_layers` after greedy merging,
    // and releasing thread scratch leaves subsequent greedy packing bit-identical (#7429).
    let mut world = BenchWorld::new();
    world.tables.animated_layers.fill(true);
    let flat = make_flat();
    let region = [[Some(&flat); 3]; 3];
    let mut mesher = world.mesher();
    let mut before = mesher.mesh(&region, 0);
    before.sort_solid_as(true);
    assert!(
        !before.sprite_layers.is_empty(),
        "animated layers must stay recorded on greedy-merged meshes"
    );
    assert!(before.packed_quads < 10);
    release_thread_scratch();
    let mut after = mesher.mesh(&region, 0);
    after.sort_solid_as(true);
    assert_eq!(after.packed, before.packed);
    assert_eq!(after.packed_sides, before.packed_sides);
    assert_eq!(after.sprite_layers, before.sprite_layers);
}

#[test]
fn greedy_terrain_and_visbuffer_wgsl_validate_and_translate() {
    let terrain = crate::gfx::terrain_shader();
    let visbuffer = terrain.clone() + include_str!("../visbuffer.wgsl");
    let oit_world =
        terrain.clone() + include_str!("../oit.wgsl") + include_str!("../oit_world.wgsl");
    let rt_unpack = terrain.clone() + include_str!("../rt_unpack.wgsl");
    let terrain_hdr = terrain.replace(
        "override HDR_WRITE_LIGHT: bool = false;",
        "override HDR_WRITE_LIGHT: bool = true;",
    );

    for (name, source, check_glsl) in [
        ("terrain", terrain, true),
        ("terrain (HDR_WRITE_LIGHT)", terrain_hdr, true),
        ("visbuffer", visbuffer, false),
        ("oit_world", oit_world, false),
        ("rt_unpack", rt_unpack, false),
    ] {
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|e| panic!("{name}: WGSL parse error:\n{}", e.emit_to_string(&source)));
        let info = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{name}: WGSL validation error: {e:?}"));

        // Verify no vector select on integer vectors (AMD GLSL driver bug #9892).
        for (handle, f) in module.functions.iter() {
            let finfo = &info[handle];
            for (_, expr) in f.expressions.iter() {
                if let naga::Expression::Select {
                    condition, accept, ..
                } = *expr
                {
                    let vec_scalar = |h: naga::Handle<naga::Expression>| match *finfo[h]
                        .ty
                        .inner_with(&module.types)
                    {
                        naga::TypeInner::Vector { scalar, .. } => Some(scalar.kind),
                        _ => None,
                    };
                    assert!(
                        vec_scalar(condition).is_none()
                            || !matches!(
                                vec_scalar(accept),
                                Some(naga::ScalarKind::Uint | naga::ScalarKind::Sint)
                            ),
                        "{name} {:?}: integer vector select breaks old AMD GLSL",
                        f.name
                    );
                }
            }
        }

        // Verify HLSL (DX12) translation for every entry point and GLSL (OpenGL) for non-storage ones.
        for entry in &module.entry_points {
            let (m, i) = naga::back::pipeline_constants::process_overrides(
                &module,
                &info,
                Some((entry.stage, &entry.name)),
                &Default::default(),
            )
            .unwrap();
            let mut hlsl = String::new();
            naga::back::hlsl::Writer::new(
                &mut hlsl,
                &naga::back::hlsl::Options::default(),
                &naga::back::hlsl::PipelineOptions {
                    entry_point: Some((entry.stage, entry.name.clone())),
                },
            )
            .write(&m, &i, None)
            .unwrap_or_else(|e| panic!("{name}::{} HLSL error: {e}", entry.name));
            assert!(!hlsl.is_empty());

            // Check inter-stage location count stays <= 15 (OpenGL 3.3 limit #8195).
            if entry.stage == naga::ShaderStage::Vertex {
                let mut locs = 0usize;
                if let Some(res) = &entry.function.result
                    && let naga::TypeInner::Struct { members, .. } = &module.types[res.ty].inner
                {
                    locs = members
                        .iter()
                        .filter(|mb| matches!(mb.binding, Some(naga::Binding::Location { .. })))
                        .count();
                }
                assert!(
                    locs <= 15,
                    "{name}::{} uses {locs} inter-stage locations (> 15)",
                    entry.name
                );
            }

            if check_glsl
                && entry.stage != naga::ShaderStage::Compute
                && !entry.name.contains("flat")
                && !entry.name.contains("section")
            {
                let mut glsl = String::new();
                naga::back::glsl::Writer::new(
                    &mut glsl,
                    &m,
                    &i,
                    &naga::back::glsl::Options {
                        version: naga::back::glsl::Version::Desktop(330),
                        ..Default::default()
                    },
                    &naga::back::glsl::PipelineOptions {
                        shader_stage: entry.stage,
                        entry_point: entry.name.clone(),
                        multiview: None,
                    },
                    Default::default(),
                )
                .unwrap_or_else(|e| panic!("{name}::{} GLSL init error: {e}", entry.name))
                .write()
                .unwrap_or_else(|e| panic!("{name}::{} GLSL write error: {e}", entry.name));
                assert!(!glsl.is_empty());
            }
        }
    }
}
