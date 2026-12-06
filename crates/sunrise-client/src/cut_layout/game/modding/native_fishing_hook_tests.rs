//! Tests `ServerHost::spawn_fishing_hook`, `PlayerRef::fishing_hook`, `FishingHookRef::retrieve`, and fishing hook lifecycle contracts (#7324).
#![cfg(test)]
use mod_api::{
    EntityConstructingEvent, EntityEnteringSectionEvent, EntityJoinLevelEvent,
    EntityLeaveLevelEvent, EntityRef, EntityResidency, FishingHookRef, FishingMediumEvent, Flow,
    Hooks, HostSide, HostTransaction, ItemFishedEvent, ModEntry, PlayerRef, ServerHost, WorldEpoch,
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use sunrise_command::args::GameMode;
use sunrise_core::geometry::Vec3;
use sunrise_gameplay::game::native_entity_refs::tests::{bind_local_player, with_game_at};
use sunrise_gameplay_common::game::api_values::test_snapshot;
use sunrise_gameplay_common::game::entity_sections::{
    EntitySections, Scope, SectionWriter, tell_live,
};
use sunrise_gameplay_common::game::native_server::NativeServerGameExt1 as _;
use sunrise_items::items::ItemStack;
use sunrise_level::chunk::Chunk;
use sunrise_mod_runtime::attachments::Holder;
use sunrise_sim::motion::PlayerMotion;

fn api_rod() -> mod_api::ItemStack {
    test_snapshot(&ItemStack::new("minecraft:fishing_rod", 1))
}

fn with_fishing_game(test: impl FnOnce(&mut sunrise_gameplay::game::ServerGame<'_>)) {
    with_game_at(crate::prepared_test_root::prepared_root(&[]), test);
}

fn setup_caster(game: &mut sunrise_gameplay::game::ServerGame<'_>) -> PlayerRef {
    game.player = Some(PlayerMotion::new(game.motion, Vec3::new(0.5, 64.0, 0.5)));
    game.common.inventory[game.common.selected] = Some(ItemStack::new("minecraft:fishing_rod", 1));
    game.common.offhand = None;
    game.common.mode = GameMode::Survival;
    bind_local_player(game, 12, 0x1234);
    game.player(0x1234).expect("the acting player")
}

fn load_loot(game: &mut sunrise_gameplay::game::ServerGame<'_>) {
    game.level.seed = 12345;
    *game.world.random = sunrise_core::random::LegacyRandom::new(12345);
    let loot = sunrise_world::loot::LootData::load(
        &game.options.resources,
        &Default::default(),
        game.res.item_defaults(),
    )
    .unwrap();
    game.server.server_loot.0.set(Some(Arc::new(loot)));
}

#[test]
fn section_listener_live_section_host_declines_spawn_fishing_hook() {
    use mod_api::prelude::ItemsHost as _;

    type Results = Arc<Mutex<Vec<(Option<FishingHookRef>, Option<FishingHookRef>, Option<i32>)>>>;
    struct SectionCastRefusal {
        player: PlayerRef,
        hook: FishingHookRef,
        rod: mod_api::ItemStack,
        results: Results,
    }
    #[mod_api::__subscriptions]
    impl Hooks for SectionCastRefusal {
        fn entity_entering_section(
            &self,
            host: HostSide<'_>,
            _event: &mut EntityEnteringSectionEvent,
        ) {
            if let HostSide::Server(host) = host {
                let cast = host.spawn_fishing_hook(self.player, 1, 2);
                let current = self.player.fishing_hook(host);
                let retrieved = self.hook.retrieve(host, &self.rod);
                self.results
                    .lock()
                    .unwrap()
                    .push((cast, current, retrieved));
            }
        }
    }

    let mut fake = mod_api::testing::FakeHost::new();
    let rod_id = mod_api::Identifier::parse("minecraft:fishing_rod").unwrap();
    fake.registries.resolve_items([rod_id.clone()]).unwrap();
    let rod = mod_api::ItemStack::new(fake.item_key(&rod_id).unwrap(), 1).unwrap();
    let epoch = WorldEpoch::new(1);
    let entity = EntityRef::new(epoch, 12);
    let player = mod_api::__private::game::player_ref(entity, 0x1234);
    let hook = FishingHookRef::new(EntityRef::new(epoch, 99));
    let results = Results::default();
    let mods = vec![ModEntry::new(
        "section-fishing-refusal",
        Box::new(SectionCastRefusal {
            player,
            hook,
            rod,
            results: results.clone(),
        }),
    )]
    .into();
    mod_platform::testing::with_mods(mods, || {
        let sections = std::cell::RefCell::new(EntitySections::default());
        let scope = Scope {
            epoch,
            level: mod_api::DimensionKey::OVERWORLD,
        };
        sections
            .borrow_mut()
            .moved(scope, 12, Some([8.0, 64.0, 8.0]), [24.0, 64.0, 8.0]);
        tell_live(
            &sections,
            SectionWriter {
                entity,
                residency: EntityResidency::Busy,
                position: [24.0, 64.0, 8.0],
                player: None,
            },
            true,
        );
    });
    assert_eq!(*results.lock().unwrap(), vec![(None, None, None)]);
}

struct Fishing {
    joins: Arc<Mutex<Vec<(u32, String)>>>,
    leaves: Arc<Mutex<Vec<(u32, String)>>>,
    cancel: Arc<AtomicBool>,
}

#[mod_api::__subscriptions]
impl Hooks for Fishing {
    fn entity_join_level(
        &self,
        _host: &mut dyn ServerHost,
        event: &mut EntityJoinLevelEvent<'_>,
    ) -> Flow {
        if event.kind == "minecraft:fishing_bobber" {
            self.joins
                .lock()
                .unwrap()
                .push((event.subject.id(), event.kind.to_owned()));
            if self.cancel.load(Ordering::Relaxed) {
                return Flow::Cancel;
            }
        }
        Flow::Continue
    }
    fn entity_leave_level(&self, _host: HostSide<'_>, event: &mut EntityLeaveLevelEvent<'_>) {
        if event.kind == "minecraft:fishing_bobber" {
            self.leaves
                .lock()
                .unwrap()
                .push((event.entity, event.kind.to_owned()));
        }
    }
}

#[test]
#[ignore = "daily"]
fn a_mod_casts_and_reels_in_a_players_fishing_hook() {
    let joins = Arc::new(Mutex::new(Vec::new()));
    let leaves = Arc::new(Mutex::new(Vec::new()));
    let cancel = Arc::new(AtomicBool::new(false));
    let mods = vec![ModEntry::new(
        "fishing",
        Box::new(Fishing {
            joins: joins.clone(),
            leaves: leaves.clone(),
            cancel: cancel.clone(),
        }),
    )];
    mod_platform::testing::with_mods(mods.into(), || {
        with_fishing_game(|game| {
            let player = setup_caster(game);
            let rod = api_rod();

            // No hook is out to begin with.
            let host: &mut dyn ServerHost = game;
            assert!(player.fishing_hook(host).is_none());

            // A mod casts with explicit luck and lure; the join is told.
            let hook = host.spawn_fishing_hook(player, 3, 4).expect("cast");
            assert_eq!(
                joins.lock().unwrap().as_slice(),
                &[(hook.entity().id(), "minecraft:fishing_bobber".to_owned())]
            );
            assert_eq!(
                player.fishing_hook(host).map(|h| h.entity().id()),
                Some(hook.entity().id())
            );
            // A second cast while one is out is refused.
            assert!(host.spawn_fishing_hook(player, 0, 0).is_none());
            // A handle with a stale WorldEpoch carrying the live hook's id is refused and leaves the hook intact.
            let stale_epoch = FishingHookRef::new(EntityRef::new(
                WorldEpoch::new(hook.entity().epoch().get().wrapping_add(1)),
                hook.entity().id(),
            ));
            assert_eq!(stale_epoch.retrieve(host, &rod), None);
            let live = game.common.hook.as_ref().expect("hook out");
            assert_eq!((live.luck, live.lure), (3, 4));
            assert_eq!(live.id(), hook.entity().id());

            // Reeling in returns the rod damage, takes the hook out, and emits entity_leave_level.
            let host: &mut dyn ServerHost = game;
            assert_eq!(hook.retrieve(host, &rod), Some(0));
            assert!(player.fishing_hook(host).is_none());
            assert_eq!(hook.retrieve(host, &rod), None);
            assert_eq!(
                leaves.lock().unwrap().as_slice(),
                &[(hook.entity().id(), "minecraft:fishing_bobber".to_owned())]
            );
            assert!(game.common.hook.is_none());

            // Reeling in a grounded hook returns 2 rod damage and emits entity_leave_level.
            let host: &mut dyn ServerHost = game;
            let grounded = host.spawn_fishing_hook(player, 0, 0).expect("second cast");
            game.common.hook.as_mut().expect("hook").ground.on_ground = true;
            let host: &mut dyn ServerHost = game;
            assert_eq!(grounded.retrieve(host, &rod), Some(2));
            assert!(game.common.hook.is_none());
            assert_eq!(
                leaves.lock().unwrap().as_slice(),
                &[
                    (hook.entity().id(), "minecraft:fishing_bobber".to_owned()),
                    (
                        grounded.entity().id(),
                        "minecraft:fishing_bobber".to_owned()
                    ),
                ]
            );

            // A canceled join casts nothing, leaves no hook, and emits no leave event.
            cancel.store(true, Ordering::Relaxed);
            let host: &mut dyn ServerHost = game;
            assert!(host.spawn_fishing_hook(player, 0, 0).is_none());
            assert!(game.common.hook.is_none());
            assert_eq!(leaves.lock().unwrap().len(), 2);

            // Exhausted entity ids refuse to cast without incrementing next_entity.
            cancel.store(false, Ordering::Relaxed);
            let limit = u32::MAX - 1;
            game.server.next_entity = limit;
            let host: &mut dyn ServerHost = game;
            assert!(host.spawn_fishing_hook(player, 0, 0).is_none());
            assert_eq!(game.server.next_entity, limit);
            assert!(game.common.hook.is_none());
        });
    });
}

#[test]
#[ignore = "daily"]
fn negative_luck_and_lure_are_clamped_to_zero() {
    mod_platform::testing::with_mods(Default::default(), || {
        with_fishing_game(|game| {
            let player = setup_caster(game);
            let rod = api_rod();

            // Vanilla 26.3 FishingHook.<init> clamps luck and lureSpeed with Math.max(0, ...).
            let hook = {
                let host: &mut dyn ServerHost = game;
                host.spawn_fishing_hook(player, -5, -7).expect("cast")
            };
            let live = game.common.hook.as_ref().expect("hook out");
            assert_eq!((live.luck, live.lure), (0, 0));
            let host: &mut dyn ServerHost = game;
            assert_eq!(hook.retrieve(host, &rod), Some(0));

            let extreme = {
                let host: &mut dyn ServerHost = game;
                host.spawn_fishing_hook(player, i32::MIN, -1)
                    .expect("extreme negative cast")
            };
            let live = game.common.hook.as_ref().expect("hook out");
            assert_eq!((live.luck, live.lure), (0, 0));
            let host: &mut dyn ServerHost = game;
            assert_eq!(extreme.retrieve(host, &rod), Some(0));

            // Clamped negative luck yields the exact same catch roll as (0, 0) from identical RNG state.
            load_loot(game);
            let roll_catch =
                |game: &mut sunrise_gameplay::game::ServerGame<'_>, luck: i32, lure: i32| {
                    let hook = {
                        let host: &mut dyn ServerHost = game;
                        host.spawn_fishing_hook(player, luck, lure).expect("cast")
                    };
                    let live = game.common.hook.as_mut().expect("hook out");
                    assert_eq!((live.luck, live.lure), (0, 0));
                    live.nibble = 1;
                    live.open_water = true;
                    let before = game.entities.dropped.len();
                    let host: &mut dyn ServerHost = game;
                    assert_eq!(hook.retrieve(host, &rod), Some(1));
                    game.entities
                        .dropped
                        .iter()
                        .skip(before)
                        .map(|item| (item.stack.item.to_string(), item.stack.count))
                        .collect::<Vec<_>>()
                };
            let saved_random = game.common.world.random.clone();
            let saved_sequences = game.server.rand_sequences.clone();
            let zero_drops = roll_catch(game, 0, 0);
            assert!(!zero_drops.is_empty());
            game.common.world.random = saved_random;
            game.server.rand_sequences = saved_sequences;
            let neg_drops = roll_catch(game, -100, -50);
            assert_eq!(neg_drops, zero_drops);
        });
    });
}

#[test]
#[ignore = "daily"]
fn discarding_bobber_during_entity_join_level_returns_none_and_clears_slot() {
    struct DiscardOnJoin {
        armed: Arc<AtomicBool>,
        joins: Arc<Mutex<Vec<u32>>>,
        leaves: Arc<Mutex<Vec<u32>>>,
    }
    #[mod_api::__subscriptions]
    impl Hooks for DiscardOnJoin {
        fn entity_join_level(
            &self,
            host: &mut dyn ServerHost,
            event: &mut EntityJoinLevelEvent<'_>,
        ) -> Flow {
            if event.kind == "minecraft:fishing_bobber" {
                self.joins.lock().unwrap().push(event.subject.id());
                if self.armed.load(Ordering::Relaxed) {
                    assert!(event.subject.discard(host));
                }
            }
            Flow::Continue
        }
        fn entity_leave_level(&self, _host: HostSide<'_>, event: &mut EntityLeaveLevelEvent<'_>) {
            if event.kind == "minecraft:fishing_bobber" {
                self.leaves.lock().unwrap().push(event.entity);
            }
        }
    }

    let armed = Arc::new(AtomicBool::new(true));
    let joins = Arc::new(Mutex::new(Vec::new()));
    let leaves = Arc::new(Mutex::new(Vec::new()));
    let mods = vec![ModEntry::new(
        "discard-bobber-on-join",
        Box::new(DiscardOnJoin {
            armed: armed.clone(),
            joins: joins.clone(),
            leaves: leaves.clone(),
        }),
    )];
    mod_platform::testing::with_mods(mods.into(), || {
        with_fishing_game(|game| {
            let player = setup_caster(game);
            let rod = api_rod();

            // Discarding the bobber inside entity_join_level without canceling refuses the handle and retires the slot.
            let host: &mut dyn ServerHost = game;
            assert!(host.spawn_fishing_hook(player, 0, 0).is_none());
            assert!(player.fishing_hook(host).is_none());
            assert_eq!(joins.lock().unwrap().len(), 1);
            assert!(leaves.lock().unwrap().is_empty());
            assert!(game.common.hook.is_none());

            // Discarding a live admitted bobber makes PlayerRef::fishing_hook and retrieve return None before flush.
            armed.store(false, Ordering::Relaxed);
            let host: &mut dyn ServerHost = game;
            let live = host.spawn_fishing_hook(player, 0, 0).expect("live cast");
            assert_eq!(player.fishing_hook(host), Some(live));
            assert!(live.entity().discard(host));
            assert!(player.fishing_hook(host).is_none());
            assert_eq!(live.retrieve(host, &rod), None);
            assert_eq!(leaves.lock().unwrap().as_slice(), &[live.entity().id()]);
            game.native_leaves_flush();
            assert!(game.common.hook.is_none());
            assert_eq!(leaves.lock().unwrap().as_slice(), &[live.entity().id()]);
        });
    });
}

#[test]
#[ignore = "daily"]
fn fishing_hook_cast_follows_transaction_commit_abort_and_leave_contracts() {
    #[derive(Default)]
    struct Trace {
        constructed: Vec<u32>,
        joins: Vec<(u32, String)>,
        leaves: Vec<(u32, String)>,
        events: Vec<String>,
        spawn_on_bobber_join: bool,
    }
    struct TxObserver(Arc<Mutex<Trace>>);
    #[mod_api::__subscriptions]
    impl Hooks for TxObserver {
        fn entity_constructing(&self, host: HostSide<'_>, event: &mut EntityConstructingEvent) {
            if let (HostSide::Server(_), Holder::Entity(id)) = (host, event.holder) {
                self.0.lock().unwrap().constructed.push(id);
            }
        }
        fn entity_join_level(
            &self,
            host: &mut dyn ServerHost,
            event: &mut EntityJoinLevelEvent<'_>,
        ) -> Flow {
            let spawn_pig = {
                let mut trace = self.0.lock().unwrap();
                trace
                    .joins
                    .push((event.subject.id(), event.kind.to_owned()));
                trace.events.push(format!("enter:{}", event.kind));
                if event.kind == "minecraft:fishing_bobber" && trace.spawn_on_bobber_join {
                    trace.spawn_on_bobber_join = false;
                    true
                } else {
                    false
                }
            };
            if spawn_pig {
                let level = host.level("minecraft:overworld").expect("overworld");
                let _ = level
                    .summon(host, "minecraft:pig", [1.5, 64.0, 1.5], Default::default())
                    .expect("summon pig");
            }
            self.0
                .lock()
                .unwrap()
                .events
                .push(format!("exit:{}", event.kind));
            Flow::Continue
        }
        fn entity_leave_level(&self, _host: HostSide<'_>, event: &mut EntityLeaveLevelEvent<'_>) {
            self.0
                .lock()
                .unwrap()
                .leaves
                .push((event.entity, event.kind.to_owned()));
        }
    }

    let trace = Arc::new(Mutex::new(Trace::default()));
    let mods = vec![ModEntry::new(
        "fishing-tx-observer",
        Box::new(TxObserver(trace.clone())),
    )];
    mod_platform::testing::with_mods(mods.into(), || {
        with_fishing_game(|game| {
            game.world
                .chunks
                .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            game.native_joins_skip();
            let player = setup_caster(game);
            let rod = api_rod();

            // Aborting a transaction rolls back the cast hook without firing join or leave.
            let aborted = {
                let host: &mut dyn ServerHost = game;
                host.transaction(|host, _| -> Result<FishingHookRef, ()> {
                    let hook = host.spawn_fishing_hook(player, 1, 2).expect("tx cast");
                    assert_eq!(player.fishing_hook(host), Some(hook));
                    assert!(
                        trace
                            .lock()
                            .unwrap()
                            .constructed
                            .contains(&hook.entity().id())
                    );
                    assert!(trace.lock().unwrap().joins.is_empty());
                    Err(())
                })
            };
            assert!(aborted.is_err());
            assert!(game.common.hook.is_none());
            {
                let host: &mut dyn ServerHost = game;
                assert!(player.fishing_hook(host).is_none());
            }
            game.native_joins_flush(false, 0);
            game.native_leaves_flush();
            assert!(trace.lock().unwrap().joins.is_empty());
            assert!(trace.lock().unwrap().leaves.is_empty());

            // Committing announces the bobber at root commit, queues listener spawns non-recursively, and pairs with leave on retrieve.
            trace.lock().unwrap().spawn_on_bobber_join = true;
            let committed = {
                let host: &mut dyn ServerHost = game;
                host.transaction(|host, _| {
                    let hook = host.spawn_fishing_hook(player, 1, 2).expect("tx cast");
                    assert!(trace.lock().unwrap().joins.is_empty());
                    Ok::<_, ()>(hook)
                })
                .expect("commit")
            };
            {
                let guard = trace.lock().unwrap();
                assert_eq!(guard.joins.len(), 2);
                assert_eq!(
                    guard.joins[0],
                    (
                        committed.entity().id(),
                        "minecraft:fishing_bobber".to_owned()
                    )
                );
                assert_eq!(guard.joins[1].1, "minecraft:pig");
                assert_eq!(
                    guard.events,
                    vec![
                        "enter:minecraft:fishing_bobber",
                        "exit:minecraft:fishing_bobber",
                        "enter:minecraft:pig",
                        "exit:minecraft:pig",
                    ]
                );
            }
            game.native_leaves_flush();
            assert!(trace.lock().unwrap().leaves.is_empty());
            {
                let host: &mut dyn ServerHost = game;
                assert_eq!(committed.retrieve(host, &rod), Some(0));
            }
            assert_eq!(
                trace.lock().unwrap().leaves,
                vec![(
                    committed.entity().id(),
                    "minecraft:fishing_bobber".to_owned()
                )]
            );
            game.native_leaves_flush();
            assert_eq!(trace.lock().unwrap().leaves.len(), 1);

            // Casting and discarding the same bobber inside one committed transaction emits neither join nor leave.
            trace.lock().unwrap().joins.clear();
            trace.lock().unwrap().leaves.clear();
            {
                let host: &mut dyn ServerHost = game;
                host.transaction(|host, _| {
                    let hook = host.spawn_fishing_hook(player, 0, 0).expect("tx cast");
                    assert!(hook.entity().discard(host));
                    assert!(player.fishing_hook(host).is_none());
                    Ok::<_, ()>(())
                })
                .expect("commit");
            }
            game.native_leaves_flush();
            assert!(trace.lock().unwrap().joins.is_empty());
            assert!(trace.lock().unwrap().leaves.is_empty());
            assert!(game.common.hook.is_none());
        });
    });
}

#[test]
#[ignore = "daily"]
fn reentrant_cast_during_tick_fishing_and_item_fished_is_refused() {
    struct ReentrantMod {
        player: Arc<Mutex<Option<PlayerRef>>>,
        arm_medium: Arc<AtomicBool>,
        arm_fished: Arc<AtomicBool>,
        medium_calls: Arc<AtomicUsize>,
        fished_calls: Arc<AtomicUsize>,
        reentrant_results: Arc<Mutex<Vec<Option<FishingHookRef>>>>,
        joins: Arc<Mutex<Vec<u32>>>,
    }
    #[mod_api::__subscriptions]
    impl Hooks for ReentrantMod {
        fn entity_join_level(
            &self,
            _host: &mut dyn ServerHost,
            event: &mut EntityJoinLevelEvent<'_>,
        ) -> Flow {
            if event.kind == "minecraft:fishing_bobber" {
                self.joins.lock().unwrap().push(event.subject.id());
            }
            Flow::Continue
        }
        fn fishing_medium(
            &self,
            host: HostSide<'_>,
            _event: &mut FishingMediumEvent,
        ) -> Option<mod_api::FishingMedium> {
            if let HostSide::Server(host) = host
                && self.arm_medium.load(Ordering::Relaxed)
            {
                self.medium_calls.fetch_add(1, Ordering::Relaxed);
                let player = self.player.lock().unwrap().expect("player");
                let nested = host.spawn_fishing_hook(player, 2, 3);
                self.reentrant_results.lock().unwrap().push(nested);
            }
            None
        }
        fn item_fished(
            &self,
            host: &mut dyn ServerHost,
            _event: &mut ItemFishedEvent<'_, '_>,
        ) -> Flow {
            if self.arm_fished.load(Ordering::Relaxed) {
                self.fished_calls.fetch_add(1, Ordering::Relaxed);
                let player = self.player.lock().unwrap().expect("player");
                let nested = host.spawn_fishing_hook(player, 2, 3);
                self.reentrant_results.lock().unwrap().push(nested);
            }
            Flow::Continue
        }
    }

    let player_slot = Arc::new(Mutex::new(None));
    let arm_medium = Arc::new(AtomicBool::new(false));
    let arm_fished = Arc::new(AtomicBool::new(false));
    let medium_calls = Arc::new(AtomicUsize::new(0));
    let fished_calls = Arc::new(AtomicUsize::new(0));
    let reentrant_results = Arc::new(Mutex::new(Vec::new()));
    let joins = Arc::new(Mutex::new(Vec::new()));
    let mods = vec![ModEntry::new(
        "reentrant-fishing",
        Box::new(ReentrantMod {
            player: player_slot.clone(),
            arm_medium: arm_medium.clone(),
            arm_fished: arm_fished.clone(),
            medium_calls: medium_calls.clone(),
            fished_calls: fished_calls.clone(),
            reentrant_results: reentrant_results.clone(),
            joins: joins.clone(),
        }),
    )];
    mod_platform::testing::with_mods(mods.into(), || {
        with_fishing_game(|game| {
            game.world
                .chunks
                .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            let player = setup_caster(game);
            *player_slot.lock().unwrap() = Some(player);
            load_loot(game);
            let rod = api_rod();

            // Re-entrant cast from tick_fishing (fishing_medium) is refused and preserves the original hook.
            let hook = {
                let host: &mut dyn ServerHost = game;
                host.spawn_fishing_hook(player, 0, 0).expect("initial cast")
            };
            let original_id = hook.entity().id();
            assert_eq!(joins.lock().unwrap().as_slice(), &[original_id]);
            arm_medium.store(true, Ordering::Relaxed);
            game.tick_fishing();
            arm_medium.store(false, Ordering::Relaxed);
            assert_eq!(medium_calls.load(Ordering::Relaxed), 1);
            assert_eq!(reentrant_results.lock().unwrap().as_slice(), &[None]);
            assert_eq!(joins.lock().unwrap().as_slice(), &[original_id]);
            assert_eq!(game.common.hook.as_ref().map(|h| h.id()), Some(original_id));

            // Re-entrant cast from item_fished during retrieve is refused and leaves no dangling hook.
            let live = game.common.hook.as_mut().expect("hook stays live");
            live.nibble = 1;
            live.open_water = true;
            arm_fished.store(true, Ordering::Relaxed);
            let host: &mut dyn ServerHost = game;
            assert_eq!(hook.retrieve(host, &rod), Some(1));
            arm_fished.store(false, Ordering::Relaxed);
            assert_eq!(fished_calls.load(Ordering::Relaxed), 1);
            assert_eq!(reentrant_results.lock().unwrap().as_slice(), &[None, None]);
            assert_eq!(joins.lock().unwrap().as_slice(), &[original_id]);
            assert!(player.fishing_hook(host).is_none());
            assert!(game.common.hook.is_none());

            // Once retrieval finishes, the owner's reservation is released and a fresh cast succeeds.
            let host: &mut dyn ServerHost = game;
            let next = host
                .spawn_fishing_hook(player, 0, 0)
                .expect("post-retrieve cast");
            assert_ne!(next.entity().id(), original_id);
        });
    });
}

#[test]
#[ignore = "daily"]
fn direct_retrieve_enforces_should_stop_fishing_eligibility_guards() {
    struct GuardObserver {
        fished: Arc<AtomicUsize>,
        leaves: Arc<Mutex<Vec<u32>>>,
    }
    #[mod_api::__subscriptions]
    impl Hooks for GuardObserver {
        fn item_fished(
            &self,
            _host: &mut dyn ServerHost,
            _event: &mut ItemFishedEvent<'_, '_>,
        ) -> Flow {
            self.fished.fetch_add(1, Ordering::Relaxed);
            Flow::Continue
        }
        fn entity_leave_level(&self, _host: HostSide<'_>, event: &mut EntityLeaveLevelEvent<'_>) {
            if event.kind == "minecraft:fishing_bobber" {
                self.leaves.lock().unwrap().push(event.entity);
            }
        }
    }

    let fished = Arc::new(AtomicUsize::new(0));
    let leaves = Arc::new(Mutex::new(Vec::new()));
    let mods = vec![ModEntry::new(
        "fishing-guard-observer",
        Box::new(GuardObserver {
            fished: fished.clone(),
            leaves: leaves.clone(),
        }),
    )];
    mod_platform::testing::with_mods(mods.into(), || {
        with_fishing_game(|game| {
            let player = setup_caster(game);
            load_loot(game);
            let rod = api_rod();
            let cast_biting = |game: &mut sunrise_gameplay::game::ServerGame<'_>| {
                game.common.mode = GameMode::Survival;
                game.common.inventory[game.common.selected] =
                    Some(ItemStack::new("minecraft:fishing_rod", 1));
                game.common.offhand = None;
                let body = game.player.as_mut().expect("player");
                body.position = Vec3::new(0.5, 64.0, 0.5);
                body.health.dead = false;
                let hook = {
                    let host: &mut dyn ServerHost = game;
                    host.spawn_fishing_hook(player, 0, 0).expect("cast")
                };
                let live = game.common.hook.as_mut().expect("hook");
                live.nibble = 1;
                live.open_water = true;
                hook
            };

            // Eligible retrieval awards catch drops, XP, and rod damage 1.
            let valid = cast_biting(game);
            let items_before = game.entities.dropped.len();
            let orbs_before = game.entities.orbs.len();
            {
                let host: &mut dyn ServerHost = game;
                assert_eq!(valid.retrieve(host, &rod), Some(1));
                assert!(player.fishing_hook(host).is_none());
            }
            assert!(game.entities.dropped.len() > items_before);
            assert!(game.entities.orbs.len() > orbs_before);
            assert_eq!(fished.load(Ordering::Relaxed), 1);
            assert_eq!(leaves.lock().unwrap().as_slice(), &[valid.entity().id()]);

            // Hand swap away from a FISHING_ROD_CAST item discards with 0 damage and no rewards.
            let hand_swapped = cast_biting(game);
            game.common.inventory[game.common.selected] =
                Some(ItemStack::new("minecraft:stick", 1));
            let items_before = game.entities.dropped.len();
            let orbs_before = game.entities.orbs.len();
            {
                let host: &mut dyn ServerHost = game;
                assert_eq!(hand_swapped.retrieve(host, &rod), Some(0));
                assert!(player.fishing_hook(host).is_none());
            }
            assert_eq!(game.entities.dropped.len(), items_before);
            assert_eq!(game.entities.orbs.len(), orbs_before);
            assert_eq!(fished.load(Ordering::Relaxed), 1);
            assert_eq!(
                leaves.lock().unwrap().last().copied(),
                Some(hand_swapped.entity().id())
            );

            // Switching to spectator discards with 0 damage and no rewards.
            let spectator = cast_biting(game);
            game.common.mode = GameMode::Spectator;
            let items_before = game.entities.dropped.len();
            let orbs_before = game.entities.orbs.len();
            {
                let host: &mut dyn ServerHost = game;
                assert_eq!(spectator.retrieve(host, &rod), Some(0));
                assert!(player.fishing_hook(host).is_none());
            }
            assert_eq!(game.entities.dropped.len(), items_before);
            assert_eq!(game.entities.orbs.len(), orbs_before);
            assert_eq!(fished.load(Ordering::Relaxed), 1);
            assert_eq!(
                leaves.lock().unwrap().last().copied(),
                Some(spectator.entity().id())
            );

            // Moving farther than 32 blocks (squared distance > 1024) discards with 0 damage and no rewards.
            let too_far = cast_biting(game);
            game.player.as_mut().expect("player").position = Vec3::new(33.5, 64.0, 0.5);
            let items_before = game.entities.dropped.len();
            let orbs_before = game.entities.orbs.len();
            {
                let host: &mut dyn ServerHost = game;
                assert_eq!(too_far.retrieve(host, &rod), Some(0));
                assert!(player.fishing_hook(host).is_none());
            }
            assert_eq!(game.entities.dropped.len(), items_before);
            assert_eq!(game.entities.orbs.len(), orbs_before);
            assert_eq!(fished.load(Ordering::Relaxed), 1);
            assert_eq!(
                leaves.lock().unwrap().last().copied(),
                Some(too_far.entity().id())
            );

            // A dead owner discards with 0 damage and no rewards.
            let dead = cast_biting(game);
            game.player.as_mut().expect("player").health.dead = true;
            let items_before = game.entities.dropped.len();
            let orbs_before = game.entities.orbs.len();
            {
                let host: &mut dyn ServerHost = game;
                assert_eq!(dead.retrieve(host, &rod), Some(0));
                assert!(player.fishing_hook(host).is_none());
            }
            assert_eq!(game.entities.dropped.len(), items_before);
            assert_eq!(game.entities.orbs.len(), orbs_before);
            assert_eq!(fished.load(Ordering::Relaxed), 1);
            assert_eq!(
                leaves.lock().unwrap().last().copied(),
                Some(dead.entity().id())
            );
        });
    });
}
