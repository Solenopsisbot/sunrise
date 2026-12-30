use super::*;

/// Two states: a dim, tinted End-like one (green ambient, no sky light) and a night with
/// night vision, a boss bar and some darkness.
const STATES: [LightmapInfo; 2] = [
    LightmapInfo {
        sky_factor: 0.0,
        block_factor: 1.4,
        night_vision: 0.0,
        darkness: 0.0,
        boss_darkening: 0.0,
        brightness: 1.0,
        block_light_tint: [1.0, 0.847, 0.549],
        sky_light_color: [0.675, 0.376, 0.804],
        ambient_color: [0.247, 0.278, 0.247],
        night_vision_color: [0.6; 3],
    },
    LightmapInfo {
        sky_factor: 0.701,
        block_factor: 1.448,
        night_vision: 0.325,
        darkness: 0.091,
        boss_darkening: 0.499,
        brightness: 0.473,
        block_light_tint: [1.0, 0.598, 0.319],
        sky_light_color: [0.805, 0.815, 1.0],
        ambient_color: [0.03, 0.023, 0.036],
        night_vision_color: [0.6; 3],
    },
];

/// The probe shader's state: values a unorm byte holds exactly (0.6 is 153 of 255, 0.4 is 102).
const PROBE: LightmapInfo = LightmapInfo {
    sky_factor: 0.6,
    night_vision_color: [0.0, 0.4, 0.0],
    ..STATES[1]
};

/// `LightmapInfo` as `lightmap.fsh` declares it in std140: six floats, then four vec3s each on
/// its own 16 bytes.
#[test]
fn the_lightmap_info_block_is_laid_out_as_std140() {
    let bytes = STATES[1].std140();
    let f: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    assert_eq!(f.len(), 24);
    assert_eq!(f[..6], [0.701, 1.448, 0.325, 0.091, 0.499, 0.473]);
    assert_eq!(f[8..11], [1.0, 0.598, 0.319]);
    assert_eq!(f[12..15], [0.805, 0.815, 1.0]);
    assert_eq!(f[16..19], [0.03, 0.023, 0.036]);
    assert_eq!(f[20..23], [0.6; 3]);
    assert_eq!([f[6], f[7], f[11], f[15], f[19], f[23]], [0.0; 6]);
}

/// The adapter's device, or none (said on stderr) where the machine has no adapter.
fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let device = crate::gfx::test_gpu::optional_device();
    if device.is_none() {
        eprintln!("skipped: no adapter");
    }
    device.map(|(_, device, queue)| (device, queue))
}

/// A 16x16 light texture to draw into.
fn target(device: &wgpu::Device) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: 16,
            height: 16,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// The light texture `core` draws for `info`, read back through its own readback (the copy,
/// the mapping after the submission, then `collect`): RGBA rows of sky level by block level.
fn draw(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    core: &mut CoreLightmap,
    info: &LightmapInfo,
) -> [u8; 16 * 16 * 4] {
    draw_with(device, queue, core, info, None)
}

/// [`draw`] with `poly_globals` uploaded.
fn draw_with(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    core: &mut CoreLightmap,
    info: &LightmapInfo,
    poly_globals: Option<&super::super::expression_blocks::PolyGlobalsBytes>,
) -> [u8; 16 * 16 * 4] {
    let target = target(device);
    let mut uploads = super::super::upload::Uploads::new(device);
    let mut encoder = device.create_command_encoder(&Default::default());
    core.extra.set_globals(poly_globals);
    core.upload(&mut uploads, &mut encoder, [0; 48], info);
    core.draw(
        &mut encoder,
        &target,
        &target.create_view(&Default::default()),
    );
    uploads.finish(&encoder);
    queue.submit([encoder.finish()]);
    (core.submitted().expect("a readback"))();
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let mut pixels = [0u8; 16 * 16 * 4];
    assert!(core.collect(&mut pixels), "read back");
    pixels
}

/// A pack's own shader: each texel's block level in red, its sky level in green, `SkyFactor`
/// in blue and `NightVisionColor`'s green in alpha.
const PROBE_FSH: &str = "#version 330\nlayout(std140) uniform LightmapInfo {\n\
    float SkyFactor;\n    float BlockFactor;\n    float NightVisionFactor;\n\
    float DarknessScale;\n    float BossOverlayWorldDarkeningFactor;\n    float BrightnessFactor;\n\
    vec3 BlockLightTint;\n    vec3 SkyLightColor;\n    vec3 AmbientColor;\n    vec3 NightVisionColor;\n\
} lightmapInfo;\n\
    layout(location = 0) in vec2 texCoord;\nlayout(location = 0) out vec4 fragColor;\n\
    void main() {\n    float block_level = floor(texCoord.x * 16) / 15;\n\
        float sky_level = floor(texCoord.y * 16) / 15;\n\
        fragColor = vec4(block_level, sky_level, lightmapInfo.SkyFactor, \
        lightmapInfo.NightVisionColor.g);\n}\n";

const SCREENQUAD_VSH: &str = "#version 330\nlayout(location = 0) out vec2 texCoord;\n\
    void main() {\n    vec2 uv = vec2((gl_VertexIndex << 1) & 2, gl_VertexIndex & 2);\n\
        gl_Position = vec4(uv * vec2(2, 2) + vec2(-1, -1), 0, 1);\n    texCoord = uv;\n}\n";

