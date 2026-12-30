//! `LivingEntityRenderer.submit` / `getRenderType` for an invisible body that still
//! draws geometry: either translucent for a viewer who can see it (`Entity.isInvisibleTo`)
//! or as an outline silhouette when it appears glowing (`RenderTypes.outline`).
use super::{
    Atlas, FrameDraw, Mob, MobSyncedRef, RenderDataSource, Species, WornLayer, base_transform,
    body_color, render_visible, render_with_frame,
};
use crate::mesher::Vertex;
use sunrise_sim::mobs::OldLiving;
use sunrise_sim::store::base::EntityBase;

#[allow(clippy::too_many_arguments)]
fn render_invisible_body(
    m: &Mob,
    base: &EntityBase,
    old: OldLiving,
    synced: MobSyncedRef<'_>,
    alpha: f32,
    camera: glam::DVec3,
    atlas: Atlas,
    light: u32,
    data: &dyn RenderDataSource,
    extra: &[WornLayer<'_>],
    tint: u32,
    frame: &mut FrameDraw<'_>,
    out: &mut Vec<Vertex>,
) {
    // `IllusionerRenderer.isBodyVisible` is true always: an invisible illusioner
    // draws its mirrors in the normal render type, not a single invisible body.
    if m.species() == Species::Illusioner {
        render_with_frame(
            m, base, old, synced, alpha, camera, atlas, light, data, extra, frame, out,
        );
        return;
    }
    render_visible(
        m,
        base,
        old,
        synced,
        alpha,
        Some(camera),
        [base_transform(
            m,
            base,
            old,
            synced,
            data.riding(base.id.get()),
            alpha,
            camera,
            data.render_offset(m, base, alpha),
        )],
        atlas,
        light,
        data,
        extra,
        Some(tint),
        frame,
        out,
        None,
    );
}

/// `Entity.isInvisibleTo` is false for a spectator, and for a teammate of a
/// team that sees friendly invisibles, so the body it cannot show as visible
/// draws `forceTransparent`: `RenderTypes.entityTranslucentCull` at `baseColor`
/// 654311423, `ARGB.multiply`ed with `getModelTint` (`body_color`), and its
/// layers draw as they would for a visible body. Exception: an invisible
/// illusioner (`IllusionerRenderer.isBodyVisible` is always true) draws its
/// four mirror images in the normal opaque render type via [`render_with_frame`].
#[allow(clippy::too_many_arguments)]
pub fn render_seen_invisible(
    m: &Mob,
    base: &EntityBase,
    old: OldLiving,
    synced: MobSyncedRef<'_>,
    alpha: f32,
    camera: glam::DVec3,
    atlas: Atlas,
    light: u32,
    data: &dyn RenderDataSource,
    extra: &[WornLayer<'_>],
    frame: &mut FrameDraw<'_>,
    out: &mut Vec<Vertex>,
) {
    let tint = (body_color(m, alpha) & 0x00FF_FFFF) | 0x2600_0000;
    render_invisible_body(
        m, base, old, synced, alpha, camera, atlas, light, data, extra, tint, frame, out,
    );
}

/// `LivingEntityRenderer.getRenderType` when `!isBodyVisible && !forceTransparent && appearGlowing`:
/// vanilla gives the invisible body `RenderTypes.outline(texture)` with `baseColor = -1`
/// multiplied by `getModelTint`, so the caller captures its silhouette for the outline pass and
/// discards the regular body vertices afterward. Exception: an invisible illusioner still draws
/// its four mirror images via [`render_with_frame`].
#[allow(clippy::too_many_arguments)]
pub fn render_invisible_outline(
    m: &Mob,
    base: &EntityBase,
    old: OldLiving,
    synced: MobSyncedRef<'_>,
    alpha: f32,
    camera: glam::DVec3,
    atlas: Atlas,
    light: u32,
    data: &dyn RenderDataSource,
    extra: &[WornLayer<'_>],
    frame: &mut FrameDraw<'_>,
    out: &mut Vec<Vertex>,
) {
    render_invisible_body(
        m,
        base,
        old,
        synced,
        alpha,
        camera,
        atlas,
        light,
        data,
        extra,
        body_color(m, alpha),
        frame,
        out,
    );
}
