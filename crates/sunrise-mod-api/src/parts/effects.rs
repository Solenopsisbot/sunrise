//! Concrete authoring extracted verbatim from the vocabulary layer.
use super::*;
#[cfg(test)]
#[path = "effects/part_tests.rs"]
mod part_tests;

/// Fixtures that tests of other crates use to install Parts.
#[cfg(any(test, feature = "testing"))]
pub mod tests {
    #[cfg(test)]
    use super::*;
    #[cfg(test)]
    use crate::*;

    #[test]
    pub(crate) fn registry_keys_resolve_effects_declared_later_and_generated_name_reads() {
        struct Keys(Arc<std::sync::Mutex<Vec<EffectKey>>>);
        #[mod_api::__subscriptions]
        impl Hooks for Keys {
            fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
                let speed = r.effect_key("speed");
                let later = r.effect_key("key_test:later");
                assert_eq!(
                    mod_vocab::__private::parts_installation::validate_effect_key(
                        mod_vocab::__private::parts_installation::effect_key_slot(speed)
                    ),
                    Ok(speed)
                );
                assert_eq!(
                    mod_vocab::__private::parts_installation::validate_effect_key(
                        mod_vocab::__private::parts_installation::effect_key_slot(later)
                    ),
                    Ok(later)
                );
                assert!(
                    mod_vocab::__private::parts_installation::validate_effect_key(
                        mod_vocab::__private::parts_installation::effect_key_slot(later) + 1
                    )
                    .is_err()
                );
                self.0.lock().unwrap().extend([speed, later]);
                assert_eq!(speed, r.effect_key("minecraft:speed"));
            }
        }
        let requested = Arc::new(std::sync::Mutex::new(Vec::new()));
        install_parts(
            &[
                ModEntry::new("first", Box::new(Keys(requested.clone()))),
                ModEntry::new("second", Box::new(Keys(requested.clone()))),
            ],
            &crate::parts::tests::rule_schema(),
            |_| false,
        )
        .unwrap();
        let speed_key = requested.lock().unwrap()[0];
        assert_eq!(
            mod_vocab::__private::parts_installation::validate_effect_key(
                mod_vocab::__private::parts_installation::effect_key_slot(speed_key)
            ),
            Ok(speed_key)
        );
        assert!(mod_vocab::__private::parts_installation::validate_effect_key(2).is_err());
        assert!(
            mod_vocab::__private::parts_installation::effect_id(speed_key).is_none(),
            "startup has no resolved effects"
        );
        // Independent engine-index fixture: requested slots must not be confused
        // with the loaded registry indices, and unrequested effects are completed.
        let effects = [
            ("minecraft:speed", 2),
            ("key_test:later", 0),
            ("minecraft:poison", 1),
        ];
        mod_vocab::__private::resolve_effects(
            effects.iter().map(|(id, _)| *id),
            |id| {
                effects
                    .iter()
                    .find(|(name, _)| *name == id)
                    .map(|(_, index)| *index)
            },
            |_| true,
        )
        .unwrap();
        let keys = requested.lock().unwrap();
        assert_eq!(keys[0], keys[2]);
        assert_eq!(keys[1], keys[3]);
        assert_eq!(
            mod_vocab::__private::parts_installation::effect_id(keys[0]),
            Some("minecraft:speed")
        );
        assert_eq!(
            mod_vocab::__private::parts_installation::effect_id(keys[1]),
            Some("key_test:later")
        );
        assert_eq!(mod_vocab::__private::effect_key_by_index(0), Some(keys[1]));
        assert_eq!(mod_vocab::__private::effect_index(keys[0]), Some(2));
        assert_eq!(mod_vocab::__private::effect_index(keys[1]), Some(0));
        for (id, index) in effects {
            let key = mod_vocab::__private::effect_key_by_index(index).unwrap();
            assert_eq!(
                mod_vocab::__private::parts_installation::effect_id(key),
                Some(id)
            );
        }

