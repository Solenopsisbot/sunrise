//! Shared holder/context resolution before SlotCollection read or live-write consumption.
use super::Owner;
use serde_json::Value;
use std::collections::BTreeSet;
use sunrise_core::nbt::Tag;
use sunrise_level::datapack::DataStore;
pub(in crate::game) fn id(raw: &str) -> String {
    if raw.contains(':') {
        raw.to_owned()
    } else {
        format!("minecraft:{raw}")
    }
}
/// Canonical slot-source type id, falling back to the raw string when unparseable.
pub(in crate::game) fn source_type_id(source: &Value) -> String {
    let raw = source.get("type").and_then(Value::as_str).unwrap_or("");
    sunrise_game_data::identifier::parse_identifier(raw).unwrap_or_else(|| raw.to_owned())
}
/// Vanilla kind name after canonicalizing the type id.
pub(in crate::game) fn source_kind(source: &Value) -> String {
    let id = source_type_id(source);
    id.strip_prefix("minecraft:")
        .unwrap_or(id.as_str())
        .to_owned()
}
/// Whether an expanded source reads a type vanilla does not define, so that only its stacks exist.
pub(in crate::game) fn has_registered_type(source: &Value) -> bool {
    let any = |terms: &Vec<Value>| terms.iter().any(has_registered_type);
    if let Some(terms) = source.as_array() {
        return any(terms);
    }
    match source_kind(source).as_str() {
        "group" => source["terms"].as_array().is_some_and(any),
        "contents" | "filtered" | "limit_slots" => has_registered_type(&source["slot_source"]),
        "slot_range" | "empty" => false,
        _ => true,
    }
}
/// `LimitSlotSource`'s limit is `Codec.INT`: any number's `Number.intValue()`,
/// so a pack's `2.5` and a command's `2.5d` both select two slots.
pub(in crate::game) fn limit(source: &Value) -> usize {
    let limit = &source["limit"];
    let value = match (limit.as_i64(), limit) {
        (Some(whole), _) => whole as i32,
        // A typed `0b` or `1b`.
        (None, Value::Bool(on)) => i32::from(*on),
        // Java's (int) cast saturates, and NaN becomes 0, as `as` does.
        (None, _) => limit.as_f64().unwrap_or(0.0) as i32,
    };
    usize::try_from(value).unwrap_or(0)
}
/// A typed source as the consumers read it: its filters keep the number types of the NBT they test.
pub(in crate::game) fn typed_source(tag: &Tag) -> Value {
    let value = sunrise_game_data::scoreboard::codec_tag_to_json(tag);
    sunrise_world::loot::with_nbt_text(&value, tag)
}
/// Resolve holders into the existing structured-source representation, preserving
/// ordered terms, duplicate collection visits and each transform's nesting.
pub(in crate::game) fn expand(store: &DataStore, source: &Value) -> Result<Value, String> {
    fn resolve(
        store: &DataStore,
        source: &Value,
        active: &mut BTreeSet<String>, // LOOKUP
    ) -> Result<Value, String> {
        if let Some(name) = source.as_str() {
            if let Some(tag) = name.strip_prefix('#') {
                let names = store.slot_source_tag(&id(tag))?;
                return resolve(
                    store,
                    &Value::Array(names.into_iter().map(Value::String).collect()),
                    active,
                );
            }
            let name = id(name);
            if !active.insert(name.clone()) {
                return Err(format!("Recursive slot source {name}"));
            }
            let result = store
                .slot_sources
                .get(&name)
                .ok_or_else(|| format!("Unknown slot source {name}"))
                .and_then(|s| resolve(store, s, active));
            active.remove(&name);
            return result;
        }
        if let Some(terms) = source.as_array() {
            return terms
                .iter()
                .map(|s| resolve(store, s, active))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array);
        }
        let mut value = source.clone();
        let kind = source_kind(source);
        match kind.as_str() {
            "group" => {
                let terms = &source["terms"];
                // GroupSlotSource's terms are a holder set: a `#tag`, a list,
                // or one holder (compactListCodec), always a list after.
                let terms = match resolve(store, terms, active)? {
                    Value::Array(list) => Value::Array(list),
                    one => Value::Array(vec![one]),
                };
                value["terms"] = terms;
            }
            "contents" | "filtered" | "limit_slots" => {
                value["slot_source"] = resolve(store, &source["slot_source"], active)?
            }
            _ => {}
        }
        Ok(value)
    }
    resolve(store, source, &mut BTreeSet::new())
}
impl crate::game::ServerGame<'_> {
    /// ItemCommands.getSlotsFromProvider binds CONTAINER separately from THIS_ENTITY.
    /// THIS_ENTITY is `CommandSourceStack.getEntity`: the player who typed the command, the
    /// entity `execute as` names, nobody for the console or a function.
    /// Other valid context targets are absent in COMMAND_SLOT_SOURCE, never Player fallbacks.
    pub(in crate::game::server_side) fn slot_source_owner(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        container: &Owner,
        source: &Value,
    ) -> Option<Owner> {
        match source["source"].as_str().unwrap_or("container") {
            "container" => Some(container.clone()),
            "this" => self.source_entity(lp).map(Owner::Entity),
            _ => None,
        }
    }
}

