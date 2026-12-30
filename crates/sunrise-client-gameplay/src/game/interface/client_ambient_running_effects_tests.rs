//! Client `add_running_effects` tests covering `Entity.spawnSprintParticle` for all client runners.
use super::*;
use crate::game::ClientTurn;
use crate::game::client_side::native_client_session::tests::logged_client;
use crate::game::client_side::remote_client::tick::previous_tests::{add_entity, move_to};
use crate::game::native_entity_refs::tests::{run_fresh_cases, with_game_role_and_facts_client};
use mod_api::{
    AddRunningEffectsEvent, BlockPart, BlockPos, ClientHost, Flow, Hooks, HostSide, ModEntry,
    ParticleKey, ParticleOptions as ModParticle, Registrar, RegistrationContext,
};
use std::sync::{Arc, Mutex};
use sunrise_core::random::LegacyRandom;
use sunrise_gameplay_common::game::execution_role::ExecutionRole;
use sunrise_level::chunk::Chunk;
use sunrise_level::particle_options::ParticleType;
use sunrise_protocol::packets::play;
use sunrise_sim::motion::PlayerMotion;
use sunrise_world::registry::BlockStateId;

/// What the part saw for each runner: its block, the feet block and the runner.
type Calls = Arc<Mutex<Vec<(String, BlockPos, EntityRef)>>>;

/// The window player's own random, which vanilla's crumb offsets come from.
const SEED: i64 = 7;
/// `EntityDimensions.width`'s `f32` 0.6 as `spawnSprintParticle` widens it.
const WIDTH: f32 = 0.6;
/// The window player's feet, and the block under them.
const FEET: [f64; 3] = [8.5, 64.0, 8.5];
const FLOOR: [i32; 3] = [8, 63, 8];

struct Runner {
    calls: Calls,
    marker: ParticleKey,
    /// Ask for the runner's crumb from inside the callback, through its own handle.
    reenter: bool,
    /// Draw the marker particle and drop vanilla's crumb.
    replace: bool,
    /// Optional `(position, velocity)` written to the runner before returning `Flow::Continue`.
    mutate: Option<([f64; 3], [f64; 3])>,
}

#[mod_api::sunrise_part]
impl BlockPart for Runner {
    fn add_running_effects(&self, host: HostSide<'_>, event: &mut AddRunningEffectsEvent) -> Flow {
        let HostSide::Client(host) = host else {
            panic!("expected client runner")
        };
        let id = event.state.block().id(&*host).unwrap().to_owned();
        self.calls
            .lock()
            .unwrap()
            .push((id, event.pos, event.entity));
        // The client level's random is lent to the callback, as for the other block particles.
        event
            .level
            .with_random(host, |random| random.next_int())
            .unwrap();
        if self.reenter {
            assert!(event.entity.sprint_particles(host));
            return Flow::Cancel;
        }
        if let Some((pos, vel)) = self.mutate {
            event.entity.set_pos(host, pos).unwrap();
            event.entity.set_delta_movement(host, vel).unwrap();
            return Flow::Continue;
        }
        if !self.replace {
            return Flow::Continue;
        }
        assert!(host.add_particle(
            &ModParticle::simple(self.marker),
            [FEET[0], FEET[1] + 0.6, FEET[2]],
            [0.0; 3]
        ));
        Flow::Cancel
    }
}

struct Register {
    calls: Calls,
    blocks: &'static [&'static str],
    reenter: bool,
    replace: bool,
    mutate: Option<([f64; 3], [f64; 3])>,
}

#[mod_api::__subscriptions]
impl Hooks for Register {
    fn register(&self, registrar: &mut dyn Registrar, _: &RegistrationContext) {
        let marker = registrar.particle_key("minecraft:heart");
        for name in self.blocks {
            let block = registrar.block_key(name);
            registrar.block_part(
                block,
                Runner {
                    calls: self.calls.clone(),
                    marker,
                    reenter: self.reenter,
                    replace: self.replace,
                    mutate: self.mutate,
                },
            );
        }
    }
}

