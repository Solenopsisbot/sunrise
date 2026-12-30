use serde_json::{Value, json};
use std::sync::Arc;
use sunrise_core::identifier::Identifier;
use sunrise_world::loot::{
    access::{LootRegisteredCondition, LootRegisteredFunction},
    bind::{
        BindError, BindErrorKind, DecodedRule, GenerationSources, LootGeneration, LootRegistry,
        NamedFamily, NamedValues,
    },
    kinds::RegistryKind,
};
use sunrise_world::rows::{RegistryRows, RowRegistry};

struct NoRows;

impl RegistryRows for NoRows {
    fn row(&self, _: RowRegistry, _: &Identifier) -> Option<u32> {
        None
    }

    fn has_tag(&self, _: RowRegistry, _: &Identifier, _: u32) -> bool {
        false
    }
}

struct Sources<'a> {
    registry: &'a dyn LootRegistry,
}

impl GenerationSources for Sources<'_> {
    fn rows(&self) -> &dyn RegistryRows {
        &NoRows
    }

    fn has_entry(&self, _: RegistryKind, _: &Identifier) -> bool {
        false
    }

    fn has_tag(&self, _: RegistryKind, _: &Identifier) -> bool {
        false
    }

    fn has_row_tag(&self, _: RowRegistry, _: &Identifier) -> bool {
        false
    }

    fn has_param_set(&self, _: &Identifier) -> bool {
        false
    }

    fn registered(&self) -> Option<&dyn LootRegistry> {
        Some(self.registry)
    }
}

/// A mod registry whose `test:broken` kind is known and refuses its data at decode.
struct Refusing;

impl LootRegistry for Refusing {
    fn contains(&self, kind: &str, _: bool) -> bool {
        kind == "test:broken"
    }

    fn conditional(&self, _: &str) -> bool {
        false
    }

    fn decode_function(
        &self,
        _: &str,
        _: &Value,
    ) -> Result<DecodedRule<dyn LootRegisteredFunction>, String> {
        Err("mod test: function refused".into())
    }

    fn decode_condition(
        &self,
        _: &str,
        _: &Value,
    ) -> Result<DecodedRule<dyn LootRegisteredCondition>, String> {
        Err("mod test: condition refused".into())
    }
}

/// A mod registry that knows no kind at all.
struct Unregistered;

impl LootRegistry for Unregistered {
    fn contains(&self, _: &str, _: bool) -> bool {
        false
    }

    fn conditional(&self, _: &str) -> bool {
        false
    }

    fn decode_function(
        &self,
        _: &str,
        _: &Value,
    ) -> Result<DecodedRule<dyn LootRegisteredFunction>, String> {
        Err("unregistered".into())
    }

    fn decode_condition(
        &self,
        _: &str,
        _: &Value,
    ) -> Result<DecodedRule<dyn LootRegisteredCondition>, String> {
        Err("unregistered".into())
    }
}

fn refusal(family: NamedFamily, id: &str, value: Value, registry: &dyn LootRegistry) -> BindError {
    let mut named = NamedValues::default();
    named.insert(family, &Identifier::parse(id).unwrap(), value);
    match LootGeneration::bind(&named, &Sources { registry }) {
        Ok(_) => panic!("{id} must not bind"),
        Err(error) => error,
    }
}

#[test]
fn refused_registered_modifier_names_its_entry_kind_and_reason() {
    let error = refusal(
        NamedFamily::Modifier,
        "test:mod",
        json!({"type": "test:broken"}),
        &Refusing,
    );
    assert!(error.path.contains("test:mod"), "{error:?}");
    assert_eq!(
        error.kind,
        BindErrorKind::Registered {
            kind: "test:broken".into(),
            reason: "mod test: function refused".into(),
        }
    );
}

#[test]
fn refused_registered_predicate_names_its_entry_kind_and_reason() {
    let error = refusal(
        NamedFamily::Predicate,
        "test:pred",
        json!({"type": "test:broken"}),
        &Refusing,
    );
    assert!(error.path.contains("test:pred"), "{error:?}");
    assert_eq!(
        error.kind,
        BindErrorKind::Registered {
            kind: "test:broken".into(),
            reason: "mod test: condition refused".into(),
        }
    );
}

#[test]
fn unknown_registered_predicate_type_names_the_condition_label() {
    let error = refusal(
        NamedFamily::Predicate,
        "test:pred",
        json!({"type": "test:broken"}),
        &Unregistered,
    );
    assert_eq!(
        error.kind,
        BindErrorKind::UnknownKind {
            registry: "loot condition type",
            id: "test:broken".into(),
        }
    );
}

struct SlotRules {
    refuse: bool,
}

impl LootRegistry for SlotRules {
    fn contains(&self, _: &str, _: bool) -> bool {
        false
    }

    fn conditional(&self, _: &str) -> bool {
        true
    }

    fn decode_function(
        &self,
        _: &str,
        _: &Value,
    ) -> Result<DecodedRule<dyn LootRegisteredFunction>, String> {
        Err("unused".into())
    }

    fn decode_condition(
        &self,
        _: &str,
        _: &Value,
    ) -> Result<DecodedRule<dyn LootRegisteredCondition>, String> {
        Err("unused".into())
    }

    fn contains_slot_source(&self, kind: &str) -> bool {
        kind == "example:network_slot"
    }

    fn decode_slot_source(
        &self,
        kind: &str,
        _: &Value,
    ) -> Result<DecodedRule<dyn sunrise_world::loot::access::LootRegisteredSlotSource>, String>
    {
        if self.refuse {
            Err(format!("mod example: {kind} refused"))
        } else {
            Ok(DecodedRule {
                rule: Arc::new(EmptySlots),
                referenced_params: Vec::new(),
            })
        }
    }
}

struct EmptySlots;
impl sunrise_world::loot::access::LootRegisteredSlotSource for EmptySlots {
    fn provide(
        &self,
        _: sunrise_world::loot::access::SlotSourceCall<'_>,
    ) -> Result<
        Vec<Option<sunrise_world::loot::access::RegisteredSlotCopy>>,
        sunrise_world::loot::access::LootError,
    > {
        Ok(Vec::new())
    }
}

#[test]
fn a_registered_slot_source_binds_and_an_unknown_or_refused_type_names_it() {
    let mut named = NamedValues::default();
    named.insert(
        NamedFamily::SlotSource,
        &Identifier::parse("example:ok").unwrap(),
        json!({"type": "example:network_slot", "network": "main"}),
    );
    LootGeneration::bind(
        &named,
        &Sources {
            registry: &SlotRules { refuse: false },
        },
    )
    .expect("a registered slot source binds");

    let unknown = refusal(
        NamedFamily::SlotSource,
        "example:missing",
        json!({"type": "example:missing"}),
        &Unregistered,
    );
    assert_eq!(
        unknown.kind,
        BindErrorKind::UnknownKind {
            registry: "slot source type",
            id: "example:missing".into(),
        }
    );

    let refused = refusal(
        NamedFamily::SlotSource,
        "example:bad",
        json!({"type": "example:network_slot"}),
        &SlotRules { refuse: true },
    );
    assert_eq!(
        refused.kind,
        BindErrorKind::Registered {
            kind: "example:network_slot".into(),
            reason: "mod example: example:network_slot refused".into(),
        }
    );
}
