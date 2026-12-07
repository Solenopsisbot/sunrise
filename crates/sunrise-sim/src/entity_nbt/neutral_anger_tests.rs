use super::*;

/// #2784: a neutral mob's anger survives the save: the anger ends at an
/// absolute game time and the target comes back with it
/// (`NeutralMob.addPersistentAngerSaveData` / `readPersistentAngerSaveData`).
#[test]
fn a_neutral_mobs_anger_survives_the_save() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.local/sunrise-client")
        .join(sunrise_core::VANILLA_VERSION);
    if !root.join("items.json").exists() {
        return;
    }
    let data = crate::mobs::MobTypes::load(&root).unwrap();
    let types: HashMap<String, Arc<MobType>> = data
        .types
        .iter()
        .map(|(k, v)| (k.clone(), Arc::new(v.clone())))
        .collect();
    let mut m = Mob::new(
        1,
        types["minecraft:wolf"].clone(),
        Vec3::new(0.0, 64.0, 0.0),
        0.0,
    );
    m.extra.anger = 400;
    m.extra.anger_end = 3000;
    m.extra.angry_at = Some(crate::mobs::Who::Player);
    let tag = mob_to_nbt(&m, [1, 2, 3, 4], None, None, |_| None, &Default::default());
    assert_eq!(number(tag.get("anger_end_time")), Some(3000));
    assert!(tag.get("angry_at").is_some());
    let back = mob_from_nbt(&tag, &types, 2, None).unwrap();
    assert_eq!(back.extra.anger_end, 3000);
    assert_eq!(back.extra.angry_at, Some(crate::mobs::Who::Player));
    // An iron golem angry at a monster: the target's UUID comes back as
    // anger at a mob (not at every player under universal_anger), and is
    // written back as it was read.
    let mut golem = Mob::new(4, types["minecraft:iron_golem"].clone(), Vec3::ZERO, 0.0);
    golem.extra.anger = 400;
    golem.extra.anger_end = 3000;
    let mut raw = mob_to_nbt(
        &golem,
        [1, 2, 3, 6],
        None,
        None,
        |_| None,
        &Default::default(),
    );
    if let Tag::Compound(map) = &mut raw {
        map.insert("angry_at".into(), Tag::IntArray(vec![9, 8, 7, 6]));
    }
    let back = mob_from_nbt(&raw, &types, 5, None).unwrap();
    assert_eq!(back.extra.angry_at, Some(crate::mobs::Who::Mob(0)));
    let again = mob_to_nbt(
        &back,
        [1, 2, 3, 6],
        Some(&raw),
        None,
        |_| None,
        &Default::default(),
    );
    assert_eq!(
        crate::save::uuid_from_tag(again.get("angry_at")),
        Some([9, 8, 7, 6])
    );
    // Once the anger is over (`stopBeingAngry`), the loaded target goes.
    let mut calm = back.clone();
    calm.extra.angry_at = None;
    let again = mob_to_nbt(
        &calm,
        [1, 2, 3, 6],
        Some(&raw),
        None,
        |_| None,
        &Default::default(),
    );
    assert!(again.get("angry_at").is_none());
    // A mob that is no NeutralMob writes no anger.
    let pig = Mob::new(3, types["minecraft:pig"].clone(), Vec3::ZERO, 0.0);
    let tag = mob_to_nbt(
        &pig,
        [1, 2, 3, 5],
        None,
        None,
        |_| None,
        &Default::default(),
    );
    assert!(tag.get("anger_end_time").is_none());
    // The anger that is left when the mob comes back.
    assert_eq!(crate::mobs::anger_left(3000, 1000), 2000);
    assert_eq!(crate::mobs::anger_left(3000, 4000), 0);
}

/// #7954: dropped/renamed 26.3 mob keys are not saved back, while replacements and custom data stay.
#[test]
fn a_mobs_old_keys_are_not_saved_again() {
    use crate::mobs::Species as S;
    for (id, species, old, now) in [
        ("minecraft:vex", S::Vex, "LifeTicks", None),
        ("minecraft:phantom", S::Phantom, "Size", Some("size")),
        ("minecraft:pig", S::Pig, "Saddle", None),
        ("minecraft:strider", S::Strider, "Saddle", None),
        (
            "minecraft:wolf",
            S::Wolf,
            "AngerTime",
            Some("anger_end_time"),
        ),
        (
            "minecraft:zombified_piglin",
            S::ZombifiedPiglin,
            "AngerTime",
            Some("anger_end_time"),
        ),
        (
            "minecraft:enderman",
            S::Enderman,
            "AngerTime",
            Some("anger_end_time"),
        ),
        (
            "minecraft:polar_bear",
            S::PolarBear,
            "AngerTime",
            Some("anger_end_time"),
        ),
        (
            "minecraft:iron_golem",
            S::IronGolem,
            "AngerTime",
            Some("anger_end_time"),
        ),
        ("minecraft:bee", S::Bee, "AngerTime", Some("anger_end_time")),
        ("minecraft:frog", S::Frog, "Variant", None),
    ] {
        let mut kind = (*crate::mobs::sensor_scan_tests::kind()).clone();
        kind.id = id.into();
        kind.species = species;
        let mob = Mob::new(1, Arc::new(kind), Vec3::ZERO, 0.0);
        let raw = Tag::compound([
            (old, Tag::Int(0)),
            ("data", Tag::compound([("k", Tag::Int(1))])),
        ]);
        let saved = mob_to_nbt(
            &mob,
            [1, 2, 3, 4],
            Some(&raw),
            None,
            |_| None,
            &Default::default(),
        );
        assert!(saved.get(old).is_none(), "{id} {old}");
        assert!(saved.get("data").is_some(), "{id} keeps its custom data");
        if let Some(now) = now {
            assert!(saved.get(now).is_some(), "{id} {now}");
        }
    }
}
