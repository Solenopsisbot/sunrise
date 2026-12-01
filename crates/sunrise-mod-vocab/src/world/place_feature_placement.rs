//! The inputs one placed-feature placement runs with (`LevelRef::place_placed_feature`).
use crate::RandomSource;

/// What a placed feature's placement draws from, and the placed feature its
/// `minecraft:biome` modifier checks (`PlacedFeature.place`'s `FeaturePlaceContext`).
// no wire: borrows the caller's random and a feature id for the call only.
#[non_exhaustive]
pub struct PlacedFeaturePlacement<'a> {
    /// The stream the placement modifiers and the feature draw from. `None` uses the level's live
    /// random (`Level.random`), as direct placement always has. With `Some`, every draw lands on
    /// the caller's stream and the level's own stream is not moved: a mod that places a feature
    /// where generation would, from a stream of its own, needs that to keep vanilla's draw order
    /// and to leave the level's random where the rest of the tick expects it.
    pub random: Option<&'a mut dyn RandomSource>,
    /// The placed feature (`minecraft:oak_checked`) a `minecraft:biome` modifier treats as the
    /// top feature: the modifier then allows a position when the biome there lists that feature in
    /// its generation settings, as vanilla's `BiomeFilter` does. `None` leaves direct placement's
    /// refusal ([`PlaceFeatureRefusal::BiomeFilter`](crate::PlaceFeatureRefusal::BiomeFilter)),
    /// which is what a call with no top feature gets: there is nothing to check membership of.
    pub top_feature: Option<&'a str>,
}

impl<'a> PlacedFeaturePlacement<'a> {
    /// A placement drawing from `random` (`None`: the level's live random) and naming
    /// `top_feature` for its biome filter (`None`: no top feature).
    pub fn new(random: Option<&'a mut dyn RandomSource>, top_feature: Option<&'a str>) -> Self {
        Self {
            random,
            top_feature,
        }
    }
}
