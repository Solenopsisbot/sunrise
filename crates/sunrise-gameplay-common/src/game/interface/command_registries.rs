//! The command registries the game keeps in step with what the world's content and data
//! packs define, outside the one-time build in `chat.rs`.
use crate::game::chat_common::TimeMarker;
use crate::game::clocks::{ClockLayout, WorldClocks, same_clock_names};
use std::collections::BTreeMap;
use sunrise_command::Registries;

/// Extracts every timeline's `(clock, period)` and every clock's time markers from the world's
/// `minecraft:timeline` table (`ServerClockManager.init`).
pub fn timelines_and_markers(
    table: &sunrise_level::environment::TimelineTable,
) -> (
    BTreeMap<String, (String, Option<i64>)>,
    BTreeMap<(String, String), TimeMarker>,
) {
    let mut timelines = BTreeMap::new(); // LOOKUP
    let mut markers = BTreeMap::new(); // LOOKUP; ORDER-FREE: inserts into sorted maps
    for (id, timeline) in &table.timelines {
        let period = timeline.period.map(i64::from);
        timelines.insert(id.clone(), (timeline.clock.clone(), period));
        for (marker_id, info) in &timeline.time_markers {
            markers.insert(
                (timeline.clock.clone(), marker_id.clone()),
                TimeMarker {
                    ticks: i64::from(info.ticks),
                    period,
                    show: info.show_in_commands,
                },
            );
        }
    }
    (timelines, markers)
}

/// Adds the entries mods registered to the built-in registries an export lists for the game alone,
/// so that commands know them and data that names them is kept. Each list stays sorted.
pub fn add_mod_entries(registries: &mut Registries) {
    let components = sunrise_protocol::item::custom::entries().map(|(_, name)| name.to_owned());
    let attributes = mod_api::__private::attribute_declarations().iter();
    let consume_effects = sunrise_world::component_value::consume_effects::entries();
    let block_entities = sunrise_game_data::block_entity_types::current().into_iter();
    let decorations = sunrise_sim::map_decoration_types::registered().ids();
    let added: [(&str, Vec<String>); 5] = [
        ("minecraft:data_component_type", components.collect()),
        (
            "minecraft:attribute",
            attributes.map(|declared| declared.id.clone()).collect(),
        ),
        (
            "minecraft:consume_effect_type",
            consume_effects.map(|(name, _)| name.to_string()).collect(),
        ),
        (
            "minecraft:block_entity_type",
            block_entities
                .flat_map(|types| types.names().map(str::to_owned))
                .collect(),
        ),
        (
            "minecraft:map_decoration_type",
            decorations.map(str::to_owned).collect(),
        ),
    ];
    for (registry, names) in added {
        // Only an exported entry, so that a new one hides no ids.
        if let Some(entry) = registries.by_registry.get_mut(registry) {
            entry.ids.extend(names);
            entry.ids.sort_unstable();
            entry.ids.dedup();
        }
    }
}

