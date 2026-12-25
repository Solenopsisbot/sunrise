//! Validate the complete mod recipe-book generation before publishing any tab.
use super::*;
use std::result::Result;
use sunrise_sim::recipe_book::{DisplayLoadError, DisplayResources, ModBookIndex};

/// Resolve a category tab icon against known item ids, refusing `minecraft:air` and unrepresentable stacks.
pub fn resolve_icon(
    stack: &mod_api::ItemStack,
    known_item: impl Fn(&str) -> bool,
) -> Result<sunrise_sim::items::ItemStack, DisplayLoadError> {
    let id = mod_api::__private::item_key_id(stack.item()).ok_or(DisplayLoadError::InvalidStack)?;
    if id == "minecraft:air" {
        return Err(DisplayLoadError::UnknownResource {
            kind: "item",
            id: id.to_owned(),
        });
    }
    let icon = api_values::stack_value(stack).map_err(|_| DisplayLoadError::InvalidStack)?;
    known_item(&icon.item)
        .then_some(icon)
        .ok_or(DisplayLoadError::InvalidStack)
}

pub struct Resources<'a, 'w, S: crate::game::SideGame<'w>>(
    pub &'a S,
    pub std::marker::PhantomData<fn(&'w ()) -> &'w ()>,
);
impl<'__carrier, S: crate::game::SideGame<'__carrier>> DisplayResources
    for Resources<'_, '__carrier, S>
{
    fn book(&self, key: &mod_api::item::recipe_book::RecipeBookTypeKey) -> bool {
        key.is_registered()
    }
    fn item(&self, id: &str) -> bool {
        self.0.items().get(id).is_some()
    }
    fn stack(&self, stack: &mod_api::ItemStack) -> bool {
        api_values::stack_value(stack).is_ok_and(|stack| self.item(&stack.item))
    }
    fn icon(
        &self,
        stack: &mod_api::ItemStack,
    ) -> Result<sunrise_sim::items::ItemStack, DisplayLoadError> {
        resolve_icon(stack, |id| self.item(id))
    }
    fn tag(&self, id: &str) -> bool {
        self.0.items().item_tags.contains_key(id)
    }
    fn component(&self, id: &str) -> bool {
        self.0
            .ui
            .registries
            .ids("minecraft:data_component_type")
            .iter()
            .any(|name| name == id)
            || sunrise_protocol::item::custom::id(id).is_some()
    }
    fn trim_pattern(&self, id: &str) -> bool {
        self.0
            .ui
            .registries
            .ids("minecraft:trim_pattern")
            .iter()
            .any(|name| name == id)
    }
    fn menu(&self, id: &str) -> bool {
        mod_api::__private::menu_keys()
            .into_iter()
            .any(|key| mod_api::__private::menu_key_id(key).as_deref() == Some(id))
    }
    fn menu_layout(
        &self,
        id: &str,
    ) -> Option<sunrise_sim::recipe_book::menu_layout::MenuLayoutMetadata> {
        let menu = sunrise_level::containers::mod_menu_type(id)?;
        Some(sunrise_sim::recipe_book::menu_layout::MenuLayoutMetadata {
            slots: u16::try_from(menu.slots).ok()?,
            crafting: menu
                .crafting
                .map(|grid| (grid.grid as u16, grid.size as u16, grid.result as u16)),
        })
    }
    fn recipe_type(&self, kind: &str) -> bool {
        self.0.recipes().by_type.contains_key(kind)
    }
    fn recipe(&self, id: &str, kind: &str) -> bool {
        self.0
            .recipes()
            .by_type
            .get(kind)
            .is_some_and(|recipes| recipes.iter().any(|recipe| recipe.id == id))
    }
}

pub trait NativeBookDisplaysGameExt1<'__sg>: crate::game::SideGame<'__sg> {
    /// The owning declaration generation, including its typed load refusal.
    /// Cache failures too: malformed input never invokes callbacks every frame.
    fn ensure_mod_book_displays(&mut self, lp: &mut crate::game::Turn<Self::TurnSide>) {
        if self.recipe_tables.books.is_some() {
            return;
        }
        let mut declarations = Vec::new();
        self.native_recipe_book_categories(lp, &mut declarations);
        let books = ModBookIndex::build(declarations, &Resources(self, std::marker::PhantomData));
        if let Err(error) = &books {
            log::error!("recipe book declarations refused: {error:?}");
        }
        self.recipe_tables.books = Some(books);
    }
}
impl<'__sg, G: crate::game::SideGame<'__sg>> NativeBookDisplaysGameExt1<'__sg> for G {}

use crate::game::tables::GameItems as _;

use crate::game::native_hooks::recipe_book_categories::GameHooks as _;