/// A `LightmapInfo` with a member past 26.3's (an older one's shape): vanilla's builder takes it
/// (it checks a descriptor's name, type and dimension, not a block's size), and the pipeline is
/// made with the block bound at the shader's size, the member reading zero beside the values
/// `Lightmap.render` writes: the texture is the one [`PROBE_FSH`] draws, `Older` adding nothing.
#[test]
#[ignore = "daily"]
fn a_pack_lightmap_with_an_older_larger_info_block_draws() {
    let _gpu = crate::gfx::test_gpu::lock();
    let Some((device, queue)) = device() else {
        eprintln!("skipped: no adapter");
        return;
    };
    let fsh = PROBE_FSH
        .replace(
            "vec3 NightVisionColor;\n",
            "vec3 NightVisionColor;\n    vec4 Older;\n",
        )
        .replace(
            "lightmapInfo.NightVisionColor.g);",
            "lightmapInfo.NightVisionColor.g + lightmapInfo.Older.x);",
        );
    let program = crate::core_shader::translate_core_with(
        SCREENQUAD_VSH,
        &fsh,
        &[],
        &|_| None,
        &GLUE,
        &|b| b == INFO_BLOCK,
    )
    .expect("the shaders translate");
    let mut core = lightmap_for(&device, Some(&program), &[], ShaderOrigin::Vanilla)
        .unwrap_or_else(|e| panic!("{e}"));
    core.set_readback(&device, true);
    let pixels = draw(&device, &queue, &mut core, &PROBE);
    for (sky, block) in [(0usize, 0usize), (3, 5), (15, 15)] {
        let got = &pixels[(sky * 16 + block) * 4..][..4];
        let want = [block as u8 * 17, sky as u8 * 17, 153, 102];
        assert_eq!(got, want, "sky {sky} block {block}");
    }
}

/// The pack's shader covers the whole texture with row `n` at sky level `n` and column `n` at
/// block level `n` (GL's rows run from the bottom), reads `LightmapInfo` where `Lightmap.render`
/// writes it, and its pixels come back for F3's lightmap chart.
#[test]
#[ignore = "daily"]
fn a_pack_lightmap_shader_fills_the_texture_by_sky_row_and_block_column() {
    let _gpu = crate::gfx::test_gpu::lock();
    let Some((device, queue)) = device() else {
        return;
    };
    let program = crate::core_shader::translate_core_with(
        SCREENQUAD_VSH,
        PROBE_FSH,
        &[],
        &|_| None,
        &GLUE,
        &|b| b == INFO_BLOCK,
    )
    .expect("the shaders translate");
    let mut core = CoreLightmap::new(&device, &program, &[], ShaderOrigin::Vanilla)
        .expect("the lightmap pipeline");
    core.set_readback(&device, true);
    let pixels = draw(&device, &queue, &mut core, &PROBE);
    for sky in 0..16usize {
        for block in 0..16usize {
            let got = &pixels[(sky * 16 + block) * 4..][..4];
            // Level n of 15 is byte 17n; `SkyFactor` 0.6 is 153, `NightVisionColor.g` 0.4 is 102.
            let want = [block as u8 * 17, sky as u8 * 17, 153, 102];
            assert_eq!(got, want, "sky {sky} block {block}");
        }
    }
    // Frames read back out of their buffers' order: the newest one wins. P lands in buffer 0
    // and is taken in; Q goes to buffer 1, R to buffer 0 again, and both land before F3 looks.
    let frame = |core: &mut CoreLightmap, info: &LightmapInfo, poll: bool| {
        let (buffer, data) = core.uniforms([0; 48], info);
        queue.write_buffer(buffer, 0, data);
        let mut encoder = device.create_command_encoder(&Default::default());
        let target = target(&device);
        core.draw(
            &mut encoder,
            &target,
            &target.create_view(&Default::default()),
        );
        queue.submit([encoder.finish()]);
        (core.submitted().expect("a readback"))();
        if poll {
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        }
    };
    let mut pixels = [0u8; 16 * 16 * 4];
    frame(&mut core, &STATES[0], true);
    frame(&mut core, &PROBE, false);
    assert!(core.collect(&mut pixels), "P");
    frame(&mut core, &STATES[0], true);
    assert!(core.collect(&mut pixels));
    assert_eq!(pixels[2], 0, "R's SkyFactor (0), not Q's (153)");
}

fn resources() -> std::path::PathBuf {
    std::env::var_os("SUNRISE_RESOURCES")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../.local/sunrise-client")
                .join(sunrise_core::VANILLA_VERSION)
        })
}

