//! Block entity data on items for tools/test_pick_block_data_parity.py: reads
//! one JSON case per line (see VanillaPickBlockDataOracle) and prints the
//! picked item's component patch, a tab, then the placed block entity.
//!
//! usage: pick_block_data_fixture RESOURCES INPUT OUTPUT
use serde_json::Value;
use std::{collections::HashMap, fs, path::Path};
use sunrise_client::block_entity_item::{pick_with_defaults, place_with_load_result};
use sunrise_client::block_entity_nbt::canonical;
use sunrise_core::java_number::{double_to_string, float_to_string};
use sunrise_core::nbt::{Compound, Tag, parse_snbt};

const USAGE: &str = "usage: pick_block_data_fixture RESOURCES INPUT OUTPUT";

/// ParityData.canon: sorted keys, typed numbers, Java's float text.
fn canon(tag: &Tag, out: &mut String) {
    let join = |out: &mut String, prefix: &str, items: Vec<String>| {
        out.push_str(prefix);
        out.push_str(&items.join(","));
        out.push(']');
    };
    match tag {
        Tag::Float(v) => out.push_str(&format!("{}f", float_to_string(f32::from_bits(*v)))),
        Tag::Double(v) => out.push_str(&format!("{}d", double_to_string(f64::from_bits(*v)))),
        Tag::List(items) => join(
            out,
            "[",
            items
                .iter()
                .map(|t| {
                    let mut s = String::new();
                    canon(t, &mut s);
                    s
                })
                .collect(),
        ),
        Tag::Compound(map) => {
            let mut keys: Vec<_> = map.iter().map(|(k, v)| (k.to_string_lossy(), v)).collect();
            keys.sort_by(|a, b| a.0.cmp(&b.0));
            out.push('{');
            for (i, (k, v)) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&k);
                out.push(':');
                canon(v, out);
            }
            out.push('}');
        }
        other => out.push_str(&sunrise_client::item_data::canon_tag(other)),
    }
}

fn snbt(value: &Value) -> Option<Tag> {
    parse_snbt(value.as_str()?).ok().map(|(tag, _)| tag)
}

fn case(line: &str, prototypes: &HashMap<String, Compound>) -> Option<String> {
    let case: Value = serde_json::from_str(line).ok()?;
    let saved = canonical(&snbt(&case["nbt"])?)?;
    // The block's item has the block's id in every case.
    let prototype = prototypes.get(case["block"].as_str()?);
    let picked = pick_with_defaults(&saved, prototype);
    let patch = match case.get("patch") {
        Some(p) => match snbt(p)? {
            Tag::Compound(c) => c,
            _ => return None,
        },
        None => picked.clone(),
    };
    let target = canonical(&snbt(&case["target"])?)?;
    let (placed, _) = place_with_load_result(&target, &patch, case["op"].as_bool()?, prototype);
    let Tag::Compound(mut placed) = placed else {
        return None;
    };
    // keepPacked is the chunk's, not saveWithFullMetadata's.
    placed.remove(&"keepPacked".into());
    let mut out = String::new();
    canon(&Tag::Compound(picked), &mut out);
    out.push('\t');
    canon(&Tag::Compound(placed), &mut out);
    Some(out)
}

pub fn main() -> sunrise_client::Result<()> {
    let args: Vec<String> = crate::args().collect();
    let defaults = sunrise_world::item_defaults::read(Path::new(args.get(1).ok_or(USAGE)?))?;
    let prototypes = sunrise_world::loot::copy::component_defaults(&defaults)?;
    let input = fs::read_to_string(args.get(2).ok_or(USAGE)?)?;
    let lines: Vec<String> = input
        .lines()
        .map(|line| case(line, &prototypes).unwrap_or_else(|| "error".to_owned()))
        .collect();
    fs::write(args.get(3).ok_or(USAGE)?, lines.join("\n") + "\n")?;
    Ok(())
}
