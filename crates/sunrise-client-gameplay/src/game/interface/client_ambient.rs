//! The window's own ambient effects of entities, which a client makes for
//! itself (`level().isClientSide()` branches): endermen's and endermites'
//! portal particles, blazes' smoke and burn, eyes of ender's trail. They run
//! on the game that has the window, following a server, never on
//! a server: nothing of them goes over the network.
use crate::game::ClientGame;
use mod_api::EntityRef;
use sunrise_client::particles::{ParticleEngine, ParticleLevel};
use sunrise_client_gameplay::mob_ambient as ambient;
use sunrise_core::{geometry::Vec3, random::RandomSource};
use sunrise_items::blocks::RenderShape;
use sunrise_level::effects::effect_particle;
use sunrise_level::particle_options::{ParticleOptions, ParticleType};
use sunrise_sim::mobs::MobEvent;
use sunrise_sim::motion::{LAVA, WATER};

/// Live runner inputs sampled after `add_running_effects` returns `Flow::Continue`.
pub(in crate::game::client_side) struct SprintParticleSample {
    pub position: Vec3,
    pub movement: Vec3,
    pub width: f64,
    pub offsets: (f64, f64),
}

impl ClientGame<'_> {
    pub(in crate::game::client_side) fn tick_client_ambient(&mut self) {
        if self.common.options.dedicated.is_some() {
            return;
        }
        // A window simulating the world already runs `WitherBoss.aiStep`.
        // One following a server does not: `Level.addParticle` on the server
        // draws nothing, so the smoke, the powered effect and the charge
        // cloud have to be made here.
        let following = self.client.remote.is_some();
        let mut events = Vec::new();
        let random = self.client.particles.0.level_random();
        for m in self.common.entities.mobs.iter_mut().filter(|m| !m.removed) {
            ambient::client_ai_step(m, &mut events);
            ambient::client_particles(m, random, &mut events);
            if following && m.species() == sunrise_sim::mobs::Species::Wither {
                sunrise_sim::mobs::wither::head_particles(m, random, &mut events);
            }
        }
        for event in events {
            match event {
                MobEvent::ParticleAt { kind, at, velocity } => {
                    if let Some(ty) = ParticleType::from_name(kind) {
                        self.client
                            .particles
                            .0
                            .add(&ParticleOptions::simple(ty), at, velocity);
                    }
                }
                MobEvent::Particles { kind, at, count: 0 } => {
                    if let Some(ty) = ParticleType::from_name(kind) {
                        self.client
                            .particles
                            .0
                            .add(&ParticleOptions::simple(ty), at, [0.0; 3]);
                    }
                }
                MobEvent::ParticleColored {
                    at,
                    color: [r, g, b],
                } => {
                    self.client.particles.0.add(
                        &ParticleOptions::colored(ParticleType::EntityEffect, [r, g, b, 1.0]),
                        at,
                        [0.0; 3],
                    );
                }
                // Each guest of a LAN host makes its own.
                MobEvent::LocalSound(name, at, volume, pitch) => {
                    self.play_audio_unshared(&format!("minecraft:{name}"), Some(at), volume, pitch)
                }
                _ => {}
            }
        }
        self.eye_particles();
        self.panda_effects();
        self.sprint_dust();
        self.effect_swirls();
    }

    /// `Entity.baseTick`'s `spawnSprintParticle` on a client: dust of the
    /// block under a sprinting player's feet streams back from them every
    /// tick, for the window's own player and for the other players it sees.
    fn sprint_dust(&mut self) {
        // Runner feet, support block, optional mob (id + pre-callback velocity), and entity handle.
        let mut runners: Vec<(
            Vec3,
            Option<[i32; 3]>,
            Option<(u32, Vec3)>,
            Option<EntityRef>,
        )> = Vec::new();
        let epoch = self.common.native_lifecycle.epoch();
        // Entity.canSpawnSprintParticle.
        if let Some(p) = self.common.player.as_ref()
            && p.can_spawn_sprint_particle()
            && p.fluid_height(WATER) <= 0.0
            && p.fluid_height(LAVA) <= 0.0
        {
            let support = p.ground.supporting_block.map(|b| [b.x, b.y, b.z]);
            let me = self
                .client
                .remote
                .as_ref()
                .and_then(|r| epoch.map(|epoch| EntityRef::new(epoch, r.entity_id as u32)));
            runners.push((p.position, support, None, me));
        }
        // IronGolem.canSpawnSprintParticle replaces the sprinting test: one
        // tick in five while it moves at all, in water or not, drawn from the
        // golem's own random as its client copy's Entity.baseTick does.
        for m in self.common.entities.mobs.iter_mut() {
            if &*m.kind.id != "minecraft:iron_golem" {
                continue;
            }
            let movement = m.core.position.subtract(m.previous);
            let moving =
                movement.x * movement.x + movement.z * movement.z > f64::from(2.5000003E-7_f32);
            if moving && m.random.next_int_bound(5).unwrap_or(1) == 0 {
                runners.push((
                    m.core.position,
                    None,
                    Some((m.core.id, m.core.velocity)),
                    epoch.map(|epoch| EntityRef::new(epoch, m.core.id)),
                ));
            }
        }
        for m in self.common.entities.mobs.iter() {
            // Another player's fluids aren't known here: none where they stand.
            let feet = [
                m.core.position.x.floor() as i32,
                m.core.position.y.floor() as i32,
                m.core.position.z.floor() as i32,
            ];
            if &*m.kind.id == "minecraft:iron_golem" {
                continue;
            }
            if m.extra.sprinting
                && !m.extra.crouching
                && m.alive()
                && &*m.kind.id == "minecraft:player"
                && self
                    .common
                    .res
                    .facts()
                    .get(self.common.world.block(feet[0], feet[1], feet[2]))
                    .fluid_level
                    == 0
            {
                runners.push((
                    m.core.position,
                    None,
                    Some((m.core.id, m.core.velocity)),
                    epoch.map(|epoch| EntityRef::new(epoch, m.core.id)),
                ));
            }
        }
        for (position, support, mob, entity) in runners {
            self.sprint_particle(position, support, entity, |game| match mob {
                Some((id, before_velocity)) => {
                    let m = game
                        .common
                        .mob_index
                        .get_mut(&mut game.common.entities.mobs, id)?;
                    let movement = if m.core.velocity != before_velocity {
                        m.core.velocity
                    } else {
                        m.core.position.subtract(m.previous)
                    };
                    Some(SprintParticleSample {
                        position: m.core.position,
                        movement,
                        width: f64::from(m.width()),
                        offsets: (m.random.next_double(), m.random.next_double()),
                    })
                }
                None => {
                    let (position, movement, width) = {
                        let p = game.common.player.as_ref()?;
                        (p.position, p.velocity, f64::from(p.dimensions.width))
                    };
                    // Local player has no own client random; particle engine random stands in.
                    let r = game.client.particles.0.random();
                    Some(SprintParticleSample {
                        position,
                        movement,
                        width,
                        offsets: (r.next_double(), r.next_double()),
                    })
                }
            });
        }
    }

    /// Spawn sprint particles when called explicitly by a client mod. A
    /// valid entity returns true even if the block beneath it is invisible.
    /// Returns false for stale, untracked, server-side, or unsupported entities.
    pub(in crate::game) fn entity_sprint_particles(&mut self, entity: EntityRef) -> bool {
        use sunrise_gameplay_common::game::commands_common::Target;
        let Some(target) = self.native_client_entity_target(entity) else {
            return false;
        };
        let Some([x, y, z]) = self.entity_position(entity) else {
            return false;
        };
        if self.entity_delta_movement(entity).is_none()
            || self.entity_bounding_box(entity).is_none()
        {
            return false;
        }
        let support = match target {
            Target::Player => self
                .common
                .player
                .as_ref()
                .and_then(|p| p.ground.supporting_block)
                .map(|p| [p.x, p.y, p.z]),
            Target::Mob(id) => self
                .common
                .mob_index
                .get_mut(&mut self.common.entities.mobs, id)
                .and_then(|m| m.ground.supporting_block)
                .map(|p| [p.x, p.y, p.z]),
            _ => None,
        };
        let mob = match target {
            Target::Mob(id) => Some(id),
            _ => None,
        };
        self.sprint_particle(Vec3::new(x, y, z), support, Some(entity), |game| {
            let [x, y, z] = game.entity_position(entity)?;
            let [vx, vy, vz] = game.entity_delta_movement(entity)?;
            let [min, max] = game.entity_bounding_box(entity)?;
            let random = match mob {
                Some(id) => {
                    &mut game
                        .common
                        .mob_index
                        .get_mut(&mut game.common.entities.mobs, id)?
                        .random
                }
                None => game.client.particles.0.random(),
            };
            Some(SprintParticleSample {
                position: Vec3::new(x, y, z),
                movement: Vec3::new(vx, vy, vz),
                width: max[0] - min[0],
                offsets: (random.next_double(), random.next_double()),
            })
        });
        true
    }

    /// `Entity.spawnSprintParticle`: asks `add_running_effects` before render-shape, then samples live runner state.
    pub(in crate::game::client_side) fn sprint_particle(
        &mut self,
        position: Vec3,
        support: Option<[i32; 3]>,
        entity: Option<EntityRef>,
        sample: impl FnOnce(&mut Self) -> Option<SprintParticleSample>,
    ) {
        let at = self.sprint_particle_pos(position, support);
        let state = self.common.world.block(at[0], at[1], at[2]);
        if self.mod_add_running_effects(state, at, entity) == Some(true) {
            return;
        }
        if self.common.res.facts().get(state).render_shape == RenderShape::Invisible {
            return;
        }
        let Some((sprite, tint)) = self.particle_sprite(state, at) else {
            return;
        };
        let Some(SprintParticleSample {
            position,
            movement,
            width,
            offsets: (rx, rz),
        }) = sample(self)
        else {
            return;
        };
        let mut x = position.x + (rx - 0.5) * width;
        let mut z = position.z + (rz - 0.5) * width;
        // Clamped into the block when the feet are in another column.
        if position.x.floor() as i32 != at[0] {
            x = x.clamp(f64::from(at[0]), f64::from(at[0]) + 1.0);
        }
        if position.z.floor() as i32 != at[2] {
            z = z.clamp(f64::from(at[2]), f64::from(at[2]) + 1.0);
        }
        self.client.particles.0.add(
            &ParticleOptions::block(ParticleType::Block, sprite, tint)
                .with_source(&self.common.res.facts().get(state).name),
            [x, position.y + 0.1, z],
            [movement.x * -4.0, 1.5, movement.z * -4.0],
        );
    }

    /// `LivingEntity.tickEffects` on a client: the swirls around an entity
    /// with visible effects, from the particles its synched data lists. The
    /// window's player has its own effects, a server's mobs and players the
    /// list the server sent, and the mobs and guests of a game in the frame
    /// theirs.
    pub fn effect_swirls(&mut self) {
        // `ITEM_SLIME` and `ITEM_COBWEB` crumbs draw the item's model, which
        // `BreakingItemParticle`'s providers resolve as they spawn: the sprites
        // are kept per type here, and this resolves them once (it returns at
        // once after).
        self.ensure_item_particle_sprites();
        let level = ParticleLevel::new(
            &self.common.world,
            self.common.res.facts(),
            self.common.collision,
        );
        if let Some(p) = self.common.player.as_ref() {
            let effects = &self.common.potions.effects.list;
            let list: Vec<_> = effects
                .iter()
                .filter(|e| e.visible)
                .filter_map(|e| effect_particle(e.id, e.ambient))
                .collect();
            let ambient = effects.iter().filter(|e| e.visible).all(|e| e.ambient);
            let invisible = self.own_invisible();
            let size = (
                f64::from(p.dimensions.width),
                f64::from(p.dimensions.height),
            );
            swirl(
                &mut self.client.particles.0,
                &level,
                p.position,
                size,
                &list,
                ambient,
                invisible,
            );
        }
        for m in self.common.entities.mobs.iter() {
            // A mob with no effects swirls nothing: skipped before its size
            // is worked out, which every mob in a crowded world would pay
            // for (#14053).
            if !m.alive() || (m.extra.effect_particles.is_empty() && m.extra.effects.is_empty()) {
                continue;
            }
            let size = (f64::from(m.width()), f64::from(m.height()));
            let invisible = m.is_invisible();
            if m.extra.effect_particles.is_empty() {
                // A mob of this game: its own effects, visible and not ambient.
                let list: Vec<_> = m
                    .extra
                    .effects
                    .iter()
                    .filter(|e| !m.extra.hidden_effects.contains(&e.id))
                    .filter_map(|e| effect_particle(e.id, m.extra.ambient_effects.contains(&e.id)))
                    .collect();
                swirl(
                    &mut self.client.particles.0,
                    &level,
                    m.core.position,
                    size,
                    &list,
                    false,
                    invisible,
                );
            } else {
                let list = &m.extra.effect_particles;
                let ambient = m.extra.effect_ambient;
                swirl(
                    &mut self.client.particles.0,
                    &level,
                    m.core.position,
                    size,
                    list,
                    ambient,
                    invisible,
                );
            }
        }
    }
}

