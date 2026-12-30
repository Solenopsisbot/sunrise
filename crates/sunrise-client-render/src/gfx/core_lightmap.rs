//! The light texture (26.3's `Lightmap.render`): 16x16, drawn by `core/screenquad` and `core/lightmap` into 8 bits.

use crate::polytone_post::ExpressionUniform;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use sunrise_glsl::{Glue, Translated};

/// `core/screenquad`: no vertex input, three vertices from `gl_VertexIndex`. GL's framebuffer
/// rows run from the bottom and wgpu's from the top: the flip keeps row `n` at sky level `n`.
pub(crate) const GLUE: Glue = Glue {
    inputs: &[],
    prelude: "",
    setup: "",
    finish: "gl_Position.y = -gl_Position.y;",
    vertex_id: "int(gl_VertexIndex)",
    fragment_finish: None,
    interface: sunrise_shaders::DEVICELESS_INTERFACE_LIMITS,
};

/// The block `Lightmap.render` fills, beside the vanilla ones.
pub(crate) const INFO_BLOCK: &str = "LightmapInfo";

/// The pipeline's shaders, whose packs' expression uniforms (`shader_modifiers`) it is given.
pub const SHADERS: [&str; 2] = ["minecraft:core/screenquad", "minecraft:core/lightmap"];

/// `LightmapInfo`'s offset in the uniform buffer, after vanilla's blocks
/// (`expression_blocks::VANILLA_OFFSETS`), and its size.
const INFO_OFFSET: u64 = 1024;
const INFO_SIZE: u64 = 96;
/// The bytes of vanilla's blocks and `LightmapInfo` in the uniform buffer.
const UNIFORM_BYTES: usize = (INFO_OFFSET + INFO_SIZE) as usize;

/// `LightmapRenderState` as `Lightmap.render` writes it (std140: six floats, four vec3s).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LightmapInfo {
    pub sky_factor: f32,
    pub block_factor: f32,
    pub night_vision: f32,
    pub darkness: f32,
    pub boss_darkening: f32,
    pub brightness: f32,
    pub block_light_tint: [f32; 3],
    pub sky_light_color: [f32; 3],
    pub ambient_color: [f32; 3],
    pub night_vision_color: [f32; 3],
}

impl LightmapInfo {
    /// The block's bytes, as `lightmap.fsh` reads them.
    pub(crate) fn std140(&self) -> [u8; INFO_SIZE as usize] {
        let mut floats = [0f32; 24];
        floats[..6].copy_from_slice(&[
            self.sky_factor,
            self.block_factor,
            self.night_vision,
            self.darkness,
            self.boss_darkening,
            self.brightness,
        ]);
        // vec3s start on 16 bytes: floats 8, 12, 16 and 20.
        for (i, v) in [
            self.block_light_tint,
            self.sky_light_color,
            self.ambient_color,
            self.night_vision_color,
        ]
        .into_iter()
        .enumerate()
        {
            floats[8 + 4 * i..11 + 4 * i].copy_from_slice(&v);
        }
        let mut bytes = [0u8; INFO_SIZE as usize];
        bytes.copy_from_slice(bytemuck::cast_slice(&floats));
        bytes
    }
}

/// A readback buffer's state.
const IDLE: u8 = 0;
/// The frame's commands copy the texture into it; mapped once they are submitted.
const COPIED: u8 = 1;
const MAPPING: u8 = 2;
const MAPPED: u8 = 3;
/// A readback's row: copies need 256 bytes a row, and the texture has 64.
const ROW: u64 = 256;

/// The drawn texture read back a frame late for F3's lightmap chart, through two buffers, while the chart is shown.
struct Readback {
    buffers: [(wgpu::Buffer, Arc<AtomicU8>); 2],
    /// The buffer this frame copies into, to be mapped once it is submitted.
    copied: Option<usize>,
    /// Each buffer's copy, numbered in frame order, so the newest one wins.
    serials: [u64; 2],
    next: u64,
    /// Copies up to this serial are of a texture the shader no longer draws: dropped unread.
    stale: u64,
}

impl Readback {
    fn new(device: &wgpu::Device) -> Self {
        let buffer = || {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Resource pack lightmap readback"),
                size: ROW * 16,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            (buffer, Arc::new(AtomicU8::new(IDLE)))
        };
        Self {
            buffers: [buffer(), buffer()],
            copied: None,
            serials: [0; 2],
            next: 0,
            stale: 0,
        }
    }
}

