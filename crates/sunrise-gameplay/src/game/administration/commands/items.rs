//! `/item` (ItemCommands) and `if items`/`if slots`: addressing the item
//! slots of the player, mobs, armor stands, item frames and containers.
use super::{Arg, Context, R, Target, err};
use mod_api::SlotSourceContainer;
use sunrise_command::{CommandError, args::ItemInput};
use sunrise_core::nbt::Tag;
use sunrise_game_data::text::Text;
use sunrise_gameplay_common::mount_rules::mount_columns;
use sunrise_items::items::ItemStack;
use sunrise_level::containers::BlockEntity;
use sunrise_sim::mobs::{carrier, equine};
use sunrise_sim::scoreboard_cmd::Holder;
use sunrise_world::loot::pool::slot_range_ids;

pub(in crate::game) mod contents;
pub(in crate::game) mod slot_sources;
use sunrise_gameplay_common::game::commands_common::Component;
pub use sunrise_gameplay_common::game::commands_common::Slot;

pub(in crate::game) struct SlotCandidate {
    pub(in crate::game) slot: Slot,
    pub(in crate::game) filters: Vec<serde_json::Value>,
    pub(in crate::game) limit: usize,
}
/// Whose slots a command addresses.
#[derive(Clone, Debug, PartialEq)]
pub enum Owner {
    Entity(Target),
    Block([i32; 3]),
}

pub(in crate::game) fn mob_slot(name: &str) -> Option<usize> {
    Some(match name {
        "mainhand" => 0,
        "offhand" => 1,
        "feet" => 2,
        "legs" => 3,
        "chest" => 4,
        "head" => 5,
        "body" => 6,
        "saddle" => 7,
        _ => return None,
    })
}

/// The highest slot number an entity can have: `horse.14`.
pub(in crate::game) const LAST_SLOT_ID: i32 = 514;

/// `LivingEntity.getEquipmentSlot`: the `EquipmentSlot` ordinal of a slot number.
fn equipment_index(id: i32) -> Option<usize> {
    let ordinal = match id {
        98..=103 => id - 98,
        105 | 106 => id - 99,
        _ => return None,
    };
    usize::try_from(ordinal).ok()
}
/// `name` against a group: `container.*` matches every `container.N`.
pub(in crate::game) fn matches_name(pattern: &str, name: &str) -> bool {
    match pattern.strip_suffix(".*") {
        Some(prefix) => name.starts_with(&format!("{prefix}.")),
        None => pattern == name,
    }
}

/// A command's integer result with `more` added; a total no `int` holds fails the command.
fn add_to_count(count: i32, more: impl TryInto<i32>) -> R<i32> {
    more.try_into()
        .ok()
        .and_then(|more| count.checked_add(more))
        .ok_or_else(|| err("command.failed", &[]))
}

fn slot_source_type_error(kind: &str) -> CommandError {
    err(
        "argument.resource_or_id.failed_to_parse",
        &[&format!("unknown slot source type {kind}")],
    )
}

