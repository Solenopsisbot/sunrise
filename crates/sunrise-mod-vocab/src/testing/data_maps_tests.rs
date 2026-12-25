//! A fake host answers a registry's data maps from the entries a test seeded.
use crate::testing::FakeHost;
use crate::{DataMap, DataMapError, ItemKey, Tag, data_map_entries, data_map_value};

/// `test:emc`: an item's EMC value, as the map's registered type reads it.
struct Emc;
impl DataMap for Emc {
    type Entry = ItemKey;
    type Value = i64;
    fn id(&self) -> &str {
        "test:emc"
    }
    fn decode(&self, value: &Tag) -> Option<i64> {
        match value {
            Tag::Int(value) => Some(i64::from(*value)),
            Tag::Long(value) => Some(*value),
            _ => None,
        }
    }
}

#[test]
fn a_fake_host_answers_a_seeded_data_map() {
    let mut host = FakeHost::new();
    // Nothing seeded: no publication, as before a world's data loads.
    assert_eq!(
        data_map_value(&host, "minecraft:item", "minecraft:coal", "test:emc"),
        Err(DataMapError::Unavailable)
    );

    host.data_maps.set(
        "minecraft:item",
        "test:emc",
        &[
            ("minecraft:stick", Tag::String("ten".into())),
            ("minecraft:coal", Tag::Int(10)),
        ],
    );
    host.data_maps.set(
        "minecraft:item",
        "test:fuel",
        &[("minecraft:coal", Tag::Int(1600))],
    );

    // A value; the same entry written without a namespace; an entry the map leaves out.
    assert_eq!(
        data_map_value(&host, "minecraft:item", "minecraft:coal", "test:emc"),
        Ok(Some(&Tag::Int(10)))
    );
    assert_eq!(
        data_map_value(&host, "minecraft:item", "coal", "test:emc"),
        Ok(Some(&Tag::Int(10)))
    );
    assert_eq!(
        data_map_value(&host, "minecraft:item", "minecraft:dirt", "test:emc"),
        Ok(None)
    );
    // A map the host does not hold is an error, not an empty map.
    assert_eq!(
        data_map_entries(&host, "minecraft:item", "test:missing"),
        Err(DataMapError::UnknownType)
    );
    assert_eq!(
        data_map_entries(&host, "minecraft:block", "test:emc"),
        Err(DataMapError::UnknownType)
    );

    // Entries come back in id order, and the typed read decodes each row through the map.
    let ids: Vec<_> = data_map_entries(&host, "minecraft:item", "test:emc")
        .unwrap()
        .iter()
        .map(|(id, _)| id.as_str())
        .collect();
    assert_eq!(ids, ["minecraft:coal", "minecraft:stick"]);
    let decoded: Vec<_> = Emc.entries(&host).unwrap().collect();
    assert_eq!(
        decoded,
        [
            ("minecraft:coal", Ok(10)),
            ("minecraft:stick", Err(DataMapError::Undecodable)),
        ]
    );

    // Seeding a map again replaces what it answered.
    host.data_maps.set(
        "minecraft:item",
        "test:emc",
        &[("minecraft:coal", Tag::Int(11))],
    );
    assert_eq!(
        data_map_value(&host, "minecraft:item", "minecraft:coal", "test:emc"),
        Ok(Some(&Tag::Int(11)))
    );
    assert_eq!(
        data_map_value(&host, "minecraft:item", "minecraft:stick", "test:emc"),
        Ok(None)
    );
}
