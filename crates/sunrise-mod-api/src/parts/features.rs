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
                sunrise_core::version::VERSION_ID.into(),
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

    /// A reference hidden under a map key is still a reference: a feature config decodes the
    /// nested kinds (a map included) but resolves no reference, so registration refuses it.
    #[test]
    fn a_reference_below_a_nested_kind_is_refused_without_adding_the_feature() {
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
        assert!(registrar.refused[0].contains("holds a Reference"));
        assert!(registrar.feature_types.is_empty());
    }

    /// Explicit namespaces succeed. A placement modifier type registered twice or without a name
    /// is refused at startup, naming the mod.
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
            }
        }
        let errors = install_parts(
            &[ModEntry::new("test", Box::new(Invalid))],
            &crate::parts::tests::rule_schema(),
            |_| false,
        )
        .unwrap_err();
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors[0].contains("test registered placement modifier type test:below_sea twice"));
        assert!(errors[1].contains("invalid identifier \"test:\""));
    }

    /// Explicit namespaces succeed. Duplicates, malformed names and built-in
    /// provider type IDs refuse registration, naming the mod and kind.
    #[test]
    pub(crate) fn int_and_height_provider_types_validate_registration() {
        #[derive(Debug)]
        struct ConstInt(i32);
        impl mod_api::IntProvider for ConstInt {
            fn sample(&self, _: &mut dyn mod_api::RandomSource) -> i32 {
                self.0
            }
            fn bounds(&self) -> [i32; 2] {
                [self.0, self.0]
            }
        }
        struct ConstIntType;
        impl mod_api::IntProviderType for ConstIntType {
            fn decode(
                &self,
                _: &dyn mod_api::IntProviderDecodeContext,
                _: &sunrise_core::nbt::Tag,
            ) -> Result<std::sync::Arc<dyn mod_api::IntProvider>, mod_api::FeatureError>
            {
                Ok(std::sync::Arc::new(ConstInt(3)))
            }
        }
        #[derive(Debug)]
        struct ConstHeight(i32);
        impl mod_api::HeightProvider for ConstHeight {
            fn sample(
                &self,
                _: &mut dyn mod_api::RandomSource,
                _: mod_api::WorldGenerationContext,
            ) -> i32 {
                self.0
            }
        }
        struct ConstHeightType;
        impl mod_api::HeightProviderType for ConstHeightType {
            fn decode(
                &self,
                _: &dyn mod_api::HeightProviderDecodeContext,
                _: &sunrise_core::nbt::Tag,
            ) -> Result<std::sync::Arc<dyn mod_api::HeightProvider>, mod_api::FeatureError>
            {
                Ok(std::sync::Arc::new(ConstHeight(32)))
            }
        }

        struct Valid;
        #[mod_api::__subscriptions]
        impl Hooks for Valid {
            fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
                r.register_int_provider_type("configurable", ConstIntType);
                r.register_int_provider_type("other:configurable", ConstIntType);
                r.register_height_provider_type("band", ConstHeightType);
                r.register_height_provider_type("other:band", ConstHeightType);
            }
        }
        struct Invalid;
        #[mod_api::__subscriptions]
        impl Hooks for Invalid {
            fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
                r.register_int_provider_type("configurable", ConstIntType);
                r.register_int_provider_type("configurable", ConstIntType);
                r.register_int_provider_type("", ConstIntType);
                r.register_int_provider_type("minecraft:uniform", ConstIntType);
                r.register_height_provider_type("band", ConstHeightType);
                r.register_height_provider_type("band", ConstHeightType);
                r.register_height_provider_type("", ConstHeightType);
                r.register_height_provider_type("minecraft:trapezoid", ConstHeightType);
            }
        }

        let data = mod_vocab::__private::RegistrationData::new(
            [
                (
                    "minecraft:int_provider_type".into(),
                    vec!["minecraft:uniform".into()],
                ),
                (
                    "minecraft:height_provider_type".into(),
                    vec!["minecraft:trapezoid".into()],
                ),
            ]
            .into(),
            Default::default(),
            crate::InstanceDirectory::from_path(std::path::Path::new("unused")).unwrap(),
            crate::RuntimeEnvironment::new(
                crate::Dist::Client,
                sunrise_core::version::VERSION_ID.into(),
                "test".into(),
                false,
            ),
        );
        crate::load_state::with_test_registration_data(data, || {
            crate::parts::tests::install_parts_fixture(&[ModEntry::new("test", Box::new(Valid))])
                .unwrap();
            let int_types = crate::__private::int_provider_type_declarations();
            assert_eq!(
                int_types
                    .iter()
                    .map(|(id, owner, _)| (id.as_str(), *owner))
                    .collect::<Vec<_>>(),
                [
                    ("test:configurable", "test"),
                    ("other:configurable", "test")
                ]
            );
            let height_types = crate::__private::height_provider_type_declarations();
            assert_eq!(
                height_types
                    .iter()
                    .map(|(id, owner, _)| (id.as_str(), *owner))
                    .collect::<Vec<_>>(),
                [("test:band", "test"), ("other:band", "test")]
            );

            let errors = install_parts(
                &[ModEntry::new("test", Box::new(Invalid))],
                &crate::parts::tests::rule_schema(),
                |_| false,
            )
            .unwrap_err();
            assert_eq!(errors.len(), 6, "{errors:?}");
            assert!(
                errors[0].contains("test registered int provider type test:configurable twice")
            );
            assert!(errors[1].contains("invalid identifier \"test:\""));
            assert!(
                errors[2].contains("test registered built-in int provider type minecraft:uniform")
            );
            assert!(errors[3].contains("test registered height provider type test:band twice"));
            assert!(errors[4].contains("invalid identifier \"test:\""));
            assert!(
                errors[5]
                    .contains("test registered built-in height provider type minecraft:trapezoid")
            );
        });
    }
}