/// One tick of `LivingEntity.tickEffects`' client branch: a one in four
/// chance (one in fifteen while invisible, a fifth of either when all the
/// effects are ambient) of one of the particles at a random spot of the box.
fn swirl(
    particles: &mut ParticleEngine,
    level: &ParticleLevel<'_>,
    feet: Vec3,
    size: (f64, f64),
    list: &[ParticleOptions],
    ambient: bool,
    invisible: bool,
) {
    if list.is_empty() {
        return;
    }
    let bound = if invisible { 15 } else { 4 } * if ambient { 5 } else { 1 };
    let r = particles.random();
    let Ok(0) = r.next_int_bound(bound) else {
        return;
    };
    // Util.getRandom, then getRandomX(0.5), getRandomY and getRandomZ.
    let pick = r.next_int_bound(list.len() as i32).unwrap_or_default() as usize;
    let x = feet.x + size.0 * (2.0 * r.next_double() - 1.0) * 0.5;
    let y = feet.y + size.1 * r.next_double();
    let z = feet.z + size.0 * (2.0 * r.next_double() - 1.0) * 0.5;
    particles.add_with(Some(level), &list[pick], [x, y, z], [1.0; 3], false, false);
}

use sunrise_gameplay_common::game::tables::WorldTablesExt as _;

