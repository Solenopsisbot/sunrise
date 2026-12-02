//! The eight terrain-router fields used by Java Edition 26.3.
use super::{DecodeError, Object, climate::ClimateSampler, density::DensityRegistry, required};
use std::sync::Arc;
use sunrise_core::density::{
    CompiledDensityProgram, DensitySampler,
    graph::{CompileError, DensityCompiler, FunctionId},
};

/// Declaration and compilation order: the six climate fields, surface, density.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum RouterField {
    Temperature,
    Vegetation,
    Continents,
    Erosion,
    Depth,
    Ridges,
    ChunkSurfaceLevel,
    FinalDensity,
}
impl RouterField {
    pub const ALL: [Self; 8] = [
        Self::Temperature,
        Self::Vegetation,
        Self::Continents,
        Self::Erosion,
        Self::Depth,
        Self::Ridges,
        Self::ChunkSurfaceLevel,
        Self::FinalDensity,
    ];
    pub const fn name(self) -> &'static str {
        match self {
            Self::Temperature => "temperature",
            Self::Vegetation => "vegetation",
            Self::Continents => "continents",
            Self::Erosion => "erosion",
            Self::Depth => "depth",
            Self::Ridges => "ridges",
            Self::ChunkSurfaceLevel => "chunk_surface_level",
            Self::FinalDensity => "final_density",
        }
    }
}

