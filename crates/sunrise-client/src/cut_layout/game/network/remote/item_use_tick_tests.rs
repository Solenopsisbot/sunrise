#![cfg(feature = "client")]
use mod_api::{Flow, Hooks, HostSide, LivingEntityUseItemTickEvent, ModEntry, Mods};
use std::sync::{Arc, Mutex};
use sunrise_items::items::ItemStack;

struct Effects(Arc<Mutex<Vec<i32>>>);
#[mod_api::sunrise_part]
impl mod_api::ItemPart for Effects {
    fn on_use_tick(&self, _: HostSide, event: &mut mod_api::OnUseTickEvent<'_>) {
        self.0.lock().unwrap().push(event.remaining);
    }
}

struct Tick {
    pub answer: Arc<Mutex<Option<(bool, i32)>>>,
    heard: Arc<Mutex<Vec<i32>>>,
    effects: Arc<Mutex<Vec<i32>>>,
}
#[mod_api::__subscriptions]
impl Hooks for Tick {
    fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        let apple = r.item_key("minecraft:apple");
        r.item_part(apple, Effects(self.effects.clone()));
    }
    fn living_entity_use_item_tick(
        &self,
        _: HostSide,
        event: &mut LivingEntityUseItemTickEvent<'_>,
    ) -> Flow {
        self.heard.lock().unwrap().push(event.duration);
        if let Some((cancel, remaining)) = self.answer.lock().unwrap().take() {
            event.duration = remaining;
            if cancel {
                return Flow::Cancel;
            }
        }
        Flow::Continue
    }
}

#[test]
#[ignore = "daily"]
fn client_tick_cancellation_skips_one_tick_and_countdown_continues() {
    let answer = Arc::new(Mutex::new(None));
    let heard = Arc::new(Mutex::new(Vec::new()));
    let effects = Arc::new(Mutex::new(Vec::new()));
    let mods: Mods = vec![ModEntry::new(
        "client_tick",
        Box::new(Tick {
            answer: answer.clone(),
            heard: heard.clone(),
            effects: effects.clone(),
        }),
    )]
    .into();
    sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
    mod_platform::testing::with_mods(mods, || {
        crate::game::server_side::native_entity_refs::tests::with_client_game(|game| {
            game.with_here(|game, lp| {
                for (cancel, replacement, after_first, after_second) in [
                    (true, 5, -2, -3),
                    (false, 0, -1, -2),
                    (false, 1, 0, -1),
                    (false, -7, -8, -9),
                ] {
                    heard.lock().unwrap().clear();
                    effects.lock().unwrap().clear();
                    *answer.lock().unwrap() = Some((cancel, replacement));
                    lp.common.pl.inventory[lp.common.pl.selected] =
                        Some(ItemStack::new("minecraft:apple", 2));
                    lp.common.pl.using = Some((lp.common.pl.selected, 0));
                    lp.common.pl.use_duration = 32;
                    lp.common.pl.use_start =
                        sunrise_gameplay_common::game::item_use_common::UseStart::of(
                            lp.common.pl.inventory[lp.common.pl.selected]
                                .clone()
                                .unwrap(),
                        );
                    game.set_mapping_held("key.use", true);
                    game.remote_tick_using(lp);
                    assert_eq!(lp.common.pl.using, Some((lp.common.pl.selected, 1)));
                    assert_eq!(
                        crate::game::item_use_common::ticks_left(lp.common.pl.use_duration, 1),
                        after_first
                    );
                    game.remote_tick_using(lp);
                    assert_eq!(lp.common.pl.using, Some((lp.common.pl.selected, 2)));
                    assert_eq!(
                        crate::game::item_use_common::ticks_left(lp.common.pl.use_duration, 2),
                        after_second
                    );
                    assert_eq!(*heard.lock().unwrap(), [32, after_first]);
                    let expected_effects = if cancel {
                        vec![]
                    } else if replacement == 1 {
                        vec![1]
                    } else {
                        vec![]
                    };
                    assert_eq!(*effects.lock().unwrap(), expected_effects);
                    // No client-side completion or consumption.
                    assert_eq!(
                        lp.common.pl.inventory[lp.common.pl.selected]
                            .as_ref()
                            .unwrap()
                            .count,
                        2
                    );
                }
            })
        });
    });
}

