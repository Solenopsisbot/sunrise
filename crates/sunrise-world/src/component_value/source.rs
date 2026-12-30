//! Persistent component codecs, without protocol state or registry-number assumptions.
use super::{
    Patch, Template, Value,
    consume_effects::{self, Admitted},
};
use crate::item_defaults::{VANILLA_STACK_CEILING, stack_ceiling, stack_count_in_range};
use sunrise_core::nbt::Tag;

type Result<T, E = String> = std::result::Result<T, E>;
/// `Identifier.CODEC`: default the namespace, never substitute a registry entry.
pub fn identifier(s: &str) -> Result<String> {
    normalized_identifier(s).map(std::borrow::Cow::into_owned)
}

/// The saved component codec's identifier admission without cloning qualified names.
#[doc(hidden)]
pub fn normalized_identifier(s: &str) -> Result<std::borrow::Cow<'_, str>> {
    codec_identifier(s, false)
}

/// `Identifier.CODEC` checks the characters in each part, even for an empty path.
fn codec_identifier(s: &str, allow_empty_path: bool) -> Result<std::borrow::Cow<'_, str>> {
    use std::borrow::Cow;
    let (namespace, path) = s.split_once(':').unwrap_or(("", s));
    if (!allow_empty_path && path.is_empty())
        || !namespace
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-".contains(&c))
        || !path
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"/_.-".contains(&c))
    {
        return Err(format!("invalid identifier {s}"));
    }
    Ok(if namespace.is_empty() {
        Cow::Owned(format!("minecraft:{path}"))
    } else {
        Cow::Borrowed(s)
    })
}

fn string(t: &Tag) -> Result<String> {
    if let Tag::String(s) = t {
        Ok(s.to_string_lossy())
    } else {
        Err("expected string".into())
    }
}
fn ident(t: &Tag) -> Result<Value> {
    Ok(Value::string(&identifier(&string(t)?)?))
}
fn int(t: &Tag) -> Result<Value> {
    integer(t).map(Value::Int)
}
fn integer(t: &Tag) -> Result<i32> {
    Ok(match t {
        Tag::Long(v) => *v as i32,
        _ => number(t)? as i32,
    })
}
fn number(t: &Tag) -> Result<f64> {
    Ok(match t {
        Tag::Byte(v) => *v as f64,
        Tag::Short(v) => *v as f64,
        Tag::Int(v) => *v as f64,
        Tag::Long(v) => *v as f64,
        Tag::Float(v) => f32::from_bits(*v) as f64,
        Tag::Double(v) => f64::from_bits(*v),
        _ => return Err("expected number".into()),
    })
}
fn float(t: &Tag) -> Result<Value> {
    Ok(if let Tag::Float(v) = t {
        Value::Float(*v)
    } else {
        Value::Float((number(t)? as f32).to_bits())
    })
}
fn double(t: &Tag) -> Result<Value> {
    Ok(if let Tag::Double(v) = t {
        Value::Double(*v)
    } else {
        Value::Double(number(t)?.to_bits())
    })
}
fn boolean(t: &Tag) -> Result<Value> {
    Ok(Value::Bool(number(t)? != 0.0))
}
/// `ComponentSerialization.CODEC`: normalize the decoded contents and style before
/// projection or hashing. A component list appends its tail to the first component.
fn text(t: &Tag, source: Source<'_>) -> Result<Value> {
    if let Some(project) = source.project_text {
        let tag = project(t).ok_or("invalid text component")?;
        let value = Value::from_nbt(&tag, &[]);
        sunrise_core::nbt::discard_tag(tag);
        return Ok(value);
    }
    if let Tag::String(s) = t {
        return Ok(Value::String(s.0.clone()));
    }
    let mut fields = text_fields(t, source)?;
    if fields.len() == 1 && fields[0].0 == Value::string("text") {
        return Ok(fields.pop().unwrap().1);
    }
    Ok(Value::Map(fields))
}

fn text_fields(t: &Tag, source: Source<'_>) -> Result<Vec<(Value, Value)>> {
    super::with_tree_stack(|| {
        match t {
            Tag::String(s) => return Ok(vec![(Value::string("text"), Value::String(s.0.clone()))]),
            Tag::List(items) => {
                let (first, siblings) = items.split_first().ok_or("empty text component list")?;
                let mut fields = text_fields(first, source)?;
                if !siblings.is_empty() {
                    let extra = Value::string("extra");
                    let siblings = siblings.iter().map(|item| text(item, source));
                    if let Some((_, Value::List(existing))) =
                        fields.iter_mut().find(|(k, _)| *k == extra)
                    {
                        for sibling in siblings {
                            existing.push(sibling?);
                        }
                    } else {
                        fields.push((extra, Value::List(siblings.collect::<Result<_>>()?)));
                    }
                }
                return Ok(fields);
            }
            Tag::Compound(_) => (),
            _ => return Err("expected text component".into()),
        }

        let mut r = Record {
            tag: t,
            fields: vec![],
        };
        if let Some(kind) = t.get("type") {
            text_contents(&mut r, &string(kind)?, source)?;
        } else {
            let mut result = Err("no matching text contents".into());
            for kind in [
                "text",
                "translatable",
                "keybind",
                "score",
                "selector",
                "nbt",
                "object",
            ] {
                let present = match kind {
                    "translatable" => t.get("translate").is_some(),
                    "object" => ["object", "sprite", "player"]
                        .into_iter()
                        .any(|k| t.get(k).is_some()),
                    _ => t.get(kind).is_some(),
                };
                if present {
                    result = text_contents(&mut r, kind, source);
                    if result.is_ok() {
                        break;
                    }
                    r.fields.clear();
                }
            }
            result?;
        }

        r.optional("extra", |v| {
            let values = list(v, |v| text(v, source))?;
            if matches!(&values, Value::List(items) if items.is_empty()) {
                return Err("empty extra text list".into());
            }
            Ok(values)
        })?;
        text_style(&mut r, source)?;
        Ok(r.fields)
    })
}

fn text_contents(r: &mut Record<'_>, kind: &str, source: Source<'_>) -> Result<()> {
    let t = r.tag;
    match kind {
        "text" => r.required("text", string_value),
        "translatable" => {
            r.required("translate", string_value)?;
            if matches!(t.get("fallback"), Some(Tag::String(_))) {
                r.required("fallback", string_value)?;
            }
            r.list("with", |v| {
                if number(v).is_ok() {
                    Ok(Value::from_nbt(v, &[]))
                } else {
                    text(v, source)
                }
            })
        }
        "keybind" => r.required("keybind", string_value),
        "score" => r.required("score", |v| {
            record(v, |r| {
                r.required("name", string_value)?;
                r.required("objective", string_value)
            })
        }),
        "selector" => {
            r.required("selector", string_value)?;
            r.optional("separator", |v| text(v, source))
        }
        "nbt" => {
            r.required("nbt", string_value)?;
            let interpret = matches!(t.get("interpret").map(boolean), Some(Ok(Value::Bool(true))));
            let plain = matches!(t.get("plain").map(boolean), Some(Ok(Value::Bool(true))));
            if interpret && plain {
                return Err("interpret and plain cannot both be enabled".into());
            }
            if interpret {
                r.fields
                    .push((Value::string("interpret"), Value::Bool(true)));
            }
            if plain {
                r.fields.push((Value::string("plain"), Value::Bool(true)));
            }
            let data = if let Some(data) = t.get("source") {
                string(data)?
            } else if matches!(t.get("entity"), Some(Tag::String(_))) {
                "entity".to_owned()
            } else if matches!(t.get("block"), Some(Tag::String(_))) {
                "block".to_owned()
            } else {
                "storage".to_owned()
            };
            match data.as_str() {
                "entity" => r.required("entity", string_value)?,
                "block" => r.required("block", string_value)?,
                "storage" => r.required("storage", text_identifier)?,
                _ => return Err("unknown text NBT source".into()),
            }
            // NbtContents uses a lenient optional, unlike SelectorContents.
            if let Some(separator) = t.get("separator").and_then(|v| text(v, source).ok()) {
                r.fields.push((Value::string("separator"), separator));
            }
            Ok(())
        }
        "object" => {
            let atlas = |r: &mut Record<'_>| {
                r.required("sprite", text_identifier)?;
                r.id("atlas", "minecraft:blocks", text_identifier)
            };
            let player = |r: &mut Record<'_>| {
                r.required("player", profile)?;
                r.b("hat", true)
            };
            match t.get("object").map(string).transpose()?.as_deref() {
                Some("atlas") => atlas(r)?,
                Some("player") => player(r)?,
                Some(_) => return Err("unknown text object contents".into()),
                None => {
                    if atlas(r).is_err() {
                        r.fields.clear();
                        player(r)?;
                    }
                }
            }
            r.optional("fallback", |v| text(v, source))
        }
        _ => Err(format!("unknown text contents {kind}")),
    }
}

/// `Style.Serializer.MAP_CODEC`: known fields are strict optional fields.
fn text_style(r: &mut Record<'_>, source: Source<'_>) -> Result<()> {
    r.optional("color", text_color)?;
    r.optional("shadow_color", |t| text_shadow_color(t).map(Value::Int))?;
    for key in [
        "bold",
        "italic",
        "underlined",
        "strikethrough",
        "obfuscated",
    ] {
        r.optional(key, boolean)?;
    }
    r.optional("insertion", string_value)?;
    r.optional("font", text_identifier)?;
    r.optional("click_event", |v| click_event(v, source))?;
    r.optional("hover_event", |v| hover_event(v, source))
}

/// `ExtraCodecs.ARGB_COLOR_CODEC`: a packed int or four floats in RGBA order.
pub fn text_shadow_color(t: &Tag) -> Result<i32> {
    if let Ok(color) = integer(t) {
        return Ok(color);
    }
    let value = list(t, float)?;
    let Value::List(values) = &value else {
        unreachable!()
    };
    let [
        Value::Float(red),
        Value::Float(green),
        Value::Float(blue),
        Value::Float(alpha),
    ] = values.as_slice()
    else {
        return Err("expected four shadow color channels".into());
    };
    let color = [*alpha, *red, *green, *blue].map(|bits| {
        let x = f32::from_bits(bits) * 255.0;
        let n = x as i32;
        (if x < n as f32 { n.wrapping_sub(1) } else { n }) as u8
    });
    Ok(i32::from_be_bytes(color))
}

fn text_identifier(t: &Tag) -> Result<Value> {
    Ok(Value::string(&codec_identifier(&string(t)?, true)?))
}

fn text_color(t: &Tag) -> Result<Value> {
    Ok(Value::string(&text_color_name(&string(t)?)?))
}

/// `TextColor.parseColor` followed by `TextColor.serialize`.
pub fn text_color_name(name: &str) -> Result<std::borrow::Cow<'_, str>> {
    if let Some(hex) = name.strip_prefix('#') {
        let negative = hex.starts_with('-');
        let hex = hex.strip_prefix(['+', '-']).unwrap_or(hex);
        let bad = || format!("invalid text color {name}");
        if hex.is_empty() {
            return Err(bad());
        }
        let mut value = 0;
        for unit in hex.encode_utf16() {
            let digit = sunrise_core::java_character::digit(unit, 16).ok_or_else(bad)?;
            value = (value << 4) | digit;
            if value > 0xff_ffff {
                return Err(bad());
            }
        }
        if negative && value != 0 {
            return Err(bad());
        }
        return Ok(format!("#{value:06X}").into());
    }
    sunrise_core::text::named_color(name)
        .map(|_| name.into())
        .ok_or_else(|| format!("invalid text color {name}"))
}

