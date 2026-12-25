//! The level fake: blocks, block entities with the game's storages, and entities.
use super::FAKE_EPOCH;
use crate::{
    BlockEntityRef, BlockEntityTypeKey, FluidKey, FluidStack, ItemStack, LevelRef, WorldEpoch,
};
use std::collections::{BTreeMap, HashMap};

// no wire: in-process testing harness state, not a mod boundary payload.
/// One level of a test world: the blocks a test names, the block entities standing in it with
/// the storages the game answers for them, and its entities. Positions nothing was put at read
/// as empty, as unloaded blocks do.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct FakeLevel {
    level: LevelRef,
    blocks: HashMap<[i32; 3], String>,
    block_entities: BTreeMap<[i32; 3], ResidentBlockEntity>,
    last_block_entity_generation: u64,
    pub(super) entities: BTreeMap<u32, FakeEntity>,
    /// The level's game rules, by `minecraft:` id: vanilla's defaults
    /// (`content::game_rules::VANILLA_GAME_RULES`), and what
    /// [`LevelRef::set_game_rule`](crate::LevelRef::set_game_rule) wrote. Kept with the level, so an
    /// aborted transaction puts a rule back.
    pub game_rules: BTreeMap<&'static str, crate::GameRuleValue>,
    /// Bucket sounds and game events queued for the outermost commit
    /// ([`LevelRef::play_fluid_effects`](crate::LevelRef::play_fluid_effects)): kept with the
    /// level, so an abort drops them.
    pub(super) fluid_effects: Vec<QueuedFluidEffects>,
    /// The capability generation of each position a provider invalidated
    /// ([`LevelRef::invalidate_capabilities`](crate::LevelRef::invalidate_capabilities)), counted
    /// from one; a position nothing invalidated reads as zero. Invalidation is immediate and survives an abort.
    capability_generations: HashMap<[i32; 3], u64>,
    /// Block updates queued for the outermost commit (`break progress`, `send_block_updated`,
    /// `block_event` and the neighbour notices): kept with the level, so an abort drops them.
    pub(super) block_updates: Vec<FakeBlockUpdate>,
}

#[derive(Clone, Debug)]
struct ResidentBlockEntity {
    generation: u64,
    entity: FakeBlockEntity,
}

/// A bucket's sound and game event waiting for the outermost commit.
#[derive(Clone, Debug)]
pub(super) struct QueuedFluidEffects {
    pub(super) at: [f64; 3],
    pub(super) fluid: &'static str,
    pub(super) pickup: bool,
    pub(super) player: Option<crate::PlayerRef>,
}

impl Default for FakeLevel {
    /// The overworld.
    fn default() -> Self {
        Self::new("minecraft:overworld")
    }
}

