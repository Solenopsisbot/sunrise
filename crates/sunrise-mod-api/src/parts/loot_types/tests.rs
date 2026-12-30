use super::*;
use crate::{LootStackEditor, LootTypeContext};
struct Codec;
impl crate::ModLootFunctionCodec for Codec {
    fn decode(&self, _: &serde_json::Value) -> Result<Arc<dyn crate::ModLootFunction>, String> {
        Ok(Arc::new(Rule))
    }
}
impl crate::ModLootConditionCodec for Codec {
    fn decode(&self, _: &serde_json::Value) -> Result<Arc<dyn crate::ModLootCondition>, String> {
        Ok(Arc::new(Rule))
    }
}
struct Rule;
impl crate::ModLootFunction for Rule {
    fn apply(
        &self,
        _: &mut LootStackEditor<'_>,
        _: &mut dyn LootTypeContext,
    ) -> Result<(), String> {
        Ok(())
    }
}
impl crate::ModLootCondition for Rule {
    fn test(&self, _: &mut dyn LootTypeContext) -> Result<bool, String> {
        Ok(true)
    }
}
impl crate::ModSlotSourceCodec for Codec {
    fn decode(&self, _: &serde_json::Value) -> Result<Arc<dyn crate::ModSlotSource>, String> {
        Ok(Arc::new(Rule))
    }
}
impl crate::ModSlotSource for Rule {
    fn resolve(
        &self,
        _: &mut dyn crate::SlotSourceContext,
    ) -> Result<Vec<Option<crate::ItemStack>>, String> {
        Ok(Vec::new())
    }
}
#[test]
fn type_ids_accept_explicit_namespaces_refuse_builtins_and_duplicates_and_roll_back() {
    let data = mod_vocab::__private::RegistrationData::new(
        [
            (
                "minecraft:loot_function_type".into(),
                vec!["minecraft:set_count".into()],
            ),
            (
                "minecraft:loot_condition_type".into(),
                vec!["minecraft:random_chance".into()],
            ),
            (
                "minecraft:slot_source_type".into(),
                vec!["minecraft:empty".into()],
            ),
        ]
        .into(),
        Default::default(),
        crate::InstanceDirectory::from_path(std::path::Path::new("unused")).unwrap(),
        crate::RuntimeEnvironment::new(crate::Dist::Client, "26.3".into(), "test".into(), false),
    );
    crate::load_state::with_test_registration_data(data, || {
        let id = crate::Identifier::parse("test:entry").unwrap();
        let mut registrar = PartRegistrar::new("test");
        let r = &mut registrar as &mut dyn crate::Registrar;
        r.register_loot_function_type(&id, Codec);
        r.register_loot_condition_type(&id, Codec);
        r.register_loot_function_type(&id, Codec);
        r.register_loot_condition_type(&crate::Identifier::parse("other:entry").unwrap(), Codec);
        r.register_loot_function_type(
            &crate::Identifier::parse("minecraft:custom_fn").unwrap(),
            Codec,
        );
        r.register_loot_function_type(
            &crate::Identifier::parse("neoforge:custom_fn").unwrap(),
            Codec,
        );
        assert_eq!(registrar.loot_function_types.len(), 3);
        assert_eq!(registrar.loot_condition_types.len(), 2);
        assert_eq!(registrar.loot_condition_types[1].id, "other:entry");
        assert_eq!(registrar.loot_condition_types[1].owner, "test");
        assert_eq!(registrar.refused.len(), 1);
        assert!(registrar.refused[0].contains("test:entry registered by both test and test"));
        let rollback = registrar.registration_checkpoint();
        (&mut registrar as &mut dyn crate::Registrar).register_loot_function_type(
            &crate::Identifier::parse("test:discarded").unwrap(),
            Codec,
        );
        rollback(&mut registrar);
        assert_eq!(registrar.loot_function_types.len(), 3);

        let mut builtins = PartRegistrar::new("test");
        let r = &mut builtins as &mut dyn crate::Registrar;
        r.register_loot_function_type(
            &crate::Identifier::parse("minecraft:set_count").unwrap(),
            Codec,
        );
        r.register_loot_condition_type(
            &crate::Identifier::parse("minecraft:random_chance").unwrap(),
            Codec,
        );
        r.register_loot_condition_type(
            &crate::Identifier::parse("neoforge:loot_table_id").unwrap(),
            Codec,
        );
        r.register_loot_condition_type(
            &crate::Identifier::parse("neoforge:can_item_perform_ability").unwrap(),
            Codec,
        );
        assert!(builtins.loot_function_types.is_empty());
        assert!(builtins.loot_condition_types.is_empty());
        assert_eq!(builtins.refused.len(), 4);
        assert!(
            builtins
                .refused
                .iter()
                .all(|reason| reason.contains("built-in loot type"))
        );
    });
}