        assert!(mod_vocab::__private::parts_installation::validate_effect_key(u32::MAX).is_err());
        struct Table;
        impl mod_api::prelude::KeysBackend for Table {
            fn effect_key_id(&self, key: EffectKey) -> Option<&str> {
                mod_vocab::__private::parts_installation::effect_id(key)
            }
        }
        impl Backend for Table {}
        mod_api::impl_backend_areas!(Table, except(keys));
        impl Host for Table {
            fn backend(&self) -> Option<BackendRef<'_>> {
                Some(mod_vocab::__private::parts_installation::backend_ref(self))
            }
        }
        mod_api::impl_host_areas!(Table);
        assert_eq!(keys[0].id(&Table), Some("minecraft:speed"));
        assert_eq!(keys[1].id(&Table), Some("key_test:later"));
        let unissued = mod_vocab::__private::parts_installation::effect_key(u32::MAX);
        assert_eq!(unissued.id(&Table), None);
        struct NoGame;
        impl Host for NoGame {}
        mod_api::impl_host_areas!(NoGame);
        assert_eq!(keys[0].id(&NoGame), None);
        assert_eq!(keys[0].category(&NoGame), None);
    }
}

impl EffectsRegistrar for PartRegistrar {
    fn declare_mob_effect(
        &mut self,
        path: &str,
        definition: MobEffectDefinition,
    ) -> Result<crate::EffectKey, crate::DeclarationError> {
        use crate::DeclarationError;
        let id = qualified(self.mod_id, path);
        let result = (|| {
            if mod_vocab::__private::parts_installation::parts_installed()
                && !REGISTERING_KEYS.with_borrow(Option::is_some)
            {
                return Err(DeclarationError::RegistrationClosed { id });
            }
            if crate::Identifier::parse_namespaced(&id).is_none() {
                return Err(DeclarationError::InvalidId { id });
            }
            if self.declaration_side_not_both(&id) {
                return Err(DeclarationError::Rejected {
                    id,
                    reason: "only side = \"both\" packages may declare mob effects".into(),
                });
            }
            if self.mob_effects.iter().any(|declared| declared.id == id) {
                return Err(DeclarationError::Rejected {
                    id,
                    reason: "duplicate mob effect".into(),
                });
            }
            if self.has_builtin_entry("minecraft:mob_effect", &id) {
                return Err(DeclarationError::Rejected {
                    id,
                    reason: "built-in mob effect".into(),
                });
            }
            if id.starts_with("minecraft:") {
                return Err(DeclarationError::Rejected {
                    id,
                    reason: "the minecraft namespace is reserved for built-in mob effects".into(),
                });
            }
            if definition.color > 0xFF_FFFF {
                return Err(DeclarationError::Rejected {
                    id,
                    reason: "color is RGB, 0 to 16777215 (0xFFFFFF)".into(),
                });
            }
            for (i, modifier) in definition.attribute_modifiers.iter().enumerate() {
                let entry = format!("attribute_modifiers[{i}]");
                if crate::Identifier::parse_namespaced(&modifier.attribute).is_none() {
                    return Err(DeclarationError::Rejected {
                        id,
                        reason: format!(
                            "{entry}: attribute {:?} is an attribute id (namespace:path)",
                            modifier.attribute
                        ),
                    });
                }
                if crate::Identifier::parse_namespaced(&modifier.id).is_none() {
                    return Err(DeclarationError::Rejected {
                        id,
                        reason: format!(
                            "{entry}: id {:?} is a modifier id (namespace:path)",
                            modifier.id
                        ),
                    });
                }
                if !modifier.amount.is_finite() {
                    return Err(DeclarationError::Rejected {
                        id,
                        reason: format!("{entry}: amount must be finite"),
                    });
                }
                if let Some(first) = definition.attribute_modifiers[..i]
                    .iter()
                    .position(|m| m.attribute == modifier.attribute)
                {
                    return Err(DeclarationError::Rejected {
                        id,
                        reason: format!(
                            "attribute_modifiers[{first}] ({}) and {entry} ({}) both modify {}: one modifier per attribute",
                            definition.attribute_modifiers[first].id,
                            modifier.id,
                            modifier.attribute
                        ),
                    });
                }
            }
            self.mob_effects.push(MobEffectDeclaration::new(
                self.mod_id,
                id.clone(),
                definition,
            ));
            match self
                .registry_keys
                .borrow_mut()
                .effects
                .request(self.mod_id, &id)
            {
                Ok(slot) => Ok(mod_vocab::__private::parts_installation::effect_key(slot)),
                Err(reason) => Err(DeclarationError::Rejected { id, reason }),
            }
        })();
        result.inspect_err(|error| {
            self.refused.push(format!(
                "mod {} mob effect declaration refused: {error}",
                self.mod_id
            ));
        })
    }