impl crate::game::ServerGame<'_> {
    pub(in crate::game) fn owner_of(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        ctx: &Context,
        prefix: &str,
        many: bool,
    ) -> R<Vec<Owner>> {
        let kind = ctx
            .literals
            .iter()
            .filter(|l| matches!(l.as_str(), "entity" | "block"))
            .nth(usize::from(prefix == "source" && ctx.has("from")))
            .cloned()
            .unwrap_or_default();
        if kind == "block" {
            let p = self.block_pos_arg(lp, ctx, &format!("{prefix}Pos"))?;
            return Ok(vec![Owner::Block(p)]);
        }
        let targets = self.entities(lp, ctx, prefix, false)?;
        let _ = many;
        Ok(targets.into_iter().map(Owner::Entity).collect())
    }
    /// The slots a name (or wildcard group) addresses on an owner.
    pub fn slots_named(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        owner: &Owner,
        name: &str,
    ) -> Vec<Slot> {
        match owner {
            Owner::Block(p) => {
                let size = self.block_container_size(lp, *p).unwrap_or(0);
                (0..size)
                    .filter(|i| matches_name(name, &format!("container.{i}")))
                    .map(|i| Slot::Block(*p, i))
                    .collect()
            }
            Owner::Entity(target) => {
                let ids = slot_range_ids(name).unwrap_or_default();
                self.entity_slots(lp, *target, &ids)
            }
        }
    }
    /// `SlotProvider.getSlotsFromRange` on an entity: a number it has no slot for is left out.
    pub(in crate::game) fn entity_slots(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        target: Target,
        ids: &[i32],
    ) -> Vec<Slot> {
        if let Target::Guest(conn) = target {
            let slots =
                self.for_player(lp, target, |g, lp| g.entity_slots(lp, Target::Player, ids));
            return slots
                .unwrap_or_default()
                .into_iter()
                .map(|s| Slot::Guest(conn, Box::new(s)))
                .collect();
        }
        ids.iter()
            .filter_map(|id| Self::entity_slot(lp, target, *id))
            .collect()
    }
    /// `Entity.getSlot`.
    fn entity_slot(
        lp: &crate::game::server_side::ServerTurn,
        target: Target,
        id: i32,
    ) -> Option<Slot> {
        // Slot `id` as an index into the `size` slots numbered from `first`.
        let index = |first: i32, size: usize| {
            usize::try_from(id - first)
                .ok()
                .filter(|index| *index < size)
        };
        match target {
            Target::Player => match id {
                0..=35 => Some(Slot::Inv(index(0, 36)?)),
                98 => Some(Slot::MainHand),
                99 => Some(Slot::Offhand),
                // `armor` counts from the head down.
                100..=103 => Some(Slot::Armor(3 - index(100, 4)?)),
                105 | 106 => Some(Slot::Equipment(equipment_index(id)?)),
                200..=226 => Some(Slot::Ender(index(200, 27)?)),
                499 => Some(Slot::Cursor),
                500..=503 => Some(Slot::Craft(index(500, 4)?)),
                _ => None,
            },
            Target::Mob(mob) => {
                if let Some(slot) = equipment_index(id) {
                    return Some(Slot::Mob(mob, sunrise_items::equipment::SLOT_NAMES[slot]));
                }
                let row = crate::game::server_side::native_mob_refs::mob_read_row(lp, mob)?;
                let species = row.mob.species();
                if id == 499 {
                    return equine::is_chested(species).then_some(Slot::MountChest(mob));
                }
                let chest = mount_columns(row.mob, row.synced) * 3;
                index(300, carrier::inventory_slots(species))
                    .map(|i| Slot::Carrier(mob, i))
                    .or_else(|| index(500, chest).map(|i| Slot::Mount(mob, i)))
            }
            // A stand and the dragon hold the shared `Equipment`: every slot.
            Target::Stand(stand) => Some(Slot::Stand(stand, equipment_index(id)?)),
            Target::Dragon(dragon) => Some(Slot::Dragon(dragon, equipment_index(id)?)),
            Target::Frame(frame) => (id == 0).then_some(Slot::Frame(frame)),
            Target::Item(item) => (id == 0).then_some(Slot::Item(item)),
            // `getChestVehicleSlot` takes any index below `getContainerSize`.
            Target::Cart(cart) => {
                let size = super::body_by_id(&lp.common.lv.store, &lp.common.lv.bodies.carts, cart)
                    .map_or(0, |c| c.kind.slots());
                index(0, size).map(|i| Slot::Vehicle(cart, i))
            }
            // Empty on a boat without a chest.
            Target::Boat(boat) => {
                let size = super::body_by_id(&lp.common.lv.store, &lp.common.lv.bodies.boats, boat)
                    .map_or(0, |b| b.items.len());
                index(0, size).map(|i| Slot::Vehicle(boat, i))
            }
            _ => None,
        }
    }
    fn require_source_container(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        owner: &Owner,
    ) -> R<()> {
        match owner {
            Owner::Block(p) if self.block_container_size(lp, *p).is_none() => Err(err(
                "commands.item.source.not_a_container",
                &[&p[0], &p[1], &p[2]],
            )),
            _ => Ok(()),
        }
    }
    /// `ItemCommands.getSlotsFromProvider`: the stacks a command slot source addresses on the
    /// accessor's live owner, including registered mod copies.
    pub(in crate::game::server_side) fn command_slot_stacks(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        owner: &Owner,
        raw: &str,
    ) -> R<Vec<Option<ItemStack>>> {
        self.require_source_container(lp, owner)?;
        match self.resolved_slot_source(raw)? {
            Some(source) => self.inline_slot_stacks(lp, owner, &source),
            None => {
                let slots = self.slots_named(lp, owner, raw);
                Ok(self.slot_stacks(lp, slots))
            }
        }
    }
    /// `SlotCollection.size`: how many slots a command source addresses. Plain slots are not read,
    /// so an unopened container keeps its loot table.
    fn command_slot_count(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        owner: &Owner,
        raw: &str,
    ) -> R<usize> {
        self.require_source_container(lp, owner)?;
        match self.resolved_slot_source(raw)? {
            Some(source) => self.inline_slot_count(lp, owner, &source),
            None => Ok(self.slots_named(lp, owner, raw).len()),
        }
    }
    fn inline_slot_count(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        owner: &Owner,
        source: &serde_json::Value,
    ) -> R<usize> {
        if !slot_sources::has_registered_type(source) {
            return Ok(self.inline_slots(lp, owner, source).len());
        }
        let kind = slot_sources::source_kind(source);
        let terms = match kind.as_str() {
            "group" => source["terms"].as_array(),
            _ => source.as_array(),
        };
        if let Some(terms) = terms {
            let mut count = 0;
            for term in terms {
                count += self.inline_slot_count(lp, owner, term)?;
            }
            return Ok(count);
        }
        if kind == "limit_slots" {
            let count = self.inline_slot_count(lp, owner, &source["slot_source"])?;
            return Ok(count.min(slot_sources::limit(source)));
        }
        Ok(self.inline_slot_stacks(lp, owner, source)?.len())
    }
    fn slot_stacks(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        slots: Vec<Slot>,
    ) -> Vec<Option<ItemStack>> {
        slots
            .into_iter()
            .map(|slot| self.slot_get(lp, &slot))
            .collect()
    }
    /// Recurse an expanded slot source into stack copies.
    fn inline_slot_stacks(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        owner: &Owner,
        source: &serde_json::Value,
    ) -> R<Vec<Option<ItemStack>>> {
        if !slot_sources::has_registered_type(source) {
            let slots = self.inline_slots(lp, owner, source);
            return Ok(self.slot_stacks(lp, slots));
        }
        if let Some(terms) = source.as_array() {
            let mut out = Vec::new();
            for term in terms {
                out.extend(self.inline_slot_stacks(lp, owner, term)?);
            }
            return Ok(out);
        }
        match slot_sources::source_kind(source).as_str() {
            "group" => {
                let mut out = Vec::new();
                if let Some(terms) = source["terms"].as_array() {
                    for term in terms {
                        out.extend(self.inline_slot_stacks(lp, owner, term)?);
                    }
                }
                Ok(out)
            }
            "contents" => {
                let Some(component) = source["component"].as_str().and_then(Component::named)
                else {
                    return Ok(Vec::new());
                };
                let parents = self.inline_slot_stacks(lp, owner, &source["slot_source"])?;
                let mut out = Vec::new();
                for parent in parents.into_iter().flatten() {
                    out.extend(component.items(self.res.items(), &parent));
                }
                Ok(out)
            }
            "limit_slots" => {
                let mut stacks = self.inline_slot_stacks(lp, owner, &source["slot_source"])?;
                stacks.truncate(slot_sources::limit(source));
                Ok(stacks)
            }
            "filtered" => {
                let stacks = self.inline_slot_stacks(lp, owner, &source["slot_source"])?;
                let air = ItemStack::new("minecraft:air", 0);
                Ok(stacks
                    .into_iter()
                    .filter(|slot| {
                        self.loot_item_filter(
                            lp,
                            &source["item_filter"],
                            slot.as_ref().unwrap_or(&air),
                        )
                    })
                    .collect())
            }
            _ => self.registered_slot_stacks(lp, owner, source),
        }
    }
    fn registered_slot_stacks(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        owner: &Owner,
        source: &serde_json::Value,
    ) -> R<Vec<Option<ItemStack>>> {
        let kind = slot_sources::source_type_id(source);
        let entity = self
            .source_entity(lp)
            .map(|entity| self.target_type(lp, entity))
            .filter(|kind| !kind.is_empty());
        let [x, y, z] = self.source_position(lp);
        let target;
        let container = match owner {
            Owner::Block(position) => SlotSourceContainer::block(*position),
            Owner::Entity(entity) => {
                target = self.slot_container_entity(lp, *entity)?;
                SlotSourceContainer::entity(&target.0, target.1)
            }
        };
        match sunrise_gameplay_common::game::loot_types::resolve_registered_slot_source(
            &kind,
            source,
            entity.as_deref(),
            (x, y, z),
            container,
        ) {
            Ok(Some(copies)) => copies
                .into_iter()
                .map(|slot| {
                    let Some(copy) = slot else {
                        return Ok(None);
                    };
                    sunrise_items::loot_caps::slot_from_copy(&copy, self.res.items()).map_err(
                        |error| {
                            err(
                                "argument.resource_or_id.failed_to_parse",
                                &[&error.to_string()],
                            )
                        },
                    )
                })
                .collect(),
            Ok(None) => Err(slot_source_type_error(&kind)),
            Err(error) => Err(err("argument.resource_or_id.failed_to_parse", &[&error])),
        }
    }
    /// The type and position of an entity a command targets, for a slot source's CONTAINER.
    fn slot_container_entity(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        target: Target,
    ) -> R<(String, (f64, f64, f64))> {
        let kind = self.target_type(lp, target);
        match self.target_position(lp, target) {
            Some([x, y, z]) if !kind.is_empty() => Ok((kind, (x, y, z))),
            _ => Err(err("argument.entity.notfound.entity", &[])),
        }
    }
    /// `SlotCollection.itemCopies` / `size`: transforms apply to the
    /// collection, before a command's item predicate or item modifier.
    pub(in crate::game::server_side) fn inline_slots(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        owner: &Owner,
        source: &serde_json::Value,
    ) -> Vec<Slot> {
        if let Some(terms) = source.as_array() {
            return terms
                .iter()
                .flat_map(|s| self.inline_slots(lp, owner, s))
                .collect();
        }
        match slot_sources::source_kind(source).as_str() {
            "group" => source["terms"].as_array().map_or_else(Vec::new, |terms| {
                terms
                    .iter()
                    .flat_map(|s| self.inline_slots(lp, owner, s))
                    .collect()
            }),
            "slot_range" => self
                .slot_source_owner(lp, owner, source)
                .map_or_else(Vec::new, |owner| {
                    self.slots_named(lp, &owner, source["slots"].as_str().unwrap_or_default())
                }),
            "contents" => {
                let Some(component) = source["component"].as_str().and_then(Component::named)
                else {
                    return Vec::new();
                };
                let parents = self.inline_slots(lp, owner, &source["slot_source"]);
                parents
                    .into_iter()
                    .flat_map(|p| self.contents_slots(lp, p, component))
                    .collect()
            }
            "limit_slots" => {
                let mut slots = self.inline_slots(lp, owner, &source["slot_source"]);
                slots.truncate(slot_sources::limit(source));
                slots
            }
            "filtered" => {
                let slots = self.inline_slots(lp, owner, &source["slot_source"]);
                slots
                    .into_iter()
                    .filter(|slot| self.slot_filter(lp, slot, &source["item_filter"]))
                    .collect()
            }
            _ => Vec::new(),
        }
    }
    pub(in crate::game::server_side) fn slot_filter(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        slot: &Slot,
        filter: &serde_json::Value,
    ) -> bool {
        let stack = self
            .slot_get(lp, slot)
            .unwrap_or_else(|| ItemStack::new("minecraft:air", 0));
        self.loot_item_filter(lp, filter, &stack)
    }
    /// `SlotCollection.modifySlots` / `replaceSlotItems`: filters inspect the
    /// live stack when visited. Limits share the command's TrackingSelector
    /// count across owners and group terms, and count selected empty slots
    /// only for replacement (not modification).
    pub(in crate::game::server_side) fn command_slot_candidates(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        owner: &Owner,
        raw: &str,
    ) -> R<Vec<SlotCandidate>> {
        if let Owner::Block(p) = owner
            && self.block_container_size(lp, *p).is_none()
        {
            return Err(err(
                "commands.item.target.not_a_container",
                &[&p[0], &p[1], &p[2]],
            ));
        }
        if let Some(source) = self.resolved_slot_source(raw)? {
            let mut out = Vec::new();
            self.slot_candidates(lp, owner, &source, &[], usize::MAX, &mut out)?;
            Ok(out)
        } else {
            Ok(self
                .slots_named(lp, owner, raw)
                .into_iter()
                .map(|slot| SlotCandidate {
                    slot,
                    filters: Vec::new(),
                    limit: usize::MAX,
                })
                .collect())
        }
    }
    /// `CompositeSlotSource.provide` and `TransformedSlotSource.provide`:
    /// carry each leaf's filters and selection bound into live writes.
    pub(in crate::game::server_side) fn slot_candidates(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        owner: &Owner,
        source: &serde_json::Value,
        filters: &[serde_json::Value],
        limit: usize,
        out: &mut Vec<SlotCandidate>,
    ) -> R<()> {
        if let Some(terms) = source.as_array() {
            for term in terms {
                self.slot_candidates(lp, owner, term, filters, limit, out)?;
            }
            return Ok(());
        }
        match slot_sources::source_kind(source).as_str() {
            "group" => {
                if let Some(terms) = source["terms"].as_array() {
                    for term in terms {
                        self.slot_candidates(lp, owner, term, filters, limit, out)?;
                    }
                }
            }
            "slot_range" => {
                let Some(owner) = self.slot_source_owner(lp, owner, source) else {
                    return Ok(());
                };
                for slot in
                    self.slots_named(lp, &owner, source["slots"].as_str().unwrap_or_default())
                {
                    out.push(SlotCandidate {
                        slot,
                        filters: filters.to_vec(),
                        limit,
                    });
                }
            }
            "contents" => {
                self.refuse_copy_only_slot_source(&source["slot_source"])?;
                if let Some(component) = source["component"].as_str().and_then(Component::named) {
                    for parent in self.inline_slots(lp, owner, &source["slot_source"]) {
                        out.push(SlotCandidate {
                            slot: Slot::Contents(Box::new(parent), component),
                            filters: filters.to_vec(),
                            limit,
                        });
                    }
                }
            }
            "filtered" => {
                let mut filters = filters.to_vec();
                filters.push(source["item_filter"].clone());
                self.slot_candidates(lp, owner, &source["slot_source"], &filters, limit, out)?;
            }
            "limit_slots" => self.slot_candidates(
                lp,
                owner,
                &source["slot_source"],
                filters,
                limit.min(slot_sources::limit(source)),
                out,
            )?,
            "empty" => {}
            _ => {
                return Err(slot_source_type_error(&slot_sources::source_type_id(
                    source,
                )));
            }
        }
        Ok(())
    }
    /// Registered mod sources answer stack copies, so `/item` cannot write them.
    fn refuse_copy_only_slot_source(&self, source: &serde_json::Value) -> R<()> {
        if let Some(terms) = source.as_array() {
            for term in terms {
                self.refuse_copy_only_slot_source(term)?;
            }
            return Ok(());
        }
        match slot_sources::source_kind(source).as_str() {
            "group" => {
                if let Some(terms) = source["terms"].as_array() {
                    for term in terms {
                        self.refuse_copy_only_slot_source(term)?;
                    }
                }
                Ok(())
            }
            "contents" | "filtered" | "limit_slots" => {
                self.refuse_copy_only_slot_source(&source["slot_source"])
            }
            "slot_range" | "empty" => Ok(()),
            _ => Err(slot_source_type_error(&slot_sources::source_type_id(
                source,
            ))),
        }
    }
    /// `SlotSelector.TrackingSelector.trySelectSlot`: count only slots that
    /// pass the predicate, before attempting the setter.
    pub(in crate::game) fn select_slot(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        candidate: &SlotCandidate,
        selected: &mut usize,
        nonempty: bool,
    ) -> bool {
        if *selected >= candidate.limit
            || (nonempty && self.slot_get(lp, &candidate.slot).is_none())
            || !candidate
                .filters
                .iter()
                .all(|f| self.slot_filter(lp, &candidate.slot, f))
        {
            return false;
        }
        *selected += 1;
        true
    }
    pub(in crate::game::server_side) fn slot_accepts(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        s: &Slot,
        stack: Option<&ItemStack>,
    ) -> bool {
        let Slot::Block(p, i) = s else {
            return true;
        };
        // `Container.canPlaceItem`: a pot takes anything.
        if self.is_decorated_pot(lp, *p) {
            return true;
        }
        let air = ItemStack {
            item: "minecraft:air".into(),
            count: 0,
            damage: 0,
            extra: None,
        };
        self.block_can_place(lp, *p, *i, stack.unwrap_or(&air))
    }
    /// `BlockItemAccessor.getContainer`: the size of the `Container` at `p`, `None` for a block
    /// entity that is none, such as a mod's whose slots are for its item handler only.
    pub(in crate::game::server_side) fn block_container_size(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        p: [i32; 3],
    ) -> Option<usize> {
        let world = &lp.common.lv.world;
        let state = world.block(p[0], p[1], p[2]);
        let Some(entity) = world.block_entities.get(&(p[0], p[1], p[2])) else {
            return self.is_decorated_pot(lp, p).then_some(1);
        };
        let size = match entity {
            BlockEntity::Mod(_) => world
                .block_entities
                .mod_container(state.0)
                .filter(|c| !c.handler_only)
                .map_or(0, |c| c.slots),
            entity => {
                let name = &self.common.res.facts().get(state).name;
                entity.container_slots(name).len()
            }
        };
        (size > 0).then_some(size)
    }
    /// `LivingEntity.createEquipmentSlotAccess`'s predicate for the slots of a
    /// living entity that are not the head or a hand: an empty stack, or
    /// one whose `getEquipmentSlotForItem` is this very slot. That is the
    /// item's `equippable` slot when the entity's `canUseSlot` allows it, else
    /// MAINHAND; its `allowed_entities` are not asked. A stand refuses body,
    /// saddle and the slots its `DisabledSlots` lock; a mob asks
    /// `mob_can_use_slot`; a player and the dragon allow every slot. A sulfur
    /// cube puts every swallowable item in its body, whatever the item's
    /// `equippable` says. Every other slot takes anything.
    pub(in crate::game::server_side) fn equipment_slot_accepts(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        slot: &Slot,
        stack: &Option<ItemStack>,
    ) -> bool {
        use sunrise_gameplay::dispense_rules::{Slot as Equip, mob_can_use_slot};
        use sunrise_items::equipment::{BODY, CHEST, FEET, LEGS, MAINHAND, SADDLE, SLOT_NAMES};
        use sunrise_sim::entities::ArmorStand;
        use sunrise_sim::mobs::{MobRead, Species, sulfur_cube};
        // Whose `canUseSlot` decides; a stale id has no slot to use.
        #[derive(Clone, Copy)]
        enum Holder<'a> {
            Stand(Option<&'a ArmorStand>),
            Mob(Option<MobRead<'a>>),
            Every,
        }
        let (index, holder) = match slot {
            Slot::Stand(id, i) => (
                *i,
                Holder::Stand(super::body_by_id(
                    &lp.common.lv.store,
                    &lp.common.lv.bodies.armor_stands,
                    *id,
                )),
            ),
            Slot::Dragon(_, i) | Slot::Equipment(i) => (*i, Holder::Every),
            Slot::Guest(_, inner) => return self.equipment_slot_accepts(lp, inner, stack),
            Slot::Armor(i @ 1..=3) => ([CHEST, LEGS, FEET][*i - 1], Holder::Every),
            Slot::Mob(id, key) => match SLOT_NAMES.iter().position(|n| n == key) {
                Some(index) => (
                    index,
                    Holder::Mob(crate::game::server_side::native_mob_refs::mob_read_row(
                        lp, *id,
                    )),
                ),
                None => return true,
            },
            _ => return true,
        };
        let Some(stack) = stack else { return true };
        if ![FEET, LEGS, CHEST, BODY, SADDLE].contains(&index) {
            return true;
        }
        // SulfurCube.getEquipmentSlotForItem: a swallowable item is a body item.
        if let Holder::Mob(Some(m)) = holder
            && m.mob.species() == Species::SulfurCube
            && sulfur_cube::swallowable(m.mob, &stack.item)
        {
            return index == BODY;
        }
        let usable = |s: Equip| match holder {
            Holder::Stand(Some(a)) => {
                !matches!(s, Equip::Body | Equip::Saddle) && !a.is_disabled(s as usize)
            }
            Holder::Mob(Some(m)) => mob_can_use_slot(m.mob, m.synced, s),
            Holder::Stand(None) | Holder::Mob(None) => false,
            Holder::Every => true,
        };
        let worn = self
            .equippable_slot_sound(stack)
            .map(|(s, _)| s)
            .filter(|s| usable(*s));
        worn.map_or(MAINHAND, |s| s as usize) == index
    }
    /// `SlotAccess.set` of a command: `slot_set` when the slot's predicate
    /// takes the stack. A mod's `set_equipment` calls `slot_set` itself and is
    /// not asked.
    pub(in crate::game::server_side) fn slot_set_by_command(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        slot: &Slot,
        stack: Option<ItemStack>,
    ) -> bool {
        self.equipment_slot_accepts(lp, slot, &stack) && self.slot_set(lp, slot, stack)
    }
    /// Put a stack (or nothing) in a slot; false when the slot cannot take it.
    pub fn slot_set(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        s: &Slot,
        stack: Option<ItemStack>,
    ) -> bool {
        self.slot_set_with_effects(lp, s, stack, true)
    }

    pub(in crate::game::server_side) fn owner_holder(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        o: &Owner,
    ) -> Holder {
        match o {
            Owner::Entity(t) => Holder {
                name: String::new(),
                text: self.target_name(lp, *t),
                display: None,
            },
            Owner::Block(p) => Holder {
                name: String::new(),
                text: Text::literal(format!("{}, {}, {}", p[0], p[1], p[2])),
                display: None,
            },
        }
    }
    pub(in crate::game::server_side) fn stack_name(&self, s: &ItemStack) -> Text {
        self.stack_display_name(s)
    }
    pub(in crate::game::server_side) fn item_from_input(
        &self,
        ctx: &Context,
    ) -> R<Option<ItemStack>> {
        let Some(Arg::Item(input)) = ctx.get("item") else {
            return Ok(None);
        };
        let count = Self::int(ctx, "count").unwrap_or(1).max(1) as u32;
        self.command_item_stack(input, count).map(Some)
    }
    /// `ItemInput.createItemStack`, shared by vanilla commands and native arguments.
    pub(in crate::game) fn command_item_stack(
        &self,
        ItemInput { id, components, .. }: &ItemInput,
        count: u32,
    ) -> R<ItemStack> {
        let (damage, extra) = match components
            .as_deref()
            .map(sunrise_items::item_data::command_components)
        {
            Some(Ok(tag)) => sunrise_items::item_data::decode_components(Some(&tag)),
            Some(Err(e)) => return Err(CommandError::new(Text::literal(e))),
            None => (0, None),
        };
        let mut stack = ItemStack {
            item: id.as_str().into(),
            count,
            damage,
            extra,
        };
        stack.settle(self.items());
        // ItemInput.createItemStack: a count above the stack's max (its
        // max_stack_size component, else the item's) is refused.
        let max_stack = self.stack_max_size(&stack);
        if count > max_stack {
            return Err(err("arguments.item.overstacked", &[id, &max_stack]));
        }
        // ItemInput.createItemStack validates effective components after count.
        // Materialization currently discards removals, so inspect the validated
        // command patch itself without changing the stack or its saved patch.
        let components = self.item_validation_components(id, components.as_deref())?;
        if components.get(&"minecraft:max_damage".to_owned()).is_some()
            && sunrise_world::datafix::dynamic::as_int(
                components.get(&"minecraft:max_stack_size".to_owned()),
                1,
            ) > 1
        {
            return Err(err(
                "arguments.item.malformed",
                &[&"Item cannot be both damageable and stackable"],
            ));
        }
        Ok(stack)
    }
    /// ItemInput.createItemStack: read-only view of the two prototype components used by this command
    /// validation, with all typed patch operations (including removals).
    pub fn item_validation_components(
        &self,
        id: &str,
        components: Option<&str>,
    ) -> R<sunrise_world::component_patch::ComponentMap<String, Tag>> {
        use sunrise_command::{Reader, args::read_identifier, snbt::parse_tag_argument};
        use sunrise_world::component_patch::{ComponentMap, Patch, Prototype};
        let mut prototype = Vec::new();
        if let Some(item) = self.items().get(id) {
            for (key, value) in [
                ("minecraft:max_damage", item.max_damage),
                ("minecraft:max_stack_size", item.max_stack),
            ] {
                if item.components.iter().any(|component| component == key) {
                    prototype.push((key.to_owned(), Tag::Int(value as i32)));
                }
            }
        }
        let mut patch = Vec::new();
        if let Some(components) = components {
            // ItemInput has already validated IDs, values and duplicates. Reuse
            // its token/value parsers; do not derive removals from saved output.
            let mut reader = Reader::new(components);
            reader.expect('[')?;
            reader.skip_whitespace();
            while reader.can_read() && reader.peek() != ']' {
                let removed = reader.peek() == '!';
                if removed {
                    reader.skip();
                }
                let key = read_identifier(&mut reader)?;
                reader.skip_whitespace();
                let value = if removed {
                    None
                } else {
                    reader.expect('=')?;
                    reader.skip_whitespace();
                    Some(parse_tag_argument(&mut reader)?)
                };
                patch.push((key, value));
                reader.skip_whitespace();
                if reader.peek() == ']' {
                    break;
                }
                reader.expect(',')?;
                reader.skip_whitespace();
            }
            reader.expect(']')?;
        }
        Ok(ComponentMap::from_patch(
            Prototype::new(prototype),
            &Patch::new(patch),
        ))
    }
    pub(in crate::game) fn parse_inline_item_modifier(raw: &str) -> R<(serde_json::Value, Tag)> {
        let (tag, _) =
            sunrise_core::nbt::parse_snbt(raw).map_err(|e| err("argument.nbt.invalid", &[&e]))?;
        let value = sunrise_game_data::scoreboard::codec_tag_to_json(&tag);
        sunrise_world::loot::validate_item_modifier(&value)
            .map_err(|e| err("argument.nbt.invalid", &[&e]))?;
        Ok((value, tag))
    }
    /// `if items` and `if slots`: how many items match / how many slots.
    pub(in crate::game::server_side) fn condition_items(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        c: &Context,
    ) -> R<(bool, i32)> {
        let owners = self.owner_of(lp, c, "source", true)?;
        let Some(Arg::Str(slot_name)) = c.get("slots").cloned() else {
            return Ok((false, 0));
        };
        let predicate = match c.get("item_predicate") {
            Some(Arg::Item(p)) => Some((p.clone(), self.item_tests(p))),
            _ => None,
        };
        let mut count = 0_i32;
        for o in owners {
            let Some((predicate, tests)) = &predicate else {
                let slots = self.command_slot_count(lp, &o, &slot_name)?;
                count = add_to_count(count, slots)?;
                continue;
            };
            let stacks = self.command_slot_stacks(lp, &o, &slot_name)?;
            for stack in stacks.into_iter().flatten() {
                if self.stack_passes(predicate, tests, &stack) {
                    count = add_to_count(count, stack.count)?;
                }
            }
        }
        Ok((count > 0, count))
    }
}