/// Root IDs belong to the registry graph used to decode this router.
#[derive(Clone, Copy, Debug)]
pub struct NoiseRouter {
    functions: [FunctionId; 8],
}
impl NoiseRouter {
    /// Decode the router object itself. Noise settings, aquifer and material
    /// configuration are separate codecs and are not parsed by this method.
    /// Missing/null fields or any invalid root leave the registry unchanged.
    pub fn from_json(json: &str, registry: &mut DensityRegistry) -> Result<Self, DecodeError> {
        let object: Object = serde_json::from_str(json)?;
        let inputs = RouterField::ALL
            .iter()
            .map(|field| required(&object, field.name()).map(|raw| raw.get()))
            .collect::<Result<Vec<_>, _>>()?;
        let functions = registry
            .decode_functions(&inputs)?
            .try_into()
            .map_err(|_| DecodeError::Field("router field count"))?;
        Ok(Self { functions })
    }
    pub fn function(self, field: RouterField) -> FunctionId {
        self.functions[field as usize]
    }
    /// One compiler owns the cache namespace for every router field. Existing
    /// compiler samplers and cache IDs are reused rather than reset per root.
    pub fn compile(self, compiler: &mut DensityCompiler) -> Result<RouterSamplers, CompileError> {
        let samplers = self
            .functions
            .iter()
            .map(|id| compiler.get_sampler(*id))
            .collect::<Result<Vec<_>, _>>()?
            .try_into()
            .expect("one sampler for each of eight router fields");
        let climate_program = compiler.compile_program(&self.functions[..6]).ok();
        Ok(RouterSamplers {
            samplers,
            climate_program,
        })
    }
    /// Compile only the six climate roots, in vanilla's sampler-binding order.
    pub fn compile_climate(
        self,
        compiler: &mut DensityCompiler,
    ) -> Result<ClimateSampler, CompileError> {
        let samplers = self.functions[..6]
            .iter()
            .map(|id| compiler.get_sampler(*id))
            .collect::<Result<Vec<_>, _>>()?
            .try_into()
            .expect("one sampler for each of six climate fields");
        let program = compiler.compile_program(&self.functions[..6]).ok();
        Ok(match program {
            Some(program) => ClimateSampler::with_program(samplers, program),
            None => ClimateSampler::new(samplers),
        })
    }
}
#[derive(Debug)]
pub struct RouterSamplers {
    samplers: [Arc<dyn DensitySampler>; 8],
    climate_program: Option<Arc<CompiledDensityProgram>>,
}
impl RouterSamplers {
    pub fn get(&self, field: RouterField) -> &Arc<dyn DensitySampler> {
        &self.samplers[field as usize]
    }
    pub fn climate_sampler(&self) -> ClimateSampler {
        let samplers = std::array::from_fn(|i| self.samplers[i].clone());
        match &self.climate_program {
            Some(program) => ClimateSampler::with_program(samplers, Arc::clone(program)),
            None => ClimateSampler::new(samplers),
        }
    }
    pub fn climate_program(&self) -> Option<&Arc<CompiledDensityProgram>> {
        self.climate_program.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use sunrise_core::density::SamplerContext;

    #[test]
    fn roots_share_holder_cache_and_failed_router_leaves_graph_unchanged() {
        let mut registry = DensityRegistry::from_json(
            &BTreeMap::new(),
            &BTreeMap::from([(
                "minecraft:shared".into(),
                r#"{"type":"cache","input":{"type":"gradient","axis":"x","from_coordinate":0,"to_coordinate":16,"from_value":-1,"to_value":1}}"#.into(),
            )]),
        )
        .unwrap();
        let object: BTreeMap<_, _> = RouterField::ALL
            .iter()
            .map(|field| (field.name(), "minecraft:shared"))
            .collect();
        let json = serde_json::to_string(&object).unwrap();
        let expected = registry
            .graph()
            .clone()
            .insert(sunrise_core::density::graph::GraphNode::Constant(123.0))
            .unwrap();
        let invalid = json
            .replace(
                "\"temperature\":\"minecraft:shared\"",
                "\"temperature\":123",
            )
            .replace(
                "\"final_density\":\"minecraft:shared\"",
                "\"final_density\":{\"type\":\"missing\"}",
            );
        assert!(NoiseRouter::from_json(&invalid, &mut registry).is_err());
        assert_eq!(registry.decode_functions(&["123"]).unwrap()[0], expected);
        let router = NoiseRouter::from_json(&json, &mut registry).unwrap();
        for field in RouterField::ALL {
            assert_eq!(
                router.function(field),
                registry.reference("minecraft:shared").unwrap()
            );
        }
        let mut compiler = DensityCompiler::new_seeded(registry.into_graph(), 0, false);
        let samplers = router.compile(&mut compiler).unwrap();
        assert_eq!(compiler.cache_count(), 1);
        let mut context = SamplerContext::cached();
        for field in RouterField::ALL {
            assert_eq!(
                samplers
                    .get(field)
                    .sample_value(&mut context, [4, 99, -32])
                    .unwrap(),
                -0.5
            );
        }
    }

    #[test]
    fn fused_climate_program_matches_per_field_tree_evaluation_bit_for_bit() {
        let noises = BTreeMap::from([
            (
                "minecraft:offset".into(),
                r#"{"base_octave":-3,"amplitudes":[1.0,1.0,1.0,0.0]}"#.into(),
            ),
            (
                "minecraft:temperature".into(),
                r#"{"base_octave":-8,"amplitudes":[1.5,0.0,1.0]}"#.into(),
            ),
            (
                "minecraft:vegetation".into(),
                r#"{"base_octave":-8,"amplitudes":[1.0,1.0]}"#.into(),
            ),
            (
                "minecraft:continentalness".into(),
                r#"{"base_octave":-9,"amplitudes":[1.0,1.0,2.0,2.0]}"#.into(),
            ),
            (
                "minecraft:erosion".into(),
                r#"{"base_octave":-9,"amplitudes":[1.0,1.0,0.0,1.0]}"#.into(),
            ),
            (
                "minecraft:ridge".into(),
                r#"{"base_octave":-7,"amplitudes":[1.0,2.0,1.0]}"#.into(),
            ),
        ]);
        let densities = BTreeMap::from([
            (
                "minecraft:shift_x".into(),
                r#"{"type":"cache","input":{"type":"shift_a","noise":"minecraft:offset"}}"#.into(),
            ),
            (
                "minecraft:shift_z".into(),
                r#"{"type":"cache","input":{"type":"shift_b","noise":"minecraft:offset"}}"#.into(),
            ),
            (
                "minecraft:continents".into(),
                r#"{"type":"cache","input":{"type":"noise","noise":"minecraft:continentalness","xz_scale":0.25,"y_scale":0.0,"shift_x":"minecraft:shift_x","shift_z":"minecraft:shift_z"}}"#.into(),
            ),
            (
                "minecraft:erosion".into(),
                r#"{"type":"cache","input":{"type":"noise","noise":"minecraft:erosion","xz_scale":0.25,"y_scale":0.0,"shift_x":"minecraft:shift_x","shift_z":"minecraft:shift_z"}}"#.into(),
            ),
            (
                "minecraft:ridges".into(),
                r#"{"type":"cache","input":{"type":"noise","noise":"minecraft:ridge","xz_scale":0.25,"y_scale":0.0,"shift_x":"minecraft:shift_x","shift_z":"minecraft:shift_z"}}"#.into(),
            ),
        ]);
        let mut registry = DensityRegistry::from_json(&noises, &densities).unwrap();
        let router_json = r#"{
            "temperature": {"type":"noise","noise":"minecraft:temperature","xz_scale":0.25,"y_scale":0.0,"shift_x":"minecraft:shift_x","shift_z":"minecraft:shift_z"},
            "vegetation": {"type":"noise","noise":"minecraft:vegetation","xz_scale":0.25,"y_scale":0.0,"shift_x":"minecraft:shift_x","shift_z":"minecraft:shift_z"},
            "continents": "minecraft:continents",
            "erosion": "minecraft:erosion",
            "depth": {"type":"add","left":{"type":"gradient","axis":"y","from_coordinate":-64,"to_coordinate":320,"from_value":1.5,"to_value":-1.5},"right":{"type":"lerp","alpha":{"type":"blend_alpha"},"first":{"type":"blend_offset"},"second":{"type":"spline","spline":{"coordinate":"minecraft:continents","points":[{"location":-0.5,"value":-0.3,"derivative":0.1},{"location":0.5,"value":0.4,"derivative":0.0}]}}}},
            "ridges": "minecraft:ridges",
            "chunk_surface_level": 64,
            "final_density": {"type":"interpolated","cell_size_xz":4,"cell_size_y":8,"input":{"type":"old_blended_noise","xz_scale":0.25,"y_scale":0.125,"xz_factor":80.0,"y_factor":160.0,"smear_scale_multiplier":8.0}}
        }"#;
        let router = NoiseRouter::from_json(router_json, &mut registry).unwrap();

        let mut ir_compiler = DensityCompiler::new_seeded(registry.graph().clone(), 777, false);
        let compiled = router.compile(&mut ir_compiler).unwrap();
        assert!(compiled.climate_program().is_some());
        let fused_climate = compiled.climate_sampler();

        // Plain per-field ClimateSampler without fused program (using single-field samplers).
        let plain_climate = ClimateSampler::new(std::array::from_fn(|i| {
            compiled.get(RouterField::ALL[i]).clone()
        }));

        let mut fused_ctx = SamplerContext::cached();
        let mut plain_ctx = SamplerContext::cached();
        let fused_vol = fused_climate
            .sample_volume(&mut fused_ctx, [-8, -16, 12], [4, 24, 4])
            .unwrap();
        let plain_vol = plain_climate
            .sample_volume(&mut plain_ctx, [-8, -16, 12], [4, 24, 4])
            .unwrap();
        for z in 12..16 {
            for x in -8..-4 {
                for y in -16..8 {
                    assert_eq!(
                        fused_vol.target([x, y, z]),
                        plain_vol.target([x, y, z]),
                        "climate mismatch at quart [{x}, {y}, {z}]"
                    );
                }
            }
        }
    }
}
