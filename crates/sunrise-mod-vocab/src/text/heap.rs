//! The heap a component tree retains beyond its own inline size, for the budgets that hold a
//! decoded value in memory (a connection's synchronized registries, for one).
use super::{
    Text, TextClick, TextContent, TextHover, TextNbtSource, TextObject, TextProfile,
    TextProfileProperty, TextStyle,
};
use crate::Tag;

impl Text {
    /// The heap this tree retains beyond `size_of::<Text>()`: every node's strings, the vectors
    /// that hold its children and arguments, and its metadata compounds.
    pub(crate) fn heap_bytes(&self) -> usize {
        content_heap_bytes(&self.content)
            .saturating_add(style_heap_bytes(&self.style))
            .saturating_add(text_list_heap_bytes(&self.children))
            .saturating_add(tag_heap_bytes(&self.metadata))
    }
}

fn content_heap_bytes(content: &TextContent) -> usize {
    match content {
        TextContent::Literal(text) | TextContent::Keybind(text) => text.capacity(),
        TextContent::Translatable {
            key,
            fallback,
            arguments,
        } => key
            .capacity()
            .saturating_add(string_heap_bytes(fallback.as_ref()))
            .saturating_add(text_list_heap_bytes(arguments)),
        TextContent::Selector {
            pattern,
            separator,
        } => pattern
            .capacity()
            .saturating_add(text_opt_heap_bytes(separator.as_deref())),
        TextContent::Score { name, objective } => name.capacity().saturating_add(objective.capacity()),
        TextContent::Nbt {
            path,
            interpret: _, // A flag: it holds no bytes of its own.
            source,
            separator,
        } => path
            .capacity()
            .saturating_add(match source {
                TextNbtSource::Block(text)
                | TextNbtSource::Entity(text)
                | TextNbtSource::Storage(text) => text.capacity(),
            })
            .saturating_add(text_opt_heap_bytes(separator.as_deref())),
        TextContent::Object(object) => object_heap_bytes(object),
    }
}

fn object_heap_bytes(object: &TextObject) -> usize {
    match object {
        TextObject::Player { profile, fallback, .. } => {
            profile_heap_bytes(profile).saturating_add(text_opt_heap_bytes(fallback.as_deref()))
        }
        TextObject::Atlas {
            atlas,
            sprite,
            fallback,
        } => atlas
            .capacity()
            .saturating_add(sprite.capacity())
            .saturating_add(text_opt_heap_bytes(fallback.as_deref())),
    }
}

fn profile_heap_bytes(profile: &TextProfile) -> usize {
    string_heap_bytes(profile.name.as_ref())
        .saturating_add(properties_heap_bytes(&profile.properties))
        .saturating_add(tag_heap_bytes(&profile.metadata))
}

fn properties_heap_bytes(properties: &Vec<TextProfileProperty>) -> usize {
    properties
        .capacity()
        .saturating_mul(size_of::<TextProfileProperty>())
        .saturating_add(properties.iter().fold(0, |bytes, property| {
            bytes
                .saturating_add(property.name.capacity())
                .saturating_add(property.value.capacity())
                .saturating_add(string_heap_bytes(property.signature.as_ref()))
                .saturating_add(tag_heap_bytes(&property.metadata))
        }))
}

fn style_heap_bytes(style: &TextStyle) -> usize {
    string_heap_bytes(style.color.as_ref())
        .saturating_add(click_heap_bytes(style.click.as_ref()))
        .saturating_add(hover_heap_bytes(style.hover.as_ref()))
        .saturating_add(string_heap_bytes(style.insertion.as_ref()))
        .saturating_add(string_heap_bytes(style.font.as_ref()))
        .saturating_add(tag_heap_bytes(&style.metadata))
}

fn click_heap_bytes(click: Option<&TextClick>) -> usize {
    match click {
        Some(TextClick::OpenUrl(text))
        | Some(TextClick::SuggestCommand(text))
        | Some(TextClick::RunCommand(text))
        | Some(TextClick::CopyToClipboard(text)) => text.capacity(),
        Some(TextClick::ShowDialog(tag)) => tag_heap_bytes(tag),
        Some(TextClick::Custom { id, payload }) => id
            .capacity()
            .saturating_add(payload.as_ref().map_or(0, tag_heap_bytes)),
        Some(TextClick::ChangePage(_)) | None => 0,
    }
}

fn hover_heap_bytes(hover: Option<&TextHover>) -> usize {
    match hover {
        Some(TextHover::Text(text)) => text.heap_bytes(),
        Some(TextHover::Item { id, components, .. }) => id
            .capacity()
            .saturating_add(components.as_ref().map_or(0, tag_heap_bytes)),
        Some(TextHover::Entity { kind, name, .. }) => {
            kind.capacity()
                .saturating_add(name.as_deref().map_or(0, Text::heap_bytes))
        }
        None => 0,
    }
}

fn text_list_heap_bytes(texts: &Vec<Text>) -> usize {
    texts
        .capacity()
        .saturating_mul(size_of::<Text>())
        .saturating_add(texts.iter().fold(0, |bytes, text| {
            bytes.saturating_add(text.heap_bytes())
        }))
}

fn text_opt_heap_bytes(text: Option<&Text>) -> usize {
    text.map_or(0, Text::heap_bytes)
}

fn string_heap_bytes(text: Option<&String>) -> usize {
    text.map_or(0, String::capacity)
}

/// The heap a tag retains, as `HashMap`-backed compounds and their strings count it.
fn tag_heap_bytes(tag: &Tag) -> usize {
    match tag {
        Tag::ByteArray(bytes) => bytes.capacity(),
        Tag::String(text) => text.0.capacity().saturating_mul(size_of::<u16>()),
        Tag::IntArray(ints) => ints.capacity().saturating_mul(size_of::<i32>()),
        Tag::LongArray(longs) => longs.capacity().saturating_mul(size_of::<i64>()),
        Tag::List(items) => items
            .capacity()
            .saturating_mul(size_of::<Tag>())
            .saturating_add(items.iter().fold(0, |bytes, item| {
                bytes.saturating_add(tag_heap_bytes(item))
            })),
        Tag::Compound(compound) => compound.iter().fold(compound.storage_bytes(), |bytes, (key, value)| {
            bytes
                .saturating_add(key.0.capacity().saturating_mul(size_of::<u16>()))
                .saturating_add(tag_heap_bytes(value))
        }),
        Tag::End
        | Tag::Byte(_)
        | Tag::Short(_)
        | Tag::Int(_)
        | Tag::Long(_)
        | Tag::Float(_)
        | Tag::Double(_) => 0,
    }
}