/// Edit a stack's components as their saved compound.
#[allow(dead_code)]
pub(in crate::game) fn edit_components(
    stack: &mut ItemStack,
    f: impl FnOnce(&mut sunrise_core::nbt::Compound),
) {
    let mut c = match sunrise_items::item_data::component_snapshot(stack) {
        Some(Tag::Compound(c)) => c,
        _ => sunrise_core::nbt::Compound::new(),
    };
    f(&mut c);
    let tag = Tag::Compound(c);
    let (damage, extra) = sunrise_items::item_data::decode_components(Some(&tag));
    stack.damage = damage;
    stack.extra = extra;
    stack.tidy();
}
/// `SetCustomDataFunction.run`: `CustomData.update(stack, tag -> tag.merge(value))`.
#[allow(dead_code)]
pub(in crate::game) fn set_custom_data(stack: &mut ItemStack, value: &Tag) {
    edit_components(stack, |c| {
        let mut data = match c.get_str("minecraft:custom_data") {
            Some(t @ Tag::Compound(_)) => sunrise_core::nbt::copy_tag(t),
            _ => Tag::Compound(Default::default()),
        };
        merge_compound(&mut data, value);
        // Vanilla CustomData.update removes the component when the result is empty.
        if matches!(&data, Tag::Compound(m) if m.is_empty()) {
            c.remove_str("minecraft:custom_data");
        } else {
            c.insert("minecraft:custom_data".into(), data);
        }
    });
}
/// `CompoundTag.merge`: nested compounds merge, other values replace.
#[allow(dead_code)]
pub(in crate::game) fn merge_compound(into: &mut Tag, from: &Tag) {
    let (Tag::Compound(a), Tag::Compound(b)) = (into, from) else {
        return;
    };
    for (k, v) in b {
        match (a.get_mut(k), v) {
            (Some(existing @ Tag::Compound(_)), Tag::Compound(_)) => merge_compound(existing, v),
            _ => {
                a.insert(k.clone(), sunrise_core::nbt::copy_tag(v));
            }
        }
    }
}
/// `ListOperation.apply` (`mode`: replace_all, replace_section, insert,
/// append) with a 256-entry limit (`SetLoreFunction`'s). An append, insert or section
/// replacement that cannot be done, an offset past the end or a result over the limit, gives
/// the old list back unchanged, as vanilla does (it logs an error). `replace_all` is the new
/// list as it is in vanilla, whose `ItemLore` then refuses more than 256 lines; here it is cut.
#[allow(dead_code)]
pub(in crate::game) fn list_operation(
    m: &serde_json::Value,
    old: Vec<Tag>,
    new: Vec<Tag>,
) -> Vec<Tag> {
    const LIMIT: usize = 256;
    let offset = m["offset"].as_u64().unwrap_or(0) as usize;
    match m["mode"].as_str().unwrap_or("") {
        "replace_all" => {
            let mut out = new;
            out.truncate(LIMIT);
            out
        }
        "insert" => {
            if offset > old.len() || old.len() + new.len() > LIMIT {
                return old;
            }
            let mut out = old[..offset].to_vec();
            out.extend(new);
            out.extend_from_slice(&old[offset..]);
            out
        }
        "replace_section" => {
            if offset > old.len() {
                return old;
            }
            let size = m["size"].as_u64().map_or(new.len(), |s| s as usize);
            let mut out = old[..offset].to_vec();
            out.extend(new);
            let end = offset.saturating_add(size);
            if end < old.len() {
                out.extend_from_slice(&old[end..]);
            }
            if out.len() > LIMIT {
                return old;
            }
            out
        }
        _ => {
            if old.len() + new.len() > LIMIT {
                return old;
            }
            let mut out = old;
            out.extend(new);
            out
        }
    }
}