fn click_event(t: &Tag, source: Source<'_>) -> Result<Value> {
    record(t, |r| {
        let action = string(t.get("action").ok_or("missing click action")?)?;
        r.fields
            .push((Value::string("action"), Value::string(&action)));
        match action.as_str() {
            "open_url" => r.required("url", |v| {
                if !sunrise_core::text::untrusted_http_url(&string(v)?) {
                    return Err("invalid click URL".into());
                }
                string_value(v)
            }),
            "run_command" | "suggest_command" => r.required("command", |v| {
                let Tag::String(s) = v else {
                    return Err("expected command string".into());
                };
                if s.0
                    .iter()
                    .any(|&unit| unit < 32 || unit == 127 || unit == 167)
                {
                    return Err("disallowed click command character".into());
                }
                Ok(Value::String(s.0.clone()))
            }),
            "change_page" => r.required("page", |v| {
                let page = int(v)?;
                if matches!(page, Value::Int(n) if n > 0) {
                    Ok(page)
                } else {
                    Err("click page must be positive".into())
                }
            }),
            "copy_to_clipboard" => r.required("value", string_value),
            "custom" => {
                r.required("id", text_identifier)?;
                r.optional("payload", |v| Ok(Value::from_nbt(v, &[])))
            }
            "show_dialog" => r.required("dialog", |v| {
                if let Tag::String(_) = v {
                    return text_identifier(v);
                }
                let Tag::Compound(fields) = v else {
                    return Err("expected dialog holder or inline dialog".into());
                };
                let kind = text_identifier(v.get("type").ok_or("missing dialog type")?)?;
                if ![
                    "minecraft:notice",
                    "minecraft:server_links",
                    "minecraft:dialog_list",
                    "minecraft:multi_action",
                    "minecraft:confirmation",
                ]
                .into_iter()
                .any(|name| kind == Value::string(name))
                {
                    return Err("unknown inline dialog type".into());
                }
                // The dialog's body and actions have their own traversal. Do not
                // interpret opaque custom payloads there as text or item components.
                crate::item_defaults::validate_dialog_tag(v)?;
                let mut normalized = vec![
                    (Value::string("type"), kind),
                    (
                        Value::string("title"),
                        text(v.get("title").ok_or("missing dialog title")?, source)?,
                    ),
                ];
                for (key, value) in fields {
                    match key.to_string_lossy().as_str() {
                        "type" | "title" => (),
                        "external_title" => {
                            normalized.push((Value::string("external_title"), text(value, source)?))
                        }
                        _ => normalized
                            .push((Value::String(key.0.clone()), Value::from_nbt(value, &[]))),
                    }
                }
                Ok(Value::Map(normalized))
            }),
            _ => Err(format!("invalid click action {action}")),
        }
    })
}

fn hover_event(t: &Tag, source: Source<'_>) -> Result<Value> {
    record(t, |r| {
        let action = string(t.get("action").ok_or("missing hover action")?)?;
        r.fields
            .push((Value::string("action"), Value::string(&action)));
        match action.as_str() {
            "show_text" => r.required("value", |v| text(v, source)),
            "show_entity" => {
                r.required("id", text_identifier)?;
                r.required("uuid", |v| {
                    if let Tag::String(s) = v {
                        let uuid = sunrise_core::text::parse_java_uuid(&s.to_string_lossy())
                            .ok_or("invalid hover entity UUID")?;
                        return Ok(Value::IntArray(
                            [96, 64, 32, 0].map(|shift| (uuid >> shift) as i32).to_vec(),
                        ));
                    }
                    // `UUIDUtil.CODEC`, shared with the profile decoders.
                    let (id, true) = crate::profile_codec::uuid_codec_nbt(v)
                        .ok_or("hover entity UUID must have four integers")?
                    else {
                        return Err("hover entity UUID must have four integers".into());
                    };
                    Ok(Value::IntArray(
                        [96, 64, 32, 0].map(|shift| (id >> shift) as i32).to_vec(),
                    ))
                })?;
                r.optional("name", |v| text(v, source))
            }
            "show_item" => {
                // ShowItem flattens ItemStackTemplate.MAP_CODEC into the event map.
                // Text is codec NBT, even when its outer component came from datafixing.
                let mut item = template_tag(
                    t,
                    Source {
                        upgraded: false,
                        ..source
                    },
                )?;
                r.fields
                    .push((Value::string("id"), Value::string(&item.item)));
                if item.count != 1 {
                    r.fields
                        .push((Value::string("count"), Value::Int(item.count)));
                }
                if !item.patch.is_empty() {
                    let patch = std::mem::take(&mut item.patch)
                        .into_iter()
                        .map(|(id, value)| match value {
                            Some(value) => (Value::string(&id), value),
                            None => (Value::string(&format!("!{id}")), Value::Map(vec![])),
                        })
                        .collect();
                    r.fields
                        .push((Value::string("components"), Value::Map(patch)));
                }
                Ok(())
            }
            _ => Err(format!("invalid hover action {action}")),
        }
    })
}

fn list(t: &Tag, f: impl Fn(&Tag) -> Result<Value>) -> Result<Value> {
    let values = match t {
        Tag::List(v) => v.iter().map(f).collect::<Result<_>>()?,
        Tag::ByteArray(v) => v
            .iter()
            .map(|v| f(&Tag::Byte(*v as i8)))
            .collect::<Result<_>>()?,
        Tag::IntArray(v) => v.iter().map(|v| f(&Tag::Int(*v))).collect::<Result<_>>()?,
        Tag::LongArray(v) => v.iter().map(|v| f(&Tag::Long(*v))).collect::<Result<_>>()?,
        _ => return Err("expected list".into()),
    };
    Ok(Value::List(values))
}
fn integer_list(t: &Tag) -> Result<Vec<i32>> {
    match t {
        Tag::IntArray(v) => Ok(v.clone()),
        Tag::List(v) => v.iter().map(integer).collect(),
        Tag::ByteArray(v) => Ok(v.iter().map(|&value| i32::from(value as i8)).collect()),
        Tag::LongArray(v) => Ok(v.iter().map(|&value| value as i32).collect()),
        _ => Err("expected list".into()),
    }
}

fn map(t: &Tag, f: impl Fn(&Tag) -> Result<Value>) -> Result<Value> {
    let Tag::Compound(v) = t else {
        return Err("expected map".into());
    };
    Ok(Value::Map(
        v.iter()
            .map(|(k, v)| Ok((Value::String(k.0.clone()), f(v)?)))
            .collect::<Result<_>>()?,
    ))
}
fn holder_set(t: &Tag) -> Result<Value> {
    match t {
        Tag::String(_) => {
            let s = string(t)?;
            Ok(Value::string(&if let Some(s) = s.strip_prefix('#') {
                format!("#{}", identifier(s)?)
            } else {
                identifier(&s)?
            }))
        }
        Tag::List(v) if v.len() == 1 => ident(&v[0]),
        Tag::List(_) => list(t, ident),
        _ => Err("expected registry holder set".into()),
    }
}
fn sound(t: &Tag) -> Result<Value> {
    if matches!(t, Tag::String(_)) {
        return ident(t);
    }
    record(t, |r| {
        r.required("sound_id", ident)?;
        r.lenient("range", float);
        Ok(())
    })
}
fn holder(t: &Tag, direct: impl Fn(&Tag) -> Result<Value>) -> Result<Value> {
    if matches!(t, Tag::String(_)) {
        ident(t)
    } else {
        direct(t)
    }
}
struct Record<'a> {
    tag: &'a Tag,
    fields: Vec<(Value, Value)>,
}
impl Record<'_> {
    fn required(&mut self, name: &str, f: impl Fn(&Tag) -> Result<Value>) -> Result<()> {
        let v = self
            .tag
            .get(name)
            .ok_or_else(|| format!("missing {name}"))?;
        self.fields.push((Value::string(name), f(v)?));
        Ok(())
    }
    fn optional(&mut self, name: &str, f: impl Fn(&Tag) -> Result<Value>) -> Result<()> {
        if let Some(v) = self.tag.get(name) {
            self.fields.push((Value::string(name), f(v)?));
        }
        Ok(())
    }
    /// A field that is left out when its value does not decode.
    fn lenient(&mut self, name: &str, f: impl Fn(&Tag) -> Result<Value>) {
        if let Some(value) = self.tag.get(name).and_then(|v| f(v).ok()) {
            self.fields.push((Value::string(name), value));
        }
    }
    fn default(
        &mut self,
        name: &str,
        default: Value,
        f: impl Fn(&Tag) -> Result<Value>,
    ) -> Result<()> {
        if let Some(v) = self.tag.get(name) {
            let v = f(v)?;
            if v != default {
                self.fields.push((Value::string(name), v));
            }
        }
        Ok(())
    }
    fn i(&mut self, name: &str, default: i32, limit: Limit) -> Result<()> {
        self.default(name, Value::Int(default), limit.of(int))
    }
    fn f(&mut self, name: &str, default: f32) -> Result<()> {
        self.default(name, Value::Float(default.to_bits()), float)
    }
    fn f_in(&mut self, name: &str, default: f32, limit: Limit) -> Result<()> {
        self.default(name, Value::Float(default.to_bits()), limit.of(float))
    }
    fn b(&mut self, name: &str, default: bool) -> Result<()> {
        self.default(name, Value::Bool(default), boolean)
    }
    fn id(&mut self, name: &str, default: &str, f: impl Fn(&Tag) -> Result<Value>) -> Result<()> {
        self.default(name, Value::string(default), f)
    }
    fn list(&mut self, name: &str, f: impl Fn(&Tag) -> Result<Value>) -> Result<()> {
        self.default(name, Value::List(vec![]), |v| list(v, &f))
    }
}
fn record(t: &Tag, f: impl FnOnce(&mut Record<'_>) -> Result<()>) -> Result<Value> {
    if !matches!(t, Tag::Compound(_)) {
        return Err("expected record".into());
    }
    let mut r = Record {
        tag: t,
        fields: vec![],
    };
    f(&mut r)?;
    Ok(Value::Map(r.fields))
}
fn filterable(t: &Tag, f: impl Fn(&Tag) -> Result<Value>) -> Result<Value> {
    if t.get("raw").is_some() {
        record(t, |r| {
            r.required("raw", &f)?;
            r.optional("filtered", &f)
        })
    } else {
        Ok(Value::Map(vec![(Value::string("raw"), f(t)?)]))
    }
}
fn string_value(t: &Tag) -> Result<Value> {
    let Tag::String(s) = t else {
        return Err("expected string".into());
    };
    Ok(Value::String(s.0.clone()))
}
fn unit(t: &Tag) -> Result<Value> {
    if !matches!(t, Tag::Compound(_)) {
        return Err("not a map".into());
    }
    Ok(Value::Map(vec![]))
}
fn effect_details(t: &Tag, with_id: bool) -> Result<Value> {
    super::with_tree_stack(|| {
        record(t, |r| {
            if with_id {
                r.required("id", ident)?;
            }
            r.default("amplifier", Value::Byte(0), |v| {
                let Value::Int(v) = int(v)? else {
                    unreachable!()
                };
                Ok(Value::Byte(v as i8))
            })?;
            r.default("duration", Value::Int(0), int)?;
            r.b("ambient", false)?;
            r.b("show_particles", true)?;
            let particles = t
                .get("show_particles")
                .map(boolean)
                .transpose()?
                .unwrap_or(Value::Bool(true));
            let icon = t
                .get("show_icon")
                .map(boolean)
                .transpose()?
                .unwrap_or(particles);
            r.fields.push((Value::string("show_icon"), icon));
            r.optional("hidden_effect", |v| effect_details(v, false))
        })
    })
}
type AdmittedLookup<'a> = dyn Fn(&Tag) -> Option<Admitted> + 'a;
type ProjectedEffect<'a> = dyn Fn(&Admitted) + 'a;

#[derive(Clone, Copy)]
struct EffectProjection<'a> {
    retained: &'a AdmittedLookup<'a>,
    projected: &'a ProjectedEffect<'a>,
}

#[derive(Clone, Copy)]
enum EffectSource<'a> {
    Decode,
    Project(EffectProjection<'a>),
    /// This patch is about to be materialized by the item reader. Keep the saved
    /// fields so it can run the registered codec once, at the owning stack.
    Preserve,
}