impl FakeLevel {
    /// An empty level of `dimension` (`minecraft:the_nether`).
    pub fn new(dimension: &'static str) -> Self {
        Self {
            level: LevelRef::new(
                WorldEpoch::new(FAKE_EPOCH),
                crate::content::registry_keys::dimension_key(dimension),
            ),
            blocks: HashMap::new(),
            block_entities: BTreeMap::new(),
            last_block_entity_generation: 0,
            entities: BTreeMap::new(),
            game_rules: crate::content::game_rules::VANILLA_GAME_RULES
                .iter()
                .map(|rule| (rule.id, rule.default))
                .collect(),
            fluid_effects: Vec::new(),
            capability_generations: HashMap::new(),
            block_updates: Vec::new(),
        }
    }
    /// The handle of this level.
    pub fn level(&self) -> LevelRef {
        self.level
    }
    /// Puts block `name` (`minecraft:stone`) at `pos`. A block named after a resolved fluid
    /// (`minecraft:water`) is that fluid's source, which
    /// [`LevelRef::pickup_fluid`](crate::LevelRef::pickup_fluid) takes away and
    /// [`LevelRef::place_fluid`](crate::LevelRef::place_fluid) puts where nothing is.
    pub fn set_block(&mut self, pos: [i32; 3], name: &str) -> &mut Self {
        self.blocks.insert(pos, name.to_owned());
        self
    }
    /// The block entity at `pos`, a vanilla one with no storage put there if none stands there.
    /// Editing an existing resident keeps its handle; inserting after removal creates a new one.
    pub fn block_entity(&mut self, pos: [i32; 3]) -> &mut FakeBlockEntity {
        let last = &mut self.last_block_entity_generation;
        &mut self
            .block_entities
            .entry(pos)
            .or_insert_with(|| {
                *last = last
                    .checked_add(1)
                    .expect("fake block entity generation exhausted");
                ResidentBlockEntity {
                    generation: *last,
                    entity: FakeBlockEntity::default(),
                }
            })
            .entity
    }
    /// Takes the block entity at `pos` away, invalidating its handle.
    pub fn remove_block_entity(&mut self, pos: [i32; 3]) -> Option<FakeBlockEntity> {
        self.block_entities.remove(&pos).map(|entry| entry.entity)
    }
    /// The block entity at `pos`, if one stands there.
    pub fn block_entity_at(&self, pos: [i32; 3]) -> Option<&FakeBlockEntity> {
        self.block_entities.get(&pos).map(|entry| &entry.entity)
    }
    pub(super) fn restore_snapshot(&mut self, mut snapshot: Self) {
        // Restore the residents, but never reuse a generation issued in the aborted scope.
        snapshot.last_block_entity_generation = snapshot
            .last_block_entity_generation
            .max(self.last_block_entity_generation);
        snapshot.capability_generations = std::mem::take(&mut self.capability_generations);
        *self = snapshot;
    }
    /// Entity `id` of type `kind` (`minecraft:pig`) in this level, put there if missing; its
    /// UUID is its id until set. After explicit entity-type resolution, an undeclared kind
    /// panics at setup rather than silently becoming an unresolvable entity.
    pub fn entity(&mut self, id: u32, kind: &str) -> &mut FakeEntity {
        let level = self.level;
        self.entities.entry(id).or_insert_with(|| {
            if crate::parts::installed()
                .is_some_and(|installed| installed.resolved_entity_types.get().is_some())
            {
                assert!(
                    crate::content::registry_keys::resolved_entity_type_key(kind).is_some(),
                    "fake entity kind {kind} was not declared before entity-type resolution"
                );
            }
            FakeEntity {
                kind: kind.to_owned(),
                level,
                uuid: u128::from(id),
            }
        })
    }

