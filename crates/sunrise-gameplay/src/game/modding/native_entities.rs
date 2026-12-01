//! Entities for native server mods (docs/modding/src/how-to/native-mods.md, "Entities"): spawn
//! any entity from its compound as `/summon` does through [`LevelRef::summon`], and move, show or remove
//! the entities Sunrise keeps without simulating them (displays, markers,
//! interactions); `native_display_refs.rs` poses displays.
use super::commands::Target;
#[cfg(test)]
use super::commands::{data::summon_position_ok, place_summoned};
use crate::game::server_side::lan_entities::candidate_entity_id;
use mod_api::{EntityRef, LevelRef, LevelWriteError};
use sunrise_core::geometry::Vec3;
use sunrise_core::nbt::Compound;
#[cfg(test)]
use sunrise_core::nbt::Tag;
use sunrise_gameplay_common::game::commands_common::target_id;
use sunrise_gameplay_common::game::native_hooks::entity_leave_level::GameHooks as _;

/// The id of a summoned stack's root: its command target's, else `first`,
/// the first id handed out, when an entity no command target stands for
/// (`live`) holds it.
fn root_id(target: Option<Target>, first: u32, live: impl Fn(u32) -> bool) -> Option<u32> {
    match target {
        Some(t) => target_id(t),
        None => live(first).then_some(first),
    }
}

impl crate::game::ServerGame<'_> {
    /// Spawns an entity of `kind` (`minecraft:item_display`) at `pos` in the
    /// server level `level` names from `nbt` (its compound, as `/summon
    /// <kind> <pos> <nbt>` takes it; passengers included): its [`EntityRef`].
    /// Routes parked dimensions by handle and refuses with
    /// [`LevelWriteError::InTransaction`] when summoning into a parked level
    /// while a Host transaction is open. Returns `Ok(None)` for a position
    /// outside `/summon`'s bounds, a chunk that isn't loaded, a kind Sunrise
    /// can't load, one a mod kept out (`native_entity_join_level`), or with
    /// entity ids exhausted. Inside a transaction the handle comes back at
    /// once: a join a mod cancels at the root commit leaves its handle stale.
    pub fn level_summon(
        &mut self,
        level: LevelRef,
        kind: &str,
        pos: [f64; 3],
        nbt: Compound,
    ) -> Result<Option<EntityRef>, LevelWriteError> {
        self.with_server_level_mut(
            level,
            LevelWriteError::Unavailable,
            LevelWriteError::Stale,
            Some(LevelWriteError::InTransaction),
            |game| {
                let epoch = game
                    .common
                    .native_lifecycle
                    .epoch()
                    .ok_or(LevelWriteError::Unavailable)?;
                if game.entity_ids_exhausted() {
                    return Ok(None);
                }
                let chunk = ((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4);
                if !game.common.world.chunks.contains_key(&chunk) {
                    return Ok(None);
                }
                let first = candidate_entity_id(game.server.next_entity);
                let deferred = (
                    game.common.entities.tnts.len(),
                    game.common.entities.falling.len(),
                    game.common.entities.rockets.len(),
                );
                let Ok(target) = game.summon_from_compound(kind, pos, nbt) else {
                    return Ok(None);
                };
                // These roots take their id as they load, and a rocket has no command
                // Target variant. Select the newly appended root, never an older waiting entity.
                let root = match kind {
                    "minecraft:tnt" if deferred.0 < game.common.entities.tnts.len() => {
                        Some(super::entity_residency::assign_resident_core_id!(
                            game.common.entities.tnts,
                            deferred.0,
                            e,
                            &mut game.server.next_entity,
                            None
                        ))
                    }
                    "minecraft:falling_block"
                        if deferred.1 < game.common.entities.falling.len() =>
                    {
                        Some(super::entity_residency::assign_resident_core_id!(
                            game.common.entities.falling,
                            deferred.1,
                            f,
                            &mut game.server.next_entity,
                            Some(&f.attachment_lifetime)
                        ))
                    }
                    "minecraft:firework_rocket"
                        if deferred.2 < game.common.entities.rockets.len() =>
                    {
                        Some(super::entity_residency::assign_resident_core_id!(
                            game.common.entities.rockets,
                            deferred.2,
                            e,
                            &mut game.server.next_entity,
                            None
                        ))
                    }
                    _ => None,
                };
                // Otherwise the root is the first entity spawned, also for kinds no
                // command target stands for (experience orbs, end crystals, cushions). An id handed out to an
                // entity a mod then kept out is not given back, so the root must be
                // there.
                let id = root.or_else(|| {
                    root_id(target, first, |id| {
                        game.common.entities.orbs.iter().any(|o| o.core.id == id)
                            || game.common.entities.crystals.iter().any(|c| c.id == id)
                            || game.common.entities.cushions.iter().any(|c| c.id == id)
                    })
                });
                Ok(id.map(|id| EntityRef::new(epoch, id)))
            },
        )
    }
}

/// The entities the walk does not hold: Sunrise keeps these in lists of their own.
#[derive(Clone, Copy)]
enum Apart {
    Crystal(usize),
    Cushion(usize),
    Painting(usize),
    Frame(usize),
    Other(usize),
    Dragon,
}

/// One entity a mod is told of: in the walk, or apart from it.
#[derive(Clone, Copy)]
enum Slot {
    Walk(super::entity::EntityHandle),
    Apart(Apart),
}

fn locate_walk_list<
    T: super::entity::Entity + sunrise_sim::join_seq::Joined,
    const DIRECT: bool,
>(
    list: &sunrise_sim::join_seq::JoinList<T, DIRECT>,
    id: u32,
    join: sunrise_sim::join_seq::JoinSeq,
    hint: Option<usize>,
) -> Option<usize> {
    if let Some(i) = hint
        && let Some(entity) = list.get(i)
        && entity.id() == id
        && entity.join_seq() == join
    {
        return Some(i);
    }
    let i = list.locate(join)?;
    let entity = &list[i];
    (entity.id() == id && entity.join_seq() == join).then_some(i)
}

fn locate_apart_list<T: sunrise_sim::join_seq::Joined>(
    list: &sunrise_sim::join_seq::JoinList<T>,
    id: u32,
    join: sunrise_sim::join_seq::JoinSeq,
    hint: Option<usize>,
    entity_id: impl Fn(&T) -> u32,
) -> Option<usize> {
    if let Some(i) = hint
        && let Some(entity) = list.get(i)
        && entity_id(entity) == id
        && entity.join_seq() == join
    {
        return Some(i);
    }
    let i = list.locate(join)?;
    let entity = &list[i];
    (entity_id(entity) == id && entity.join_seq() == join).then_some(i)
}

fn locate_other_slot(
    list: &sunrise_sim::join_seq::ResidentList<super::commands::OtherEntity>,
    id: u32,
    join: sunrise_sim::join_seq::JoinSeq,
    hint: Option<usize>,
) -> Option<usize> {
    if let Some(i) = hint
        && let Some(entity) = list.get(i)
        && entity.id == id
        && entity.join == join
        && !entity.is_quarantined()
    {
        return Some(i);
    }
    let i = list.locate(join)?;
    let entity = &list[i];
    (entity.id == id && entity.join == join && !entity.is_quarantined()).then_some(i)
}