fn consume_effect(t: &Tag, source: Source<'_>) -> Result<Option<Value>> {
    let kind = identifier(&string(
        t.get("type").ok_or("missing consume effect type")?,
    )?)?;
    let Tag::Compound(fields) = t else {
        return Err("consume effect is not a map".into());
    };
    let registered = match source.effects {
        EffectSource::Decode => consume_effects::admit(&kind, fields)?,
        EffectSource::Preserve => None,
        EffectSource::Project(projection) => match (projection.retained)(t) {
            None if source.deferred_template => {
                // The registered codec reports any refusal. Keep the siblings of a
                // refused effect when projecting a live template to the network.
                let Ok(effect) = consume_effects::admit(&kind, fields) else {
                    return Ok(None);
                };
                if let Some(effect) = &effect {
                    (projection.projected)(effect);
                }
                effect
            }
            retained => retained,
        },
    };
    if let Some(effect) = registered {
        return Ok(Some(Value::RegisteredConsumeEffect(effect)));
    }
    record(t, |r| {
        r.fields.push((Value::string("type"), Value::string(&kind)));
        match kind.as_str() {
            "minecraft:apply_effects" => {
                r.required("effects", |v| list(v, |v| effect_details(v, true)))?;
                r.f_in("probability", 1.0, Limit::UNIT)?;
            }
            "minecraft:remove_effects" => r.required("effects", holder_set)?,
            "minecraft:clear_all_effects" => (),
            "minecraft:teleport_randomly" => {
                r.f_in("diameter", 16.0, Limit::FLOAT_POSITIVE)?;
                r.b("directional_particles", true)?;
            }
            "minecraft:play_sound" => r.required("sound", sound)?,
            _ if kind.starts_with("minecraft:") => {
                return Err(format!("unknown consume effect {kind}"));
            }
            _ => {
                let type_key = "type".into();
                r.fields
                    .extend(fields.iter().filter(|(key, _)| *key != &type_key).map(
                        |(key, value)| (Value::String(key.0.clone()), Value::from_nbt(value, &[])),
                    ));
            }
        }
        Ok(())
    })
    .map(Some)
}
fn explosion(t: &Tag) -> Result<Value> {
    let colors = |v: &Tag| {
        Ok(Value::List(
            integer_list(v)?.into_iter().map(Value::Int).collect(),
        ))
    };
    record(t, |r| {
        r.required("shape", EXPLOSION_SHAPE.of(string_value))?;
        r.default("colors", Value::List(vec![]), colors)?;
        r.default("fade_colors", Value::List(vec![]), colors)?;
        r.b("has_trail", false)?;
        r.b("has_twinkle", false)
    })
}
fn trim_material(t: &Tag, source: Source<'_>) -> Result<Value> {
    record(t, |r| {
        r.required("palette_id", ident)?;
        r.required("description", |v| text(v, source))
    })
}
fn trim_pattern(t: &Tag, source: Source<'_>) -> Result<Value> {
    record(t, |r| {
        r.required("asset_id", ident)?;
        r.required("description", |v| text(v, source))?;
        if t.get("decal").is_some() {
            r.required("decal", boolean)
        } else {
            r.fields.push((Value::string("decal"), Value::Bool(false)));
            Ok(())
        }
    })
}
fn instrument(t: &Tag, source: Source<'_>) -> Result<Value> {
    record(t, |r| {
        r.required("sound_event", sound)?;
        r.required("use_duration", Limit::FLOAT_NOT_NEGATIVE.of(float))?;
        r.required("range", Limit::FLOAT_POSITIVE.of(float))?;
        r.i("durability_damage", 0, Limit::NOT_NEGATIVE)?;
        r.required("description", |v| text(v, source))
    })
}
fn banner(t: &Tag) -> Result<Value> {
    record(t, |r| {
        r.required("asset_id", ident)?;
        r.required("translation_key", string_value)
    })
}
fn kinetic(t: &Tag) -> Result<Value> {
    record(t, |r| {
        r.required("max_duration_ticks", Limit::NOT_NEGATIVE.of(int))?;
        r.f("min_speed", 0.0)?;
        r.f("min_relative_speed", 0.0)
    })
}
fn resolvable(t: &Tag, f: impl Fn(&Tag) -> Result<Value>) -> Result<Value> {
    if matches!(t, Tag::String(_)) {
        ident(t)
    } else {
        f(t)
    }
}

fn no_native(_: &str) -> bool {
    false
}

fn defer_native(id: &str) -> bool {
    !id.starts_with("minecraft:")
}

type TextProjection<'a> = dyn Fn(&Tag) -> Option<Tag> + 'a;

#[derive(Clone, Copy)]
struct Source<'a> {
    upgraded: bool,
    is_native: &'a dyn Fn(&str) -> bool,
    has_item: Option<&'a dyn Fn(&str) -> bool>,
    effects: EffectSource<'a>,
    project_text: Option<&'a TextProjection<'a>>,
    deferred_template: bool,
    /// The highest `max_stack_size` the patched item takes.
    stack_ceiling: i32,
}
impl Source<'_> {
    const SAVED: Self = Self {
        upgraded: false,
        is_native: &no_native,
        has_item: None,
        effects: EffectSource::Decode,
        project_text: None,
        deferred_template: false,
        stack_ceiling: VANILLA_STACK_CEILING,
    };

    fn component_type(self, id: &str) -> Result<()> {
        if super::types::builtin_component_id(id).is_some() || (self.is_native)(id) {
            Ok(())
        } else {
            Err(format!("unknown component type {id}"))
        }
    }
}

#[doc(hidden)]
pub fn validate_template_count(item: &str, count: i32) -> Result<()> {
    if !stack_count_in_range(item, count.into()) {
        return Err(format!("template count outside 1..{}", stack_ceiling(item)));
    }
    Ok(())
}

/// `ItemStackTemplate.CODEC`: source admission, not the signed native stream codec.
pub fn template_from_tag(t: &Tag) -> Result<Template> {
    template_tag(t, Source::SAVED)
}

/// Validate an `ItemStackTemplate` tag while deferring non-`minecraft:` native component IDs.
pub fn validate_template_tag_with_deferred_native(t: &Tag) -> Result<()> {
    template_tag(
        t,
        Source {
            is_native: &defer_native,
            ..Source::SAVED
        },
    )
    .map(|_| ())
}

/// `ItemStack.MAP_CODEC`: strict compound admission against the active component registry.
/// `has_item` resolves the outer item and every nested one (a bundle's contents, for example).
pub fn item_stack_from_tag_with(
    t: &Tag,
    is_native: impl Fn(&str) -> bool,
    has_item: &dyn Fn(&str) -> bool,
) -> Result<Template> {
    if !matches!(t, Tag::Compound(_)) {
        return Err("argument.nbt.expected.compound".into());
    }
    compound_template_tag(
        t,
        Source {
            is_native: &is_native,
            has_item: Some(has_item),
            effects: EffectSource::Preserve,
            ..Source::SAVED
        },
    )
}

fn template_tag(t: &Tag, source: Source<'_>) -> Result<Template> {
    if matches!(t, Tag::String(_)) {
        let item = identifier(&string(t)?)?;
        if item == "minecraft:air" {
            return Err("air is not a template item".into());
        }
        if let Some(has_item) = source.has_item
            && !has_item(&item)
        {
            return Err(format!("unknown item {item}"));
        }
        return Ok(Template {
            item,
            count: 1,
            patch: vec![],
        });
    }
    compound_template_tag(t, source)
}

fn compound_template_tag(t: &Tag, source: Source<'_>) -> Result<Template> {
    let item = identifier(&string(t.get("id").ok_or("missing template item")?)?)?;
    if item == "minecraft:air" {
        return Err("air is not a template item".into());
    }
    if let Some(has_item) = source.has_item
        && !has_item(&item)
    {
        return Err(format!("unknown item {item}"));
    }
    let count = t
        .get("count")
        .map(int)
        .transpose()?
        .unwrap_or(Value::Int(1));
    let Value::Int(count) = count else {
        unreachable!()
    };
    if source.upgraded {
        if count == 0 {
            return Err("native template count must be nonzero".into());
        }
    } else {
        validate_template_count(&item, count)?;
    }
    let patch = t
        .get("components")
        .map(|c| {
            template_patch(
                c,
                Source {
                    stack_ceiling: stack_ceiling(&item),
                    ..source
                },
            )
        })
        .transpose()?
        .unwrap_or_default();
    Ok(Template { item, count, patch })
}

/// Decode a `DataComponentPatch` and encode its persistent form, as carried by `HoverEvent.ShowItem`.
/// Resolve inner item and native component IDs against the caller's registries,
/// and project embedded text through the caller's registry-aware component codec.
pub fn normalize_template_patch(
    tag: &Tag,
    has_item: &dyn Fn(&str) -> bool,
    is_native: fn(&str) -> bool,
    project_text: &TextProjection<'_>,
) -> Result<Option<Tag>> {
    let patch = template_patch(
        tag,
        Source {
            has_item: Some(has_item),
            is_native: &is_native,
            project_text: Some(project_text),
            ..Source::SAVED
        },
    )?;
    super::template_patch_tag(&patch, super::Projection::Codec)
}

/// Decode a `DataComponentPatch` (`DataComponentPatch.CODEC`) against the caller's registries.
pub(crate) fn decode_template_patch_with(
    tag: &Tag,
    is_native: &dyn Fn(&str) -> bool,
    has_item: &dyn Fn(&str) -> bool,
) -> Result<Patch> {
    template_patch(
        tag,
        Source {
            has_item: Some(has_item),
            is_native,
            ..Source::SAVED
        },
    )
}

fn template_patch(tag: &Tag, source: Source<'_>) -> Result<Patch> {
    let Tag::Compound(components) = tag else {
        return Err("template components are not a map".into());
    };
    let mut patch = Vec::with_capacity(components.len());
    for (name, value) in components {
        let name = name.to_string_lossy();
        let (remove, name) = name
            .strip_prefix('!')
            .map_or((false, name.as_str()), |n| (true, n));
        let name = identifier(name)?;
        let value = if remove {
            source.component_type(&name)?;
            if !source.upgraded && !super::is_persistent(&name) {
                return Err(format!("{name} has no persistent codec"));
            }
            if !matches!(value, Tag::Compound(_)) {
                return Err(format!("{name}: removal payload must be a map"));
            }
            None
        } else {
            Some(component_tag(&name, value, source)?)
        };
        patch.push((name, value));
    }
    super::normalize_map(&mut patch, |(name, _)| name);
    Ok(patch)
}
fn template(t: &Tag, source: Source<'_>) -> Result<Value> {
    Ok(Value::Template(Box::new(template_tag(t, source)?)))
}
fn predicate(t: &Tag, source: Source<'_>) -> Result<Value> {
    record(t, |r| {
        only_fields(t, &["blocks", "state", "nbt", "components", "predicates"])?;
        r.optional("blocks", holder_set)?;
        r.optional("state", |v| {
            map(v, |v| {
                if matches!(v, Tag::String(_)) {
                    string_value(v)
                } else {
                    record(v, |r| {
                        only_fields(v, &["min", "max"])?;
                        r.optional("min", string_value)?;
                        r.optional("max", string_value)
                    })
                }
            })
        })?;
        r.optional("nbt", |v| {
            if let Tag::String(_) = v {
                let s = string(v)?;
                let (tag, n) = sunrise_core::nbt::parse_snbt(&s)?;
                if n != s.len() {
                    return Err("trailing predicate SNBT".into());
                }
                Ok(Value::string(&crate::snbt_text::to_snbt(&tag)))
            } else {
                Ok(Value::string(&crate::snbt_text::to_snbt(v)))
            }
        })?;
        r.default("components", Value::Map(vec![]), |v| {
            exact_components(v, source)
        })?;
        r.default("predicates", Value::Map(vec![]), |v| {
            partial_predicates(v, source)
        })
    })
}

/// Decode the built-in component codec and remove its Java defaults.
pub fn from_component_tag(id: &str, t: &Tag) -> Result<Value> {
    from_component_tag_with(id, t, |_| false)
}
/// `ComponentSerialization.CODEC` over NBT, with the owning registry's item names and its
/// component types: a `show_item` hover's components resolve through the built-in types and
/// `is_native` (the registered mod data components), as `DataComponentPatch.CODEC` resolves
/// them through `BuiltInRegistries.DATA_COMPONENT_TYPE`, mod types included.
pub fn text_from_tag(
    t: &Tag,
    is_native: &dyn Fn(&str) -> bool,
    has_item: &dyn Fn(&str) -> bool,
) -> Result<Value> {
    text(
        t,
        Source {
            is_native,
            has_item: Some(has_item),
            ..Source::SAVED
        },
    )
}

/// `Style.Serializer.CODEC` over NBT. Shares the field decoders used by `text_from_tag`,
/// including its component types.
pub fn validate_text_style(
    t: &Tag,
    is_native: &dyn Fn(&str) -> bool,
    has_item: &dyn Fn(&str) -> bool,
) -> Result<()> {
    let source = Source {
        is_native,
        has_item: Some(has_item),
        ..Source::SAVED
    };
    record(t, |r| text_style(r, source)).map(drop)
}
/// Project a live component, reusing its admitted effects and reporting any effects
/// newly materialized from deferred templates to the caller.
pub fn from_admitted_component_tag(
    id: &str,
    t: &Tag,
    is_native: fn(&str) -> bool,
    admitted: &AdmittedLookup<'_>,
    projected: &ProjectedEffect<'_>,
) -> Result<Value> {
    component_tag(
        &identifier(id)?,
        t,
        Source {
            is_native: &is_native,
            effects: EffectSource::Project(EffectProjection {
                retained: admitted,
                projected,
            }),
            ..Source::SAVED
        },
    )
}

