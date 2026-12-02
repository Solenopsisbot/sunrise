//! Immutable feature resource snapshots. Requested roots resolve named feature
//! and placed-feature holders and tags into bounded executable inline trees.
//! This is not a complete datapack registry loader or live-reload implementation.
use super::{
    DecodeError,
    block_feature::FeatureBlockBindings,
    density::identifier,
    feature_graph::{FeatureDefinition, PlacedFeatureDefinition},
    tags::TagDefinitions,
};
use serde::{Deserialize, Deserializer, de};
use serde_json::value::RawValue;
use std::{
    borrow::{Borrow, Cow},
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
};

pub struct FeatureCatalog {
    features: BTreeMap<String, Box<RawValue>>,
    placed: BTreeMap<String, Box<RawValue>>,
    tags: BTreeMap<String, Vec<String>>,
    empty_tags: BTreeSet<String>,
}
/// A placed-feature holder in a biome decoration step. Direct holders keep
/// their own identity, unlike references to a named registry entry.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum BiomePlacedFeature {
    Named(String),
    Direct(String),
}

/// A biome can point at already-admitted holders, or at prepared biome data
/// whose roots the generator resolves on demand.
pub(super) type BiomeFeatureSteps =
    Vec<Vec<(BiomePlacedFeature, Option<Arc<PlacedFeatureDefinition>>)>>;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct BorrowedKey<'a>(Cow<'a, str>);

impl Borrow<str> for BorrowedKey<'_> {
    fn borrow(&self) -> &str {
        self.0.as_ref()
    }
}

impl<'de> Deserialize<'de> for BorrowedKey<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> de::Visitor<'de> for Visitor {
            type Value = BorrowedKey<'de>;
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object key")
            }
            fn visit_borrowed_str<E: de::Error>(self, v: &'de str) -> Result<Self::Value, E> {
                Ok(BorrowedKey(Cow::Borrowed(v)))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(BorrowedKey(Cow::Owned(v.to_owned())))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(BorrowedKey(Cow::Owned(v)))
            }
        }
        deserializer.deserialize_str(Visitor)
    }
}

type BorrowedObject<'a> = BTreeMap<BorrowedKey<'a>, &'a RawValue>;

fn optional_field<'a>(object: &BorrowedObject<'a>, name: &str) -> Option<&'a RawValue> {
    object.get(name).copied().filter(|raw| raw.get() != "null")
}

fn required_field<'a>(
    object: &BorrowedObject<'a>,
    name: &'static str,
) -> Result<&'a RawValue, DecodeError> {
    optional_field(object, name).ok_or(DecodeError::Field(name))
}

fn json_str(value: &RawValue) -> Option<Cow<'_, str>> {
    let trimmed = value.get().trim();
    let inner = trimmed.strip_prefix('"')?.strip_suffix('"')?;
    if !inner.contains('\\') {
        return Some(Cow::Borrowed(inner));
    }
    match serde_json::from_str::<String>(trimmed) {
        Ok(s) => Some(Cow::Owned(s)),
        Err(_) => None,
    }
}

fn json_str_result(value: &RawValue) -> Result<Cow<'_, str>, serde_json::Error> {
    let trimmed = value.get().trim();
    if let Some(inner) = trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
        && !inner.contains('\\')
    {
        return Ok(Cow::Borrowed(inner));
    }
    serde_json::from_str::<String>(trimmed).map(Cow::Owned)
}

fn canonical_identifier(name: &str) -> Result<Cow<'_, str>, DecodeError> {
    let valid = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-".contains(&c);
    if let Some((namespace, path)) = name.split_once(':')
        && !namespace.is_empty()
        && !path.is_empty()
        && namespace.bytes().all(valid)
        && path.bytes().all(|c| valid(c) || c == b'/')
    {
        return Ok(Cow::Borrowed(name));
    }
    identifier(name).map(Cow::Owned)
}

fn write_json_str(out: &mut String, s: &str) -> Result<(), DecodeError> {
    if !s.bytes().any(|b| b < 0x20 || b == b'"' || b == b'\\') {
        out.push('"');
        out.push_str(s);
        out.push('"');
    } else {
        out.push_str(&serde_json::to_string(s)?);
    }
    Ok(())
}

