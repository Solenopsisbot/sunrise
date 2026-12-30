//! Native mod feature placement (`LevelRef::place_feature`, `LevelRef::place_placed_feature`), matching `PlaceCommand.placeFeature` without feedback.
use crate::game::ServerGame;
use mod_api::{LevelRef, PlaceFeatureRefusal, PlacedFeaturePlacement};

impl ServerGame<'_> {
    /// `Feature.place` of `feature` at `pos` in the level `level` names: the feature's own report of
    /// success. Blocks it set before reporting `false` are kept, as the command keeps them.
    /// It runs at once: refused with `Unsettled` while an open transaction holds state it could touch.
    pub(in crate::game) fn level_place_feature(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        level: LevelRef,
        feature: &str,
        pos: [i32; 3],
    ) -> Result<bool, PlaceFeatureRefusal> {
        self.place_feature_by_id(lp, level, feature, pos, None)
    }

    /// `PlacedFeature.placeWithBiomeCheck` of `placed_feature` at `pos` using `placement`'s random and top feature.
    pub(in crate::game) fn level_place_placed_feature(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        level: LevelRef,
        placed_feature: &str,
        pos: [i32; 3],
        placement: PlacedFeaturePlacement<'_>,
    ) -> Result<bool, PlaceFeatureRefusal> {
        self.place_feature_by_id(lp, level, placed_feature, pos, Some(placement))
    }

    /// Shared refusal checks and placement dispatch (`Some`: placed-feature registry; `None`: configured-feature registry).
    fn place_feature_by_id(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        level: LevelRef,
        feature: &str,
        pos: [i32; 3],
        placement: Option<PlacedFeaturePlacement<'_>>,
    ) -> Result<bool, PlaceFeatureRefusal> {
        self.in_handle_level(
            lp,
            level,
            PlaceFeatureRefusal::Client,
            PlaceFeatureRefusal::Stale,
            |game, lp| {
                if game.common.transactions.overlaps(lp.common.lv.dim()) {
                    return Err(PlaceFeatureRefusal::Unsettled);
                }
                game.while_suspended(lp, |game, lp| {
                    game.place_feature_now(lp, level, feature, pos, placement)
                })
            },
        )
    }

    fn place_feature_now(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        level: LevelRef,
        feature: &str,
        pos: [i32; 3],
        placement: Option<PlacedFeaturePlacement<'_>>,
    ) -> Result<bool, PlaceFeatureRefusal> {
        // `PlaceCommand.checkLoaded` over the feature's chunk and its ring, then the level's own
        // write gate at `pos` (height, a carrier fence).
        let (cx, cz) = (pos[0] >> 4, pos[2] >> 4);
        let ring_loaded = (cx - 1..=cx + 1)
            .all(|x| (cz - 1..=cz + 1).all(|z| lp.common.lv.world.chunks.contains_key(&(x, z))));
        if !ring_loaded || !self.native_level_write_allowed(lp, level, pos) {
            return Err(PlaceFeatureRefusal::NotLoaded);
        }
        // The live features the world installed as it opened, as `/place feature` reads them.
        let Some(features) = self.common.res.behaviours().live_features() else {
            return Err(PlaceFeatureRefusal::UnknownFeature);
        };
        let known = feature.contains(':')
            && if placement.is_some() {
                features.placed(feature).is_some()
            } else {
                features.configured(feature).is_some()
            };
        // A named top feature is a placed feature too: the biome filter checks membership of it.
        let top_known = placement.as_ref().is_none_or(|placement| {
            placement
                .top_feature
                .is_none_or(|top| top.contains(':') && features.placed(top).is_some())
        });
        if !known || !top_known {
            return Err(PlaceFeatureRefusal::UnknownFeature);
        }
        let at = sunrise_core::position::BlockPos::new(pos[0], pos[1], pos[2]);
        let answer = self
            .with_level(lp, |b, level, ticks| match placement {
                Some(placement) => b
                    .place_placed_feature(level, ticks, feature, at, placement)
                    .map(|result| result.map_err(|_| PlaceFeatureRefusal::BiomeFilter)),
                None => b.place_feature(level, ticks, feature, at).map(Ok),
            })
            .ok_or(PlaceFeatureRefusal::UnknownFeature)?;
        let _ = self.server_process_level_events(lp);
        answer
    }
}

use sunrise_gameplay_common::game::GameGameExt1 as _;

use sunrise_gameplay_common::game::transactions::TransactionsGameExt as _;