#[cfg(test)]
pub(in crate::game) mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn registered_types_are_found_through_every_nesting() {
        let range = json!({"type":"slot_range","source":"this","slots":"weapon.mainhand"});
        let vanilla = json!([{"type":"minecraft:limit_slots","limit":1,"slot_source":
            {"type":"group","terms":[range, {"type":"empty"}]}}]);
        assert!(!has_registered_type(&vanilla));
        let modded = json!([{"type":"filtered","item_filter":{},"slot_source":
            {"type":"group","terms":[range, {"type":"example:network_slot"}]}}]);
        assert!(has_registered_type(&modded));
    }
    #[test]
    fn referenced_transforms_keep_live_filter_and_limit_nesting() {
        let mut store = DataStore::default();
        store.slot_sources.insert(
            "t:range".into(),
            json!({"type":"slot_range","source":"this","slots":"weapon.mainhand"}),
        );
        store.slot_sources.insert("t:filtered".into(),json!({"type":"filtered","slot_source":"t:range","item_filter":{"items":"minecraft:stone"}}));
        store
            .slot_source_tags
            .insert("t:twice".into(), vec![("t:filtered".into(), true, false)]);
        let source = json!({"type":"limit_slots","limit":1,"slot_source":{"type":"group","terms":["t:filtered","t:filtered"]}});
        let value = expand(&store, &source).unwrap();
        let child = json!({"type":"filtered","slot_source":{"type":"slot_range","source":"this","slots":"weapon.mainhand"},"item_filter":{"items":"minecraft:stone"}});
        assert_eq!(
            value,
            json!({"type":"limit_slots","limit":1,"slot_source":{"type":"group","terms":[child,child]}})
        );
        assert_eq!(expand(&store, &json!("#t:twice")).unwrap(), json!([child]));
        // A group's single holder term is a one-term list, as an inline term is.
        assert_eq!(
            expand(&store, &json!({"type":"group","terms":"t:filtered"})).unwrap(),
            json!({"type":"group","terms":[child]})
        );
        assert_eq!(
            expand(
                &store,
                &json!({"type":"group","terms":{"type":"slot_range","slots":"container.0"}})
            )
            .unwrap(),
            json!({"type":"group","terms":[{"type":"slot_range","slots":"container.0"}]})
        );
        assert!(expand(&store, &json!("t:absent")).is_err());
        store.slot_sources.insert(
            "t:cycle".into(),
            json!({"type":"limit_slots","limit":1,"slot_source":"t:cycle"}),
        );
        assert!(expand(&store, &json!("t:cycle")).is_err());
    }
}
