//! `Mob.readAdditionalSaveData`'s `drop_chances`: `DropChances.CODEC` takes any NBT number.
use super::*;
use crate::mobs::{Species, drops, sensor_scan_tests::kind};

fn load_tag(tag: &Tag) -> [f32; 8] {
    let mut pig = (*kind()).clone();
    pig.id = "minecraft:pig".into();
    pig.species = Species::Pig;
    let types = HashMap::from([(pig.id.clone(), Arc::new(pig))]);
    let (_, mob, _) = mob_from_nbt(tag, &types, 7, None).unwrap();
    drops::SLOTS.map(|slot| drops::drop_chance(&mob, slot))
}

fn load(chances: &str) -> [f32; 8] {
    let snbt = format!("{{id:\"minecraft:pig\",drop_chances:{chances}}}");
    load_tag(&sunrise_core::nbt::parse_snbt(&snbt).unwrap().0)
}

const D: f32 = drops::DEFAULT_DROP_CHANCE;

#[test]
fn every_numeric_type_is_a_chance() {
    assert_eq!(
        load("{mainhand:2b,offhand:3s,feet:4,legs:5l,chest:0.5f,head:0.25d,body:0,saddle:2.0}"),
        [2.0, 3.0, 4.0, 5.0, 0.5, 0.25, 0.0, 2.0]
    );
}

// `-0.0f` is `+0.0` once it is a tag; `-1.0e-50d` narrows to a float `-0.0`, which is below 0.
#[test]
fn a_rejected_entry_keeps_the_others() {
    assert_eq!(
        load(
            "{mainhand:-1,offhand:-0.0f,feet:\"2\",legs:[1],chest:1.0e300d,head:{},body:2.0d,saddle:-1.0e-50d,nose:1.0f}"
        ),
        [D, 0.0, D, D, D, D, 2.0, D]
    );
}

#[test]
fn a_value_that_is_not_a_map_is_every_default() {
    for value in ["5", "\"x\"", "[1.0f]", "{}"] {
        assert_eq!(load(value), [D; 8], "{value}");
    }
}

#[test]
fn not_a_finite_float_is_rejected() {
    for value in [f32::NAN, -f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let tag = Tag::compound([
            ("id", Tag::String("minecraft:pig".into())),
            (
                "drop_chances",
                Tag::compound([("saddle", Tag::Float(value.to_bits()))]),
            ),
        ]);
        assert_eq!(load_tag(&tag), [D; 8], "{value}");
    }
}

fn problems(chances: &str) -> Vec<String> {
    let mut problems = read_drop_chances(&sunrise_core::nbt::parse_snbt(chances).unwrap().0).1;
    problems.sort();
    problems
}

#[test]
fn every_rejected_entry_is_reported_with_its_key_and_value() {
    assert_eq!(
        problems("{mainhand:-1,feet:\"2\",head:0.5f,nose:1.0f}"),
        [
            "not a non-negative float: \"feet\": \"2\"",
            "not a non-negative float: \"mainhand\": -1",
            "unknown equipment slot: \"nose\": 1.0f",
        ]
    );
    assert_eq!(problems("5"), ["not a map: 5"]);
    for valid in ["{}", "{mainhand:2b,saddle:0.0f}"] {
        assert_eq!(problems(valid), [""; 0], "{valid}");
    }
}