fn effect_component(t: &Tag, consumable: bool, source: Source<'_>) -> Result<Value> {
    record(t, |r| {
        let key = if consumable {
            r.f_in("consume_seconds", 1.6, Limit::FLOAT_NOT_NEGATIVE)?;
            r.id("animation", "eat", ANIMATION.of(string_value))?;
            r.id("sound", "minecraft:entity.generic.eat", sound)?;
            r.b("has_consume_particles", true)?;
            "on_consume_effects"
        } else {
            "death_effects"
        };
        r.default(key, Value::List(vec![]), |t| {
            let effects = match t {
                Tag::List(effects) => effects
                    .iter()
                    .filter_map(|effect| consume_effect(effect, source).transpose())
                    .collect::<Result<_>>()?,
                Tag::ByteArray(a) if a.is_empty() => vec![],
                Tag::IntArray(a) if a.is_empty() => vec![],
                Tag::LongArray(a) if a.is_empty() => vec![],
                _ => return Err("expected consume effect list".into()),
            };
            Ok(Value::List(effects))
        })
    })
}

/// Decode against the pinned component registry plus the owning registry's native types.
pub fn from_component_tag_with(id: &str, t: &Tag, is_native: fn(&str) -> bool) -> Result<Value> {
    component_tag(
        &identifier(id)?,
        t,
        Source {
            is_native: &is_native,
            ..Source::SAVED
        },
    )
}
/// A built-in component decoded and encoded again by its own codec: number types, namespaces and omitted defaults as saved. Consume effects of other namespaces keep their fields.
pub fn recoded_component_tag(id: &str, t: &Tag) -> Result<Tag> {
    component_tag(
        &identifier(id)?,
        t,
        Source {
            effects: EffectSource::Preserve,
            ..Source::SAVED
        },
    )?
    .tag(super::Projection::Codec)
}
/// Datafix output represents native stacks, whose template counts are not bounded by CODEC.
pub fn from_upgraded_component_tag(id: &str, t: &Tag) -> Result<Value> {
    component_tag(
        &identifier(id)?,
        t,
        Source {
            upgraded: true,
            ..Source::SAVED
        },
    )
}
fn component_tag(id: &str, t: &Tag, source: Source<'_>) -> Result<Value> {
    source.component_type(id)?;
    if !source.upgraded && !super::is_persistent(id) {
        return Err(format!("{id} has no persistent codec"));
    }
    super::with_tree_stack(|| decode_component(id, t, source))
        .map_err(|error| format!("{id}: {error}"))
}
fn decode_component(id: &str, t: &Tag, source: Source<'_>) -> Result<Value> {
    let name = id.strip_prefix("minecraft:").unwrap_or(id);
    // Recursive template and predicate paths do not carry the large leaf dispatcher's frame.
    Ok(match name {
        "lock" => item_predicate(t, source)?,
        "use_remainder" | "sulfur_cube_content" => template(
            t,
            Source {
                deferred_template: true,
                ..source
            },
        )?,
        "can_place_on" | "can_break" => {
            if let Tag::List(v) = t {
                match v.len() {
                    0 => return Err("empty adventure predicate".into()),
                    1 => predicate(&v[0], source)?,
                    _ => list(t, |v| predicate(v, source))?,
                }
            } else {
                predicate(t, source)?
            }
        }
        "charged_projectiles" => CHARGED.of(|t| list(t, |v| template(v, source)))(t)?,
        "bundle_contents" => list(t, |v| template(v, source))?,
        "pot_decorations" => record(t, |r| {
            for k in ["back", "left", "right", "front"] {
                r.optional(k, |v| template(v, source))?;
            }
            Ok(())
        })?,
        "container" => {
            let Tag::List(entries) = t else {
                return Err("container is not a slot list".into());
            };
            if entries.len() > 256 {
                return Err("container source exceeds 256 entries".into());
            }
            let mut slots = vec![];
            for e in entries {
                let Value::Int(slot) = int(e.get("slot").ok_or("missing container slot")?)? else {
                    unreachable!()
                };
                if !(0..256).contains(&slot) {
                    return Err("container slot outside 0..255".into());
                }
                let item = template_tag(e.get("item").ok_or("missing container item")?, source)?;
                slots.resize_with(slots.len().max(slot as usize + 1), || None);
                slots[slot as usize] = Some(item);
            }
            Value::Container(slots)
        }
        _ => return component_leaf(name, id, t, source),
    })
}