/// The lightmap pipeline, its uniforms and, while F3 charts it, its readback; a pack reload makes a new one.
pub(crate) struct CoreLightmap {
    /// Whose shader this is: a pack's override, or vanilla's own.
    pub(crate) origin: ShaderOrigin,
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    /// The packs' expression uniforms its stages read (`shader_modifiers`), resolved when it
    /// loaded, after `LightmapInfo`.
    pub(super) extra: super::expression_blocks::ExpressionBlocks,
    /// The bytes of vanilla's blocks and `LightmapInfo` a frame writes, kept between frames.
    bytes: [u8; UNIFORM_BYTES],
    readback: Option<Readback>,
}

impl CoreLightmap {
    /// The pipeline for `program`, drawing into an `Rgba8Unorm` texture, with `expressions`
    /// (resolved when it loaded: the expression blocks its stages read); or the device's refusal,
    /// named by vanilla's `LIGHTMAP`, when the pack's shader does not compile for the backend or
    /// a stage reads more blocks than the device binds to one (each caught by the error scope,
    /// whose message names the limit). Each block is bound only to the stages that read it: one
    /// only declared takes no binding.
    pub(super) fn new(
        device: &wgpu::Device,
        program: &Translated,
        expressions: &[ExpressionUniform],
        origin: ShaderOrigin,
    ) -> Result<Self, String> {
        let pipeline = crate::hud::pack_text::LIGHTMAP[0].pipeline;
        crate::core_shader::scoped(device, pipeline, || {
            Self::made(device, program, expressions, origin)
        })
    }