/// Entities joining and leaving the level (`native_entity_join_level`,
/// `native_entity_leave_level`), for every kind in the entity walk and the
/// families kept apart from it. Kept out of `native_hooks.rs`, whose lines may not hold macros.
impl crate::game::ServerGame<'_> {
    /// Whether an entity may have joined since the last announcement. A join
    /// in another level may cause one harmless walk of this level.
    fn joins_pending(&self) -> bool {
        sunrise_sim::join_seq::JoinSeq::latest() > self.common.persist.joined_seq
    }
    /// Tells `native_entity_join_level` once for every entity added since the
    /// last call, of any kind, in insertion order. A mod that cancels takes
    /// the entity back out here,
    /// before it ticks again, and `/summon` of it fails (`joins_canceled`).
    /// `loaded_from_disk` is for the entities that came with a chunk. Returns
    /// whether `watch` (an id, or 0) is still in the level. Walks the lists
    /// with static dispatch and allocates nothing but the kind name of an
    /// entity it announces; nothing runs when no mod is loaded, on a client
    /// of a server (which tells nothing), or when nothing is new.
    /// Inside a transaction open in this level, construction is still told now, and the join
    /// at its root commit (`transactions/entities.rs`), with this call's `loaded_from_disk`, in
    /// insertion order and before the transaction's removals take effect; the entity is kept
    /// until then. The same holds for a call a listener makes while that commit is told: its
    /// joins are told after the batch being told. A `through` is the commit's own flush of one
    /// batch, never held.
    pub fn native_joins_flush(&mut self, loaded_from_disk: bool, watch: u32) -> bool {
        self.flush_joins(loaded_from_disk, watch, &[], None)
    }

    /// `addFreshEntity` at a call site that has a specific new row. It does not wait
    /// for an unrelated item still being decided by `item_toss`. The level's journal
    /// can hold the join, but construction still happens at the call.
    pub(in crate::game) fn announce_fresh_join(
        &mut self,
        handle: super::entity::EntityHandle,
        id: u32,
    ) -> bool {
        if !self.common.is_logical_server() || mod_api::__private::mods().is_empty() {
            return true;
        }
        if self.common.hold_announcement(
            sunrise_gameplay_common::game::transactions::entities::Announcement::FreshJoin {
                handle,
                id,
            },
        ) {
            let kind = self
                .slot_kind_and_position(Slot::Walk(handle))
                .0
                .into_owned();
            self.construct_joining(id, &kind);
            return true;
        }
        self.admit_fresh_join(handle, id)
    }

    /// Admit one fresh row now, either synchronously or when its journal is told.
    pub(in crate::game) fn admit_fresh_join(
        &mut self,
        handle: super::entity::EntityHandle,
        id: u32,
    ) -> bool {
        if self.join_was_announced(id) {
            return true;
        }
        let Some(handle) = self.refresh_entity_handle(id, handle) else {
            return false;
        };
        use sunrise_sim::join_seq::Joined as _;
        let seq = super::entity::with_entity!(self, handle, e => e.join_seq());
        if seq > self.common.persist.joined_seq {
            self.common.persist.admitted_joins.push((seq, id));
        }
        self.common.native_lifecycle.admitting_joins.push(id);
        let kept = self.admit_join(Slot::Walk(handle), id, seq, false);
        self.common.native_lifecycle.admitting_joins.pop();
        kept
    }
    /// [`Self::native_joins_flush`], never announcing the entities `removed` names and, with a
    /// `through`, none that joined after it: a root commit's, for the entities its transaction
    /// added and removed, each held flush keeping its own `loaded_from_disk`.
    pub(in crate::game::server_side) fn flush_joins(
        &mut self,
        loaded_from_disk: bool,
        watch: u32,
        removed: &[u32],
        through: Option<sunrise_sim::join_seq::JoinSeq>,
    ) -> bool {
        if !self.common.is_logical_server()
            || mod_api::__private::mods().is_empty()
            || !self.joins_pending()
        {
            return true;
        }
        self.assign_pending_join_ids();
        // Drain newly installed/spawned identities before sampling `JoinSeq::latest()`
        // so residency admission sequence numbers are included in `observed`/`through`.
        self.common.resident_entities.table.borrow_mut().drain();
        // Read before this call's own announcement is held: it reaches the entities to construct.
        let held_before = self.common.held_joins_through();
        if through.is_none()
            && self.common.hold_announcement(
                sunrise_gameplay_common::game::transactions::entities::Announcement::Joins {
                    loaded_from_disk,
                    through: sunrise_sim::join_seq::JoinSeq::latest(),
                },
            )
        {
            self.construct_held_join_batch(held_before);
            return true;
        }
        let dim = self.common.dim.key();
        let latest = sunrise_sim::join_seq::JoinSeq::latest();
        let observed = through.map_or(latest, |through| through.min(latest));
        let canceled_before = self.common.persist.joins_canceled;
        let mut saw_watch = false;
        let mut kept = true;
        while let Some((slot, id, seq)) =
            self.next_unannounced(self.common.persist.joined_seq, removed, through)
        {
            self.common.persist.joined_seq = seq;
            self.common
                .resident_entities
                .table
                .borrow_mut()
                .prune_pending_joins(dim, seq);
            if id == watch {
                saw_watch = true;
            }
            if !self.admit_join(slot, id, seq, loaded_from_disk) && id == watch {
                kept = false;
            }
        }
        // A listener during an earlier entity's join can trigger a nested `native_joins_flush(_, 0)`
        // that cancels `watch` before the outer loop reaches it.
        if watch != 0
            && kept
            && !saw_watch
            && self.common.persist.joins_canceled != canceled_before
            && matches!(
                self.server_resident_entity(watch),
                sunrise_sim::join_seq::residency::table::EntityLookup::Missing
            )
        {
            kept = false;
        }
        // A held toss is not past yet: the mark stays before it.
        if self.common.native_lifecycle.held_joins.is_empty() {
            let ceiling = if through.is_none() && !self.has_unchecked_pending_ids() {
                sunrise_sim::join_seq::JoinSeq::latest()
            } else {
                observed
            };
            self.common.persist.joined_seq = self.common.persist.joined_seq.max(ceiling);
            self.common
                .resident_entities
                .table
                .borrow_mut()
                .prune_pending_joins(dim, self.common.persist.joined_seq);
        }
        self.common
            .persist
            .admitted_joins
            .retain(|&(seq, _)| seq > self.common.persist.joined_seq);
        kept
    }

    #[inline(always)]
    fn construct_held_join_batch(&mut self, held_before: sunrise_sim::join_seq::JoinSeq) {
        // A held toss may have stopped construction before the prior batch ceiling.
        let mut mark = self.common.persist.joined_seq;
        if self.common.native_lifecycle.held_joins.is_empty() {
            mark = mark.max(held_before);
        }
        while let Some((slot, id, seq)) = self.next_unannounced(mark, &[], None) {
            mark = seq;
            let kind = self.slot_kind_and_position(slot).0.into_owned();
            self.construct_joining(id, &kind);
        }
    }

    /// The shared `PersistentEntitySectionManager.addEntity` boundary, for a fresh
    /// row or for a row waiting in a batch. NeoForge asks `EntityJoinLevelEvent`
    /// before filing the entity in its section.
    fn admit_join(
        &mut self,
        slot: Slot,
        id: u32,
        join: sunrise_sim::join_seq::JoinSeq,
        loaded_from_disk: bool,
    ) -> bool {
        let (kind, at) = self.slot_kind_and_position(slot);
        let kind = kind.into_owned();
        let mut canceled = false;
        let dimension = self.common.dim.id();
        #[cfg(any(test, feature = "state-digest"))]
        self.common.native_lifecycle.membership_admissions.push(id);
        let admission = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.construct_joining(id, &kind);
            #[cfg(test)]
            super::resident_walk_tests::probe_batch_admission(self, id);
            // No lifecycle epoch means no mod is loaded to hear it.
            if let Some(epoch) = self.common.native_lifecycle.epoch() {
                self.native_entity_join_level(
                    dimension,
                    &kind,
                    [at.x, at.y, at.z],
                    loaded_from_disk,
                    mod_api::EntityRef::new(epoch, id),
                    &mut canceled,
                );
            }
            #[cfg(any(test, feature = "test-support"))]
            {
                use super::pending_births::escaping_fault::{self, At};
                escaping_fault::reach(At::Admission, id);
            }
        }));
        #[cfg(any(test, feature = "state-digest"))]
        self.common.native_lifecycle.membership_admissions.pop();
        let spawn = self
            .common
            .native_lifecycle
            .pending_item_spawns
            .iter()
            .position(|entry| entry.0 == id)
            .map(|index| {
                self.common
                    .native_lifecycle
                    .pending_item_spawns
                    .remove(index)
            });
        if canceled || admission.is_err() {
            self.retire_refused_join(slot, id, join, &admission);
            if let Err(payload) = admission {
                std::panic::resume_unwind(payload);
            }
            self.common.persist.joins_canceled += 1;
            return false;
        }
        if self.refresh_join_slot(id, join, slot).is_some() {
            // A teleported candidate already went through admission in its destination.
            self.file_admitted_join(id, kind, at);
            if let Some((id, item, count, position)) = spawn {
                self.native_item_spawn(id, &item, count, position);
            }
        }
        true
    }

    #[inline(always)]
    fn file_admitted_join(&mut self, id: u32, kind: String, at: Vec3) {
        self.remember_join(id, kind);
        self.entity_section_joined(id, [at.x, at.y, at.z]);
    }

    /// `Entity.<init>` comes before `addFreshEntity`: an entity that started on a path that
    /// doesn't tell it (`entity_initialization.rs`) is told here.
    fn construct_joining(&mut self, id: u32, kind: &str) {
        self.initialize_entity(mod_api::Holder::Entity(id), kind);
        // Constructor writes were canonical but unbound before insertion.
        // The real lifetime is now resident, before join listeners query it.
        if self
            .common
            .entity_attachments
            .get(&id)
            .is_some_and(|map| map.has_index_entries())
            && let Err(error) = self.bind_resident_entity_attachments(id)
        {
            log::warn!("constructor attachment binding failed for entity {id}: {error:?}");
        }
    }

    pub fn assign_pending_join_ids(&mut self) {
        self.publish_pending_dragon_id();
        if !self.common.entities.crystals.is_empty()
            && self.common.persist.pending_id_stamps[0]
                != Some(self.common.entities.crystals.stamp())
        {
            self.assign_resident_crystal_ids();
            self.common.persist.pending_id_stamps[0] = Some(self.common.entities.crystals.stamp());
        }
        use super::entity_residency::assign_resident_core_ids;
        macro_rules! assign_if_changed {
            ($slot:expr, $list:expr, $entity:ident, $lifetime:expr) => {
                if !$list.is_empty()
                    && self.common.persist.pending_id_stamps[$slot] != Some($list.stamp())
                {
                    assign_resident_core_ids!(
                        $list,
                        $entity,
                        &mut self.server.next_entity,
                        $lifetime
                    );
                    self.common.persist.pending_id_stamps[$slot] = Some($list.stamp());
                }
            };
        }
        assign_if_changed!(1, self.common.entities.tnts, t, None);
        assign_if_changed!(
            2,
            self.common.entities.falling,
            f,
            Some(&f.attachment_lifetime)
        );
        assign_if_changed!(
            3,
            self.common.entities.projectiles,
            p,
            Some(&p.attachment_lifetime)
        );
        assign_if_changed!(4, self.common.entities.tridents, t, None);
        assign_if_changed!(5, self.common.entities.rockets, r, None);
    }

    #[inline(always)]
    fn has_unchecked_pending_ids(&self) -> bool {
        self.common
            .entities
            .dragon
            .as_ref()
            .is_some_and(|d| d.id == 0)
            || (!self.common.entities.crystals.is_empty()
                && self.common.persist.pending_id_stamps[0]
                    != Some(self.common.entities.crystals.stamp()))
            || (!self.common.entities.tnts.is_empty()
                && self.common.persist.pending_id_stamps[1]
                    != Some(self.common.entities.tnts.stamp()))
            || (!self.common.entities.falling.is_empty()
                && self.common.persist.pending_id_stamps[2]
                    != Some(self.common.entities.falling.stamp()))
            || (!self.common.entities.projectiles.is_empty()
                && self.common.persist.pending_id_stamps[3]
                    != Some(self.common.entities.projectiles.stamp()))
            || (!self.common.entities.tridents.is_empty()
                && self.common.persist.pending_id_stamps[4]
                    != Some(self.common.entities.tridents.stamp()))
            || (!self.common.entities.rockets.is_empty()
                && self.common.persist.pending_id_stamps[5]
                    != Some(self.common.entities.rockets.stamp()))
    }

    #[inline(always)]
    fn is_pending_removal(&self, id: u32) -> bool {
        (!self.common.persist.removals.is_empty()
            && self
                .common
                .persist
                .removals
                .iter()
                .any(|target| target_id(*target) == Some(id)))
            || (!self.common.persist.destroying_vehicles.is_empty()
                && self
                    .common
                    .persist
                    .destroying_vehicles
                    .iter()
                    .any(|target| target_id(*target) == Some(id)))
    }

    /// Resolve a pending residency location in its one named family, checking both
    /// `id` and `join` so a stale identity can never target a replacement at the same slot.
    fn locate_join_slot(
        &self,
        location: sunrise_sim::join_seq::residency::table::Location,
        id: u32,
    ) -> Option<Slot> {
        use super::entity::EntityHandle;
        use sunrise_sim::join_seq::residency::Kind;
        let join = location.join;
        match location.owner.kind {
            Kind::Mob => locate_walk_list(&self.common.entities.mobs, id, join, None)
                .map(|i| Slot::Walk(EntityHandle::Mob(i))),
            Kind::Item => locate_walk_list(&self.common.entities.dropped, id, join, None)
                .map(|i| Slot::Walk(EntityHandle::Item(i))),
            Kind::Boat => locate_walk_list(&self.common.entities.boats, id, join, None)
                .map(|i| Slot::Walk(EntityHandle::Boat(i))),
            Kind::Cart => locate_walk_list(&self.common.entities.carts, id, join, None)
                .map(|i| Slot::Walk(EntityHandle::Cart(i))),
            Kind::Stand => locate_walk_list(&self.common.entities.armor_stands, id, join, None)
                .map(|i| Slot::Walk(EntityHandle::ArmorStand(i))),
            Kind::Tnt => locate_walk_list(&self.common.entities.tnts, id, join, None)
                .map(|i| Slot::Walk(EntityHandle::Tnt(i))),
            Kind::Falling => locate_walk_list(&self.common.entities.falling, id, join, None)
                .map(|i| Slot::Walk(EntityHandle::Falling(i))),
            Kind::Orb => locate_walk_list(&self.common.entities.orbs, id, join, None)
                .map(|i| Slot::Walk(EntityHandle::Orb(i))),
            Kind::Projectile => locate_walk_list(&self.common.entities.projectiles, id, join, None)
                .map(|i| Slot::Walk(EntityHandle::Projectile(i))),
            Kind::Rocket => locate_walk_list(&self.common.entities.rockets, id, join, None)
                .map(|i| Slot::Walk(EntityHandle::Rocket(i))),
            Kind::Trident => locate_walk_list(&self.common.entities.tridents, id, join, None)
                .map(|i| Slot::Walk(EntityHandle::Trident(i))),
            Kind::General => locate_walk_list(&self.common.entities.general.rows, id, join, None)
                .map(|i| Slot::Walk(EntityHandle::General(i))),
            Kind::Crystal => {
                locate_apart_list(&self.common.entities.crystals, id, join, None, |e| e.id)
                    .map(|i| Slot::Apart(Apart::Crystal(i)))
            }
            Kind::Cushion => {
                locate_apart_list(&self.common.entities.cushions, id, join, None, |e| e.id)
                    .map(|i| Slot::Apart(Apart::Cushion(i)))
            }
            Kind::Painting => {
                locate_apart_list(&self.common.entities.paintings, id, join, None, |e| e.id)
                    .map(|i| Slot::Apart(Apart::Painting(i)))
            }
            Kind::Frame => {
                locate_apart_list(&self.common.entities.item_frames, id, join, None, |e| e.id)
                    .map(|i| Slot::Apart(Apart::Frame(i)))
            }
            Kind::Dragon => self
                .common
                .entities
                .dragon
                .as_ref()
                .filter(|d| d.id == id && d.join == join)
                .map(|_| Slot::Apart(Apart::Dragon)),
            Kind::Other => locate_other_slot(&self.server.others.0, id, join, None)
                .map(|i| Slot::Apart(Apart::Other(i))),
            Kind::Fangs
            | Kind::Spawner
            | Kind::Cloud
            | Kind::Bolt
            | Kind::Knot
            | Kind::Player
            | Kind::Hook
            | Kind::DragonPart => None,
        }
    }

    /// The entity inserted earliest after `mark` (and, with a `through`, no later than it), but
    /// the `skipped`. Consults the residency table's pending-join index in `JoinSeq` order instead
    /// of scanning all resident families.
    fn next_unannounced(
        &self,
        mark: sunrise_sim::join_seq::JoinSeq,
        skipped: &[u32],
        through: Option<sunrise_sim::join_seq::JoinSeq>,
    ) -> Option<(Slot, u32, sunrise_sim::join_seq::JoinSeq)> {
        let dim = self.common.dim.key();
        let mut after = (mark, std::num::NonZeroU32::MAX);
        loop {
            let candidate = self
                .common
                .resident_entities
                .table
                .borrow_mut()
                .level_join_candidate_after(dim, after, through);
            let (seq, id_nz, location) = candidate?;
            after = (seq, id_nz);
            let id = id_nz.get();
            if (!skipped.is_empty() && skipped.contains(&id))
                || self.is_pending_removal(id)
                || (!self.common.native_lifecycle.admitting_joins.is_empty()
                    && self.common.native_lifecycle.admitting_joins.contains(&id))
                || self.join_was_announced(id)
            {
                continue;
            }
            let Some(slot) = self.locate_join_slot(location, id) else {
                continue;
            };
            // A toss still being asked (`item_toss`) ends the flush: it and what joined after wait.
            if !self.common.native_lifecycle.held_joins.is_empty()
                && self.common.native_lifecycle.held_joins.contains(&id)
            {
                return None;
            }
            return Some((slot, id, seq));
        }
    }

    fn join_was_announced(&self, id: u32) -> bool {
        (self.common.persist.live.last().is_some_and(|l| l.0 >= id)
            && self
                .common
                .persist
                .live
                .binary_search_by_key(&id, |entry| entry.0)
                .is_ok())
            || (!self.common.persist.admitted_joins.is_empty()
                && self
                    .common
                    .persist
                    .admitted_joins
                    .iter()
                    .any(|&(_, admitted)| admitted == id))
    }

    fn remember_join(&mut self, id: u32, kind: String) {
        if self.common.persist.live.last().is_none_or(|l| l.0 < id) {
            self.common.persist.live.push((id, kind, true));
            return;
        }
        let index = self
            .common
            .persist
            .live
            .binary_search_by_key(&id, |entry| entry.0)
            .unwrap_or_else(|i| i);
        self.common.persist.live.insert(index, (id, kind, true));
    }
    /// The type id and position a mod is told of.
    fn slot_kind_and_position(&self, slot: Slot) -> (std::borrow::Cow<'_, str>, Vec3) {
        use super::entity::Entity;
        let block = |p: [i32; 3]| {
            Vec3::new(
                f64::from(p[0]) + 0.5,
                f64::from(p[1]) + 0.5,
                f64::from(p[2]) + 0.5,
            )
        };
        match slot {
            Slot::Walk(h) => {
                super::entity::with_entity!(self, h, e => (e.native_type(), e.position()))
            }
            Slot::Apart(Apart::Crystal(i)) => (
                "minecraft:end_crystal".into(),
                self.common.entities.crystals[i].position,
            ),
            Slot::Apart(Apart::Cushion(i)) => (
                "minecraft:cushion".into(),
                self.common.entities.cushions[i].position,
            ),
            Slot::Apart(Apart::Painting(i)) => (
                "minecraft:painting".into(),
                block(self.common.entities.paintings[i].pos),
            ),
            Slot::Apart(Apart::Frame(i)) => {
                let f = &self.common.entities.item_frames[i];
                let kind = if f.glow {
                    "minecraft:glow_item_frame"
                } else {
                    "minecraft:item_frame"
                };
                (kind.into(), block(f.pos))
            }
            Slot::Apart(Apart::Other(i)) => (
                self.server.others.0[i].kind.as_str().into(),
                self.server.others.0[i].position,
            ),
            Slot::Apart(Apart::Dragon) => (
                "minecraft:ender_dragon".into(),
                self.common
                    .entities
                    .dragon
                    .as_ref()
                    .map_or(Vec3::ZERO, |d| d.position),
            ),
        }
    }

    fn refresh_join_slot(
        &self,
        id: u32,
        join: sunrise_sim::join_seq::JoinSeq,
        slot: Slot,
    ) -> Option<Slot> {
        use super::entity::EntityHandle;
        let apart = match slot {
            Slot::Walk(handle) => {
                let refreshed = match handle {
                    EntityHandle::Mob(i) => {
                        locate_walk_list(&self.common.entities.mobs, id, join, Some(i))
                            .map(EntityHandle::Mob)
                    }
                    EntityHandle::Item(i) => {
                        locate_walk_list(&self.common.entities.dropped, id, join, Some(i))
                            .map(EntityHandle::Item)
                    }
                    EntityHandle::Boat(i) => {
                        locate_walk_list(&self.common.entities.boats, id, join, Some(i))
                            .map(EntityHandle::Boat)
                    }
                    EntityHandle::Cart(i) => {
                        locate_walk_list(&self.common.entities.carts, id, join, Some(i))
                            .map(EntityHandle::Cart)
                    }
                    EntityHandle::ArmorStand(i) => {
                        locate_walk_list(&self.common.entities.armor_stands, id, join, Some(i))
                            .map(EntityHandle::ArmorStand)
                    }
                    EntityHandle::Tnt(i) => {
                        locate_walk_list(&self.common.entities.tnts, id, join, Some(i))
                            .map(EntityHandle::Tnt)
                    }
                    EntityHandle::Falling(i) => {
                        locate_walk_list(&self.common.entities.falling, id, join, Some(i))
                            .map(EntityHandle::Falling)
                    }
                    EntityHandle::Orb(i) => {
                        locate_walk_list(&self.common.entities.orbs, id, join, Some(i))
                            .map(EntityHandle::Orb)
                    }
                    EntityHandle::Projectile(i) => {
                        locate_walk_list(&self.common.entities.projectiles, id, join, Some(i))
                            .map(EntityHandle::Projectile)
                    }
                    EntityHandle::Rocket(i) => {
                        locate_walk_list(&self.common.entities.rockets, id, join, Some(i))
                            .map(EntityHandle::Rocket)
                    }
                    EntityHandle::Trident(i) => {
                        locate_walk_list(&self.common.entities.tridents, id, join, Some(i))
                            .map(EntityHandle::Trident)
                    }
                    EntityHandle::General(i) => {
                        locate_walk_list(&self.common.entities.general.rows, id, join, Some(i))
                            .map(EntityHandle::General)
                    }
                };
                return refreshed.map(Slot::Walk);
            }
            Slot::Apart(Apart::Crystal(i)) => {
                locate_apart_list(&self.common.entities.crystals, id, join, Some(i), |e| e.id)
                    .map(Apart::Crystal)
            }
            Slot::Apart(Apart::Cushion(i)) => {
                locate_apart_list(&self.common.entities.cushions, id, join, Some(i), |e| e.id)
                    .map(Apart::Cushion)
            }
            Slot::Apart(Apart::Painting(i)) => {
                locate_apart_list(&self.common.entities.paintings, id, join, Some(i), |e| e.id)
                    .map(Apart::Painting)
            }
            Slot::Apart(Apart::Frame(i)) => {
                locate_apart_list(&self.common.entities.item_frames, id, join, Some(i), |e| {
                    e.id
                })
                .map(Apart::Frame)
            }
            Slot::Apart(Apart::Other(i)) => {
                locate_other_slot(&self.server.others.0, id, join, Some(i)).map(Apart::Other)
            }
            Slot::Apart(Apart::Dragon) => self
                .common
                .entities
                .dragon
                .as_ref()
                .filter(|e| e.id == id && e.join == join)
                .map(|_| Apart::Dragon),
        };
        apart.map(Slot::Apart)
    }
    #[inline(always)]
    fn retire_refused_join(
        &mut self,
        slot: Slot,
        id: u32,
        join: sunrise_sim::join_seq::JoinSeq,
        admission: &std::thread::Result<()>,
    ) {
        // A listener may have changed which row occupies the original index.
        if let Some(slot) = self.refresh_join_slot(id, join, slot) {
            let retained = admission.is_ok()
                && matches!(slot, Slot::Walk(super::entity::EntityHandle::Mob(index))
                    if self.detach_natural_candidate(id, index));
            if !retained {
                self.discard_slot(slot, id, join);
            }
        }
        self.forget_entity(id);
    }

    /// Takes the entity out of the level, before it ever ticked.
    fn discard_slot(&mut self, slot: Slot, id: u32, join: sunrise_sim::join_seq::JoinSeq) {
        match slot {
            // A listener can cause another join or a removal; verify (id, join)
            // rather than discarding whatever now occupies the old index.
            Slot::Walk(hint) => {
                if let Some(Slot::Walk(handle)) = self.refresh_join_slot(id, join, Slot::Walk(hint))
                {
                    self.discard_entity(handle);
                }
            }
            Slot::Apart(Apart::Crystal(i)) => drop(self.common.entities.crystals.remove(i)),
            Slot::Apart(Apart::Cushion(i)) => drop(self.common.entities.cushions.remove(i)),
            Slot::Apart(Apart::Painting(i)) => drop(self.common.entities.paintings.remove(i)),
            Slot::Apart(Apart::Frame(i)) => drop(self.common.entities.item_frames.remove(i)),
            Slot::Apart(Apart::Dragon) => self.discard_resident_dragon(),
            Slot::Apart(Apart::Other(i)) => drop(self.server.others.0.remove(i)),
        }
    }
    /// Entities that were moved, not added (a portal's arrival keeps being
    /// silent): everything now in the level counts as announced, and will
    /// be told when it leaves.
    pub fn native_joins_skip(&mut self) {
        let dim = self.common.dim.key();
        let mut observed = sunrise_sim::join_seq::JoinSeq::latest();
        if self.common.is_logical_server() && !mod_api::__private::mods().is_empty() {
            self.assign_pending_join_ids();
            self.common.resident_entities.table.borrow_mut().drain();
            observed = sunrise_sim::join_seq::JoinSeq::latest();
            while let Some((slot, id, seq)) =
                self.next_unannounced(self.common.persist.joined_seq, &[], None)
            {
                self.common.persist.joined_seq = seq;
                let kind = self.slot_kind_and_position(slot).0.into_owned();
                self.remember_join(id, kind);
            }
        }
        self.common.persist.joined_seq = self.common.persist.joined_seq.max(observed);
        self.common
            .resident_entities
            .table
            .borrow_mut()
            .prune_pending_joins(dim, self.common.persist.joined_seq);
        self.common
            .persist
            .admitted_joins
            .retain(|&(seq, _)| seq > self.common.persist.joined_seq);
    }
    /// An entity taken out of the level without leaving it (an item through
    /// an End gateway): forgotten, not told of.
    pub(in crate::game::server_side) fn native_leave_skip(&mut self, id: u32) {
        self.entity_section_forget(id);
        if let Ok(i) = self.common.persist.live.binary_search_by_key(&id, |l| l.0) {
            self.common.persist.live.remove(i);
        }
    }
    /// Entity `id` has left the level: told once, if mods were told it joined.
    pub fn native_entity_left(&mut self, id: u32) {
        if self.common.hold_announcement(
            sunrise_gameplay_common::game::transactions::entities::Announcement::Left(id),
        ) {
            return;
        }
        self.entity_left_now(id);
    }
    /// [`Self::native_entity_left`] told now, though a transaction or a commit holds the rest:
    /// the root commit's own telling.
    pub(in crate::game::server_side) fn entity_left_now(&mut self, id: u32) {
        self.entity_section_forget(id);
        if let Ok(i) = self.common.persist.live.binary_search_by_key(&id, |l| l.0) {
            let (id, kind, _) = self.common.persist.live.remove(i);
            let dimension = self.common.dim.id();
            self.native_entity_leave_level(dimension, id, &kind);
        }
    }
    /// Tells `native_entity_leave_level` for every announced entity that is
    /// no longer in any list (died, despawned, picked up, burnt, blown up, gone
    /// through a portal, unloaded), lowest id first. Marks the entities still
    /// there in the registry and tells the rest: no allocation, and nothing
    /// runs when no mod is loaded or none was announced.
    pub fn native_leaves_flush(&mut self) {
        self.native_removals_flush();
        if self.common.persist.live.is_empty()
            || self.common.hold_announcement(
                sunrise_gameplay_common::game::transactions::entities::Announcement::Leaves,
            )
        {
            return;
        }
        self.leaves_now();
    }
    /// [`Self::native_leaves_flush`] past its guards and told now, though a transaction or a
    /// commit holds the rest: the root commit's own telling.
    pub(in crate::game::server_side) fn leaves_now(&mut self) {
        use super::entity::Entity;
        for l in &mut self.common.persist.live {
            l.2 = false;
        }
        let live = &mut self.common.persist.live;
        let mut seen = |id: u32| {
            if let Ok(i) = live.binary_search_by_key(&id, |l| l.0) {
                live[i].2 = true;
            }
        };
        super::entity::for_each_entity!(super::entity::entity_lists_of!(self.common), e => {
            seen(e.id());
        });
        self.common
            .entities
            .crystals
            .iter()
            .for_each(|c| seen(c.id));
        self.common
            .entities
            .cushions
            .iter()
            .for_each(|c| seen(c.id));
        self.common
            .entities
            .paintings
            .iter()
            .for_each(|p| seen(p.id));
        self.common
            .entities
            .item_frames
            .iter()
            .for_each(|f| seen(f.id));
        self.server.others.0.iter().for_each(|e| seen(e.id));
        if let Some(d) = self.common.entities.dragon.as_ref() {
            seen(d.id);
        }
        while let Some(i) = self.common.persist.live.iter().position(|l| !l.2) {
            let (id, kind, _) = self.common.persist.live.remove(i);
            self.entity_section_forget(id);
            let dimension = self.common.dim.id();
            self.native_entity_leave_level(dimension, id, &kind);
        }
    }
}

