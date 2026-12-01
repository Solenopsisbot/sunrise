//! `set_removed` through a real game (#6257): a mod block entity that a block write replaces (with
//! and without the flag that suppresses `preRemoveSideEffects`) and one an explicit handle removal
//! takes out, each told once with the departing instance's handle, and a rolled-back transaction
//! telling nothing.
use mod_api::{
    BlockEntityPart, BlockEntityRef, BlockPart, Hooks, HostTransaction, LevelRandomHost,
    PreRemoveSideEffectsEvent, Registrar, SetRemovedEvent, prelude::BlockEntitiesHost,
};
use std::sync::{Arc, Mutex};
use sunrise_gameplay_common::game::{
    GameGameExt1, native_entity_refs_common::NativeEntityRefsCommonGameExt1,
};
use sunrise_level::{
    chunk::Chunk,
    containers::{BlockEntity, ModBlockEntity},
};
use sunrise_world::{level::flags, registry::BlockStateId};

/// Where the fixture's press stands.
const AT: (i32, i32, i32) = (1, 64, 2);
/// The type the mod declares for its press.
const KIND: &str = "set_removed:press";
/// One notice: the position, the departing handle and the type.
type Heard = ([i32; 3], BlockEntityRef, mod_api::BlockEntityTypeKey);

#[derive(Clone, Default)]
struct Press {
    removed: Arc<Mutex<Vec<Heard>>>,
    removed_side_effects: Arc<Mutex<Vec<[i32; 3]>>>,
}

#[mod_api::sunrise_part]
impl BlockPart for Press {}

#[mod_api::sunrise_part]
impl BlockEntityPart for Press {
    fn set_removed(&self, _: &mut dyn LevelRandomHost, event: &mut SetRemovedEvent) {
        self.removed.lock().unwrap().push((
            [event.pos.x, event.pos.y, event.pos.z],
            event.block_entity,
            event.kind,
        ));
    }

    fn pre_remove_side_effects(
        &self,
        _: &mut dyn LevelRandomHost,
        event: &mut PreRemoveSideEffectsEvent<'_>,
    ) {
        self.removed_side_effects
            .lock()
            .unwrap()
            .push([event.pos.x, event.pos.y, event.pos.z]);
    }
}

struct Mod {
    press: Press,
}

#[mod_api::__subscriptions]
impl Hooks for Mod {
    fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        let kind = r.block_entity_type("press").blocks(&[]).build();
        r.block_entity_part(&kind, self.press.clone()).unwrap();
    }
}

/// Run `test` with the press part installed, in its own process: the parts tables are
/// process-wide, and another test may already have installed its own.
fn with_press(name: &str, test: impl FnOnce(&mut sunrise_gameplay::game::ServerGame<'_>, &Press)) {
    if sunrise_gameplay::game::native_entity_refs::tests::run_fresh_cases(
        name,
        "SUNRISE_SET_REMOVED_GAME_CHILD",
        &["valid"],
    ) {
        return;
    }
    let press = Press::default();
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
        "set_removed",
        Box::new(Mod {
            press: press.clone(),
        }),
    )]
    .into();
    mod_platform::testing::with_mods(mods, || {
        sunrise_gameplay::game::native_entity_refs::tests::with_game(|game| {
            game.options.dedicated = Some(Vec::new());
            game.world
                .chunks
                .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            test(game, &press);
        });
    });
}

fn default_state(game: &sunrise_gameplay::game::ServerGame<'_>, name: &str) -> BlockStateId {
    game.pack.assets.registry.default_state(name).unwrap()
}

/// A press of the mod's type at `address`, standing on `block`, and its handle.
fn place_press(
    game: &mut sunrise_gameplay::game::ServerGame<'_>,
    block: &str,
    address: (i32, i32, i32),
) -> BlockEntityRef {
    let state = default_state(game, block);
    game.world
        .set(address.0, address.1, address.2, state)
        .unwrap();
    game.world.block_entities.insert(
        address,
        BlockEntity::Mod(Box::new(ModBlockEntity::new(
            KIND.into(),
            Default::default(),
        ))),
    );
    let level = game.level(game.dim.id()).unwrap();
    BlockEntitiesHost::block_entity(game, level, vec3(address)).unwrap()
}

