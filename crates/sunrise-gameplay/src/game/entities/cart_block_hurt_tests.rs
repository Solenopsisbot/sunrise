//! A minecart's block hurts land in the middle of its tick, as `Entity.applyEffectsFromBlocks` applies them (`stepOn`, then `InsideBlockEffectApplier.applyAndClear`), not after it (#7643): the burn sound comes before the pass's extinguish sound, and a cart a hurt breaks takes no later block pass but runs the rest of its tick: a spawner minecart still spawns, a minecart still pushes and picks up a mob, a primed TNT minecart still explodes, and a command block minecart still runs its command. The TNT fuse a lava hurt primes is counted down in the same tick in `lava_cauldron_contact_tests`'s `tnt_minecart_draws_from_its_own_random` and in `tools/command_exec_corpus.py`'s `tnt cart lava fuse` group, which reads it from a vanilla 26.3 server.
use super::{
    ServerGame,
    lava_cauldron_contact_tests::{CAULDRON, host_lan, summon, with_cauldron, with_new_minecarts},
    native_entity_refs::tests::{run_fresh_cases, with_game_at},
};
use mod_api::{BlockPart, Hooks, ModEntry, Registrar, RegistrationContext};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use sunrise_core::geometry::Vec3;
use sunrise_gameplay_common::game::minecarts::{CartKind, Minecart};
use sunrise_level::chunk::Chunk;

const CASE: &str = "SUNRISE_CART_BLOCK_HURT_CASE";

/// How many times the stone's `step_on` Part ran.
static STEPPED_ON: AtomicUsize = AtomicUsize::new(0);

/// A `step_on` Part that hurts the stepping body for 5 cactus damage, which a vehicle takes ten times over: 50, past `VehicleEntity.hurtServer`'s 40, so the first one breaks a cart.
#[derive(Clone)]
struct Spikes {
    damage_type: mod_api::DamageTypeKey,
}

#[mod_api::sunrise_part]
impl BlockPart for Spikes {
    fn step_on(&self, _: mod_api::LevelRandomSide<'_>, event: &mut mod_api::StepOnEvent<'_>) {
        STEPPED_ON.fetch_add(1, Ordering::SeqCst);
        note("step_on");
        event.write_entity(mod_api::EntityWrite::Hurt {
            damage_type: self.damage_type,
            amount: 5.0,
        });
    }
}

#[derive(Clone)]
struct SpikedStone;

#[mod_api::__subscriptions]
impl Hooks for SpikedStone {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        let stone = r.block_key("minecraft:stone");
        let damage_type = r.damage_type_key("minecraft:cactus");
        r.block_part(stone, Spikes { damage_type });
    }
}

/// The game event whose first telling [`KillFurnaceCarts`] answers; loaded only when set.
static KILL_ON: std::sync::Mutex<Option<&'static str>> = std::sync::Mutex::new(None);

/// A mod that kills every furnace minecart the first time it hears [`KILL_ON`]'s game event.
struct KillFurnaceCarts;

#[mod_api::__subscriptions]
impl Hooks for KillFurnaceCarts {
    fn vanilla_game_event(
        &self,
        host: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::VanillaGameEventEvent<'_>,
    ) -> mod_api::Flow {
        let heard: &str = event.event;
        let due = {
            let mut on = KILL_ON.lock().unwrap();
            let due = *on == Some(heard);
            if due {
                *on = None;
            }
            due
        };
        if due {
            let kill = "kill @e[type=minecraft:furnace_minecart]";
            assert!(host.commands().run_command(kill));
        }
        mod_api::Flow::Continue
    }
}

/// Whether [`KillFurnaceCarts`] kills the furnace carts at the first `vehicle_damage`.
static KILL_ON_DAMAGE: AtomicBool = AtomicBool::new(false);

/// A mod that kills every furnace minecart at the first `vehicle_damage`, while [`KILL_ON_DAMAGE`] is set.
struct KillFurnaceCartsOnDamage;

#[mod_api::__subscriptions]
impl Hooks for KillFurnaceCartsOnDamage {
    fn vehicle_damage(
        &self,
        host: &mut dyn mod_api::ServerHost,
        _: &mut mod_api::VehicleDamageEvent<'_>,
    ) -> mod_api::Flow {
        if KILL_ON_DAMAGE.swap(false, Ordering::SeqCst) {
            let kill = "kill @e[type=minecraft:furnace_minecart]";
            assert!(host.commands().run_command(kill));
        }
        mod_api::Flow::Continue
    }
}