/// The light textures vanilla's `lightmap.fsh` draws for [`STATES`], every texel
/// (`core_lightmap_vanilla.hex`): not Sunrise's, but `lightmap.fsh`'s math run line by line in
/// float32 by an independent script (numpy, written for this test), rounded to the nearest byte
/// as a unorm target stores it. The states are picked so that every channel of every texel is
/// at least 0.005 of a byte from a rounding tie, far past float32's error, so a driver that
/// stores a unorm byte as the nearest one (lavapipe, which the daily GPU lane runs) stores these
/// bytes. Vulkan only says a driver *should* store the nearest byte (spec, "Conversion from
/// Floating-Point to Normalized Fixed-Point"): RADV packs the colour to half floats rounded
/// toward zero before storing it, so it stores 196 for state 0's texel at sky 0, block 3
/// (196.574 here), and NVIDIA's driver to half floats rounded to nearest, so it stores 224 for
/// the green at sky 0, block 5 (224.546). [`stores_the_nearest_byte`] tells them apart.
fn vanilla_textures() -> [[u8; 16 * 16 * 4]; 2] {
    let mut out = [[0u8; 16 * 16 * 4]; 2];
    let mut state = 0;
    let mut at = 0;
    for line in include_str!("core_lightmap_vanilla.hex").lines() {
        if let Some(n) = line.strip_prefix("# state ") {
            state = n.parse().expect("a state");
            at = 0;
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        for texel in line.split(' ') {
            for byte in 0..4 {
                out[state][at] = u8::from_str_radix(&texel[byte * 2..byte * 2 + 2], 16).unwrap();
                at += 1;
            }
        }
    }
    out
}

/// A shader storing 224.505 of 255 in red (0.8804118) and 224.495 in blue (0.8803725): 0.005
/// of a byte either side of the 224.5 tie, the smallest margin any texel of [`STATES`] keeps from
/// a tie (state 1, sky 12, block 9: green 154.4943). The nearest byte stores 225 and 224. A half
/// float, a 10-bit or a 12-bit intermediate cannot tell the two apart and stores them alike.
/// `SkyFactor` in green keeps `LightmapInfo` read.
const ROUNDING_FSH: &str = "#version 330\nlayout(std140) uniform LightmapInfo {\n\
    float SkyFactor;\n} lightmapInfo;\n\
    layout(location = 0) in vec2 texCoord;\nlayout(location = 0) out vec4 fragColor;\n\
    void main() {\n    fragColor = vec4(0.8804118, lightmapInfo.SkyFactor, 0.8803725, 1.0);\n}\n";

/// Whether the adapter stores a unorm byte as the nearest one to the float32 colour to within the
/// margin [`STATES`] needs, as [`vanilla_textures`] does: lavapipe, which the daily GPU lane runs,
/// does; RADV and NVIDIA's driver go through half floats first.
fn stores_the_nearest_byte(device: &wgpu::Device, queue: &wgpu::Queue) -> bool {
    let program = crate::core_shader::translate_core_with(
        SCREENQUAD_VSH,
        ROUNDING_FSH,
        &[],
        &|_| None,
        &GLUE,
        &|b| b == INFO_BLOCK,
    )
    .expect("the shaders translate");
    let mut core = CoreLightmap::new(device, &program, &[], ShaderOrigin::Vanilla)
        .expect("the lightmap pipeline");
    core.set_readback(device, true);
    let pixels = draw(device, queue, &mut core, &PROBE);
    match (pixels[0], pixels[2]) {
        (225, 224) => true,
        (above @ (224 | 225), below @ (224 | 225)) => {
            eprintln!("224.505 and 224.495 of 255 stored as {above} and {below}");
            false
        }
        other => panic!("224.505 and 224.495 of 255 stored as {other:?}"),
    }
}

/// Vanilla's own `screenquad` and `lightmap` through the pack path draw vanilla's light texture
/// exactly, all 256 texels, in two lighting states ([`vanilla_textures`]), row by sky level and
/// column by block level. An adapter that does not store the nearest byte (RADV, NVIDIA) skips
/// it, as its conversion, not the shader's math, moves some texels down a step; under
/// `SUNRISE_GPU_TESTS_REQUIRE_ADAPTER=1` (the daily GPU lane) it fails instead, so the lane
/// never passes with no texel checked.
#[test]
#[ignore = "daily"]
fn vanillas_lightmap_shaders_draw_vanillas_light_texture() {
    let _gpu = crate::gfx::test_gpu::lock();
    let root = crate::resource_source::ResourceSource::directory(resources());
    let shader = |name: &str| root.read_to_string(&format!("assets/minecraft/shaders/core/{name}"));
    let (Ok(vertex), Ok(fragment)) = (shader("screenquad.vsh"), shader("lightmap.fsh")) else {
        eprintln!(
            "skipped: no prepared resources at {}",
            resources().display()
        );
        return;
    };
    let include = |id: &str| {
        let (namespace, path) = id.split_once(':')?;
        root.read_to_string(&format!("assets/{namespace}/{path}"))
            .ok()
    };
    let program =
        crate::core_shader::translate_core_with(&vertex, &fragment, &[], &include, &GLUE, &|b| {
            b == INFO_BLOCK
        })
        .expect("vanilla's lightmap shaders translate");
    let Some((device, queue)) = device() else {
        return;
    };
    if !stores_the_nearest_byte(&device, &queue) {
        crate::gfx::test_gpu::skip_or_fail(
            "this adapter does not store a unorm byte as the nearest one",
        );
        return;
    }
    let mut core = CoreLightmap::new(&device, &program, &[], ShaderOrigin::Vanilla)
        .expect("the lightmap pipeline");
    core.set_readback(&device, true);
    let expected = vanilla_textures();
    for (info, want) in STATES.iter().zip(expected) {
        let gpu = draw(&device, &queue, &mut core, info);
        for sky in 0..16 {
            for block in 0..16 {
                let i = (sky * 16 + block) * 4;
                assert_eq!(gpu[i..i + 4], want[i..i + 4], "sky {sky} block {block}");
            }
        }
    }
}

/// F3's lightmap chart closed (the default), a frame draws the texture and copies nothing:
/// no readback buffer exists and nothing is mapped after the submission. Opened, the frame's
/// texture comes back; closed again, the buffers go, and a chart opened later starts from new
/// buffers rather than an old frame's copy.
#[test]
#[ignore = "daily"]
fn the_light_texture_is_read_back_only_while_f3_charts_it() {
    let _gpu = crate::gfx::test_gpu::lock();
    let Some((device, queue)) = device() else {
        return;
    };
    let program = crate::core_shader::translate_core_with(
        SCREENQUAD_VSH,
        PROBE_FSH,
        &[],
        &|_| None,
        &GLUE,
        &|b| b == INFO_BLOCK,
    )
    .expect("the shaders translate");
    let mut core = CoreLightmap::new(&device, &program, &[], ShaderOrigin::Vanilla)
        .expect("the lightmap pipeline");
    // One frame: its uniforms, its draw, its submission, and the readback it starts (if any).
    let frame = |core: &mut CoreLightmap, info: &LightmapInfo| {
        let (buffer, data) = core.uniforms([0; 48], info);
        queue.write_buffer(buffer, 0, data);
        let mut encoder = device.create_command_encoder(&Default::default());
        let target = target(&device);
        core.draw(
            &mut encoder,
            &target,
            &target.create_view(&Default::default()),
        );
        queue.submit([encoder.finish()]);
        let started = core.submitted().map(|read| read()).is_some();
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        started
    };
    assert!(core.readback.is_none(), "closed when made");
    assert!(!frame(&mut core, &PROBE), "no copy while closed");
    let mut pixels = [7u8; 16 * 16 * 4];
    assert!(!core.collect(&mut pixels));
    assert_eq!(pixels, [7; 16 * 16 * 4], "nothing read while closed");

    core.set_readback(&device, true);
    assert!(frame(&mut core, &PROBE), "a copy while open");
    assert!(core.collect(&mut pixels));
    // PROBE's SkyFactor (0.6, 153 of 255) in blue.
    assert_eq!(pixels[2], 153);

    // A copy is mapped and waiting when the chart closes: the buffers go with it.
    assert!(frame(&mut core, &STATES[0]));
    core.set_readback(&device, false);
    assert!(core.readback.is_none());
    assert!(!frame(&mut core, &STATES[0]), "no copy once closed");
    core.set_readback(&device, true);
    let mut fresh = [7u8; 16 * 16 * 4];
    assert!(
        !core.collect(&mut fresh),
        "the copy from before the close is gone"
    );
    assert_eq!(fresh, [7; 16 * 16 * 4]);
}

/// A pack's lightmap whose vertex stage reads expression uniforms `V0`, `V1`, ... (`vertex` of
/// them) and whose fragment stage reads `F0`, `F1`, ... (`fragment`), with every one's
/// expression from its `shader_modifiers` file, resolved as the atlas resolves them. The
/// fragment writes `F0` in red, `SkyFactor` in green and `F1` in blue.
fn expression_lightmap(vertex: usize, fragment: usize) -> (Translated, Vec<ExpressionUniform>) {
    let block =
        |name: String| format!("layout(std140) uniform {name} {{\n    float {name}v;\n}};\n");
    let blocks = |prefix: &str, n: usize| -> String {
        (0..n).map(|i| block(format!("{prefix}{i}"))).collect()
    };
    let reads = |prefix: &str, n: usize, from: usize| -> String {
        (from..n)
            .map(|i| format!(" + 0.0 * {prefix}{i}v"))
            .collect()
    };
    let vsh = format!(
        "#version 330\n{}layout(location = 0) out vec2 texCoord;\nvoid main() {{\n    \
         vec2 uv = vec2((gl_VertexIndex << 1) & 2, gl_VertexIndex & 2);\n    \
         gl_Position = vec4(uv * vec2(2, 2) + vec2(-1, -1), 0.0{}, 1);\n    texCoord = uv;\n}}\n",
        blocks("V", vertex),
        reads("V", vertex, 0)
    );
    let second = if fragment > 1 { "F1v" } else { "0.0" };
    let fsh = format!(
        "#version 330\nlayout(std140) uniform LightmapInfo {{\n    float SkyFactor;\n}} info;\n\
         {}layout(location = 0) in vec2 texCoord;\nlayout(location = 0) out vec4 fragColor;\n\
         void main() {{\n    fragColor = vec4(F0v{}, info.SkyFactor, {second}, 1.0);\n}}\n",
        blocks("F", fragment),
        reads("F", fragment, 2)
    );
    let program =
        crate::core_shader::translate_core_with(&vsh, &fsh, &[], &|_| None, &GLUE, &|_| true)
            .expect("the shaders translate");
    let names: Vec<String> = (0..vertex)
        .map(|i| format!("V{i}"))
        .chain((0..fragment).map(|i| format!("F{i}")))
        .collect();
    let file: serde_json::Map<String, serde_json::Value> =
        names.iter().map(|n| (n.clone(), "0".into())).collect();
    let pack = sunrise_assets::resource_source::ResourceSource::indexed(
        [(
            "assets/minecraft/polytone/shader_modifiers/core/lightmap.json".to_owned(),
            sunrise_assets::resource_source::Resource::bytes(
                serde_json::Value::Object(file).to_string().into_bytes(),
            ),
        )]
        .into_iter()
        .collect(),
    );
    let modifiers = crate::polytone_post::ShaderModifiers::read(&pack, Default::default());
    let expressions = modifiers
        .resolve((SHADERS[0], SHADERS[1]), &program, &[INFO_BLOCK])
        .expect("the uniforms resolve");
    (program, expressions)
}

/// The expression uniforms' values (`Renderer::evaluate_pack_expressions`) reach the blocks the
/// fragment stage reads, each its own, beside `LightmapInfo`: exact bytes for values a unorm
/// byte holds (0.2 is 51, 0.6 is 153), the two in channels of their own.
#[test]
#[ignore = "daily"]
fn a_lightmap_shader_reads_its_expression_uniforms_values() {
    let _gpu = crate::gfx::test_gpu::lock();
    let Some((device, queue)) = device() else {
        return;
    };
    let (program, expressions) = expression_lightmap(0, 2);
    let mut core = CoreLightmap::new(&device, &program, &expressions, ShaderOrigin::Vanilla)
        .expect("the pipeline");
    core.set_readback(&device, true);
    let names: Vec<String> = (core.extra.values().iter())
        .map(|(e, _)| e.name.clone())
        .collect();
    assert_eq!(names, ["F0", "F1"]);
    // 0.2 is 51 of 255 and 0.6 is 153; `SkyFactor` 0.6 in green.
    for (first, second, texel) in [
        (0.2, 0.6, [51, 153, 153, 255]),
        (0.6, 0.2, [153, 153, 51, 255]),
    ] {
        core.extra.values()[0].1 = first;
        core.extra.values()[1].1 = second;
        let pixels = draw(&device, &queue, &mut core, &PROBE);
        for drawn in pixels.chunks(4) {
            assert_eq!(drawn, texel);
        }
    }
}

/// Polytone's `PolyGlobals` from the built-in `polytone_globals.glsl` beside `LightmapInfo` and
/// an expression uniform, each in its own block: the player's block height (64) in red,
/// `SkyFactor` (0.6, 153) in green and `F0` (0.2, 51) in blue, exact bytes; zeros when no
/// globals are given.
#[test]
#[ignore = "daily"]
fn a_lightmap_shader_reads_poly_globals() {
    let _gpu = crate::gfx::test_gpu::lock();
    let Some((device, queue)) = device() else {
        return;
    };
    let fsh = "#version 330\n#moj_import <polytone_globals.glsl>\n\
        layout(std140) uniform LightmapInfo {\n    float SkyFactor;\n} info;\n\
        layout(std140) uniform F0 {\n    float F0v;\n};\n\
        layout(location = 0) in vec2 texCoord;\nlayout(location = 0) out vec4 fragColor;\n\
        void main() {\n    fragColor = vec4(float(PolyPlayerBlockPos.y) / 255.0, info.SkyFactor, \
        F0v, 1.0);\n}\n";
    let include = |id: &str| {
        sunrise_polytone::globals::is_include(id)
            .then(|| sunrise_polytone::globals::GLSL.to_owned())
    };
    let program =
        crate::core_shader::translate_core_with(SCREENQUAD_VSH, fsh, &[], &include, &GLUE, &|_| {
            true
        })
        .expect("the shaders translate");
    let pack = sunrise_assets::resource_source::ResourceSource::indexed(
        [(
            "assets/minecraft/polytone/shader_modifiers/core/lightmap.json".to_owned(),
            sunrise_assets::resource_source::Resource::bytes(b"{\"F0\": \"0.2\"}".to_vec()),
        )]
        .into_iter()
        .collect(),
    );
    let modifiers = crate::polytone_post::ShaderModifiers::read(&pack, Default::default());
    let expressions = modifiers
        .resolve(
            (SHADERS[0], SHADERS[1]),
            &program,
            &[INFO_BLOCK, sunrise_polytone::globals::BLOCK],
        )
        .expect("the uniforms resolve");
    let mut core = CoreLightmap::new(&device, &program, &expressions, ShaderOrigin::Vanilla)
        .expect("the pipeline");
    core.set_readback(&device, true);
    assert!(core.extra.reads_globals());
    core.extra.evaluate(&Default::default());
    let globals = sunrise_polytone::globals::Globals {
        player: [3.5, 64.2, 7.0],
        ..Default::default()
    }
    .std140();
    for (given, texel) in [
        (Some(&globals), [64, 153, 51, 255]),
        (None, [0, 153, 51, 255]),
    ] {
        let pixels = draw_with(&device, &queue, &mut core, &PROBE, given);
        for drawn in pixels.chunks(4) {
            assert_eq!(drawn, texel);
        }
    }
}

/// Each block counts only for the stages that read it, and one past the device's per-stage limit fails the load.
#[test]
#[ignore = "daily"]
fn a_lightmap_shaders_blocks_count_for_the_stages_that_read_them() {
    let _gpu = crate::gfx::test_gpu::lock();
    let Some((device, _)) = device() else {
        return;
    };
    assert_eq!(device.limits().max_uniform_buffers_per_shader_stage, 12);
    let made = |vertex, fragment| {
        let (program, expressions) = expression_lightmap(vertex, fragment);
        lightmap_for(&device, Some(&program), &expressions, ShaderOrigin::Pack).map(|_| ())
    };
    assert_eq!(made(7, 7), Ok(()));
    assert_eq!(made(0, 11), Ok(()));
    let past = sunrise_glsl::PastDeviceLimit::UniformBlocks {
        stage: wgpu::ShaderStages::FRAGMENT,
        blocks: 13,
        limit: 12,
    };
    let pipeline = crate::hud::pack_text::LIGHTMAP[0].pipeline;
    assert_eq!(made(0, 12), Err(format!("{pipeline}: {past}")));
}

/// F3's lightmap chart shows only the texture drawn now, across it closing, reopening and the texture changing hands.
#[test]
fn the_lightmap_chart_never_shows_a_stale_sample() {
    let mut chart = LightmapChart::new();
    let (drawn, uploaded) = (Drawn::now(true), Drawn::now(false));
    assert_eq!((drawn, uploaded), (Drawn::Shader, Drawn::Uploaded));
    assert_eq!(chart.shown(drawn), None, "nothing read yet");
    // The chart open: a drawn copy lands.
    chart.pixels = [9; 16 * 16 * 4];
    chart.copied();
    assert_eq!(chart.shown(drawn), Some(&[9; 16 * 16 * 4]));
    // Closed, then opened again: nothing until a fresh copy.
    chart.forget_drawn();
    assert_eq!(chart.shown(drawn), None);
    chart.pixels = [10; 16 * 16 * 4];
    chart.copied();
    assert_eq!(chart.shown(drawn), Some(&[10; 16 * 16 * 4]));
    // A palette takes over: the drawn copy is not its texture, until its pixels go up.
    assert_eq!(chart.shown(uploaded), None);
    chart.uploaded([200; 16 * 16 * 4]);
    assert_eq!(chart.shown(uploaded), Some(&[200; 16 * 16 * 4]));
    // The shader drawing again: the palette's pixels are not its texture.
    assert_eq!(chart.shown(drawn), None);
    // Closing the chart leaves an uploaded sample alone: it is current.
    chart.forget_drawn();
    assert_eq!(chart.shown(uploaded), Some(&[200; 16 * 16 * 4]));
}

/// No lightmap program, as from resources without the game's own pair, fails the reload.
#[test]
#[ignore = "daily"]
fn no_lightmap_program_fails_the_load() {
    let _gpu = crate::gfx::test_gpu::lock();
    let Some((device, _)) = device() else {
        return;
    };
    let pipeline = crate::hud::pack_text::LIGHTMAP[0].pipeline;
    let refused = lightmap_for(&device, None, &[], ShaderOrigin::Vanilla).map(|_| ());
    assert_eq!(refused, Err(format!("{pipeline}: no lightmap shader")));
}

/// The Overworld's custom lightmaps for the selection tests: 32 rows, every sky level 200, every block level 0.
struct Overworld(sunrise_optifine::lightmap::Lightmaps);

impl crate::custom_lightmap::Lightmaps for Overworld {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    fn has(&self, world: i32) -> bool {
        self.0.has(world)
    }
    fn pixels(
        &self,
        world: i32,
        input: &crate::custom_lightmap::Input,
    ) -> Option<crate::custom_lightmap::Pixels> {
        self.0.pixels(
            world,
            &sunrise_optifine::lightmap::Input {
                sky: input.sky,
                lightning: input.weather.lightning,
                flicker: input.flicker,
                gamma: input.gamma,
                night_vision: input.night_vision,
                darkness: input.darkness,
                rain: input.weather.rain,
                thunder: input.weather.thunder,
            },
        )
    }
}

fn overworld() -> Overworld {
    use sunrise_optifine::lightmap::{Lightmaps, Picture, WorldLightmap};
    let mut rgba = Vec::new();
    for y in 0..32 {
        let v = if y < 16 { 200 } else { 0 };
        for _ in 0..16 {
            rgba.extend([v, v, v, 255]);
        }
    }
    let base = Picture::from_rgba(16, 32, &rgba).unwrap();
    let world = WorldLightmap {
        base,
        rain: None,
        thunder: None,
    };
    Overworld(Lightmaps {
        worlds: [(0, world)].into(),
    })
}

fn input(night_vision: bool) -> crate::custom_lightmap::Input {
    crate::custom_lightmap::Input {
        sky: 1.0,
        flicker: 0.0,
        gamma: 0.0,
        night_vision,
        darkness: 0.0,
        weather: Default::default(),
    }
}

fn weather(world: i32) -> Option<crate::custom_lightmap::Weather> {
    Some(crate::custom_lightmap::Weather {
        world: Some(world),
        ..Default::default()
    })
}

/// The renderer's selection: a pack's own shader, then the world's palette when it serves, then vanilla's shader.
#[test]
fn the_light_texture_source_is_pack_shader_then_palette_then_default() {
    let maps = overworld();
    let maps = &maps;
    let palette = |w, nv| move || palette_pixels(maps, w, input(nv));
    let is_palette = |s: Source| matches!(s, Source::Palette(p) if p[0] == 200);
    // The default shader installed: an eligible palette replaces it.
    assert!(is_palette(Source::select(
        Some(ShaderOrigin::Vanilla),
        palette(weather(0), false)
    )));
    assert!(is_palette(Source::select(None, palette(weather(0), false))));
    // A pack's override draws over the palette, which it doesn't ask for.
    let never = || -> Option<[u8; 16 * 16 * 4]> { panic!("the palette is not asked for") };
    assert_eq!(
        Source::select(Some(ShaderOrigin::Pack), never),
        Source::PackShader
    );
    // No palette for the world, no weather set for the frame, or night vision without the
    // palette's rows: the default.
    for (shader, w, nv) in [
        (Some(ShaderOrigin::Vanilla), weather(-1), false),
        (None, weather(1), false),
        (None, None, false),
        (Some(ShaderOrigin::Vanilla), weather(0), true),
        (None, weather(0), true),
    ] {
        assert_eq!(
            Source::select(shader, palette(w, nv)),
            Source::Default,
            "{shader:?} {w:?} {nv}"
        );
    }
}

/// Vanilla 26.3's light textures for made-up inputs (each `LightmapRenderState` as float bits), drawn by the player's own client outside the tree: `SUNRISE_LIGHTMAP_WITNESS`, else `.local/witness/26.3/lightmap/witness.json`.
fn captures() -> Vec<(String, LightmapInfo, [u8; 16 * 16 * 4])> {
    let path = std::env::var_os("SUNRISE_LIGHTMAP_WITNESS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../.local/witness")
                .join(sunrise_core::VANILLA_VERSION)
                .join("lightmap/witness.json")
        });
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "no vanilla light textures at {} (generate with tools/test_lightmap_parity.py --record-only): {e}",
            path.display()
        )
    });
    let file: serde_json::Value = serde_json::from_str(&text).expect("the captures");
    let float = |v: &serde_json::Value| f32::from_bits(v.as_u64().expect("float bits") as u32);
    let vec3 = |v: &serde_json::Value| {
        let a = v.as_array().expect("three floats");
        [float(&a[0]), float(&a[1]), float(&a[2])]
    };
    let captures = file.as_object().expect("captures by name");
    (captures.iter())
        .map(|(name, capture)| {
            let i = &capture["inputs"];
            let info = LightmapInfo {
                sky_factor: float(&i["sky_factor"]),
                block_factor: float(&i["block_factor"]),
                night_vision: float(&i["night_vision"]),
                darkness: float(&i["darkness"]),
                boss_darkening: float(&i["boss_darkening"]),
                brightness: float(&i["brightness"]),
                block_light_tint: vec3(&i["block_light_tint"]),
                sky_light_color: vec3(&i["sky_light_color"]),
                ambient_color: vec3(&i["ambient_color"]),
                night_vision_color: vec3(&i["night_vision_color"]),
            };
            let hex = capture["texels"].as_str().expect("the texels");
            assert_eq!(hex.len(), 16 * 16 * 4 * 2, "{name}: every texel");
            let mut texels = [0u8; 16 * 16 * 4];
            for (byte, pair) in texels.iter_mut().zip(hex.as_bytes().chunks(2)) {
                *byte = u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap();
            }
            (name.clone(), info, texels)
        })
        .collect()
}

