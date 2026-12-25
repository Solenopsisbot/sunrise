//! Code-free projection for the recipe book's remote display and craftable filter.
use mod_api::item::crafting::{Ingredient, IngredientRule, Shape};
use mod_api::{
    PlacementInfo, RecipeBookCategory, RecipeBookDisplay, RecipeBookDisplayEntry, RecipeBookTypeKey,
};
use std::collections::HashSet;
use sunrise_core::nbt::Compound;

#[derive(mod_api::Wire)]
pub(super) struct Category {
    id: String,
    recipe_type: String,
    icon: WireIconStack,
    secondary_icon: Option<WireIconStack>,
    target_menu: String,
    book: RecipeBookTypeKey,
    search_group: String,
    displays: Vec<Entry>,
}

/// Stable wire form of a category tab icon: canonical item id, never a local slot.
#[derive(mod_api::Wire)]
struct WireIconStack {
    item: mod_api::Identifier,
    count: u32,
    damage: Option<u32>,
    components: Option<Compound>,
}

#[derive(mod_api::Wire)]
struct Entry {
    recipe: String,
    displays: Vec<RecipeBookDisplay>,
    placement: Option<Cells>,
}

#[derive(mod_api::Wire)]
struct Cells {
    cells: Vec<Option<StaticIngredient>>,
    shape: Option<[u16; 2]>,
}

#[derive(mod_api::Wire)]
struct StaticIngredient {
    items: HashSet<String>,
    order: Vec<String>,
    children: Option<(Shape, Vec<Self>)>,
    rule: Option<Box<IngredientRule>>,
    display: Option<Box<Compound>>,
}

fn has_custom(value: &Ingredient) -> bool {
    let mut pending = vec![value];
    while let Some(ingredient) = pending.pop() {
        if ingredient.custom.is_some() {
            return true;
        }
        if let Some((_, children)) = &ingredient.children {
            pending.extend(children);
        }
    }
    false
}

fn full_order(items: &HashSet<String>, existing: &[String]) -> Vec<String> {
    let mut seen =
        crate::fast_hash::FxHashSet::with_capacity_and_hasher(items.len(), Default::default()); // LOOKUP
    let mut order = Vec::with_capacity(items.len());
    for item in existing {
        if let Some(known) = items.get(item)
            && seen.insert(known.as_str())
        {
            order.push(known.clone());
        }
    }
    if order.len() < items.len() {
        let mut missing: Vec<&str> = items
            .iter()
            .map(String::as_str)
            .filter(|item| !seen.contains(item))
            .collect();
        missing.sort_unstable();
        order.extend(missing.into_iter().map(str::to_owned));
    }
    order
}

fn write_projected_ingredient(out: &mut mod_api::wire::Writer, value: &Ingredient) {
    if out.error().is_some() {
        return;
    }
    if has_custom(value) {
        let order = full_order(&value.items, &value.order);
        out.record(|out| {
            out.put(&value.items);
            out.put(&order);
            out.put(&0u8);
            out.put(&0u8);
            out.put(&value.display);
        });
        return;
    }
    write_static_ingredient(out, value);
}

fn write_static_ingredient(out: &mut mod_api::wire::Writer, value: &Ingredient) {
    if out.error().is_some() {
        return;
    }
    out.record(|out| {
        out.put(&value.items);
        out.put(&value.order);
        match &value.children {
            None => out.put(&0u8),
            Some((shape, children)) => {
                out.put(&1u8);
                out.put(shape);
                out.put_len(children.len());
                for child in children {
                    if out.error().is_some() {
                        return;
                    }
                    write_static_ingredient(out, child);
                }
            }
        }
        out.put(&value.rule);
        out.put(&value.display);
    });
}

fn write_cells(out: &mut mod_api::wire::Writer, info: &PlacementInfo) {
    if out.error().is_some() {
        return;
    }
    // Match PlacementInfo.createFromOptionals / Ingredient.isEmpty: an empty
    // candidate set collapses placement to NOT_PLACEABLE while keeping displays.
    let collapsed = info
        .cells
        .iter()
        .flatten()
        .any(|ingredient| ingredient.items.is_empty());
    out.record(|out| {
        if collapsed {
            out.put_len(0);
            out.put(&0u8);
            return;
        }
        out.put_len(info.cells.len());
        for cell in &info.cells {
            if out.error().is_some() {
                return;
            }
            match cell {
                None => out.put(&0u8),
                Some(ingredient) => {
                    out.put(&1u8);
                    write_projected_ingredient(out, ingredient);
                }
            }
        }
        out.put(&info.shape);
    });
}

fn icon_identifier(stack: &mod_api::ItemStack) -> Result<mod_api::Identifier, super::Refusal> {
    let id = mod_api::__private::item_key_id(stack.item()).ok_or(super::Refusal::Invalid)?;
    mod_api::Identifier::parse(id)
        .ok()
        .ok_or(super::Refusal::Invalid)
}

fn write_icon_stack(
    out: &mut mod_api::wire::Writer,
    item: &mod_api::Identifier,
    stack: &mod_api::ItemStack,
) {
    out.record(|out| {
        out.put(item);
        out.put(&stack.count());
        out.put(&stack.damage_component());
        out.put_opt(stack.components().map(mod_api::Components::as_nbt));
    });
}

fn resolve_category_icons(
    category: &RecipeBookCategory,
) -> Result<(mod_api::Identifier, Option<mod_api::Identifier>), super::Refusal> {
    let primary = icon_identifier(&category.icon)?;
    let secondary = category
        .secondary_icon
        .as_ref()
        .map(icon_identifier)
        .transpose()?;
    Ok((primary, secondary))
}