    fn made(
        device: &wgpu::Device,
        program: &Translated,
        expressions: &[ExpressionUniform],
        origin: ShaderOrigin,
    ) -> Self {
        let info_binding = program
            .other
            .iter()
            .position(|n| n == INFO_BLOCK)
            .map(|i| program.other_binding(i));
        let module = |label, module: &naga::Module| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module.clone())),
            })
        };
        let vertex = module("Resource pack lightmap (vertex)", &program.vertex);
        let fragment = module("Resource pack lightmap (fragment)", &program.fragment);
        let extra = super::expression_blocks::ExpressionBlocks::new(
            program,
            expressions,
            INFO_OFFSET + 256,
        );
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Resource pack lightmap"),
            size: extra.size(),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Every block a stage reads, at its offset and size, visible to the stages reading it:
        // vanilla's four and `LightmapInfo`, then the expression uniforms.
        let info = info_binding.map(|b| {
            let size = super::expression_blocks::block_size(program, b, INFO_SIZE);
            (b, INFO_OFFSET, size, program.stages_reading(b))
        });
        let mut blocks = super::expression_blocks::vanilla_blocks(program);
        blocks.extend(info.filter(|(.., stages)| !stages.is_empty()));
        let (entries, resources) = super::expression_blocks::bindings(&blocks, &extra, &uniform);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Resource pack lightmap"),
            entries: &entries,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Resource pack lightmap"),
            layout: &layout,
            entries: &resources,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Resource pack lightmap"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Resource pack lightmap"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &vertex,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &fragment,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            origin,
            pipeline,
            group,
            uniform,
            bytes: [0; UNIFORM_BYTES],
            extra,
            readback: None,
        }
    }

    /// Whether the drawn texture is read back (`on`: F3's lightmap chart is shown). Off, the
    /// two buffers are dropped and a frame copies nothing.
    pub(super) fn set_readback(&mut self, device: &wgpu::Device, on: bool) {
        if on != self.readback.is_some() {
            self.readback = on.then(|| Readback::new(device));
        }
    }

    /// The frame's blocks in the uniform buffer's layout, in the bytes the pipeline keeps for
    /// them (no allocation a frame): `globals` at 0 and `info` at its own. With the buffer they
    /// go to.
    fn uniforms(&mut self, globals: [u8; 48], info: &LightmapInfo) -> (&wgpu::Buffer, &[u8]) {
        let data = &mut self.bytes;
        data[..48].copy_from_slice(&globals);
        data[INFO_OFFSET as usize..].copy_from_slice(&info.std140());
        (&self.uniform, data)
    }

    /// Uploads the frame's blocks: [`Self::uniforms`], then each expression uniform's value in
    /// its own block, its 16 bytes only.
    fn upload(
        &mut self,
        uploads: &mut super::upload::Uploads,
        encoder: &mut wgpu::CommandEncoder,
        globals: [u8; 48],
        info: &LightmapInfo,
    ) {
        let (buffer, data) = self.uniforms(globals, info);
        uploads.buffer(encoder, buffer, 0, data);
        self.extra.upload(uploads, encoder, &self.uniform);
    }

    /// `Lightmap.render`'s pass: the screen quad over the whole of `texture` (through `view`,
    /// the renderer's own), then, while F3 charts it, its copy for the readback when a buffer
    /// is free.
    fn draw(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        view: &wgpu::TextureView,
    ) {
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Resource pack lightmap"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.group, &[]);
            pass.draw(0..3, 0..1);
        }
        let Some(readback) = self.readback.as_mut() else {
            return;
        };
        // A copy no submission mapped (a frame submitted another way): its buffer is free.
        if let Some(i) = readback.copied.take() {
            readback.buffers[i].1.store(IDLE, Ordering::Release);
        }
        let Some(i) = (0..2).find(|&i| readback.buffers[i].1.load(Ordering::Acquire) == IDLE)
        else {
            return;
        };
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback.buffers[i].0,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(ROW as u32),
                    rows_per_image: Some(16),
                },
            },
            texture.size(),
        );
        readback.buffers[i].1.store(COPIED, Ordering::Release);
        readback.copied = Some(i);
        readback.next += 1;
        readback.serials[i] = readback.next;
    }

    /// The readback to start once the frame is submitted: mapping the buffer it copied into.
    pub(super) fn submitted(&mut self) -> Option<super::submit::AfterSubmit> {
        let readback = self.readback.as_mut()?;
        let i = readback.copied.take()?;
        let (buffer, state) = readback.buffers[i].clone();
        state.store(MAPPING, Ordering::Release);
        Some(Box::new(move || {
            let mapped = state.clone();
            buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |result| {
                    mapped.store(
                        if result.is_ok() { MAPPED } else { IDLE },
                        Ordering::Release,
                    );
                });
        }))
    }

    /// A frame the shader doesn't draw (a palette's): every copy made so far, mapped or not, is stale.
    fn drop_copies(&mut self) {
        if let Some(readback) = self.readback.as_mut() {
            readback.stale = readback.next;
        }
    }

    /// The newest texture read back, into `pixels`; whether one was.
    fn collect(&self, pixels: &mut [u8; 16 * 16 * 4]) -> bool {
        let Some(readback) = &self.readback else {
            return false;
        };
        let mut any = false;
        let mut order = [0, 1];
        order.sort_by_key(|&i| readback.serials[i]);
        for i in order {
            let (buffer, state) = &readback.buffers[i];
            if state.load(Ordering::Acquire) != MAPPED {
                continue;
            }
            if readback.serials[i] <= readback.stale {
                buffer.unmap();
                state.store(IDLE, Ordering::Release);
                continue;
            }
            if let Ok(range) = buffer.slice(..).get_mapped_range() {
                for row in 0..16 {
                    let at = row * ROW as usize;
                    pixels[row * 64..][..64].copy_from_slice(&range[at..at + 64]);
                }
                any = true;
            }
            buffer.unmap();
            state.store(IDLE, Ordering::Release);
        }
        any
    }
}

/// Where a lightmap shader comes from: a pack's `core/screenquad` or `core/lightmap`, or vanilla's (the default).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderOrigin {
    Pack,
    Vanilla,
}

/// Where a frame's light texture comes from, in order: a pack's shader, the world's custom lightmap, vanilla's shader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    PackShader,
    Palette([u8; 16 * 16 * 4]),
    Default,
}

impl Source {
    /// The frame's source from the shader's origin; the custom lightmap's texture is asked for only when it can win.
    pub(crate) fn select(
        shader: Option<ShaderOrigin>,
        palette: impl FnOnce() -> Option<[u8; 16 * 16 * 4]>,
    ) -> Self {
        if shader == Some(ShaderOrigin::Pack) {
            Self::PackShader
        } else if let Some(pixels) = palette() {
            Self::Palette(pixels)
        } else {
            Self::Default
        }
    }
}