/// The part on `blocks`, then one client at [`FEET`] over the floor it sets.
fn with_runner(
    blocks: &'static [&'static str],
    reenter: bool,
    replace: bool,
    test: impl FnOnce(&mut crate::game::ClientGame<'_>, &mut ClientTurn, &Calls),
) {
    with_runner_mode(blocks, reenter, replace, None, test);
}

fn with_runner_mode(
    blocks: &'static [&'static str],
    reenter: bool,
    replace: bool,
    mutate: Option<([f64; 3], [f64; 3])>,
    test: impl FnOnce(&mut crate::game::ClientGame<'_>, &mut ClientTurn, &Calls),
) {
    let register = Register {
        calls: Calls::default(),
        blocks,
        reenter,
        replace,
        mutate,
    };
    let calls = register.calls.clone();
    let mods = vec![ModEntry::new("runner", Box::new(register))];
    mod_platform::testing::with_mods(mods.into(), || {
        let root = crate::prepared_test_root::prepared_root(&[]);
        with_game_role_and_facts_client(root, ExecutionRole::Client, None, |game| {
            game.with_here(|game, lp| {
                // The client follows a server, with the window's own player.
                let _server = logged_client(game, lp);
                lp.common
                    .lv
                    .world
                    .chunks
                    .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                lp.common.pl.player.set_live(PlayerMotion::new(
                    game.motion,
                    Vec3::new(FEET[0], FEET[1], FEET[2]),
                ));
                test(game, lp, &calls);
            })
        });
    });
}

