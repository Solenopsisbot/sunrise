//! The recipes fake: tags and files read the way a data load reads them.
use super::{FakeHost, FakeRecipes};
use crate::{DataLoadContext, FluidKey, SizedFluidIngredient};
use serde_json::json;

fn fluid(id: &str) -> FluidKey {
    crate::content::registry_keys::fluid_key(id)
        .unwrap_or_else(|| panic!("fake fluid {id} is not resolved"))
}

fn host_with_fluids() -> FakeHost {
    let mut host = FakeHost::new();
    host.registries
        .resolve_fluids(["minecraft:water", "test:brine"])
        .unwrap();
    host
}

#[test]
fn a_fluid_ingredient_reads_a_tags_members_from_the_fake_tables() {
    let mut host = host_with_fluids();
    host.recipes.fluid_tag("c:water", ["minecraft:water"]);
    host.recipes
        .fluid_tag("c:brine_and_water", ["test:brine", "minecraft:water"]);

    use crate::prelude::RecipesHost;
    let sized = host
        .recipe_fluid_ingredient(r##"{"ingredient": "#c:brine_and_water", "amount": 250}"##)
        .unwrap()
        .expect("the fake resolves both members");
    assert_eq!(sized.amount, 250);
    assert_eq!(
        sized.ingredient.fluids(),
        [fluid("test:brine"), fluid("minecraft:water")]
    );

    host.recipes
        .fluid_tag("c:empty", std::iter::empty::<&str>());
    let empty = host
        .recipe_fluid_ingredient(r##"{"ingredient":"#c:empty"}"##)
        .unwrap()
        .unwrap();
    assert!(empty.ingredient.fluids().is_empty());

    // A tag no file gave the fake is a missing tag, as at load: the file is refused.
    assert!(
        SizedFluidIngredient::from_json(
            &json!({"ingredient": "#c:lava", "amount": 1}),
            &host.recipes
        )
        .is_none()
    );
    // And the fake is a load: a bare fluid name is `minecraft:`'s, an amount defaults to a bucket.
    let bare =
        SizedFluidIngredient::from_json(&json!({"ingredient": "water"}), &host.recipes).unwrap();
    assert_eq!(bare.amount, 1000);
    assert_eq!(bare.ingredient.fluids(), [fluid("minecraft:water")]);
}

#[test]
fn the_load_context_borrows_the_fake_tags_in_source_order() {
    let mut recipes = FakeRecipes::default();
    recipes.fluid_tag("c:water", ["minecraft:water"]);
    recipes.fluid_tag("c:brine_and_water", ["test:brine", "minecraft:water"]);
    assert_eq!(
        recipes
            .fluid_tags()
            .unwrap()
            .iter()
            .map(|(tag, _)| tag.as_str())
            .collect::<Vec<_>>(),
        ["c:water", "c:brine_and_water"]
    );
    // A second call replaces a tag's members rather than adding a second tag of that name.
    recipes.fluid_tag("c:water", ["test:brine"]);
    assert_eq!(
        recipes
            .fluid_tags()
            .unwrap()
            .iter()
            .map(|(tag, members)| (tag.as_str(), members.len()))
            .collect::<Vec<_>>(),
        [("c:water", 1), ("c:brine_and_water", 2)]
    );
    assert!(recipes.registry("minecraft:fluid").is_none());
}

#[test]
fn an_ingredient_and_a_recipe_file_answer_from_the_fake_tables() {
    use crate::prelude::RecipesHost;

    let mut host = FakeHost::new();
    host.registries
        .resolve_items([
            crate::Identifier::parse("test:osmium").unwrap(),
            crate::Identifier::parse("test:tin").unwrap(),
            crate::Identifier::parse("minecraft:stone").unwrap(),
        ])
        .unwrap();
    host.recipes
        .item_tag("c:ores", ["test:osmium", "test:tin", "test:unresolved"]);
    host.recipes.recipe(
        "test:crushing",
        "test:osmium_dust",
        r##"{"type":"test:crushing","ingredient":"#c:ores","result":{"id":"test:osmium_dust"}}"##,
    );

    // A tag's unknown member is left out, as the game leaves out an item it does not know, and a
    // tag member is `minecraft:`'s when it names no namespace.
    let ingredient = host
        .recipe_ingredient(r##"["#c:ores","stone","minecraft:stone"]"##)
        .unwrap()
        .expect("the ingredient names known items");
    assert_eq!(
        ingredient.order,
        ["test:osmium", "test:tin", "minecraft:stone"]
    );

    // A file the test carried is handed back with its JSON; a type with no file is empty.
    let recipes = host.recipes_of_type("test:crushing");
    assert_eq!(recipes.len(), 1);
    assert_eq!(
        (recipes[0].id.as_str(), recipes[0].kind.as_str()),
        ("test:osmium_dust", "test:crushing")
    );
    assert_eq!(recipes[0].json["result"]["id"], "test:osmium_dust");
    assert!(host.recipes_of_type("test:washing").is_empty());
    assert!(host.known_recipes().is_empty());

    assert!(matches!(
        host.recipe_ingredient("{"),
        Err(crate::RecipeJsonError::InvalidJson)
    ));
}

#[test]
fn a_capability_listener_registration_answers_none_on_the_fake() {
    // The call `BlockCapabilityCache::refresh` makes on a mod's behalf: the listener is not a
    // mod-facing handle method, so this is the route the API takes to it.
    let mut host = FakeHost::new();
    let at = crate::BlockSide {
        level: host.level.level(),
        pos: [0, 64, 0],
        side: None,
    };
    let server: &mut dyn crate::ServerHost = &mut host;
    let listener = crate::backend_mut_of(server)
        .and_then(|backend| backend.level_register_capability_listener(at));
    assert!(listener.is_none());
}
