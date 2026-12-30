//! A bobber that a reward function or a mod removes while it is reeled in.
use super::*;
use crate::cut_layout::game::server_side::fishing::fishing_catch_tests::NoSources;
use sunrise_core::random::{EntityRandom, LegacyRandom};
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
use sunrise_level::datapack::{Function, FunctionLine};

/// `new java.util.Random(42).nextInt(6) + 1`.
const ORB_OF_SEED_42: i32 = 3;

#[derive(Clone, Copy, PartialEq)]
enum Remover {
    Nobody,
    RewardFunction,
    ItemFished,
}

/// What the reel-in left behind.
#[derive(Debug, PartialEq)]
struct Reeled {
    items: Vec<(String, u32)>,
    orbs: Vec<i32>,
    fish_caught: i32,
    rod_damage: u32,
    pull_events: usize,
    leaves: usize,
}

struct Watch {
    player: Arc<Mutex<Option<PlayerRef>>>,
    discard: bool,
    leaves: Arc<AtomicUsize>,
    alive_after_trigger: Arc<Mutex<Vec<bool>>>,
}
#[mod_api::__subscriptions]
impl Hooks for Watch {
    fn item_fished(&self, host: &mut dyn ServerHost, _event: &mut ItemFishedEvent<'_, '_>) -> Flow {
        if self.discard {
            let player = self.player.lock().unwrap().expect("player");
            let hook = player.fishing_hook(host).expect("the reeled hook");
            assert!(hook.entity().discard(host));
            assert!(player.fishing_hook(host).is_none());
        }
        Flow::Continue
    }
    fn entity_join_level(
        &self,
        host: &mut dyn ServerHost,
        event: &mut EntityJoinLevelEvent<'_>,
    ) -> Flow {
        if event.kind == "minecraft:item"
            && let Some(player) = *self.player.lock().unwrap()
        {
            let alive = player.fishing_hook(host).is_some();
            self.alive_after_trigger.lock().unwrap().push(alive);
        }
        Flow::Continue
    }
    fn entity_leave_level(&self, _host: HostSide<'_>, event: &mut EntityLeaveLevelEvent<'_>) {
        if event.kind == "minecraft:fishing_bobber" {
            self.leaves.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Arms the `fishing_rod_hooked` advancement whose reward function kills every bobber.
fn arm_reward_function(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
    let pack = tempfile::tempdir().unwrap();
    let advancement = pack.path().join("test/advancement/hooked.json");
    std::fs::create_dir_all(advancement.parent().unwrap()).unwrap();
    std::fs::write(
        &advancement,
        r#"{"criteria":{"hooked":{"trigger":"minecraft:fishing_rod_hooked"}},"rewards":{"function":"test:kill"}}"#,
    )
    .unwrap();
    game.adv.tree = Arc::new(sunrise_sim::advancements::Tree::load(
        pack.path(),
        sunrise_world::loot::default_generation(),
        &NoSources,
    ));
    lp.common.pl.adv_loaded = true;
    game.build_registries();
    game.server.fns.0.loaded = true;
    game.server.fns.0.store.functions.insert(
        "test:kill".into(),
        Function {
            id: "test:kill".into(),
            lines: vec![FunctionLine::Command(
                "kill @e[type=minecraft:fishing_bobber]".into(),
            )],
            parameters: Vec::new(),
        },
    );
}

/// Casts, readies the hook with `ready` and reels it in with the rod, `remover` taking the hook out meanwhile.
fn reel(remover: Remover, ready: impl Fn(&mut ServerGame<'_>, &mut ServerTurn)) -> Reeled {
    let player_slot = Arc::new(Mutex::new(None));
    let leaves = Arc::new(AtomicUsize::new(0));
    let alive_after_trigger = Arc::new(Mutex::new(Vec::new()));
    let mods = vec![ModEntry::new(
        "watch",
        Box::new(Watch {
            player: player_slot.clone(),
            discard: remover == Remover::ItemFished,
            leaves: leaves.clone(),
            alive_after_trigger: alive_after_trigger.clone(),
        }),
    )];
    let mut reeled = None;
    mod_platform::testing::with_mods(mods.into(), || {
        with_fishing_game(|game, lp| {
            let player = setup_caster(game, lp);
            load_loot(game, lp);
            if remover == Remover::RewardFunction {
                arm_reward_function(game, lp);
            }
            {
                let host: &mut dyn ServerHost = &mut game.at(lp);
                host.spawn_fishing_hook(player, 0, 0).expect("cast");
            }
            let key = lp.common.lv.bodies.hooks.iter().next().unwrap().0;
            *lp.common.lv.store.random_mut(key).unwrap() = EntityRandom::own(LegacyRandom::new(42));
            ready(game, lp);
            let before = lp.common.lv.bodies.items.iter().len();
            game.server.audio_capture_active = true;
            lp.lv.lan_queues.entity_events.clear();
            *player_slot.lock().unwrap() = Some(player);

            let rod = lp.common.pl.inventory[0].clone().unwrap();
            assert!(game.use_fishing_rod(lp, &rod));

            assert!(lp.common.lv.bodies.hooks.iter().next().is_none());
            assert!(!lp.common.lv.store.is_live(key));
            game.native_leaves_flush(lp);
            let bodies = &lp.common.lv.bodies;
            let custom = lp.common.pl.stats.values.get("minecraft:custom");
            reeled = Some(Reeled {
                items: bodies
                    .items
                    .iter()
                    .skip(before)
                    .map(|(_, item)| (item.stack.item.to_string(), item.stack.count))
                    .collect(),
                orbs: bodies.orbs.iter().map(|(_, orb)| orb.value).collect(),
                fish_caught: custom
                    .and_then(|stats| stats.get("minecraft:fish_caught"))
                    .copied()
                    .unwrap_or(0),
                rod_damage: lp.common.pl.inventory[0].as_ref().unwrap().damage,
                pull_events: lp
                    .lv
                    .lan_queues
                    .entity_events
                    .iter()
                    .filter(|(_, event)| *event == 31)
                    .count(),
                leaves: leaves.load(Ordering::Relaxed),
            });
        });
    });
    for alive in alive_after_trigger.lock().unwrap().iter() {
        assert_eq!(*alive, remover == Remover::Nobody);
    }
    reeled.unwrap()
}

fn bite(_: &mut ServerGame<'_>, lp: &mut ServerTurn) {
    let hook = hook_mut(lp);
    hook.nibble = 1;
    hook.open_water = true;
}

/// The catch a bite pays when nothing removes the bobber.
fn undisturbed_catch() -> Reeled {
    let caught = reel(Remover::Nobody, bite);
    assert_eq!(caught.items.len(), 1, "{caught:?}");
    assert_eq!(caught.orbs, [ORB_OF_SEED_42]);
    assert_eq!(
        (caught.fish_caught, caught.rod_damage),
        (1, 1),
        "{caught:?}"
    );
    assert_eq!(caught.leaves, 1);
    caught
}

fn hook_an_item(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
    let stick = ItemStack::new("minecraft:stick", 1);
    game.spawn_item(lp, stick, [2.0, 64.0, 2.0], [0.0; 3], 0);
    let key = lp.common.lv.bodies.items.iter().next().unwrap().0;
    let id = lp.common.lv.store.base(key).unwrap().id.get();
    hook_mut(lp).hooked_in = Some(id);
}

#[test]
#[ignore = "daily"]
fn a_reward_function_killing_the_bobber_mid_reel_keeps_the_catch() {
    let undisturbed = undisturbed_catch();
    assert_eq!(reel(Remover::RewardFunction, bite), undisturbed);
}

#[test]
#[ignore = "daily"]
fn a_mod_discarding_the_bobber_in_item_fished_keeps_the_catch() {
    let undisturbed = undisturbed_catch();
    assert_eq!(reel(Remover::ItemFished, bite), undisturbed);
}

#[test]
#[ignore = "daily"]
fn a_reward_function_killing_a_hooked_bobber_sends_no_pull_event() {
    let undisturbed = reel(Remover::Nobody, hook_an_item);
    assert_eq!((undisturbed.rod_damage, undisturbed.pull_events), (3, 1));
    let killed = reel(Remover::RewardFunction, hook_an_item);
    assert_eq!(killed.pull_events, 0);
    assert_eq!((killed.rod_damage, killed.leaves), (3, 1));
}