/// Made-up light texture inputs: only the sky's factor differs between two of them.
fn light_state(sky_factor: f32) -> LightmapInfo {
    LightmapInfo {
        sky_factor,
        block_factor: 1.4,
        night_vision: 0.0,
        darkness: 0.0,
        boss_darkening: 0.0,
        brightness: 0.5,
        block_light_tint: [1.0, 0.9, 0.7],
        sky_light_color: [1.0; 3],
        ambient_color: [0.05; 3],
        night_vision_color: [0.6; 3],
    }
}

/// A world frame whose light texture inputs are `info`'s, as `Renderer::update_lightmap` reads them.
fn lit_frame<'a>(hud: &'a crate::hud::HudBatch, info: &LightmapInfo) -> crate::gfx::Frame<'a> {
    let mut frame = crate::gfx::frame_tests::frame(hud);
    frame.title = false;
    frame.sky.sky_light_factor = info.sky_factor;
    frame.sky.block_light_tint = info.block_light_tint;
    frame.sky.sky_light_color = info.sky_light_color;
    frame.sky.ambient_light_color = info.ambient_color;
    frame.block_flicker = info.block_factor - 1.4;
    frame.night_vision = info.night_vision;
    frame.darkness = (0.0, info.darkness);
    frame.boss_darken = info.boss_darkening;
    assert_eq!(
        (1.4 + frame.block_flicker).to_bits(),
        info.block_factor.to_bits()
    );
    assert_eq!(
        info.night_vision_color, [0.6; 3],
        "the night vision colour the renderer gives"
    );
    frame
}

