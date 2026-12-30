use crate::loot::bind::*;
use crate::loot::kinds::RegistryKind;
use crate::loot::schema::{ConditionBody, FunctionBody};
use crate::loot::tree::ComponentEdit;
use crate::loot::{nbt_predicate_tag, with_nbt_text};
use crate::rows::{RegistryRows, RowRegistry};
use serde_json::{Value, json};
use sunrise_core::identifier::Identifier;
use sunrise_core::nbt::{Compound, Tag, compare_nbt, parse_snbt};

/// Every name is registered.
struct AnyRow;

impl RegistryRows for AnyRow {
    fn row(&self, _: RowRegistry, _: &Identifier) -> Option<u32> {
        Some(0)
    }
    fn has_tag(&self, _: RowRegistry, _: &Identifier, _: u32) -> bool {
        true
    }
}

/// No tags, prototypes or potions.
struct NoWorld;

impl crate::loot::item_predicates::PredicateWorld for NoWorld {
    fn in_tag(&self, _: &str, _: &str, _: &str) -> bool {
        false
    }
    fn stored(&self, _: &str, patch: &[(String, Option<Tag>)]) -> Compound {
        crate::loot::copy::stack_components(None, patch)
    }
    fn potion_effects(&self, _: &str) -> Vec<(String, i32, i32)> {
        Vec::new()
    }
}

impl GenerationSources for AnyRow {
    fn rows(&self) -> &dyn RegistryRows {
        self
    }
    fn has_entry(&self, _: RegistryKind, _: &Identifier) -> bool {
        true
    }
    fn has_tag(&self, _: RegistryKind, _: &Identifier) -> bool {
        true
    }
    fn has_row_tag(&self, _: RowRegistry, _: &Identifier) -> bool {
        true
    }
    fn has_param_set(&self, _: &Identifier) -> bool {
        true
    }
    fn registered(&self) -> Option<&dyn LootRegistry> {
        None
    }
}

const DATA: &str = "{byte:1b,short:5s,int:5,long:5L,float:5f,double:5d,bytes:[B;1b],ints:[I;1],longs:[L;1L],list:[1b]}";

fn tag(text: &str) -> Tag {
    parse_snbt(text).unwrap().0
}

fn compound(text: &str) -> Compound {
    match tag(text) {
        Tag::Compound(compound) => compound,
        other => panic!("{other:?}"),
    }
}

fn bound(kind: InlineKind, text: &str) -> InlineNode {
    let nbt = tag(text);
    let json = sunrise_core::json_nbt::tag_to_json(&nbt).unwrap();
    LootGeneration::bind(&NamedValues::default(), &AnyRow)
        .unwrap()
        .bind_typed(kind, &json, Some(&nbt), &AnyRow, "$")
        .unwrap()
}

fn modifier(text: &str) -> InlineNode {
    bound(InlineKind::Modifier, text)
}

fn body(node: &InlineNode) -> &FunctionBody {
    let InlineRoot::Modifier(id) = node.root else {
        panic!("not a modifier");
    };
    &node.generation.function(id).body
}

#[test]
fn a_typed_component_is_the_tag_that_was_typed() {
    let node = modifier(&format!(
        "{{type:\"set_components\",components:{{custom_data:{DATA},\"mod:own\":{DATA}}}}}"
    ));
    let FunctionBody::SetComponents { components } = body(&node) else {
        panic!("not set_components");
    };
    assert_eq!(components.len(), 2);
    for (id, edit) in components {
        let (ComponentEdit::Typed(kept) | ComponentEdit::Mod(kept)) = edit else {
            panic!("{id} lost its number types");
        };
        assert_eq!(*kept, tag(DATA), "{id}");
    }
}

/// Whether the written `pattern` is part of `data`, each number of its own type.
fn custom_data_matches(pattern: &Value, data: &Compound) -> bool {
    let pattern = nbt_predicate_tag(pattern).unwrap();
    compare_nbt(&pattern, Some(&Tag::Compound(data.clone())))
}

#[test]
fn a_typed_component_outside_its_codec_is_refused() {
    for (component, read) in [
        ("repair_cost:0b", true),
        ("repair_cost:-1b", false),
        ("max_stack_size:100", false),
        ("rarity:\"common\"", true),
        ("rarity:\"nope\"", false),
        ("food:{nutrition:-1,saturation:1f}", false),
        ("food:{nutrition:1}", false),
        ("\"mod:own\":-1b", true),
    ] {
        let text = format!("{{type:\"set_components\",components:{{{component}}}}}");
        let nbt = tag(&text);
        let json = sunrise_core::json_nbt::tag_to_json(&nbt).unwrap();
        let node = LootGeneration::bind(&NamedValues::default(), &AnyRow)
            .unwrap()
            .bind_typed(InlineKind::Modifier, &json, Some(&nbt), &AnyRow, "$");
        assert_eq!(node.is_ok(), read, "{component}");
    }
}