/// `ListOperation.Append/Insert/ReplaceSection.apply` with `/item modify`'s lore limit of 256
/// (`SetLoreFunction` passes 256): an operation that cannot be done logs an error in vanilla and
/// gives the old list back unchanged. The expected lists are worked out from the vanilla bytecode
/// (see the pull request), not from the code under test.
#[cfg(test)]
pub(in crate::game) mod list_operation_tests {
    use super::*;
    use serde_json::json;

    fn ints(range: std::ops::Range<i32>) -> Vec<Tag> {
        range.map(Tag::Int).collect()
    }

    #[test]
    fn an_append_that_would_pass_256_entries_changes_nothing() {
        let old = ints(0..250);
        let m = json!({"mode": "append"});
        // 250 + 7 = 257 is over the limit: the old list, whole.
        assert_eq!(list_operation(&m, old.clone(), ints(1000..1007)), old);
        // 250 + 6 = 256 is exactly the limit: all of it.
        let mut full = old.clone();
        full.extend(ints(1000..1006));
        assert_eq!(list_operation(&m, old, ints(1000..1006)), full);
    }

    #[test]
    fn an_insert_past_the_end_or_over_the_limit_changes_nothing() {
        let old = ints(0..3);
        let at = |offset| json!({"mode": "insert", "offset": offset});
        // Offset 4 is past the end of three entries.
        assert_eq!(list_operation(&at(4), old.clone(), ints(9..10)), old);
        // Offset 3 is the end: an insert there is an append.
        assert_eq!(
            list_operation(&at(3), old.clone(), ints(9..11)),
            [0, 1, 2, 9, 10].map(Tag::Int)
        );
        // Offset 1 in the middle.
        assert_eq!(
            list_operation(&at(1), old, ints(9..11)),
            [0, 9, 10, 1, 2].map(Tag::Int)
        );
        // 255 + 2 = 257 is over the limit, at any offset.
        let big = ints(0..255);
        assert_eq!(list_operation(&at(0), big.clone(), ints(9..11)), big);
    }