pub trait CommandRegistriesGameExt1<'__sg>: crate::game::SideGame<'__sg> {
    /// Active `minecraft:timeline` and `minecraft:world_clock` snapshot for `/time` commands
    /// and `wake_time` (`ServerClockManager.init`, `TimeCommand`).
    /// A client without the world's tables (the window of a single-player or multiplayer
    /// session) takes the server's synchronized `minecraft:timeline` and `minecraft:world_clock`
    /// entries.
    fn sync_timeline_registries(&mut self) {
        let synced;
        let table = if let Some(tables) = self.side_world_tables() {
            &tables.timelines
        } else if let Some(remote) = self.side_remote_synced_timelines() {
            synced = remote;
            &synced
        } else {
            synced = Default::default();
            &synced
        };
        let (timelines, markers) = timelines_and_markers(table);
        let on_server = self.side_world_tables().is_some();
        let mut clocks: Vec<String> = if let Some(tables) = self.side_world_tables() {
            tables
                .packed_registries
                .entries()
                .filter(|(registry, _, admitted)| *registry == "minecraft:world_clock" && *admitted)
                .map(|(_, id, _)| id)
                .collect()
        } else {
            self.side_remote_world_clock_ids().unwrap_or_default()
        };
        let remote_default =
            crate::game::side_ops::world::SideOps::side_remote_dimension_context(self.side_state())
                .and_then(|(_, facts)| facts.and_then(|f| f.default_clock.clone()));
        clocks.sort();
        clocks.dedup();
        let common = self.common_mut();
        common.ui.timelines = timelines;
        common.ui.markers = markers;
        let reg = &mut common.ui.registries;
        let timeline_ids: Vec<String> = common.ui.timelines.keys().cloned().collect(); // ORDER-FREE: sorted keys
        reg.timelines.clone_from(&timeline_ids);
        reg.by_registry
            .entry("minecraft:timeline".into())
            .or_default()
            .ids = timeline_ids;
        let mut command_markers: Vec<String> = common
            .ui
            .markers
            .iter()
            .filter(|(_, m)| m.show)
            .map(|((_, marker), _)| marker.clone())
            .collect();
        command_markers.sort();
        command_markers.dedup();
        reg.time_markers = command_markers;
        reg.clocks = clocks;
        reg.by_registry
            .entry("minecraft:world_clock".into())
            .or_default()
            .ids
            .clone_from(&reg.clocks);
        if on_server {
            let layout = common.ui.clocks.layout();
            let uncovered: Vec<&str> = common
                .ui
                .registries
                .clocks
                .iter()
                .map(String::as_str)
                .filter(|name| layout.resolve(name).is_none())
                .collect();
            if !uncovered.is_empty() {
                log::error!("the frozen clock layout lacks registry clocks: {uncovered:?}");
                debug_assert!(
                    false,
                    "the registry clocks are covered by the frozen layout"
                );
            }
        } else {
            let names = common
                .ui
                .registries
                .clocks
                .iter()
                .map(String::as_str)
                .chain(remote_default.as_deref())
                .filter(|name| !name.is_empty())
                .map(Box::<str>::from);
            let layout = ClockLayout::new(names);
            if !same_clock_names(common.ui.clocks.layout(), &layout) {
                common.ui.clocks = WorldClocks::new(layout);
            }
        }
    }

    /// Active enchantment registry snapshot for command codecs and completions.
    /// Replace both ID views and the world's tags; keep the existing registry tags intact.
    fn sync_enchantment_registries(&mut self) {
        let definitions = self.active_enchantment_definitions();
        let ids: Vec<String> = definitions
            .list
            .iter()
            .map(|entry| entry.id.to_string())
            .collect();
        let names = definitions
            .list
            .iter()
            .map(|entry| (entry.id.to_string(), entry.description.clone()))
            .collect();
        let mut tags: Vec<String> = definitions.tags.keys().cloned().collect(); // ORDER-FREE: sorted below
        tags.sort();
        let registries = &mut self.common_mut().ui.registries;
        registries.set_enchantment_ids(ids);
        registries.enchantment_names = names;
        registries.enchantment_tags = Some(tags);
    }

    /// The registries a world's packs add to (trims, songs, banner patterns and the like): ids and tags as this world has them,
    /// replaced whole, so another world's entries don't stay. Timelines, clocks and enchantments have their own tables, and the
    /// game tests, which mods register too, stay as the world opened with them.
    fn sync_pack_registries(&mut self) {
        let Some(tables) = self.side_world_tables() else {
            return;
        };
        let (ids, tags) = (
            tables.packed_registries.whole_ids(),
            tables.pack_tags.clone(),
        );
        let registries = &mut self.common_mut().ui.registries.by_registry;
        // ORDER-FREE: keyed inserts into a BTreeMap
        for (registry, ids) in ids {
            if !matches!(
                registry,
                "minecraft:enchantment"
                    | "minecraft:timeline"
                    | "minecraft:world_clock"
                    | "minecraft:test_instance"
                    | "minecraft:test_environment"
            ) {
                registries.entry(registry.to_owned()).or_default().ids = ids;
            }
        }
        for registry in crate::game::WorldTables::PACK_TAG_REGISTRIES {
            // Only an exported entry, so that a new empty one hides no ids.
            let Some(entry) = registries.get_mut(&format!("minecraft:{registry}")) else {
                continue;
            };
            if let Some(tags) = tags.get(registry) {
                entry.tags = tags.keys().cloned().collect(); // ORDER-FREE: sorted below
                entry.tags.sort_unstable();
            }
        }
    }