/// The custom lightmap's texture of `weather`'s world for a frame with `input` (its weather
/// aside), if the world has one that serves; none without weather (a frame the game set none
/// for).
pub(crate) fn palette_pixels(
    lightmaps: &dyn crate::custom_lightmap::Lightmaps,
    weather: Option<crate::custom_lightmap::Weather>,
    input: crate::custom_lightmap::Input,
) -> Option<[u8; 16 * 16 * 4]> {
    let weather = weather?;
    let world = weather.world.filter(|&w| lightmaps.has(w))?;
    lightmaps.pixels(world, &crate::custom_lightmap::Input { weather, ..input })
}

/// What drew the light texture: pixels uploaded from here (a palette, or white before a shader is set), or the shader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Drawn {
    Uploaded,
    Shader,
}

impl Drawn {
    /// What draws the frame's light texture: the shader, once its pipeline is set.
    pub(crate) fn now(shader: bool) -> Self {
        if shader { Self::Shader } else { Self::Uploaded }
    }
}

/// F3's lightmap chart's texture and what drew it: a sample of another source than the one drawing now is never shown.
pub(crate) struct LightmapChart {
    pub(crate) pixels: [u8; 16 * 16 * 4],
    drawn: Option<Drawn>,
}

impl LightmapChart {
    pub(crate) fn new() -> Self {
        Self {
            pixels: [0; 16 * 16 * 4],
            drawn: None,
        }
    }

    /// Uploaded pixels, current at once.
    fn uploaded(&mut self, pixels: [u8; 16 * 16 * 4]) {
        self.pixels = pixels;
        self.drawn = Some(Drawn::Uploaded);
    }

    /// A drawn texture read back into `pixels`.
    fn copied(&mut self) {
        self.drawn = Some(Drawn::Shader);
    }

    /// The readback closed: a drawn sample is no longer kept current.
    fn forget_drawn(&mut self) {
        if self.drawn == Some(Drawn::Shader) {
            self.drawn = None;
        }
    }

    /// What the chart paints while `drawing` draws the texture: its pixels, once they are
    /// that texture's.
    pub(crate) fn shown(&self, drawing: Drawn) -> Option<&[u8; 16 * 16 * 4]> {
        (self.drawn == Some(drawing)).then_some(&self.pixels)
    }
}

/// The lightmap pipeline for `program`, or why none (no program, past the device's limits, refused): fails the reload.
pub(super) fn lightmap_for(
    device: &wgpu::Device,
    program: Option<&Translated>,
    expressions: &[ExpressionUniform],
    origin: ShaderOrigin,
) -> Result<CoreLightmap, String> {
    let pipeline = crate::hud::pack_text::LIGHTMAP[0].pipeline;
    let program = program.ok_or_else(|| format!("{pipeline}: no lightmap shader"))?;
    let targets = [wgpu::TextureFormat::Rgba8Unorm];
    if let Some(past) = program.past_device_limit(&device.limits(), &targets) {
        return Err(format!("{pipeline}: {past}"));
    }
    CoreLightmap::new(device, program, expressions, origin)
}

/// The renderer's light texture: the lightmap shader draws it, unless a custom lightmap's palette replaces it.
impl super::Renderer {
    /// The lightmap shader, the game's own or a pack's (`origin`); a pipeline that can't be built fails the reload.
    pub fn set_lightmap_shader(
        &mut self,
        program: Option<&Translated>,
        expressions: &[ExpressionUniform],
        origin: ShaderOrigin,
    ) -> Result<(), String> {
        let core = lightmap_for(&self.device, program, expressions, origin)?;
        match core.origin {
            ShaderOrigin::Vanilla => {
                log::info!("the light texture is drawn by vanilla's lightmap shader")
            }
            ShaderOrigin::Pack => {
                log::info!("the light texture is drawn by a resource pack's lightmap shader")
            }
        }
        self.core_lightmap = Some(core);
        self.lightmap_uploaded = false;
        Ok(())
    }

    /// The game's own lightmap shader from its resources `game`, for a renderer made without the menu bundle's atlas; one it can't read or build is an error.
    pub fn set_game_lightmap_shader(
        &mut self,
        game: &crate::resource_source::ResourceSource,
    ) -> Result<(), String> {
        let (program, expressions) = crate::hud::pack_text::game_lightmap(game)
            .map_err(|refused| refused.to_string())?
            .unzip();
        let expressions = expressions.unwrap_or_default();
        self.set_lightmap_shader(program.as_deref(), &expressions, ShaderOrigin::Vanilla)
    }