fn write_object<'a>(
    object: &BorrowedObject<'a>,
    out: &mut String,
    mut write_field: impl FnMut(&str, &'a RawValue, &mut String) -> Result<(), DecodeError>,
) -> Result<(), DecodeError> {
    out.push('{');
    for (index, (k, &v)) in object.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        write_json_str(out, k.0.as_ref())?;
        out.push(':');
        write_field(k.0.as_ref(), v, out)?;
    }
    out.push('}');
    Ok(())
}

fn write_object_with_inserted(
    object: &BorrowedObject<'_>,
    insert_key: &str,
    insert_value: &str,
    out: &mut String,
) -> Result<(), DecodeError> {
    out.push('{');
    let mut first = true;
    let mut inserted = false;
    for (k, &v) in object {
        let key = k.0.as_ref();
        if !inserted && insert_key <= key {
            if !first {
                out.push(',');
            }
            first = false;
            write_json_str(out, insert_key)?;
            out.push(':');
            out.push_str(insert_value);
            inserted = true;
            if insert_key == key {
                continue;
            }
        }
        if !first {
            out.push(',');
        }
        first = false;
        write_json_str(out, key)?;
        out.push(':');
        out.push_str(v.get());
    }
    if !inserted {
        if !first {
            out.push(',');
        }
        write_json_str(out, insert_key)?;
        out.push(':');
        out.push_str(insert_value);
    }
    out.push('}');
    Ok(())
}

