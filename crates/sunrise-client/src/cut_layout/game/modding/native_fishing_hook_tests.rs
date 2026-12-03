//! `ServerHost::spawn_fishing_hook`, `FishingHookRef::retrieve` and
//! `PlayerRef::fishing_hook`: a mod's rod casts with its own luck and lure,
//! retrieves for the rod damage vanilla would apply, and the hook joins the
//! level through `entity_join_level` (#7324).
#![cfg(test)]
use mod_api::{EntityJoinLevelEvent, Flow, Hooks, ModEntry, ServerHost};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use sunrise_core::geometry::Vec3;
use sunrise_gameplay::game::native_entity_refs::tests::{bind_local_player, with_game};
use sunrise_gameplay_common::game::native_server::NativeServerGameExt1 as _;
use sunrise_items::items::ItemStack;
use sunrise_sim::motion::PlayerMotion;

struct Fishing {
    joins: Arc<Mutex<Vec<String>>>,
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
            self.joins.lock().unwrap().push(event.kind.to_owned());
            if self.cancel.load(Ordering::Relaxed) {
                return Flow::Cancel;
            }
        }
        Flow::Continue
    }
}

#[test]
#[ignore = "daily"]
fn a_mod_casts_and_reels_in_a_players_fishing_hook() {
    let joins = Arc::new(Mutex::new(Vec::new()));
    let cancel = Arc::new(AtomicBool::new(false));
    let mods = vec![ModEntry::new(
        "fishing",
        Box::new(Fishing {
            joins: joins.clone(),
            cancel: cancel.clone(),
        }),
    )];
    mod_platform::testing::with_mods(mods.into(), || {
        with_game(|game| {
            game.player = Some(PlayerMotion::new(game.motion, Vec3::new(0.5, 64.0, 0.5)));
            bind_local_player(game, 12, 0x1234);
            let player = game.player(0x1234).expect("the acting player");

            // No hook is out to begin with.
            assert!(game.player_fishing_hook(player).is_none());

            // A mod casts with explicit luck and lure; the join is told.
            let hook = game.spawn_fishing_hook(player, 3, 4).expect("cast");
            assert_eq!(
                joins.lock().unwrap().as_slice(),
                &["minecraft:fishing_bobber".to_owned()]
            );
            let live = game.common.hook.as_ref().expect("hook out");
            assert_eq!((live.luck, live.lure), (3, 4));
            assert_eq!(live.id(), hook.entity().id());
            assert_eq!(
                game.player_fishing_hook(player).map(|h| h.entity().id()),
                Some(hook.entity().id())
            );

            // A second cast while one is out is refused.
            assert!(game.spawn_fishing_hook(player, 0, 0).is_none());

            // A handle with a stale WorldEpoch carrying the live hook's id is
            // refused and leaves the hook intact.
            let rod = ItemStack::new("minecraft:fishing_rod", 1);
            let stale_epoch = mod_api::FishingHookRef::new(mod_api::EntityRef::new(
                mod_api::WorldEpoch::new(hook.entity().epoch().get().wrapping_add(1)),
                hook.entity().id(),
            ));
            assert_eq!(game.fishing_hook_retrieve(stale_epoch, &rod), None);
            assert!(game.common.hook.is_some());

            // Reeling in returns the rod damage and takes the hook out. A
            // fresh flying hook off the ground wears the rod by 0.
            assert_eq!(game.fishing_hook_retrieve(hook, &rod), Some(0));
            assert!(game.common.hook.is_none());
            assert!(game.player_fishing_hook(player).is_none());
            // The stale handle reels nothing in.
            assert_eq!(game.fishing_hook_retrieve(hook, &rod), None);

            // Reeling in a grounded hook returns 2 rod damage, matching
            // `FishingHook.retrieve`.
            let grounded = game.spawn_fishing_hook(player, 0, 0).expect("second cast");
            game.common.hook.as_mut().expect("hook").ground.on_ground = true;
            assert_eq!(game.fishing_hook_retrieve(grounded, &rod), Some(2));
            assert!(game.common.hook.is_none());

            // A canceled join casts nothing and leaves no hook.
            cancel.store(true, Ordering::Relaxed);
            assert!(game.spawn_fishing_hook(player, 0, 0).is_none());
            assert!(game.common.hook.is_none());
        });
    });
}

#[test]
#[ignore = "daily"]
fn negative_luck_and_lure_are_clamped_to_zero() {
    mod_platform::testing::with_mods(Default::default(), || {
        with_game(|game| {
            game.player = Some(PlayerMotion::new(game.motion, Vec3::new(0.5, 64.0, 0.5)));
            bind_local_player(game, 12, 0x1234);
            let player = game.player(0x1234).expect("the acting player");
            let rod = ItemStack::new("minecraft:fishing_rod", 1);

            // Vanilla 26.3 `FishingHook.<init>` clamps both `luck` and
            // `lureSpeed` with `Math.max(0, ...)`; negative values must not be
            // stored or reach the catch calculation.
            let hook = game.spawn_fishing_hook(player, -5, -7).expect("cast");
            let live = game.common.hook.as_ref().expect("hook out");
            assert_eq!((live.luck, live.lure), (0, 0));
            assert_eq!(game.fishing_hook_retrieve(hook, &rod), Some(0));

            let extreme = game
                .spawn_fishing_hook(player, i32::MIN, -1)
                .expect("extreme negative cast");
            let live = game.common.hook.as_ref().expect("hook out");
            assert_eq!((live.luck, live.lure), (0, 0));
            assert_eq!(game.fishing_hook_retrieve(extreme, &rod), Some(0));

            // Negative luck clamped to 0 yields the exact same catch roll as
            // (0, 0) from identical RNG/sequence state (never subtracting luck
            // from the fishing loot table weights).
            game.level.seed = 12345;
            *game.world.random = sunrise_core::random::LegacyRandom::new(12345);
            let loot = sunrise_world::loot::LootData::load(
                &game.options.resources,
                &Default::default(),
                game.res.item_defaults(),
            )
            .unwrap();
            game.server.server_loot.0.set(Some(Arc::new(loot)));

            let roll_catch =
                |game: &mut sunrise_gameplay::game::ServerGame<'_>, luck: i32, lure: i32| {
                    let hook = game.spawn_fishing_hook(player, luck, lure).expect("cast");
                    let live = game.common.hook.as_mut().expect("hook out");
                    assert_eq!((live.luck, live.lure), (0, 0));
                    live.nibble = 1;
                    live.open_water = true;
                    let before = game.entities.dropped.len();
                    assert_eq!(game.fishing_hook_retrieve(hook, &rod), Some(1));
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
