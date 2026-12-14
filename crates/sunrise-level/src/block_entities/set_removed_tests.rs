use super::*;
use mod_api::{BlockEntityPart, BlockPart, Hooks, LevelRandomHost, Registrar, SetRemovedEvent};

const PRESS: &str = "set_removed_unit:press";
const SILENT: &str = "set_removed_unit:silent";

#[derive(Clone, Default)]
struct PressPart;

#[mod_api::sunrise_part]
impl BlockPart for PressPart {}

#[mod_api::sunrise_part]
impl BlockEntityPart for PressPart {
    fn set_removed(&self, _: &mut dyn LevelRandomHost, _: &mut SetRemovedEvent) {}
}

struct FixtureMod;

#[mod_api::__subscriptions]
impl Hooks for FixtureMod {
    fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        let press = r.block_entity_type("press").blocks(&[]).build();
        let _silent = r.block_entity_type("silent").blocks(&[]).build();
        r.block_entity_part(&press, PressPart).unwrap();
    }
}

fn mod_entity(id: &str) -> BlockEntity {
    BlockEntity::Mod(Box::new(crate::containers::ModBlockEntity::new(
        id.into(),
        Default::default(),
    )))
}

fn drain_all(entities: &mut BlockEntities) -> Vec<RetiredModBlockEntity> {
    let mut out = Vec::new();
    while let Some(retired) = entities.next_retired_mod() {
        out.push(retired);
    }
    out
}

fn with_fixture(test: impl FnOnce(mod_api::BlockEntityTypeKey, mod_api::BlockEntityTypeKey)) {
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
        "set_removed_unit",
        Box::new(FixtureMod),
    )]
    .into();
    mod_platform::testing::with_mods(mods.clone(), || {
        mod_platform::__private::part_tests::install_parts_fixture(&mods).unwrap();
        mod_api::__private::resolve_block_entity_types([PRESS, SILENT], |id| Some(id.to_owned()))
            .unwrap();
        let press = mod_api::__private::block_entity_type_key(PRESS).unwrap();
        let silent = mod_api::__private::block_entity_type_key(SILENT).unwrap();
        assert!(mod_api::__private::block_entity_key_listens(
            mod_api::HookId::SetRemoved,
            press
        ));
        assert!(!mod_api::__private::block_entity_key_listens(
            mod_api::HookId::SetRemoved,
            silent
        ));
        test(press, silent);
    });
}

fn filtered_entities() -> BlockEntities {
    let mut entities = BlockEntities::default();
    entities.set_removed_filter(Some(|kind| {
        mod_api::__private::block_entity_key_listens(mod_api::HookId::SetRemoved, kind)
    }));
    entities
}

#[test]
fn live_removal_and_displacement_capture_only_subscribed_types_and_skip_unloads() {
    with_fixture(|press, _silent| {
        let mut entities = filtered_entities();

        // Live remove captures the departing generation once.
        let p1 = (1, 64, 1);
        entities.insert(p1, mod_entity(PRESS));
        let g1 = entities.generation(&p1).unwrap();
        entities.remove(&p1);
        assert_eq!(
            drain_all(&mut entities),
            [RetiredModBlockEntity {
                pos: p1,
                kind: press,
                generation: g1,
            }]
        );

        // Same-type insert keeps identity and stays silent; replace displaces and retires.
        entities.insert(p1, mod_entity(PRESS));
        let g2 = entities.generation(&p1).unwrap();
        entities.insert(p1, mod_entity(PRESS));
        assert!(!entities.has_retired_mods());
        entities.replace(p1, mod_entity(PRESS));
        let g3 = entities.generation(&p1).unwrap();
        assert_ne!(g2, g3);
        assert_eq!(
            drain_all(&mut entities),
            [RetiredModBlockEntity {
                pos: p1,
                kind: press,
                generation: g2,
            }]
        );

        // Different-type insert retires the displaced press; removing an unsubscribed type is silent.
        entities.insert(p1, mod_entity(SILENT));
        assert_eq!(
            drain_all(&mut entities),
            [RetiredModBlockEntity {
                pos: p1,
                kind: press,
                generation: g3,
            }]
        );
        entities.remove(&p1);
        assert!(!entities.has_retired_mods());

        // Vanilla block entities are silent.
        entities.insert(p1, BlockEntity::Chest(vec![]));
        entities.remove(&p1);
        assert!(!entities.has_retired_mods());

        // Removing a taken-out mod block entity still captures its departing generation.
        entities.insert(p1, mod_entity(PRESS));
        let g_taken = entities.generation(&p1).unwrap();
        let (_lease, _taken) = entities.take(&p1).unwrap();
        assert!(!entities.has_retired_mods());
        entities.remove(&p1);
        assert_eq!(
            drain_all(&mut entities),
            [RetiredModBlockEntity {
                pos: p1,
                kind: press,
                generation: g_taken,
            }]
        );

        // Chunk unload (resident and taken-out), retain, and clear never queue set_removed.
        let p2 = (2, 64, 2);
        let p3 = (3, 64, 3);
        entities.insert(p1, mod_entity(PRESS));
        entities.insert(p2, mod_entity(PRESS));
        let (_lease2, _taken2) = entities.take(&p2).unwrap();
        entities.unload_column((0, 0));
        assert!(!entities.has_retired_mods());

        entities.insert(p3, mod_entity(PRESS));
        entities.unload(|pos| *pos == p3);
        assert!(!entities.has_retired_mods());

        entities.insert(p3, mod_entity(PRESS));
        entities.retain(|_, _| false);
        assert!(!entities.has_retired_mods());

        entities.insert(p3, mod_entity(PRESS));
        entities.clear();
        assert!(!entities.has_retired_mods());
    });
}