#[inline(never)]
fn component_leaf(name: &str, id: &str, t: &Tag, source: Source<'_>) -> Result<Value> {
    let value = match name {
        "creative_slot_lock" => unit(t)?,
        "map_post_processing" | "additional_trade_cost" => int(t)?,
        "custom_data" => {
            let compound = crate::custom_data::borrow(t)?;
            let value = Value::convert_compound(&compound, &[]);
            if let std::borrow::Cow::Owned(compound) = compound {
                sunrise_core::nbt::discard_tag(Tag::Compound(compound));
            }
            value
        }
        "bucket_entity_data" => {
            Value::convert_compound(crate::custom_data::borrow(t)?.as_ref(), &[])
        }
        "intangible_projectile" => unit(t)?,
        "map_decorations" => map(t, |v| {
            record(v, |r| {
                r.required("type", ident)?;
                r.required("x", double)?;
                r.required("z", double)?;
                r.required("rotation", float)
            })
        })?,
        "debug_stick_state" => {
            let Tag::Compound(entries) = t else {
                return Err("debug stick state is not a map".into());
            };
            Value::Map(
                entries
                    .iter()
                    .map(|(k, v)| {
                        Ok((
                            Value::string(&identifier(&k.to_string_lossy())?),
                            string_value(v)?,
                        ))
                    })
                    .collect::<Result<_>>()?,
            )
        }
        "recipes" => list(t, ident)?,
        "container_loot" => record(t, |r| {
            r.required("loot_table", text_identifier)?;
            r.default("seed", Value::Long(0), |v| {
                Ok(Value::Long(if let Tag::Long(v) = v {
                    *v
                } else {
                    number(v)? as i64
                }))
            })
        })?,
        "max_stack_size"
        | "max_damage"
        | "damage"
        | "repair_cost"
        | "map_id"
        | "ominous_bottle_amplifier" => int(t)?,
        "dyed_color" => rgb(t)?,
        "minimum_attack_charge" | "potion_duration_scale" => float(t)?,
        "enchantment_glint_override" => boolean(t)?,
        "unbreakable" | "glider" | "waxed" => unit(t)?,
        "custom_name" | "item_name" => text(t, source)?,
        "lore" => list(t, |v| text(v, source))?,
        "rarity"
        | "base_color"
        | "dye"
        | "wolf/collar"
        | "tropical_fish/base_color"
        | "tropical_fish/pattern_color"
        | "cat/collar"
        | "sheep/color"
        | "shulker/color"
        | "cushion/color"
        | "fox/variant"
        | "salmon/size"
        | "parrot/variant"
        | "tropical_fish/pattern"
        | "mooshroom/variant"
        | "rabbit/variant"
        | "horse/variant"
        | "llama/variant"
        | "axolotl/variant" => string_value(t)?,
        "item_model"
        | "damage_type"
        | "tooltip_style"
        | "note_block_sound"
        | "block_transformer"
        | "villager/variant"
        | "wolf/variant"
        | "wolf/sound_variant"
        | "pig/variant"
        | "pig/sound_variant"
        | "cow/variant"
        | "cow/sound_variant"
        | "chicken/variant"
        | "chicken/sound_variant"
        | "zombie_nautilus/variant"
        | "frog/variant"
        | "cat/variant"
        | "cat/sound_variant"
        | "provides_pottery_pattern"
        | "painting/variant"
        | "jukebox_playable" => ident(t)?,
        "enchantments" | "stored_enchantments" => {
            let Tag::Compound(entries) = t else {
                return Err("enchantments are not a map".into());
            };
            let mut out = Vec::with_capacity(entries.len());
            for (k, v) in entries {
                let key = identifier(&k.to_string_lossy())?;
                let level = integer(v)?;
                if !(1..=255).contains(&level) {
                    return Err("enchantment level outside 1..255".into());
                }
                out.push((key, Value::Int(level)));
            }
            super::normalize_map(&mut out, |(key, _)| key);
            Value::Map(
                out.into_iter()
                    .map(|(key, value)| (Value::string(&key), value))
                    .collect(),
            )
        }
        "use_effects" => record(t, |r| {
            r.b("can_sprint", false)?;
            r.b("interact_vibrations", true)?;
            r.f_in("speed_multiplier", 0.2, Limit::UNIT)
        })?,
        "food" => record(t, |r| {
            r.required("nutrition", Limit::NOT_NEGATIVE.of(int))?;
            r.required("saturation", float)?;
            r.b("can_always_eat", false)
        })?,
        "consumable" => effect_component(t, true, source)?,
        "use_cooldown" => record(t, |r| {
            r.required("seconds", Limit::FLOAT_POSITIVE.of(float))?;
            r.optional("cooldown_group", ident)
        })?,
        "damage_resistant" => record(t, |r| r.required("types", holder_set))?,
        "repairable" => record(t, |r| r.required("items", holder_set))?,
        "enchantable" => record(t, |r| r.required("value", Limit::POSITIVE.of(int)))?,
        "villager_food" => record(t, |r| r.required("nutrition", Limit::POSITIVE.of(int)))?,
        "tool" => record(t, |r| {
            r.required("rules", |v| {
                list(v, |v| {
                    record(v, |r| {
                        r.required("blocks", holder_set)?;
                        r.optional("speed", Limit::FLOAT_POSITIVE.of(float))?;
                        r.optional("correct_for_drops", boolean)
                    })
                })
            })?;
            r.f("default_mining_speed", 1.0)?;
            r.i("damage_per_block", 1, Limit::NOT_NEGATIVE)?;
            r.b("can_destroy_blocks_in_creative", true)
        })?,
        "weapon" => record(t, |r| {
            r.i("item_damage_per_attack", 1, Limit::NOT_NEGATIVE)?;
            r.f_in(
                "disable_blocking_for_seconds",
                0.0,
                Limit::FLOAT_NOT_NEGATIVE,
            )
        })?,
        "attack_range" => record(t, |r| {
            for (k, v, limit) in [
                ("min_reach", 0.0, REACH),
                ("max_reach", 3.0, REACH),
                ("min_creative_reach", 0.0, REACH),
                ("max_creative_reach", 5.0, REACH),
                ("hitbox_margin", 0.3, Limit::UNIT),
                ("mob_factor", 1.0, MOB_FACTOR),
            ] {
                r.f_in(k, v, limit)?;
            }
            Ok(())
        })?,
        "equippable" => record(t, |r| {
            r.required("slot", SLOT.of(string_value))?;
            r.id("equip_sound", "minecraft:item.armor.equip_generic", sound)?;
            r.optional("asset_id", ident)?;
            r.optional("camera_overlay", ident)?;
            r.optional("allowed_entities", holder_set)?;
            for (k, v) in [
                ("dispensable", true),
                ("swappable", true),
                ("damage_on_hurt", true),
                ("equip_on_interact", false),
                ("can_be_sheared", false),
            ] {
                r.b(k, v)?;
            }
            r.id("shearing_sound", "minecraft:item.shears.snip", sound)
        })?,
        "death_protection" => effect_component(t, false, source)?,
        "piercing_weapon" => record(t, |r| {
            r.b("deals_knockback", true)?;
            r.b("dismounts", false)?;
            r.optional("sound", sound)?;
            r.optional("hit_sound", sound)
        })?,
        "kinetic_weapon" => record(t, |r| {
            r.i("contact_cooldown_ticks", 10, Limit::NOT_NEGATIVE)?;
            r.i("delay_ticks", 0, Limit::NOT_NEGATIVE)?;
            for k in [
                "dismount_conditions",
                "knockback_conditions",
                "damage_conditions",
            ] {
                r.optional(k, kinetic)?;
            }
            r.f("forward_movement", 0.0)?;
            r.f("damage_multiplier", 1.0)?;
            r.optional("sound", sound)?;
            r.optional("hit_sound", sound)
        })?,
        "attack_animation" | "interact_animation" => record(t, |r| {
            r.id("type", "whack", SWING.of(string_value))?;
            r.i("duration", 6, Limit::NOT_NEGATIVE)
        })?,
        "provides_banner_patterns" => holder_set(t)?,
        "break_sound" => sound(t)?,
        "compostable" => record(t, |r| r.required("layers", |v| resolvable(v, int)))?,
        "cooking_fuel" | "brewing_fuel" => record(t, |r| {
            r.required(
                if name == "cooking_fuel" {
                    "burn_time"
                } else {
                    "uses"
                },
                |v| resolvable(v, int),
            )?;
            r.required("speed_multiplier", |v| resolvable(v, float))
        })?,
        "mob_visibility" => record(t, |r| {
            r.required("targeting_entity_types", holder_set)?;
            r.required("visibility", VISIBILITY.of(float))
        })?,
        "attribute_modifiers" => list(t, |v| attribute_entry(v, source))?,
        "custom_model_data" => record(t, |r| {
            r.list("floats", float)?;
            r.list("flags", boolean)?;
            r.list("strings", string_value)?;
            r.list("colors", rgb)
        })?,
        "tooltip_display" => record(t, |r| {
            r.b("hide_tooltip", false)?;
            if let Some(v) = t.get("hidden_components") {
                let Tag::List(v) = v else {
                    return Err("expected list".into());
                };
                let mut seen = sunrise_core::fast_hash::FxHashSet::default(); // LOOKUP
                let mut set = vec![];
                for entry in v {
                    let name = identifier(&string(entry)?)?;
                    source.component_type(&name)?;
                    if seen.insert(name.clone()) {
                        set.push(Value::string(&name));
                    }
                }
                if !set.is_empty() {
                    r.fields
                        .push((Value::string("hidden_components"), Value::Set(set)));
                }
            }
            Ok(())
        })?,
        "potion_contents" => {
            if matches!(t, Tag::String(_)) {
                Value::Map(vec![(Value::string("potion"), ident(t)?)])
            } else {
                record(t, |r| {
                    r.optional("potion", ident)?;
                    r.optional("custom_color", int)?;
                    r.list("custom_effects", |v| effect_details(v, true))?;
                    r.optional("custom_name", string_value)
                })?
            }
        }
        "suspicious_stew_effects" => list(t, |v| {
            record(v, |r| {
                r.required("id", ident)?;
                if let Some(duration) = v.get("duration").and_then(|v| int(v).ok())
                    && duration != Value::Int(160)
                {
                    r.fields.push((Value::string("duration"), duration));
                }
                Ok(())
            })
        })?,
        "writable_book_content" => record(t, |r| {
            let pages = |v: &Tag| list(v, |v| filterable(v, PAGE.of(string_value)));
            r.default("pages", Value::List(vec![]), PAGES.of(pages))
        })?,
        "written_book_content" => record(t, |r| {
            r.required("title", |v| filterable(v, TITLE.of(string_value)))?;
            r.required("author", string_value)?;
            r.i("generation", 0, GENERATION)?;
            r.list("pages", |v| filterable(v, |v| text(v, source)))?;
            r.b("resolved", false)
        })?,
        "trim" => record(t, |r| {
            r.required("material", |v| holder(v, |v| trim_material(v, source)))?;
            r.required("pattern", |v| holder(v, |v| trim_pattern(v, source)))
        })?,
        "instrument" => holder(t, |v| instrument(v, source))?,
        "provides_trim_material" => holder(t, |v| trim_material(v, source))?,
        "entity_data" | "block_entity_data" => {
            let mut entries = crate::custom_data::borrow(t)?.into_owned();
            let id = ident(entries.get_str("id").ok_or("missing typed data id")?)?.to_tag()?;
            entries.insert("id".into(), id);
            Value::convert_nbt(&Tag::Compound(entries), &[])
        }
        "lodestone_tracker" => record(t, |r| {
            r.optional("target", |v| {
                record(v, |r| {
                    r.required("dimension", ident)?;
                    r.required("pos", |v| {
                        let v = integer_list(v)?;
                        if v.len() != 3 {
                            return Err("position must have three coordinates".into());
                        }
                        Ok(Value::IntArray(v))
                    })
                })
            })?;
            r.b("tracked", true)
        })?,
        "firework_explosion" => explosion(t)?,
        "fireworks" => record(t, |r| {
            r.default("flight_duration", Value::Byte(0), |v| {
                let Value::Int(v) = int(v)? else {
                    unreachable!()
                };
                Ok(Value::Byte(v as i8))
            })?;
            r.default(
                "explosions",
                Value::List(vec![]),
                EXPLOSIONS.of(|v| list(v, explosion)),
            )
        })?,
        "banner_patterns" => list(t, |v| {
            record(v, |r| {
                r.required("pattern", |v| holder(v, banner))?;
                r.required("color", string_value)
            })
        })?,
        "block_state" => map(t, string_value)?,
        "bees" => list(t, |v| {
            record(v, |r| {
                r.required("entity_data", |v| {
                    component_leaf("entity_data", "minecraft:entity_data", v, source)
                })?;
                r.required("ticks_in_hive", int)?;
                r.required("min_ticks_in_hive", int)
            })
        })?,
        "sign_text_front" | "sign_text_back" => sign_text(t, source)?,
        "profile" => profile(t)?,
        "blocks_attacks" => blocks_attacks(t)?,
        _ if !id.starts_with("minecraft:") => Value::convert_nbt(t, &[]),
        _ => return Err(format!("unknown component codec {id}")),
    };
    if let Some(limit) = own_limit(name, source.stack_ceiling) {
        limit.check(&value)?;
    }
    Ok(value)
}
/// Decodes `ResolvableProfile.CODEC` through [`crate::profile_codec`], accepting only complete results.
fn profile(t: &Tag) -> Result<Value> {
    if matches!(t, Tag::String(_)) {
        let name = Limit::PlayerName.of(string_value)(t)?;
        return Ok(Value::Map(vec![(Value::string("name"), name)]));
    }
    record(t, |r| {
        r.optional("name", Limit::PlayerName.of(string_value))?;
        r.optional("id", |v| {
            let (id, true) = crate::profile_codec::uuid_codec_nbt(v)
                .ok_or("profile UUID must have four integers")?
            else {
                return Err("profile UUID must have four integers".into());
            };
            Ok(Value::IntArray(
                [96, 64, 32, 0].map(|shift| (id >> shift) as i32).to_vec(),
            ))
        })?;
        if let Some(properties) = t.get("properties") {
            let decoded = crate::profile_codec::property_map_nbt(properties)
                .filter(|properties| properties.complete)
                .ok_or("profile properties do not decode whole")?;
            let properties: Vec<Value> = decoded
                .properties
                .into_iter()
                .map(|property| {
                    let mut fields = vec![
                        (
                            Value::string("name"),
                            Value::String(property.name.0.clone()),
                        ),
                        (
                            Value::string("value"),
                            Value::String(property.value.0.clone()),
                        ),
                    ];
                    if let Some(signature) = property.signature {
                        fields.push((
                            Value::string("signature"),
                            Value::String(signature.0.clone()),
                        ));
                    }
                    Value::Map(fields)
                })
                .collect();
            if !properties.is_empty() {
                r.fields
                    .push((Value::string("properties"), Value::List(properties)));
            }
        }
        for key in ["texture", "cape", "elytra"] {
            r.optional(key, string_value)?;
        }
        r.optional("model", string_value)
    })
}
fn blocks_attacks(t: &Tag) -> Result<Value> {
    record(t, |r| {
        r.f_in("block_delay_seconds", 0.0, Limit::FLOAT_NOT_NEGATIVE)?;
        r.f_in("disable_cooldown_scale", 1.0, Limit::FLOAT_NOT_NEGATIVE)?;
        let default_reduction = Value::List(vec![Value::Map(vec![
            (Value::string("base"), Value::Float(0f32.to_bits())),
            (Value::string("factor"), Value::Float(1f32.to_bits())),
        ])]);
        r.default("damage_reductions", default_reduction, |v| {
            list(v, |v| {
                record(v, |r| {
                    r.f_in("horizontal_blocking_angle", 90.0, Limit::FLOAT_POSITIVE)?;
                    r.optional("type", holder_set)?;
                    r.required("base", float)?;
                    r.required("factor", float)
                })
            })
        })?;
        let default_item = Value::Map(vec![
            (Value::string("threshold"), Value::Float(1f32.to_bits())),
            (Value::string("base"), Value::Float(0f32.to_bits())),
            (Value::string("factor"), Value::Float(1f32.to_bits())),
        ]);
        r.default("item_damage", default_item, |v| {
            record(v, |r| {
                r.required("threshold", Limit::FLOAT_NOT_NEGATIVE.of(float))?;
                r.required("base", float)?;
                r.required("factor", float)
            })
        })?;
        r.optional("bypassed_by", holder_set)?;
        r.optional("block_sound", sound)?;
        r.optional("disabled_sound", sound)
    })
}
fn only_fields(t: &Tag, allowed: &[&str]) -> Result<()> {
    let Tag::Compound(entries) = t else {
        return Err("expected predicate map".into());
    };
    for k in entries.keys() {
        if !allowed
            .iter()
            .any(|a| k.0.iter().copied().eq(a.encode_utf16()))
        {
            return Err(format!("unknown predicate field {}", k.to_string_lossy()));
        }
    }
    Ok(())
}
fn sign_messages(t: &Tag, source: Source<'_>) -> Result<Value> {
    let value = list(t, |v| text(v, source))?;
    if !matches!(&value,Value::List(v) if v.len()==4) {
        return Err("sign requires four messages".into());
    }
    Ok(value)
}
fn exact_components(t: &Tag, source: Source<'_>) -> Result<Value> {
    let Tag::Compound(entries) = t else {
        return Err("expected component map".into());
    };
    let mut out = Vec::with_capacity(entries.len());
    for (k, v) in entries {
        let name = identifier(&k.to_string_lossy())?;
        if !super::is_persistent(&name) {
            return Err(format!("{name} has no persistent codec"));
        }
        let value = component_tag(&name, v, source)?;
        out.push((name, value));
    }
    super::normalize_map(&mut out, |(key, _)| key);
    Ok(Value::Map(
        out.into_iter()
            .map(|(key, value)| (Value::string(&key), value))
            .collect(),
    ))
}
fn partial_predicates(t: &Tag, source: Source<'_>) -> Result<Value> {
    let Tag::Compound(entries) = t else {
        return Err("expected partial predicate map".into());
    };
    let mut out = Vec::with_capacity(entries.len());
    for (k, v) in entries {
        let name = identifier(&k.to_string_lossy())?;
        // The concrete predicate registry names its codecs after the component types.
        source.component_type(&name)?;
        let value = if name == "minecraft:custom_data" {
            let tag = if matches!(v, Tag::String(_)) {
                let s = string(v)?;
                let (tag, n) = sunrise_core::nbt::parse_snbt(&s)?;
                if n != s.len() {
                    return Err("trailing predicate SNBT".into());
                }
                tag
            } else {
                v.clone()
            };
            if !matches!(tag, Tag::Compound(_)) {
                return Err("custom data predicate must be a compound".into());
            }
            Value::string(&crate::snbt_text::to_snbt(&tag))
        } else if name == "minecraft:creative_slot_lock" {
            if !matches!(v, Tag::Compound(_)) {
                return Err(format!("{name}: expected presence predicate map"));
            }
            Value::Map(Vec::new())
        } else {
            predicate_value(v, source)?
        };
        out.push((Value::string(&name), value));
    }
    Ok(Value::Map(out))
}
fn predicate_value(t: &Tag, source: Source<'_>) -> Result<Value> {
    super::with_tree_stack(|| {
        const BOOLS: &[&str] = &[
            "has_twinkle",
            "has_trail",
            "resolved",
            "ambient",
            "visible",
            "bold",
            "italic",
            "underlined",
            "strikethrough",
            "obfuscated",
            "interpret",
            "plain",
        ];
        match t {
            Tag::Compound(entries) => Ok(Value::Map(
                entries
                    .iter()
                    .map(|(k, v)| {
                        let name = k.to_string_lossy();
                        let value = if name == "components" {
                            exact_components(v, source)?
                        } else if BOOLS.contains(&name.as_str()) {
                            boolean(v)?
                        } else {
                            predicate_value(v, source)?
                        };
                        Ok((Value::String(k.0.clone()), value))
                    })
                    .collect::<Result<_>>()?,
            )),
            Tag::List(_) => list(t, |v| predicate_value(v, source)),
            _ => Ok(Value::convert_nbt(t, &[])),
        }
    })
}
fn item_predicate(t: &Tag, source: Source<'_>) -> Result<Value> {
    record(t, |r| {
        r.optional("items", holder_set)?;
        r.default("count", Value::Map(vec![]), |v| {
            if matches!(v, Tag::Compound(_)) {
                record(v, |r| {
                    r.optional("min", int)?;
                    r.optional("max", int)
                })
            } else {
                int(v)
            }
        })?;
        r.default("components", Value::Map(vec![]), |v| {
            exact_components(v, source)
        })?;
        r.default("predicates", Value::Map(vec![]), |v| {
            partial_predicates(v, source)
        })
    })
}
/// What a codec refuses in a value of the right type. Each is written once: the reader of a field and the
/// check of a stream value name the same one.
#[derive(Clone, Copy)]
enum Limit {
    Int(i32, i32),
    Float(f32, f32),
    /// Above the first, up to the second.
    FloatAbove(f32, f32),
    OneOf(&'static [&'static str]),
    Length(usize),
    /// UTF-16 units of a string, of both sides of a filterable one, or of each entry of a list.
    Text(usize),
    /// `ExtraCodecs.PLAYER_NAME`: up to 16 visible ASCII characters.
    PlayerName,
}
impl Limit {
    const NOT_NEGATIVE: Self = Self::Int(0, i32::MAX);
    const POSITIVE: Self = Self::Int(1, i32::MAX);
    const FLOAT_NOT_NEGATIVE: Self = Self::Float(0.0, f32::MAX);
    const FLOAT_POSITIVE: Self = Self::FloatAbove(0.0, f32::MAX);
    const UNIT: Self = Self::Float(0.0, 1.0);