    /// Whether F3's lightmap chart is shown (`debug_shows_lightmap`): only then is the texture read back.
    pub fn set_lightmap_readback(&mut self, on: bool) {
        if let Some(core) = self.core_lightmap.as_mut() {
            core.set_readback(&self.device, on);
            if !on {
                self.lightmap_chart.forget_drawn();
            }
        }
    }

    /// F3's chart's RGBA pixels, rows of sky level by block level: none until the texture drawn now is read back.
    pub fn lightmap_sample(&self) -> Option<&[u8; 16 * 16 * 4]> {
        // With a custom lightmap, what drew the last frame (a palette uploads even over a shader); else what draws now.
        let drawing = if self.custom_lightmap.is_some() {
            self.lightmap_drawn
        } else {
            Drawn::now(self.core_lightmap.is_some())
        };
        self.lightmap_chart.shown(drawing)
    }

    /// The frame's light texture (`Lightmap.render`): the shader draws it, or a palette goes up when it changes.
    pub(super) fn update_lightmap(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &super::Frame,
    ) {
        let sky = &frame.sky;
        // What lightmap.fsh reads (NightVisionColor's default is #999999).
        let info = LightmapInfo {
            sky_factor: sky.sky_light_factor,
            block_factor: 1.4 + frame.block_flicker,
            night_vision: frame.night_vision,
            darkness: frame.darkness.1,
            boss_darkening: frame.boss_darken,
            brightness: (self.gamma - frame.darkness.0).max(0.0),
            block_light_tint: sky.block_light_tint,
            sky_light_color: sky.sky_light_color,
            ambient_color: sky.ambient_light_color,
            night_vision_color: [0.6; 3],
        };
        // A custom lightmap is opt-in: without one this is the default path, untouched.
        let palette = self.custom_lightmap.clone().and_then(|lightmaps| {
            // The world and weather the game set for this frame; a frame that set none (the
            // title, a loading or saving frame) has no custom lightmap.
            let weather = self.lightmap_weather.take().filter(|_| !frame.title);
            let input = crate::custom_lightmap::Input {
                sky: sky.sky_light_factor,
                flicker: frame.block_flicker,
                // The brightness the default texture uses: the option, less the Darkness blend.
                gamma: info.brightness,
                night_vision: frame.night_vision > 0.0,
                darkness: frame.darkness.1,
                weather: Default::default(),
            };
            let shader = self.core_lightmap.as_ref().map(|c| c.origin);
            match Source::select(shader, || palette_pixels(&*lightmaps, weather, input)) {
                Source::Palette(pixels) => Some(pixels),
                _ => None,
            }
        });
        // Lightmap is not a world pass, so its `Globals.ScreenSize` stays window-sized (#7199).
        let globals = (palette.is_none() && self.core_lightmap.is_some())
            .then(|| self.pack_globals(frame, [self.config.width, self.config.height]));
        if let Some(globals) = globals
            && let Some(core) = self.core_lightmap.as_mut()
        {
            core.upload(&mut self.uploads, encoder, globals, &info);
            if core.collect(&mut self.lightmap_chart.pixels) {
                self.lightmap_chart.copied();
            }
            core.draw(encoder, &self.lightmap, &self.lightmap_view);
            // Pixels go up again when the shader stops drawing.
            self.lightmap_uploaded = false;
            if self.custom_lightmap.is_some() {
                self.lightmap_drawn = Drawn::Shader;
            }
            return;
        }
        // The shader's copies still on their way are of a texture this frame replaces.
        if let Some(core) = self.core_lightmap.as_mut() {
            core.drop_copies();
        }
        // A palette, or white without a shader, goes up as pixels: the chart reads them at once.
        if self.custom_lightmap.is_some() {
            self.lightmap_drawn = Drawn::Uploaded;
        }
        let pixels = palette.unwrap_or([255; 16 * 16 * 4]);
        // A palette changes with the time of day, not every frame: upload only what differs.
        if pixels == self.lightmap_chart.pixels && self.lightmap_uploaded {
            self.lightmap_chart.uploaded(pixels);
            return;
        }
        self.uploads.texture(
            encoder,
            wgpu::TexelCopyTextureInfo {
                texture: &self.lightmap,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            16,
            16,
            &pixels,
        );
        self.lightmap_chart.uploaded(pixels);
        self.lightmap_uploaded = true;
    }
}

#[cfg(test)]
#[path = "core_lightmap_tests.rs"]
mod tests;
