//! Inputs for one placed-feature placement (`LevelRef::place_placed_feature`).
use crate::RandomSource;

/// Placement-argument random stream and biome-filter top feature for `PlacedFeature.placeWithBiomeCheck` (`FeaturePlacer` / `PlacementContext`).
// no wire: borrows the caller's random and a feature id for the call only.
#[non_exhaustive]
pub struct PlacedFeaturePlacement<'a> {
    /// Placement-argument RNG for modifiers and feature placement (`None`: `Level.random`); explicit world-RNG draws (e.g. pale moss carpet) still advance the world stream.
    pub random: Option<&'a mut dyn RandomSource>,
    /// Placed feature (`minecraft:oak_checked`) checked against the active generator's `BiomeGenerationSettings.hasFeature`; `None` refuses any reached `minecraft:biome` filter with [`PlaceFeatureRefusal::BiomeFilter`](crate::PlaceFeatureRefusal::BiomeFilter) even with a borrowed RNG.
    pub top_feature: Option<&'a str>,
}

impl<'a> PlacedFeaturePlacement<'a> {
    /// Build a placement with optional placement-argument `random` (`None`: live level random) and biome-filter `top_feature` (`None`: no top feature).
    pub fn new(random: Option<&'a mut dyn RandomSource>, top_feature: Option<&'a str>) -> Self {
        Self {
            random,
            top_feature,
        }
    }
}