struct Expansion<'a> {
    remaining: usize,
    active: Vec<(bool, &'a str)>,
}
impl Expansion<'_> {
    fn visit(&mut self, depth: usize) -> Result<(), DecodeError> {
        if depth > 128 || self.remaining == 0 {
            return Err(DecodeError::Field("feature resource expansion limit"));
        }
        self.remaining -= 1;
        Ok(())
    }
}
fn resources(
    source: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, Box<RawValue>>, DecodeError> {
    let mut result = BTreeMap::new();
    for (name, json) in source {
        if result
            .insert(identifier(name)?, serde_json::from_str(json)?)
            .is_some()
        {
            return Err(DecodeError::Field("duplicate feature resource"));
        }
    }
    Ok(result)
}
fn entries(value: &RawValue) -> Result<Vec<&RawValue>, DecodeError> {
    let values: Vec<&RawValue> = serde_json::from_str(value.get())?;
    if values.len() > 8192 {
        return Err(DecodeError::Field("feature resource list"));
    }
    Ok(values)
}
impl FeatureCatalog {
    /// Stores source JSON without validating unused feature algorithms. Resolving
    /// a root validates its entire reachable tree, including unselected children.
    pub fn from_resources(
        features: &BTreeMap<String, String>,
        placed: &BTreeMap<String, String>,
        tags: &TagDefinitions,
    ) -> Result<Self, DecodeError> {
        let features = resources(features)?;
        let placed = resources(placed)?;
        let built = tags.bind(|name, _| placed.contains_key(name).then(|| name.to_owned()));
        for (tag, missing) in &built.missing {
            log::warn!("placed feature tag {tag} has missing entries: {missing:?}");
        }
        Ok(Self {
            features,
            placed,
            empty_tags: built
                .tags
                .iter()
                .filter_map(|(name, values)| values.is_empty().then_some(name.clone()))
                .collect(),
            tags: built.tags,
        })
    }
    pub(super) fn feature_names(&self) -> impl Iterator<Item = &str> {
        self.features.keys().map(String::as_str)
    }
    pub(super) fn placed_names(&self) -> impl Iterator<Item = &str> {
        self.placed.keys().map(String::as_str)
    }
    pub(super) fn placed_source(&self, id: &str) -> Result<&str, DecodeError> {
        self.placed
            .get(id)
            .map(|source| source.get())
            .ok_or_else(|| DecodeError::Registry(format!("unknown placed feature {id}")))
    }
    /// `PlacedFeature.LIST_OF_LISTS_CODEC`: each step is a tag or a list of
    /// placed-feature holders, not a single compact holder.
    pub(super) fn biome_steps(
        &self,
        value: &serde_json::Value,
        bind: &dyn Fn(&BiomePlacedFeature) -> Result<(), DecodeError>,
    ) -> Result<Vec<Vec<BiomePlacedFeature>>, DecodeError> {
        value
            .as_array()
            .ok_or(DecodeError::Field("features"))?
            .iter()
            .map(|step| {
                crate::holder_set::resolve_with_inline(
                    step,
                    &PlacedFeatureHolders {
                        catalog: self,
                        bind,
                    },
                    true,
                    &|holder| {
                        let holder = BiomePlacedFeature::Direct(holder.to_string());
                        bind(&holder)?;
                        Ok(holder)
                    },
                )
            })
            .collect()
    }

    pub fn feature(&self, json: &str) -> Result<FeatureDefinition, DecodeError> {
        self.feature_with_optional_blocks(json, None)
    }
    pub fn feature_with_blocks(
        &self,
        json: &str,
        blocks: &FeatureBlockBindings<'_>,
    ) -> Result<FeatureDefinition, DecodeError> {
        self.feature_with_optional_blocks(json, Some(blocks))
    }
    fn feature_with_optional_blocks(
        &self,
        json: &str,
        blocks: Option<&FeatureBlockBindings<'_>>,
    ) -> Result<FeatureDefinition, DecodeError> {
        let value: &RawValue = serde_json::from_str(json)?;
        let mut expanded = String::new();
        self.expand_feature(
            value,
            0,
            &mut Expansion {
                remaining: 65536,
                active: vec![],
            },
            &mut expanded,
        )?;
        FeatureDefinition::from_catalog_json(&expanded, &self.empty_tags, blocks)
    }
    pub fn placed_feature(&self, json: &str) -> Result<PlacedFeatureDefinition, DecodeError> {
        self.placed_with_optional_blocks(json, None)
    }
    pub fn placed_feature_with_blocks(
        &self,
        json: &str,
        blocks: &FeatureBlockBindings<'_>,
    ) -> Result<PlacedFeatureDefinition, DecodeError> {
        self.placed_with_optional_blocks(json, Some(blocks))
    }
    fn placed_with_optional_blocks(
        &self,
        json: &str,
        blocks: Option<&FeatureBlockBindings<'_>>,
    ) -> Result<PlacedFeatureDefinition, DecodeError> {
        let value: &RawValue = serde_json::from_str(json)?;
        let mut expanded = String::new();
        self.expand_placed(
            value,
            0,
            &mut Expansion {
                remaining: 65536,
                active: vec![],
            },
            &mut expanded,
        )?;
        PlacedFeatureDefinition::from_catalog_json(&expanded, &self.empty_tags, blocks)
    }
    fn named<'a>(
        &'a self,
        name: &str,
        placed: bool,
        depth: usize,
        work: &mut Expansion<'a>,
        out: &mut String,
    ) -> Result<(), DecodeError> {
        let name = canonical_identifier(name)?;
        self.expand_bound_named(name.as_ref(), placed, depth, work, out)
    }
    fn expand_bound_named<'a>(
        &'a self,
        name: &str,
        placed: bool,
        depth: usize,
        work: &mut Expansion<'a>,
        out: &mut String,
    ) -> Result<(), DecodeError> {
        let (stored_name, value) = if placed { &self.placed } else { &self.features }
            .get_key_value(name)
            .ok_or_else(|| DecodeError::Registry(format!("unknown feature reference {name}")))?;
        let key = (placed, stored_name.as_str());
        if work.active.contains(&key) {
            return Err(DecodeError::Registry(format!(
                "cyclic feature reference {stored_name}"
            )));
        }
        work.active.push(key);
        let result = if placed {
            self.expand_placed(value, depth + 1, work, out)
        } else {
            self.expand_feature(value, depth + 1, work, out)
        };
        work.active.pop();
        result
    }
    fn expand_bound_placed<'a>(
        &'a self,
        name: &str,
        depth: usize,
        work: &mut Expansion<'a>,
        out: &mut String,
    ) -> Result<(), DecodeError> {
        work.visit(depth)?;
        self.expand_bound_named(name, true, depth, work, out)
    }
    fn expand_placed<'a>(
        &'a self,
        value: &RawValue,
        depth: usize,
        work: &mut Expansion<'a>,
        out: &mut String,
    ) -> Result<(), DecodeError> {
        work.visit(depth)?;
        if let Some(name) = json_str(value) {
            return self.named(name.as_ref(), true, depth, work, out);
        }
        let object: BorrowedObject<'_> = serde_json::from_str(value.get())?;
        required_field(&object, "feature")?;
        write_object(&object, out, |k, v, out| {
            if k == "feature" {
                self.expand_feature(v, depth + 1, work, out)
            } else {
                out.push_str(v.get());
                Ok(())
            }
        })
    }
    fn expand_set<'a>(
        &'a self,
        value: &RawValue,
        depth: usize,
        work: &mut Expansion<'a>,
        out: &mut String,
    ) -> Result<(), DecodeError> {
        if let Some(name) = json_str(value) {
            if let Some(tag) = name.strip_prefix('#') {
                let tag = canonical_identifier(tag)?;
                let names = self.tags.get(tag.as_ref()).ok_or_else(|| {
                    DecodeError::Registry(format!("unknown placed-feature tag {tag}"))
                })?;
                // Native nonEmptyHolderSet validates direct lists, but permits
                // a named tag whose bound contents are empty.
                if names.is_empty() {
                    out.push_str("\"#");
                    out.push_str(tag.as_ref());
                    out.push('"');
                    return Ok(());
                }
                // Process already-bound tag members in order without building
                // an intermediate RawValue JSON list or pre-allocating for the
                // full tag.
                out.push('[');
                for (index, member) in names.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    self.expand_bound_placed(member, depth + 1, work, out)?;
                }
                out.push(']');
                return Ok(());
            }
            work.visit(depth + 1)?;
            out.push('[');
            self.named(name.as_ref(), true, depth + 1, work, out)?;
            out.push(']');
            return Ok(());
        }
        if value.get().trim_start().starts_with('[') {
            let values = entries(value)?;
            out.push('[');
            for (index, member) in values.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                self.expand_placed(member, depth + 1, work, out)?;
            }
            out.push(']');
            return Ok(());
        }
        out.push('[');
        self.expand_placed(value, depth + 1, work, out)?;
        out.push(']');
        Ok(())
    }
    fn expand_entry_list<'a>(
        &'a self,
        value: &RawValue,
        key: &'static str,
        depth: usize,
        work: &mut Expansion<'a>,
        out: &mut String,
    ) -> Result<(), DecodeError> {
        let values = entries(value)?;
        out.push('[');
        for (index, item) in values.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            let entry: BorrowedObject<'_> = serde_json::from_str(item.get())?;
            required_field(&entry, key)?;
            write_object(&entry, out, |k, v, out| {
                if k == key {
                    self.expand_placed(v, depth, work, out)
                } else {
                    out.push_str(v.get());
                    Ok(())
                }
            })?;
        }
        out.push(']');
        Ok(())
    }
    fn expand_feature<'a>(
        &'a self,
        value: &RawValue,
        depth: usize,
        work: &mut Expansion<'a>,
        out: &mut String,
    ) -> Result<(), DecodeError> {
        work.visit(depth)?;
        if let Some(name) = json_str(value) {
            return self.named(name.as_ref(), false, depth, work, out);
        }
        let object: BorrowedObject<'_> = serde_json::from_str(value.get())?;
        let kind_raw = json_str_result(required_field(&object, "type")?)?;
        let kind = canonical_identifier(kind_raw.as_ref())?;
        match kind.as_ref() {
            "minecraft:single_block_pillar" => {
                if optional_field(&object, "cap_feature").is_some() {
                    return write_object(&object, out, |k, v, out| {
                        if k == "cap_feature" {
                            self.expand_placed(v, depth + 1, work, out)
                        } else {
                            out.push_str(v.get());
                            Ok(())
                        }
                    });
                }
            }
            "minecraft:vegetation_patch" | "minecraft:waterlogged_vegetation_patch" => {
                required_field(&object, "vegetation_feature")?;
                return write_object(&object, out, |k, v, out| {
                    if k == "vegetation_feature" {
                        self.expand_placed(v, depth + 1, work, out)
                    } else {
                        out.push_str(v.get());
                        Ok(())
                    }
                });
            }
            "minecraft:coral_tree" | "minecraft:coral_claw" | "minecraft:root_system" => {
                required_field(&object, "feature")?;
                return write_object(&object, out, |k, v, out| {
                    if k == "feature" {
                        self.expand_placed(v, depth + 1, work, out)
                    } else {
                        out.push_str(v.get());
                        Ok(())
                    }
                });
            }
            "minecraft:tree" => {
                // PaleMossDecorator places the registry's pale_moss_patch by key.
                let pale_moss = optional_field(&object, "decorators")
                    .map(|raw| serde_json::from_str::<Vec<BorrowedObject<'_>>>(raw.get()))
                    .transpose()?
                    .unwrap_or_default()
                    .iter()
                    .any(|d| {
                        d.get("type").is_some_and(|t| {
                            json_str(t).is_some_and(|t| {
                                matches!(canonical_identifier(&t), Ok(id) if id == "minecraft:pale_moss")
                            })
                        })
                    });
                const PATCH: &str = "minecraft:pale_moss_patch";
                if pale_moss && self.features.contains_key(PATCH) {
                    let mut patch = String::new();
                    self.expand_bound_named(PATCH, false, depth, work, &mut patch)?;
                    return write_object_with_inserted(
                        &object,
                        super::tree::GROUND_FEATURE_KEY,
                        &patch,
                        out,
                    );
                }
            }
            "minecraft:sequence" | "minecraft:overlay" | "minecraft:simple_random_selector" => {
                required_field(&object, "features")?;
                return write_object(&object, out, |k, v, out| {
                    if k == "features" {
                        self.expand_set(v, depth + 1, work, out)
                    } else {
                        out.push_str(v.get());
                        Ok(())
                    }
                });
            }
            "minecraft:random_boolean_selector" => {
                let mut feature_true = String::new();
                self.expand_placed(
                    required_field(&object, "feature_true")?,
                    depth + 1,
                    work,
                    &mut feature_true,
                )?;
                let mut feature_false = String::new();
                self.expand_placed(
                    required_field(&object, "feature_false")?,
                    depth + 1,
                    work,
                    &mut feature_false,
                )?;
                return write_object(&object, out, |k, v, out| {
                    out.push_str(match k {
                        "feature_true" => &feature_true,
                        "feature_false" => &feature_false,
                        _ => v.get(),
                    });
                    Ok(())
                });
            }
            "minecraft:random_selector" => {
                let mut features = String::new();
                self.expand_entry_list(
                    required_field(&object, "features")?,
                    "feature",
                    depth + 1,
                    work,
                    &mut features,
                )?;
                let mut default = String::new();
                self.expand_placed(
                    required_field(&object, "default")?,
                    depth + 1,
                    work,
                    &mut default,
                )?;
                return write_object(&object, out, |k, v, out| {
                    out.push_str(match k {
                        "features" => &features,
                        "default" => &default,
                        _ => v.get(),
                    });
                    Ok(())
                });
            }
            "minecraft:weighted_random_selector" => {
                required_field(&object, "features")?;
                return write_object(&object, out, |k, v, out| {
                    if k == "features" {
                        self.expand_entry_list(v, "data", depth + 1, work, out)
                    } else {
                        out.push_str(v.get());
                        Ok(())
                    }
                });
            }
            _ => {}
        }
        write_object(&object, out, |_, v, out| {
            out.push_str(v.get());
            Ok(())
        })
    }
}