/// The no-pack selection: the game's own lightmap pair from the prepared resources, set as `build_renderer` does.
fn set_default_shader(renderer: &mut crate::gfx::Renderer) {
    let root = crate::prepared_test_root::prepared_root(&[&[
        "assets/minecraft/shaders/core/lightmap.fsh",
        "assets/minecraft/shaders/core/screenquad.vsh",
    ]]);
    let game = crate::resource_source::ResourceSource::directory(root);
    let mut atlas = crate::hud::HudAtlas::boot();
    atlas.load_pack_shaders(&game, &game);
    assert_eq!(atlas.lightmap_origin, ShaderOrigin::Vanilla);
    (renderer.set_lightmap_shader(
        atlas.lightmap_shader.as_deref(),
        &atlas.lightmap_expressions,
        atlas.lightmap_origin,
    ))
    .expect("the game's own lightmap pipeline");
}

/// One frame's light texture through `Renderer::update_lightmap`, submitted; `wait` lets its F3 readback finish.
fn lightmap_frame(renderer: &mut crate::gfx::Renderer, frame: &crate::gfx::Frame, wait: bool) {
    let mut encoder = renderer.device.create_command_encoder(&Default::default());
    renderer.update_lightmap(&mut encoder, frame);
    renderer.uploads.finish(&encoder);
    renderer.queue.submit([encoder.finish()]);
    if let Some(read) = renderer.core_lightmap.as_mut().and_then(|c| c.submitted()) {
        read();
    }
    if wait {
        let poll = renderer.device.poll(wgpu::PollType::wait_indefinitely());
        poll.unwrap();
    }
}