use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;

#[cfg(test)]
mod sprint_handle_tests {
    use mod_api::{ClientHost, EntityRef, WorldEpoch};
    use std::sync::Arc;
    use sunrise_core::geometry::Vec3;
    use sunrise_level::chunk::Chunk;
    use sunrise_protocol::connection::Pipe;
    use sunrise_sim::motion::PlayerMotion;

    #[test]
    #[ignore = "daily"]
    fn client_entity_sprint_particles_use_the_local_block_and_reject_stale_handles() {
        super::super::native_entity_refs::tests::with_client_game(|game| {
            let (client, _server) = Pipe::pair();
            game.connect_local(client, "SprintParticleTest").unwrap();
            let remote = game.client.remote.as_mut().unwrap();
            remote.logged_in = true;
            remote.entity_id = 7;
            remote.profile = 42;
            game.player = Some(PlayerMotion::new(game.motion, Vec3::new(0.5, 64.0, 0.5)));
            game.world
                .chunks
                .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            let stone = game
                .pack
                .assets
                .registry
                .default_state("minecraft:stone")
                .unwrap();
            game.world.set(0, 63, 0, stone).unwrap();
            assert_eq!(game.world.block(0, 63, 0), stone);
            assert!(
                game.particle_sprite(stone, [0, 63, 0]).is_some(),
                "stone sprite missing"
            );
            game.client.particles.0.requested = Some(Vec::new());
            use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;
            let entity = game.entity(7).unwrap();
            let host: &mut dyn ClientHost = game;
            assert!(entity.sprint_particles(host));
            let requests = game.client.particles.0.requested.as_ref().unwrap();
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].1[1], 64.1);
            let stale = EntityRef::new(WorldEpoch::new(0), 7);
            assert!(!stale.sprint_particles(game));
            game.client.remote.as_mut().unwrap().logged_in = false;
            assert!(!entity.sprint_particles(game));
            assert_eq!(game.client.particles.0.requested.as_ref().unwrap().len(), 1);
        });
    }
}