/// One client with no mod installed: today's particles, before the hook existed.
fn without_parts(test: impl FnOnce(&mut crate::game::ClientGame<'_>, &mut ClientTurn)) {
    let mods: Vec<ModEntry> = Vec::new();
    mod_platform::testing::with_mods(mods.into(), || {
        let root = crate::prepared_test_root::prepared_root(&[]);
        with_game_role_and_facts_client(root, ExecutionRole::Client, None, |game| {
            game.with_here(|game, lp| {
                let _server = logged_client(game, lp);
                lp.common
                    .lv
                    .world
                    .chunks
                    .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                lp.common.pl.player.set_live(PlayerMotion::new(
                    game.motion,
                    Vec3::new(FEET[0], FEET[1], FEET[2]),
                ));
                test(game, lp);
            })
        });
    });
}

fn set(
    game: &mut crate::game::ClientGame<'_>,
    lp: &mut ClientTurn,
    at: [i32; 3],
    name: &str,
) -> BlockStateId {
    let state = game.pack.assets.registry.default_state(name).unwrap();
    lp.common.lv.world.set(at[0], at[1], at[2], state).unwrap();
    state
}

/// Record what the level is asked for next, and seed the window player's random.
fn arm(game: &mut crate::game::ClientGame<'_>) {
    game.client.particles.0.requested = Some(Vec::new());
    *game.client.particles.0.random() = LegacyRandom::new(SEED);
}

type Requests = Vec<(
    sunrise_level::particle_options::ParticleOptions,
    [f64; 3],
    [f64; 3],
)>;

fn requests(game: &mut crate::game::ClientGame<'_>) -> Requests {
    game.client.particles.0.requested.take().unwrap()
}

/// Vanilla `spawnSprintParticle` crumb at `feet` with `velocity` from `SEED`.
fn vanilla_crumb_at(feet: [f64; 3], velocity: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let mut random = LegacyRandom::new(SEED);
    let (rx, rz) = (random.next_double(), random.next_double());
    let width = f64::from(WIDTH);
    (
        [
            feet[0] + (rx - 0.5) * width,
            feet[1] + 0.1,
            feet[2] + (rz - 0.5) * width,
        ],
        [velocity[0] * -4.0, 1.5, velocity[2] * -4.0],
    )
}

/// Vanilla `spawnSprintParticle` crumb at [`FEET`] standing still from [`SEED`].
fn vanilla_crumb() -> ([f64; 3], [f64; 3]) {
    vanilla_crumb_at(FEET, [0.0; 3])
}

fn mob(
    game: &mut crate::game::ClientGame<'_>,
    lp: &mut ClientTurn,
    kind: &str,
    id: i32,
) -> EntityKey {
    let key = add_entity(game, lp, id, kind);
    move_to(game, key, Vec3::new(FEET[0], FEET[1], FEET[2]));
    key
}
fn rerun_in_child(name: &str) -> bool {
    run_fresh_cases(
        &format!("game::client_side::client_ambient::add_running_effects_tests::{name}"),
        "SUNRISE_ADD_RUNNING_EFFECTS_CHILD",
        &["run"],
    )
}

#[test]
#[ignore = "daily"]
fn a_part_replaces_the_local_players_crumb_and_is_told_its_entity() {
    if rerun_in_child("a_part_replaces_the_local_players_crumb_and_is_told_its_entity") {
        return;
    }
    with_runner(&["minecraft:stone"], false, true, |game, lp, calls| {
        set(game, lp, FLOOR, "minecraft:stone");
        lp.common.pl.player.as_mut().unwrap().sprinting = true;
        arm(game);
        game.sprint_dust(lp);
        let requests = requests(game);
        assert_eq!(
            requests.len(),
            1,
            "the part's own particle is the whole effect"
        );
        assert_eq!(requests[0].0.ty, ParticleType::Heart);
        assert_eq!(requests[0].1, [FEET[0], FEET[1] + 0.6, FEET[2]]);
        let me = game.entity(lp, 7).unwrap();
        assert_eq!(
            *calls.lock().unwrap(),
            [(
                "minecraft:stone".to_owned(),
                BlockPos::new(FLOOR[0], FLOOR[1], FLOOR[2]),
                me
            )],
            "the part is told the sprinting player's own handle"
        );
    });
}

#[test]
#[ignore = "daily"]
fn continue_draws_vanillas_crumb_and_an_invisible_state_still_skips_it() {
    if rerun_in_child("continue_draws_vanillas_crumb_and_an_invisible_state_still_skips_it") {
        return;
    }
    with_runner(
        &["minecraft:stone", "minecraft:barrier"],
        false,
        false,
        |game, lp, calls| {
            lp.common.pl.player.as_mut().unwrap().sprinting = true;
            let (position, velocity) = vanilla_crumb();
            set(game, lp, FLOOR, "minecraft:stone");
            arm(game);
            game.sprint_dust(lp);
            let vanilla = requests(game);
            assert_eq!(vanilla.len(), 1);
            assert_eq!(vanilla[0].0.ty, ParticleType::Block);
            assert_eq!((vanilla[0].1, vanilla[0].2), (position, velocity));

            set(game, lp, FLOOR, "minecraft:barrier");
            arm(game);
            game.sprint_dust(lp);
            assert!(
                requests(game).is_empty(),
                "a continuing part keeps vanilla's invisible-state test"
            );
            assert_eq!(
                calls.lock().unwrap().len(),
                2,
                "the part was asked for both states"
            );
        },
    );
}

#[test]
#[ignore = "daily"]
fn an_invisible_state_is_asked_and_can_be_handled() {
    if rerun_in_child("an_invisible_state_is_asked_and_can_be_handled") {
        return;
    }
    with_runner(&["minecraft:barrier"], false, true, |game, lp, calls| {
        set(game, lp, FLOOR, "minecraft:barrier");
        lp.common.pl.player.as_mut().unwrap().sprinting = true;
        arm(game);
        game.sprint_dust(lp);
        assert_eq!(
            calls.lock().unwrap()[0].0,
            "minecraft:barrier",
            "an invisible state still asks its parts"
        );
        let requests = requests(game);
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].0.ty, ParticleType::Heart);
    });
}