use sunrise_gameplay_common::game::entity_initialization_common::EntityInitializationCommonGameExt1 as _;

use sunrise_gameplay_common::game::entity_sections::EntitySectionsGameExt1 as _;

#[cfg(test)]
mod tests {
    use super::*;
    use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;
    use sunrise_gameplay_common::game::transactions::TransactionsGameExt as _;

    // NBT loads assign ids; reinstall an unbound payload as a pending owner.

    #[test]
    fn a_passenger_without_a_position_stands_where_the_stack_is_summoned() {
        let mut rider = Compound::new();
        rider.insert("id".into(), Tag::String("minecraft:pig".into()));
        let mut root = Compound::new();
        root.insert("id".into(), Tag::String("minecraft:pig".into()));
        root.insert("Passengers".into(), Tag::List(vec![Tag::Compound(rider)]));
        let mut tag = Tag::Compound(root);
        place_summoned(&mut tag, [1.5, 70.0, -2.5]);
        let pos = Tag::List(
            [1.5, 70.0, -2.5]
                .map(|v: f64| Tag::Double(v.to_bits()))
                .to_vec(),
        );
        let Tag::Compound(root) = &tag else { panic!() };
        assert_eq!(root.get(&"Pos".into()), Some(&pos));
        let Some(Tag::List(riders)) = root.get(&"Passengers".into()) else {
            panic!("no passengers");
        };
        let Tag::Compound(rider) = &riders[0] else {
            panic!()
        };
        assert_eq!(rider.get(&"Pos".into()), Some(&pos));
    }

