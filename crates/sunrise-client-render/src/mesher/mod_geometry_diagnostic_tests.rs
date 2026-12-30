use super::*;

#[test]
fn missing_sprite_diagnostic_is_bounded_without_limiting_valid_names() {
    let name = "界".repeat(350_000);
    let quad = SectionQuad {
        positions: [[0.0; 3]; 4],
        uvs: [[0.0; 2]; 4],
        color: 0,
        light: [0; 2],
        translucent: false,
    };
    let mut sprites = BTreeMap::new();
    let mut budget = Budget {
        quads: 1,
        bytes: QUAD_BYTES,
    };
    let shared = AtomicUsize::new(0);
    let mut batch = Batch::new(&sprites, &mut budget, &shared);
    assert!(!batch.add(&name, quad));
    let diagnostic = batch.refused.as_ref().unwrap();
    assert!(diagnostic.len() < 320);
    assert!(diagnostic.contains('…'));
    assert_eq!(batch.in_flight, 0);
    drop(batch);
    sprites.insert(name.clone(), 1);
    let mut batch = Batch::new(&sprites, &mut budget, &shared);
    assert!(batch.add(&name, quad));
}

#[test]
fn translucent_mod_quad_preserves_alpha_and_marks_vertex_alpha_layer() {
    let quad = SectionQuad {
        positions: [
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
        ],
        uvs: [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]],
        color: 0x1E20_4060,
        light: [15, 7],
        translucent: true,
    };
    let vertices = pack_vertices(&quad, 9);
    assert!(
        vertices
            .iter()
            .all(|v| v.color == 0x1E60_4020 && v.layer == (9 | crate::mesher::VERTEX_ALPHA_LAYER))
    );
}

#[test]
fn solid_mod_quad_clears_emission_and_fluid_bits_from_arbitrary_alpha() {
    let quad = SectionQuad {
        positions: [
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
        ],
        uvs: [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]],
        color: 0x1E20_4060,
        light: [15, 0],
        translucent: false,
    };
    let vertices = pack_vertices(&quad, 9);
    assert!(vertices.iter().all(|v| {
        v.color == 0xFF60_4020
            && (v.color & crate::mesher::EMISSION_BITS) == crate::mesher::EMISSION_BITS
            && (v.color & crate::mesher::FLUID_FACE_BITS) == crate::mesher::FLUID_FACE_BITS
            && v.layer == 9
    }));
}