/// Replace the block at `address` with `block`, under `flags`.
fn replace_block(
    game: &mut sunrise_gameplay::game::ServerGame<'_>,
    address: (i32, i32, i32),
    block: &str,
    flags: i32,
) {
    use sunrise_core::position::BlockPos;
    let to = default_state(game, block);
    let at = BlockPos::new(address.0, address.1, address.2);
    assert!(
        game.with_level(|b, level, ticks| b.set_block(level, ticks, at, to, flags)),
        "the write changes the block at {address:?}"
    );
}

fn kind() -> mod_api::BlockEntityTypeKey {
    mod_api::__private::block_entity_type_key(KIND).expect("the mod declares its type")
}

fn vec3(address: (i32, i32, i32)) -> [i32; 3] {
    [address.0, address.1, address.2]
}

#[test]
#[ignore = "daily"]
fn a_replaced_instance_is_told_once_with_or_without_the_side_effect_flag() {
    const NAME: &str = "cut_layout::game::native_hooks::set_removed_tests::a_replaced_instance_is_told_once_with_or_without_the_side_effect_flag";
    with_press(NAME, |game, press| {
        let handle = place_press(game, "minecraft:stone", AT);
        // Flag 256 suppresses `preRemoveSideEffects`, and still ends the instance.
        replace_block(
            game,
            AT,
            "minecraft:air",
            flags::UPDATE_CLIENTS | flags::UPDATE_SKIP_BLOCK_ENTITY_SIDEEFFECTS,
        );
        assert_eq!(
            *press.removed.lock().unwrap(),
            [(vec3(AT), handle, kind())],
            "the departing instance's own handle, once"
        );
        assert!(
            press.removed_side_effects.lock().unwrap().is_empty(),
            "flag 256 suppresses pre_remove_side_effects, not set_removed"
        );

        // An ordinary replacement runs the side effects and the same notice.
        let replacement = place_press(game, "minecraft:stone", AT);
        assert_ne!(replacement, handle, "a new instance, a new handle");
        replace_block(game, AT, "minecraft:air", flags::UPDATE_ALL);
        assert_eq!(
            *press.removed.lock().unwrap(),
            [(vec3(AT), handle, kind()), (vec3(AT), replacement, kind())]
        );
        assert_eq!(*press.removed_side_effects.lock().unwrap(), [vec3(AT)]);
    });
}

#[test]
#[ignore = "daily"]
fn an_explicit_removal_is_told_once_and_a_rolled_back_one_not_at_all() {
    const NAME: &str = "cut_layout::game::native_hooks::set_removed_tests::an_explicit_removal_is_told_once_and_a_rolled_back_one_not_at_all";
    with_press(NAME, |game, press| {
        let handle = place_press(game, "minecraft:stone", AT);
        assert_eq!(handle.remove(game), Ok(()));
        assert_eq!(
            *press.removed.lock().unwrap(),
            [(vec3(AT), handle, kind())],
            "an explicit removal leaves the block alone"
        );
        assert_eq!(
            game.world.block(AT.0, AT.1, AT.2),
            default_state(game, "minecraft:stone")
        );
        // Removing it again is stale, and tells nothing a second time.
        assert_eq!(handle.remove(game), Err(mod_api::BlockEntityError::Stale));
        assert_eq!(press.removed.lock().unwrap().len(), 1);

        // A removal inside a transaction is told at the root commit, never on abort.
        let transaction = place_press(game, "minecraft:stone", AT);
        let level = game.level(game.dim.id()).unwrap();
        let aborted: Result<(), mod_api::TransactionError<()>> =
            (game as &mut dyn mod_api::ServerHost).transaction(|host, _| {
                assert_eq!(transaction.remove(host), Ok(()));
                assert_eq!(host.block_entity(level, vec3(AT)), None);
                Err(())
            });
        assert_eq!(aborted, Err(mod_api::TransactionError::Aborted(())));
        assert_eq!(
            press.removed.lock().unwrap().len(),
            1,
            "an abort tells no removal"
        );
        assert_eq!(
            BlockEntitiesHost::block_entity(game, level, vec3(AT)),
            Some(transaction),
            "and the instance is back under the same handle"
        );

        let committed: Result<(), mod_api::TransactionError<()>> =
            (game as &mut dyn mod_api::ServerHost).transaction(|host, _| {
                assert_eq!(transaction.remove(host), Ok(()));
                Ok(())
            });
        assert_eq!(committed, Ok(()));
        assert_eq!(
            *press.removed.lock().unwrap(),
            [(vec3(AT), handle, kind()), (vec3(AT), transaction, kind())]
        );
    });
}