    #[test]
    fn an_orb_root_has_an_id_only_while_it_is_in_the_level() {
        // Spawned: the orb holds the first id.
        assert_eq!(root_id(None, 36, |id| id == 36), Some(36));
        // A mod kept it out: id 36 was handed out, but no entity holds it.
        assert_eq!(root_id(None, 36, |_| false), None);
        // A command target answers for itself.
        assert_eq!(root_id(Some(Target::Mob(40)), 36, |_| false), Some(40));
        assert_eq!(root_id(Some(Target::Player), 36, |_| true), None);
    }

    #[test]
    fn summon_positions_are_summons() {
        assert!(summon_position_ok([0.5, 64.0, 0.5]));
        assert!(summon_position_ok([-3.0e7, 64.0, 0.5]));
        assert!(!summon_position_ok([3.0e7, 64.0, 0.5]));
        assert!(!summon_position_ok([0.5, f64::NAN, 0.5]));
    }

    #[test]
    fn interaction_bounds_query_allocates_no_join_seq() {
        use sunrise_gameplay_common::game::commands_common::OtherEntity;
        use sunrise_gameplay_common::game::interactions_common::InteractionState;
        use sunrise_sim::join_seq::JoinSeq;

        let interaction = OtherEntity::new(
            2,
            "minecraft:interaction",
            Vec3::new(3.0, 64.0, -2.0),
            0.0,
            0.0,
        )
        .with_interaction(Some(InteractionState {
            width: 2.0,
            height: 1.5,
            response: true,
            attack: None,
            interaction: None,
        }));
        let before = JoinSeq::thread_allocations();
        assert!(interaction.display_marker_or_interaction_bounds().is_some());
        assert_eq!(
            JoinSeq::thread_allocations(),
            before,
            "spatial box queries must not allocate JoinSeq values"
        );
    }