/// What [`NoteMounts`] and the spikes saw, in order, while [`NOTING`] is set.
static NOTED: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
static NOTING: AtomicBool = AtomicBool::new(false);

fn note(what: &'static str) {
    if NOTING.load(Ordering::SeqCst) {
        NOTED.lock().unwrap().push(what);
    }
}

/// A mod that notes each mount and dismount.
struct NoteMounts;

#[mod_api::__subscriptions]
impl Hooks for NoteMounts {
    fn entity_mount(
        &self,
        _: &mut dyn mod_api::ServerHost,
        event: &mut mod_api::EntityMountEvent<'_>,
    ) -> mod_api::Flow {
        note(if event.mounting { "mount" } else { "dismount" });
        mod_api::Flow::Continue
    }
}

/// Run `test` with [`SpikedStone`] loaded, and [`KillFurnaceCarts`] when [`KILL_ON`] is set.
fn with_spiked_stone(test: impl FnOnce()) {
    let mut mods = vec![ModEntry::new("spiked_stone", Box::new(SpikedStone))];
    if KILL_ON.lock().unwrap().is_some() {
        mods.push(ModEntry::new(
            "kill_furnace_carts",
            Box::new(KillFurnaceCarts),
        ));
    }
    if KILL_ON_DAMAGE.load(Ordering::SeqCst) {
        mods.push(ModEntry::new(
            "kill_furnace_carts_on_damage",
            Box::new(KillFurnaceCartsOnDamage),
        ));
    }
    if NOTING.load(Ordering::SeqCst) {
        mods.push(ModEntry::new("note_mounts", Box::new(NoteMounts)));
    }
    let mods: mod_api::Mods = mods.into();
    mod_platform::testing::with_mods(mods.clone(), || {
        sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
        sunrise_gameplay_common::game::native_hooks::bounce_restitution::install_block_contact_hooks();
        test();
    });
}

/// A level with spiked stone at (8, 63, 8), and a `kind` cart standing on it, given `fuse`, which `test` then runs on.
fn with_cart_on_spikes(
    kind: CartKind,
    fuse: i32,
    new_minecarts: bool,
    test: impl FnOnce(&mut ServerGame<'_>),
) {
    let root = crate::prepared_test_root::prepared_root(&[
        sunrise_core::prepared_test_support::SERVER_INPUTS,
        sunrise_core::prepared_test_support::WORLDGEN_INPUTS,
    ]);
    with_spiked_stone(|| {
        with_game_at(root, |game: &mut ServerGame<'_>| {
            game.world
                .chunks
                .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            let stone = game
                .pack
                .assets
                .registry
                .default_state("minecraft:stone")
                .unwrap();
            game.world.set(8, 63, 8, stone).unwrap();
            if new_minecarts {
                with_new_minecarts(game);
            }
            let mut cart = Minecart::new(2, kind, Vec3::new(8.5, 64.0, 8.5));
            cart.ground.on_ground = true;
            cart.fuse = fuse;
            game.entities.carts.push(cart);
            test(game);
        });
    });
}

/// A cart standing on spiked stone through one real tick: how many times the stone's `step_on` ran, and whether the cart is still there.
fn cart_on_spikes(new_minecarts: bool) -> (usize, bool) {
    let mut seen = (0, true);
    with_cart_on_spikes(CartKind::Rideable, -1, new_minecarts, |game| {
        game.tick_carts();
        seen = (
            STEPPED_ON.load(Ordering::SeqCst),
            !game.entities.carts.is_empty(),
        );
    });
    seen
}

/// Hosts LAN (mod commands need it) and puts a furnace minecart ahead of the spiked one.
fn furnace_cart_first(game: &mut ServerGame<'_>) {
    host_lan(game);
    game.summon_with_nbt("minecraft:furnace_minecart", [2.5, 64.0, 2.5], "{}")
        .unwrap()
        .expect("summon the furnace minecart");
    // The spiked cart's raw id moves out of the way of the ids summons hand out.
    let mut spiked = game.entities.carts.remove(0);
    spiked.core.id = 900;
    game.entities.carts.push(spiked);
}