    /// `ResourceOrIdArgument`'s loot tables from the active item tables.
    fn sync_loot_table_ids(&mut self) {
        let mut ids: Vec<String> = self.items().loot_table_ids().map(str::to_owned).collect();
        ids.sort();
        if let Some(entry) = self
            .ui
            .registries
            .by_registry
            .get_mut("minecraft:loot_table")
        {
            entry.ids.clone_from(&ids);
        }
        self.ui.registries.loot_tables = ids;
    }

    /// Item, block, entity type and damage type tags bound into command registries from the
    /// active tables.
    fn sync_pack_tag_ids(&mut self) {
        fn sorted<'a>(tags: impl Iterator<Item = &'a str>) -> Vec<String> {
            let mut out: Vec<String> = tags.map(sunrise_command::args::normalize).collect();
            out.sort();
            out
        }
        let items = self.items();
        let item_tags = sorted(items.item_tags.keys().map(String::as_str));
        let block_tags = sorted(items.block_tags.keys().map(String::as_str));
        let entity_tags = sorted(items.entity_type_tags.members().keys().map(String::as_str));
        let damage_tags = sorted(self.health_resources.damage.tags());
        let reg = &mut self.ui.registries;
        reg.item_tags.clone_from(&item_tags);
        reg.block_tags.clone_from(&block_tags);
        // Only update exported registry entries so a new empty entry does not hide item ids.
        for (registry, tags) in [
            ("minecraft:item", item_tags),
            ("minecraft:block", block_tags),
            ("minecraft:entity_type", entity_tags),
            ("minecraft:damage_type", damage_tags),
        ] {
            if let Some(entry) = reg.by_registry.get_mut(registry) {
                entry.tags = tags;
            }
        }
    }
}
impl<'__sg, G: crate::game::SideGame<'__sg>> CommandRegistriesGameExt1<'__sg> for G {}

use crate::game::side_ops::tables::TablesSideGameExt as _;
use crate::game::tables::GameItems as _;