    #[test]
    #[ignore = "daily"]
    fn receiver_summon_refuses_a_tree_with_a_resident_passenger_uuid() {
        use sunrise_core::nbt::parse_snbt;
        use sunrise_level::chunk::Chunk;

        crate::game::native_entity_refs::tests::with_game(|game| {
            game.common
                .world
                .chunks
                .insert((0, 0), std::sync::Arc::new(Chunk::empty(0, 0)));
            let level = game.level(game.common.dim.id()).unwrap();
            let compound = |s| match parse_snbt(s).unwrap().0 {
                Tag::Compound(c) => c,
                _ => panic!("expected a compound"),
            };
            let existing = level
                .summon(
                    game,
                    "minecraft:pig",
                    [1.5, 70.0, 1.5],
                    compound("{UUID:[I;22,33,44,55]}"),
                )
                .unwrap()
                .unwrap();
            let next = game.server.next_entity;
            let tree = compound(
                r#"{UUID:[I;11,22,33,44],Passengers:[{id:"minecraft:pig",UUID:[I;22,33,44,55]}]}"#,
            );
            assert_eq!(
                level.summon(game, "minecraft:pig", [2.5, 70.0, 1.5], tree),
                Ok(None)
            );
            assert_eq!(
                game.common
                    .entities
                    .mobs
                    .iter()
                    .map(|mob| mob.core.id)
                    .collect::<Vec<_>>(),
                [existing.id()]
            );
            assert_eq!(
                game.server.next_entity, next,
                "not even the root entered construction"
            );
        });
    }

