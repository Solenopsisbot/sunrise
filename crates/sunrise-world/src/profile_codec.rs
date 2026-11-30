//! `ExtraCodecs.PROPERTY_MAP` and `UUIDUtil.CODEC` over NBT and JSON.
//!
//! These are the profile codecs `ResolvableProfile` (a skull's `profile` tag,
//! an item's `minecraft:profile` component and a text `player` object) and
//! `ExtraCodecs.STORED_GAME_PROFILE` use. They live here, below the gameplay
//! crates, so the skull block entity, the persistent component codec and the
//! JSON text codec read a profile the same way.
//!
//! Both decoders model DataFixerUpper's `DataResult`s: they return the value
//! the codec keeps together with a `complete` flag that is false for an error
//! that still carries a partial value. `ExtraCodecs.PROPERTY_MAP` keeps the
//! properties an error drops; `Util.fixedSize` keeps the first four words of a
//! longer UUID stream. Callers that accept only a whole result check the flag.

use serde_json::{Map, Value as JsonValue};
use sunrise_core::nbt::Tag;

/// `ExtraCodecs.MAX_PROPERTIES`: a property map holds at most 16 properties.
pub const MAX_PROFILE_PROPERTIES: usize = 16;
/// `ExtraCodecs.MAX_PROPERTY_NAME_LENGTH`, in UTF-16 units.
pub const MAX_PROPERTY_NAME_LENGTH: usize = 64;
/// `ExtraCodecs.MAX_PROPERTY_VALUE_LENGTH`, in UTF-16 units.
pub const MAX_PROPERTY_VALUE_LENGTH: usize = 32767;
/// `ExtraCodecs.MAX_PROPERTY_SIGNATURE_LENGTH`, in UTF-16 units.
pub const MAX_PROPERTY_SIGNATURE_LENGTH: usize = 1024;

/// One profile property as [`property_map_nbt`] reads it, borrowed from the
/// NBT: an `ExtraCodecs.PROPERTY` record, or one value of an old map name
/// (unsigned).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfilePropertyNbt<'a> {
    pub name: &'a sunrise_core::nbt::JavaString,
    pub value: &'a sunrise_core::nbt::JavaString,
    pub signature: Option<&'a sunrise_core::nbt::JavaString>,
}

/// `ExtraCodecs.PROPERTY_MAP` on a profile's `properties` NBT: the
/// properties it keeps, in `PropertyMap` order, and whether it decoded
/// without error (`DataResult.Success`). When it did not, the properties are
/// the error's partial value.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PropertyMapNbt<'a> {
    pub properties: Vec<ProfilePropertyNbt<'a>>,
    pub complete: bool,
}
impl<'a> PropertyMapNbt<'a> {
    /// `PropertyMap.EMPTY`: no properties, decoded without error.
    pub fn empty() -> Self {
        Self {
            properties: Vec::new(),
            complete: true,
        }
    }
}