#[test]
#[ignore = "daily"]
fn zero_duration_item_ticks_on_use_tick_on_both_sides_and_ender_eye_stays_in_use() {
    use sunrise_gameplay::game::native_entity_refs::tests::{run_fresh_cases, with_game_at};
    use sunrise_gameplay_common::game::held_items::HeldItemsGameExt1 as _;

    if run_fresh_cases(
        "cut_layout::game::remote::item_use_tick_tests::zero_duration_item_ticks_on_use_tick_on_both_sides_and_ender_eye_stays_in_use",
        "SUNRISE_ZERO_DURATION_USE_TICK_CHILD",
        &["valid"],
    ) {
        return;
    }

    const ZERO_ITEM: &str = "zero_use_tick:tool";

    #[derive(Clone)]
    struct ZeroUseMod {
        answer: Arc<Mutex<Option<(bool, i32)>>>,
        effects: Arc<Mutex<Vec<i32>>>,
    }

    #[mod_api::sunrise_part]
    impl mod_api::ItemPart for ZeroUseMod {
        fn use_duration(&self, _: &dyn mod_api::Host, event: &mut mod_api::UseDurationEvent<'_>) {
            event.duration = 0;
        }

        fn on_use_tick(&self, _: HostSide, event: &mut mod_api::OnUseTickEvent<'_>) {
            self.effects.lock().unwrap().push(event.remaining);
        }
    }

    #[mod_api::__subscriptions]
    impl Hooks for ZeroUseMod {
        fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
            let key = r.item_key(ZERO_ITEM);
            r.item_part(key, self.clone());
        }

        fn items(&self, _: &mod_api::RegistrationContext, event: &mut mod_api::ItemsEvent<'_>) {
            event
                .register(mod_api::Item::new(ZERO_ITEM, "minecraft:stick"))
                .unwrap();
        }

        fn living_entity_use_item_tick(
            &self,
            _: HostSide,
            event: &mut LivingEntityUseItemTickEvent<'_>,
        ) -> Flow {
            if let Some((cancel, remaining)) = self.answer.lock().unwrap().take() {
                event.duration = remaining;
                if cancel {
                    return Flow::Cancel;
                }
            }
            Flow::Continue
        }
    }

    let answer = Arc::new(Mutex::new(None));
    let effects = Arc::new(Mutex::new(Vec::new()));
    let plugin = ZeroUseMod {
        answer: answer.clone(),
        effects: effects.clone(),
    };
    let mods: Mods = vec![ModEntry::new("zero_use_tick", Box::new(plugin))].into();
    mod_platform::testing::with_mods(mods.clone(), || {
        sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
        mod_api::__private::mark_game_thread();
        let base = crate::prepared_test_root::prepared_root(&[]);
        let root = sunrise_gameplay_common::game::mods::content_root(&base, &Default::default())
            .unwrap()
            .prepared()
            .to_owned();

        // 1. Client side: a content item whose use_duration is 0 ticks on_use_tick with
        //    0, -1, -2... when no event overrode the countdown; an event canceling or
        //    setting remaining to 0 still skips on_use_tick.
        super::interaction_event_tests::with_interaction_client_game_at(
            root.clone(),
            |game, lp| {
                let slot = lp.common.pl.selected;
                let stack = ItemStack::new(ZERO_ITEM, 1);
                lp.common.pl.inventory[slot] = Some(stack.clone());
                assert_eq!(game.use_duration(lp, &stack), 0);
                lp.common.pl.using = Some((slot, 0));
                lp.common.pl.use_duration = 0;
                lp.common.pl.use_start =
                    sunrise_gameplay_common::game::item_use_common::UseStart::of(stack.clone());

                for _ in 0..3 {
                    game.remote_tick_using(lp);
                }
                assert_eq!(lp.common.pl.using, Some((slot, 3)));
                assert_eq!(*effects.lock().unwrap(), [0, -1, -2]);

                // Canceling skips on_use_tick.
                *answer.lock().unwrap() = Some((true, 0));
                game.remote_tick_using(lp);
                assert_eq!(*effects.lock().unwrap(), [0, -1, -2]);

                // Event setting remaining to 0 on a positive duration also skips on_use_tick.
                effects.lock().unwrap().clear();
                lp.common.pl.using = Some((slot, 0));
                lp.common.pl.use_duration = 5;
                lp.common.pl.use_start =
                    sunrise_gameplay_common::game::item_use_common::UseStart::of(stack);
                *answer.lock().unwrap() = Some((false, 0));
                game.remote_tick_using(lp);
                assert!(effects.lock().unwrap().is_empty());
            },
        );

        // 2. Server side: the zero-duration content item ticks 0, -1, -2... without
        //    completing; canceling skips on_use_tick and completes; an eye of ender
        //    stays in use until released.
        effects.lock().unwrap().clear();
        with_game_at(root, |game| {
            game.with_turn(|game, lp| {
                let slot = lp.common.pl.selected;
                let stack = ItemStack::new(ZERO_ITEM, 1);
                lp.common.pl.inventory[slot] = Some(stack.clone());
                assert_eq!(game.use_duration(lp, &stack), 0);
                game.server_set_acting_use(lp, true);
                assert!(game.start_using_item(lp));
                assert_eq!(lp.common.pl.using, Some((slot, 0)));
                assert_eq!(lp.common.pl.use_duration, 0);

                for _ in 0..3 {
                    game.tick_using_server(lp);
                }
                assert_eq!(lp.common.pl.using, Some((slot, 3)));
                assert_eq!(*effects.lock().unwrap(), [0, -1, -2]);

                // Canceling skips on_use_tick and completes the use on the server.
                *answer.lock().unwrap() = Some((true, 0));
                game.tick_using_server(lp);
                assert_eq!(*effects.lock().unwrap(), [0, -1, -2]);
                assert_eq!(lp.common.pl.using, None);

                // Event setting remaining to 0 on a positive duration skips on_use_tick and completes.
                effects.lock().unwrap().clear();
                lp.common.pl.using = Some((slot, 0));
                lp.common.pl.use_duration = 5;
                lp.common.pl.use_start =
                    sunrise_gameplay_common::game::item_use_common::UseStart::of(stack);
                *answer.lock().unwrap() = Some((false, 0));
                game.tick_using_server(lp);
                assert!(effects.lock().unwrap().is_empty());
                assert_eq!(lp.common.pl.using, None);

                // Ender eye (own duration 0) stays in use across ticks until released.
                let eye = ItemStack::new("minecraft:ender_eye", 1);
                lp.common.pl.inventory[slot] = Some(eye);
                assert!(game.start_using_item(lp));
                assert_eq!(lp.common.pl.use_duration, 0);
                for expected_ticks in 1..=3 {
                    game.tick_using_server(lp);
                    assert_eq!(lp.common.pl.using, Some((slot, expected_ticks)));
                }
                game.server_set_acting_use(lp, false);
                game.tick_using_server(lp);
                assert_eq!(lp.common.pl.using, None);
            });
        });
    });
}