    pub(super) fn block_at(&self, level: LevelRef, pos: [i32; 3]) -> Option<&str> {
        (level == self.level)
            .then(|| self.blocks.get(&pos))
            .flatten()
            .map(String::as_str)
    }
    /// Whether `pos` in `level` holds a block or a block entity: what the fake answers for a
    /// position a chunk would be loaded for, as no chunk is drawn.
    pub(super) fn loaded(&self, level: LevelRef, pos: [i32; 3]) -> bool {
        level == self.level
            && (self.blocks.contains_key(&pos) || self.block_entities.contains_key(&pos))
    }
    /// The capability generation at `pos`: zero where nothing invalidated it, as the real
    /// level counts from zero too. None where `pos` isn't loaded in `level`.
    pub(super) fn capability_generation(&self, level: LevelRef, pos: [i32; 3]) -> Option<u64> {
        self.loaded(level, pos)
            .then(|| self.capability_generations.get(&pos).copied().unwrap_or(0))
    }
    /// Moves the capability generation at `pos` on; whether `pos` was loaded in `level`.
    pub(super) fn invalidate_capabilities(&mut self, level: LevelRef, pos: [i32; 3]) -> bool {
        if !self.loaded(level, pos) {
            return false;
        }
        let generation = self.capability_generations.entry(pos).or_insert(0);
        *generation = generation
            .checked_add(1)
            .expect("fake capability generation exhausted");
        true
    }
    /// The fluid source block at `pos` taken away: its fluid (never `minecraft:empty`, which has
    /// no world form).
    pub(super) fn take_source(&mut self, level: LevelRef, pos: [i32; 3]) -> Option<FluidKey> {
        let id = self
            .block_at(level, pos)
            .filter(|id| *id != "minecraft:empty")?;
        let fluid = crate::content::registry_keys::fluid_key(id)?;
        self.blocks.remove(&pos);
        Some(fluid)
    }
    /// A source of `fluid` put at `pos`, where no block or block entity is: whether it went.
    pub(super) fn put_source(&mut self, level: LevelRef, pos: [i32; 3], fluid: FluidKey) -> bool {
        let Some(id) =
            crate::content::registry_keys::fluid_id(fluid).filter(|id| *id != "minecraft:empty")
        else {
            return false;
        };
        if level != self.level
            || self.blocks.contains_key(&pos)
            || self.block_entities.contains_key(&pos)
        {
            return false;
        }
        self.blocks.insert(pos, id.to_owned());
        true
    }
    pub(super) fn standing_entry(
        &self,
        level: LevelRef,
        pos: [i32; 3],
    ) -> Option<(u64, &FakeBlockEntity)> {
        (level == self.level)
            .then(|| self.block_entities.get(&pos))
            .flatten()
            .map(|entry| (entry.generation, &entry.entity))
    }
    pub(super) fn standing(&self, level: LevelRef, pos: [i32; 3]) -> Option<&FakeBlockEntity> {
        self.standing_entry(level, pos).map(|(_, entity)| entity)
    }
    /// The resident a handle names, while its generation still matches the one issued for it.
    pub(super) fn standing_mut_handle(
        &mut self,
        entity: BlockEntityRef,
    ) -> Option<&mut FakeBlockEntity> {
        (entity.level == self.level)
            .then(|| self.block_entities.get_mut(&entity.position))
            .flatten()
            .filter(|entry| entry.generation == entity.generation)
            .map(|entry| &mut entry.entity)
    }
    pub(super) fn standing_mut(
        &mut self,
        level: LevelRef,
        pos: [i32; 3],
    ) -> Option<&mut FakeBlockEntity> {
        (level == self.level)
            .then(|| self.block_entities.get_mut(&pos))
            .flatten()
            .map(|entry| &mut entry.entity)
    }
    pub(super) fn entity_at(&self, id: u32) -> Option<&FakeEntity> {
        self.entities.get(&id)
    }
    /// This level's rule table; `Stale` for a handle of another level.
    pub(super) fn rules(
        &self,
        level: LevelRef,
    ) -> Result<&BTreeMap<&'static str, crate::GameRuleValue>, crate::LevelReadError> {
        (level == self.level)
            .then_some(&self.game_rules)
            .ok_or(crate::LevelReadError::Stale)
    }
    /// This level's rule table, to write; `Stale` for a handle of another level.
    pub(super) fn rules_mut(
        &mut self,
        level: LevelRef,
    ) -> Result<&mut BTreeMap<&'static str, crate::GameRuleValue>, crate::LevelReadError> {
        (level == self.level)
            .then_some(&mut self.game_rules)
            .ok_or(crate::LevelReadError::Stale)
    }
}

// no wire: in-process testing harness state, not a mod boundary payload.
/// A block entity of a test level: its type, vanilla when unset, and the storages the game
/// answers for it from every side.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct FakeBlockEntity {
    kind: Option<BlockEntityTypeKey>,
    /// Its transient menu data slots, as its menu reads them. Empty at creation, as the game's is.
    data: Vec<i32>,
    /// Its item slots (a chest's), if it has any.
    pub items: Option<FakeContainer>,
    /// Its fluid tanks.
    pub tanks: Vec<FakeTank>,
    /// Its energy storage, if it has one.
    pub energy: Option<FakeBattery>,
}

impl FakeBlockEntity {
    /// Makes it a block entity of the mod type `id` (`mymod:pipe`).
    pub fn of_type(&mut self, id: &str) -> &mut Self {
        self.kind = crate::parts::requested_keys()
            .block_entity_types
            .slots
            .get(id)
            .copied()
            .map(BlockEntityTypeKey);
        self
    }
    /// Gives it `slots` empty item slots, of the vanilla limit of 64.
    pub fn with_items(&mut self, slots: usize) -> &mut Self {
        self.items = Some(FakeContainer::new(slots));
        self
    }
    /// Sizes its transient menu data to `values`, as a machine does at load.
    pub fn with_data(&mut self, values: &[i32]) -> &mut Self {
        self.data.clear();
        self.data.extend_from_slice(values);
        self
    }
    /// Its mod type, none for a vanilla block entity.
    pub fn kind(&self) -> Option<&BlockEntityTypeKey> {
        self.kind.as_ref()
    }
    /// Its transient menu data slots.
    pub fn data(&self) -> &[i32] {
        &self.data
    }
    /// Sets one existing menu data slot: `false` for an absent index or the value it holds.
    pub(super) fn set_data_slot(&mut self, slot: usize, value: i32) -> bool {
        match self.data.get_mut(slot) {
            Some(current) if *current != value => {
                *current = value;
                true
            }
            _ => false,
        }
    }
    /// Replaces its menu data, resizing it: `false` when it already holds `values`.
    pub(super) fn set_data_slots(&mut self, values: Vec<i32>) -> bool {
        if self.data == values {
            return false;
        }
        self.data = values;
        true
    }
}