/// The spiked cart rolls toward a pig through one tick that breaks it; returns its id and start.
fn cart_rolls_at_pig(game: &mut ServerGame<'_>) -> (u32, Vec3) {
    let i = game.entities.carts.len() - 1;
    game.entities
        .carts
        .update(i, |c| c.core.velocity = Vec3::new(0.3, 0.0, 0.0));
    let (id, from) = (
        game.entities.carts[i].core.id,
        game.entities.carts[i].core.position,
    );
    let pig = game
        .summon_with_nbt("minecraft:pig", [9.7, 64.0, 8.5], "{NoAI:1b}")
        .unwrap()
        .expect("summon the pig");
    assert_ne!(pig, crate::game::commands::Target::Cart(id));
    assert_ne!(pig, crate::game::commands::Target::Mob(id), "its own id");
    game.tick_carts();
    assert!(game.entities.carts.is_empty(), "the stone breaks the cart");
    (id, from)
}

/// The vehicle the pig [`cart_rolls_at_pig`] summoned rides.
fn pig_mount(game: &ServerGame<'_>) -> Option<u32> {
    let pig = game
        .entities
        .mobs
        .iter()
        .find(|m| &*m.kind.id == "minecraft:pig");
    pig.unwrap().extra.mount
}

/// The pig rides the broken cart `id`, which is kept as its tick left it, past `from`.
fn pig_keeps_broken_cart(game: &ServerGame<'_>, id: u32, from: Vec3) {
    assert_eq!(
        pig_mount(game),
        Some(id),
        "the broken cart still picks the pig up"
    );
    use sunrise_gameplay_common::game::entity_memory::RemovedVehicle;
    let Some(RemovedVehicle::Cart(kept)) = game.persist.removed_vehicles.get(&id) else {
        panic!("the cart is kept for the pig");
    };
    assert!(
        kept.core.position.x > from.x && kept.damage > 40.0,
        "the cart is kept as its tick left it: {:?}, damage {}",
        kept.core.position,
        kept.damage
    );
}

/// The burn and extinguish sounds one `tick_carts` played, in order.
fn burn_and_extinguish_order(game: &mut ServerGame<'_>) -> Vec<&'static str> {
    game.start_audio_capture();
    game.tick_carts();
    let sounds = std::mem::take(&mut game.server.pending_sounds);
    game.stop_audio_capture();
    sounds
        .iter()
        .filter_map(|sound| match sound.event.as_str() {
            "minecraft:entity.generic.burn" => Some("burn"),
            "minecraft:entity.generic.extinguish_fire" => Some("extinguish"),
            _ => None,
        })
        .collect()
}

/// A command block minecart at the south end of a powered activator rail, its box reaching into a lava source past the end. It rides out its first ticks with the lava away, until its command has run once (`MinecartCommandBlock.activateMinecart` runs it at most every 4 ticks). Four ticks after that run, the lava is there and the cart has `damage`: each of its tick's two passes hurts it in the lava (`lavaHurt`, 40 each), which breaks it in the same tick, and the command still runs.
fn command_cart_into_lava(game: &mut ServerGame<'_>, damage: f32) {
    let command = |game: &mut ServerGame<'_>, command: &str| {
        assert!(game.as_console(|g| g.run_command(command)), "{command}");
    };
    command(game, "setblock 4 63 4 minecraft:stone");
    command(game, "setblock 5 64 4 minecraft:redstone_block");
    command(game, "setblock 4 64 4 minecraft:activator_rail");
    let state = |game: &mut ServerGame<'_>, name: &str| {
        game.pack.assets.registry.default_state(name).unwrap()
    };
    let (gold, lava, air) = (
        state(game, "minecraft:gold_block"),
        state(game, "minecraft:lava"),
        state(game, "minecraft:air"),
    );
    let nbt = r#"{Command:"setblock 4 70 4 minecraft:gold_block"}"#;
    game.summon_with_nbt("minecraft:command_block_minecart", [4.5, 64.0, 4.6], nbt)
        .unwrap()
        .expect("summon the command block minecart");
    let mut ticks = 0;
    while game.world.block(4, 70, 4) != gold {
        ticks += 1;
        assert!(ticks < 20, "the command runs on the powered rail");
        game.world.game_time += 1;
        game.tick_carts();
    }
    game.world.set(4, 70, 4, air).unwrap();
    for _ in 0..3 {
        game.world.game_time += 1;
        game.tick_carts();
    }
    assert_ne!(game.world.block(4, 70, 4), gold, "not due yet");
    game.world.set(4, 64, 5, lava).unwrap();
    game.entities.carts.update(0, |c| c.damage = damage);
    game.world.game_time += 1;
    game.tick_carts();
    assert!(game.entities.carts.is_empty(), "the lava breaks the cart");
    assert_eq!(
        game.world.block(4, 70, 4),
        gold,
        "the broken cart still runs its command"
    );
}

