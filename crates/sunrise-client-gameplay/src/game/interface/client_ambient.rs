//! The window's own ambient effects of entities, which a client makes for
//! itself (`level().isClientSide()` branches): endermen's and endermites'
//! portal particles, blazes' smoke and burn, eyes of ender's trail. They run
//! on the game that has the window, following a server, never on
//! a server: nothing of them goes over the network.
use crate::game::ClientGame;
use mod_api::EntityRef;
use sunrise_client::particles::ParticleLevel;
use sunrise_client_gameplay::mob_ambient as ambient;
use sunrise_core::{
    geometry::Vec3,
    random::{EntityRandom, RandomSource},
};
use sunrise_items::blocks::RenderShape;
use sunrise_level::particle_options::{ParticleOptions, ParticleType};
use sunrise_protocol::entity_data::Particle;
use sunrise_sim::mobs::MobEvent;
use sunrise_sim::motion::{LAVA, WATER};

use sunrise_sim::store::entity_store::FamilyBody;
use sunrise_sim::store::key::EntityKey;
use sunrise_sim::store::synced::types::SlotParticles;

/// Live runner inputs sampled after `add_running_effects` returns `Flow::Continue`.
pub(in crate::game::client_side) struct SprintParticleSample {
    pub position: Vec3,
    pub movement: Vec3,
    pub width: f64,
    pub offsets: (f64, f64),
}

