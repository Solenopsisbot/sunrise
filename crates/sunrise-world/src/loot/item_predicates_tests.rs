use super::*;
use sunrise_core::nbt::parse_snbt;

struct World;

impl PredicateWorld for World {
    fn in_tag(&self, registry: &str, tag: &str, id: &str) -> bool {
        (registry, tag, id) == ("enchantment", "t:good", "minecraft:mending")
    }
    fn stored(&self, _: &str, patch: &[(String, Option<Tag>)]) -> Compound {
        crate::loot::copy::stack_components(None, patch)
    }
    fn potion_effects(&self, potion: &str) -> Vec<(String, i32, i32)> {
        match potion {
            "minecraft:swiftness" => vec![("minecraft:speed".into(), 3600, 0)],
            _ => Vec::new(),
        }
    }
}

/// Every name but those with `nope` in them.
struct Names;

impl PredicateRegistries for Names {
    fn has_entry(&self, _: RegistryKind, id: &Identifier) -> bool {
        !id.as_str().contains("nope")
    }
    fn has_tag(&self, _: RegistryKind, tag: &Identifier) -> bool {
        !tag.as_str().contains("nope")
    }
}

fn read(predicates: &str) -> Result<ItemPredicate, BindError> {
    let json = serde_json::from_str(&format!("{{\"predicates\":{predicates}}}")).unwrap();
    let reader = PredicateReader {
        registries: &Names,
        typed: false,
    };
    reader.item(&json, "filter")
}

fn holds(predicates: &str, components: &str) -> bool {
    let Tag::Compound(components) = parse_snbt(components).unwrap().0 else {
        panic!("not a compound");
    };
    let filter = read(predicates).unwrap();
    filter.holds("minecraft:stick", 1, &World, || components)
}