/// The renderer's light texture, every byte.
fn light_texture(renderer: &crate::gfx::Renderer) -> [u8; 16 * 16 * 4] {
    let read = renderer.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: ROW * 16,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = renderer.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        renderer.lightmap.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &read,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(ROW as u32),
                rows_per_image: Some(16),
            },
        },
        renderer.lightmap.size(),
    );
    renderer.queue.submit([encoder.finish()]);
    read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    let poll = renderer.device.poll(wgpu::PollType::wait_indefinitely());
    poll.unwrap();
    let data = read.slice(..).get_mapped_range().unwrap();
    let mut pixels = [0u8; 16 * 16 * 4];
    for row in 0..16 {
        pixels[row * 64..][..64].copy_from_slice(&data[row * ROW as usize..][..64]);
    }
    pixels
}

/// With no pack, `Renderer::update_lightmap` draws vanilla 26.3's captured light textures, every byte.
#[test]
#[ignore = "daily"]
fn the_default_light_texture_is_vanillas_captured_one() {
    in_renderer(
        "the_default_light_texture_is_vanillas_captured_one",
        |renderer| {
            set_default_shader(renderer);
            if !stores_the_nearest_byte(&renderer.device, &renderer.queue) {
                crate::gfx::test_gpu::skip_or_fail(
                    "this adapter does not store a unorm byte as the nearest one",
                );
                return;
            }
            let hud = crate::hud::HudBatch::new([16, 16], GUI_SCALE);
            let captures = captures();
            assert!(captures.iter().any(|(name, ..)| name == "night"));
            for (name, info, want) in captures {
                renderer.gamma = info.brightness;
                lightmap_frame(renderer, &lit_frame(&hud, &info), true);
                let got = light_texture(renderer);
                let differing = (0..got.len()).filter(|&i| got[i] != want[i]).count();
                assert_eq!(differing, 0, "{name}: bytes that differ from vanilla's");
            }
        },
    );
}