/// `ExtraCodecs.PROPERTY_MAP` (`Codec.either` of the old unsigned map and the
/// property list) on a profile's `properties` NBT, with DataFixerUpper's
/// partial results. `None` when the result is an error with no partial value.
///
/// - A compound is the map form (`unboundedMap(STRING, STRING.listOf())`, the
///   map validated to at most 16 names). `BaseMapCodec.decode` drops a name
///   whose value is not a list and keeps the rest; a value list keeps its
///   strings and drops its other elements (`ListCodec`). Names with empty
///   lists count toward the 16. Over 16 kept names is an error with no
///   partial value. The map form checks no string lengths.
/// - A list or a typed array is the list form (`PROPERTY.sizeLimitedListOf(16)`):
///   `ListCodec.DecoderState` decodes elements until 16 are kept, skipping the
///   rest, and drops an element that is not a `{name, value}` compound within
///   the `ExtraCodecs.PROPERTY` lengths (name 64, value 32767). A `signature`
///   over 1024 or not a string leaves the property unsigned: the strict
///   optional field's partial value. More than 16 elements is an error that
///   keeps the first 16 decoded. A typed array's elements are numbers, never
///   a property, so an empty one is an empty list.
/// - Anything else is an error with no partial value.
///
/// Allocates the kept properties: decode once, when the profile is loaded.
pub fn property_map_nbt(properties: &Tag) -> Option<PropertyMapNbt<'_>> {
    let mut out = PropertyMapNbt {
        properties: Vec::new(),
        complete: true,
    };
    match properties {
        Tag::Compound(map) => {
            let mut names = 0;
            for (name, values) in map.iter() {
                let values: &[Tag] = match values {
                    Tag::List(values) => values,
                    Tag::ByteArray(a) => numbers_as_list(a.is_empty(), &mut out.complete),
                    Tag::IntArray(a) => numbers_as_list(a.is_empty(), &mut out.complete),
                    Tag::LongArray(a) => numbers_as_list(a.is_empty(), &mut out.complete),
                    // Any other tag: `NbtOps.getList` error, no partial value.
                    _ => {
                        out.complete = false;
                        continue;
                    }
                };
                names += 1;
                for value in values {
                    match value {
                        Tag::String(value) => out.properties.push(ProfilePropertyNbt {
                            name,
                            value,
                            signature: None,
                        }),
                        // Any other tag: `NbtOps.getStringValue` error, no partial value.
                        _ => out.complete = false,
                    }
                }
            }
            (names <= MAX_PROFILE_PROPERTIES).then_some(out)
        }
        Tag::List(list) => {
            for element in list {
                if out.properties.len() == MAX_PROFILE_PROPERTIES {
                    break;
                }
                match property_nbt(element) {
                    Some((property, complete)) => {
                        out.properties.push(property);
                        out.complete &= complete;
                    }
                    None => out.complete = false,
                }
            }
            out.complete &= list.len() <= MAX_PROFILE_PROPERTIES;
            Some(out)
        }
        Tag::ByteArray(a) => {
            numbers_as_list(a.is_empty(), &mut out.complete);
            Some(out)
        }
        Tag::IntArray(a) => {
            numbers_as_list(a.is_empty(), &mut out.complete);
            Some(out)
        }
        Tag::LongArray(a) => {
            numbers_as_list(a.is_empty(), &mut out.complete);
            Some(out)
        }
        // Any other tag: `NbtOps.getMap` and `getList` errors, no partial value.
        _ => None,
    }
}

/// A typed array read as a list of strings or properties (`NbtOps.getList`):
/// its elements are numbers, so each one is dropped as an error and the list
/// keeps none.
fn numbers_as_list(empty: bool, complete: &mut bool) -> &'static [Tag] {
    *complete &= empty;
    &[]
}

/// `ExtraCodecs.PROPERTY` on one list element: the property and whether it
/// decoded without error, or `None` when the error has no partial value.
fn property_nbt(element: &Tag) -> Option<(ProfilePropertyNbt<'_>, bool)> {
    use sunrise_core::nbt::JavaString;
    /// `Codec.sizeLimitedString(max)`, in UTF-16 units.
    fn text<'a>(element: &'a Tag, key: &str, max: usize) -> Option<&'a JavaString> {
        match element.get(key) {
            Some(Tag::String(s)) if s.0.len() <= max => Some(s),
            // Absent, any other tag, or too long: an error with no partial value.
            _ => None,
        }
    }
    let name = text(element, "name", MAX_PROPERTY_NAME_LENGTH)?;
    let value = text(element, "value", MAX_PROPERTY_VALUE_LENGTH)?;
    // `optionalFieldOf` is strict: a bad signature is an error whose partial
    // value is no signature.
    let signature = text(element, "signature", MAX_PROPERTY_SIGNATURE_LENGTH);
    let complete = element.get("signature").is_none() || signature.is_some();
    Some((
        ProfilePropertyNbt {
            name,
            value,
            signature,
        },
        complete,
    ))
}

