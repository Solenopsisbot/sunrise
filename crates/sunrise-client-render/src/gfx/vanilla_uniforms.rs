//! The fixed std140 slots shared by the core renderers and mod pipelines.

use glam::Mat4;

/// Pack vanilla's 1024-byte `Globals`, `Projection`, `DynamicTransforms`, and `Fog` blocks.
///
/// Callers provide their already-computed globals, projection and model-view values. The texture
/// transform is identity, `ModelOffset` and all block padding are zero, as in the vanilla layout.
pub(crate) fn pack_vanilla_uniforms(
    globals: [u8; 48],
    projection: Mat4,
    model_view: Mat4,
    color: [f32; 4],
    fog_color: [f32; 4],
    fog: [f32; 6],
) -> [u8; 1024] {
    let mut data = [0f32; 256];
    data[64..80].copy_from_slice(&projection.to_cols_array());
    data[128..144].copy_from_slice(&model_view.to_cols_array());
    data[144..160].copy_from_slice(&Mat4::IDENTITY.to_cols_array());
    data[160..164].copy_from_slice(&color);
    data[192..196].copy_from_slice(&fog_color);
    data[196..202].copy_from_slice(&fog);

    let mut bytes = [0u8; 1024];
    bytes.copy_from_slice(bytemuck::cast_slice(&data));
    bytes[..48].copy_from_slice(&globals);
    bytes
}

#[cfg(test)]
mod tests {
    use super::pack_vanilla_uniforms;
    use glam::Mat4;

    #[test]
    fn packs_each_std140_block_at_its_vanilla_byte_offset() {
        let globals = std::array::from_fn::<_, 48, _>(|i| i as u8);
        let projection_values = std::array::from_fn::<_, 16, _>(|i| i as f32 + 1.0);
        let model_view_values = std::array::from_fn::<_, 16, _>(|i| i as f32 + 21.0);
        let color = [0.25, 0.5, 0.75, 1.0];
        let fog_color = [0.125, 0.375, 0.625, 0.875];
        let fog = [2.0, 3.0, 5.0, 7.0, 11.0, 13.0];

        let bytes = pack_vanilla_uniforms(
            globals,
            Mat4::from_cols_array(&projection_values),
            Mat4::from_cols_array(&model_view_values),
            color,
            fog_color,
            fog,
        );
        let data: Vec<f32> = bytemuck::pod_collect_to_vec(&bytes);

        assert_eq!(&bytes[..48], &globals);
        assert_eq!(&data[64..80], &projection_values);
        assert_eq!(&data[128..144], &model_view_values);
        assert_eq!(
            &data[144..160],
            &Mat4::IDENTITY.to_cols_array(),
            "TextureMat"
        );
        assert_eq!(&data[160..164], &color, "ColorModulator");
        assert_eq!(&data[164..192], &[0.0; 28], "ModelOffset and padding");
        assert_eq!(&data[192..196], &fog_color, "FogColor");
        assert_eq!(&data[196..202], &fog, "Fog distances and shape");
        assert_eq!(&data[202..], &[0.0; 54], "Fog padding and unused blocks");
    }
}
