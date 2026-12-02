//! A configured mod feature's config: the entry its type's schema decodes, and the vanilla
//! values it holds (`IntProvider`, block states, rule tests), decoded once at load against the
//! features' own block bindings and retained with the definition.
//!
//! Nothing here runs at placement: a worker reads the decoded values through its
//! [`FeatureContext`] (`int_provider`, `rule_test`, `as_block_state`), which draws from the
//! caller's random and reads the caller's world.
use super::super::api_values::block_state::Index;
use super::super::native_datapack_values::DatapackVanillaValues;
use super::super::native_worldgen::WorkerResources;
use mod_api::__private::VanillaValueDecoder;
use mod_api::{
    BlockPredicateValue, BlockState, BlockStateProviderValue, DatapackEntry, DatapackField,
    HolderSetValue, IntProviderValue, RuleTestValue,
};
use sunrise_world::worldgen::block_feature::FeatureBlockBindings;
use sunrise_world::worldgen::rule_test::RuleTest;

/// One configured feature's decoded settings, retained by its loaded definition.
pub(super) struct FeatureConfig {
    entry: DatapackEntry,
    values: DatapackVanillaValues,
}

impl FeatureConfig {
    /// Decode `json` against `schema`. `blocks` are the feature catalog's own block bindings, the
    /// ones the game's features decode a state or a rule test with; without them a config that
    /// holds one is refused, naming the field.
    pub(super) fn decode<'a>(
        schema: &[DatapackField],
        json: &serde_json::Value,
        blocks: Option<&'a FeatureBlockBindings<'a>>,
    ) -> Result<Self, String> {
        let mut decoder = ConfigDecoder {
            blocks,
            index: blocks
                .and_then(|blocks| WorkerResources::get(blocks.registry()).ok())
                .map(|worker| &*worker.index),
            values: DatapackVanillaValues::for_feature_config(),
        };
        let entry = mod_api::__private::decode_feature_config(schema, json, &mut decoder)?;
        Ok(Self {
            entry,
            values: decoder.values,
        })
    }

    pub(super) fn entry(&self) -> &DatapackEntry {
        &self.entry
    }

    pub(super) fn values(&self) -> &DatapackVanillaValues {
        &self.values
    }
}

/// The decoder a feature config's vanilla values go through: the engine's own codecs, over the
/// feature catalog's bindings.
struct ConfigDecoder<'a> {
    blocks: Option<&'a FeatureBlockBindings<'a>>,
    index: Option<&'a Index>,
    values: DatapackVanillaValues,
}

impl VanillaValueDecoder for ConfigDecoder<'_> {
    fn decode_int_provider(
        &mut self,
        json: &str,
        min: i32,
        max: i32,
    ) -> Result<IntProviderValue, String> {
        self.values.push_int_provider(json, min, max)
    }

    fn decode_block_state(&mut self, json: &str) -> Result<BlockState, String> {
        let blocks = self
            .blocks
            .ok_or("a block state needs the configured feature's block bindings")?;
        let state = blocks
            .decode_block_state(json)
            .map_err(|error| error.to_string())?;
        self.index
            .ok_or("this registry has no mod block state index")?
            .to_api(state)
            .map_err(|error| error.to_string())
    }

    fn decode_rule_test(&mut self, json: &str) -> Result<RuleTestValue, String> {
        let blocks = self
            .blocks
            .ok_or("a rule test needs the configured feature's block bindings")?;
        let rule = RuleTest::from_json(json, blocks).map_err(|error| error.to_string())?;
        self.values.push_rule_test(rule)
    }

    fn decode_block_state_provider(&mut self, _: &str) -> Result<BlockStateProviderValue, String> {
        // Registration refuses it: a provider needs a level view at evaluation, which a
        // feature's context does not offer yet.
        Err("a feature config takes a block state, not a block state provider".into())
    }

    fn decode_block_predicate(&mut self, _: &str) -> Result<BlockPredicateValue, String> {
        // Registration refuses it: a predicate reads a level view a feature has no route to.
        Err("a feature config takes a rule test, not a block predicate".into())
    }

    fn decode_holder_set(&mut self, _: &str, _: &str) -> Result<HolderSetValue, String> {
        // Registration refuses it: a holder set is queried by block key through a `Host`.
        Err("a feature config takes a rule test, not a holder set".into())
    }

    fn decode_text_component(&mut self, _: &str) -> Result<mod_api::Text, String> {
        Err("a feature config has no component registries".into())
    }
}
