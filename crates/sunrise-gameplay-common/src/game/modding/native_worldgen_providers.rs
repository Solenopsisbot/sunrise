//! Native worker adapters for API-owned integer provider
//! (`BuiltInRegistries.INT_PROVIDER_TYPE`) and height provider
//! (`BuiltInRegistries.HEIGHT_PROVIDER_TYPE`) types.
//!
//! Providers decode once when a placed feature, configured feature, carver,
//! structure, dimension type or datapack entry loads. Sampling on worldgen
//! worker threads is one virtual call with no allocation or mod-table scan.
use mod_api::{
    FeatureError, HeightProvider as ApiHeightProvider, HeightProviderDecodeContext,
    HeightProviderRef, HeightProviderType, IntProvider as ApiIntProvider, IntProviderDecodeContext,
    IntProviderRef, IntProviderType, RandomSource, VerticalAnchor as ApiVerticalAnchor,
    WorldGenerationContext as ApiWorldGenerationContext,
};
use std::any::Any;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use sunrise_core::nbt::Tag;
use sunrise_world::worldgen::anchor::{
    VerticalAnchor as EngineVerticalAnchor, WorldGenerationContext as EngineWorldGenerationContext,
};
use sunrise_world::worldgen::height_provider::HeightProvider as EngineHeightProvider;
use sunrise_world::worldgen::mod_providers::{
    ModHeightProvider, ModHeightProviderType, ModHeightProviderTypes, ModIntProvider,
    ModIntProviderType, ModIntProviderTypes, ProviderDecodeScope, sample_height_provider,
    sample_int_provider,
};
use sunrise_world::worldgen::value_provider::IntProvider as EngineIntProvider;

fn panic_detail(payload: Box<dyn Any + Send>) -> Option<String> {
    if let Some(s) = payload.downcast_ref::<&str>() {
        Some((*s).to_owned())
    } else {
        payload.downcast::<String>().ok().map(|s| *s)
    }
}

fn format_panic(
    kind: &str,
    mod_id: &str,
    type_id: &str,
    phase: &str,
    payload: Box<dyn Any + Send>,
) -> String {
    match panic_detail(payload) {
        Some(detail) if !detail.is_empty() => {
            format!("mod {mod_id}: {kind} {type_id} panicked during {phase}: {detail}")
        }
        _ => format!("mod {mod_id}: {kind} {type_id} panicked during {phase}"),
    }
}

fn config_to_tag(config: &serde_json::Value) -> Result<Tag, String> {
    match sunrise_core::json_nbt::json_to_tag(config) {
        Ok(tag) => Ok(tag),
        Err(err) => {
            if let Some(map) = config.as_object() {
                for (key, value) in map {
                    if let Err(field_err) = sunrise_core::json_nbt::json_to_tag(value) {
                        return Err(format!("field {key}: {field_err}"));
                    }
                }
            }
            Err(err.to_string())
        }
    }
}

fn to_api_context(context: EngineWorldGenerationContext) -> ApiWorldGenerationContext {
    ApiWorldGenerationContext::new(context.min_y, context.height, context.sea_level)
}

fn to_engine_context(context: ApiWorldGenerationContext) -> EngineWorldGenerationContext {
    EngineWorldGenerationContext::new(context.min_y, context.height, context.sea_level)
}

fn to_api_anchor(anchor: EngineVerticalAnchor) -> ApiVerticalAnchor {
    match anchor {
        EngineVerticalAnchor::Absolute(y) => ApiVerticalAnchor::Absolute(y),
        EngineVerticalAnchor::AboveBottom(offset) => ApiVerticalAnchor::AboveBottom(offset),
        EngineVerticalAnchor::BelowTop(offset) => ApiVerticalAnchor::BelowTop(offset),
        EngineVerticalAnchor::RelativeToSeaLevel(offset) => {
            ApiVerticalAnchor::RelativeToSeaLevel(offset)
        }
    }
}

fn int_provider_ref(provider: Arc<EngineIntProvider>) -> IntProviderRef {
    let mod_provider = provider.as_mod().and_then(|inner| {
        let inner: &dyn Any = &**inner;
        inner
            .downcast_ref::<ModIntAdapter>()
            .map(|adapter| adapter.inner.clone())
    });
    let bounds_provider = provider.clone();
    let bounds = Arc::new(move || bounds_provider.bounds());
    let sampler = Arc::new(move |random: &mut dyn RandomSource| {
        sample_int_provider(&provider, random)
            .map_err(|e| FeatureError::new(std::io::Error::other(e.to_string())))
    });
    mod_api::__private::int_provider_ref(bounds, sampler, mod_provider)
}

fn height_provider_ref(provider: Arc<EngineHeightProvider>) -> HeightProviderRef {
    let mod_provider = provider.as_mod().and_then(|inner| {
        let inner: &dyn Any = &**inner;
        inner
            .downcast_ref::<ModHeightAdapter>()
            .map(|adapter| adapter.inner.clone())
    });
    let sampler = Arc::new(
        move |random: &mut dyn RandomSource, context: ApiWorldGenerationContext| {
            sample_height_provider(&provider, random, to_engine_context(context))
                .map_err(|e| FeatureError::new(std::io::Error::other(e.to_string())))
        },
    );
    mod_api::__private::height_provider_ref(sampler, mod_provider)
}