    #[test]
    #[ignore = "daily"]
    fn summon_into_parked_level_uses_level_handle_and_refuses_in_transaction() {
        use sunrise_gameplay_common::game::Dim;
        use sunrise_level::chunk::Chunk;

        crate::game::native_entity_refs::tests::with_game(|game| {
            game.common
                .world
                .chunks
                .insert((0, 0), std::sync::Arc::new(Chunk::empty(0, 0)));
            let overworld = game.level("minecraft:overworld").unwrap();
            let nether = Dim::Nether;
            game.enter_command_level(nether).unwrap();
            game.common
                .world
                .chunks
                .insert((0, 0), std::sync::Arc::new(Chunk::empty(0, 0)));

            game.storage_scope(|game, _| {
                assert_eq!(
                    overworld.summon(game, "minecraft:pig", [1.5, 70.0, 1.5], Compound::new()),
                    Err(LevelWriteError::InTransaction)
                );
                ((), false)
            });

            let pig = overworld
                .summon(game, "minecraft:pig", [1.5, 70.0, 1.5], Compound::new())
                .unwrap()
                .expect("summoned in parked overworld");
            assert_eq!(game.common.dim, nether);
            assert!(game.common.entities.mobs.is_empty());
            assert!(
                game.server
                    .levels
                    .0
                    .parked_mobs(Dim::Overworld)
                    .unwrap()
                    .iter()
                    .any(|mob| mob.core.id == pig.id())
            );

            let stale_epoch = mod_api::WorldEpoch::new(
                game.common
                    .native_lifecycle
                    .epoch()
                    .unwrap()
                    .get()
                    .wrapping_add(1),
            );
            let stale = LevelRef::new(stale_epoch, mod_api::DimensionKey::OVERWORLD);
            assert_eq!(
                stale.summon(game, "minecraft:pig", [1.5, 70.0, 1.5], Compound::new()),
                Err(LevelWriteError::Stale)
            );

            game.enter_command_level(Dim::Overworld).unwrap();
            assert_eq!(game.entity(pig.id()), Some(pig));
        });
    }
}

#[cfg(test)]
mod departure_order_tests {
    use super::*;
    use crate::game::{
        native_entity_refs::tests::with_resident_game, natural_spawning::NaturalAdmission,
    };
    use sunrise_sim::mobs::Mob;

    #[test]
    #[ignore = "daily"]
    fn refused_join_detaches_a_vetoed_candidate_before_forgetting_and_drops_a_panicking_one() {
        with_resident_game(|game| {
            let kind = game.res.mob_types().get("minecraft:pig").unwrap().clone();
            for admission in [
                Ok(()),
                Err(Box::new("join panicked") as Box<dyn std::any::Any + Send>),
            ] {
                let id = game.take_entity_id();
                game.common
                    .entities
                    .mobs
                    .push(Mob::new(id, kind.clone(), Vec3::ZERO, 0.0));
                game.server.natural_admission = Some(NaturalAdmission::Placed {
                    level: game.common.dim,
                    id,
                    join: game.common.entities.mobs[0].core.join,
                });
                game.common.persist.raw.insert(
                    id,
                    Tag::compound([("Tags", Tag::List(vec![Tag::String("candidate".into())]))]),
                );

                let join = game.common.entities.mobs[0].core.join;
                game.retire_refused_join(
                    Slot::Walk(super::super::entity::EntityHandle::Mob(0)),
                    id,
                    join,
                    &admission,
                );

                match &game.server.natural_admission {
                    Some(NaturalAdmission::Detached(mob)) if admission.is_ok() => {
                        assert_eq!(mob.extra.spawn_tags, ["candidate"]);
                    }
                    Some(NaturalAdmission::Placed { id: candidate, .. }) if admission.is_err() => {
                        assert_eq!(*candidate, id);
                    }
                    _ => panic!("wrong natural candidate ownership after refusal"),
                }
                assert!(game.common.entities.mobs.is_empty());
                assert!(!game.common.persist.raw.contains_key(&id));
            }
        });
    }
}

