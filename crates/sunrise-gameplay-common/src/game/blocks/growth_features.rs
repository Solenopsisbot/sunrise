use std::sync::Arc;
use sunrise_sim::vanillagen;
use sunrise_world::worldgen::live::LiveFeatures;

/// The feature registry over `overrides`: the world's data packs' and the
/// mods' worldgen entries, which a sapling's or a mod's feature may be one of.
/// `Ok(None)` when the bundle has no features.
pub fn build_live_features(
    resources: &std::path::Path,
    registry: &'static sunrise_world::registry::BlockRegistry,
    source: &sunrise_assets::resource_source::ResourceSource,
    overrides: &sunrise_world::worldgen::overrides::WorldgenOverrides,
) -> std::result::Result<Option<LiveFeatures>, String> {
    let data =
        vanillagen::shared_data_from(&resources.join("worldgen"), overrides, registry, source)
            .map_err(|e| e.to_string())?;
    LiveFeatures::new(&data).map_err(|e| e.to_string())
}

/// What a bundle was built from. The registry and the source count as the instances they are:
/// another one may hold other blocks or files under the same names.
pub(in crate::game) struct BuiltFrom {
    resources: std::path::PathBuf,
    registry: &'static sunrise_world::registry::BlockRegistry,
    source: sunrise_assets::resource_source::ResourceSource,
    overrides: sunrise_world::worldgen::overrides::WorldgenOverrides,
}
impl BuiltFrom {
    fn matches(
        &self,
        resources: &std::path::Path,
        registry: &'static sunrise_world::registry::BlockRegistry,
        source: &sunrise_assets::resource_source::ResourceSource,
        overrides: &sunrise_world::worldgen::overrides::WorldgenOverrides,
    ) -> bool {
        self.resources == resources
            && std::ptr::eq(self.registry, registry)
            && self.source.same_generation(source)
            && self.overrides == *overrides
    }
}

/// The last bundle built, so a world opened with the same data packs (the
/// usual re-open) reuses it: what it was built from, and the features.
pub(in crate::game) type Built = (BuiltFrom, Arc<LiveFeatures>);
pub(in crate::game) static LAST_BUILT: std::sync::Mutex<Option<Built>> =
    std::sync::Mutex::new(None);

/// Let go of the last bundle built, for a preload no world used.
pub(in crate::game) fn forget_live_features() {
    *LAST_BUILT.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// The feature registry for a world with `overrides`: the cached one when the
/// last build had the same ones, else a fresh build (which is then cached).
pub fn live_features_for(
    resources: &std::path::Path,
    registry: &'static sunrise_world::registry::BlockRegistry,
    source: &sunrise_assets::resource_source::ResourceSource,
    overrides: &sunrise_world::worldgen::overrides::WorldgenOverrides,
) -> std::result::Result<Option<Arc<LiveFeatures>>, String> {
    let mut last = LAST_BUILT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((from, features)) = last.as_ref()
        && from.matches(resources, registry, source, overrides)
    {
        return Ok(Some(features.clone()));
    }
    let built = build_live_features(resources, registry, source, overrides)?.map(Arc::new);
    if let Some(features) = &built {
        let from = BuiltFrom {
            resources: resources.to_owned(),
            registry,
            source: source.clone(),
            overrides: overrides.clone(),
        };
        *last = Some((from, features.clone()));
    }
    Ok(built)
}

/// Install the registry for the world being opened, replacing the previous
/// world's. `overrides` are the world's: with the plain bundle only, a data
/// pack's configured feature (a mod sapling's tree) is unknown here and its
/// growth is dropped. Shared by world opening and fixture setup.
pub fn install_live_features(
    res: &super::Resources,
    pack: &super::PackResources,
    options: &super::Options,
    overrides: &sunrise_world::worldgen::overrides::WorldgenOverrides,
) {
    let started = std::time::Instant::now();
    let registry = pack.assets.registry;
    match live_features_for(&options.resources, registry, &pack.data_changes, overrides) {
        Ok(Some(features)) => {
            res.behaviours().set_live_features(features);
            log::info!("Sunrise: live features ready in {:?}", started.elapsed());
        }
        Ok(None) => {
            res.behaviours().clear_live_features();
            log::warn!("Sunrise: the worldgen bundle has no features; saplings will not grow")
        }
        Err(e) => {
            res.behaviours().clear_live_features();
            log::warn!("Sunrise: live features unavailable: {e}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sunrise_assets::resource_source::ResourceSource;
    use sunrise_world::registry::BlockRegistry;

    /// Another block registry or another generation of the mods' files needs its own bundle, though
    /// the folder and the packs are the same; a clone of the source is the same generation.
    #[test]
    fn a_bundle_is_reused_only_for_its_own_registry_and_source() {
        let registry = || -> &'static BlockRegistry {
            let facts = br#"{"defaults":{"minecraft:air":0},"states":[["a",true,false,"","minecraft:air"]]}"#;
            Box::leak(Box::new(
                BlockRegistry::from_facts_json(facts.as_slice()).unwrap(),
            ))
        };
        let (blocks, other_blocks) = (registry(), registry());
        let dir = std::path::Path::new("resources");
        let source = ResourceSource::directory("mods".into());
        let other_source = ResourceSource::directory("mods".into());
        let overrides = Default::default();
        let from = BuiltFrom {
            resources: dir.to_owned(),
            registry: blocks,
            source: source.clone(),
            overrides: Default::default(),
        };
        assert!(from.matches(dir, blocks, &source.clone(), &overrides));
        assert!(!from.matches(dir, other_blocks, &source, &overrides));
        assert!(!from.matches(dir, blocks, &other_source, &overrides));
    }
}