/// `UUIDUtil.CODEC` on NBT: an int stream (`NbtOps.getIntStream`: an int
/// array, or a list or typed array of numbers, each as `Number.intValue`) of
/// exactly 4. The flag is false for a longer stream, which `Util.fixedSize`
/// rejects with its first 4 as the partial value. `None` for anything else.
pub fn uuid_codec_nbt(tag: &Tag) -> Option<(u128, bool)> {
    use sunrise_core::nbt::numeric_int;
    let mut words = [0i32; 4];
    let mut len = 0;
    let mut push = |word: i32| {
        if let Some(slot) = words.get_mut(len) {
            *slot = word;
        }
        len += 1;
    };
    match tag {
        Tag::IntArray(values) => values.iter().for_each(|&n| push(n)),
        Tag::ByteArray(values) => values.iter().for_each(|&n| push(i32::from(n as i8))),
        Tag::LongArray(values) => values.iter().for_each(|&n| push(n as i32)),
        Tag::List(values) => {
            for value in values {
                push(numeric_int(value)?);
            }
        }
        // Any other tag: `NbtOps.getIntStream` error, no partial value.
        _ => return None,
    }
    (len >= 4).then(|| {
        let id = uuid_from_int_array(&words);
        (id, len == 4)
    })
}

/// One profile property as [`property_map_json`] reads it.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfilePropertyJson {
    pub name: String,
    pub value: String,
    pub signature: Option<String>,
    /// The index of the list record it came from; `None` for the map form.
    pub record: Option<usize>,
}

/// `ExtraCodecs.PROPERTY_MAP` on a profile's `properties` JSON: the
/// properties it keeps, in `PropertyMap` order, and whether it decoded
/// without error.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PropertyMapJson {
    pub properties: Vec<ProfilePropertyJson>,
    pub complete: bool,
}

/// `ExtraCodecs.PROPERTY_MAP` on a profile's `properties` JSON, with
/// `JsonOps` and DataFixerUpper's partial results. `None` when the result is
/// an error with no partial value.
///
/// The same rules as [`property_map_nbt`]: a JSON array is the list form
/// (name 64, value 32767, signature 1024, at most 16 kept), a JSON object is
/// the old unsigned map form (values are string arrays, names count toward
/// 16, no lengths), and anything else is an error. A JSON empty array is the
/// empty list, which is how a typed array with no elements reads over NBT.
pub fn property_map_json(value: &JsonValue) -> Option<PropertyMapJson> {
    property_map_json_impl(value, true)
}

/// [`property_map_json`] without the 16-property cap and the property
/// lengths. The in-memory text capture reads profiles a serialization
/// boundary would refuse; the codec itself never does.
pub fn property_map_json_unbounded(value: &JsonValue) -> Option<PropertyMapJson> {
    property_map_json_impl(value, false)
}

fn property_map_json_impl(value: &JsonValue, limits: bool) -> Option<PropertyMapJson> {
    let mut out = PropertyMapJson {
        properties: Vec::new(),
        complete: true,
    };
    match value {
        // `unboundedMap(STRING, STRING.listOf())`, validated to 16 kept names.
        JsonValue::Object(map) => {
            let mut names = 0;
            for (name, values) in map {
                let Some(values) = values.as_array() else {
                    // `BaseMapCodec.decode` drops a name whose value is not a list.
                    out.complete = false;
                    continue;
                };
                names += 1;
                for value in values {
                    match value.as_str() {
                        Some(value) => out.properties.push(ProfilePropertyJson {
                            name: name.clone(),
                            value: value.to_owned(),
                            signature: None,
                            record: None,
                        }),
                        // `ListCodec` drops an element that is not a string.
                        None => out.complete = false,
                    }
                }
            }
            (!limits || names <= MAX_PROFILE_PROPERTIES).then_some(out)
        }
        // `PROPERTY.sizeLimitedListOf(16)`.
        JsonValue::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                if limits && out.properties.len() == MAX_PROFILE_PROPERTIES {
                    break;
                }
                match property_json(item, limits) {
                    Some((mut property, complete)) => {
                        property.record = Some(index);
                        out.properties.push(property);
                        out.complete &= complete;
                    }
                    None => out.complete = false,
                }
            }
            if limits {
                out.complete &= items.len() <= MAX_PROFILE_PROPERTIES;
            }
            Some(out)
        }
        // `JsonOps.getMap` and `getList` errors, no partial value.
        _ => None,
    }
}