// no wire: in-process testing harness state, not a mod boundary payload.
/// A block entity's item slots, as the game's `Container` handler answers: a slot takes the
/// item it holds, or any when empty, up to `limit` and the item's stack size.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct FakeContainer {
    /// The slots, in order.
    pub slots: Vec<Option<ItemStack>>,
    /// The most any slot holds (`Container.getMaxStackSize`).
    pub limit: u32,
}

impl FakeContainer {
    /// `slots` empty slots of limit 64.
    pub fn new(slots: usize) -> Self {
        Self {
            slots: vec![None; slots],
            limit: 64,
        }
    }
    /// How many of all the slots hold of item `item`.
    pub fn count(&self, item: &str) -> u32 {
        self.slots
            .iter()
            .flatten()
            .filter(|held| crate::content::registry_keys::item_id(held.item()) == Some(item))
            .map(ItemStack::count)
            .sum()
    }

    /// How many of an item of stack size `max_stack` slot `slot` holds when empty.
    pub(super) fn capacity(&self, slot: usize, max_stack: u32) -> u32 {
        if slot < self.slots.len() {
            self.limit.min(max_stack)
        } else {
            0
        }
    }
    /// Puts up to `amount` of `resource` into slot `slot`; how much fit.
    pub(super) fn insert(
        &mut self,
        slot: usize,
        resource: &crate::ItemResource,
        amount: u32,
        max_stack: u32,
    ) -> u32 {
        let capacity = self.capacity(slot, max_stack);
        let Some(held) = self.slots.get_mut(slot) else {
            return 0;
        };
        let room = match held {
            Some(held) if !resource.matches(held) => 0,
            Some(held) => capacity.saturating_sub(held.count()),
            None => capacity,
        };
        let put = room.min(amount);
        if put > 0 {
            let count = held.as_ref().map_or(0, ItemStack::count) + put;
            *held = resource.to_stack(count);
        }
        put
    }
    /// Takes up to `max` out of slot `slot`; what came out.
    pub(super) fn extract(&mut self, slot: usize, max: u32) -> Option<ItemStack> {
        let held = self.slots.get_mut(slot)?;
        let split = held.take()?.split(max);
        *held = split.remainder;
        split.taken
    }
}

// no wire: in-process testing harness state, not a mod boundary payload.
/// A fluid tank, as the game's tanks answer: it fills with the fluid it holds, or any when
/// empty, up to `capacity` millibuckets.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct FakeTank {
    /// What it holds.
    pub held: Option<FluidStack>,
    /// The most it holds, in millibuckets.
    pub capacity: u32,
}

impl FakeTank {
    /// An empty tank of `capacity` millibuckets.
    pub fn new(capacity: u32) -> Self {
        Self {
            held: None,
            capacity,
        }
    }
    /// How many millibuckets it holds.
    pub fn amount(&self) -> u32 {
        self.held.as_ref().map_or(0, |held| held.amount)
    }

    /// Puts what of `fluid` fits; the rest.
    pub(super) fn insert(&mut self, fluid: FluidStack) -> Option<FluidStack> {
        if self
            .held
            .as_ref()
            .is_some_and(|held| !held.same_fluid_same_components(&fluid))
        {
            return Some(fluid);
        }
        let held = self.amount();
        let add = fluid.amount.min(self.capacity.saturating_sub(held));
        if add > 0 {
            self.held = Some(fluid.with_amount(held + add));
        }
        (add < fluid.amount).then(|| fluid.with_amount(fluid.amount - add))
    }
    /// Takes up to `max` millibuckets out; what came out.
    pub(super) fn extract(&mut self, max: u32) -> Option<FluidStack> {
        let held = self.held.clone()?;
        let take = held.amount.min(max);
        if take == 0 {
            return None;
        }
        self.held = (take < held.amount).then(|| held.with_amount(held.amount - take));
        Some(held.with_amount(take))
    }
}