struct ProviderDecoding<'a> {
    scope: &'a ProviderDecodeScope,
}
impl ProviderDecoding<'_> {
    fn decode_int(&self, config: &Tag) -> Result<IntProviderRef, FeatureError> {
        let value = sunrise_core::json_nbt::tag_to_json(config)
            .map_err(|e| FeatureError::new(std::io::Error::other(e.to_string())))?;
        let provider = self
            .scope
            .decode_int_provider(&value.to_string())
            .map_err(|e| FeatureError::new(std::io::Error::other(e.to_string())))?;
        Ok(int_provider_ref(Arc::new(provider)))
    }
}
impl IntProviderDecodeContext for ProviderDecoding<'_> {
    fn int_provider(&self, config: &Tag) -> Result<IntProviderRef, FeatureError> {
        self.decode_int(config)
    }
}
impl HeightProviderDecodeContext for ProviderDecoding<'_> {
    fn height_provider(&self, config: &Tag) -> Result<HeightProviderRef, FeatureError> {
        let value = sunrise_core::json_nbt::tag_to_json(config)
            .map_err(|e| FeatureError::new(std::io::Error::other(e.to_string())))?;
        let provider = self
            .scope
            .decode_height_provider(&value.to_string())
            .map_err(|e| FeatureError::new(std::io::Error::other(e.to_string())))?;
        Ok(height_provider_ref(Arc::new(provider)))
    }
    fn int_provider(&self, config: &Tag) -> Result<IntProviderRef, FeatureError> {
        self.decode_int(config)
    }
    fn vertical_anchor(&self, config: &Tag) -> Result<ApiVerticalAnchor, FeatureError> {
        let value = sunrise_core::json_nbt::tag_to_json(config)
            .map_err(|e| FeatureError::new(std::io::Error::other(e.to_string())))?;
        let anchor = self
            .scope
            .decode_vertical_anchor(&value.to_string())
            .map_err(|e| FeatureError::new(std::io::Error::other(e.to_string())))?;
        Ok(to_api_anchor(anchor))
    }
}

struct IntProviderTypeAdapter {
    mod_id: &'static str,
    type_id: String,
    inner: Arc<dyn IntProviderType>,
}
impl ModIntProviderType for IntProviderTypeAdapter {
    fn decode(
        &self,
        config: &serde_json::Value,
        scope: &ProviderDecodeScope,
    ) -> Result<Arc<dyn ModIntProvider>, String> {
        let tag = config_to_tag(config)?;
        let context = ProviderDecoding { scope };
        let decoded = catch_unwind(AssertUnwindSafe(|| self.inner.decode(&context, &tag)))
            .map_err(|payload| {
                format_panic(
                    "int provider",
                    self.mod_id,
                    &self.type_id,
                    "decode",
                    payload,
                )
            })?
            .map_err(|e| e.to_string())?;
        Ok(Arc::new(ModIntAdapter {
            inner: decoded,
            tag,
        }))
    }
}

struct ModIntAdapter {
    inner: Arc<dyn ApiIntProvider>,
    tag: Tag,
}
impl fmt::Debug for ModIntAdapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModIntAdapter")
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}
impl ModIntProvider for ModIntAdapter {
    fn sample(&self, random: &mut dyn RandomSource) -> i32 {
        self.inner.sample(random)
    }
    fn bounds(&self) -> [i32; 2] {
        self.inner.bounds()
    }
    fn to_nbt(&self) -> Tag {
        self.tag.clone()
    }
}

struct HeightProviderTypeAdapter {
    mod_id: &'static str,
    type_id: String,
    inner: Arc<dyn HeightProviderType>,
}
impl ModHeightProviderType for HeightProviderTypeAdapter {
    fn decode(
        &self,
        config: &serde_json::Value,
        scope: &ProviderDecodeScope,
    ) -> Result<Arc<dyn ModHeightProvider>, String> {
        let tag = config_to_tag(config)?;
        let context = ProviderDecoding { scope };
        let decoded = catch_unwind(AssertUnwindSafe(|| self.inner.decode(&context, &tag)))
            .map_err(|payload| {
                format_panic(
                    "height provider",
                    self.mod_id,
                    &self.type_id,
                    "decode",
                    payload,
                )
            })?
            .map_err(|e| e.to_string())?;
        Ok(Arc::new(ModHeightAdapter { inner: decoded }))
    }
}

#[derive(Debug)]
struct ModHeightAdapter {
    inner: Arc<dyn ApiHeightProvider>,
}
impl ModHeightProvider for ModHeightAdapter {
    fn sample(&self, random: &mut dyn RandomSource, context: EngineWorldGenerationContext) -> i32 {
        self.inner.sample(random, to_api_context(context))
    }
}

#[cfg(test)]
#[path = "native_worldgen_providers/tests.rs"]
mod tests;

/// Registered API integer provider declarations become engine adapters once.
pub fn installed_int_provider_types() -> ModIntProviderTypes {
    mod_api::__private::int_provider_type_declarations()
        .into_iter()
        .map(|(id, mod_id, inner)| {
            let ty: Arc<dyn ModIntProviderType> = Arc::new(IntProviderTypeAdapter {
                mod_id,
                type_id: id.clone(),
                inner,
            });
            (id, ty)
        })
        .collect()
}

/// Registered API height provider declarations become engine adapters once.
pub fn installed_height_provider_types() -> ModHeightProviderTypes {
    mod_api::__private::height_provider_type_declarations()
        .into_iter()
        .map(|(id, mod_id, inner)| {
            let ty: Arc<dyn ModHeightProviderType> = Arc::new(HeightProviderTypeAdapter {
                mod_id,
                type_id: id.clone(),
                inner,
            });
            (id, ty)
        })
        .collect()
}