    fn attach_mob_effect_part(
        &mut self,
        effect: &crate::EffectKey,
        kind: &'static str,
        part: Arc<dyn MobEffectPart>,
    ) -> Result<(), MobEffectPartError> {
        let slot = mod_vocab::__private::parts_installation::effect_key_slot(*effect);
        let id = self
            .registry_keys
            .borrow()
            .effects
            .id(slot)
            .map(str::to_owned);
        let Some(id) = id else {
            self.refused.push(format!(
                "mod {} attached {kind} to an invalid effect key",
                self.mod_id
            ));
            return Err(MobEffectPartError::InvalidKey { effect: *effect });
        };
        if self.has_builtin_entry("minecraft:mob_effect", &id) {
            return Err(MobEffectPartError::VanillaEffect { effect: *effect });
        }
        if self.attach_known(|parts| &mut parts.effects, kind, &id, part) {
            Ok(())
        } else {
            Err(MobEffectPartError::Duplicate {
                effect: *effect,
                part: kind.into(),
            })
        }
    }

    fn effect_key(&mut self, id: &str) -> crate::EffectKey {
        match self
            .registry_keys
            .borrow_mut()
            .effects
            .request(self.mod_id, id)
        {
            Ok(slot) => mod_vocab::__private::parts_installation::effect_key(slot),
            Err(error) => {
                self.refused.push(error);
                mod_vocab::__private::parts_installation::effect_key(u32::MAX)
            }
        }
    }
}

impl PartRegistrar {
    /// Skip absent optional packages before unknown effect requests are resolved.
    /// Actual declaration ownership is checked after content has loaded.
    pub(crate) fn skip_absent_effect_parts(&mut self) {
        let packages = crate::load_state::current_packages();
        let dependencies = crate::load_state::effective_dependencies();
        let mut ids: Vec<_> = self.parts.effects.keys().cloned().collect();
        ids.sort_unstable();
        for id in ids {
            if self.mob_effects.iter().any(|declared| *declared.id == *id) {
                continue;
            }
            let namespace = id.split_once(':').map_or("", |(namespace, _)| namespace);
            if packages
                .iter()
                .any(|package| package.namespaces().any(|owned| owned == namespace))
            {
                continue;
            }
            self.parts.effects.get_mut(&id).unwrap().retain(|part| {
                if part.mod_id != namespace
                    && dependencies.kind(part.mod_id, namespace)
                        == Some(crate::DependencyKind::Optional)
                {
                    self.registry_keys
                        .borrow_mut()
                        .effects
                        .withdraw(part.mod_id, &id);
                    return false;
                }
                true
            });
        }
    }
}

#[cfg(test)]
mod declaration_tests {
    use super::*;

    fn glow() -> MobEffectDefinition {
        MobEffectDefinition::new(crate::EffectCategory::Beneficial, 0x94A061)
    }

