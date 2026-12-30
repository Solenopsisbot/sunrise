//! Concrete authoring extracted verbatim from the vocabulary layer.
use super::*;

/// Fixtures that tests of other crates use to install Parts.
#[cfg(any(test, feature = "testing"))]
pub mod tests {
    #[cfg(test)]
    use super::*;
    #[cfg(test)]
    use crate::*;

    #[cfg(test)]
    struct Tree;

    #[cfg(test)]
    impl mod_api::FeatureType for Tree {
        fn place(
            &self,
            _: &mut dyn mod_api::FeatureContext,
            _: [i32; 3],
        ) -> Result<bool, mod_api::FeatureError> {
            Ok(false)
        }
    }

    /// Explicit namespaces succeed. Duplicates, malformed names, built-in keys and invalid
    /// schemas refuse registration, naming the mod.
    #[test]
    pub(crate) fn invalid_feature_types_refuse_registration() {
        use mod_api::{DatapackField, DatapackFieldKind, DatapackValue};
        let height = || {
            vec![DatapackField::with_default(
                "height",
                DatapackFieldKind::Int { min: 1, max: 32 },
                DatapackValue::Int(4),
            )]
        };
        struct Valid(Vec<DatapackField>);
        #[mod_api::__subscriptions]
        impl Hooks for Valid {
            fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
                r.register_feature_type("tree", self.0.clone(), Tree);
                r.register_feature_type("other:tree", vec![], Tree);
                r.register_feature_type("minecraft:custom_tree", vec![], Tree);
            }
        }
        struct Invalid(Vec<DatapackField>);
        #[mod_api::__subscriptions]
        impl Hooks for Invalid {
            fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
                r.register_feature_type("tree", self.0.clone(), Tree);
                r.register_feature_type("tree", self.0.clone(), Tree);
                r.register_feature_type("", vec![], Tree);
                r.register_feature_type("minecraft:tree", vec![], Tree);
                let twice = [self.0.clone(), self.0.clone()].concat();
                r.register_feature_type("doubled", twice, Tree);
                r.register_feature_type(
                    "linked",
                    vec![DatapackField::required(
                        "next",
                        DatapackFieldKind::Reference {
                            registry: "test:spell".into(),
                        },
                    )],
                    Tree,
                );
            }
        }
        let data = mod_vocab::__private::RegistrationData::new(
            [(
                "minecraft:worldgen/feature_type".into(),
                vec!["minecraft:tree".into()],
            )]
            .into(),
            Default::default(),
            crate::InstanceDirectory::from_path(std::path::Path::new("unused")).unwrap(),
            crate::RuntimeEnvironment::new(
                crate::Dist::Client,
                "26.3".into(),
                "test".into(),
                false,
            ),
        );
        crate::load_state::with_test_registration_data(data, || {
            crate::parts::tests::install_parts_fixture(&[ModEntry::new(
                "test",
                Box::new(Valid(height())),
            )])
            .unwrap();
            let types = crate::__private::feature_type_declarations();
            assert_eq!(
                types
                    .iter()
                    .map(|(id, owner, schema, _)| (id.as_str(), *owner, schema.len()))
                    .collect::<Vec<_>>(),
                [
                    ("test:tree", "test", 1),
                    ("other:tree", "test", 0),
                    ("minecraft:custom_tree", "test", 0)
                ]
            );

            let errors = install_parts(
                &[ModEntry::new("test", Box::new(Invalid(height())))],
                &crate::parts::tests::rule_schema(),
                |_| false,
            )
            .unwrap_err();
            assert_eq!(errors.len(), 5, "{errors:?}");
            assert!(errors[0].contains("test registered feature type test:tree twice"));
            assert!(errors[1].contains("invalid identifier \"test:\""));
            assert!(errors[2].contains("test registered built-in feature type minecraft:tree"));
            assert!(errors[3].contains("test:doubled: invalid config schema: InvalidFieldName"));
            assert!(errors[4].contains("test:linked: config field \"next\" is a Reference"));
        });
    }

    #[test]
    fn a_nested_config_is_refused_without_adding_the_feature() {
        use mod_api::{DatapackField, DatapackFieldKind, DatapackKeyKind};
        let mut registrar = PartRegistrar::new("test");
        registrar.add_feature_type(
            "nested",
            vec![DatapackField::required(
                "by_spell",
                DatapackFieldKind::Map {
                    key: DatapackKeyKind::Reference {
                        registry: "test:spell".into(),
                    },
                    value: Box::new(DatapackFieldKind::Bool),
                },
            )],
            Arc::new(Tree),
        );
        assert_eq!(registrar.refused.len(), 1);
        assert!(registrar.feature_types.is_empty());
    }

    /// Explicit namespaces succeed. A placement modifier type registered twice, without a name,
    /// or in the `minecraft:` namespace is refused at startup, naming the mod.
    #[test]
    pub(crate) fn duplicate_and_invalid_placement_modifier_types_refuse_registration() {
        #[derive(Debug)]
        struct Pass;
        impl mod_api::PlacementModifier for Pass {
            fn modify(
                &self,
                _: &mut dyn mod_api::PlacementModifierContext,
                _: &mut dyn mod_api::RandomSource,
                origin: [i32; 3],
                output: &mut dyn FnMut([i32; 3]) -> Result<(), mod_api::FeatureError>,
            ) -> Result<(), mod_api::FeatureError> {
                output(origin)
            }
        }
        struct BelowSea;
        impl mod_api::PlacementModifierType for BelowSea {
            fn decode(
                &self,
                _: &dyn mod_api::PlacementModifierDecodeContext,
                _: &sunrise_core::nbt::Tag,
            ) -> Result<std::sync::Arc<dyn mod_api::PlacementModifier>, mod_api::FeatureError>
            {
                Ok(std::sync::Arc::new(Pass))
            }
        }
        struct Valid;
        #[mod_api::__subscriptions]
        impl Hooks for Valid {
            fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
                r.register_placement_modifier_type("below_sea", BelowSea);
                r.register_placement_modifier_type("other:below_sea", BelowSea);
            }
        }
        let data = mod_vocab::__private::RegistrationData::new(
            [(
                "minecraft:worldgen/placement_modifier_type".into(),
                vec!["minecraft:count".into()],
            )]
            .into(),
            Default::default(),
            crate::InstanceDirectory::from_path(std::path::Path::new("unused")).unwrap(),
            crate::RuntimeEnvironment::new(
                crate::Dist::Client,
                "26.3".into(),
                "test".into(),
                false,
            ),
        );
        crate::load_state::with_test_registration_data(data, || {
            crate::parts::tests::install_parts_fixture(&[ModEntry::new("test", Box::new(Valid))])
                .unwrap();
            let types = crate::__private::placement_modifier_type_declarations();
            assert_eq!(
                types.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
                ["test:below_sea", "other:below_sea"]
            );

            struct Invalid;
            #[mod_api::__subscriptions]
            impl Hooks for Invalid {
                fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
                    r.register_placement_modifier_type("below_sea", BelowSea);
                    r.register_placement_modifier_type("below_sea", BelowSea);
                    r.register_placement_modifier_type("", BelowSea);
                    r.register_placement_modifier_type("minecraft:count", BelowSea);
                    r.register_placement_modifier_type("minecraft:custom_below_sea", BelowSea);
                }
            }
            let errors = install_parts(
                &[ModEntry::new("test", Box::new(Invalid))],
                &crate::parts::tests::rule_schema(),
                |_| false,
            )
            .unwrap_err();
            assert_eq!(errors.len(), 4, "{errors:?}");
            assert!(
                errors[0].contains("test registered placement modifier type test:below_sea twice")
            );
            assert!(errors[1].contains("invalid identifier \"test:\""));
            assert!(
                errors[2]
                    .contains("test registered built-in placement modifier type minecraft:count")
            );
            // Not only vanilla's own types: the whole namespace is refused.
            assert!(errors[3].contains(
                "test registered built-in placement modifier type minecraft:custom_below_sea"
            ));
        });
    }

    /// Explicit namespaces succeed. Duplicates, malformed names and built-in
    /// `minecraft:` provider types refuse registration, naming the mod.
    #[test]
    pub(crate) fn invalid_block_state_provider_types_refuse_registration() {
        #[derive(Debug)]
        struct Stone;
        impl mod_api::BlockStateProvider for Stone {
            fn get_state(
                &self,
                context: &mut dyn mod_api::BlockStateProviderContext,
                _: &mut dyn mod_api::RandomSource,
                _: [i32; 3],
            ) -> Result<Option<mod_api::BlockState>, mod_api::FeatureError> {
                let Some(block) = context.metadata().key("minecraft:stone") else {
                    return Ok(None);
                };
                Ok(Some(context.state(block)))
            }
        }
        struct Altitude;
        impl mod_api::BlockStateProviderType for Altitude {
            fn decode(
                &self,
                _: &dyn mod_api::BlockStateProviderDecodeContext,
                _: &sunrise_core::nbt::Tag,
            ) -> Result<std::sync::Arc<dyn mod_api::BlockStateProvider>, mod_api::FeatureError>
            {
                Ok(std::sync::Arc::new(Stone))
            }
        }
        struct Valid;
        #[mod_api::__subscriptions]
        impl Hooks for Valid {
            fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
                r.register_block_state_provider_type("altitude", Altitude);
                r.register_block_state_provider_type("other:altitude", Altitude);
            }
        }
        crate::parts::tests::install_parts_fixture(&[ModEntry::new("test", Box::new(Valid))])
            .unwrap();
        let types = crate::__private::block_state_provider_type_declarations();
        assert_eq!(
            types
                .iter()
                .map(|(id, mod_id, _)| (id.as_str(), *mod_id))
                .collect::<Vec<_>>(),
            [("test:altitude", "test"), ("other:altitude", "test")]
        );

        struct Invalid;
        #[mod_api::__subscriptions]
        impl Hooks for Invalid {
            fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
                r.register_block_state_provider_type("altitude", Altitude);
                r.register_block_state_provider_type("altitude", Altitude);
                r.register_block_state_provider_type("", Altitude);
                r.register_block_state_provider_type("minecraft:simple", Altitude);
            }
        }
        let errors = install_parts(
            &[ModEntry::new("test", Box::new(Invalid))],
            &crate::parts::tests::rule_schema(),
            |_| false,
        )
        .unwrap_err();
        assert_eq!(errors.len(), 3, "{errors:?}");
        assert!(
            errors[0].contains("test registered block state provider type test:altitude twice")
        );
        assert!(errors[1].contains("invalid identifier \"test:\""));
        assert!(
            errors[2]
                .contains("test registered built-in block state provider type minecraft:simple")
        );
    }

    #[cfg(test)]
    fn resolve_provider_blocks() {
        crate::parts::tests::install_parts_fixture(&[]).unwrap();
        mod_vocab::__private::resolve_block_keys(
            ["minecraft:stone", "minecraft:dirt", "minecraft:air"],
            |_| {
                let properties = std::collections::BTreeMap::new();
                sunrise_mod_runtime::block_definitions::BlockDefinition::new(&[&properties], 0)
                    .map_err(|error| format!("{error:?}"))
            },
        )
        .unwrap();
    }

    #[cfg(test)]
    struct DecodeMeta;
    #[cfg(test)]
    impl mod_api::BlockStateProviderDecodeContext for DecodeMeta {
        fn metadata(&self) -> &dyn mod_api::BlockMetadata {
            crate::__private::block_definitions().unwrap()
        }
        fn state(&self, block: mod_api::BlockKey) -> mod_api::BlockState {
            mod_api::BlockState::of(self.metadata(), block, &[]).unwrap()
        }
        fn state_with(
            &self,
            block: mod_api::BlockKey,
            properties: &[(&str, &str)],
        ) -> mod_api::BlockState {
            let metadata = self.metadata();
            let mut state = self.state(block);
            for &(key, value) in properties {
                if let Ok(next) = state.with(metadata, key, value) {
                    state = next;
                }
            }
            state
        }
        fn block(&self, id: &str) -> Option<mod_api::BlockKey> {
            self.metadata().key(id)
        }
        fn provider(
            &self,
            _: &sunrise_core::nbt::Tag,
        ) -> Result<mod_api::BlockStateProviderRef, mod_api::FeatureError> {
            Err(mod_api::FeatureError::new(std::io::Error::other(
                "nested provider decode is not used in this test",
            )))
        }
    }

    #[cfg(test)]
    struct EvalAt {
        y: i32,
    }
    #[cfg(test)]
    impl mod_api::BlockStateProviderContext for EvalAt {
        fn metadata(&self) -> &dyn mod_api::BlockMetadata {
            crate::__private::block_definitions().unwrap()
        }
        fn state(&self, block: mod_api::BlockKey) -> mod_api::BlockState {
            mod_api::BlockState::of(self.metadata(), block, &[]).unwrap()
        }
        fn state_with(
            &self,
            block: mod_api::BlockKey,
            properties: &[(&str, &str)],
        ) -> mod_api::BlockState {
            mod_api::BlockStateProviderDecodeContext::state_with(&DecodeMeta, block, properties)
        }
        fn is_air(&self, state: mod_api::BlockState) -> bool {
            self.metadata().name(state.block()).ok() == Some("minecraft:air")
        }
        fn world_seed(&mut self) -> Option<i64> {
            Some(1)
        }
        fn min_y(&mut self) -> Option<i32> {
            Some(-64)
        }
        fn max_y(&mut self) -> Option<i32> {
            Some(319)
        }
        fn sea_level(&mut self) -> Option<i32> {
            Some(63)
        }
        fn block(&mut self, _: [i32; 3]) -> Option<mod_api::BlockState> {
            None
        }
        fn block_in_tag(&mut self, _: [i32; 3], _: &str) -> Option<bool> {
            None
        }
        fn height(&mut self, _: mod_api::HeightmapType, _: i32, _: i32) -> Option<i32> {
            Some(self.y)
        }
        fn biome(&mut self, _: [i32; 3]) -> Option<mod_api::BiomeKey> {
            None
        }
        fn apply_provider(
            &mut self,
            _: &mod_api::BlockStateProviderRef,
            _: &mut dyn mod_api::RandomSource,
            _: [i32; 3],
        ) -> Result<Option<mod_api::BlockState>, mod_api::FeatureError> {
            Ok(None)
        }
    }

    #[cfg(test)]
    fn tag_string(tag: &sunrise_core::nbt::Tag) -> Option<String> {
        match tag {
            sunrise_core::nbt::Tag::String(value) => value.to_string().ok(),
            _ => None,
        }
    }

    /// Altitude provider: threshold plus two states; same pos and seed twice
    /// gives the same state; an undeclared block refuses at decode.
    #[test]
    fn altitude_provider_decodes_evaluates_and_refuses_undeclared_blocks() {
        resolve_provider_blocks();
        #[derive(Debug)]
        struct AltitudeProvider {
            threshold: i32,
            above: mod_api::BlockState,
            below: mod_api::BlockState,
        }
        impl mod_api::BlockStateProvider for AltitudeProvider {
            fn get_state(
                &self,
                _: &mut dyn mod_api::BlockStateProviderContext,
                _: &mut dyn mod_api::RandomSource,
                pos: [i32; 3],
            ) -> Result<Option<mod_api::BlockState>, mod_api::FeatureError> {
                Ok(Some(if pos[1] >= self.threshold {
                    self.above
                } else {
                    self.below
                }))
            }
        }
        struct Altitude;
        impl mod_api::BlockStateProviderType for Altitude {
            fn decode(
                &self,
                context: &dyn mod_api::BlockStateProviderDecodeContext,
                config: &sunrise_core::nbt::Tag,
            ) -> Result<std::sync::Arc<dyn mod_api::BlockStateProvider>, mod_api::FeatureError>
            {
                let refuse = |path: &str, detail: &str| {
                    mod_api::FeatureError::new(std::io::Error::other(format!(
                        "block state provider type test:altitude: {path}: {detail}"
                    )))
                };
                let threshold = config
                    .get("threshold")
                    .and_then(sunrise_core::nbt::numeric_int)
                    .ok_or_else(|| refuse("threshold", "missing integer"))?;
                let above_id = config
                    .get("above")
                    .and_then(tag_string)
                    .ok_or_else(|| refuse("above", "missing block"))?;
                let below_id = config
                    .get("below")
                    .and_then(tag_string)
                    .ok_or_else(|| refuse("below", "missing block"))?;
                let above = context
                    .block(&above_id)
                    .ok_or_else(|| refuse("above", &format!("undeclared block {above_id}")))?;
                let below = context
                    .block(&below_id)
                    .ok_or_else(|| refuse("below", &format!("undeclared block {below_id}")))?;
                Ok(std::sync::Arc::new(AltitudeProvider {
                    threshold,
                    above: context.state(above),
                    below: context.state(below),
                }))
            }
        }
        let config = sunrise_core::nbt::Tag::compound([
            (
                "type",
                sunrise_core::nbt::Tag::String("test:altitude".into()),
            ),
            ("threshold", sunrise_core::nbt::Tag::Int(64)),
            (
                "above",
                sunrise_core::nbt::Tag::String("minecraft:stone".into()),
            ),
            (
                "below",
                sunrise_core::nbt::Tag::String("minecraft:dirt".into()),
            ),
        ]);
        let decoded = Altitude.decode(&DecodeMeta, &config).unwrap();
        let mut random = mod_api::LegacyRandomSource::new(7);
        let mut high = EvalAt { y: 80 };
        let mut low = EvalAt { y: 10 };
        let above = decoded
            .get_state(&mut high, &mut random, [0, 80, 0])
            .unwrap();
        let below = decoded
            .get_state(&mut low, &mut random, [0, 10, 0])
            .unwrap();
        assert_eq!(
            above.map(|state| DecodeMeta
                .metadata()
                .name(state.block())
                .unwrap()
                .to_owned()),
            Some("minecraft:stone".into())
        );
        assert_eq!(
            below.map(|state| DecodeMeta
                .metadata()
                .name(state.block())
                .unwrap()
                .to_owned()),
            Some("minecraft:dirt".into())
        );
        let mut random_a = mod_api::LegacyRandomSource::new(7);
        let mut random_b = mod_api::LegacyRandomSource::new(7);
        let first = decoded
            .get_state(&mut high, &mut random_a, [3, 80, 4])
            .unwrap();
        let second = decoded
            .get_state(&mut high, &mut random_b, [3, 80, 4])
            .unwrap();
        assert_eq!(first, second);

        let bad = sunrise_core::nbt::Tag::compound([
            (
                "type",
                sunrise_core::nbt::Tag::String("test:altitude".into()),
            ),
            ("threshold", sunrise_core::nbt::Tag::Int(64)),
            (
                "above",
                sunrise_core::nbt::Tag::String("minecraft:not_a_block".into()),
            ),
            (
                "below",
                sunrise_core::nbt::Tag::String("minecraft:dirt".into()),
            ),
        ]);
        let error = Altitude.decode(&DecodeMeta, &bad).unwrap_err();
        let message = error.to_string();
        assert!(
            message.contains("test:altitude") && message.contains("above"),
            "{message}"
        );
        assert!(message.contains("minecraft:not_a_block"), "{message}");
    }
}