/// A shader copy in flight when a palette takes over is dropped: F3's chart never shows it after the shader returns.
#[test]
#[ignore = "daily"]
fn a_copy_in_flight_across_a_palette_is_never_charted() {
    in_renderer(
        "a_copy_in_flight_across_a_palette_is_never_charted",
        |renderer| {
            set_default_shader(renderer);
            renderer.set_lightmap_readback(true);
            renderer.set_custom_lightmap(Arc::new(overworld()));
            let hud = crate::hud::HudBatch::new([16, 16], GUI_SCALE);
            let (day, night) = (light_state(1.0), light_state(0.0));
            // The shader draws day; its copy is still mapping when the palette's frame comes.
            renderer.gamma = day.brightness;
            lightmap_frame(renderer, &lit_frame(&hud, &day), false);
            renderer.set_lightmap_weather(weather(0).expect("the Overworld's weather"));
            lightmap_frame(renderer, &lit_frame(&hud, &day), true);
            assert_eq!(
                renderer.lightmap_drawn,
                Drawn::Uploaded,
                "the palette's frame"
            );
            // The shader draws night: day's copy is not its texture.
            renderer.gamma = night.brightness;
            lightmap_frame(renderer, &lit_frame(&hud, &night), true);
            assert_eq!(
                renderer.lightmap_sample(),
                None,
                "no sample until night's copy"
            );
            lightmap_frame(renderer, &lit_frame(&hud, &night), true);
            let drawn = light_texture(renderer);
            assert_eq!(renderer.lightmap_sample(), Some(&drawn), "night's own copy");
        },
    );
}