    #[test]
    fn mob_effect_declaration_accepts_bare_and_explicit_namespaces_and_refuses_duplicates_and_invalid_ids()
     {
        let mut registrar = PartRegistrar::new("demo");
        let key = registrar.declare_mob_effect("glow", glow()).unwrap();
        assert_eq!(registrar.mob_effects[0].id, "demo:glow");
        assert_eq!(key, registrar.effect_key("demo:glow"));
        registrar.declare_mob_effect("other:spark", glow()).unwrap();
        assert_eq!(
            registrar
                .mob_effects
                .iter()
                .map(|declared| declared.id.as_str())
                .collect::<Vec<_>>(),
            ["demo:glow", "other:spark"]
        );
        assert!(registrar.declare_mob_effect("demo:glow", glow()).is_err());
        registrar.mod_id = "second";
        assert!(registrar.declare_mob_effect("demo:glow", glow()).is_err());
        for id in ["demo:", ":glow", "demo:Glow", "demo:a:b"] {
            assert_eq!(
                registrar.declare_mob_effect(id, glow()),
                Err(crate::DeclarationError::InvalidId { id: id.into() })
            );
        }
        assert_eq!(registrar.mob_effects.len(), 2);
    }

    #[test]
    fn mob_effect_declaration_refuses_bad_color_and_modifiers_and_stores_nothing() {
        let mut registrar = PartRegistrar::new("demo");
        assert!(
            registrar
                .declare_mob_effect(
                    "glow",
                    MobEffectDefinition::new(crate::EffectCategory::Beneficial, 0x0100_0000),
                )
                .is_err()
        );
        let duplicate_attributes = glow()
            .with_attribute_modifier(MobEffectAttributeModifier::new(
                "minecraft:movement_speed",
                "demo:one",
                0.2,
                crate::AttributeOperation::AddMultipliedTotal,
            ))
            .with_attribute_modifier(MobEffectAttributeModifier::new(
                "minecraft:movement_speed",
                "demo:two",
                0.1,
                crate::AttributeOperation::AddValue,
            ));
        assert!(
            registrar
                .declare_mob_effect("glow", duplicate_attributes)
                .is_err()
        );
        let non_finite = glow().with_attribute_modifier(MobEffectAttributeModifier::new(
            "minecraft:movement_speed",
            "demo:boost",
            f64::NAN,
            crate::AttributeOperation::AddValue,
        ));
        assert!(registrar.declare_mob_effect("glow", non_finite).is_err());
        let bad_attribute = glow().with_attribute_modifier(MobEffectAttributeModifier::new(
            "Not An Id",
            "demo:boost",
            0.2,
            crate::AttributeOperation::AddValue,
        ));
        assert!(registrar.declare_mob_effect("glow", bad_attribute).is_err());
        let bad_modifier_id = glow().with_attribute_modifier(MobEffectAttributeModifier::new(
            "minecraft:movement_speed",
            "boost",
            0.2,
            crate::AttributeOperation::AddValue,
        ));
        assert!(
            registrar
                .declare_mob_effect("glow", bad_modifier_id)
                .is_err()
        );
        assert!(registrar.mob_effects.is_empty());
    }

    #[test]
    fn mob_effect_declaration_refuses_a_builtin_key() {
        let data = mod_vocab::__private::RegistrationData::new(
            [(
                "minecraft:mob_effect".into(),
                vec!["minecraft:speed".into()],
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
            let mut registrar = PartRegistrar::new("demo");
            assert_eq!(
                registrar.declare_mob_effect("minecraft:speed", glow()),
                Err(crate::DeclarationError::Rejected {
                    id: "minecraft:speed".into(),
                    reason: "built-in mob effect".into(),
                })
            );
            assert!(
                registrar
                    .declare_mob_effect("minecraft:glow", glow())
                    .is_err()
            );
            assert!(registrar.mob_effects.is_empty());
        });
    }
}