impl FeaturesRegistrar for PartRegistrar {
    fn add_feature_type(
        &mut self,
        name: &str,
        mut config: Vec<crate::DatapackField>,
        ty: Arc<dyn crate::FeatureType>,
    ) {
        let id = match self.declaration_id(name) {
            Ok(id) => id,
            Err(reason) => {
                self.refused.push(reason);
                return;
            }
        };
        let refuse =
            |reason: String| format!("{} registered feature type {id}: {reason}", self.mod_id);
        let refusal = if self.feature_types.iter().any(|t| *t.id == *id) {
            Some(format!(
                "{} registered feature type {id} twice",
                self.mod_id
            ))
        } else if self.has_builtin_entry("minecraft:worldgen/feature_type", &id) {
            Some(format!(
                "{} registered built-in feature type {id}",
                self.mod_id
            ))
        } else if let Some(field) = config
            .iter()
            .find(|field| matches!(field.kind, crate::DatapackFieldKind::Reference { .. }))
        {
            Some(refuse(format!(
                "config field {:?} is a Reference, which feature configs don't resolve; use Identifier",
                field.name
            )))
        } else if let Some(field) = config.iter().find(|field| {
            matches!(
                field.kind,
                crate::DatapackFieldKind::List { .. }
                    | crate::DatapackFieldKind::Map { .. }
                    | crate::DatapackFieldKind::Record { .. }
                    | crate::DatapackFieldKind::Optional { .. }
                    | crate::DatapackFieldKind::Dispatch { .. }
                    | crate::DatapackFieldKind::IntProvider { .. }
                    | crate::DatapackFieldKind::BlockStateProvider
                    | crate::DatapackFieldKind::BlockPredicate
                    | crate::DatapackFieldKind::HolderSet { .. }
                    | crate::DatapackFieldKind::TextComponent
            )
        }) {
            // A feature config is a flat record of scalars: nested kinds (and the references
            // they could hide, a reference map key's included) are a datapack registry's.
            Some(refuse(format!(
                "config field {:?} is nested, and a feature config is a flat record of scalars",
                field.name
            )))
        } else {
            mod_vocab::__private::parts_installation::normalize_datapack_defaults(&mut config)
                .and_then(|()| {
                    mod_vocab::__private::parts_installation::validate_datapack_schema(&config)
                })
                .err()
                .map(|error| refuse(format!("invalid config schema: {error:?}")))
        };
        if let Some(refusal) = refusal {
            self.refused.push(refusal);
            return;
        }
        self.feature_types.push(FeatureTypeInfo {
            id: id.into(),
            mod_id: self.mod_id,
            config,
            ty,
        });
    }
    fn add_placement_modifier_type(
        &mut self,
        name: &str,
        ty: Arc<dyn crate::PlacementModifierType>,
    ) {
        let id = match self.declaration_id(name) {
            Ok(id) => id,
            Err(reason) => {
                self.refused.push(reason);
                return;
            }
        };
        if self.placement_modifier_types.iter().any(|t| *t.id == *id) {
            self.refused.push(format!(
                "{} registered placement modifier type {id} twice",
                self.mod_id
            ));
            return;
        }
        if id.starts_with("minecraft:") {
            self.refused.push(format!(
                "{} registered built-in placement modifier type {id}",
                self.mod_id
            ));
            return;
        }
        self.placement_modifier_types
            .push(PlacementModifierTypeInfo { id: id.into(), ty });
    }
    fn add_block_state_provider_type(
        &mut self,
        name: &str,
        ty: Arc<dyn crate::BlockStateProviderType>,
    ) {
        let id = match self.declaration_id(name) {
            Ok(id) => id,
            Err(reason) => {
                self.refused.push(reason);
                return;
            }
        };
        if self.block_state_provider_types.iter().any(|t| *t.id == *id) {
            self.refused.push(format!(
                "{} registered block state provider type {id} twice",
                self.mod_id
            ));
            return;
        }
        // Vanilla's provider-type registry is not in the startup snapshot:
        // `minecraft:worldgen/block_state_provider` holds provider entries, not
        // types. Any `minecraft:` id is therefore a built-in type.
        if id.starts_with("minecraft:") {
            self.refused.push(format!(
                "{} registered built-in block state provider type {id}",
                self.mod_id
            ));
            return;
        }
        self.block_state_provider_types
            .push(BlockStateProviderTypeInfo {
                id: id.into(),
                mod_id: self.mod_id,
                ty,
            });
    }
}