/// A renderer made without the menu bundle's atlas (a replay's) draws the default selection's light texture from the game's resources; without the pair it is refused.
#[test]
#[ignore = "daily"]
fn the_games_resources_give_a_bare_renderer_the_default_light_texture() {
    in_renderer(
        "the_games_resources_give_a_bare_renderer_the_default_light_texture",
        |renderer| {
            let hud = crate::hud::HudBatch::new([16, 16], GUI_SCALE);
            let night = light_state(0.0);
            renderer.gamma = night.brightness;
            set_default_shader(renderer);
            lightmap_frame(renderer, &lit_frame(&hud, &night), true);
            let want = light_texture(renderer);
            assert!(want.iter().any(|&byte| byte < 255), "a night light texture");
            let empty = tempfile::tempdir().unwrap();
            let refused = renderer
                .set_game_lightmap_shader(&crate::resource_source::ResourceSource::directory(
                    empty.path().to_path_buf(),
                ))
                .unwrap_err();
            assert!(
                refused.starts_with("minecraft:pipeline/lightmap"),
                "{refused}"
            );
            renderer.core_lightmap = None;
            let root = crate::prepared_test_root::prepared_root(&[&[
                "assets/minecraft/shaders/core/lightmap.fsh",
                "assets/minecraft/shaders/core/screenquad.vsh",
            ]]);
            let game = crate::resource_source::ResourceSource::directory(root);
            renderer
                .set_game_lightmap_shader(&game)
                .expect("the game's own lightmap pipeline");
            let core = renderer.core_lightmap.as_ref().expect("a lightmap shader");
            assert_eq!(core.origin, ShaderOrigin::Vanilla);
            lightmap_frame(renderer, &lit_frame(&hud, &night), true);
            assert_eq!(light_texture(renderer), want);
        },
    );
}

const GUI_SCALE: crate::hud::GuiScale = crate::hud::GuiScale {
    requested: 1,
    unicode: false,
};

/// What tells this test binary it is `in_renderer`'s child.
const RENDERER_CHILD: &str = "SUNRISE_CORE_LIGHTMAP_RENDERER_CHILD";

/// Runs `fixture` on a real `Renderer` in a child process running only `test` (a window needs its own event loop).
fn in_renderer(test: &str, fixture: fn(&mut crate::gfx::Renderer)) {
    if std::env::var_os(RENDERER_CHILD).is_some() {
        let _gpu = crate::gfx::test_gpu::lock();
        run_renderer(fixture);
        return;
    }
    let scratch = tempfile::tempdir().unwrap();
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            &format!("gfx::core_lightmap::tests::{test}"),
            "--ignored",
            "--nocapture",
        ])
        .current_dir(scratch.path())
        .env(RENDERER_CHILD, "1")
        .env("SUNRISE_LAUNCHER_NO_SELF_UPDATE", "1")
        .env("SUNRISE_NO_AUDIO", "1")
        .env("SUNRISE_TELEMETRY_URL", "off");
    for name in [
        "SUNRISE_HOME",
        "SUNRISE_LAUNCHER_HOME",
        "XDG_DATA_HOME",
        "XDG_CONFIG_HOME",
    ] {
        let home = scratch.path().join(name);
        std::fs::create_dir(&home).unwrap();
        command.env(name, home);
    }
    assert!(
        command.status().unwrap().success(),
        "{test} failed in its renderer"
    );
}

/// The window and renderer `in_renderer`'s child gives its fixture.
struct RendererApp(fn(&mut crate::gfx::Renderer));

impl winit::application::ApplicationHandler for RendererApp {
    fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        let attributes = winit::window::Window::default_attributes().with_visible(false);
        let window = Arc::new(event_loop.create_window(attributes).unwrap());
        let white = [255u8; 4];
        let zero = [0u8; 4];
        let mut renderer = pollster::block_on(crate::gfx::Renderer::new(
            window,
            true,
            &white,
            1,
            1,
            1,
            &[],
            &[],
            (&white, 1, 1),
            None,
            (&zero, 1, 1),
            (&zero, 1, 1),
            (&zero, 1),
            Arc::new(crate::gfx::panorama::Faces::colour([0, 0, 0, 255])),
            None,
            crate::gfx::RendererDevice::New,
            crate::graphics::GraphicsApi::Vulkan,
            false,
            (false, false),
            &crate::graphics::Graphics::default(),
            Default::default(),
            Default::default(),
        ))
        .expect("a renderer");
        (self.0)(&mut renderer);
        event_loop.exit();
    }
    fn window_event(
        &mut self,
        _: &winit::event_loop::ActiveEventLoop,
        _: winit::window::WindowId,
        _: winit::event::WindowEvent,
    ) {
    }
}

fn run_renderer(fixture: fn(&mut crate::gfx::Renderer)) {
    let mut builder = winit::event_loop::EventLoop::builder();
    #[cfg(target_os = "linux")]
    {
        use winit::platform::x11::EventLoopBuilderExtX11;
        builder.with_any_thread(true);
    }
    #[cfg(target_os = "windows")]
    {
        use winit::platform::windows::EventLoopBuilderExtWindows;
        builder.with_any_thread(true);
    }
    let event_loop = builder.build().unwrap();
    event_loop.run_app(&mut RendererApp(fixture)).unwrap();
}