struct PlacedFeatureHolders<'a> {
    catalog: &'a FeatureCatalog,
    bind: &'a dyn Fn(&BiomePlacedFeature) -> Result<(), DecodeError>,
}
impl PlacedFeatureHolders<'_> {
    fn named(&self, id: String) -> Result<BiomePlacedFeature, DecodeError> {
        let holder = BiomePlacedFeature::Named(id);
        (self.bind)(&holder)?;
        Ok(holder)
    }
}
impl crate::holder_set::HolderLookup<DecodeError> for PlacedFeatureHolders<'_> {
    type Id = BiomePlacedFeature;
    fn what(&self) -> &str {
        "placed feature"
    }
    fn registry_key(&self) -> Option<&str> {
        Some("minecraft:worldgen/placed_feature")
    }
    fn entry(&self, id: &str) -> Result<Vec<Self::Id>, DecodeError> {
        let id = identifier(id)?;
        self.catalog.placed_source(&id)?;
        Ok(vec![self.named(id)?])
    }
    fn tag(&self, tag: &str) -> Result<Vec<Self::Id>, DecodeError> {
        let tag = super::tags::identifier(tag)?;
        self.catalog
            .tags
            .get(&tag)
            .ok_or_else(|| DecodeError::Registry(format!("unknown placed-feature tag {tag}")))?
            .iter()
            .cloned()
            .map(|id| self.named(id))
            .collect()
    }
    fn all(&self) -> Result<Vec<Self::Id>, DecodeError> {
        self.catalog
            .placed_names()
            .map(|id| self.named(id.to_owned()))
            .collect()
    }
    fn entry_keys(&self) -> Option<Result<Vec<String>, DecodeError>> {
        Some(Ok(self.catalog.placed_names().map(str::to_owned).collect()))
    }
    fn defined_tag_keys(&self, tag: &str) -> Option<Result<Vec<String>, DecodeError>> {
        let tag = match super::tags::identifier(tag) {
            Ok(tag) => tag,
            Err(err) => return Some(Err(err)),
        };
        self.catalog.tags.get(&tag).cloned().map(Ok)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A placed-feature tag has no member ceiling (`HolderSetCodec.lookupTag`
    /// returns the registered set); what bounds a large tag is the shared
    /// expansion work budget. 8,193 members whose features each expand eight
    /// times run past 65,536 visits, reported as the expansion limit and never
    /// as the removed placed-feature tag size.
    #[test]
    fn a_placed_feature_tag_is_bounded_by_expansion_not_by_member_count() {
        // Distinct members: the tag binder deduplicates repeated ids, so a
        // single id repeated does not model a mod's large shared tag.
        let members = (0..8193)
            .map(|i| format!(r#""sunrise:bush{i}""#))
            .collect::<Vec<_>>()
            .join(",");
        let mut tags = TagDefinitions::default();
        tags.apply_json(
            "sunrise:many",
            "test",
            &format!(r#"{{"values":[{members}]}}"#),
        )
        .unwrap();
        let choices = [r#"{"feature":"sunrise:leaf","chance":0.5}"#; 8].join(",");
        let mut features = BTreeMap::from([(
            "sunrise:leaf_feature".to_owned(),
            r#"{"type":"no_op"}"#.to_owned(),
        )]);
        let mut placed = BTreeMap::from([(
            "sunrise:leaf".to_owned(),
            r#"{"feature":"sunrise:leaf_feature","placement":[]}"#.to_owned(),
        )]);
        for i in 0..8193 {
            features.insert(
                format!("sunrise:bush{i}"),
                format!(
                    r#"{{"type":"random_selector","features":[{choices}],"default":"sunrise:leaf"}}"#
                ),
            );
            placed.insert(
                format!("sunrise:bush{i}"),
                format!(r#"{{"feature":"sunrise:bush{i}","placement":[]}}"#),
            );
        }
        let catalog = FeatureCatalog::from_resources(&features, &placed, &tags).unwrap();
        let value: &RawValue = serde_json::from_str(r##""#sunrise:many""##).unwrap();
        let mut out = String::new();
        let error = catalog
            .expand_set(
                value,
                0,
                &mut Expansion {
                    remaining: 65536,
                    active: Vec::new(),
                },
                &mut out,
            )
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "invalid world generation field: feature resource expansion limit"
        );
    }

    #[test]
    fn named_set_expansion_preserves_order_and_matches_direct_list() {
        let features = BTreeMap::from([
            ("sunrise:f_a".to_owned(), r#"{"type":"no_op"}"#.to_owned()),
            (
                "sunrise:f_b".to_owned(),
                r#"{"type":"end_island"}"#.to_owned(),
            ),
            (
                "sunrise:f_c".to_owned(),
                r#"{"type":"end_platform"}"#.to_owned(),
            ),
            (
                "sunrise:cycle".to_owned(),
                r##"{"type":"sequence","features":"#sunrise:cyclic"}"##.to_owned(),
            ),
        ]);
        let placed = BTreeMap::from([
            (
                "sunrise:first".to_owned(),
                r#"{"feature":"sunrise:f_a","placement":[{"type":"count","count":1}]}"#.to_owned(),
            ),
            (
                "sunrise:second".to_owned(),
                r#"{"feature":"sunrise:f_b","placement":[{"type":"in_square"}]}"#.to_owned(),
            ),
            (
                "minecraft:third".to_owned(),
                r#"{"feature":"sunrise:f_c","placement":[]}"#.to_owned(),
            ),
            (
                "sunrise:cycle".to_owned(),
                r#"{"feature":"sunrise:cycle","placement":[]}"#.to_owned(),
            ),
        ]);
        let mut tags = TagDefinitions::default();
        tags.apply_json(
            "sunrise:inner",
            "test",
            r#"{"values":["sunrise:second","sunrise:first","sunrise:second"]}"#,
        )
        .unwrap();
        tags.apply_json(
            "minecraft:ordered",
            "test",
            r##"{"values":["#sunrise:inner",{"id":"sunrise:missing","required":false},"third","sunrise:first"]}"##,
        )
        .unwrap();
        tags.apply_json("minecraft:empty", "test", r#"{"values":[]}"#)
            .unwrap();
        tags.apply_json("sunrise:cyclic", "test", r#"{"values":["sunrise:cycle"]}"#)
            .unwrap();
        let catalog = FeatureCatalog::from_resources(&features, &placed, &tags).unwrap();

        let mut tag_work = Expansion {
            remaining: 65536,
            active: Vec::new(),
        };
        let mut tag_out = String::new();
        catalog
            .expand_set(
                serde_json::from_str::<&RawValue>(r##""#ordered""##).unwrap(),
                0,
                &mut tag_work,
                &mut tag_out,
            )
            .unwrap();

        let mut list_work = Expansion {
            remaining: 65536,
            active: Vec::new(),
        };
        let mut list_out = String::new();
        catalog
            .expand_set(
                serde_json::from_str::<&RawValue>(
                    r#"["sunrise:second","sunrise:first","minecraft:third"]"#,
                )
                .unwrap(),
                0,
                &mut list_work,
                &mut list_out,
            )
            .unwrap();

        assert_eq!(tag_out, list_out);
        assert_eq!(tag_work.remaining, list_work.remaining);
        assert!(tag_work.active.is_empty());

        // Single named placed feature expands identically to a one-element list
        // and decodes through sequence/overlay/simple_random_selector.
        let mut single_work = Expansion {
            remaining: 65536,
            active: Vec::new(),
        };
        let mut single_out = String::new();
        catalog
            .expand_set(
                serde_json::from_str::<&RawValue>(r#""third""#).unwrap(),
                0,
                &mut single_work,
                &mut single_out,
            )
            .unwrap();
        let mut one_list_work = Expansion {
            remaining: 65536,
            active: Vec::new(),
        };
        let mut one_list_out = String::new();
        catalog
            .expand_set(
                serde_json::from_str::<&RawValue>(r#"["minecraft:third"]"#).unwrap(),
                0,
                &mut one_list_work,
                &mut one_list_out,
            )
            .unwrap();
        assert_eq!(single_out, one_list_out);
        assert_eq!(single_work.remaining, one_list_work.remaining);
        match catalog
            .feature(r#"{"type":"sequence","features":"sunrise:second"}"#)
            .unwrap()
        {
            FeatureDefinition::Sequence(items) => assert_eq!(items.len(), 1),
            other => panic!("expected Sequence, got {other:?}"),
        }

        // Named empty tag preserves canonical tag marker and decodes empty.
        let mut empty_out = String::new();
        catalog
            .expand_set(
                serde_json::from_str::<&RawValue>(r##""#empty""##).unwrap(),
                0,
                &mut Expansion {
                    remaining: 65536,
                    active: Vec::new(),
                },
                &mut empty_out,
            )
            .unwrap();
        assert_eq!(empty_out, r##""#minecraft:empty""##);
        match catalog
            .feature(r##"{"type":"sequence","features":"#empty"}"##)
            .unwrap()
        {
            FeatureDefinition::Sequence(items) => assert!(items.is_empty()),
            other => panic!("expected empty Sequence, got {other:?}"),
        }

        // Cycles through named tags and unknown references/tags fail with the expected errors.
        let cycle_err = catalog.placed_feature(r#""sunrise:cycle""#).unwrap_err();
        assert_eq!(
            cycle_err.to_string(),
            "cyclic feature reference sunrise:cycle"
        );
        let unknown_tag = catalog
            .feature(r##"{"type":"sequence","features":"#sunrise:unknown"}"##)
            .unwrap_err();
        assert_eq!(
            unknown_tag.to_string(),
            "unknown placed-feature tag sunrise:unknown"
        );
        let unknown_single = catalog
            .feature(r#"{"type":"sequence","features":"sunrise:missing"}"#)
            .unwrap_err();
        assert_eq!(
            unknown_single.to_string(),
            "unknown feature reference sunrise:missing"
        );
    }

    #[test]
    fn large_named_set_hits_visit_budget_early_without_staging_remaining_members() {
        let branch = format!(
            r#"{{"type":"sequence","features":[{}]}}"#,
            vec![r#""sunrise:leaf""#; 8192].join(",")
        );
        let heavy = format!(
            r#"{{"type":"sequence","features":[{}]}}"#,
            [r#""sunrise:branch""#; 9].join(",")
        );
        let features = BTreeMap::from([
            (
                "sunrise:leaf_f".to_owned(),
                r#"{"type":"no_op"}"#.to_owned(),
            ),
            ("sunrise:branch".to_owned(), branch),
            ("sunrise:heavy".to_owned(), heavy),
            (
                "sunrise:cycle".to_owned(),
                r#"{"type":"sequence","features":["sunrise:cycle"]}"#.to_owned(),
            ),
        ]);
        let mut placed = BTreeMap::from([
            (
                "sunrise:leaf".to_owned(),
                r#"{"feature":"sunrise:leaf_f","placement":[]}"#.to_owned(),
            ),
            (
                "sunrise:branch".to_owned(),
                r#"{"feature":"sunrise:branch","placement":[]}"#.to_owned(),
            ),
            (
                "sunrise:heavy".to_owned(),
                r#"{"feature":"sunrise:heavy","placement":[]}"#.to_owned(),
            ),
            (
                "sunrise:cycle".to_owned(),
                r#"{"feature":"sunrise:cycle","placement":[]}"#.to_owned(),
            ),
        ]);
        let mut tag_values = String::from(r#"{"values":["sunrise:heavy","sunrise:cycle""#);
        for i in 0..10_000 {
            let id = format!("sunrise:tail{i}");
            tag_values.push_str(",\"");
            tag_values.push_str(&id);
            tag_values.push('"');
            placed.insert(
                id,
                r#"{"feature":"sunrise:leaf_f","placement":[]}"#.to_owned(),
            );
        }
        tag_values.push_str("]}");
        let mut tags = TagDefinitions::default();
        tags.apply_json("sunrise:early", "test", &tag_values)
            .unwrap();
        let mut catalog = FeatureCatalog::from_resources(&features, &placed, &tags).unwrap();

        // Hitting the 65,536-visit budget in member 0 stops before member 1's
        // cycle or any of the 10,000 remaining members are visited.
        let mut work = Expansion {
            remaining: 65536,
            active: Vec::new(),
        };
        let mut out = String::new();
        let err = catalog
            .expand_set(
                serde_json::from_str::<&RawValue>(r##""#sunrise:early""##).unwrap(),
                0,
                &mut work,
                &mut out,
            )
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid world generation field: feature resource expansion limit"
        );
        assert_eq!(work.remaining, 0);

        // Even when a bound tag exceeds the old 1,048,576-member ceiling,
        // budget exhaustion on member 0 returns immediately without staging or
        // reserving capacity for the remaining members.
        let mut over_million = Vec::with_capacity((1 << 20) + 1);
        over_million.push("sunrise:heavy".to_owned());
        over_million.push("sunrise:cycle".to_owned());
        over_million.resize((1 << 20) + 1, "sunrise:leaf".to_owned());
        catalog
            .tags
            .insert("sunrise:over_million".to_owned(), over_million);

        let mut work = Expansion {
            remaining: 65536,
            active: Vec::new(),
        };
        let mut out = String::new();
        let err = catalog
            .expand_set(
                serde_json::from_str::<&RawValue>(r##""#sunrise:over_million""##).unwrap(),
                0,
                &mut work,
                &mut out,
            )
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid world generation field: feature resource expansion limit"
        );
        assert_eq!(work.remaining, 0);
        // Output only holds the partial expansion of member 0, nowhere near
        // staging 1,048,577 members.
        assert!(out.capacity() < 4 * 1024 * 1024);
    }
}