#[cfg(test)]
mod add_running_effects_tests {
    //! Client `add_running_effects` tests covering `Entity.spawnSprintParticle` for all client runners.
    use super::*;
    use crate::game::client_side::native_client_session::tests::logged_client;
    use crate::game::native_entity_refs::tests::{
        run_fresh_cases, with_game_role_and_facts_client,
    };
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
    use sunrise_sim::mobs::Mob;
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
        fn add_running_effects(
            &self,
            host: HostSide<'_>,
            event: &mut AddRunningEffectsEvent,
        ) -> Flow {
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
        test: impl FnOnce(&mut crate::game::ClientGame<'_>, &Calls),
    ) {
        with_runner_mode(blocks, reenter, replace, None, test);
    }

    fn with_runner_mode(
        blocks: &'static [&'static str],
        reenter: bool,
        replace: bool,
        mutate: Option<([f64; 3], [f64; 3])>,
        test: impl FnOnce(&mut crate::game::ClientGame<'_>, &Calls),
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
                // The client follows a server, with the window's own player.
                let _server = logged_client(game);
                game.world
                    .chunks
                    .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                game.player = Some(PlayerMotion::new(
                    game.motion,
                    Vec3::new(FEET[0], FEET[1], FEET[2]),
                ));
                test(game, &calls);
            });
        });
    }

    /// One client with no mod installed: today's particles, before the hook existed.
    fn without_parts(test: impl FnOnce(&mut crate::game::ClientGame<'_>)) {
        let mods: Vec<ModEntry> = Vec::new();
        mod_platform::testing::with_mods(mods.into(), || {
            let root = crate::prepared_test_root::prepared_root(&[]);
            with_game_role_and_facts_client(root, ExecutionRole::Client, None, |game| {
                let _server = logged_client(game);
                game.world
                    .chunks
                    .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                game.player = Some(PlayerMotion::new(
                    game.motion,
                    Vec3::new(FEET[0], FEET[1], FEET[2]),
                ));
                test(game);
            });
        });
    }

    fn set(game: &mut crate::game::ClientGame<'_>, at: [i32; 3], name: &str) -> BlockStateId {
        let state = game.pack.assets.registry.default_state(name).unwrap();
        game.world.set(at[0], at[1], at[2], state).unwrap();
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

    fn mob(game: &crate::game::ClientGame<'_>, kind: &str, id: u32, at: [f64; 3]) -> Mob {
        let kind = if kind == "minecraft:player" {
            game.client_res().player_type().clone().unwrap()
        } else {
            game.common.res.mob_types().get(kind).unwrap().clone()
        };
        Mob::new(id, kind, Vec3::new(at[0], at[1], at[2]), 0.0)
    }

    fn fresh(name: &str) -> bool {
        run_fresh_cases(
            &format!("game::client_side::client_ambient::add_running_effects_tests::{name}"),
            "SUNRISE_ADD_RUNNING_EFFECTS_CHILD",
            &["run"],
        )
    }

    #[test]
    #[ignore = "daily"]
    fn a_part_replaces_the_local_players_crumb_and_is_told_its_entity() {
        if fresh("a_part_replaces_the_local_players_crumb_and_is_told_its_entity") {
            return;
        }
        with_runner(&["minecraft:stone"], false, true, |game, calls| {
            set(game, FLOOR, "minecraft:stone");
            game.player.as_mut().unwrap().sprinting = true;
            arm(game);
            game.sprint_dust();
            let requests = requests(game);
            assert_eq!(
                requests.len(),
                1,
                "the part's own particle is the whole effect"
            );
            assert_eq!(requests[0].0.ty, ParticleType::Heart);
            assert_eq!(requests[0].1, [FEET[0], FEET[1] + 0.6, FEET[2]]);
            let me = game.entity(7).unwrap();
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
        if fresh("continue_draws_vanillas_crumb_and_an_invisible_state_still_skips_it") {
            return;
        }
        with_runner(
            &["minecraft:stone", "minecraft:barrier"],
            false,
            false,
            |game, calls| {
                game.player.as_mut().unwrap().sprinting = true;
                let (position, velocity) = vanilla_crumb();
                set(game, FLOOR, "minecraft:stone");
                arm(game);
                game.sprint_dust();
                let vanilla = requests(game);
                assert_eq!(vanilla.len(), 1);
                assert_eq!(vanilla[0].0.ty, ParticleType::Block);
                assert_eq!((vanilla[0].1, vanilla[0].2), (position, velocity));

                set(game, FLOOR, "minecraft:barrier");
                arm(game);
                game.sprint_dust();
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
        if fresh("an_invisible_state_is_asked_and_can_be_handled") {
            return;
        }
        with_runner(&["minecraft:barrier"], false, true, |game, calls| {
            set(game, FLOOR, "minecraft:barrier");
            game.player.as_mut().unwrap().sprinting = true;
            arm(game);
            game.sprint_dust();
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
        if fresh("an_explicit_call_asks_once_and_a_call_inside_it_draws_vanilla") {
            return;
        }
        with_runner(&["minecraft:stone"], true, false, |game, calls| {
            set(game, FLOOR, "minecraft:stone");
            arm(game);
            let (position, velocity) = vanilla_crumb();
            let entity = game.entity(7).unwrap();
            let host: &mut dyn ClientHost = game;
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
        if fresh("a_part_on_another_state_is_not_asked") {
            return;
        }
        with_runner(&["minecraft:stone"], false, true, |game, calls| {
            set(game, FLOOR, "minecraft:dirt");
            game.player.as_mut().unwrap().sprinting = true;
            arm(game);
            game.sprint_dust();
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
        if fresh("a_remote_runners_crumb_names_its_own_entity") {
            return;
        }
        with_runner(&["minecraft:stone"], false, true, |game, calls| {
            set(game, FLOOR, "minecraft:stone");
            let mut runner = mob(game, "minecraft:player", 12, FEET);
            runner.extra.sprinting = true;
            assert!(runner.alive());
            game.common.entities.mobs.push(runner);
            arm(game);
            game.sprint_dust();
            let requests = requests(game);
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].0.ty, ParticleType::Heart);
            let calls = calls.lock().unwrap();
            assert_eq!(calls.len(), 1, "the window's own player is not sprinting");
            assert_eq!(calls[0].0, "minecraft:stone");
            assert_eq!(calls[0].2.id(), 12, "the runner's own handle");
        });
    }

    #[test]
    #[ignore = "daily"]
    fn no_part_draws_todays_crumb() {
        if fresh("no_part_draws_todays_crumb") {
            return;
        }
        without_parts(|game| {
            set(game, FLOOR, "minecraft:stone");
            game.player.as_mut().unwrap().sprinting = true;
            arm(game);
            game.sprint_dust();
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
        if fresh("a_rabbits_hop_asks_with_its_own_entity") {
            return;
        }
        with_runner(&["minecraft:stone"], false, true, |game, calls| {
            set(game, FLOOR, "minecraft:stone");
            let rabbit = mob(game, "minecraft:rabbit", 12, FEET);
            game.common.entities.mobs.push(rabbit);
            arm(game);
            game.apply_entity_event_packet(play::EntityEvent { id: 12, event: 1 })
                .unwrap();
            let requests = requests(game);
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].0.ty, ParticleType::Heart);
            let calls = calls.lock().unwrap();
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0].0, "minecraft:stone");
            assert_eq!(calls[0].2.id(), 12, "the rabbit's own handle");
        });
    }

    #[test]
    #[ignore = "daily"]
    fn continuing_part_uses_post_callback_velocity_and_position() {
        if fresh("continuing_part_uses_post_callback_velocity_and_position") {
            return;
        }
        let moved = [FEET[0] + 0.25, FEET[1] + 0.5, FEET[2] - 0.125];
        let boosted = [0.5, 0.0, -0.25];
        with_runner_mode(
            &["minecraft:stone"],
            false,
            false,
            Some((moved, boosted)),
            |game, calls| {
                set(game, FLOOR, "minecraft:stone");
                let (expected_pos, expected_vel) = vanilla_crumb_at(moved, boosted);

                // Local sprinting player via sprint_dust().
                {
                    let player = game.player.as_mut().unwrap();
                    player.sprinting = true;
                    player.velocity = Vec3::new(0.05, 0.0, 0.05);
                }
                arm(game);
                game.sprint_dust();
                let dust = requests(game);
                assert_eq!(dust.len(), 1);
                assert_eq!(dust[0].0.ty, ParticleType::Block);
                assert_eq!((dust[0].1, dust[0].2), (expected_pos, expected_vel));

                // Explicit entity.sprint_particles(host) also re-reads live position and velocity.
                {
                    let player = game.player.as_mut().unwrap();
                    player.position = Vec3::new(FEET[0], FEET[1], FEET[2]);
                    player.velocity = Vec3::ZERO;
                }
                arm(game);
                let entity = game.entity(7).unwrap();
                let host: &mut dyn ClientHost = game;
                assert!(entity.sprint_particles(host));
                let explicit = requests(game);
                assert_eq!(explicit.len(), 1);
                assert_eq!(explicit[0].0.ty, ParticleType::Block);
                assert_eq!((explicit[0].1, explicit[0].2), (expected_pos, expected_vel));
                assert_eq!(calls.lock().unwrap().len(), 2);
            },
        );
    }
}