/// `ExtraCodecs.PROPERTY` on one JSON list element: the property and whether
/// it decoded without error, or `None` when the error has no partial value.
fn property_json(value: &JsonValue, limits: bool) -> Option<(ProfilePropertyJson, bool)> {
    /// `Codec.sizeLimitedString(max)`, in UTF-16 units.
    fn text(
        record: &Map<String, JsonValue>,
        key: &str,
        max: usize,
        limits: bool,
    ) -> Option<String> {
        let text = record.get(key)?.as_str()?;
        if limits && text.encode_utf16().count() > max {
            return None;
        }
        Some(text.to_owned())
    }
    let record = value.as_object()?;
    let name = text(record, "name", MAX_PROPERTY_NAME_LENGTH, limits)?;
    let value = text(record, "value", MAX_PROPERTY_VALUE_LENGTH, limits)?;
    // `optionalFieldOf` is strict: a bad signature is an error whose partial
    // value is no signature. JSON null is an absent field, as in `JsonOps`.
    let signature = record.get("signature").filter(|value| !value.is_null());
    let (signature, complete) = match signature {
        None => (None, true),
        Some(JsonValue::String(signature))
            if !limits || signature.encode_utf16().count() <= MAX_PROPERTY_SIGNATURE_LENGTH =>
        {
            (Some(signature.clone()), true)
        }
        Some(_) => (None, false),
    };
    Some((
        ProfilePropertyJson {
            name,
            value,
            signature,
            record: None,
        },
        complete,
    ))
}

/// `UUIDUtil.CODEC` on JSON: `Codec.INT_STREAM` (`JsonOps` reads a JSON array
/// of numbers, each as `Number.intValue`) of exactly 4. The flag is false for
/// a longer stream, which `Util.fixedSize` rejects with its first 4 as the
/// partial value. `None` for anything else, a UUID string included (that is
/// `UUIDUtil.STRING_CODEC`).
pub fn uuid_codec_json(value: &JsonValue) -> Option<(u128, bool)> {
    let items = value.as_array()?;
    let mut words = [0i32; 4];
    let mut len = 0;
    let mut push = |word: i32| {
        if let Some(slot) = words.get_mut(len) {
            *slot = word;
        }
        len += 1;
    };
    for item in items {
        push(json_int(item)?);
    }
    (len >= 4).then(|| {
        let id = uuid_from_int_array(&words);
        (id, len == 4)
    })
}

/// `JsonOps.getNumberValue`: a JSON number, truncated by `Number.intValue`.
fn json_int(value: &JsonValue) -> Option<i32> {
    let JsonValue::Number(number) = value else {
        return None;
    };
    Some(if let Some(value) = number.as_i64() {
        value as i32
    } else if let Some(value) = number.as_u64() {
        value as i32
    } else {
        number.as_f64()? as i32
    })
}

