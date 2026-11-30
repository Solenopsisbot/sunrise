//! Native adapter for API-owned integer and height provider types: the engine's
//! `ModIntProviderType`/`ModIntProvider` and `ModHeightProviderType`/`ModHeightProvider` around
//! a mod's `IntProviderType`/`IntProviderBody` and `HeightProviderType`/`HeightProviderBody`.
use std::sync::Arc;
use sunrise_world::worldgen::mod_providers::{
    ModHeightProvider, ModHeightProviderType, ModHeightProviderTypes, ModIntProvider,
    ModIntProviderType, ModIntProviderTypes,
};

/// The engine's integer provider type around a mod's.
struct IntType {
    inner: Arc<dyn mod_api::IntProviderType>,
}

impl ModIntProviderType for IntType {
    fn decode(
        &self,
        context: &dyn mod_api::IntProviderDecodeContext,
        config: &str,
    ) -> Result<Arc<dyn ModIntProvider>, String> {
        let config = sunrise_core::json_nbt::parse_json_tag(config).map_err(|e| e.to_string())?;
        let inner = self
            .inner
            .decode(context, &config)
            .map_err(|e| e.to_string())?;
        Ok(Arc::new(IntBody { inner }))
    }
}

/// The engine's integer provider around a mod's body.
struct IntBody {
    inner: Arc<dyn mod_api::IntProviderBody>,
}

impl std::fmt::Debug for IntBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IntBody")
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}

impl ModIntProvider for IntBody {
    fn sample(&self, random: &mut dyn mod_api::RandomSource) -> i32 {
        self.inner.sample(random)
    }
    fn bounds(&self) -> [i32; 2] {
        self.inner.bounds()
    }
}

/// The engine's height provider type around a mod's.
struct HeightType {
    inner: Arc<dyn mod_api::HeightProviderType>,
}

impl ModHeightProviderType for HeightType {
    fn decode(
        &self,
        context: &dyn mod_api::HeightProviderDecodeContext,
        config: &str,
    ) -> Result<Arc<dyn ModHeightProvider>, String> {
        let config = sunrise_core::json_nbt::parse_json_tag(config).map_err(|e| e.to_string())?;
        let inner = self
            .inner
            .decode(context, &config)
            .map_err(|e| e.to_string())?;
        Ok(Arc::new(HeightBody { inner }))
    }
}

/// The engine's height provider around a mod's body.
struct HeightBody {
    inner: Arc<dyn mod_api::HeightProviderBody>,
}

impl std::fmt::Debug for HeightBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HeightBody")
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}

impl ModHeightProvider for HeightBody {
    fn sample(
        &self,
        random: &mut dyn mod_api::RandomSource,
        context: sunrise_world::worldgen::anchor::WorldGenerationContext,
    ) -> i32 {
        let api =
            mod_api::WorldGenerationContext::new(context.min_y, context.height, context.sea_level);
        self.inner.sample(random, api)
    }
}

/// Registered API declarations become engine adapters once.
pub fn installed_int_provider_types() -> ModIntProviderTypes {
    mod_api::__private::int_provider_type_declarations()
        .into_iter()
        .map(|(id, inner)| {
            let ty: Arc<dyn ModIntProviderType> = Arc::new(IntType { inner });
            (id, ty)
        })
        .collect()
}

/// Registered API declarations become engine adapters once.
pub fn installed_height_provider_types() -> ModHeightProviderTypes {
    mod_api::__private::height_provider_type_declarations()
        .into_iter()
        .map(|(id, inner)| {
            let ty: Arc<dyn ModHeightProviderType> = Arc::new(HeightType { inner });
            (id, ty)
        })
        .collect()
}

#[cfg(test)]
#[path = "native_worldgen_providers/tests.rs"]
mod tests;