    /// `read`, refusing a value outside this limit.
    fn of(self, read: impl Fn(&Tag) -> Result<Value>) -> impl Fn(&Tag) -> Result<Value> {
        move |t| {
            let value = read(t)?;
            self.check(&value)?;
            Ok(value)
        }
    }

    fn check(self, value: &Value) -> Result<()> {
        match self {
            Self::Int(min, max) => {
                let Value::Int(n) = value else {
                    return Err("expected integer".into());
                };
                if !(min..=max).contains(n) {
                    return Err(format!("integer outside {min}..{max}"));
                }
            }
            Self::Float(min, max) | Self::FloatAbove(min, max) => {
                let Value::Float(bits) = value else {
                    return Err("expected float".into());
                };
                let n = f32::from_bits(*bits);
                // `Float.compareTo` order, as `ExtraCodecs.floatRange` uses.
                let above = n.total_cmp(&min);
                if !n.is_finite()
                    || above.is_lt()
                    || matches!(self, Self::FloatAbove(..)) && above.is_eq()
                    || n.total_cmp(&max).is_gt()
                {
                    return Err("float outside component codec range".into());
                }
            }
            Self::OneOf(names) => {
                let Value::String(units) = value else {
                    return Err("expected string".into());
                };
                if !names
                    .iter()
                    .any(|name| units.iter().copied().eq(name.encode_utf16()))
                {
                    return Err(format!(
                        "unknown enum value {}",
                        String::from_utf16_lossy(units)
                    ));
                }
            }
            Self::PlayerName => {
                let Value::String(units) = value else {
                    return Err("expected string".into());
                };
                if units.len() > 16 || !units.iter().all(|unit| (33..127).contains(unit)) {
                    return Err("invalid player name".into());
                }
            }
            Self::Length(max) => {
                let n = match value {
                    Value::ByteArray(v) => v.len(),
                    Value::IntArray(v) => v.len(),
                    Value::LongArray(v) => v.len(),
                    Value::List(v) | Value::Set(v) => v.len(),
                    _ => return Ok(()),
                };
                if n > max {
                    return Err(format!("component list exceeds {max}"));
                }
            }
            Self::Text(max) => match value {
                Value::String(units) if units.len() > max => {
                    return Err(format!("component string exceeds {max}"));
                }
                Value::List(entries) => {
                    for entry in entries {
                        self.check(entry)?;
                    }
                }
                Value::Map(_) => {
                    for side in ["raw", "filtered"] {
                        if let Some(value) = entry(value, side) {
                            super::with_tree_stack(|| self.check(value))?;
                        }
                    }
                }
                _ => (),
            },
        }
        Ok(())
    }

    /// Checks what `path` names inside `value`: each entry of a list on the way, nothing where a field is absent.
    fn check_at(self, value: &Value, path: &[&str]) -> Result<()> {
        let Some((name, rest)) = path.split_first() else {
            return self.check(value);
        };
        if let Value::List(entries) | Value::Set(entries) = value {
            for entry in entries {
                self.check_at(entry, path)?;
            }
            return Ok(());
        }
        entry(value, name).map_or(Ok(()), |value| self.check_at(value, rest))
    }
}

/// The value a map holds for `name`; the last one counts.
fn entry<'a>(map: &'a Value, name: &str) -> Option<&'a Value> {
    let Value::Map(entries) = map else {
        return None;
    };
    entries.iter().rev().find_map(|(k, value)| {
        matches!(k, Value::String(units) if units.iter().copied().eq(name.encode_utf16()))
            .then_some(value)
    })
}

const DYE: Limit = Limit::OneOf(&[
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
]);
const ANIMATION: Limit = Limit::OneOf(&[
    "none",
    "eat",
    "drink",
    "block",
    "bow",
    "trident",
    "crossbow",
    "spyglass",
    "toot_horn",
    "brush",
    "bundle",
    "spear",
]);
const SLOT: Limit = Limit::OneOf(&[
    "mainhand", "feet", "legs", "chest", "head", "offhand", "body", "saddle",
]);
const SWING: Limit = Limit::OneOf(&["none", "whack", "stab"]);
const EXPLOSION_SHAPE: Limit =
    Limit::OneOf(&["small_ball", "large_ball", "star", "creeper", "burst"]);
const REACH: Limit = Limit::Float(0.0, 64.0);
const MOB_FACTOR: Limit = Limit::Float(0.0, 2.0);
const VISIBILITY: Limit = Limit::Float(0.0, 10.0);
const CHARGED: Limit = Limit::Length(1024);
const LORE_LINES: Limit = Limit::Length(256);
const EXPLOSIONS: Limit = Limit::Length(256);
const PAGES: Limit = Limit::Length(100);
const PAGE: Limit = Limit::Text(1024);
const TITLE: Limit = Limit::Text(32);
const GENERATION: Limit = Limit::Int(0, 3);

/// The limit of a component that is one number, word or list. `stack_ceiling` is the highest
/// `max_stack_size` the patched item takes.
fn own_limit(name: &str, stack_ceiling: i32) -> Option<Limit> {
    Some(match name {
        "max_stack_size" => Limit::Int(1, stack_ceiling),
        "max_damage" => Limit::POSITIVE,
        "damage" | "repair_cost" => Limit::NOT_NEGATIVE,
        "ominous_bottle_amplifier" => Limit::Int(0, 4),
        "minimum_attack_charge" => Limit::UNIT,
        "potion_duration_scale" => Limit::FLOAT_NOT_NEGATIVE,
        "rarity" => Limit::OneOf(&["common", "uncommon", "rare", "epic"]),
        "base_color"
        | "dye"
        | "wolf/collar"
        | "tropical_fish/base_color"
        | "tropical_fish/pattern_color"
        | "cat/collar"
        | "sheep/color"
        | "shulker/color"
        | "cushion/color" => DYE,
        "fox/variant" => Limit::OneOf(&["red", "snow"]),
        "salmon/size" => Limit::OneOf(&["small", "medium", "large"]),
        "parrot/variant" => Limit::OneOf(&["red_blue", "blue", "green", "yellow_blue", "gray"]),
        "tropical_fish/pattern" => Limit::OneOf(&[
            "kob",
            "sunstreak",
            "snooper",
            "dasher",
            "brinely",
            "spotty",
            "flopper",
            "stripey",
            "glitter",
            "blockfish",
            "betty",
            "clayfish",
        ]),
        "mooshroom/variant" => Limit::OneOf(&["red", "brown"]),
        "rabbit/variant" => Limit::OneOf(&[
            "brown",
            "white",
            "black",
            "white_splotched",
            "gold",
            "salt",
            "evil",
        ]),
        "horse/variant" => Limit::OneOf(&[
            "white",
            "creamy",
            "chestnut",
            "brown",
            "black",
            "gray",
            "dark_brown",
        ]),
        "llama/variant" => Limit::OneOf(&["creamy", "white", "brown", "gray"]),
        "axolotl/variant" => Limit::OneOf(&["lucy", "wild", "gold", "cyan", "blue"]),
        "lore" => LORE_LINES,
        "charged_projectiles" => CHARGED,
        _ => return None,
    })
}

/// The limits inside a component or consume effect that is a record, by the path of the field.
fn field_limits(name: &str) -> &'static [(&'static [&'static str], Limit)] {
    match name {
        "use_effects" => &[(&["speed_multiplier"], Limit::UNIT)],
        "food" => &[(&["nutrition"], Limit::NOT_NEGATIVE)],
        "consumable" => &[
            (&["consume_seconds"], Limit::FLOAT_NOT_NEGATIVE),
            (&["animation"], ANIMATION),
        ],
        "use_cooldown" => &[(&["seconds"], Limit::FLOAT_POSITIVE)],
        "enchantable" => &[(&["value"], Limit::POSITIVE)],
        "villager_food" => &[(&["nutrition"], Limit::POSITIVE)],
        "tool" => &[
            (&["damage_per_block"], Limit::NOT_NEGATIVE),
            (&["rules", "speed"], Limit::FLOAT_POSITIVE),
        ],
        "weapon" => &[
            (&["item_damage_per_attack"], Limit::NOT_NEGATIVE),
            (&["disable_blocking_for_seconds"], Limit::FLOAT_NOT_NEGATIVE),
        ],
        "attack_range" => &[
            (&["min_reach"], REACH),
            (&["max_reach"], REACH),
            (&["min_creative_reach"], REACH),
            (&["max_creative_reach"], REACH),
            (&["hitbox_margin"], Limit::UNIT),
            (&["mob_factor"], MOB_FACTOR),
        ],
        "equippable" => &[(&["slot"], SLOT)],
        "kinetic_weapon" => &[
            (&["contact_cooldown_ticks"], Limit::NOT_NEGATIVE),
            (&["delay_ticks"], Limit::NOT_NEGATIVE),
            (
                &["dismount_conditions", "max_duration_ticks"],
                Limit::NOT_NEGATIVE,
            ),
            (
                &["knockback_conditions", "max_duration_ticks"],
                Limit::NOT_NEGATIVE,
            ),
            (
                &["damage_conditions", "max_duration_ticks"],
                Limit::NOT_NEGATIVE,
            ),
        ],
        "attack_animation" | "interact_animation" => {
            &[(&["type"], SWING), (&["duration"], Limit::NOT_NEGATIVE)]
        }
        "mob_visibility" => &[(&["visibility"], VISIBILITY)],
        "profile" => &[(&["name"], Limit::PlayerName)],
        "firework_explosion" => &[(&["shape"], EXPLOSION_SHAPE)],
        "instrument" => &[
            (&["use_duration"], Limit::FLOAT_NOT_NEGATIVE),
            (&["range"], Limit::FLOAT_POSITIVE),
            (&["durability_damage"], Limit::NOT_NEGATIVE),
        ],
        "apply_effects" => &[(&["probability"], Limit::UNIT)],
        "teleport_randomly" => &[(&["diameter"], Limit::FLOAT_POSITIVE)],
        "fireworks" => &[(&["explosions"], EXPLOSIONS)],
        "writable_book_content" => &[(&["pages"], PAGES), (&["pages"], PAGE)],
        "written_book_content" => &[(&["title"], TITLE), (&["generation"], GENERATION)],
        "blocks_attacks" => &[
            (&["block_delay_seconds"], Limit::FLOAT_NOT_NEGATIVE),
            (&["disable_cooldown_scale"], Limit::FLOAT_NOT_NEGATIVE),
            (&["item_damage", "threshold"], Limit::FLOAT_NOT_NEGATIVE),
            (
                &["damage_reductions", "horizontal_blocking_angle"],
                Limit::FLOAT_POSITIVE,
            ),
        ],
        _ => &[],
    }
}

fn check_limits(name: &str, value: &Value, stack_ceiling: i32) -> Result<()> {
    if let Some(limit) = own_limit(name, stack_ceiling) {
        limit.check(value)?;
    }
    for (path, limit) in field_limits(name) {
        limit.check_at(value, path)?;
    }
    Ok(())
}