    #[test]
    fn a_section_replaced_past_the_end_or_over_the_limit_changes_nothing() {
        let old = ints(0..4);
        let section = |offset, size: Option<u64>| {
            let mut m = json!({"mode": "replace_section", "offset": offset});
            if let Some(size) = size {
                m["size"] = json!(size);
            }
            m
        };
        // Offset 5 is past the end of four entries.
        assert_eq!(
            list_operation(&section(5, None), old.clone(), ints(9..10)),
            old
        );
        // Offset 4 is the end: nothing to replace, the new entries go after.
        assert_eq!(
            list_operation(&section(4, None), old.clone(), ints(9..10)),
            [0, 1, 2, 3, 9].map(Tag::Int)
        );
        // Entries 1 and 2 (size 2) become one entry.
        assert_eq!(
            list_operation(&section(1, Some(2)), old.clone(), ints(9..10)),
            [0, 9, 3].map(Tag::Int)
        );
        // No size: as many entries as the new ones.
        assert_eq!(
            list_operation(&section(0, None), ints(0..3), ints(7..9)),
            [7, 8, 2].map(Tag::Int)
        );
        // 256 entries, one replaced by two: 257 is over the limit.
        let full = ints(0..256);
        assert_eq!(
            list_operation(&section(0, Some(1)), full.clone(), ints(9..11)),
            full
        );
    }