impl ClientGame<'_> {
    pub(in crate::game::client_side) fn tick_client_ambient(
        &mut self,
        lp: &mut crate::game::ClientTurn,
    ) {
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
        let store = &self.client.replica_store;
        for (key, m) in lp.common.lv.bodies.mobs.iter_mut() {
            let Some(base) = store.base(key) else {
                continue;
            };
            if base.is_removed() {
                continue;
            }
            let Some(synced) = sunrise_sim::mobs::mob_synced_ref(store, key) else {
                continue;
            };
            let Some(old) = self.client.replicas.old_living(key) else {
                continue;
            };
            ambient::client_ai_step(m, base, old, synced, &mut events);
            ambient::client_particles(m, base, random, &mut events);
            if following && m.species() == sunrise_sim::mobs::Species::Wither {
                sunrise_sim::mobs::wither::head_particles(m, base, synced, random, &mut events);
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
                MobEvent::LocalSound(name, at, volume, pitch) => self.play_audio_unshared(
                    lp,
                    &format!("minecraft:{name}"),
                    Some(at),
                    volume,
                    pitch,
                ),
                _ => {}
            }
        }
        self.eye_particles(lp);
        self.panda_effects(lp);
        self.sprint_dust(lp);
        self.effect_swirls(lp);
    }

    /// `Entity.baseTick` calls `spawnSprintParticle` for the local player and eligible tracked runners.
    fn sprint_dust(&mut self, lp: &mut crate::game::ClientTurn) {
        let mut runners = Vec::new();

        // Entity.canSpawnSprintParticle.
        if let Some(p) = lp.common.pl.player.as_ref()
            && p.can_spawn_sprint_particle()
            && p.fluid_height(WATER) <= 0.0
            && p.fluid_height(LAVA) <= 0.0
        {
            let support = p.ground.supporting_block.map(|b| [b.x, b.y, b.z]);
            let me = self.client.remote.as_ref().map(|r| r.entity_id as u32);
            runners.push((p.position, support, None, me));
        }
        for (key, m) in lp.common.lv.bodies.mobs.iter_mut() {
            if !std::mem::take(&mut m.extra.client_sprint_particle) {
                continue;
            }
            let Some(base) = self
                .client
                .replica_store
                .base(key)
                .filter(|b| !b.is_removed())
            else {
                continue;
            };
            runners.push((
                base.position(),
                m.ground.supporting_block.map(|p| [p.x, p.y, p.z]),
                Some(key),
                Some(base.id.get()),
            ));
        }
        for (position, support, mob, id) in runners {
            let entity = id.and_then(|id| self.entity(lp, id));
            self.sprint_particle(lp, position, support, entity, |game, lp| match mob {
                Some(key) => game.replica_sprint_sample(lp, key),
                None => {
                    let (position, movement, width) = {
                        let p = lp.common.pl.player.as_ref()?;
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

    pub(in crate::game::client_side) fn replica_sprint_sample(
        &self,
        lp: &mut crate::game::ClientTurn,
        key: EntityKey,
    ) -> Option<SprintParticleSample> {
        let base = self
            .client
            .replica_store
            .base(key)
            .filter(|b| !b.is_removed())?;
        let m = lp.common.lv.bodies.mobs.get_mut(key)?;
        Some(SprintParticleSample {
            position: base.position(),
            movement: base.velocity,
            width: f64::from(m.width()),
            offsets: (m.random.next_double(), m.random.next_double()),
        })
    }
    /// Spawn sprint particles when called explicitly by a client mod. A
    /// valid entity returns true even if the block beneath it is invisible.
    /// Returns false for stale, untracked, server-side, or unsupported entities.
    pub(in crate::game) fn entity_sprint_particles(
        &mut self,
        lp: &mut crate::game::ClientTurn,
        entity: EntityRef,
    ) -> bool {
        use sunrise_gameplay_common::game::commands_common::Target;
        let Some(target) = self.native_client_entity_target(lp, entity) else {
            return false;
        };
        let Some([x, y, z]) = self.entity_position(lp, entity) else {
            return false;
        };
        if self.entity_delta_movement(lp, entity).is_none()
            || self.entity_bounding_box(lp, entity).is_none()
        {
            return false;
        }
        let mob = match target {
            Target::Mob(id) => match self.client.replicas.key_by_wire_i32(id as i32) {
                Some(key) => Some(key),
                None => return false,
            },
            _ => None,
        };
        let support = match target {
            Target::Player => lp
                .common
                .pl
                .player
                .as_ref()
                .and_then(|p| p.ground.supporting_block)
                .map(|p| [p.x, p.y, p.z]),
            Target::Mob(_) => mob
                .and_then(|key| lp.common.lv.bodies.mobs.get(key))
                .and_then(|m| m.ground.supporting_block)
                .map(|p| [p.x, p.y, p.z]),
            _ => None,
        };
        self.sprint_particle(lp, Vec3::new(x, y, z), support, Some(entity), |game, lp| {
            let [x, y, z] = game.entity_position(lp, entity)?;
            let [vx, vy, vz] = game.entity_delta_movement(lp, entity)?;
            let [min, max] = game.entity_bounding_box(lp, entity)?;
            let random = match mob {
                Some(key) => &mut lp.common.lv.bodies.mobs.get_mut(key)?.random,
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
        lp: &mut crate::game::ClientTurn,
        position: Vec3,
        support: Option<[i32; 3]>,
        entity: Option<EntityRef>,
        sample: impl FnOnce(&mut Self, &mut crate::game::ClientTurn) -> Option<SprintParticleSample>,
    ) {
        let at = self.sprint_particle_pos(lp, position, support);
        let state = lp.common.lv.world.block(at[0], at[1], at[2]);
        if self.mod_add_running_effects(lp, state, at, entity) == Some(true) {
            return;
        }
        if self.common.res.facts().get(state).render_shape == RenderShape::Invisible {
            return;
        }
        let Some((sprite, tint)) = self.particle_sprite(lp, state, at) else {
            return;
        };
        let Some(SprintParticleSample {
            position,
            movement,
            width,
            offsets: (rx, rz),
        }) = sample(self, lp)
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

    /// `LivingEntity.tickEffects` on a client: each living replica's swirl, from its synced slots 10 and 11.
    pub fn effect_swirls(&mut self, lp: &mut crate::game::ClientTurn) {
        self.ensure_item_particle_sprites(lp);
        let mut drawn: Vec<(Particle, [f64; 3])> = Vec::new();
        let invisible = self.own_invisible(lp);
        if let Some(p) = lp.common.pl.player.as_mut()
            && let Some((local, _)) = self.client.replicas.local()
            && let Some(swirl) = self.client.replica_store.body(local).and_then(|body| {
                let size = || {
                    (
                        f64::from(p.dimensions.width),
                        f64::from(p.dimensions.height),
                    )
                };
                Swirl::of(body, p.position, size, invisible)
            })
            && let Some((pick, at)) = swirl.draw(&mut p.random)
            && let Some(particle) = self.swirl_particle(local, pick)
        {
            drawn.push((particle, at));
        }
        for (key, m) in lp.common.lv.bodies.mobs.iter() {
            let Some(synced) = sunrise_sim::mobs::mob_synced_ref(&self.client.replica_store, key)
            else {
                continue;
            };
            if !synced.alive() {
                continue;
            }
            let invisible = synced.invisible();
            let Some(base) = self.client.replica_store.base(key) else {
                continue;
            };
            let feet = base.position();
            let Some(body) = self.client.replica_store.body(key) else {
                continue;
            };
            let size = || (f64::from(m.width()), f64::from(m.height()));
            let Some(swirl) = Swirl::of(body, feet, size, invisible) else {
                continue;
            };
            let Some(random) = self.client.replica_store.random_mut(key) else {
                continue;
            };
            let Some((pick, at)) = swirl.draw(random) else {
                continue;
            };
            if let Some(particle) = self.swirl_particle(key, pick) {
                drawn.push((particle, at));
            }
        }
        for (particle, at) in drawn {
            let Some(options) = self.received_particle(lp, &particle, at) else {
                continue;
            };
            let level = ParticleLevel::new(
                &lp.common.lv.world,
                self.common.res.facts(),
                self.common.collision,
            );
            self.client
                .particles
                .0
                .add_with(Some(&level), &options, at, [1.0; 3], false, false);
        }
    }

    /// The `pick`th particle of replica `key`'s synced `DATA_EFFECT_PARTICLES`.
    fn swirl_particle(&self, key: EntityKey, pick: usize) -> Option<Particle> {
        let list = self.client.replica_store.body(key)?.effect_particles()?;
        list.0.get(pick).map(|entry| entry.value().0.clone())
    }
}

/// What `LivingEntity.tickEffects`' client branch draws around one entity.
#[derive(Clone, Copy)]
struct Swirl {
    feet: Vec3,
    size: (f64, f64),
    count: usize,
    ambient: bool,
    invisible: bool,
}

impl Swirl {
    /// The swirl of a replica's synced `DATA_EFFECT_PARTICLES` and `DATA_EFFECT_AMBIENCE_ID`; none while no particle is listed.
    fn of(
        body: &FamilyBody,
        feet: Vec3,
        size: impl FnOnce() -> (f64, f64),
        invisible: bool,
    ) -> Option<Self> {
        let count = body.effect_particles().map_or(0, SlotParticles::len);
        if count == 0 {
            return None;
        }
        Some(Self {
            feet,
            size: size(),
            count,
            ambient: body.effect_ambient()?,
            invisible,
        })
    }

    /// One tick on the entity's own `random`: the gate, the particle pick, then the three position draws; the picked index and place when it fires.
    fn draw(&self, r: &mut EntityRandom) -> Option<(usize, [f64; 3])> {
        let Self {
            feet,
            size,
            count,
            ambient,
            invisible,
        } = *self;
        let bound = if invisible { 15 } else { 4 } * if ambient { 5 } else { 1 };
        let Ok(0) = r.next_int_bound(bound) else {
            return None;
        };
        let pick = r.next_int_bound(count as i32).unwrap_or_default() as usize;
        let x = feet.x + size.0 * (2.0 * r.next_double() - 1.0) * 0.5;
        let y = feet.y + size.1 * r.next_double();
        let z = feet.z + size.0 * (2.0 * r.next_double() - 1.0) * 0.5;
        Some((pick, [x, y, z]))
    }
}

#[cfg(test)]
mod effect_swirl_tests {
    use super::Swirl;
    use crate::game::client_side::replicas::ReplicaReceiveTarget;
    use mod_api::{__private::entity_types as vt, EntityId};
    use sunrise_core::{
        LevelKey,
        geometry::{Aabb, Vec3},
        random::{EntityRandom, LegacyRandom, RandomSource},
    };
    use sunrise_protocol::entity_data::{Particle, Particles, Value, serializer};
    use sunrise_sim::store::{
        base::{DEFAULT_MAX_AIR, EntityBase},
        cold::ColdBase,
        entity_store::{EntityStore, FamilyBody, MobBody},
        level_lifetime::LevelLives,
        occupant::ClientOccupant,
        synced::{
            receive::{ReceiveCallbacks, WireSyncedEntry, apply_entity_data},
            types::{Identified, SlotParticle, SlotParticles},
        },
    };

    fn body(ids: &[i32], ambient: bool) -> FamilyBody {
        let list = SlotParticles(
            ids.iter()
                .map(|&id| Identified::fresh(SlotParticle(Particle { id, data: None })))
                .collect(),
        );
        let mob =
            MobBody::for_kind(vt::ZOMBIE).init_effect_particles(Identified::fresh(list), ambient);
        FamilyBody::Mob(mob)
    }

    fn swirl(body: &FamilyBody) -> Option<Swirl> {
        Swirl::of(body, Vec3::new(0.5, 64.0, 0.5), || (0.6, 1.8), false)
    }

    fn fires(seed: i64, bound: i32) -> bool {
        LegacyRandom::new(seed).next_int_bound(bound).unwrap() == 0
    }

    #[test]
    fn the_synced_slots_alone_decide_whether_and_how_the_swirl_draws() {
        assert!(swirl(&body(&[], true)).is_none());
        let seed = (0..).find(|&s| fires(s, 4) && !fires(s, 20)).unwrap();
        let plain = swirl(&body(&[7, 8, 9], false)).unwrap();
        let mut r = EntityRandom::own(LegacyRandom::new(seed));
        let mut twin = LegacyRandom::new(seed);
        assert_eq!(twin.next_int_bound(4).unwrap(), 0);
        let pick = twin.next_int_bound(3).unwrap() as usize;
        let x = 0.5 + 0.6 * (2.0 * twin.next_double() - 1.0) * 0.5;
        let y = 64.0 + 1.8 * twin.next_double();
        let z = 0.5 + 0.6 * (2.0 * twin.next_double() - 1.0) * 0.5;
        assert_eq!(plain.draw(&mut r), Some((pick, [x, y, z])));
        assert_eq!(r.state(), twin.state());
        let ambient = swirl(&body(&[7, 8, 9], true)).unwrap();
        let mut r = EntityRandom::own(LegacyRandom::new(seed));
        let mut twin = LegacyRandom::new(seed);
        assert_ne!(twin.next_int_bound(20).unwrap(), 0);
        assert_eq!(ambient.draw(&mut r), None);
        assert_eq!(r.state(), twin.state());
    }

    #[test]
    fn metadata_only_slots_on_player_replica_drive_the_swirl_and_rng() {
        struct Assigned;
        impl ReceiveCallbacks<ReplicaReceiveTarget<'_>> for Assigned {
            fn on_assign(&mut self, _: &mut ReplicaReceiveTarget<'_>, _: u8) {}
            fn on_batch_end(&mut self, _: &mut ReplicaReceiveTarget<'_>) {}
        }
        let mut store =
            EntityStore::<ClientOccupant>::new(LevelLives::default().open(LevelKey::OVERWORLD));
        let pos = Vec3::new(0.5, 64.0, 0.5);
        let base = EntityBase::new(
            EntityId::new(1).expect("nonzero"),
            vt::PLAYER,
            [0, 0, 0, 1],
            pos,
            DEFAULT_MAX_AIR,
        );
        let bounds = Aabb::new(pos, pos.add_vector(Vec3::new(0.6, 1.8, 0.6)));
        let mut edit = store.edit();
        let key = edit
            .spawn(base, ColdBase::new(), bounds, true)
            .expect("fresh store");
        edit.commit();
        assert!(swirl(store.body(key).expect("player replica")).is_none());
        let list: Particles = [7, 8, 9]
            .into_iter()
            .map(|id| Particle { id, data: None })
            .collect::<Vec<_>>()
            .into();
        let mut target = ReplicaReceiveTarget::new(&mut store, key, vt::PLAYER);
        apply_entity_data(
            &mut target,
            [
                WireSyncedEntry {
                    index: 10,
                    serializer: serializer::PARTICLES,
                    value: Value::Particles(list),
                },
                WireSyncedEntry {
                    index: 11,
                    serializer: serializer::BOOLEAN,
                    value: Value::Bool(false),
                },
            ],
            &mut Assigned,
        )
        .expect("slots 10 and 11 apply");
        let seed = (0..).find(|&s| fires(s, 4) && !fires(s, 20)).unwrap();
        let mut r = EntityRandom::own(LegacyRandom::new(seed));
        let mut twin = LegacyRandom::new(seed);
        assert_eq!(twin.next_int_bound(4).unwrap(), 0);
        let pick = twin.next_int_bound(3).unwrap() as usize;
        let x = 0.5 + 0.6 * (2.0 * twin.next_double() - 1.0) * 0.5;
        let y = 64.0 + 1.8 * twin.next_double();
        let z = 0.5 + 0.6 * (2.0 * twin.next_double() - 1.0) * 0.5;
        assert_eq!(
            swirl(store.body(key).expect("player replica"))
                .expect("nonempty slot 10")
                .draw(&mut r),
            Some((pick, [x, y, z]))
        );
        assert_eq!(r.state(), twin.state());
        let mut target = ReplicaReceiveTarget::new(&mut store, key, vt::PLAYER);
        apply_entity_data(
            &mut target,
            [WireSyncedEntry {
                index: 11,
                serializer: serializer::BOOLEAN,
                value: Value::Bool(true),
            }],
            &mut Assigned,
        )
        .expect("slot 11 applies");
        let mut r = EntityRandom::own(LegacyRandom::new(seed));
        let mut twin = LegacyRandom::new(seed);
        assert_ne!(twin.next_int_bound(20).unwrap(), 0);
        assert_eq!(
            swirl(store.body(key).expect("player replica"))
                .expect("ambient slot 10")
                .draw(&mut r),
            None
        );
        assert_eq!(r.state(), twin.state());
        let mut target = ReplicaReceiveTarget::new(&mut store, key, vt::PLAYER);
        apply_entity_data(
            &mut target,
            [WireSyncedEntry {
                index: 10,
                serializer: serializer::PARTICLES,
                value: Value::Particles(Particles::new()),
            }],
            &mut Assigned,
        )
        .expect("empty slot 10 applies");
        assert!(swirl(store.body(key).expect("player replica")).is_none());
    }
}

use sunrise_gameplay_common::game::tables::WorldTablesExt as _;

use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;

#[cfg(test)]
mod sprint_handle_tests {
    use mod_api::{ClientHost, EntityId, EntityRef, Incarnation, WorldEpoch};
    use std::sync::Arc;
    use sunrise_core::geometry::Vec3;
    use sunrise_level::chunk::Chunk;
    use sunrise_sim::motion::PlayerMotion;

    #[test]
    #[ignore = "daily"]
    fn client_entity_sprint_particles_use_the_local_block_and_reject_stale_handles() {
        super::super::native_entity_refs::tests::with_client_game(|game| {
            game.with_here(|game, lp| {
            let _server = super::super::native_client_session::tests::logged_client(game, lp);
            lp.common.pl.player.set_live(PlayerMotion::new(
                game.motion,
                Vec3::new(0.5, 64.0, 0.5),
            ));
            lp.common
                .lv
                .world
                .chunks
                .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            let stone = game
                .pack
                .assets
                .registry
                .default_state("minecraft:stone")
                .unwrap();
            lp.common.lv.world.set(0, 63, 0, stone).unwrap();
            assert_eq!(lp.common.lv.world.block(0, 63, 0), stone);
            assert!(
                game.particle_sprite(lp, stone, [0, 63, 0]).is_some(),
                "stone sprite missing"
            );
            game.client.particles.0.requested = Some(Vec::new());
            use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;
            let entity = game.entity(lp, 7).unwrap();
            let host: &mut dyn ClientHost = &mut crate::game::client_side::ClientAt { g: &mut *game, lp: &mut *lp };
            assert!(entity.sprint_particles(host));
            let requests = game.client.particles.0.requested.as_ref().unwrap();
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].1[1], 64.1);
            let stale = EntityRef::new(WorldEpoch::new(0), EntityId::new(7).unwrap(), Incarnation::ENTITY);
            assert!(!stale.sprint_particles(&mut crate::game::client_side::ClientAt { g: &mut *game, lp: &mut *lp }));
            game.client.remote.as_mut().unwrap().logged_in = false;
            assert!(!entity.sprint_particles(&mut crate::game::client_side::ClientAt { g: &mut *game, lp: &mut *lp }));
            assert_eq!(game.client.particles.0.requested.as_ref().unwrap().len(), 1);
        })
        });
    }
}

#[cfg(test)]
mod add_running_effects_tests {
    //! Client `add_running_effects` tests covering `Entity.spawnSprintParticle` for all client runners.
    use super::*;
    use crate::game::ClientTurn;
    use crate::game::client_side::native_client_session::tests::logged_client;
    use crate::game::client_side::remote_client::tick::previous_tests::{add_entity, move_to};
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
        if fresh("continue_draws_vanillas_crumb_and_an_invisible_state_still_skips_it") {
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
        if fresh("an_invisible_state_is_asked_and_can_be_handled") {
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
        if fresh("an_explicit_call_asks_once_and_a_call_inside_it_draws_vanilla") {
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
        if fresh("a_part_on_another_state_is_not_asked") {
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
        if fresh("a_remote_runners_crumb_names_its_own_entity") {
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
        if fresh("no_part_draws_todays_crumb") {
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
        if fresh("a_rabbits_hop_asks_with_its_own_entity") {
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
}