/// `UUIDUtil.uuidFromIntArray`.
fn uuid_from_int_array(words: &[i32; 4]) -> u128 {
    words
        .iter()
        .fold(0u128, |id, &word| (id << 32) | u128::from(word as u32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn nbt(snbt: &str) -> Tag {
        sunrise_core::nbt::parse_snbt(snbt).unwrap().0
    }

    fn nbt_properties(snbt: &str) -> Option<(Vec<(String, String, Option<String>)>, bool)> {
        let tag = nbt(snbt);
        let decoded = property_map_nbt(&tag)?;
        Some((
            decoded
                .properties
                .iter()
                .map(|p| {
                    (
                        p.name.to_string_lossy(),
                        p.value.to_string_lossy(),
                        p.signature.map(|s| s.to_string_lossy()),
                    )
                })
                .collect(),
            decoded.complete,
        ))
    }

    fn json_properties(value: &JsonValue) -> Option<(Vec<(String, String, Option<String>)>, bool)> {
        let decoded = property_map_json(value)?;
        Some((
            decoded
                .properties
                .into_iter()
                .map(|p| (p.name, p.value, p.signature))
                .collect(),
            decoded.complete,
        ))
    }

    fn property(
        name: &str,
        value: &str,
        signature: Option<&str>,
    ) -> (String, String, Option<String>) {
        (
            name.to_owned(),
            value.to_owned(),
            signature.map(str::to_owned),
        )
    }

    /// Every `ExtraCodecs.PROPERTY` rule, on NBT and JSON, with the same
    /// result for equivalent inputs.
    #[test]
    fn property_map_decodes_the_same_rules_over_nbt_and_json() {
        // The list form keeps records with a signature.
        let listed = r#"[{name:"a",value:"1",signature:"s"},{name:"b",value:"2"}]"#;
        assert_eq!(
            nbt_properties(listed),
            Some((
                vec![property("a", "1", Some("s")), property("b", "2", None)],
                true
            ))
        );
        assert_eq!(
            json_properties(&json!([
                {"name": "a", "value": "1", "signature": "s"},
                {"name": "b", "value": "2"}
            ])),
            nbt_properties(listed)
        );

        // The map form is a string list per name, unsigned.
        let mapped = r#"{a:["1","2"],b:[]}"#;
        assert_eq!(
            nbt_properties(mapped),
            Some((
                vec![property("a", "1", None), property("a", "2", None)],
                true
            ))
        );
        assert_eq!(
            json_properties(&json!({"a": ["1", "2"], "b": []})),
            nbt_properties(mapped)
        );

        // A bad record drops the property and marks the result partial; a bad
        // value in a map drops the element and marks the result partial.
        let partial = r#"[{name:"a"},{name:"b",value:"2",signature:3}]"#;
        assert_eq!(
            nbt_properties(partial),
            Some((vec![property("b", "2", None)], false))
        );
        assert_eq!(
            json_properties(&json!([{"name": "a"}, {"name": "b", "value": "2", "signature": 3}])),
            nbt_properties(partial)
        );
        let partial_map = r#"{a:["1"],b:"x"}"#;
        assert_eq!(
            nbt_properties(partial_map),
            Some((vec![property("a", "1", None)], false))
        );
        assert_eq!(
            json_properties(&json!({"a": ["1"], "b": "x"})),
            nbt_properties(partial_map)
        );

        // A typed array with no elements is an empty list.
        assert_eq!(nbt_properties("[B;]"), Some((vec![], true)));
        assert_eq!(json_properties(&json!([])), nbt_properties("[B;]"));
        assert_eq!(nbt_properties("{a:[B;]}"), Some((vec![], true)));
        assert_eq!(
            json_properties(&json!({"a": []})),
            nbt_properties("{a:[B;]}")
        );
        // A typed array with elements is a list of numbers, none of them a
        // property.
        assert_eq!(nbt_properties("[L;1]"), Some((vec![], false)));
        assert_eq!(json_properties(&json!([1])), nbt_properties("[L;1]"));

        // Neither a map nor a list has no partial value.
        assert_eq!(nbt_properties(r#""x""#), None);
        assert_eq!(json_properties(&json!("x")), None);
    }

    /// `ExtraCodecs.PROPERTY_MAP`'s 16-property limit and `PROPERTY`'s
    /// lengths, on both forms.
    #[test]
    fn property_map_enforces_the_property_limit_and_lengths() {
        let records = |n: usize| -> Vec<String> {
            (0..n)
                .map(|i| format!(r#"{{name:"p{i}",value:"x"}}"#))
                .collect()
        };
        let names = |n: usize| -> Vec<String> { (0..n).map(|i| format!("p{i}:[]")).collect() };
        // Exactly 16 list records decode; a 17th is an error that keeps the
        // first 16.
        let sixteen = format!("[{}]", records(16).join(","));
        let (kept, complete) = nbt_properties(&sixteen).unwrap();
        assert_eq!(kept.len(), 16);
        assert!(complete);
        let seventeen = format!("[{}]", records(17).join(","));
        let (kept, complete) = nbt_properties(&seventeen).unwrap();
        assert_eq!(kept.len(), 16);
        assert_eq!(kept[15], property("p15", "x", None));
        assert!(!complete);
        // Exactly 16 map names decode; 17 is an error with no partial value.
        assert!(
            nbt_properties(&format!("{{{}}}", names(16).join(",")))
                .unwrap()
                .1
        );
        assert_eq!(
            nbt_properties(&format!("{{{}}}", names(17).join(","))),
            None
        );

        let json_sixteen: Vec<JsonValue> = (0..16)
            .map(|i| json!({"name": format!("p{i}"), "value": "x"}))
            .collect();
        assert_eq!(
            json_properties(&JsonValue::Array(json_sixteen.clone())),
            Some((kept_from_nbt(&sixteen), true))
        );
        let mut json_seventeen = json_sixteen;
        json_seventeen.push(json!({"name": "p16", "value": "x"}));
        let (kept, complete) = json_properties(&JsonValue::Array(json_seventeen)).unwrap();
        assert_eq!(kept.len(), 16);
        assert!(!complete);
        let json_names = |n: usize| {
            JsonValue::Object(
                (0..n)
                    .map(|i| (format!("p{i}"), json!([])))
                    .collect::<Map<_, _>>(),
            )
        };
        assert!(json_properties(&json_names(16)).unwrap().1);
        assert_eq!(json_properties(&json_names(17)), None);
        // `BaseMapCodec` drops a bad entry before the 16-name validation, so
        // 16 valid names plus one non-list entry keeps a partial result on
        // both NBT and JSON.
        let mut sixteen_plus_bad_nbt = names(16);
        sixteen_plus_bad_nbt.push(r#"bad:"x""#.into());
        let mut sixteen_plus_bad_json: Map<String, JsonValue> =
            (0..16).map(|i| (format!("p{i}"), json!([]))).collect();
        sixteen_plus_bad_json.insert("bad".into(), json!("x"));
        assert_eq!(
            nbt_properties(&format!("{{{}}}", sixteen_plus_bad_nbt.join(","))),
            Some((vec![], false))
        );
        assert_eq!(
            json_properties(&JsonValue::Object(sixteen_plus_bad_json)),
            Some((vec![], false))
        );

        // `PROPERTY`'s lengths are UTF-16 units: the bound decodes; one more
        // drops an over-long name or value with the record, while an over-long
        // signature only leaves the property unsigned.
        for (key, max, over_keeps_the_property) in [
            ("name", MAX_PROPERTY_NAME_LENGTH, false),
            ("value", MAX_PROPERTY_VALUE_LENGTH, false),
            ("signature", MAX_PROPERTY_SIGNATURE_LENGTH, true),
        ] {
            let at_limit = "a".repeat(max);
            let over = "a".repeat(max + 1);
            let record = |text: &str| match key {
                "name" => format!(r#"{{name:"{text}",value:"v",signature:"s"}}"#),
                "value" => format!(r#"{{name:"n",value:"{text}",signature:"s"}}"#),
                _ => format!(r#"{{name:"n",value:"v",signature:"{text}"}}"#),
            };
            let at_limit_expected = Some((
                vec![match key {
                    "name" => property(&at_limit, "v", Some("s")),
                    "value" => property("n", &at_limit, Some("s")),
                    _ => property("n", "v", Some(&at_limit)),
                }],
                true,
            ));
            let json_record = |text: &str| {
                let mut record = json!({"name": "n", "value": "v", "signature": "s"});
                record[key] = json!(text);
                record
            };
            let nbt_at_limit = nbt_properties(&format!("[{}]", record(&at_limit)));
            let json_at_limit = json_properties(&json!([json_record(&at_limit)]));
            assert_eq!(nbt_at_limit, at_limit_expected, "{key} at the limit");
            assert_eq!(json_at_limit, nbt_at_limit, "{key} at the limit");

            let over_expected = if over_keeps_the_property {
                Some((vec![property("n", "v", None)], false))
            } else {
                Some((vec![], false))
            };
            let nbt_over = nbt_properties(&format!("[{}]", record(&over)));
            let json_over = json_properties(&json!([json_record(&over)]));
            assert_eq!(nbt_over, over_expected, "{key} over the limit");
            assert_eq!(json_over, nbt_over, "{key} over the limit");
        }

        // The map form checks no string lengths.
        let long = "a".repeat(MAX_PROPERTY_VALUE_LENGTH + 1);
        assert_eq!(
            nbt_properties(&format!(r#"{{textures:["{long}"]}}"#)),
            Some((vec![property("textures", &long, None)], true))
        );
        assert_eq!(
            json_properties(&json!({"textures": [long.clone()]})),
            nbt_properties(&format!(r#"{{textures:["{long}"]}}"#))
        );
    }

    fn kept_from_nbt(snbt: &str) -> Vec<(String, String, Option<String>)> {
        nbt_properties(snbt).unwrap().0
    }

    /// `ExtraCodecs.PROPERTY`'s signature is a strict optional field on both
    /// forms: a present non-string value leaves the property unsigned but
    /// marks the result partial.
    #[test]
    fn a_bad_signature_leaves_the_property_unsigned() {
        let nbt = nbt_properties(r#"[{name:"a",value:"1",signature:1}]"#);
        assert_eq!(nbt, Some((vec![property("a", "1", None)], false)));
        assert_eq!(
            json_properties(&json!([{"name": "a", "value": "1", "signature": 1}])),
            nbt
        );
        // JSON null is an absent field, not an error.
        assert_eq!(
            json_properties(&json!([{"name": "a", "value": "1", "signature": null}])),
            Some((vec![property("a", "1", None)], true))
        );
        // Map values are unsigned and never carry a signature.
        assert_eq!(
            nbt_properties(r#"{a:["1"]}"#),
            Some((vec![property("a", "1", None)], true))
        );
        assert_eq!(
            json_properties(&json!({"a": ["1"]})),
            nbt_properties(r#"{a:["1"]}"#)
        );
    }

    /// `UUIDUtil.CODEC` is `Util.fixedSize(INT_STREAM, 4)`: exactly four
    /// numbers, an error with the first four for a longer stream, and no
    /// partial value for a shorter one or a non-number.
    #[test]
    fn uuid_codec_reads_a_four_int_stream_over_nbt_and_json() {
        let id = 0x0000_0001_0000_0002_0000_0003_0000_0004_u128;
        for snbt in [
            "[I;1,2,3,4]",
            "[B;1b,2b,3b,4b]",
            "[L;1L,2L,3L,4L]",
            "[1,2,3,4]",
        ] {
            assert_eq!(uuid_codec_nbt(&nbt(snbt)), Some((id, true)), "{snbt}");
        }
        assert_eq!(uuid_codec_json(&json!([1, 2, 3, 4])), Some((id, true)));
        // A shorter stream is an error with no partial value.
        for snbt in ["[I;1,2,3]", "[1,2,3]"] {
            assert_eq!(uuid_codec_nbt(&nbt(snbt)), None, "{snbt}");
        }
        assert_eq!(uuid_codec_json(&json!([1, 2, 3])), None);
        // A longer stream keeps its first four as the partial value.
        for snbt in ["[I;1,2,3,4,5]", "[1,2,3,4,5]"] {
            assert_eq!(uuid_codec_nbt(&nbt(snbt)), Some((id, false)), "{snbt}");
        }
        assert_eq!(uuid_codec_json(&json!([1, 2, 3, 4, 5])), Some((id, false)));
        // A non-number element breaks `getIntStream` without a partial value.
        assert_eq!(uuid_codec_nbt(&nbt(r#"[1,2,3,"4"]"#)), None);
        assert_eq!(uuid_codec_json(&json!([1, 2, 3, "4"])), None);
        // `UUIDUtil.CODEC` reads no string; that is `STRING_CODEC`.
        assert_eq!(
            uuid_codec_nbt(&nbt(r#""00000001-0000-0002-0000-000300000004""#)),
            None
        );
        assert_eq!(
            uuid_codec_json(&json!("00000001-0000-0002-0000-000300000004")),
            None
        );
    }
}