    #[test]
    fn replacing_everything_gives_the_new_list() {
        let m = json!({"mode": "replace_all"});
        assert_eq!(
            list_operation(&m, ints(0..3), ints(7..9)),
            [7, 8].map(Tag::Int)
        );
    }
}

#[cfg(test)]
pub(in crate::game) mod registered_slot_source_read_tests {}

#[cfg(any(test, feature = "test-support"))]
pub mod registered_slot_source_preservation_tests {
    #[allow(unused_imports)]
#[cfg(any())]
pub(in crate::game) use crate::game::server_side::commands_server::items::registered_slot_source_preservation_tests::scene;

    pub fn count(
        game: &mut crate::game::ServerGame<'_>,
        lp: &mut crate::game::server_side::ServerTurn,
        expected: i32,
    ) {
        assert!(game.run_command(lp, "execute store result score #r slotprobe run execute if slots block 0 100 0 parity:first_three"));
        assert_eq!(
            game.score.board.score("#r", "slotprobe").unwrap().value,
            expected
        );
    }
}

#[cfg(test)]
pub(in crate::game) mod set_custom_data_tests {
    use super::*;

    #[test]
    fn merging_an_empty_tag_into_a_stack_without_custom_data_adds_no_component() {
        let mut stack = ItemStack::new("minecraft:stick", 1);
        set_custom_data(&mut stack, &Tag::Compound(Default::default()));
        let saved = sunrise_items::item_data::component_snapshot(&stack);
        assert!(saved.is_none_or(|c| c.get("minecraft:custom_data").is_none()));
    }
}