#[test]
#[ignore = "daily"]
fn an_explicit_call_asks_once_and_a_call_inside_it_draws_vanilla() {
    if rerun_in_child("an_explicit_call_asks_once_and_a_call_inside_it_draws_vanilla") {
        return;
    }
    with_runner(&["minecraft:stone"], true, false, |game, lp, calls| {
        set(game, lp, FLOOR, "minecraft:stone");
        arm(game);
        let (position, velocity) = vanilla_crumb();
        let entity = game.entity(lp, 7).unwrap();
        let host: &mut dyn ClientHost = &mut crate::game::client_side::ClientAt {
            g: &mut *game,
            lp: &mut *lp,
        };
        assert!(entity.sprint_particles(host));
        let requests = requests(game);
        assert_eq!(
            requests.len(),
            1,
            "the listener's own call drew vanilla's crumb, and the outer call was cancelled"
        );
        assert_eq!(requests[0].0.ty, ParticleType::Block);
        assert_eq!((requests[0].1, requests[0].2), (position, velocity));
        assert_eq!(
            calls.lock().unwrap().len(),
            1,
            "the listener's own call did not ask the parts again"
        );
    });
}

#[test]
#[ignore = "daily"]
fn a_part_on_another_state_is_not_asked() {
    if rerun_in_child("a_part_on_another_state_is_not_asked") {
        return;
    }
    with_runner(&["minecraft:stone"], false, true, |game, lp, calls| {
        set(game, lp, FLOOR, "minecraft:dirt");
        lp.common.pl.player.as_mut().unwrap().sprinting = true;
        arm(game);
        game.sprint_dust(lp);
        assert!(
            calls.lock().unwrap().is_empty(),
            "a part attached to stone is not asked for dirt"
        );
        let (position, velocity) = vanilla_crumb();
        let requests = requests(game);
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].0.ty, ParticleType::Block);
        assert_eq!((requests[0].1, requests[0].2), (position, velocity));
    });
}

#[test]
#[ignore = "daily"]
fn a_remote_runners_crumb_names_its_own_entity() {
    if rerun_in_child("a_remote_runners_crumb_names_its_own_entity") {
        return;
    }
    with_runner(&["minecraft:stone"], false, true, |game, lp, calls| {
        set(game, lp, FLOOR, "minecraft:stone");
        for (id, kind) in [
            (12, "minecraft:player"),
            (13, "minecraft:cat"),
            (14, "minecraft:rabbit"),
            (15, "minecraft:player"),
            (16, "minecraft:ocelot"),
            (17, "minecraft:cat"),
        ] {
            let key = mob(game, lp, kind, id);
            let runner = lp.common.lv.bodies.mobs.get_mut(key).unwrap();
            runner.extra.spectator = id == 15;
            runner.first_tick = id != 16 && id != 17;
            let store = &mut game.client.replica_store;
            let base = *store.base(key).unwrap();
            let mut work = sunrise_sim::mobs::MobSyncedWork::lend(
                &base,
                store.cold(key).unwrap(),
                store.body(key).unwrap(),
            )
            .unwrap();
            work.set_sprinting(true);
            let mut edit = store.edit();
            work.write_back(
                runner,
                &base,
                &mut edit
                    .synced(sunrise_sim::store::occupant::ClientOccupant(key))
                    .unwrap(),
            );
            let (mut live, _) = edit.turn_view(key).unwrap();
            live.set_in_water(id == 16);
            live.set_in_lava(matches!(id, 13 | 17));
            edit.commit();
        }
        game.tick_remote_entities(lp, true);
        assert!(lp.common.lv.bodies.mobs.iter().all(|(key, m)| {
            let flags = game.client.replica_store.base(key).unwrap().flags;
            use sunrise_sim::store::base::BaseFlags;
            !m.first_tick
                && !flags.contains(BaseFlags::IN_WATER)
                && !flags.contains(BaseFlags::IN_LAVA)
        }));
        arm(game);
        game.sprint_dust(lp);
        let requests = requests(game);
        assert_eq!(requests.len(), 2);
        assert!(requests.iter().all(|r| r.0.ty == ParticleType::Heart));
        let calls = calls.lock().unwrap();
        assert_eq!(
            calls
                .iter()
                .map(|call| call.2.id().get())
                .collect::<Vec<_>>(),
            [12, 13],
            "only the sprinting player and cat kick up dust"
        );
        assert!(calls.iter().all(|call| call.0 == "minecraft:stone"));
    });
}

