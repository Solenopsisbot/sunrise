use super::*;
use sunrise_core::nbt::parse_snbt;

fn registries() -> Registries {
    Registries {
        items: vec!["minecraft:stick".into(), "minecraft:air".into()],
        effects: vec!["minecraft:speed".into(), "minecraft:poison".into()],
        ..Default::default()
    }
}

fn settled(kind: &str, given: &str) -> (Tag, Vec<String>) {
    let mut tag = parse_snbt(given).unwrap().0;
    let errors = settle(&format!("minecraft:{kind}"), &mut tag, &registries());
    (tag, errors)
}

/// The kept values and the texts are those of the vanilla 26.3 server.
#[test]
fn a_field_keeps_what_its_codec_reads() {
    let failed = |value: &str, field: &str, why: &str| {
        vec![format!(
            "Failed to decode value '{value}' from field '{field}': {why}"
        )]
    };
    let cases: Vec<(&str, &str, &str, Vec<String>)> = vec![
        (
            "barrel",
            "{lock:{items:[\"stick\"],junk:1}}",
            "{lock:{items:\"minecraft:stick\"}}",
            vec![],
        ),
        (
            "barrel",
            "{lock:{count:{min:\"a\",max:2}}}",
            "{lock:{count:{max:2}}}",
            failed("{count:{max:2,min:\"a\"}}", "lock", "Not a number"),
        ),
        (
            "barrel",
            "{lock:{count:{min:2,max:2}}}",
            "{lock:{count:2}}",
            vec![],
        ),
        (
            "barrel",
            "{CustomName:{text:\"a\",color:\"nope\"}}",
            "{CustomName:\"a\"}",
            failed(
                "{color:\"nope\",text:\"a\"}",
                "CustomName",
                "Invalid color name: nope",
            ),
        ),
        (
            "barrel",
            "{Items:[{Slot:0b,id:\"stick\"},{Slot:1b,id:\"stick\",count:0}]}",
            "{Items:[{Slot:0b,id:\"minecraft:stick\"},{Slot:1b,id:\"minecraft:stick\",count:1}]}",
            vec![
                "Failed to decode value '{Slot:1b,count:0,id:\"stick\"}' from field 'Items' at \
                 index 1': Value must be within range [1;99]: 0"
                    .into(),
            ],
        ),
        // A table that was read rolls the items: the ones given are not looked at.
        (
            "barrel",
            "{LootTable:\"a\",Items:3}",
            "{LootTable:\"minecraft:a\",Items:3}",
            vec![],
        ),
        (
            "hopper",
            "{TransferCooldown:\"a\",Items:3}",
            "{}",
            vec![
                "Expected field 'Items' to contain value of type LIST, but got INT".into(),
                "Expected field 'TransferCooldown' to contain number, but got STRING".into(),
            ],
        ),
        (
            "furnace",
            "{RecipesUsed:{stick:2,\"b c\":1}}",
            "{RecipesUsed:{\"minecraft:stick\":2}}",
            failed(
                "{\"b c\":1,stick:2}",
                "RecipesUsed",
                "Not a valid resource location: b c Non [a-z0-9/._-] character in path of \
                 location: minecraft:b c missed input: {\"b c\":1}",
            ),
        ),
        (
            "sign",
            "{front_text:{messages:[\"a\",\"b\",\"c\",3]}}",
            "{}",
            failed(
                "{messages:[\"a\",\"b\",\"c\",3]}",
                "front_text",
                "List is too short: 3, expected range [4-4]",
            ),
        ),
        (
            "skull",
            "{profile:{name:\"a\",junk:1}}",
            "{profile:{name:\"a\"}}",
            vec![],
        ),
        (
            "skull",
            "{profile:{id:3}}",
            "{}",
            failed(
                "{id:3}",
                "profile",
                "Failed to parse either. First: Not a list; No key name in MapLike[{id:3}]; Not \
                 a list; Second: Not a string",
            ),
        ),
        // Not a beacon's effect.
        ("beacon", "{primary_effect:\"poison\"}", "{}", vec![]),
        (
            "beehive",
            "{flower_pos:[1,2,3,4]}",
            "{flower_pos:[I;1,2,3]}",
            failed("[1,2,3,4]", "flower_pos", "Input is not a list of 3 ints"),
        ),
        (
            "command_block",
            "{TrackOutput:0b,LastOutput:3,Command:3}",
            "{TrackOutput:0b,LastOutput:3}",
            vec!["Expected field 'Command' to contain value of type STRING, but got INT".into()],
        ),
        (
            "trial_spawner",
            "{normal_config:3,ominous_config:3}",
            "{}",
            vec!["Failed to decode from map: Not a map: 3; Not a map: 3".into()],
        ),
        (
            "trial_spawner",
            "{normal_config:{spawn_range:5,total_mobs:\"a\"}}",
            "{normal_config:{spawn_range:5}}",
            vec!["Failed to decode from map: Not a number".into()],
        ),
    ];
    for (kind, given, kept, errors) in cases {
        let kept = parse_snbt(kept).unwrap().0;
        assert_eq!(settled(kind, given), (kept, errors), "{kind}{given}");
    }
}