// no wire: in-process testing harness state, not a mod boundary payload.
/// An energy storage, as NeoForge's `EnergyStorage`: what it holds of its capacity, and the
/// most one insert or one extract moves.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct FakeBattery {
    /// What it holds.
    pub amount: u32,
    /// The most it holds.
    pub capacity: u32,
    /// The most one insert moves (`maxReceive`).
    pub max_insert: u32,
    /// The most one extract moves (`maxExtract`).
    pub max_extract: u32,
}

impl FakeBattery {
    /// A storage holding `amount` of `capacity`, which moves any amount per call.
    pub fn new(amount: u32, capacity: u32) -> Self {
        Self {
            amount,
            capacity,
            max_insert: u32::MAX,
            max_extract: u32::MAX,
        }
    }

    /// Puts in what of `amount` fits; how much went.
    pub(super) fn insert(&mut self, amount: u32) -> u32 {
        let went = amount
            .min(self.max_insert)
            .min(self.capacity.saturating_sub(self.amount));
        self.amount += went;
        went
    }
    /// Takes out up to `amount`; how much came.
    pub(super) fn extract(&mut self, amount: u32) -> u32 {
        let came = amount.min(self.max_extract).min(self.amount);
        self.amount -= came;
        came
    }
}

// no wire: in-process testing harness state, not a mod boundary payload.
/// An entity of a test world: its type, the level it is in and its UUID.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct FakeEntity {
    /// Its type (`minecraft:pig`).
    pub kind: String,
    /// The level it is in.
    pub level: LevelRef,
    /// Its UUID.
    pub uuid: u128,
}

// no wire: in-process testing harness state, not a mod boundary payload.
/// A sound played in the level ([`LevelRef::play_sound`](crate::LevelRef::play_sound)).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FakeSound {
    /// The sound event.
    pub sound: String,
    /// Where it played.
    pub at: [f64; 3],
    /// The volume slider it plays under.
    pub source: crate::SoundSource,
    /// Its volume.
    pub volume: f32,
    /// Its pitch.
    pub pitch: f32,
}

// no wire: in-process testing harness state, not a mod boundary payload.
/// A game event sent in the level ([`LevelRef::game_event`](crate::LevelRef::game_event)).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FakeGameEvent {
    /// The game event.
    pub event: String,
    /// Where it was sent from.
    pub at: [f64; 3],
    /// Its source and affected state.
    pub context: crate::GameEventContext,
}

// no wire: in-process testing harness state, not a mod boundary payload.
/// A block update the test host was told about, in call order
/// ([`FakeHost::block_updates`](super::FakeHost::block_updates)): the level received it and did
/// nothing with it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum FakeBlockUpdate {
    /// [`LevelRef::set_break_progress`](crate::LevelRef::set_break_progress).
    BreakProgress {
        /// The level it was sent in.
        level: LevelRef,
        /// The breaker the stage belongs to.
        breaker: i32,
        /// The block being broken.
        pos: [i32; 3],
        /// The stage, 0..9 for a crack and anything else to remove it.
        progress: i32,
    },
    /// [`LevelRef::send_block_updated`](crate::LevelRef::send_block_updated).
    BlockUpdated {
        /// The level it was sent in.
        level: LevelRef,
        /// The block the clients were told about.
        pos: [i32; 3],
    },
    /// [`LevelRef::block_event`](crate::LevelRef::block_event).
    BlockEvent {
        /// The level it was queued in.
        level: LevelRef,
        /// Where the block stands.
        pos: [i32; 3],
        /// The block the event is for.
        block: crate::BlockKey,
        /// The event's first number, as vanilla's `triggerEvent` receives it.
        a: i32,
        /// The event's second number.
        b: i32,
    },
    /// [`LevelRef::update_neighbors`](crate::LevelRef::update_neighbors).
    NeighborsUpdated {
        /// The level it was sent in.
        level: LevelRef,
        /// The position whose neighbours were told.
        pos: [i32; 3],
        /// The state whose block changed.
        source: crate::BlockState,
        /// Which neighbours were told.
        update: crate::NeighbourUpdate,
    },
    /// [`LevelRef::neighbor_changed`](crate::LevelRef::neighbor_changed).
    NeighborChanged {
        /// The level it was sent in.
        level: LevelRef,
        /// The block that heard its neighbour changed.
        pos: [i32; 3],
        /// The state whose block changed beside it.
        source: crate::BlockState,
    },
}
