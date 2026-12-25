//! The recipes fake: the tags and recipe files a test hands the host, parsed the way a
//! data load parses them.
use crate::__private::ingredient_parser::WalkedIngredient;
use crate::item::crafting::Recipe;
use crate::{DataLoadContext, DataLoadOrigin, LoadedMods, RecipeJsonError};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

/// The recipe data a test hands [`FakeHost`](super::FakeHost): the item and fluid tags its files
/// name, and the recipe files of each recipe type.
///
/// The fake reads it with the code the game loads recipes with: [`FakeHost`](super::FakeHost)'s
/// `recipe_ingredient` walks an ingredient through
/// [`WalkedIngredient`](crate::__private::ingredient_parser::WalkedIngredient), the walk both
/// ingredient kinds share, and `FakeRecipes` answers [`DataLoadContext`], so
/// [`FluidIngredient::from_json`](crate::FluidIngredient::from_json) and
/// [`SizedFluidIngredient::from_json`](crate::SizedFluidIngredient::from_json) parse a fluid
/// ingredient here exactly as they do in a mod's data loader.
///
/// ```
/// use mod_api::testing::FakeHost;
///
/// let mut host = FakeHost::new();
/// host.registries.resolve_fluids(["minecraft:water", "test:brine"]).unwrap();
/// host.recipes.fluid_tag("c:water", ["minecraft:water"]);
/// let json = serde_json::json!({"ingredient": "#c:water", "amount": 250});
/// let sized = mod_api::SizedFluidIngredient::from_json(&json, &host.recipes).unwrap();
/// assert_eq!(sized.amount, 250);
/// assert_eq!(sized.ingredient.fluids().len(), 1);
/// ```
#[derive(Clone)]
pub struct FakeRecipes {
    item_tags: HashMap<String, Vec<String>>,
    fluid_tags: Vec<(String, Arc<[String]>)>,
    files: HashMap<String, Vec<(String, Arc<Value>)>>,
    mods: LoadedMods,
}

impl Default for FakeRecipes {
    fn default() -> Self {
        Self {
            item_tags: HashMap::new(),
            fluid_tags: Vec::new(),
            files: HashMap::new(),
            mods: LoadedMods::new(),
        }
    }
}

impl std::fmt::Debug for FakeRecipes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeRecipes")
            .field("item_tags", &self.item_tags)
            .field("fluid_tags", &self.fluid_tags)
            .field("files", &self.files)
            .finish_non_exhaustive()
    }
}

impl FakeRecipes {
    /// Give item `tag` (written without `#`) these members, in this order, so an ingredient
    /// naming `#tag` matches them. Members the fake's item table does not hold are left out, as
    /// the game leaves out the members it does not know.
    pub fn item_tag(
        &mut self,
        tag: &str,
        items: impl IntoIterator<Item = impl Into<String>>,
    ) -> &mut Self {
        self.item_tags
            .insert(tag.to_owned(), items.into_iter().map(Into::into).collect());
        self
    }

    /// Give fluid `tag` (written without `#`) these members, in this order, as a load's
    /// `data/<namespace>/tags/fluid` files would.
    pub fn fluid_tag(
        &mut self,
        tag: &str,
        fluids: impl IntoIterator<Item = impl Into<String>>,
    ) -> &mut Self {
        let members: Arc<[String]> = fluids
            .into_iter()
            .map(Into::into)
            .collect::<Vec<_>>()
            .into();
        match self.fluid_tags.iter_mut().find(|(name, _)| name == tag) {
            Some(entry) => entry.1 = members,
            None => self.fluid_tags.push((tag.to_owned(), members)),
        }
        self
    }

    /// Carry the recipe file `json` of recipe type `kind` with id `id`, as
    /// `data/<namespace>/recipe/<path>.json` would. The file is read once, here, so malformed
    /// JSON panics at the test's setup rather than on the read under test.
    pub fn recipe(&mut self, kind: &str, id: &str, json: &str) -> &mut Self {
        let value: Value = serde_json::from_str(json)
            .unwrap_or_else(|error| panic!("fake recipe {id} is not JSON: {error}"));
        self.files
            .entry(kind.to_owned())
            .or_default()
            .push((id.to_owned(), Arc::new(value)));
        self
    }

    /// The recipe files of `kind`, in the order [`Self::recipe`] was called.
    pub(crate) fn of_type(&self, kind: &str) -> Arc<[Recipe]> {
        self.files.get(kind).map_or_else(
            || Arc::from([]),
            |files| {
                files
                    .iter()
                    .map(|(id, json)| Recipe::new(id.clone(), kind, json.clone()))
                    .collect::<Vec<_>>()
                    .into()
            },
        )
    }

    /// An ingredient one of the fake's recipe files names, read through the walk the game's
    /// recipe load reads it with.
    ///
    /// A bare id is `minecraft:`'s, as vanilla reads it; a `#tag` is answered by
    /// [`Self::item_tag`]'s members; an item the fake's table does not hold is left out. `None`
    /// for a missing tag, an invalid ingredient or no known item, an empty ingredient for an
    /// existing empty tag. Invalid JSON is refused with
    /// [`RecipeJsonError::InvalidJson`], like the host's own read.
    pub(crate) fn ingredient(
        &self,
        json: &str,
    ) -> Result<Option<crate::Ingredient>, RecipeJsonError> {
        let value: Value = serde_json::from_str(json).map_err(|_| RecipeJsonError::InvalidJson)?;
        // A bare id is `minecraft:`'s, as vanilla reads it, here and in a tag's members.
        let qualify = |id: &str| match id.contains(':') {
            true => id.to_owned(),
            false => format!("minecraft:{id}"),
        };
        let walked =
            WalkedIngredient::<()>::walk(&value, &self.item_tags, &|_| None, &|_, _| None, &|_| {
                None
            });
        let Some(walked) = walked else {
            return Ok(None);
        };
        let mut known: Vec<String> = walked
            .order
            .into_iter()
            .map(|id| qualify(&id))
            .filter(|id| crate::content::registry_keys::item_key(id).is_some())
            .collect();
        crate::__private::ingredient_parser::dedup_keep_order(&mut known);
        Ok((walked.set.is_empty() || !known.is_empty()).then(|| crate::Ingredient::of(known)))
    }

    pub(super) fn fluid_ingredient(
        &self,
        json: &str,
    ) -> Result<Option<crate::SizedFluidIngredient>, RecipeJsonError> {
        crate::SizedFluidIngredient::parse_runtime_json(
            json,
            &|tag| {
                self.fluid_tags
                    .iter()
                    .find(|(name, _)| name == tag)
                    .map(|(_, members)| members.to_vec())
            },
            &|id| self.fluid_key(id),
        )
    }
}

impl DataLoadContext for FakeRecipes {
    fn origin(&self) -> DataLoadOrigin {
        DataLoadOrigin::ServerDataLoad
    }

    /// The fake carries no registry listing, as a load without that registry has none; the tags
    /// a test needs are [`Self::item_tag`]'s and [`Self::fluid_tag`]'s.
    fn registry(&self, _: &str) -> Option<&[String]> {
        None
    }

    fn fluid_key(&self, id: &str) -> Option<crate::FluidKey> {
        crate::content::registry_keys::fluid_key(id)
    }

    fn fluid_tags(&self) -> Option<&[(String, Arc<[String]>)]> {
        Some(&self.fluid_tags)
    }

    fn setting(&self, _: &str, _: &str) -> Option<&str> {
        None
    }

    fn mods(&self) -> &LoadedMods {
        &self.mods
    }
}
