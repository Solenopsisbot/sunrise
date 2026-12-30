use super::*;

fn tag_files(root: &std::path::Path) {
    let tags = root.join("data/demo/tags/enchantment");
    std::fs::create_dir_all(&tags).unwrap();
    std::fs::write(
        tags.join("boosters.json"),
        r#"{"values":["minecraft:sharpness","demo:silence"]}"#,
    )
    .unwrap();
}

#[test]
fn a_reload_binds_enchantment_tags_over_the_admitted_mod_entries() {
    let root = tempfile::tempdir().unwrap();
    tag_files(root.path());
    let tags = bind_loot_enchantment_tags(
        root.path(),
        &sunrise_world::loot::PackOverlay::NONE,
        [
            (
                "minecraft:enchantment",
                "minecraft:sharpness".to_owned(),
                true,
            ),
            ("minecraft:enchantment", "demo:silence".to_owned(), true),
            ("minecraft:item", "demo:unrelated".to_owned(), true),
        ],
    )
    .unwrap();
    assert_eq!(
        tags["demo:boosters"],
        ["minecraft:sharpness", "demo:silence"]
    );
}

#[test]
fn a_refused_enchantment_entry_drops_only_the_tags_that_require_it() {
    let root = tempfile::tempdir().unwrap();
    tag_files(root.path());
    let tags = bind_loot_enchantment_tags(
        root.path(),
        &sunrise_world::loot::PackOverlay::NONE,
        [
            (
                "minecraft:enchantment",
                "minecraft:sharpness".to_owned(),
                true,
            ),
            ("minecraft:enchantment", "demo:silence".to_owned(), false),
        ],
    )
    .unwrap();
    assert!(!tags.contains_key("demo:boosters"));
}

#[test]
fn the_loot_load_gets_enchantment_tags_only_once_they_are_bound() {
    let mut items = Items::empty();
    assert!(
        loot_bound_tags(&items, None)
            .iter()
            .all(|(registry, _)| *registry != "enchantment")
    );
    let reload_bound: sunrise_world::loot::RegistryTags =
        [("demo:boosters".to_owned(), vec!["demo:silence".to_owned()])].into();
    let bound_from_reload = loot_bound_tags(&items, Some(&reload_bound));
    let (_, tags) = bound_from_reload
        .iter()
        .find(|(registry, _)| *registry == "enchantment")
        .expect("reload-bound enchantment tags are handed to the loot load before install_items");
    assert_eq!(tags["demo:boosters"], ["demo:silence"]);

    items.set_tags(
        sunrise_items::items::TagRegistry::Enchantment,
        reload_bound.clone(),
    );
    let bound = loot_bound_tags(&items, None);
    let (_, tags) = bound
        .iter()
        .find(|(registry, _)| *registry == "enchantment")
        .expect("bound enchantment tags are handed to the loot load");
    assert_eq!(tags["demo:boosters"], ["demo:silence"]);
}

/// `ExplorationMapFunction.destination` is a `HolderSet<Structure>`: a pack's structure or structure
/// tag binds in a trade's modifier, and a name the world has no structure for is refused.
#[test]
fn a_trade_map_leads_to_a_pack_structure() {
    let root = tempfile::tempdir().unwrap();
    let files = [
        (
            "worldgen/structure/demo:tower".to_owned(),
            vec![b"{}".to_vec()],
        ),
        (
            "tags/demo:worldgen/structure/towers".to_owned(),
            vec![br#"{"values":["demo:tower"]}"#.to_vec()],
        ),
    ];
    let overlay = sunrise_world::loot::PackOverlay::new(&files);
    let loaded = ["demo:tower", "minecraft:mansion"].map(str::to_owned);
    for holders in [Some(loaded.into()), None] {
        let mut items = Items::empty();
        Arc::make_mut(&mut items.component_registry)
            .by_registry
            .entry("minecraft:worldgen/structure".to_owned())
            .or_default()
            .ids = vec!["minecraft:mansion".to_owned()];
        let structures = install_structure_ids(&mut items, holders, &overlay);
        items
            .bind_registry_tags(
                root.path(),
                &overlay,
                sunrise_items::items::TagRegistry::Structure,
                "worldgen/structure",
                |id| structures.contains(id),
            )
            .unwrap();
        let tags = sunrise_game_data::tags::TagGeneration::bind_with_rows(
            [],
            &sunrise_game_data::tags::TagSources::default(),
        );
        let sources = crate::game::loot_facts::generation_sources(&tags, &items);
        let binds = |destination: &str| {
            let modifier = serde_json::json!({
                "type": "minecraft:exploration_map",
                "destination": destination,
            });
            items
                .loot_generation()
                .bind_modifiers([("demo:map", &modifier)], &sources)
                .is_ok()
        };
        for known in ["demo:tower", "#demo:towers", "minecraft:mansion"] {
            assert!(binds(known), "{known} is loaded");
        }
        for unknown in ["demo:absent", "#demo:absent", "minecraft:absent"] {
            assert!(!binds(unknown), "{unknown} is not loaded");
        }
    }
}
