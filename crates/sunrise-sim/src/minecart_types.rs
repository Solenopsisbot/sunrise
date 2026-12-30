//! The minecart types content mods add: each copies a vanilla minecart, whose
//! behavior it keeps, and names its own items, displayed block and menu.
use std::sync::OnceLock;

use mod_api::{__private::entity_types as vt, EntityTypeKey};
use sunrise_mod_package::content::{EntityType, MinecartPlacement};

use crate::store::classes_generated::{KINDS, KindSpec, kind_spec};

/// A content minecart's registered entity type and what sets it apart from its template.
#[derive(Debug, PartialEq)]
pub struct MinecartType {
    pub id: &'static str,
    /// The vanilla minecart it behaves as.
    pub template: &'static str,
    /// `getDropItem`; also what places it, as `placement` says.
    pub item: &'static str,
    /// `getPickResult`.
    pub pick_item: &'static str,
    /// Whether a dispenser puts `item` on a rail as this cart.
    pub dispensable: bool,
    pub placement: MinecartPlacement,
    /// `getDefaultDisplayBlockState`'s block, when not the template's.
    pub display_block: Option<&'static str>,
    /// Whether the default block shows whatever `DisplayState` holds.
    pub display_block_fixed: bool,
    /// `getDefaultDisplayOffset`, when not the template's.
    pub display_offset: Option<i32>,
    /// Translation key of the menu's title, whatever the cart is named.
    pub title: Option<&'static str>,
    /// The menu it opens, when not the template's.
    pub menu: Option<&'static str>,
    key: OnceLock<EntityTypeKey>,
}

impl MinecartType {
    /// The type a content mod's declaration describes; `None` when it is not a minecart.
    pub fn from_content(t: &EntityType) -> Option<Self> {
        let leak = |s: &String| -> &'static str { Box::leak(s.clone().into_boxed_str()) };
        if !t.is_minecart() {
            return None;
        }
        let template = leak(&t.template);
        Some(Self {
            id: leak(&t.id),
            template,
            item: leak(t.item.as_ref()?),
            // A minecart's item has its type's id.
            pick_item: t.pick_item.as_ref().map_or(template, leak),
            dispensable: t.dispensable.unwrap_or(false),
            placement: t.placement(),
            display_block: t.display_block.as_ref().map(leak),
            display_block_fixed: t.display_block_fixed.unwrap_or(false),
            display_offset: t.display_offset,
            title: t.title.as_ref().map(leak),
            menu: t.menu.as_ref().map(leak),
            key: OnceLock::new(),
        })
    }
    /// The type's registry key, once the entity registry is resolved.
    pub fn key(&self) -> EntityTypeKey {
        *self
            .key
            .get()
            .expect("minecart types are bound with the entity registry")
    }
}

static TYPES: OnceLock<Vec<MinecartType>> = OnceLock::new();

/// Registers the minecarts among the content mods' entity types, once per process
/// (false when it already was).
pub fn register_minecart_types<'a>(types: impl IntoIterator<Item = &'a EntityType>) -> bool {
    if TYPES.get().is_some() {
        return false;
    }
    let types = types.into_iter().filter_map(MinecartType::from_content);
    TYPES.set(types.collect()).is_ok()
}

/// Gives each registered minecart type its entity registry key.
pub fn bind_minecart_type_keys(
    key: impl Fn(&str) -> Option<EntityTypeKey>,
) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    for t in minecart_types() {
        match key(t.id) {
            Some(key) => {
                let _ = t.key.set(key);
            }
            None => errors.push(format!(
                "minecart type {} has no entity registry slot",
                t.id
            )),
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// The content mods' minecart types, in registry order.
pub fn minecart_types() -> &'static [MinecartType] {
    TYPES.get().map_or(&[], Vec::as_slice)
}

/// The mod minecart with entity type `id`; out of line, as vanilla's never are.
#[cold]
#[inline(never)]
pub fn minecart_type(id: &str) -> Option<&'static MinecartType> {
    minecart_types().iter().find(|t| t.id == id)
}

/// The mod minecart of registry key `key`.
#[cold]
#[inline(never)]
pub fn minecart_type_by_key(key: EntityTypeKey) -> Option<&'static MinecartType> {
    minecart_types().iter().find(|t| t.key.get() == Some(&key))
}

/// Each mod type's template spec, by its key past the vanilla ones.
static TEMPLATE_SPECS: OnceLock<Vec<Option<&'static KindSpec>>> = OnceLock::new();

/// Looks up every mod type's template once, when the entity registry is resolved and the mods' types are registered.
/// Refuses a type whose template cannot be bound: it would behave as one declared without a template.
pub fn bind_template_specs(key: impl Fn(&str) -> Option<EntityTypeKey>) -> Result<(), Vec<String>> {
    let mut specs = Vec::new();
    let mut errors = Vec::new();
    for &(id, template) in crate::lan::track::templates() {
        let mut refuse =
            |why| errors.push(format!("entity type {id} (template {template}): {why}"));
        let Some(key) = key(id) else {
            refuse("it has no entity registry slot");
            continue;
        };
        let Some(index) = (u32::from(&key) as usize).checked_sub(KINDS.len()) else {
            refuse("its entity registry slot is a vanilla type's");
            continue;
        };
        let Some(spec) = find_template_spec(key) else {
            refuse("the template has no vanilla entity layout");
            continue;
        };
        if specs.len() <= index {
            specs.resize(index + 1, None);
        }
        specs[index] = Some(spec);
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    let _ = TEMPLATE_SPECS.set(specs);
    Ok(())
}

/// The generated spec of the vanilla type a mod's `kind` copies.
fn template_spec(kind: EntityTypeKey) -> Option<&'static KindSpec> {
    match TEMPLATE_SPECS.get() {
        Some(specs) => {
            let index = (u32::from(&kind) as usize).checked_sub(KINDS.len())?;
            *specs.get(index)?
        }
        None => find_template_spec(kind),
    }
}

#[cold]
#[inline(never)]
fn find_template_spec(kind: EntityTypeKey) -> Option<&'static KindSpec> {
    let template = if let Some(cart) = minecart_type_by_key(kind) {
        vt::vanilla_key(cart.template)?
    } else if crate::projectiles::arrow_type_by_key(kind).is_some() {
        vt::ARROW
    } else {
        crate::lan::track::template_kind(mod_api::__private::entity_type_name(kind)?)?
    };
    kind_spec(template)
}

/// The generated spec `kind` behaves as: its own, or its template's for a mod's type, whose
/// Java class extends the template's. Its `id` is the template's then. A mod type without a
/// template has none and is known by the body it holds.
#[inline]
pub fn behavior_spec(kind: EntityTypeKey) -> Option<&'static KindSpec> {
    kind_spec(kind).or_else(|| template_spec(kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_that_cannot_bind_names_its_entity_and_template() {
        crate::projectiles::register_test_types();
        let errors = bind_template_specs(|_| None).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|error| error.contains("ruby:hound") && error.contains("minecraft:wolf")),
            "{errors:?}"
        );
        let errors = bind_template_specs(|_| Some(vt::MARKER)).unwrap_err();
        assert!(
            errors.iter().all(|error| error.contains("vanilla type's")),
            "{errors:?}"
        );
    }
}