#[cfg(test)]
mod pending_queue_tests {
    use super::*;
    use mod_api::{
        EntityConstructingEvent, EntityJoinLevelEvent, EntityLeaveLevelEvent, Flow, Hooks,
        HostSide, ServerHost,
    };
    use std::sync::{Arc, Mutex};
    use sunrise_gameplay_common::game::commands_common::OtherEntity;
    use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;
    use sunrise_gameplay_common::game::transactions::TransactionsGameExt as _;
    use sunrise_items::items::ItemStack;
    use sunrise_level::chunk::Chunk;
    use sunrise_sim::join_seq::residency::{Kind, Owner, Source, table::Location};

    #[derive(Default)]
    struct Log {
        constructed: Vec<u32>,
        joined: Vec<(u32, String, bool)>,
        left: Vec<u32>,
        cancel_id: Option<u32>,
        discard_on_id: Option<(u32, u32)>,
        summon_on_id: Option<u32>,
        listener_spawned: Vec<u32>,
    }

    struct QueueObserver(Arc<Mutex<Log>>);

    #[mod_api::__subscriptions]
    impl Hooks for QueueObserver {
        fn entity_constructing(&self, _: HostSide<'_>, event: &mut EntityConstructingEvent) {
            if let mod_api::Holder::Entity(id) = event.holder {
                self.0.lock().unwrap().constructed.push(id);
            }
        }

        fn entity_join_level(
            &self,
            host: &mut dyn ServerHost,
            event: &mut EntityJoinLevelEvent<'_>,
        ) -> Flow {
            let id = event.subject.id();
            let (cancel, discard, do_summon) = {
                let mut log = self.0.lock().unwrap();
                assert!(
                    log.constructed.contains(&id),
                    "entity {id} must construct before entity_join_level"
                );
                log.joined
                    .push((id, event.kind.to_owned(), event.loaded_from_disk));
                let cancel = log.cancel_id == Some(id);
                let discard = log
                    .discard_on_id
                    .and_then(|(trigger, victim)| (trigger == id).then_some(victim));
                let do_summon = log.summon_on_id == Some(id);
                if do_summon {
                    log.summon_on_id = None;
                }
                (cancel, discard, do_summon)
            };
            if let Some(victim) = discard
                && let Some(handle) = host.entity(victim)
            {
                assert!(handle.discard(host));
            }
            if do_summon
                && let Some(level) = host.level(event.dimension)
                && let Ok(Some(spawned)) =
                    level.summon(host, "minecraft:text_display", event.pos, Compound::new())
            {
                self.0.lock().unwrap().listener_spawned.push(spawned.id());
            }
            if cancel { Flow::Cancel } else { Flow::Continue }
        }

        fn entity_leave_level(&self, _: HostSide<'_>, event: &mut EntityLeaveLevelEvent<'_>) {
            self.0.lock().unwrap().left.push(event.entity);
        }
    }