/// A command block minecart on a powered activator rail whose command takes away the lava source its box reaches. Once its command has run (with no lava there) and four ticks have passed, the lava is put back: the move's pass hurts the cart (40), `activateMinecart` runs the command, which takes the lava away, and the tick's own pass finds none, so the cart survives.
fn command_cart_takes_the_lava_away(game: &mut ServerGame<'_>) {
    let command = |game: &mut ServerGame<'_>, command: &str| {
        assert!(game.as_console(|g| g.run_command(command)), "{command}");
    };
    command(game, "setblock 4 63 4 minecraft:stone");
    command(game, "setblock 5 64 4 minecraft:redstone_block");
    command(game, "setblock 4 64 4 minecraft:activator_rail");
    let (lava, air) = {
        let registry = game.pack.assets.registry;
        (
            registry.default_state("minecraft:lava").unwrap(),
            registry.default_state("minecraft:air").unwrap(),
        )
    };
    let nbt = r#"{Command:"setblock 4 64 5 minecraft:air"}"#;
    game.summon_with_nbt("minecraft:command_block_minecart", [4.5, 64.0, 4.6], nbt)
        .unwrap()
        .expect("summon the command block minecart");
    let ran = |game: &ServerGame<'_>| {
        game.entities.carts[0].command.last_execution == game.world.game_time
    };
    let mut ticks = 0;
    loop {
        ticks += 1;
        assert!(ticks < 20, "the command runs on the powered rail");
        game.world.game_time += 1;
        game.tick_carts();
        if ran(game) {
            break;
        }
    }
    for _ in 0..3 {
        game.world.game_time += 1;
        game.tick_carts();
        assert!(!ran(game), "not due yet");
    }
    game.world.set(4, 64, 5, lava).unwrap();
    game.world.game_time += 1;
    game.tick_carts();
    assert!(ran(game), "the command runs");
    assert_eq!(
        game.world.block(4, 64, 5),
        air,
        "the command took the lava away"
    );
    assert_eq!(
        game.entities.carts.len(),
        1,
        "the tick's own pass finds no lava"
    );
    assert_eq!(
        game.entities.carts[0].damage, 40.0,
        "only the move's pass hurt it"
    );
}

/// An experimental cart near the top of an ascending rail, `damage` taken, rolling up it; lava past the top. Its first track step ends at the top, where its box reaches the lava, whose hurt breaks it; a step on from there would come off the rail and reach the pig the case put past it.
fn new_cart_up_into_lava(game: &mut ServerGame<'_>) {
    with_new_minecarts(game);
    let command = |game: &mut ServerGame<'_>, command: &str| {
        assert!(game.as_console(|g| g.run_command(command)), "{command}");
    };
    command(game, "setblock 5 63 4 minecraft:stone");
    command(game, "setblock 5 64 4 minecraft:rail[shape=ascending_east]");
    command(game, "setblock 6 65 4 minecraft:lava");
    game.summon_with_nbt(
        "minecraft:minecart",
        [5.8, 64.8, 4.5],
        "{Motion:[0.4d,0.0d,0.0d],HasTicked:1b}",
    )
    .unwrap()
    .expect("summon the cart");
    game.entities.carts.update(0, |c| c.damage = 2.0);
    game.tick_carts();
}