/// Validate the persistent constraints not enforced by the stream type itself.
/// The typed stream encoder owns the record shape; this does not project NBT. `stack_ceiling` is
/// the highest `max_stack_size` the patched item takes.
#[doc(hidden)]
pub fn validate_stream_value(id: &str, value: &Value, stack_ceiling: i32) -> Result<()> {
    let name = id.strip_prefix("minecraft:").unwrap_or(id);
    check_limits(name, value, stack_ceiling)?;
    match (name, value) {
        ("enchantments" | "stored_enchantments", Value::Map(entries)) => {
            for (_, level) in entries {
                if !matches!(level, Value::Int(n) if (1..=255).contains(n)) {
                    return Err("enchantment level outside 1..255".into());
                }
            }
        }
        ("consumable" | "death_protection", _) => {
            let key = if name == "consumable" {
                "on_consume_effects"
            } else {
                "death_effects"
            };
            if let Some(Value::List(effects)) = entry(value, key) {
                for effect in effects {
                    for (id, codec) in [
                        ("minecraft:apply_effects", "apply_effects"),
                        ("minecraft:teleport_randomly", "teleport_randomly"),
                    ] {
                        if entry(effect, "type") == Some(&Value::string(id)) {
                            check_limits(codec, effect, stack_ceiling)?;
                        }
                    }
                }
            }
        }
        ("can_place_on" | "can_break", _) => {
            let check = |predicate: &Value| {
                if let Some(Value::Map(entries)) = entry(predicate, "components") {
                    for (key, value) in entries {
                        let Value::String(key) = key else {
                            return Err("invalid exact component key".into());
                        };
                        let key = String::from_utf16_lossy(key);
                        if !super::is_persistent(&key) {
                            return Err(format!("transient exact component {key}"));
                        }
                        super::with_tree_stack(|| {
                            validate_stream_value(&key, value, stack_ceiling)
                        })?;
                    }
                }
                Ok(())
            };
            if let Value::List(predicates) = value {
                if predicates.is_empty() {
                    return Err("empty adventure predicate".into());
                }
                for predicate in predicates {
                    check(predicate)?;
                }
            } else {
                check(value)?;
            }
        }
        ("custom_data" | "bucket_entity_data", value) if !matches!(value, Value::Map(_)) => {
            return Err("expected compound data".into());
        }
        ("container", Value::Container(slots)) if slots.len() > 256 => {
            return Err("container source exceeds 256 entries".into());
        }
        _ => (),
    }
    Ok(())
}