fn write_category_header(
    out: &mut mod_api::wire::Writer,
    category: &RecipeBookCategory,
    primary: &mod_api::Identifier,
    secondary: Option<&mod_api::Identifier>,
) {
    out.put(&category.id);
    out.put(&category.recipe_type);
    write_icon_stack(out, primary, &category.icon);
    match (secondary, &category.secondary_icon) {
        (Some(item), Some(stack)) => {
            out.put(&1u8);
            write_icon_stack(out, item, stack);
        }
        _ => out.put(&0u8),
    }
    out.put(&category.target_menu);
    out.put(&category.book);
    out.put(&category.search_group);
}

fn write_entry(
    out: &mut mod_api::wire::Writer,
    recipe: &str,
    displays: &[RecipeBookDisplay],
    placement: Option<&PlacementInfo>,
) {
    if out.error().is_some() {
        return;
    }
    out.record(|out| {
        out.put(recipe);
        out.put(displays);
        match placement {
            None => out.put(&0u8),
            Some(info) => {
                out.put(&1u8);
                write_cells(out, info);
            }
        }
    });
}

pub(super) fn write_categories(
    out: &mut mod_api::wire::Writer,
    declarations: &[RecipeBookCategory],
) -> Result<(), super::Refusal> {
    out.put_len(declarations.len());
    for category in declarations {
        if out.error().is_some() {
            return Ok(());
        }
        let (primary, secondary) = resolve_category_icons(category)?;
        out.record(|out| {
            write_category_header(out, category, &primary, secondary.as_ref());
            out.put_len(category.displays.len());
            for entry in &category.displays {
                if out.error().is_some() {
                    return;
                }
                write_entry(
                    out,
                    &entry.recipe,
                    &entry.displays,
                    entry.placement.as_ref(),
                );
            }
        });
    }
    Ok(())
}

pub(super) fn write_borrowed_categories(
    out: &mut mod_api::wire::Writer,
    declarations: &[super::BorrowedCategory<'_>],
) -> Result<(), super::Refusal> {
    out.put_len(declarations.len());
    for borrowed in declarations {
        if out.error().is_some() {
            return Ok(());
        }
        let (primary, secondary) = resolve_category_icons(borrowed.category)?;
        out.record(|out| {
            write_category_header(out, borrowed.category, &primary, secondary.as_ref());
            out.put_len(borrowed.displays.len());
            for entry in &borrowed.displays {
                if out.error().is_some() {
                    return;
                }
                write_entry(out, entry.recipe, &entry.displays, entry.placement);
            }
        });
    }
    Ok(())
}

impl From<StaticIngredient> for Ingredient {
    fn from(mut value: StaticIngredient) -> Self {
        let leaf = |node: StaticIngredient| Self {
            items: node.items,
            order: node.order,
            custom: None,
            children: None,
            rule: node.rule,
            display: node.display,
        };
        let Some((root_shape, root_kids)) = value.children.take() else {
            return leaf(value);
        };
        let mut stack: Vec<(
            StaticIngredient,
            Shape,
            std::vec::IntoIter<StaticIngredient>,
            Vec<Self>,
        )> = vec![(value, root_shape, root_kids.into_iter(), Vec::new())];
        loop {
            let next = stack.last_mut().expect("non-empty decode stack").2.next();
            if let Some(mut child) = next {
                if let Some((shape, kids)) = child.children.take() {
                    let cap = kids.len();
                    stack.push((child, shape, kids.into_iter(), Vec::with_capacity(cap)));
                } else {
                    stack
                        .last_mut()
                        .expect("non-empty decode stack")
                        .3
                        .push(leaf(child));
                }
            } else {
                let (node, shape, _, children) = stack.pop().expect("non-empty decode stack");
                let mut converted = leaf(node);
                converted.children = Some((shape, children));
                if let Some(parent) = stack.last_mut() {
                    parent.3.push(converted);
                } else {
                    return converted;
                }
            }
        }
    }
}

impl TryFrom<WireIconStack> for mod_api::ItemStack {
    type Error = super::Refusal;
    fn try_from(value: WireIconStack) -> Result<Self, Self::Error> {
        let key = mod_api::__private::item_key_by_identifier(&value.item)
            .ok_or(super::Refusal::Invalid)?;
        let mut stack = mod_api::ItemStack::new(key, value.count).ok_or(super::Refusal::Invalid)?;
        if let Some(damage) = value.damage {
            stack.set_damage(damage);
        }
        if let Some(components) = value.components {
            stack
                .set_components(components)
                .map_err(|_| super::Refusal::Invalid)?;
        }
        Ok(stack)
    }
}

impl TryFrom<Category> for RecipeBookCategory {
    type Error = super::Refusal;
    fn try_from(value: Category) -> Result<Self, Self::Error> {
        Ok(Self {
            id: value.id,
            recipe_type: value.recipe_type,
            icon: value.icon.try_into()?,
            secondary_icon: value.secondary_icon.map(TryInto::try_into).transpose()?,
            target_menu: value.target_menu,
            book: value.book,
            search_group: value.search_group,
            displays: value
                .displays
                .into_iter()
                .map(|entry| RecipeBookDisplayEntry {
                    recipe: entry.recipe,
                    displays: entry.displays,
                    placement: entry.placement.map(|info| PlacementInfo {
                        cells: info
                            .cells
                            .into_iter()
                            .map(|cell| cell.map(Into::into))
                            .collect(),
                        shape: info.shape,
                    }),
                })
                .collect(),
        })
    }
}