#[test]
fn typed_nbt_tests_keep_every_number_type() {
    let same = compound(DATA);
    let other = compound(
        "{byte:1,short:5,int:5L,long:5,float:5d,double:5f,bytes:[1b],ints:[1],longs:[1L],list:[B;1b]}",
    );
    let check = |matches: &dyn Fn(&Compound) -> bool| {
        assert!(matches(&same));
        for (key, value) in other.iter() {
            let mut one = same.clone();
            one.insert(key.clone(), value.clone());
            assert!(!matches(&one), "{key:?}");
        }
    };
    let node = modifier(&format!("{{type:\"set_custom_data\",tag:{DATA}}}"));
    let FunctionBody::SetCustomData { tag } = body(&node) else {
        panic!("not set_custom_data");
    };
    check(&|data| custom_data_matches(tag, data));
    let node = modifier(&format!(
        "{{type:\"filtered\",item_filter:{{predicates:{{custom_data:{DATA}}}}}}}"
    ));
    let FunctionBody::Filtered { item_filter, .. } = body(&node) else {
        panic!("not filtered");
    };
    check(&|data| {
        let components: Compound =
            [("minecraft:custom_data".into(), Tag::Compound(data.clone()))].into();
        item_filter.matchers().holds(&components, &NoWorld)
    });
    let node = bound(
        InlineKind::Condition,
        &format!(
            "{{type:\"entity_properties\",entity:\"this\",predicate:{{\"minecraft:nbt\":{DATA}}}}}"
        ),
    );
    let InlineRoot::Condition(id) = node.root else {
        panic!("not a condition");
    };
    let ConditionBody::EntityProperties {
        predicate: Some(predicate),
        ..
    } = &node.generation.condition(id).body
    else {
        panic!("not entity_properties");
    };
    check(&|data| custom_data_matches(&predicate.json["minecraft:nbt"], data));
}

#[test]
fn a_typed_flag_is_any_number_but_zero() {
    for (typed, on) in [
        ("1b", true),
        ("0b", false),
        ("256", true),
        ("0.5f", true),
        ("0.0d", false),
        ("-1b", true),
    ] {
        let node = modifier(&format!("{{type:\"set_count\",count:1,add:{typed}}}"));
        let FunctionBody::SetCount { add, .. } = body(&node) else {
            panic!("not set_count");
        };
        assert_eq!(*add, on, "{typed}");
    }
}

#[test]
fn a_flag_in_a_file_is_true_or_false() {
    let read = |add: Value| {
        LootGeneration::bind(&NamedValues::default(), &AnyRow)
            .unwrap()
            .bind_inline(
                InlineKind::Modifier,
                &json!({"type": "set_count", "count": 3, "add": add}),
                &AnyRow,
                "$",
            )
    };
    assert!(read(json!(true)).is_ok());
    for add in [json!(1), json!(0), json!(0.5), json!("true")] {
        assert!(read(add.clone()).is_err(), "{add}");
    }
}

#[test]
fn a_typed_entity_test_reads_flags_and_numbers() {
    let read = |text: &str| {
        let node = bound(
            InlineKind::Condition,
            &format!("{{type:\"entity_properties\",entity:\"this\",predicate:{text}}}"),
        );
        let InlineRoot::Condition(id) = node.root else {
            panic!("not a condition");
        };
        match &node.generation.condition(id).body {
            ConditionBody::EntityProperties {
                predicate: Some(predicate),
                ..
            } => predicate.json.clone(),
            _ => panic!("not entity_properties"),
        }
    };
    let typed = read(
        r#"{flags:{is_baby:2b,is_on_fire:0.0d},vehicle:{"minecraft:type_specific/sheep":{sheared:3}},"type_specific/cube_mob":{size:1b},distance:{x:{min:1b}},effects:{speed:{ambient:5s,amplifier:{max:1b}}},location:{can_see_sky:2,light:{light:{min:0b}}}}"#,
    );
    let written = json!({
        "flags": {"is_baby": true, "is_on_fire": false},
        "vehicle": {"minecraft:type_specific/sheep": {"sheared": true}},
        "type_specific/cube_mob": {"size": 1},
        "distance": {"x": {"min": 1}},
        "effects": {"speed": {"ambient": true, "amplifier": {"max": 1}}},
        "location": {"can_see_sky": true, "light": {"light": {"min": 0}}},
    });
    assert_eq!(typed, written);
}

#[test]
fn only_nbt_tests_become_text() {
    let text = r#"{items:"stick",count:{min:1b},predicates:{custom_data:{a:5s}},components:{damage:3s,entity_data:{id:"pig",a:5s}}}"#;
    let value = json!({"items": "stick", "count": {"min": 1}, "predicates": {"custom_data": {"a": 5}}, "components": {"damage": 3, "entity_data": {"id": "pig", "a": 5}}});
    let mut want = value.clone();
    want["predicates"]["custom_data"] = json!("{a:5s}");
    want["components"]["entity_data"] = json!("{a:5s,id:\"pig\"}");
    assert_eq!(with_nbt_text(&value, &tag(text)), want);
}
