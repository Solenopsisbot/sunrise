//! A GUI draw through another pipeline and a colour ramped across a sprite: `paint_fill_blended`
//! runs its fill as `GUI_DST_COLOR` (`DstColor`) only when asked, and `paint_sprite_region` puts
//! each corner's colour on its own edge, so the shader ramps from one to the other.
use super::{Blend, abgr, paint_fill_blended, paint_sprite_region};
use crate::hud::{HudAtlas, HudBatch, Rect};

/// A 16 x 16 sprite in the middle of the atlas.
const SPRITE: &str = "test/gauge";
const UV: Rect = Rect {
    u0: 0.5,
    v0: 0.25,
    u1: 0.75,
    v1: 0.5,
    w: 16,
    h: 16,
};

fn atlas() -> HudAtlas {
    let mut atlas = HudAtlas::build(&crate::resource_source::ResourceSource::directory(
        "/nonexistent/sunrise-test-assets".into(),
    ))
    .unwrap();
    atlas.sprites.insert(SPRITE.to_owned(), UV);
    atlas
}

#[test]
fn a_multiplied_fill_darkens_and_a_textured_one_does_not() {
    let atlas = atlas();
    let mut batch = HudBatch::scratch([320, 240]);
    paint_fill_blended(
        &mut batch,
        &atlas,
        [4.0, 6.0, 8.0, 2.0],
        0x8011_2233,
        Blend::DstColor,
    );
    assert_eq!(batch.vertices.len(), 6);
    let runs = batch.runs();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].1, crate::hud::Blend::DstColor);
    assert_eq!(runs[0].0, 0..6);

    let mut plain = HudBatch::scratch([320, 240]);
    paint_fill_blended(
        &mut plain,
        &atlas,
        [4.0, 6.0, 8.0, 2.0],
        0x8011_2233,
        Blend::Textured,
    );
    assert_eq!(plain.vertices.len(), 6);
    assert_eq!(plain.runs(), vec![(0..6, crate::hud::Blend::Alpha)]);
}

#[test]
fn a_gradient_sprite_carries_from_and_to_on_their_own_edges() {
    let atlas = atlas();
    let (from, to) = (0x00FF_0000, 0xFF00_00FF);
    let corners = |batch: &HudBatch| -> Vec<([f32; 2], u32)> {
        batch.vertices.iter().map(|v| (v.pos, v.color)).collect()
    };

    // Vertical: `from` along the top edge, `to` along the bottom.
    let mut batch = HudBatch::scratch([320, 240]);
    assert!(paint_sprite_region(
        &mut batch,
        &atlas,
        SPRITE,
        [0.0, 0.0, 16.0, 16.0],
        [10.0, 20.0, 4.0, 8.0],
        [from, from, to, to],
        Blend::Textured,
    ));
    assert_eq!(batch.vertices.len(), 6);
    for ([x, y], color) in corners(&batch) {
        assert!(x == 10.0 || x == 14.0, "{x}");
        assert_eq!(color, if y == 20.0 { abgr(from) } else { abgr(to) }, "{y}");
    }

    // Horizontal: `from` along the left edge, `to` along the right.
    let mut batch = HudBatch::scratch([320, 240]);
    assert!(paint_sprite_region(
        &mut batch,
        &atlas,
        SPRITE,
        [0.0, 0.0, 16.0, 16.0],
        [10.0, 20.0, 4.0, 8.0],
        [from, to, to, from],
        Blend::Textured,
    ));
    for ([x, _], color) in corners(&batch) {
        assert_eq!(color, if x == 10.0 { abgr(from) } else { abgr(to) }, "{x}");
    }
}

#[test]
fn a_multiplied_sprite_keeps_its_region_and_darkens() {
    let atlas = atlas();
    let mut batch = HudBatch::scratch([320, 240]);
    // The left half of the sprite, stretched to twice its width.
    assert!(paint_sprite_region(
        &mut batch,
        &atlas,
        SPRITE,
        [0.0, 0.0, 8.0, 16.0],
        [0.0, 0.0, 32.0, 16.0],
        [0xFFFF_FFFF; 4],
        Blend::DstColor,
    ));
    assert_eq!(batch.runs(), vec![(0..6, crate::hud::Blend::DstColor)]);
    assert_eq!(batch.vertices.len(), 6);
    // The sprite's left half is u 0.5..0.625: 0.5, 0.625, 0.625, 0.5, 0.625, 0.5 round the quad.
    let expected = [0.5, 0.625, 0.625, 0.5, 0.625, 0.5];
    for (v, u) in batch.vertices.iter().zip(expected) {
        assert_eq!(v.uv[0], u);
    }
    assert!(batch.vertices.iter().all(|v| v.color == u32::MAX));
}

#[test]
fn a_cropped_gui_sprite_keeps_its_multiply_blend() {
    let atlas = atlas();
    let mut batch = HudBatch::scratch([320, 240]);
    super::ResolvedGuiQuad {
        rect: UV,
        dst: [0.0, 0.0, 8.0, 16.0],
        color: u32::MAX,
    }
    .paint_sprite(
        &mut batch,
        &atlas,
        SPRITE,
        Some([16, 16, 8, 0]),
        Blend::DstColor,
    );
    assert_eq!(batch.runs(), vec![(0..6, crate::hud::Blend::DstColor)]);
    assert_eq!(batch.vertices[0].uv[0], 0.625);
    assert_eq!(batch.vertices[2].uv[0], 0.75);
}