#[test]
#[ignore = "daily"]
fn no_part_draws_todays_crumb() {
    if rerun_in_child("no_part_draws_todays_crumb") {
        return;
    }
    without_parts(|game, lp| {
        set(game, lp, FLOOR, "minecraft:stone");
        lp.common.pl.player.as_mut().unwrap().sprinting = true;
        arm(game);
        game.sprint_dust(lp);
        let (position, velocity) = vanilla_crumb();
        let requests = requests(game);
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].0.ty, ParticleType::Block);
        assert!(
            requests[0].0.block.is_some(),
            "the block's own sprite and tint"
        );
        assert_eq!((requests[0].1, requests[0].2), (position, velocity));
    });
}

#[test]
#[ignore = "daily"]
fn a_rabbits_hop_asks_with_its_own_entity() {
    if rerun_in_child("a_rabbits_hop_asks_with_its_own_entity") {
        return;
    }
    with_runner(&["minecraft:stone"], false, true, |game, lp, calls| {
        set(game, lp, FLOOR, "minecraft:stone");
        mob(game, lp, "minecraft:rabbit", 12);
        arm(game);
        game.apply_entity_event_packet(lp, play::EntityEvent { id: 12, event: 1 })
            .unwrap();
        let requests = requests(game);
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].0.ty, ParticleType::Heart);
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "minecraft:stone");
        assert_eq!(calls[0].2.id().get(), 12, "the rabbit's own handle");
    });
}

#[test]
#[ignore = "daily"]
fn continuing_part_uses_post_callback_velocity_and_position() {
    if rerun_in_child("continuing_part_uses_post_callback_velocity_and_position") {
        return;
    }
    let moved = [FEET[0] + 0.25, FEET[1] + 0.5, FEET[2] - 0.125];
    let boosted = [0.5, 0.0, -0.25];
    with_runner_mode(
        &["minecraft:stone"],
        false,
        false,
        Some((moved, boosted)),
        |game, lp, calls| {
            set(game, lp, FLOOR, "minecraft:stone");
            let (expected_pos, expected_vel) = vanilla_crumb_at(moved, boosted);

            // Local sprinting player via sprint_dust().
            {
                let player = lp.common.pl.player.as_mut().unwrap();
                player.sprinting = true;
                player.velocity = Vec3::new(0.05, 0.0, 0.05);
            }
            arm(game);
            game.sprint_dust(lp);
            let dust = requests(game);
            assert_eq!(dust.len(), 1);
            assert_eq!(dust[0].0.ty, ParticleType::Block);
            assert_eq!((dust[0].1, dust[0].2), (expected_pos, expected_vel));

            // Explicit entity.sprint_particles(host) also re-reads live position and velocity.
            {
                let player = lp.common.pl.player.as_mut().unwrap();
                player.position = Vec3::new(FEET[0], FEET[1], FEET[2]);
                player.velocity = Vec3::ZERO;
            }
            arm(game);
            let entity = game.entity(lp, 7).unwrap();
            let host: &mut dyn ClientHost = &mut crate::game::client_side::ClientAt {
                g: &mut *game,
                lp: &mut *lp,
            };
            assert!(entity.sprint_particles(host));
            let explicit = requests(game);
            assert_eq!(explicit.len(), 1);
            assert_eq!(explicit[0].0.ty, ParticleType::Block);
            assert_eq!((explicit[0].1, explicit[0].2), (expected_pos, expected_vel));
            assert_eq!(calls.lock().unwrap().len(), 2);
        },
    );
}