/// A configured feature's config decodes through the same schema machinery a datapack registry
/// entry does, so lists, maps, records, optionals, dispatch and the vanilla value kinds
/// (`IntProvider`, `BlockState`, `RuleTest`) all decode. Four kinds can't, because a feature runs
/// on a worldgen worker with no `Host` and no level view of its own: a
/// [`Reference`](crate::DatapackFieldKind::Reference) (a feature config is not a registry entry,
/// so nothing resolves one), a [`HolderSet`](crate::DatapackFieldKind::HolderSet) (queried by
/// block key through a `Host`), a
/// [`BlockStateProvider`](crate::DatapackFieldKind::BlockStateProvider) and a
/// [`BlockPredicate`](crate::DatapackFieldKind::BlockPredicate) (each evaluated against a level
/// view). All four are refused at any depth, where a field's own nesting could hide one, and the
/// refusal names the top-level field.
fn feature_config_refusal(field: &crate::DatapackField) -> Option<String> {
    let name = field.name.as_str();
    let (what, at_depth) = unsupported_config_kind(&field.kind)?;
    let holds = if at_depth { "holds a" } else { "is a" };
    Some(match what {
        UnsupportedConfigKind::Reference => format!(
            "config field {name:?} {holds} Reference, which feature configs don't resolve; use Identifier"
        ),
        UnsupportedConfigKind::HolderSet => format!(
            "config field {name:?} {holds} HolderSet, which needs a Host a feature doesn't have; test a block tag with FeatureContext::block_in_tag"
        ),
        UnsupportedConfigKind::BlockStateProvider => format!(
            "config field {name:?} {holds} BlockStateProvider, which needs a level view a feature has no route to; use BlockState"
        ),
        UnsupportedConfigKind::BlockPredicate => format!(
            "config field {name:?} {holds} BlockPredicate, which needs a level view a feature has no route to; use RuleTest"
        ),
    })
}

#[derive(Clone, Copy)]
enum UnsupportedConfigKind {
    Reference,
    HolderSet,
    BlockStateProvider,
    BlockPredicate,
}