    fn with_queue_observer(test: impl FnOnce(&mut crate::game::ServerGame<'_>, &Arc<Mutex<Log>>)) {
        let log = Arc::new(Mutex::new(Log::default()));
        let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
            "pending-queue-observer",
            Box::new(QueueObserver(log.clone())),
        )]
        .into();
        mod_platform::testing::with_mods(mods, || {
            crate::game::native_entity_refs::tests::with_game(|game| {
                game.common
                    .world
                    .chunks
                    .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                game.native_joins_skip();
                {
                    let mut g = log.lock().unwrap();
                    g.constructed.clear();
                    g.joined.clear();
                    g.left.clear();
                }
                test(game, &log);
            });
        });
    }

    #[test]
    #[ignore = "daily"]
    fn pending_queue_preserves_order_skips_quarantined_and_handles_listener_replacement_at_same_slot()
     {
        with_queue_observer(|game, log| {
            let pos = Vec3::new(2.5, 64.0, 2.5);
            let next_id = |g: &mut crate::game::ServerGame<'_>| {
                g.server.next_entity += 1;
                g.server.next_entity
            };

            let first = next_id(game);
            game.server.others.0.push(OtherEntity::new(
                first,
                "minecraft:block_display",
                pos,
                0.0,
                0.0,
            ));

            let quarantined = next_id(game);
            game.server.others.0.push(OtherEntity::new(
                quarantined,
                "missing:object",
                pos,
                0.0,
                0.0,
            ));

            // Delayed-ID TNT created between `first` and `canceled` must join in creation order.
            game.common
                .entities
                .tnts
                .push(sunrise_gameplay_common::game::tnt_common::PrimedTnt {
                    size_answer: None,
                    attachment_lifetime: Default::default(),
                    rotation: [0.0, 0.0],
                    core: sunrise_sim::entity_core::EntityCore::new(0, pos, Vec3::ZERO),
                    previous: pos,
                    fuse: 80,
                    ticks: 0,
                    ground: Default::default(),
                    in_water: false,
                    stuck: Vec3::ZERO,
                    fall_distance: 0.0,
                    owner: None,
                    guest: None,
                    no_gravity: false,
                    power: 4.0,
                    used_portal: false,
                    block_state: None,
                });

            let canceled = next_id(game);
            game.server.others.0.push(OtherEntity::new(
                canceled,
                "minecraft:item_display",
                pos,
                0.0,
                0.0,
            ));

            let listener_removed = next_id(game);
            game.server.others.0.push(OtherEntity::new(
                listener_removed,
                "minecraft:marker",
                pos,
                0.0,
                0.0,
            ));

            // Push a pending row, drain residency, then remove it and reuse the exact same slot.
            let stale_id = next_id(game);
            game.server.others.0.push(OtherEntity::new(
                stale_id,
                "minecraft:marker",
                pos,
                0.0,
                0.0,
            ));
            let stale_index = game.server.others.0.len() - 1;
            let stale_join = game.server.others.0[stale_index].join;
            game.common.resident_entities.table.borrow_mut().drain();
            let removed = game.server.others.0.remove(stale_index);
            assert_eq!(removed.id, stale_id);
            let replacement = next_id(game);
            game.server.others.0.push(OtherEntity::new(
                replacement,
                "minecraft:block_display",
                pos,
                0.0,
                0.0,
            ));
            assert_eq!(game.server.others.0[stale_index].id, replacement);

            // Stale pending identity must never resolve or retire the replacement at `stale_index`.
            let stale_slot = Slot::Apart(Apart::Other(stale_index));
            let stale_location = Location {
                owner: Owner {
                    dimension: game.common.dim.key(),
                    kind: Kind::Other,
                },
                join: stale_join,
                source: Source::Ordinary,
            };
            assert!(
                game.refresh_join_slot(stale_id, stale_join, stale_slot)
                    .is_none()
            );
            assert!(game.locate_join_slot(stale_location, stale_id).is_none());
            game.retire_refused_join(stale_slot, stale_id, stale_join, &Ok(()));
            assert_eq!(
                game.server.others.0[stale_index].id, replacement,
                "retiring a stale pending identity must not touch the slot replacement"
            );

            {
                let mut g = log.lock().unwrap();
                g.cancel_id = Some(canceled);
                g.discard_on_id = Some((first, listener_removed));
                g.summon_on_id = Some(first);
            }

            let canceled_before = game.common.persist.joins_canceled;
            assert!(!game.native_joins_flush(false, canceled));
            assert_eq!(game.common.persist.joins_canceled, canceled_before + 1);

            let tnt_id = game.common.entities.tnts[0].core.id;
            assert_ne!(tnt_id, 0);
            let g = log.lock().unwrap();
            let [spawned] = g.listener_spawned.as_slice() else {
                panic!(
                    "expected one listener-spawned entity: {:?}",
                    g.listener_spawned
                );
            };
            let joined_ids: Vec<u32> = g.joined.iter().map(|(id, _, _)| *id).collect();
            assert_eq!(
                joined_ids,
                vec![first, tnt_id, canceled, replacement, *spawned],
                "joins must follow creation order, skip quarantined/removed/stale, and include listener spawns"
            );
            assert!(
                !g.constructed.contains(&quarantined) && !joined_ids.contains(&quarantined),
                "quarantined record must never construct or join"
            );
            assert!(
                !joined_ids.contains(&stale_id) && !joined_ids.contains(&listener_removed),
                "stale and listener-removed entities must not join"
            );
            for id in [first, tnt_id, canceled, replacement, *spawned] {
                assert!(
                    g.constructed.contains(&id),
                    "entity {id} must construct before joining"
                );
            }
            drop(g);

            assert!(!game.server.others.0.iter().any(|o| o.id == canceled));
            game.native_entity_left(canceled);
            assert!(log.lock().unwrap().left.is_empty());
            // Re-flushing with nothing new must notify nothing.
            assert!(game.native_joins_flush(false, 0));
            assert_eq!(log.lock().unwrap().joined.len(), 5);
        });
    }

    #[test]
    #[ignore = "daily"]
    fn pending_queue_respects_held_joins_and_admit_fresh_join_ordering() {
        with_queue_observer(|game, log| {
            let pos = [2.5, 64.0, 2.5];
            game.server.next_entity += 1;
            let before_held = game.server.next_entity;
            game.server.others.0.push(OtherEntity::new(
                before_held,
                "minecraft:marker",
                Vec3::new(pos[0], pos[1], pos[2]),
                0.0,
                0.0,
            ));

            game.push_item_entity(ItemStack::new("minecraft:stone", 1), pos, None, 0, None);
            let held_item = game.server.next_entity;
            game.common.native_lifecycle.held_joins.push(held_item);

            game.server.next_entity += 1;
            let after_held = game.server.next_entity;
            game.server.others.0.push(OtherEntity::new(
                after_held,
                "minecraft:block_display",
                Vec3::new(pos[0], pos[1], pos[2]),
                0.0,
                0.0,
            ));

            // A synchronous fresh join bypasses the unrelated held toss and must not double-join later.
            game.push_item_entity(ItemStack::new("minecraft:dirt", 1), pos, None, 0, None);
            let fresh_item = game.server.next_entity;
            let fresh_handle =
                super::super::entity::EntityHandle::Item(game.common.entities.dropped.len() - 1);
            assert!(game.admit_fresh_join(fresh_handle, fresh_item));

            // While `held_item` is held, `before_held` flushes, but `held_item` and `after_held` wait.
            assert!(game.native_joins_flush(false, 0));
            assert_eq!(
                log.lock()
                    .unwrap()
                    .joined
                    .iter()
                    .map(|(id, _, _)| *id)
                    .collect::<Vec<_>>(),
                vec![fresh_item, before_held]
            );

            // Releasing `held_item` flushes `held_item` then `after_held` in order, without repeating `fresh_item`.
            assert_eq!(
                game.common.native_lifecycle.held_joins.pop(),
                Some(held_item)
            );
            assert!(game.native_joins_flush(false, 0));
            assert_eq!(
                log.lock()
                    .unwrap()
                    .joined
                    .iter()
                    .map(|(id, _, _)| *id)
                    .collect::<Vec<_>>(),
                vec![fresh_item, before_held, held_item, after_held]
            );

            // Canceling a held toss removes it before flush so only what followed joins.
            game.push_item_entity(ItemStack::new("minecraft:apple", 1), pos, None, 0, None);
            let canceled_toss = game.server.next_entity;
            game.common.native_lifecycle.held_joins.push(canceled_toss);
            game.server.next_entity += 1;
            let behind_canceled = game.server.next_entity;
            game.server.others.0.push(OtherEntity::new(
                behind_canceled,
                "minecraft:item_display",
                Vec3::new(pos[0], pos[1], pos[2]),
                0.0,
                0.0,
            ));
            assert!(game.native_joins_flush(false, 0));
            assert_eq!(log.lock().unwrap().joined.len(), 4);

            assert_eq!(
                game.common.native_lifecycle.held_joins.pop(),
                Some(canceled_toss)
            );
            let idx = game
                .common
                .entities
                .dropped
                .iter()
                .rposition(|d| d.core.id == canceled_toss)
                .unwrap();
            game.common.entities.dropped.remove(idx);
            game.forget_entity(canceled_toss);
            assert!(game.native_joins_flush(false, 0));
            assert_eq!(
                log.lock()
                    .unwrap()
                    .joined
                    .iter()
                    .map(|(id, _, _)| *id)
                    .collect::<Vec<_>>(),
                vec![
                    fresh_item,
                    before_held,
                    held_item,
                    after_held,
                    behind_canceled,
                ]
            );
        });
    }

    #[test]
    #[ignore = "daily"]
    fn pending_queue_preserves_nested_transaction_commit_abort_and_loaded_from_disk() {
        with_queue_observer(|game, log| {
            let pos = Vec3::new(3.5, 64.0, 3.5);
            let push_other = |g: &mut crate::game::ServerGame<'_>, kind: &str, from_disk: bool| {
                g.server.next_entity += 1;
                let id = g.server.next_entity;
                g.server
                    .others
                    .0
                    .push(OtherEntity::new(id, kind, pos, 0.0, 0.0));
                assert!(g.native_joins_flush(from_disk, id));
                id
            };

            let (kept_fresh, aborted_nested, kept_disk, removed_in_tx) =
                game.storage_scope(|game, _| {
                    let a = push_other(game, "minecraft:block_display", false);
                    assert_eq!(log.lock().unwrap().constructed, vec![a]);
                    assert!(log.lock().unwrap().joined.is_empty());

                    let b = game.storage_scope(|game, _| {
                        let b = push_other(game, "minecraft:item_display", false);
                        assert_eq!(log.lock().unwrap().constructed, vec![a, b]);
                        (b, false)
                    });
                    assert!(
                        !game.server.others.0.iter().any(|o| o.id == b),
                        "aborted nested transaction must discard its entity"
                    );

                    let c = push_other(game, "minecraft:text_display", true);
                    let d = push_other(game, "minecraft:marker", false);
                    assert!(game.entity(d).unwrap().discard(game));
                    assert!(log.lock().unwrap().joined.is_empty());
                    ((a, b, c, d), true)
                });

            let g = log.lock().unwrap();
            assert_eq!(
                g.joined,
                vec![
                    (kept_fresh, "minecraft:block_display".into(), false),
                    (kept_disk, "minecraft:text_display".into(), true),
                ]
            );
            assert!(
                !g.joined
                    .iter()
                    .any(|(id, _, _)| *id == aborted_nested || *id == removed_in_tx)
            );
            assert!(g.left.is_empty());
            assert_eq!(
                g.constructed
                    .iter()
                    .filter(|&&id| id == kept_fresh || id == kept_disk)
                    .count(),
                2,
                "constructed entities must not construct twice at commit"
            );
            drop(g);

            assert!(game.native_joins_flush(false, 0));
            assert_eq!(log.lock().unwrap().joined.len(), 2);
        });
    }
}