#[cfg(test)]
pub(in crate::game) mod transient_modifier_tests {

    #[test]
    fn inline_command_modifier_refuses_whole_sequence_before_execution() {
        let error = crate::game::ServerGame::parse_inline_item_modifier(
            r#"[{type:"minecraft:set_count",count:2},{type:"minecraft:set_components",components:{"!minecraft:creative_slot_lock":{}}}]"#,
        ).unwrap_err();
        let message = format!("{error:?}");
        assert!(message.contains("minecraft:creative_slot_lock"));
        assert!(message.contains("not a persistent component"));
        let (accepted, _) = crate::game::ServerGame::parse_inline_item_modifier(
            r#"[{type:"minecraft:copy_components",source:"block_entity",include:["minecraft:additional_trade_cost"]},{type:"minecraft:set_custom_data",tag:{components:{"minecraft:map_post_processing":"opaque"}}}]"#,
        ).unwrap();
        assert_eq!(accepted.as_array().unwrap().len(), 2);
        assert_eq!(
            accepted[1]["tag"]["components"]["minecraft:map_post_processing"],
            "opaque"
        );
    }
}

#[cfg(test)]
pub(in crate::game) mod item_entity_contents_tests;

#[cfg(test)]
mod slot_id_tests {
    use super::{LAST_SLOT_ID, equipment_index};
    use sunrise_items::equipment::SLOT_NAMES;
    use sunrise_world::loot::pool::slot_range_ids;