/// The first kind in `kind` a feature config can't decode, and whether it sits below the
/// top-level field.
fn unsupported_config_kind(
    kind: &crate::DatapackFieldKind,
) -> Option<(UnsupportedConfigKind, bool)> {
    use crate::DatapackFieldKind;
    let below = |found: Option<(UnsupportedConfigKind, bool)>| found.map(|(what, _)| (what, true));
    match kind {
        DatapackFieldKind::Reference { .. } => Some((UnsupportedConfigKind::Reference, false)),
        DatapackFieldKind::HolderSet { .. } => Some((UnsupportedConfigKind::HolderSet, false)),
        DatapackFieldKind::BlockStateProvider => {
            Some((UnsupportedConfigKind::BlockStateProvider, false))
        }
        DatapackFieldKind::BlockPredicate => Some((UnsupportedConfigKind::BlockPredicate, false)),
        DatapackFieldKind::List { of, .. } | DatapackFieldKind::Optional { of } => {
            below(unsupported_config_kind(of))
        }
        DatapackFieldKind::Map { key, value } => {
            if matches!(key, crate::DatapackKeyKind::Reference { .. }) {
                Some((UnsupportedConfigKind::Reference, true))
            } else {
                below(unsupported_config_kind(value))
            }
        }
        DatapackFieldKind::Record { fields } => below(
            fields
                .iter()
                .find_map(|field| unsupported_config_kind(&field.kind)),
        ),
        DatapackFieldKind::Dispatch { variants, .. } => {
            below(variants.iter().find_map(|variant| {
                variant
                    .fields
                    .iter()
                    .find_map(|field| unsupported_config_kind(&field.kind))
            }))
        }
        _ => None,
    }
}


const VANILLA_INT_PROVIDER_TYPES: &[&str] = &[
    "minecraft:biased_to_bottom",
    "minecraft:clamped",
    "minecraft:clamped_normal",
    "minecraft:constant",
    "minecraft:trapezoid",
    "minecraft:uniform",
    "minecraft:very_biased_to_bottom",
    "minecraft:weighted_list",
];

const VANILLA_HEIGHT_PROVIDER_TYPES: &[&str] = &[
    "minecraft:biased_to_bottom",
    "minecraft:constant",
    "minecraft:trapezoid",
    "minecraft:uniform",
    "minecraft:very_biased_to_bottom",
    "minecraft:weighted_list",
];
/// A configured feature's config decodes through the same schema machinery a datapack registry
/// entry does, so lists, maps, records, optionals, dispatch and the vanilla value kinds
/// (`IntProvider`, `BlockState`, `RuleTest`) all decode. Four kinds can't, because a feature runs
/// on a worldgen worker with no `Host` and no level view of its own: a
/// [`Reference`](crate::DatapackFieldKind::Reference) (a feature config is not a registry entry,
/// so nothing resolves one), a [`HolderSet`](crate::DatapackFieldKind::HolderSet) (queried by
/// block key through a `Host`), a
/// [`BlockStateProvider`](crate::DatapackFieldKind::BlockStateProvider) and a
/// [`BlockPredicate`](crate::DatapackFieldKind::BlockPredicate) (each evaluated against a level
/// view). All four are refused at any depth, where a field's own nesting could hide one, and the
/// refusal names the top-level field.
fn feature_config_refusal(field: &crate::DatapackField) -> Option<String> {
    let name = field.name.as_str();
    let (what, at_depth) = unsupported_config_kind(&field.kind)?;
    let holds = if at_depth { "holds a" } else { "is a" };
    Some(match what {
        UnsupportedConfigKind::Reference => format!(
            "config field {name:?} {holds} Reference, which feature configs don't resolve; use Identifier"
        ),
        UnsupportedConfigKind::HolderSet => format!(
            "config field {name:?} {holds} HolderSet, which needs a Host a feature doesn't have; test a block tag with FeatureContext::block_in_tag"
        ),
        UnsupportedConfigKind::BlockStateProvider => format!(
            "config field {name:?} {holds} BlockStateProvider, which needs a level view a feature has no route to; use BlockState"
        ),
        UnsupportedConfigKind::BlockPredicate => format!(
            "config field {name:?} {holds} BlockPredicate, which needs a level view a feature has no route to; use RuleTest"
        ),
    })
}