#[test]
fn slot_source_type_ids_accept_explicit_namespaces_refuse_builtins_and_duplicates_and_roll_back() {
    let data = mod_vocab::__private::RegistrationData::new(
        [(
            "minecraft:slot_source_type".into(),
            vec!["minecraft:empty".into()],
        )]
        .into(),
        Default::default(),
        crate::InstanceDirectory::from_path(std::path::Path::new("unused")).unwrap(),
        crate::RuntimeEnvironment::new(crate::Dist::Client, "26.3".into(), "test".into(), false),
    );
    crate::load_state::with_test_registration_data(data, || {
        let id = crate::Identifier::parse("example:network_slot").unwrap();
        let mut registrar = PartRegistrar::new("example");
        let r = &mut registrar as &mut dyn crate::Registrar;
        r.register_slot_source_type(&id, Codec);
        r.register_slot_source_type(&id, Codec);
        r.register_slot_source_type(&crate::Identifier::parse("other:entry").unwrap(), Codec);
        assert_eq!(registrar.slot_source_types.len(), 2);
        assert_eq!(registrar.slot_source_types[1].id, "other:entry");
        assert_eq!(registrar.refused.len(), 1);
        assert!(
            registrar.refused[0]
                .contains("example:network_slot registered by both example and example")
        );
        let rollback = registrar.registration_checkpoint();
        (&mut registrar as &mut dyn crate::Registrar).register_slot_source_type(
            &crate::Identifier::parse("example:discarded").unwrap(),
            Codec,
        );
        rollback(&mut registrar);
        assert_eq!(registrar.slot_source_types.len(), 2);

        let mut builtins = PartRegistrar::new("example");
        let r = &mut builtins as &mut dyn crate::Registrar;
        r.register_slot_source_type(&crate::Identifier::parse("minecraft:empty").unwrap(), Codec);
        r.register_slot_source_type(&crate::Identifier::parse("minecraft:group").unwrap(), Codec);
        r.register_slot_source_type(
            &crate::Identifier::parse("minecraft:custom_slot").unwrap(),
            Codec,
        );
        assert!(builtins.slot_source_types.is_empty());
        assert_eq!(builtins.refused.len(), 3);
        assert!(
            builtins
                .refused
                .iter()
                .all(|reason| reason.contains("built-in slot source type"))
        );
    });
}

struct NetworkSlots;
#[cfg(test)]
#[mod_api::__subscriptions]
impl crate::Hooks for NetworkSlots {
    fn register(&self, r: &mut dyn crate::Registrar, _: &crate::RegistrationContext) {
        r.register_slot_source_type(
            &crate::Identifier::parse("example:network_slot").unwrap(),
            Codec,
        );
    }
}

#[test]
fn fake_host_registers_slot_source_types_the_same_as_the_game() {
    crate::testing::with_registered_mods(
        vec![crate::ModEntry::new("example", Box::new(NetworkSlots))].into(),
        || {
            let declared = mod_vocab::__private::slot_source_type_declarations();
            assert_eq!(declared.len(), 1);
            assert_eq!(declared[0].0, "example:network_slot");
        },
    )
    .unwrap();
}

struct DuplicateA;
#[mod_api::__subscriptions]
impl crate::Hooks for DuplicateA {
    fn register(&self, r: &mut dyn crate::Registrar, _: &crate::RegistrationContext) {
        r.register_slot_source_type(
            &crate::Identifier::parse("example:network_slot").unwrap(),
            Codec,
        );
    }
}
struct DuplicateB;
#[mod_api::__subscriptions]
impl crate::Hooks for DuplicateB {
    fn register(&self, r: &mut dyn crate::Registrar, _: &crate::RegistrationContext) {
        r.register_slot_source_type(
            &crate::Identifier::parse("example:network_slot").unwrap(),
            Codec,
        );
    }
}

#[test]
fn fake_host_refuses_duplicate_slot_source_types_naming_both_mods() {
    let err = crate::testing::with_registered_mods(
        vec![
            crate::ModEntry::new("first", Box::new(DuplicateA)),
            crate::ModEntry::new("second", Box::new(DuplicateB)),
        ]
        .into(),
        || (),
    )
    .unwrap_err();
    assert!(
        err.iter().any(|reason| reason
            .contains("slot source type example:network_slot registered by both first and second")),
        "{err:?}"
    );
}