    #[test]
    fn equipment_slot_names_have_their_ordinals() {
        for (name, slot) in [
            ("weapon", "mainhand"),
            ("weapon.mainhand", "mainhand"),
            ("weapon.offhand", "offhand"),
            ("armor.feet", "feet"),
            ("armor.legs", "legs"),
            ("armor.chest", "chest"),
            ("armor.head", "head"),
            ("armor.body", "body"),
            ("saddle", "saddle"),
        ] {
            let ids = slot_range_ids(name).unwrap();
            assert_eq!(SLOT_NAMES[equipment_index(ids[0]).unwrap()], slot, "{name}");
        }
        assert_eq!(equipment_index(97), None);
        assert_eq!(equipment_index(104), None);
        assert_eq!(equipment_index(107), None);
    }

    #[test]
    fn no_slot_name_goes_past_the_last_slot_number() {
        let last = sunrise_command::args::slot_ranges()
            .iter()
            .flat_map(|(name, _)| slot_range_ids(name).unwrap())
            .max();
        assert_eq!(last, Some(LAST_SLOT_ID));
    }
}

#[cfg(test)]
mod enchantment_predicate_tests;

#[cfg(test)]
mod equipment_slot_access_tests;

#[cfg(test)]
mod registered_component_predicate_tests;

#[cfg(test)]
mod vehicle_slot_tests;

use sunrise_gameplay_common::game::tables::GameItems as _;

use sunrise_gameplay_common::game::commands_common::CommandsCommonGameExt1 as _;

use sunrise_gameplay_common::game::commands_common::CommandsCommonGameExt2 as _;