#[derive(Clone, Copy)]
enum UnsupportedConfigKind {
    Reference,
    HolderSet,
    BlockStateProvider,
    BlockPredicate,
}

/// The first kind in `kind` a feature config can't decode, and whether it sits below the
/// top-level field.
fn unsupported_config_kind(
    kind: &crate::DatapackFieldKind,
) -> Option<(UnsupportedConfigKind, bool)> {
    use crate::DatapackFieldKind;
    let below = |found: Option<(UnsupportedConfigKind, bool)>| found.map(|(what, _)| (what, true));
    match kind {
        DatapackFieldKind::Reference { .. } => Some((UnsupportedConfigKind::Reference, false)),
        DatapackFieldKind::HolderSet { .. } => Some((UnsupportedConfigKind::HolderSet, false)),
        DatapackFieldKind::BlockStateProvider => {
            Some((UnsupportedConfigKind::BlockStateProvider, false))
        }
        DatapackFieldKind::BlockPredicate => Some((UnsupportedConfigKind::BlockPredicate, false)),
        DatapackFieldKind::List { of, .. } | DatapackFieldKind::Optional { of } => {
            below(unsupported_config_kind(of))
        }
        DatapackFieldKind::Map { key, value } => {
            if matches!(key, crate::DatapackKeyKind::Reference { .. }) {
                Some((UnsupportedConfigKind::Reference, true))
            } else {
                below(unsupported_config_kind(value))
            }
        }
        DatapackFieldKind::Record { fields } => below(
            fields
                .iter()
                .find_map(|field| unsupported_config_kind(&field.kind)),
        ),
        DatapackFieldKind::Dispatch { variants, .. } => {
            below(variants.iter().find_map(|variant| {
                variant
                    .fields
                    .iter()
                    .find_map(|field| unsupported_config_kind(&field.kind))
            }))
        }
        _ => None,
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
        } else if let Some(refusal) = config.iter().find_map(feature_config_refusal) {
            Some(refuse(refusal))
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
        self.placement_modifier_types
            .push(PlacementModifierTypeInfo { id: id.into(), ty });
    }
    fn add_int_provider_type(&mut self, name: &str, ty: Arc<dyn crate::IntProviderType>) {
        let id = match self.declaration_id(name) {
            Ok(id) => id,
            Err(reason) => {
                self.refused.push(reason);
                return;
            }
        };
        if self.int_provider_types.iter().any(|t| *t.id == *id) {
            self.refused.push(format!(
                "{} registered int provider type {id} twice",
                self.mod_id
            ));
            return;
        }
        if VANILLA_INT_PROVIDER_TYPES.contains(&id.as_str())
            || self.has_builtin_entry("minecraft:int_provider_type", &id)
        {
            self.refused.push(format!(
                "{} registered built-in int provider type {id}",
                self.mod_id
            ));
            return;
        }
        self.int_provider_types.push(IntProviderTypeInfo {
            id: id.into(),
            mod_id: self.mod_id,
            ty,
        });
    }
    fn add_height_provider_type(&mut self, name: &str, ty: Arc<dyn crate::HeightProviderType>) {
        let id = match self.declaration_id(name) {
            Ok(id) => id,
            Err(reason) => {
                self.refused.push(reason);
                return;
            }
        };
        if self.height_provider_types.iter().any(|t| *t.id == *id) {
            self.refused.push(format!(
                "{} registered height provider type {id} twice",
                self.mod_id
            ));
            return;
        }
        if VANILLA_HEIGHT_PROVIDER_TYPES.contains(&id.as_str())
            || self.has_builtin_entry("minecraft:height_provider_type", &id)
        {
            self.refused.push(format!(
                "{} registered built-in height provider type {id}",
                self.mod_id
            ));
            return;
        }
        self.height_provider_types.push(HeightProviderTypeInfo {
            id: id.into(),
            mod_id: self.mod_id,
            ty,
        });
    }
}
