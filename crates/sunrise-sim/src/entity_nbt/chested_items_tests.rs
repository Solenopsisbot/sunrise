use super::*;
use crate::mobs::Species;

/// `AbstractChestedHorse.addAdditionalSaveData`: `Items` is there whenever the animal has a chest.
/// The chest comes after the load, as a dispenser or a player puts it: a loaded one fills the slots.
#[test]
fn an_empty_chest_still_saves_its_list() {
    for (name, species, chest) in [
        ("donkey", Species::Donkey, true),
        ("mule", Species::Mule, true),
        ("llama", Species::Llama, true),
        ("trader_llama", Species::TraderLlama, true),
        ("donkey", Species::Donkey, false),
        ("horse", Species::Horse, false),
    ] {
        let mut kind = crate::mobs::sensor_scan_tests::kind();
        let def = Arc::make_mut(&mut kind);
        def.id = format!("minecraft:{name}");
        def.species = species;
        let types = [(def.id.clone(), kind)].into();
        let raw = Tag::compound([
            ("id", string(&format!("minecraft:{name}"))),
            ("Pos", doubles(&[1.5, 200.0, 1.5])),
        ]);
        let (base, mob, mut synced) = mob_from_nbt(&raw, &types, 7, None).unwrap();
        assert!(mob.extra.items.is_empty(), "{name}");
        if chest {
            assert!(synced.species_mut().unwrap().set_chested(true), "{name}");
        }
        for source in [None, Some(&raw)] {
            let saved = mob_to_nbt(
                &mob,
                &base,
                synced.read(),
                source,
                None,
                |_| None,
                &Default::default(),
            );
            let expected = chest.then(|| Tag::List(vec![]));
            assert_eq!(saved.get("Items"), expected.as_ref(), "{name}, {chest}");
        }
    }
}

/// Horses, zombie and skeleton horses and camels have no chest: what a compound says of one is not read or saved.
#[test]
fn an_animal_without_a_chest_saves_none() {
    for (name, species) in [
        ("horse", Species::Horse),
        ("zombie_horse", Species::ZombieHorse),
        ("skeleton_horse", Species::SkeletonHorse),
        ("camel", Species::Camel),
        ("camel_husk", Species::CamelHusk),
    ] {
        let mut kind = crate::mobs::sensor_scan_tests::kind();
        let def = Arc::make_mut(&mut kind);
        def.id = format!("minecraft:{name}");
        def.species = species;
        let types = [(def.id.clone(), kind)].into();
        let raw = Tag::compound([
            ("id", string(&format!("minecraft:{name}"))),
            ("Pos", doubles(&[1.5, 200.0, 1.5])),
            ("ChestedHorse", Tag::Byte(1)),
            ("Items", Tag::List(vec![])),
        ]);
        let (base, mob, synced) = mob_from_nbt(&raw, &types, 7, None).unwrap();
        assert_ne!(
            synced.read().species().and_then(|s| s.chested()),
            Some(true),
            "{name}"
        );
        let saved = mob_to_nbt(
            &mob,
            &base,
            synced.read(),
            Some(&raw),
            None,
            |_| None,
            &Default::default(),
        );
        assert_eq!(saved.get("ChestedHorse"), None, "{name}");
        assert_eq!(saved.get("Items"), None, "{name}");
    }
}