#[test]
fn each_component_test_reads_its_component() {
    let cases: &[(&str, &str, bool)] = &[
        (
            r#"{"damage":{"damage":3}}"#,
            r#"{"minecraft:damage":3}"#,
            true,
        ),
        (
            r#"{"minecraft:damage":{"durability":{"min":8}}}"#,
            r#"{"minecraft:damage":3,"minecraft:max_damage":10}"#,
            false,
        ),
        (r#"{"damage":{}}"#, "{}", false),
        (
            r##"{"stored_enchantments":[{"enchantments":"#t:good","levels":1}]}"##,
            r#"{"minecraft:stored_enchantments":{"minecraft:mending":1}}"#,
            true,
        ),
        (
            r##"{"stored_enchantments":[{"enchantments":"#t:good"}]}"##,
            r#"{"minecraft:stored_enchantments":{"minecraft:sharpness":1}}"#,
            false,
        ),
        (
            r#"{"enchantments":[{}]}"#,
            r#"{"minecraft:enchantments":{}}"#,
            false,
        ),
        (
            r#"{"enchantments":[]}"#,
            r#"{"minecraft:enchantments":{}}"#,
            true,
        ),
        (
            r#"{"potion_contents":{"effects":{"contains":[{"speed":{"duration":3600}}]}}}"#,
            r#"{"minecraft:potion_contents":{potion:"minecraft:swiftness"}}"#,
            true,
        ),
        (
            r#"{"potion_contents":{"potions":["healing"]}}"#,
            r#"{"minecraft:potion_contents":{potion:"minecraft:swiftness"}}"#,
            false,
        ),
        (
            r#"{"bundle_contents":{"items":{"count":[{"test":{"items":"stone"},"count":2}]}}}"#,
            r#"{"minecraft:bundle_contents":[{id:"minecraft:stone"},{id:"minecraft:stone",count:3}]}"#,
            true,
        ),
        (
            r#"{"fireworks":{"explosions":{"size":1},"flight_duration":2}}"#,
            r#"{"minecraft:fireworks":{flight_duration:2,explosions:[{shape:"star"}]}}"#,
            true,
        ),
        (
            r#"{"firework_explosion":{"has_trail":true}}"#,
            r#"{"minecraft:firework_explosion":{shape:"star"}}"#,
            false,
        ),
        // What a value leaves out is its default.
        (
            r#"{"firework_explosion":{"has_trail":false,"has_twinkle":false}}"#,
            r#"{"minecraft:firework_explosion":{shape:"star"}}"#,
            true,
        ),
        (
            r#"{"firework_explosion":{"has_trail":false}}"#,
            r#"{"minecraft:firework_explosion":{shape:"star",has_trail:1b}}"#,
            false,
        ),
        (
            r#"{"written_book_content":{"resolved":false}}"#,
            r#"{"minecraft:written_book_content":{title:"T",author:"A"}}"#,
            true,
        ),
        (
            r#"{"attribute_modifiers":{"modifiers":{"contains":[{"slot":"any"}]}}}"#,
            r#"{"minecraft:attribute_modifiers":[{type:"minecraft:armor",id:"a:b",amount:1.0d,operation:"add_value"}]}"#,
            true,
        ),
        (
            r#"{"attribute_modifiers":{"modifiers":{"contains":[{"slot":"head"}]}}}"#,
            r#"{"minecraft:attribute_modifiers":[{type:"minecraft:armor",id:"a:b",amount:1.0d,operation:"add_value"}]}"#,
            false,
        ),
        (
            r#"{"attribute_modifiers":{"modifiers":{"contains":[{"slot":"any"}]}}}"#,
            r#"{"minecraft:attribute_modifiers":[{type:"minecraft:armor",id:"a:b",amount:1.0d,operation:"add_value",slot:"head"}]}"#,
            false,
        ),
        (
            r#"{"writable_book_content":{"pages":{"contains":["b"]}}}"#,
            r#"{"minecraft:writable_book_content":{pages:["a",{raw:"b"}]}}"#,
            true,
        ),
        (
            r#"{"written_book_content":{"title":"T","pages":{"contains":["p"]}}}"#,
            r#"{"minecraft:written_book_content":{title:"T",author:"A",pages:["p"]}}"#,
            true,
        ),
        (
            r#"{"attribute_modifiers":{"modifiers":{"contains":[{"amount":{"max":1.5},"slot":"head"}]}}}"#,
            r#"{"minecraft:attribute_modifiers":[{type:"minecraft:armor",id:"a:b",amount:2.0d,operation:"add_value",slot:"head"}]}"#,
            false,
        ),
        (
            r#"{"trim":{"material":"gold"}}"#,
            r#"{"minecraft:trim":{material:"minecraft:gold",pattern:"minecraft:eye"}}"#,
            true,
        ),
        (
            r#"{"jukebox_playable":{"song":"cat"}}"#,
            r#"{"minecraft:jukebox_playable":"minecraft:13"}"#,
            false,
        ),
        (
            r#"{"villager/variant":["snow","taiga"]}"#,
            r#"{"minecraft:villager/variant":"minecraft:snow"}"#,
            true,
        ),
        (r#"{"custom_data":"{}"}"#, "{}", true),
        // Any other component is a test for being there, whatever its value.
        (
            r#"{"dyed_color":{}}"#,
            r#"{"minecraft:dyed_color":255}"#,
            true,
        ),
        (r#"{"minecraft:dyed_color":{}}"#, "{}", false),
        (r#"{"mod:thing":{}}"#, r#"{"mod:thing":{}}"#, true),
    ];
    for (predicates, components, held) in cases {
        assert_eq!(
            holds(predicates, components),
            *held,
            "{predicates} on {components}"
        );
    }
}

/// The number of a mod's component is the same number whatever its NBT type.
#[test]
fn an_exact_mod_component_compares_its_numbers() {
    let json = serde_json::json!({"components": {"mod:thing": {"a": 7, "b": [1.5]}}});
    let reader = PredicateReader {
        registries: &Names,
        typed: false,
    };
    let filter = reader.item(&json, "filter").unwrap();
    for (component, held) in [
        ("{a:7,b:[1.5d]}", true),
        ("{a:7L,b:[1.5f]}", true),
        ("{a:8,b:[1.5d]}", false),
        ("{a:7,b:[1.5d],c:1}", false),
    ] {
        let Tag::Compound(components) = parse_snbt(&format!("{{\"mod:thing\":{component}}}"))
            .unwrap()
            .0
        else {
            panic!("not a compound");
        };
        assert_eq!(
            filter.holds("minecraft:stick", 1, &World, || components),
            held,
            "{component}"
        );
    }
}

#[test]
fn a_name_no_registry_has_is_refused() {
    for predicates in [
        r#"{"nope":{}}"#,
        r#"{"trim":{"pattern":"nope"}}"#,
        r##"{"enchantments":[{"enchantments":"#nope"}]}"##,
        r#"{"bundle_contents":{"items":{"contains":[{"items":"nope"}]}}}"#,
        r#"{"potion_contents":"swiftness"}"#,
        r#"{"damage":{"damage":{"min":3,"max":2}}}"#,
        r#"{"firework_explosion":{"has_trail":1}}"#,
        r#"{"fireworks":{"explosions":{"count":[{"count":1}]}}}"#,
    ] {
        assert!(read(predicates).is_err(), "{predicates}");
    }
}