fn attribute_entry(t: &Tag, source: Source<'_>) -> Result<Value> {
    fn enumeration(t: &Tag, values: &[&str]) -> Result<Value> {
        let name = string(t)?;
        if !values.contains(&name.as_str()) {
            return Err(format!("unknown enum value {name}"));
        }
        string_value(t)
    }
    record(t, |r| {
        r.required("type", ident)?;
        r.required("id", ident)?;
        r.required("amount", double)?;
        r.required("operation", |v| {
            enumeration(
                v,
                &["add_value", "add_multiplied_base", "add_multiplied_total"],
            )
        })?;
        r.id("slot", "any", |v| {
            enumeration(
                v,
                &[
                    "any", "mainhand", "offhand", "hand", "feet", "legs", "chest", "head", "armor",
                    "body", "saddle",
                ],
            )
        })?;
        if let Some(display) = t.get("display") {
            let name = string(
                display
                    .get("type")
                    .ok_or("missing attribute display type")?,
            )?;
            if name != "default" {
                let display = record(display, |r| {
                    r.required("type", |v| enumeration(v, &["hidden", "override"]))?;
                    if name == "override" {
                        r.required("value", |v| text(v, source))?;
                    }
                    Ok(())
                })?;
                r.fields.push((Value::string("display"), display));
            }
        }
        Ok(())
    })
}
fn sign_text(t: &Tag, source: Source<'_>) -> Result<Value> {
    record(t, |r| {
        r.required("messages", |v| sign_messages(v, source))?;
        if let Some(filtered) = t
            .get("filtered_messages")
            .and_then(|v| sign_messages(v, source).ok())
            && Some(&filtered) != r.fields.first().map(|(_, v)| v)
        {
            r.fields
                .push((Value::string("filtered_messages"), filtered));
        }
        r.fields.push((
            Value::string("color"),
            t.get("color")
                .map(string_value)
                .transpose()?
                .unwrap_or_else(|| Value::string("black")),
        ));
        r.fields.push((
            Value::string("has_glowing_text"),
            t.get("has_glowing_text")
                .map(boolean)
                .transpose()?
                .unwrap_or(Value::Bool(false)),
        ));
        Ok(())
    })
}
fn rgb(t: &Tag) -> Result<Value> {
    sunrise_core::color::rgb_color_from_tag(t)
        .map(Value::Int)
        .ok_or_else(|| "expected an RGB number or three-channel vector".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(s: &str) -> Tag {
        sunrise_core::nbt::parse_snbt(s).unwrap().0
    }
    #[test]
    fn a_crossbow_holds_at_most_1024_projectiles() {
        let read = |id: &str, n: usize| {
            let arrow = Tag::compound([("id", Tag::String("minecraft:arrow".into()))]);
            from_component_tag(id, &Tag::List(vec![arrow; n]))
        };
        assert!(read("minecraft:charged_projectiles", 1024).is_ok());
        assert!(read("minecraft:charged_projectiles", 1025).is_err());
        assert!(read("minecraft:bundle_contents", 1025).is_ok());
    }

    #[test]
    fn source_alternatives_and_always_present_defaults_use_codec_types() {
        assert_eq!(
            from_component_tag("minecraft:potion_contents", &parse(r#""healing""#))
                .unwrap()
                .to_tag()
                .unwrap(),
            parse(r#"{potion:"minecraft:healing"}"#)
        );
        assert_eq!(
            from_component_tag("minecraft:profile", &parse(r#""Player""#))
                .unwrap()
                .to_tag()
                .unwrap(),
            parse(r#"{name:"Player"}"#)
        );
        let effects = from_component_tag(
            "minecraft:potion_contents",
            &parse(r#"{custom_effects:[{id:"speed",amplifier:255,show_particles:0b}]}"#),
        )
        .unwrap();
        assert_eq!(
            effects.to_tag().unwrap(),
            parse(
                r#"{custom_effects:[{id:"minecraft:speed",amplifier:-1b,show_particles:0b,show_icon:0b}]}"#
            )
        );
        let sign = from_component_tag(
            "minecraft:sign_text_front",
            &parse(r#"{messages:["a","b","c","d"],filtered_messages:["bad"]}"#),
        )
        .unwrap();
        assert_eq!(
            sign.to_tag().unwrap(),
            parse(r#"{messages:["a","b","c","d"],color:"black",has_glowing_text:0b}"#)
        );
    }
    /// Verifies `minecraft:profile` uses the shared `PROPERTY_MAP` and `UUIDUtil.CODEC` decoders whole.
    #[test]
    fn profile_uses_the_shared_property_map_and_uuid_codecs_whole() {
        let read = |snbt: &str| {
            from_component_tag("minecraft:profile", &parse(snbt))
                .map(|value| value.to_component_tag("minecraft:profile").unwrap())
        };
        // The list form, interleaved PropertyMap grouping, the old unsigned map form, and an empty typed array.
        assert_eq!(
            read(r#"{name:"T",id:[I;1,2,3,4],properties:[{name:"textures",value:"v",signature:"s"}]}"#)
                .unwrap(),
            parse(r#"{name:"T",id:[I;1,2,3,4],properties:[{name:"textures",value:"v",signature:"s"}]}"#)
        );
        assert_eq!(
            read(r#"{name:"T",properties:[{name:"a",value:"1"},{name:"b",value:"2"},{name:"a",value:"3"}]}"#)
                .unwrap(),
            parse(r#"{name:"T",properties:[{name:"a",value:"1"},{name:"a",value:"3"},{name:"b",value:"2"}]}"#)
        );
        assert_eq!(
            read(r#"{name:"T",properties:{textures:["v"]}}"#).unwrap(),
            parse(r#"{name:"T",properties:[{name:"textures",value:"v"}]}"#)
        );
        assert_eq!(
            read(r#"{name:"T",properties:{textures:[I;]}}"#).unwrap(),
            parse(r#"{name:"T"}"#)
        );
        // `PROPERTY`'s bounds decode at the limit.
        for properties in [
            format!(
                r#"{{name:"T",properties:[{{name:"{}",value:"v"}}]}}"#,
                "a".repeat(64)
            ),
            format!(
                r#"{{name:"T",properties:[{{name:"p",value:"{}"}}]}}"#,
                "a".repeat(32767)
            ),
            format!(
                r#"{{name:"T",properties:[{{name:"p",value:"v",signature:"{}"}}]}}"#,
                "a".repeat(1024)
            ),
        ] {
            assert!(read(&properties).is_ok(), "at the limit");
        }
        // Rejects >16 properties, over-long fields, bad signatures/records, and non-4-int UUIDs.
        let records = |n: usize| -> String {
            (0..n)
                .map(|i| format!(r#"{{name:"p{i}",value:"x"}}"#))
                .collect::<Vec<_>>()
                .join(",")
        };
        assert!(read(&format!(r#"{{name:"T",properties:[{}]}}"#, records(16))).is_ok());
        let names = |n: usize| -> String {
            (0..n)
                .map(|i| format!("p{i}:[]"))
                .collect::<Vec<_>>()
                .join(",")
        };
        for invalid in [
            format!(r#"{{name:"T",properties:[{}]}}"#, records(17)),
            format!(r#"{{name:"T",properties:{{{}}}}}"#, names(17)),
            format!(
                r#"{{name:"T",properties:[{{name:"{}",value:"v"}}]}}"#,
                "a".repeat(65)
            ),
            format!(
                r#"{{name:"T",properties:[{{name:"p",value:"{}"}}]}}"#,
                "a".repeat(32768)
            ),
            format!(
                r#"{{name:"T",properties:[{{name:"p",value:"v",signature:"{}"}}]}}"#,
                "a".repeat(1025)
            ),
            r#"{name:"T",properties:[{name:"p",value:"v",signature:1}]}"#.into(),
            r#"{name:"T",properties:[{name:"p"}]}"#.into(),
            r#"{name:"T",properties:{textures:[I;1]}}"#.into(),
            r#"{name:"T",id:[I;1,2,3]}"#.into(),
            r#"{name:"T",id:[I;1,2,3,4,5]}"#.into(),
            r#"{name:"T",id:"00000001-0000-0002-0000-000300000004"}"#.into(),
        ] {
            assert!(read(&invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn numeric_source_alternatives_follow_java_conversion_not_tag_identity() {
        assert_eq!(
            from_component_tag("minecraft:map_id", &Tag::Long(0x1_0000_0001)).unwrap(),
            Value::Int(1)
        );
        assert_eq!(
            from_component_tag("minecraft:dyed_color", &parse("[1.0f,0.0f,0.5f]")).unwrap(),
            Value::Int(0xffff007fu32 as i32)
        );
        let value = from_component_tag(
            "minecraft:custom_model_data",
            &parse("{floats:[I;1,2],flags:[B;0b,1b]}"),
        )
        .unwrap();
        assert_eq!(
            value.to_tag().unwrap(),
            parse("{floats:[1.0f,2.0f],flags:[0b,1b]}")
        );
    }
    #[test]
    fn upgraded_native_templates_do_not_use_persistent_count_bounds() {
        for count in [i32::MIN, -7, 0, 1, 99, 100, 127, i32::MAX] {
            let item = Tag::compound([
                ("id", Tag::String("minecraft:stone".into())),
                ("count", Tag::Int(count)),
            ]);
            let tag = Tag::List(vec![item]);
            let source = from_component_tag("minecraft:bundle_contents", &tag);
            let native = from_upgraded_component_tag("minecraft:bundle_contents", &tag);
            if count == 0 {
                assert!(source.is_err());
                assert!(native.is_err());
                continue;
            }
            let native = native.unwrap();
            if (1..=99).contains(&count) {
                assert_eq!(source.unwrap(), native);
            } else {
                assert!(source.is_err());
                assert!(native.to_tag().is_err());
            }
            assert!(
                matches!(&native,Value::List(values) if matches!(&values[0],Value::Template(item) if item.count==count))
            );
        }
    }
    #[test]
    fn persistent_input_refuses_transient_components_by_name_but_native_stacks_keep_them() {
        for name in [
            "creative_slot_lock",
            "map_post_processing",
            "additional_trade_cost",
        ] {
            let value = if name == "creative_slot_lock" {
                Tag::Compound(Default::default())
            } else {
                Tag::Int(3)
            };
            let error = from_component_tag(&format!("minecraft:{name}"), &value).unwrap_err();
            assert!(error.contains(name), "{error}");
            assert!(from_upgraded_component_tag(&format!("minecraft:{name}"), &value).is_ok());
        }
        let removal =
            parse(r#"{id:"minecraft:stone",components:{"!minecraft:map_post_processing":{}}}"#);
        assert!(
            template_from_tag(&removal)
                .unwrap_err()
                .contains("map_post_processing")
        );
        let native = from_upgraded_component_tag("minecraft:use_remainder", &removal).unwrap();
        let Some(native) = native.into_template() else {
            panic!("use_remainder holds a template");
        };
        assert_eq!(
            native.patch,
            vec![("minecraft:map_post_processing".into(), None)]
        );

        let hidden = parse(r#"{hidden_components:["minecraft:map_post_processing"]}"#);
        assert!(from_component_tag("minecraft:tooltip_display", &hidden).is_ok());
    }
    #[test]
    fn float_ranges_follow_java_ordering_and_refuse_negative_zero_at_a_zero_minimum() {
        let float = |bits: u32| Tag::Float(bits);
        assert!(from_component_tag("minecraft:potion_duration_scale", &float(0)).is_ok());
        assert!(
            from_component_tag("minecraft:potion_duration_scale", &float(0x8000_0000)).is_err()
        );
        assert!(
            from_component_tag(
                "minecraft:potion_duration_scale",
                &float(f32::NAN.to_bits())
            )
            .is_err()
        );
        assert!(
            from_component_tag(
                "minecraft:potion_duration_scale",
                &float(f32::INFINITY.to_bits())
            )
            .is_err()
        );
        let cooldown = |bits: u32| Tag::compound([("seconds", float(bits))]);
        assert!(from_component_tag("minecraft:use_cooldown", &cooldown(1.0f32.to_bits())).is_ok());
        assert!(from_component_tag("minecraft:use_cooldown", &cooldown(0)).is_err());
        assert!(from_component_tag("minecraft:use_cooldown", &cooldown(0x8000_0000)).is_err());
        for (id, field) in [
            ("minecraft:use_effects", "speed_multiplier"),
            ("minecraft:attack_range", "min_reach"),
        ] {
            assert!(from_component_tag(id, &Tag::compound([(field, float(0))])).is_ok());
            assert!(from_component_tag(id, &Tag::compound([(field, float(0x8000_0000))])).is_err());
        }
    }
    #[test]
    fn saved_component_keys_resolve_membership_before_payloads() {
        let valid = parse(r#"{id:"minecraft:stone",components:{"!minecraft:damage":{ignored:7}}}"#);
        assert_eq!(
            template_from_tag(&valid).unwrap().patch,
            vec![("minecraft:damage".into(), None)]
        );
        for (source, missing) in [
            (
                r#"{id:"minecraft:stone",components:{"!minecraft:damage":7}}"#,
                "minecraft:damage",
            ),
            (
                r#"{id:"minecraft:stone",components:{"!minecraft:not_a_component":{}}}"#,
                "minecraft:not_a_component",
            ),
            (
                r#"{id:"minecraft:stone",components:{"mod:unknown":{}}}"#,
                "mod:unknown",
            ),
        ] {
            assert!(
                template_from_tag(&parse(source))
                    .unwrap_err()
                    .contains(missing)
            );
        }
        let hidden = parse(r#"{hidden_components:["minecraft:not_a_component"]}"#);
        assert!(
            from_component_tag("tooltip_display", &hidden)
                .unwrap_err()
                .contains("minecraft:not_a_component")
        );
        assert!(
            from_component_tag("damage", &Tag::Int(-1))
                .unwrap_err()
                .contains("minecraft:damage")
        );
    }

    #[test]
    fn deferred_native_template_validation_accepts_custom_and_checks_builtins() {
        let custom = parse(r#"{id:"minecraft:stick",components:{"sample:charge":{charge:42}}}"#);
        assert!(template_from_tag(&custom).is_err());
        assert_eq!(validate_template_tag_with_deferred_native(&custom), Ok(()));
        for accepted in [
            r#"{id:"minecraft:stick",components:{"!sample:charge":{}}}"#,
            r#"{id:"minecraft:bundle",components:{"minecraft:bundle_contents":[{id:"minecraft:stick",components:{"sample:charge":{charge:7}}}]}}"#,
        ] {
            assert_eq!(
                validate_template_tag_with_deferred_native(&parse(accepted)),
                Ok(()),
                "{accepted}"
            );
        }
        for rejected in [
            r#"{id:"minecraft:stick",components:{"minecraft:max_stack_size":0}}"#,
            r#"{id:"minecraft:stick",components:{"minecraft:not_a_component":{}}}"#,
            r#"{id:"minecraft:stick",components:{"!sample:charge":1}}"#,
            r#"{id:"minecraft:bundle",components:{"minecraft:bundle_contents":[{id:"minecraft:stick",components:{"minecraft:max_stack_size":0}}]}}"#,
        ] {
            assert!(
                validate_template_tag_with_deferred_native(&parse(rejected)).is_err(),
                "{rejected}"
            );
        }
    }

    #[test]
    fn saved_text_rejects_non_components_on_input_and_projection() {
        for tag in [
            Tag::Int(4),
            Tag::List(vec![]),
            parse("{text:4}"),
            parse(r#"{text:"hi",extra:[4]}"#),
        ] {
            assert!(
                from_component_tag("custom_name", &tag)
                    .unwrap_err()
                    .contains("minecraft:custom_name")
            );
            assert!(
                Value::from_nbt(&tag, &[])
                    .to_component_tag("minecraft:custom_name")
                    .is_err()
            );
        }
        let text = parse(r#"{text:"hi",extra:["!"]}"#);
        assert_eq!(
            from_component_tag("custom_name", &text)
                .unwrap()
                .to_component_tag("custom_name")
                .unwrap(),
            text
        );
    }

    #[test]
    fn saved_text_refuses_malformed_style_fields_on_decode_and_projection() {
        for style in [
            r#"color:7"#,
            r#"color:"reset""#,
            r##"color:"#1000000""##,
            r#"font:"UPPER:uniform""#,
            r#"font:{id:"uniform"}"#,
            r#"click_event:{action:"open_file",path:"x"}"#,
            r#"click_event:{action:"open_url",url:"https://example.org/%zz"}"#,
            r#"click_event:{action:"run_command",value:"/say hi"}"#,
            r#"click_event:{action:"suggest_command",command:"/say §hi"}"#,
            r#"click_event:{action:"change_page",page:0}"#,
            r#"click_event:{action:"show_dialog",dialog:7}"#,
            r#"hover_event:{action:"show_text",contents:"legacy"}"#,
            r#"hover_event:{action:"show_entity",id:"pig",uuid:[I;1,2]}"#,
            r#"hover_event:{action:"show_item",id:"stone",count:100}"#,
            r#"hover_event:{action:"show_item",id:"stone",components:{damage:-1}}"#,
        ] {
            let tag = parse(&format!(r#"{{text:"hi",{style}}}"#));
            assert!(from_component_tag("custom_name", &tag).is_err(), "{style}");
            assert!(
                Value::from_nbt(&tag, &[])
                    .to_component_tag("custom_name")
                    .is_err(),
                "{style}"
            );
        }
    }

    #[test]
    fn saved_nbt_component_drops_the_invalid_separator_but_selector_refuses_it() {
        let nbt = parse(r#"{nbt:"foo",storage:"test:bar",separator:{text:1}}"#);
        let no_separator = parse(r#"{nbt:"foo",storage:"test:bar"}"#);
        let decoded = from_component_tag("custom_name", &nbt).unwrap();
        assert_eq!(
            decoded.to_component_tag("custom_name").unwrap(),
            no_separator
        );
        assert_eq!(
            text_from_tag(&nbt, &|_| false, &|_| false).unwrap(),
            decoded
        );

        let selector = parse(r#"{selector:"@s",separator:{text:1}}"#);
        assert!(from_component_tag("custom_name", &selector).is_err());
        assert!(text_from_tag(&selector, &|_| false, &|_| false).is_err());
    }

    #[test]
    fn text_accepts_vanilla_codec_identifiers_and_primitive_array_lists() {
        for (input, expected) in [
            (r#"{text:"x",font:"..:"}"#, r#"{text:"x",font:"..:"}"#),
            (
                r#"{text:"x",hover_event:{action:"show_entity",id:"pig",uuid:[B;1b,2b,3b,4b]}}"#,
                r#"{text:"x",hover_event:{action:"show_entity",id:"minecraft:pig",uuid:[I;1,2,3,4]}}"#,
            ),
            (
                r#"{text:"x",hover_event:{action:"show_entity",id:"pig",uuid:[L;1L,2L,3L,4L]}}"#,
                r#"{text:"x",hover_event:{action:"show_entity",id:"minecraft:pig",uuid:[I;1,2,3,4]}}"#,
            ),
            (
                r#"{object:"player",player:{name:"Steve",properties:{unused:[I;]}}}"#,
                r#"{player:{name:"Steve"}}"#,
            ),
        ] {
            let value = text_from_tag(&parse(input), &|_| false, &|_| false).unwrap();
            assert_eq!(
                value.to_component_tag("custom_name").unwrap(),
                parse(expected)
            );
        }
    }

    #[test]
    fn saved_text_refuses_nested_hover_transient_sets_and_removals() {
        for tag in [
            parse(
                r#"{text:"item",hover_event:{action:"show_item",id:"stone",components:{creative_slot_lock:{}}}}"#,
            ),
            parse(
                r#"{text:"outer",hover_event:{action:"show_text",value:{text:"item",hover_event:{action:"show_item",id:"stone",components:{"!creative_slot_lock":{}}}}}}"#,
            ),
        ] {
            for error in [
                from_component_tag("custom_name", &tag).unwrap_err(),
                Value::from_nbt(&tag, &[])
                    .to_component_tag("custom_name")
                    .unwrap_err(),
            ] {
                assert!(error.contains("minecraft:custom_name"));
                assert!(error.contains("minecraft:creative_slot_lock"));
            }
        }
    }

    #[test]
    fn saved_text_projects_canonical_style_and_the_hover_items_own_patch() {
        let input = parse(
            r##"{
            type:"text",text:"item",color:"#+Ａ",font:":uniform",bold:2s,
            click_event:{action:"change_page",page:2s},
            hover_event:{action:"show_item",id:"stone",count:1b,components:{
                damage:2s,
                "!unbreakable":{ignored:1},
                custom_name:{type:"text",text:"inner"},
                custom_data:{bold:7b,creative_slot_lock:{}}
            }}
        }"##,
        );
        let output = parse(
            r##"{
            text:"item",color:"#00000A",font:"minecraft:uniform",bold:1b,
            click_event:{action:"change_page",page:2},
            hover_event:{action:"show_item",id:"minecraft:stone",components:{
                "minecraft:damage":2,
                "!minecraft:unbreakable":{},
                "minecraft:custom_name":"inner",
                "minecraft:custom_data":{bold:7b,creative_slot_lock:{}}
            }}
        }"##,
        );
        let value = from_component_tag("custom_name", &input).unwrap();
        assert_eq!(value.to_component_tag("custom_name").unwrap(), output);
        assert_eq!(from_component_tag("custom_name", &output).unwrap(), value);
    }

    #[test]
    fn saved_custom_data_accepts_flattened_snbt_as_the_same_compound() {
        let compound = parse("{x:1}");
        let value = from_component_tag("custom_data", &Tag::String("{x:1}  ".into())).unwrap();
        assert_eq!(value, from_component_tag("custom_data", &compound).unwrap());
        assert_eq!(value.to_component_tag("custom_data").unwrap(), compound);
        for invalid in ["{x:1} junk", "[1]"] {
            assert!(from_component_tag("custom_data", &Tag::String(invalid.into())).is_err());
        }
    }

    #[test]
    fn saved_and_upgraded_trees_can_exceed_the_binary_read_depth() {
        // Go far enough past 512 to exercise stack growth on smaller workers.
        std::thread::Builder::new()
            .stack_size(512 << 10)
            .spawn(|| {
                let mut tag = Tag::Int(1);
                let levels = 1200;
                for _ in 0..levels {
                    tag = Tag::compound([("a", tag)]);
                }
                let flattened = |n: usize| {
                    Tag::String(
                        format!("{}1{}", "{a:".repeat(n), "}".repeat(n))
                            .as_str()
                            .into(),
                    )
                };
                assert!(from_component_tag("custom_data", &flattened(512)).is_ok());
                assert!(from_component_tag("custom_data", &flattened(513)).is_err());
                for value in [
                    from_component_tag("custom_data", &tag).unwrap(),
                    from_upgraded_component_tag("custom_data", &tag).unwrap(),
                ] {
                    let output = value.to_component_tag("custom_data").unwrap();
                    let mut leaf = &output;
                    for _ in 0..levels {
                        leaf = leaf.get("a").unwrap();
                    }
                    assert_eq!(leaf, &Tag::Int(1));
                    sunrise_core::nbt::discard_tag(output);
                }
                sunrise_core::nbt::discard_tag(tag);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