#[test]
fn a_mods_block_entity_reads_its_own_fields() {
    let given = parse_snbt("{lock:3,components:3}").unwrap().0;
    let mut tag = given.clone();
    assert!(settle("mod:box", &mut tag, &registries()).is_empty());
    assert_eq!(tag, given);
}

#[test]
fn a_report_has_one_error_on_its_heading() {
    assert_eq!(report(&["a".into()], None), ": a");
    assert_eq!(report(&["a".into(), "b".into()], None), ":\n  a\n  b");
    let of = |kind: &str| report(&["a".into()], Some((kind, [2, 200, -2])));
    let at = "BlockEntity@BlockPos{x=2, y=200, z=-2}: a";
    for (kind, class) in [
        ("blast_furnace", "BlastFurnace"),
        ("command_block", "Command"),
        ("vault", "vault.Vault"),
        ("mob_spawner", "Spawner"),
    ] {
        let kind = format!("minecraft:{kind}");
        let class = format!("{kind} // net.minecraft.world.level.block.entity.{class}{at}");
        assert_eq!(of(&kind), class, "{kind}");
    }
}

/// An unreadable part of a component goes alone, with the texts of the vanilla 26.3 server.
#[test]
fn a_component_keeps_its_readable_parts() {
    let export = r#"{"by_registry": {
        "minecraft:data_component_type": {"ids": ["minecraft:enchantments", "minecraft:bundle_contents", "minecraft:lore", "minecraft:use_effects", "minecraft:attribute_modifiers"], "tags": []},
        "minecraft:attribute": {"ids": ["minecraft:armor"], "tags": []},
        "minecraft:enchantment": {"ids": ["minecraft:sharpness"], "tags": []},
        "minecraft:item": {"ids": ["minecraft:stick", "minecraft:dirt"], "tags": []}
    }}"#;
    let mut reg = registries();
    reg.by_registry = Registries::from_export(&export.parse().unwrap()).by_registry;
    reg.enchantment_names = [("minecraft:sharpness".into(), "Sharpness".into())].into();
    let cases = [
        (
            r#"enchantments:{sharpness:5,"a:gone":1}"#,
            "enchantments:{\"minecraft:sharpness\":5}",
            "Failed to get element a:gone from registry minecraft:enchantment missed input: {\"a:gone\":1}",
        ),
        (
            r#"bundle_contents:[{id:"stick"},3,{id:"dirt",components:{enchantments:{sharpness:0}}}]"#,
            r#"bundle_contents:[{id:"minecraft:stick"},{id:"minecraft:dirt",components:{enchantments:{}}}]"#,
            "",
        ),
        (r#"lore:["a",{nope:1}]"#, r#"lore:["a"]"#, ""),
        (
            r#"enchantments:{"minecraft:sharpness":2,sharpness:1}"#,
            r#"enchantments:{"minecraft:sharpness":2}"#,
            "Duplicate entry for key: 'Reference{ResourceKey[minecraft:enchantment / minecraft:sharpness]=Enchantment Sharpness}'",
        ),
        (
            "use_effects:{speed_multiplier:3.0f,can_sprint:1b}",
            "use_effects:{can_sprint:1b}",
            "Value 3.0 outside of range [0.0:1.0]",
        ),
        (
            r#"attribute_modifiers:[{type:"armor",id:"a:b",amount:1.0d,operation:"add_value",display:{type:"override"}}]"#,
            r#"attribute_modifiers:[{type:"minecraft:armor",id:"a:b",amount:1.0d,operation:"add_value"}]"#,
            "No key value in MapLike[{type:\"override\"}]",
        ),
    ];
    for (given, kept, why) in cases {
        let data = |components: &str| {
            format!(r#"{{Items:[{{Slot:0b,components:{{{components}}},id:"minecraft:stick"}}]}}"#)
        };
        let mut tag = parse_snbt(&data(given)).unwrap().0;
        let errors = settle("minecraft:barrel", &mut tag, &reg);
        assert_eq!(snbt(&tag), snbt(&parse_snbt(&data(kept)).unwrap().0));
        assert_eq!(errors.len(), 1, "{given}");
        assert!(errors[0].contains(why), "{}", errors[0]);
    }
}

/// A text's own numbers keep their types.
#[test]
fn a_click_payload_keeps_its_number_types() {
    let line = r#"{text:"a",click_event:{action:"custom",id:"a:b",payload:{n:3L,s:5b}}}"#;
    let given = format!(r#"{{front_text:{{messages:[{line},"","",""]}}}}"#);
    let (tag, errors) = settled("sign", &given);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(snbt(&tag), snbt(&parse_snbt(&given).unwrap().0));
}