use crate::game::tables::WorldTablesExt as _;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use sunrise_level::environment::TimelineTable;
    use sunrise_world::environment_timeline::Timeline;

    /// What a mod registered is known by its id, so a block's data that names it loses nothing.
    #[test]
    fn a_mods_own_entries_are_kept_in_block_data() {
        use sunrise_game_data::block_entity_types::{BlockEntityTypes, scope};
        struct Reach;
        #[mod_api::__subscriptions]
        impl mod_api::Hooks for Reach {
            fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
                let positive = mod_api::Sentiment::Positive;
                r.declare_attribute(
                    "demo:reach",
                    1.0,
                    0.0,
                    9.0,
                    true,
                    positive,
                    Default::default(),
                )
                .unwrap();
            }
        }
        let mods: mod_api::Mods = vec![mod_api::ModEntry::new("demo", Box::new(Reach))].into();
        mod_platform::testing::with_registered_mods(mods, || {
            let names = ["minecraft:barrel", "demo:press"].map(String::from);
            let _types = scope(BlockEntityTypes::new(BTreeMap::new(), names.to_vec(), names));
            let camp = mod_api::MapDecorationType {
                id: "demo:camp".into(),
                sprite: "demo:gui/camp".into(),
                show_on_item_frame: true,
            };
            sunrise_sim::map_decoration_types::register(vec![camp], |_| false);
            let export = serde_json::json!({"by_registry": {
                "minecraft:attribute": {"ids": ["minecraft:armor"], "tags": []},
                "minecraft:block_entity_type": {"ids": ["minecraft:barrel"], "tags": []},
                "minecraft:data_component_type": {"ids": [
                    "minecraft:attribute_modifiers", "minecraft:block_entity_data",
                    "minecraft:map_decorations"
                ], "tags": []},
                "minecraft:item": {"ids": ["minecraft:stick"], "tags": []},
                "minecraft:map_decoration_type": {"ids": ["minecraft:red_x"], "tags": []},
            }});
            let mut registries = Registries::from_export(&export);
            let given = r#"{Items:[{Slot:0b,components:{"minecraft:attribute_modifiers":[{amount:1.0d,id:"demo:a",operation:"add_value",type:"demo:reach"}],"minecraft:block_entity_data":{id:"demo:press",n:1},"minecraft:map_decorations":{base:{rotation:0.0f,type:"demo:camp",x:1.0d,z:2.0d}}},id:"minecraft:stick"}]}"#;
            let given = sunrise_core::nbt::parse_snbt(given).unwrap().0;
            let settled = |registries: &Registries| {
                let mut tag = given.clone();
                let errors =
                    sunrise_command::block_fields::settle("minecraft:barrel", &mut tag, registries);
                (tag == given, errors.len())
            };
            assert_eq!(
                settled(&registries),
                (false, 1),
                "the export alone lists none of them"
            );
            add_mod_entries(&mut registries);
            assert_eq!(settled(&registries), (true, 0));
        })
        .unwrap();
    }

    #[test]
    fn pack_timeline_markers_bind_to_their_clocks_and_appear_in_time_commands() {
        let day = Timeline::parse(&serde_json::json!({
            "clock": "minecraft:overworld",
            "period_ticks": 24000,
            "time_markers": {
                "minecraft:noon": 6000,
                "minecraft:night": {"ticks": 13000, "show_in_commands": true}
            }
        }))
        .unwrap();
        let festival = Timeline::parse(&serde_json::json!({
            "clock": "minecraft:overworld",
            "period_ticks": 24000,
            "time_markers": {
                "demo:festival_start": {"ticks": 3000, "show_in_commands": true}
            }
        }))
        .unwrap();
        let lunar = Timeline::parse(&serde_json::json!({
            "clock": "demo:moon",
            "period_ticks": 12000,
            "time_markers": {
                "demo:eclipse": {"ticks": 6000, "show_in_commands": true}
            }
        }))
        .unwrap();
        let table = TimelineTable {
            timelines: BTreeMap::from([
                ("minecraft:day".into(), Arc::new(day)),
                ("demo:festival".into(), Arc::new(festival)),
                ("demo:lunar".into(), Arc::new(lunar)),
            ]),
            tags: BTreeMap::new(),
        };
        let (timelines, markers) = timelines_and_markers(&table);
        assert_eq!(
            timelines.get("demo:festival"),
            Some(&("minecraft:overworld".to_owned(), Some(24000)))
        );
        assert_eq!(
            timelines.get("demo:lunar"),
            Some(&("demo:moon".to_owned(), Some(12000)))
        );
        assert_eq!(
            markers
                .get(&("minecraft:overworld".into(), "demo:festival_start".into()))
                .map(|m| (m.ticks, m.period, m.show)),
            Some((3000, Some(24000), true))
        );
        assert_eq!(
            markers
                .get(&("demo:moon".into(), "demo:eclipse".into()))
                .map(|m| (m.ticks, m.period, m.show)),
            Some((6000, Some(12000), true))
        );
        let mut command_markers: Vec<String> = markers
            .iter()
            .filter(|(_, m)| m.show)
            .map(|((_, marker), _)| marker.clone())
            .collect();
        command_markers.sort();
        command_markers.dedup();
        assert_eq!(
            command_markers,
            vec!["demo:eclipse", "demo:festival_start", "minecraft:night"]
        );
    }
}