#[test]
#[ignore = "daily"]
fn a_minecart_takes_its_block_hurts_in_its_tick() {
    if run_fresh_cases(
        "game::cart_block_hurt_tests::a_minecart_takes_its_block_hurts_in_its_tick",
        CASE,
        &[
            "frozen_minecart_burns_before_it_thaws",
            "broken_cart_takes_no_later_pass",
            "broken_new_cart_takes_no_later_pass",
            "chest_minecart_broken_in_lava_drops_its_loot",
            "broken_spawner_minecart_still_spawns",
            "broken_minecart_still_pushes",
            "broken_minecart_keeps_the_mob_it_picks_up",
            "broken_primed_tnt_minecart_still_explodes",
            "broken_command_block_minecart_still_runs_its_command",
            "command_block_minecart_its_move_breaks_still_runs_its_command",
            "hurt_cart_after_a_hook_removes_an_earlier_cart",
            "broken_cart_row_outlives_a_nested_sweep",
            "new_minecart_picks_up_before_its_hurt_breaks_it",
            "broken_new_minecart_takes_no_later_track_step",
            "tripwire_senses_a_cart_before_lava_breaks_it",
            "command_cart_takes_the_lava_away_before_its_tick_pass",
            "hurt_cart_after_a_vehicle_damage_hook_removes_an_earlier_cart",
            "broken_burning_minecart_in_rain_is_put_out",
            "broken_cart_lava_check_still_ignites",
            "slow_new_minecart_pushes_past_no_never_team",
            "new_minecart_colliding_with_player_pushes_both",
        ],
    ) {
        return;
    }
    match std::env::var(CASE).unwrap_or_default().as_str() {
        // Frozen cart: `applyAndClear` burns, then thaws (extinguish); the second pass breaks it.
        "frozen_minecart_burns_before_it_thaws" => with_cauldron(|game| {
            summon(game, "minecraft:minecart", 64.25, "{TicksFrozen:100}");
            assert_eq!(
                burn_and_extinguish_order(game),
                ["burn", "extinguish", "burn"]
            );
            assert!(game.entities.carts.is_empty(), "the lava breaks the cart");
        }),
        // `OldMinecartBehavior`: `move`'s pass breaks it; `isAffectedByBlocks` skips the tick's.
        "broken_cart_takes_no_later_pass" => {
            assert_eq!(cart_on_spikes(false), (1, false));
        }
        // `NewMinecartBehavior`: a step's first pass breaks the cart, the second finds it removed.
        "broken_new_cart_takes_no_later_pass" => {
            assert_eq!(cart_on_spikes(true), (1, false));
        }
        // Lava breaks a chest cart mid-tick; its removal drops the loot too (`unpackLootTable`).
        "chest_minecart_broken_in_lava_drops_its_loot" => with_cauldron(|game| {
            game.load_server_loot();
            let nbt = r#"{LootTable:"minecraft:chests/simple_dungeon",LootTableSeed:7643L}"#;
            summon(game, "minecraft:chest_minecart", 64.25, nbt);
            assert!(game.entities.carts[0].loot.is_some());
            game.tick_carts();
            assert!(game.entities.carts.is_empty(), "the lava breaks the cart");
            let dropped: Vec<_> = game
                .entities
                .dropped
                .iter()
                .map(|item| item.stack.item.to_string())
                .collect();
            // The cart's own drop is its item (or a minecart and a chest).
            let cart_drop = [
                "minecraft:chest_minecart",
                "minecraft:minecart",
                "minecraft:chest",
            ];
            assert!(
                dropped
                    .iter()
                    .any(|item| !cart_drop.contains(&item.as_str())),
                "the loot table's items drop too: {dropped:?}"
            );
        }),
        // A broken spawner cart still spawns: `MinecartSpawner.tick` has no `isAlive` check.
        "broken_spawner_minecart_still_spawns" => with_cauldron(|game| {
            let [x, y, z] = CAULDRON.map(f64::from);
            game.player = Some(sunrise_sim::motion::PlayerMotion::new(
                game.motion,
                Vec3::new(x + 0.5, y, z + 3.5),
            ));
            let nbt = r#"{SpawnData:{entity:{id:"minecraft:armor_stand"}},Delay:0s,SpawnCount:4s,SpawnRange:1s,RequiredPlayerRange:16s}"#;
            summon(game, "minecraft:spawner_minecart", 64.25, nbt);
            assert_eq!(
                game.entities.carts[0].spawner.as_ref().unwrap().spawn_delay,
                0
            );
            assert!(game.entities.armor_stands.is_empty());
            game.tick_carts();
            assert!(game.entities.carts.is_empty(), "the lava breaks the cart");
            assert!(
                !game.entities.armor_stands.is_empty(),
                "the broken cart's spawner still spawns in its tick"
            );
        }),
        // `pushAndPickupEntities` has no `isAlive` check: the broken `burnt` still pushes `pushed`.
        "broken_minecart_still_pushes" => with_cauldron(|game| {
            let [x, y, z] = CAULDRON.map(f64::from);
            game.summon_with_nbt("minecraft:minecart", [x + 1.5, y + 0.25, z + 0.5], "{}")
                .unwrap()
                .expect("summon the pushed cart");
            summon(game, "minecraft:minecart", 64.25, "{Rotation:[90f,0f]}");
            let pushed = game.entities.carts[0].core.id;
            game.tick_carts();
            assert_eq!(game.entities.carts.len(), 1, "the lava breaks the cart");
            let pushed = game
                .entities
                .carts
                .iter()
                .find(|c| c.core.id == pushed)
                .unwrap();
            assert!(
                pushed.core.velocity.x > 0.0,
                "the broken cart still pushes: {:?}",
                pushed.core.velocity
            );
        }),
        // The broken cart still takes the pig (`startRiding`), which keeps it as the tick left it.
        "broken_minecart_keeps_the_mob_it_picks_up" => {
            with_cart_on_spikes(CartKind::Rideable, -1, false, |game| {
                let (id, from) = cart_rolls_at_pig(game);
                pig_keeps_broken_cart(game, id, from);
            });
        }
        // A `vanilla_game_event` hook on the hurt's `ENTITY_DAMAGE` removes an earlier cart.
        "hurt_cart_after_a_hook_removes_an_earlier_cart" => {
            *KILL_ON.lock().unwrap() = Some("minecraft:entity_damage");
            with_cart_on_spikes(CartKind::Rideable, -1, false, |game| {
                furnace_cart_first(game);
                game.tick_carts();
                assert!(KILL_ON.lock().unwrap().is_none(), "the hook ran");
                assert!(
                    game.entities.carts.is_empty(),
                    "the hook's kill and the stone's hurt"
                );
            });
        }
        // A hook on the broken cart's `ENTITY_DIE` sweeps removals; the cart's row outlives it.
        "broken_cart_row_outlives_a_nested_sweep" => {
            *KILL_ON.lock().unwrap() = Some("minecraft:entity_die");
            with_cart_on_spikes(CartKind::Rideable, -1, false, |game| {
                furnace_cart_first(game);
                let (id, from) = cart_rolls_at_pig(game);
                assert!(KILL_ON.lock().unwrap().is_none(), "the hook ran");
                assert!(
                    game.entities.carts.is_empty(),
                    "the hook kills the furnace cart"
                );
                pig_keeps_broken_cart(game, id, from);
            });
        }
        // `AbstractMinecart.move` picks the pig up before the pass's `stepOn` breaks the cart, which ejects it.
        "new_minecart_picks_up_before_its_hurt_breaks_it" => {
            NOTING.store(true, Ordering::SeqCst);
            with_cart_on_spikes(CartKind::Rideable, -1, true, |game| {
                // Mount hooks are heard only in a served level.
                game.options.dedicated = Some(Vec::new());
                cart_rolls_at_pig(game);
                assert_eq!(pig_mount(game), None, "the broken cart lets the pig out");
            });
            assert_eq!(*NOTED.lock().unwrap(), ["mount", "step_on", "dismount"]);
        }
        // `NewMinecartBehavior.moveAlongTrack` stops at a dead cart: no later step picks the pig up.
        "broken_new_minecart_takes_no_later_track_step" => {
            NOTING.store(true, Ordering::SeqCst);
            with_spiked_stone(|| {
                with_cauldron(|game| {
                    game.summon_with_nbt("minecraft:pig", [7.4, 65.0, 4.5], "{NoAI:1b}")
                        .unwrap()
                        .expect("summon the pig");
                    new_cart_up_into_lava(game);
                    assert!(game.entities.carts.is_empty(), "the lava breaks the cart");
                    assert_eq!(pig_mount(game), None, "the pig stays out");
                });
            });
            assert!(
                !NOTED.lock().unwrap().contains(&"mount"),
                "no later step picks the pig up"
            );
        }
        // `checkInsideBlocks` runs the tripwire's `entityInside` before `applyAndClear`'s lethal lava.
        "tripwire_senses_a_cart_before_lava_breaks_it" => with_cauldron(|game| {
            let [x, y, z] = CAULDRON;
            let command = |game: &mut ServerGame<'_>, command: String| {
                assert!(game.as_console(|g| g.run_command(&command)), "{command}");
            };
            command(
                game,
                format!(
                    "fill {x} {} {z} {} {} {z} minecraft:stone",
                    y - 1,
                    x + 1,
                    y - 1
                ),
            );
            command(
                game,
                format!("setblock {} {y} {z} minecraft:tripwire", x + 1),
            );
            let at = [f64::from(x) + 1.0, f64::from(y) + 0.25, f64::from(z) + 0.5];
            game.summon_with_nbt("minecraft:minecart", at, "{}")
                .unwrap()
                .expect("summon the cart");
            // Taken damage: the lava of its move's own pass breaks it, so pass 2 never runs.
            game.entities.carts.update(0, |c| c.damage = 10.0);
            game.tick_carts();
            assert!(game.entities.carts.is_empty(), "the lava breaks the cart");
            let wire = game.world.block(x + 1, y, z);
            assert_eq!(
                game.prop(wire, "powered").as_deref(),
                Some("true"),
                "the tripwire sensed it"
            );
        }),
        // `activateMinecart` runs the command between the move's pass and the tick's.
        "command_cart_takes_the_lava_away_before_its_tick_pass" => {
            with_cauldron(command_cart_takes_the_lava_away);
        }
        // A `vehicle_damage` hook on the stone's hurt removes an earlier cart; the hurt finds its cart again.
        "hurt_cart_after_a_vehicle_damage_hook_removes_an_earlier_cart" => {
            KILL_ON_DAMAGE.store(true, Ordering::SeqCst);
            with_cart_on_spikes(CartKind::Rideable, -1, false, |game| {
                furnace_cart_first(game);
                game.tick_carts();
                assert!(!KILL_ON_DAMAGE.load(Ordering::SeqCst), "the hook ran");
                assert!(
                    game.entities.carts.is_empty(),
                    "the hook's kill and the stone's hurt"
                );
            });
        }
        // `applyEffectsFromBlocks` ends the pass `stepOn` broke the cart in: rain puts it out.
        "broken_burning_minecart_in_rain_is_put_out" => {
            with_cart_on_spikes(CartKind::Rideable, -1, false, |game| {
                // Plains over the cart: an empty chunk's biome is badlands, which is dry.
                game.install_live_features();
                let plains = world_biomes!(game).id("minecraft:plains");
                let quarts = game.world.layout().height() / 4;
                let chunk = Arc::make_mut(game.world.chunks.get_mut(&(0, 0)).unwrap());
                for (qx, qy, qz) in (1..=3)
                    .flat_map(|x| (0..quarts).map(move |y| (x, y)))
                    .flat_map(|(x, y)| (1..=3).map(move |z| (x, y, z)))
                {
                    chunk.set_biome_cell(qx, qy, qz, plains);
                }
                game.world.weather.raining = true;
                game.world.weather.rain_level = (1.0, 1.0);
                game.entities.carts.update(0, |c| c.fire_ticks = 100);
                let at = game.entities.carts[0].core.position;
                assert!(game.in_rain(at, at.y + 0.7), "it rains on the cart");
                game.start_audio_capture();
                game.tick_carts();
                let sounds = std::mem::take(&mut game.server.pending_sounds);
                game.stop_audio_capture();
                assert!(game.entities.carts.is_empty(), "the stone breaks the cart");
                assert!(
                    sounds
                        .iter()
                        .any(|sound| sound.event == "minecraft:entity.generic.extinguish_fire"),
                    "the rain puts the broken cart out"
                );
            });
        }
        // `NewMinecartBehavior.pushEntities` asks `pushableBy` of a rideable cart at any speed: a `collisionRule never` team keeps two slow carts apart.
        "slow_new_minecart_pushes_past_no_never_team" => with_cauldron(|game| {
            with_new_minecarts(game);
            for command in [
                "fill 1 63 1 6 63 6 minecraft:stone",
                "summon minecraft:minecart 3.5 64 3.5 {Tags:[\"calm\"]}",
                "summon minecraft:minecart 3.8 64 3.5",
                "team add calm",
                "team modify calm collisionRule never",
                "team join calm @e[type=minecraft:minecart,tag=calm]",
            ] {
                assert!(game.as_console(|g| g.run_command(command)), "{command}");
            }
            game.tick_carts();
            let pushes: Vec<_> = game
                .entities
                .carts
                .iter()
                .map(|c| (c.core.velocity.x, c.core.velocity.z))
                .collect();
            assert_eq!(
                pushes,
                [(0.0, 0.0), (0.0, 0.0)],
                "neither cart pushes the other"
            );
        }),
        // `NewMinecartBehavior.pushEntities` pushes an intersecting player and rebounds an empty rideable cart, subject to team rules.
        "new_minecart_colliding_with_player_pushes_both" => with_cauldron(|game| {
            with_new_minecarts(game);
            assert!(game.as_console(|g| g.run_command("fill 1 63 1 8 63 6 minecraft:stone")));
            game.player = Some(sunrise_sim::motion::PlayerMotion::new(
                game.motion,
                Vec3::new(4.6, 64.0, 3.5),
            ));
            assert!(game.as_console(|g| {
                g.run_command("summon minecraft:minecart 3.5 64 3.5 {Motion:[0.6d,0.0d,0.0d]}")
            }));
            game.tick_carts();
            let player_vx = game.player.as_ref().unwrap().velocity.x;
            let cart_vx = game.entities.carts[0].core.velocity.x;
            assert!(
                player_vx > 0.0,
                "moving cart pushes player forward: {player_vx}"
            );
            assert!(cart_vx < 0.0, "empty cart rebounds from player: {cart_vx}");

            for command in [
                "kill @e[type=minecraft:minecart]",
                "team add calm",
                "team modify calm collisionRule never",
                "summon minecraft:minecart 3.5 64 3.5 {Tags:[\"calm\"],Motion:[0.6d,0.0d,0.0d]}",
                "team join calm @e[type=minecraft:minecart,tag=calm]",
            ] {
                assert!(game.as_console(|g| g.run_command(command)), "{command}");
            }
            game.player = Some(sunrise_sim::motion::PlayerMotion::new(
                game.motion,
                Vec3::new(4.6, 64.0, 3.5),
            ));
            game.tick_carts();
            assert_eq!(
                game.player.as_ref().unwrap().velocity.x,
                0.0,
                "collisionRule never keeps the player unpushed"
            );
        }),
        // `AbstractMinecart.tick`'s lava check on a broken cart: `lavaIgnite`, then half the fall.
        "broken_cart_lava_check_still_ignites" => {
            with_cart_on_spikes(CartKind::Rideable, -1, false, |game| {
                let mut c = game.entities.carts[0].clone();
                (c.fire_ticks, c.ticks_frozen, c.fall_distance) = (0, 50, 8.0);
                game.server.broken_cart = Some(crate::game::entity_server::BrokenCart {
                    id: c.core.id,
                    silent: false,
                    kept: true,
                });
                game.broken_cart_lava_hurt(&mut c);
                assert_eq!(
                    (c.fire_ticks, c.ticks_frozen, c.fall_distance),
                    (300, 0, 4.0)
                );
            });
        }
        // A broken fuse-0 TNT cart still explodes: `MinecartTNT.tick` has no `isAlive` check.
        "broken_primed_tnt_minecart_still_explodes" => {
            with_cart_on_spikes(CartKind::Tnt, 0, false, |game| {
                game.start_audio_capture();
                game.tick_carts();
                let sounds = std::mem::take(&mut game.server.pending_sounds);
                game.stop_audio_capture();
                assert!(game.entities.carts.is_empty(), "the stone breaks the cart");
                assert!(
                    sounds
                        .iter()
                        .any(|sound| sound.event == "minecraft:entity.generic.explode"),
                    "the broken cart still explodes"
                );
            });
        }
        // Lava breaks the command cart at tick end, after `activateMinecart` has run its command.
        "broken_command_block_minecart_still_runs_its_command" => {
            with_cauldron(|game| command_cart_into_lava(game, 0.0));
        }
        // Hit for 10, it breaks in `moveAlongTrack`; `activateMinecart` has no `isAlive` check.
        "command_block_minecart_its_move_breaks_still_runs_its_command" => {
            with_cauldron(|game| command_cart_into_lava(game, 10.0));
        }
        case => panic!("unknown case {case:?}"),
    }
}