#[test]
fn expired_lease_retires_once_but_a_returned_or_unloaded_lease_stays_silent() {
    with_fixture(|press, _| {
        let mut entities = filtered_entities();
        entities.set_states(vec![Ticking::Yes]);
        let pos = (1, 64, 1);
        entities.insert(pos, mod_entity(PRESS));
        let generation = entities.generation(&pos).unwrap();
        let (lease, row) = entities.take(&pos).unwrap();
        assert!(entities.put(lease, row));
        entities.tickers(|_| 0);
        assert!(!entities.has_retired_mods());

        let (lease, row) = entities.take(&pos).unwrap();
        entities.tickers(|_| 0);
        assert!(!entities.put(lease, row));
        entities.tickers(|_| 0);
        assert_eq!(
            drain_all(&mut entities),
            [RetiredModBlockEntity {
                pos,
                kind: press,
                generation
            }]
        );

        entities.insert(pos, mod_entity(PRESS));
        let (lease, row) = entities.take(&pos).unwrap();
        entities.unload(|p| *p == pos);
        entities.tickers(|_| 0);
        assert!(!entities.put(lease, row));
        assert!(!entities.has_retired_mods());
    });
}

#[test]
fn transaction_frames_defer_deduplicate_cancel_on_restore_and_discard_on_abort() {
    with_fixture(|press, _silent| {
        let mut entities = filtered_entities();
        let a = (1, 64, 1);
        let b = (2, 64, 2);
        let c = (3, 64, 3);

        entities.insert(a, mod_entity(PRESS));
        entities.insert(b, mod_entity(PRESS));
        let ga = entities.generation(&a).unwrap();
        let gb = entities.generation(&b).unwrap();

        // Outer frame removes A; nested frame removes B and aborts; outer commits only A.
        entities.push_retirement_frame();
        entities.remove(&a);
        assert!(!entities.has_retired_mods());

        entities.push_retirement_frame();
        let removed_b = entities.remove(&b).unwrap();
        entities.insert(c, mod_entity(PRESS));
        assert!(!entities.has_retired_mods());

        // Abort inner: remove tentative C silently, restore B, and drop inner frame.
        entities.remove_without_retirement(&c);
        entities.insert(b, removed_b);
        entities.restore_generation(b, gb);
        entities.close_retirement_frame(false);
        assert!(!entities.has_retired_mods());

        // Commit outer: only A is promoted.
        entities.close_retirement_frame(true);
        assert_eq!(
            drain_all(&mut entities),
            [RetiredModBlockEntity {
                pos: a,
                kind: press,
                generation: ga,
            }]
        );

        // Nested commit inside outer abort stays completely silent.
        entities.push_retirement_frame();
        entities.push_retirement_frame();
        let removed_b2 = entities.remove(&b).unwrap();
        entities.close_retirement_frame(true);
        assert!(!entities.has_retired_mods());
        entities.insert(b, removed_b2);
        entities.restore_generation(b, gb);
        entities.close_retirement_frame(false);
        assert!(!entities.has_retired_mods());

        // Restoring a retired entity during commit cancels its deferred retirement.
        entities.push_retirement_frame();
        let removed_b3 = entities.remove(&b).unwrap();
        entities.insert(b, removed_b3);
        entities.restore_generation(b, gb);
        entities.reattach_retired(b, gb);
        entities.close_retirement_frame(true);
        assert!(!entities.has_retired_mods());

        // Commit replay temporarily restores B, then removes it again after C.
        entities.insert(c, mod_entity(PRESS));
        let gc = entities.generation(&c).unwrap();
        entities.push_retirement_frame();
        let row = entities.remove(&b).unwrap();
        entities.remove(&c);
        entities.insert(b, row);
        entities.restore_generation(b, gb);
        entities.push_retirement_frame();
        entities.remove(&b);
        entities.close_retirement_frame(true);
        assert!(!entities.has_retired_mods());
        entities.close_retirement_frame(true);
        assert_eq!(
            drain_all(&mut entities),
            [
                RetiredModBlockEntity {
                    pos: c,
                    kind: press,
                    generation: gc
                },
                RetiredModBlockEntity {
                    pos: b,
                    kind: press,
                    generation: gb
                },
            ]
        );
    });
}
