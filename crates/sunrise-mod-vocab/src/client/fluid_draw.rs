//! Still-fluid boxes drawn by block entity, mob and player submit hooks
//! ([`BlockEntityDrawContext::fluid_box`](crate::BlockEntityDrawContext::fluid_box)), and their
//! resolved client appearance
//! ([`ClientRenderClientHost::fluid_look`](crate::prelude::ClientRenderClientHost::fluid_look)).

/// A fluid's client appearance, resolved once per resource load
/// ([`ClientRenderClientHost::fluid_look`](crate::prelude::ClientRenderClientHost::fluid_look)).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
// no wire: an owned read of the published fluid look, never sent.
pub struct FluidLook {
    /// The packed atlas sprite `fluid_box` tiles (`block/water_still`, a look's `sprite`,
    /// `sunrise:flat_color` for a look without a sprite, or `missingno` when no look or sprite is
    /// loaded). Usable directly with
    /// [`BlockEntityDrawContext::quad`](crate::BlockEntityDrawContext::quad),
    /// [`BlockEntityDrawContext::cube`](crate::BlockEntityDrawContext::cube), and
    /// [`ClientRenderClientHost::texture_sprites`](crate::prelude::ClientRenderClientHost::texture_sprites).
    pub sprite: String,
    /// `0xAARRGGBB`: the fluid's colour (water `0xFF3F76E4`, lava `0xFFFF_FFFF`, a look's `tint`,
    /// or `0xFF9A_9A9A` when a look omits it).
    pub tint: u32,
    /// The fluid's block light level, 0 to 15 (15 for lava, 0 for water, a mod fluid's block
    /// `light_level`).
    pub light: u8,
}

impl FluidLook {
    /// A resolved fluid appearance from its packed atlas sprite name, `0xAARRGGBB` tint, and
    /// block light level (0 to 15).
    #[inline]
    pub fn new(sprite: String, tint: u32, light: u8) -> Self {
        Self {
            sprite,
            tint,
            light,
        }
    }
}

/// How [`BlockEntityDrawContext::fluid_box`](crate::BlockEntityDrawContext::fluid_box) draws a
/// still fluid: a machine's tank, a basin's contents.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
#[derive(sunrise_mod_api_macros::Wire)]
pub struct FluidBoxOptions {
    /// `0xAARRGGBB` drawn in place of the stack's own tint: plain water's `0xFF3F76E4`
    /// (never the biome's water colour) and lava's white. `None` keeps the stack's.
    pub argb: Option<u32>,
    /// Whether the box's bottom face is drawn; the other five always are.
    pub render_bottom: bool,
    /// `TextureAtlasSprite.uvShrinkRatio`: how far each face's UVs pull in towards
    /// the sprite's centre. A port passes its sprite's own, 4 over the largest dimension of the
    /// atlas it was stitched into; Sunrise keeps block sprites in arrays, so it asks for it.
    pub uv_shrink_ratio: f32,
}

impl FluidBoxOptions {
    /// The stack's own tint, `render_bottom` and `uv_shrink_ratio`.
    #[inline]
    pub fn new(render_bottom: bool, uv_shrink_ratio: f32) -> Self {
        Self {
            argb: None,
            render_bottom,
            uv_shrink_ratio,
        }
    }

    /// The same options drawn in `argb` (`0xAARRGGBB`) instead of the stack's tint.
    #[inline]
    pub fn with_argb(self, argb: u32) -> Self {
        Self {
            argb: Some(argb),
            ..self
        }
    }
}
