//! What a registered slot source reads in a command: `ItemCommands.getSlotsFromProvider`.
use crate::game::native_entity_refs::tests::{
    prepare_entity_ticking_neighborhood, run_fresh_cases, with_game_at,
};
use crate::game::server_side::commands_server::clone_writes_tests::run;
use mod_api::{
    Hooks, Identifier, ItemStack, ModEntry, ModSlotSource, ModSlotSourceCodec, Mods, Registrar,
    RegistrationContext, SlotSourceContainer, SlotSourceContext,
};
use std::sync::{Arc, Mutex, PoisonError};
use sunrise_core::position::ChunkPos;
use sunrise_gameplay_common::game::Dim;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;

#[derive(Debug, PartialEq)]
enum Container {
    Entity(String, (f64, f64, f64)),
    Block([i32; 3]),
}
#[derive(Debug, PartialEq)]
struct Seen {
    entity: Option<String>,
    position: Option<(f64, f64, f64)>,
    container: Option<Container>,
}
static SEEN: Mutex<Vec<Seen>> = Mutex::new(Vec::new());

struct Probe;
impl ModSlotSourceCodec for Probe {
    fn decode(&self, _: &serde_json::Value) -> Result<Arc<dyn ModSlotSource>, String> {
        Ok(Arc::new(Probe))
    }
}
impl ModSlotSource for Probe {
    fn resolve(
        &self,
        context: &mut dyn SlotSourceContext,
    ) -> Result<Vec<Option<ItemStack>>, String> {
        let container = context
            .container()
            .map(|container| match container {
                SlotSourceContainer::Entity { kind, position, .. } => {
                    Ok(Container::Entity(kind.to_owned(), position))
                }
                SlotSourceContainer::Block { position, .. } => Ok(Container::Block(position)),
                other => Err(format!("unexpected container {other:?}")),
            })
            .transpose()?;
        SEEN.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Seen {
                entity: context.entity().map(str::to_owned),
                position: context.position(),
                container,
            });
        Ok(vec![None])
    }
}
#[mod_api::__subscriptions]
impl Hooks for Probe {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        r.register_slot_source_type(&Identifier::parse("slotcontext:probe").unwrap(), Probe);
    }
}

#[test]
#[ignore = "daily"]
fn a_registered_source_reads_the_command_source_and_its_target() {
    let path = format!(
        "{}::a_registered_source_reads_the_command_source_and_its_target",
        module_path!().split_once("::").unwrap().1
    );
    if run_fresh_cases(&path, "SUNRISE_SLOT_SOURCE_CONTEXT_CHILD", &["run"]) {
        return;
    }
    let mods: Mods = vec![ModEntry::new("slotcontext", Box::new(Probe))].into();
    mod_platform::__private::install(mods.clone());
    sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
    let base = crate::prepared_test_root::prepared_root(&[]);
    let root =
        sunrise_gameplay_common::game::mods::content_root(&base, &Default::default()).unwrap();
    with_game_at(root.prepared().to_path_buf(), |game| {
        game.with_turn(|game, lp| {
            game.options.dedicated = Some(Vec::new());
            prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
            game.set_allow_commands(true);
            game.load_server_loot();
            game.build_registries();
            game.native_level_opened(lp, Dim::Overworld);
            let executor = "execute as @e[type=minecraft:pig,limit=1] positioned 5.5 70.0 6.5";
            let source = "{type:\"slotcontext:probe\"}";
            for command in [
                "setblock 2 64 4 minecraft:barrel".to_owned(),
                "summon minecraft:pig 8.5 64 8.5 {NoAI:1b}".to_owned(),
                "summon minecraft:cow 10.5 64 10.5 {NoAI:1b}".to_owned(),
                format!("{executor} if slots block 2 64 4 {source}"),
                format!("{executor} if slots entity @e[type=minecraft:cow,limit=1] {source}"),
            ] {
                let (worked, said) = run(game, lp, &command);
                assert!(worked, "{command}: {said:?}");
            }
        });
    });
    let seen = |container| Seen {
        entity: Some("minecraft:pig".to_owned()),
        position: Some((5.5, 70.0, 6.5)),
        container: Some(container),
    };
    assert_eq!(
        *SEEN.lock().unwrap_or_else(PoisonError::into_inner),
        [
            seen(Container::Block([2, 64, 4])),
            seen(Container::Entity(
                "minecraft:cow".to_owned(),
                (10.5, 64.0, 10.5)
            )),
        ]
    );
}
