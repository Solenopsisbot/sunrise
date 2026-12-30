//! The game side of piglins (`PiglinAi`): spotting and picking up gold,
//! bartering when the admiring is over, and anger at players who open
//! their chests or mine their gold.
use crate::game::ServerGame;
use sunrise_core::{geometry::Vec3, random::RandomSource};
use sunrise_sim::store::{base::EntityBase, key::EntityKey};
use {
    sunrise_items::items::ItemStack, sunrise_sim::first_person_sim::SwingAnimation,
    sunrise_sim::mobs::Mob, sunrise_sim::mobs::Species,
    sunrise_sim::mobs::carrier::inventory_slots, sunrise_sim::mobs::equip,
    sunrise_sim::mobs::equip::Slot, sunrise_sim::mobs::finalize::OFFHAND,
    sunrise_sim::mobs::finalize::SLOT_NAMES, sunrise_sim::mobs::finalize::item_stack,
    sunrise_sim::mobs::finalize::set_drop_chance, sunrise_sim::mobs::finalize::set_item_stack,
    sunrise_sim::mobs::finalize::set_slot_enchantments,
    sunrise_sim::mobs::finalize::stored_drop_chance, sunrise_sim::mobs::piglin::ADMIRE,
    sunrise_sim::mobs::piglin::eat, sunrise_sim::mobs::piglin::has_eaten_recently,
    sunrise_sim::mobs::piglin::is_idle,
};

impl ServerGame<'_> {
    /// `ZombifiedPiglin.alertOthers`: keep the source's player binding and
    /// refuse recipients that already have a target or are allied to it.
    pub(in crate::game::server_side) fn piglin_alert_target(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        alert: sunrise_sim::mobs::undead::PiglinAlert,
    ) {
        use sunrise_sim::mobs::Who;
        let sunrise_sim::mobs::undead::PiglinAlert {
            mob,
            source,
            target,
        } = alert;
        let player = self
            .server
            .lan
            .as_ref()
            .and_then(|host| {
                let key = sunrise_gameplay_common::game::resident_memory::resolve_entity_key(
                    &lp.common.lv.store,
                    source,
                )?;
                let inc = lp.common.lv.bodies.living(key)?.selected?;
                Some(host.hub.guests.by_incarnation(inc)?.conn)
            })
            .or(self.server.players.actor_conn());
        let target_team = match target {
            Who::Mob(id) => self.mob_team(lp, id),
            Who::Player => match player {
                Some(conn) => self
                    .command_guest(conn)
                    .and_then(|guest| self.common.score.board.players_team(&guest.name)),
                None => self.player_team(lp),
            },
        };
        if target == Who::Mob(mob)
            || sunrise_game_data::scoreboard::teams_allied(self.mob_team(lp, mob), target_team)
            || self
                .mob_object(lp, mob)
                .is_none_or(|other| other.ai.target.is_some())
        {
            return;
        }
        self.set_event_ai_target(lp, mob, Some(target), player);
    }

    /// `ItemStack.has(DataComponents.BLOCKS_ATTACKS)` for an item id.
    fn item_blocks_attacks(&self, item: &str) -> bool {
        self.common
            .res
            .items()
            .get(item)
            .is_some_and(|i| i.blocks_attacks.is_some())
    }
    /// `PiglinAi.isLovedItem` or a preferred weapon (`Piglin.canReplaceCurrentItem`).
    fn piglin_wanted(&self, m: &Mob, item: &str) -> bool {
        self.piglin_loved(item)
            || !m.is_baby() && self.item_in_tag("minecraft:piglin_preferred_weapons", item)
    }
    /// The `SLOT_NAMES` index `getEquipmentSlotForItem` picks: the
    /// `equippable` slot (armour, a shield's off hand), else the main hand.
    fn piglin_slot(&self, item: &str) -> usize {
        let slot = self
            .common
            .res
            .items()
            .get(item)
            .and_then(|i| i.equip_slot.as_deref())
            .filter(|s| matches!(*s, "head" | "chest" | "legs" | "feet" | "offhand"))
            .unwrap_or("mainhand");
        SLOT_NAMES.iter().position(|n| *n == slot).unwrap_or(0)
    }
    /// `Piglin.canReplaceCurrentItem`: an empty slot takes anything, a
    /// `PREVENT_ARMOR_CHANGE` piece stays, a wanted item replaces an unwanted
    /// one and never the other way round; when both or neither are wanted,
    /// `Mob.canReplaceCurrentItem` compares armour or weapons.
    fn piglin_can_replace(&self, m: &Mob, stack: &ItemStack, slot: usize) -> bool {
        let Some(current) = item_stack(m, slot) else {
            return true;
        };
        let new_wanted = self.piglin_wanted(m, &stack.item);
        let current_wanted = self.piglin_wanted(m, &current.item);
        let slot = [
            Slot::MainHand,
            Slot::OffHand,
            Slot::Feet,
            Slot::Legs,
            Slot::Chest,
            Slot::Head,
        ]
        .get(slot)
        .copied()
        .unwrap_or(Slot::MainHand);
        let new = self.stack_facts(m, stack, slot);
        let worn = self.stack_facts(m, &current, slot);
        // `getPreferredWeaponType` is the preferred-weapons tag for adults.
        let preferred = (!m.is_baby()).then(|| {
            (
                self.item_in_tag("minecraft:piglin_preferred_weapons", &stack.item),
                self.item_in_tag("minecraft:piglin_preferred_weapons", &current.item),
            )
        });
        piglin_replace(new_wanted, current_wanted, &new, &worn, slot, preferred)
    }
    /// `SimpleContainer.canAddItem` on the piglin's eight slots.
    fn piglin_can_add(&self, m: &Mob, stack: &ItemStack) -> bool {
        m.extra.inventory.can_add(
            stack,
            self.piglin_max_stack(&stack.item),
            inventory_slots(Species::Piglin),
        )
    }
    fn piglin_max_stack(&self, item: &str) -> u32 {
        self.items().get(item).map_or(64, |i| i.max_stack)
    }
    /// `PiglinAi.wantsToPickup`: babies ignore their own item tag, but can
    /// pick up currency and other loved items just like adults.
    fn piglin_wants(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        m: &Mob,
        stack: &ItemStack,
    ) -> bool {
        let item = &*stack.item;
        if m.is_baby() && self.item_in_tag("minecraft:ignored_by_piglin_babies", item)
            || self.item_in_tag("minecraft:piglin_repellents", item)
        {
            return false;
        }
        if m.extra.piglin.admire_disabled.present() && m.ai.target.is_some() {
            return false;
        }
        let holds_loved = m.extra.off_hand_id().is_some_and(|o| self.piglin_loved(o));
        if self.piglin_currency(lp, stack) {
            return !holds_loved;
        }
        let space = self.piglin_can_add(m, stack);
        if item == "minecraft:gold_nugget" {
            space
        } else if self.item_in_tag("minecraft:piglin_food", item) {
            !has_eaten_recently(m) && space
        } else if self.piglin_loved(item) {
            !holds_loved && space
        } else {
            self.piglin_can_replace(m, stack, self.piglin_slot(item))
        }
    }
    /// `Mob.equipItemIfPossible` for a piglin: put it in its slot when that
    /// slot takes it (an armour piece that cannot replace what is worn goes
    /// to an empty main hand), dropping what it replaces by drop chance.
    fn piglin_equip(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        key: EntityKey,
        stack: &ItemStack,
    ) -> bool {
        let item = &*stack.item;
        let mut slot = self.piglin_slot(item);
        let Some((m, base)) = piglin_row(lp, key) else {
            return false;
        };
        let at = base.position().components();
        let mut replace = self.piglin_can_replace(m, stack, slot);
        if slot > 1 && !replace {
            slot = 0;
            replace = m.extra.main_hand_id().is_none();
        }
        if !replace {
            return false;
        }
        let Some(m) = lp.common.lv.bodies.mobs.get_mut(key) else {
            return false;
        };
        let old = item_stack(m, slot);
        let chance = stored_drop_chance(m, slot);
        let drop_old = old.is_some() && (m.random.next_float() - 0.1).max(0.0) < chance;
        // The piglin keeps the stack whole: its components, enchantments and trim.
        set_item_stack(
            m,
            slot,
            ItemStack {
                count: 1,
                ..stack.clone()
            },
        );
        // setItemSlotAndDropWhenKilled, then persistenceRequired.
        set_drop_chance(m, slot, 2.0);
        m.persistent = true;
        if let (true, Some(old)) = (drop_old, old) {
            self.spawn_item_own(lp, old, at, 10);
        }
        true
    }
    /// `PiglinAi.putInInventory`: what does not fit is thrown at a random
    /// spot nearby.
    fn piglin_stash(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        key: EntityKey,
        stack: ItemStack,
    ) {
        let max = self.piglin_max_stack(&stack.item);
        let Some(at) = lp.common.lv.store.base(key).map(EntityBase::position) else {
            return;
        };
        let Some(m) = lp.common.lv.bodies.mobs.get_mut(key) else {
            return;
        };
        let size = inventory_slots(Species::Piglin);
        let Some(stack) = m.extra.inventory.add(stack, max, size) else {
            return;
        };
        let r = lp.common.lv.world.random.get_mut();
        let to = [
            at.x + f64::from(r.next_float() * 8.0 - 4.0),
            at.y + 1.0,
            at.z + f64::from(r.next_float() * 8.0 - 4.0),
        ];
        self.piglin_throw(lp, key, to, stack);
    }
    /// `PiglinAi.stopHoldingOffHandItem` for something that is not
    /// bartering currency: wear it if it can, else keep it in the inventory.
    fn piglin_keep(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        key: EntityKey,
        stack: ItemStack,
    ) {
        // Nuggets keep their whole stack in the inventory (a hand slot here
        // holds one item id only).
        if &*stack.item == "minecraft:gold_nugget" || !self.piglin_equip(lp, key, &stack) {
            self.piglin_stash(lp, key, stack);
        }
    }
    /// `BehaviorUtils.throwItem`: toss a stack from a piglin toward `target_pos`.
    /// `targetPos` is elevated by 1.0 block per `throwItemsTowardPos`.
    /// Throw vector is `(targetPos - thrower.position()).normalize() * 0.30000001192092896`.
    /// Pickup delay is default (10 ticks). Hand Y pos is `eyeY - 0.3`.
    fn piglin_throw(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        key: EntityKey,
        target_pos: [f64; 3],
        stack: ItemStack,
    ) {
        let Some((m, base)) = piglin_row(lp, key) else {
            return;
        };
        let at = base.position();
        let from = [at.x, m.eye_y(base) - 0.3, at.z];
        let d = [
            target_pos[0] - at.x,
            target_pos[1] - at.y,
            target_pos[2] - at.z,
        ];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
        const VELOCITY: f64 = 0.30000001192092896;
        let v = [
            d[0] / len * VELOCITY,
            d[1] / len * VELOCITY,
            d[2] / len * VELOCITY,
        ];
        self.spawn_item(lp, stack, from, v, 10);
    }
    /// `PiglinAi.isWearingSafeArmor` for the acting player: a stack in an armour
    /// slot (feet, legs, chest, head, `EquipmentSlotGroup.ARMOR`'s order) in
    /// `#minecraft:piglin_safe_armor`, once the parts of its item answered
    /// (`ItemPart::makes_piglins_neutral`). An item with no part for it costs one
    /// table lookup.
    #[inline(always)]
    pub(in crate::game::server_side) fn wearing_gold(
        &self,
        lp: &crate::game::server_side::ServerTurn,
    ) -> bool {
        self.piglin_safe_armor(&lp.common.pl.armor, |s, mut neutral| {
            if mod_api::__private::item_listens(mod_api::HookId::MakesPiglinsNeutral, &s.item)
                && let Some(epoch) = self.common.native_lifecycle.epoch()
                && let Some(p) = lp.common.pl.player.as_ref()
                && let Some(id) = mod_api::EntityId::new(p.entity_id as u32)
            {
                let wearer = mod_api::LivingRef::new(mod_api::EntityRef::new(
                    epoch,
                    id,
                    mod_api::Incarnation::ENTITY,
                ));
                self.native_makes_piglins_neutral(lp, s, wearer, &mut neutral);
            }
            neutral
        })
    }

    pub(in crate::game::server_side) fn piglin_safe_armor(
        &self,
        armor: &[Option<ItemStack>; 4],
        mut answer: impl FnMut(&ItemStack, bool) -> bool,
    ) -> bool {
        let tag = self
            .common
            .res
            .items()
            .item_tags
            .get("minecraft:piglin_safe_armor");
        armor
            .iter()
            .rev()
            .flatten()
            .any(|stack| answer(stack, tag.is_some_and(|t| t.contains(&*stack.item))))
    }
    /// Piglins notice wanted items on the ground within 9 blocks (`PiglinAi.wantsToPickup`:
    /// gold and other loved items, nuggets, food, gear), walk to them and
    /// take them (`GoToWantedItem`, `Piglin.pickUpItem`).
    pub fn piglin_pickups(&mut self, lp: &mut crate::game::server_side::ServerTurn) {
        let griefing = self
            .common
            .ui
            .rules
            .bool_at(sunrise_game_data::gamerules::vanilla::MOB_GRIEFING);
        if !griefing && !self.grief_hooked() {
            return;
        }
        let keys: Vec<EntityKey> = lp.common.lv.bodies.mobs.species_keys(Species::Piglin);
        for key in keys {
            let Some((m, base)) = piglin_row(lp, key) else {
                continue;
            };
            let id = base.id.get();
            let Some(synced) = sunrise_sim::mobs::mob_synced_ref(&lp.common.lv.store, key) else {
                continue;
            };
            if m.species() != Species::Piglin
                || !synced.alive()
                || !lp.lv.was_ticked(&lp.common.lv.bodies, key)
            {
                continue;
            }
            // `Piglin.wantsToPickUp`: NeoForge's `canEntityGrief` for the piglin.
            if !self.entity_grief(lp, id, griefing) {
                continue;
            }
            let pos = base.position();
            // NearestItemSensor: the nearest wanted item within 32 in sight; GoToWantedItem walks 9.
            let mob_at = crate::game::server_side::ServerAtRef {
                g: &*self,
                lp: &*lp,
            };
            let w = mob_at.mob_world_base(&[]);
            let eye = Vec3::new(pos.x, m.eye_y(base), pos.z);
            let area = m.bounds_at(pos).inflate(Vec3::new(32.0, 32.0, 32.0));
            let lv = &lp.common.lv;
            let nearest = crate::mob_level::dropped_in(&lv.store, &lv.bodies.items, area)
                .into_iter()
                .filter_map(|k| {
                    let at = lv.store.base(k)?.position();
                    Some((k, at, at.distance_squared(pos)))
                })
                .filter(|(_, _, d)| *d < 32.0 * 32.0)
                .filter(|&(k, ..)| {
                    lv.bodies
                        .items
                        .get(k)
                        .is_some_and(|e| self.piglin_wants(lp, m, &e.stack))
                })
                .filter(|&(_, at, _)| {
                    // ItemEntity's eye height is 0.2125.
                    w.line_of_sight(eye, Vec3::new(at.x, at.y + 0.2125, at.z))
                })
                .map(|(k, _, d)| (k, d))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let loved = nearest.is_some_and(|(k, _)| {
                lv.bodies
                    .items
                    .get(k)
                    .is_some_and(|e| self.piglin_loved(&e.stack.item))
            });
            self.admire_seen_item(lp, key, nearest.map(|(_, d)| d), loved);
            let best = nearest.filter(|(_, d)| *d <= 81.0);
            let Some((item_key, _)) = best else {
                if let Some(m) = lp.common.lv.bodies.mobs.get_mut(key) {
                    m.extra.point = None;
                }
                continue;
            };
            let lv = &lp.common.lv;
            let (Some(e), Some(at)) = (
                lv.bodies.items.get(item_key),
                lv.store.base(item_key).map(EntityBase::position),
            ) else {
                continue;
            };
            let close = (at.x - pos.x).abs() <= 1.3
                && (at.z - pos.z).abs() <= 1.3
                && (at.y - pos.y).abs() <= 1.0;
            if !close || e.pickup_delay > 0 {
                if let Some(m) = lp.common.lv.bodies.mobs.get_mut(key) {
                    m.extra.point = Some([at.x, at.y, at.z]);
                }
                continue;
            }
            // Nuggets come whole, anything else one at a time.
            let taken_item = e.clone();
            let item = e.stack.item.clone();
            self.server_mob_take_item(lp, item_key, &taken_item, id);
            // LivingEntity.onItemPickup, before PiglinAi.pickUpItem splits the stack.
            self.mob_item_pickup_trigger(lp, key, &taken_item);
            let stack = if &*item == "minecraft:gold_nugget" {
                let Some(removed) = self.remove_dropped(lp, item_key) else {
                    continue;
                };
                removed.stack
            } else {
                let Some(e) = lp.common.lv.bodies.items.get_mut(item_key) else {
                    continue;
                };
                e.stack.count -= 1;
                let one = ItemStack {
                    count: 1,
                    ..e.stack.clone()
                };
                if e.stack.count == 0 {
                    self.remove_dropped(lp, item_key);
                } else {
                    self.sync_item_slots(lp, item_key, true);
                }
                one
            };
            if self.piglin_loved(&item) {
                self.start_admiring(lp, key, stack);
            } else if self.item_in_tag("minecraft:piglin_food", &item)
                && lp
                    .common
                    .lv
                    .bodies
                    .mobs
                    .get(key)
                    .is_some_and(|m| !has_eaten_recently(m))
            {
                // PiglinAi.eat: the food is gone and it will not eat for a while.
                if let Some(m) = lp.common.lv.bodies.mobs.get_mut(key) {
                    eat(m);
                    m.nav_stop();
                }
            } else {
                if let Some(m) = lp.common.lv.bodies.mobs.get_mut(key) {
                    m.nav_stop();
                }
                self.piglin_keep(lp, key, stack);
            }
        }
    }
    /// `StartAdmiringItemIfSeen` and the admire activity's stop behaviours, from the
    /// distance squared to `NEAREST_VISIBLE_WANTED_ITEM` and whether that item is loved.
    fn admire_seen_item(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        key: EntityKey,
        nearest: Option<f64>,
        loved: bool,
    ) {
        let Some(m) = lp.common.lv.bodies.mobs.get_mut(key) else {
            return;
        };
        let holding = m.extra.off_hand_id().is_some();
        // ADMIRING_ITEM remains present while the off hand is admired.
        if m.extra.piglin.held_admire.present() {
            return;
        }
        m.extra.piglin.admire_seen(holding, nearest, loved);
    }
    /// `PiglinAi.holdInOffhand` and `admireGoldItem`: the piglin holds `stack`, the one item it
    /// took (`split(1)` from the ground, `consumeAndReturn(1)` from a hand), with its components.
    fn start_admiring(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        key: EntityKey,
        stack: ItemStack,
    ) {
        let Some((m, base)) = piglin_row(lp, key) else {
            return;
        };
        let at = base.position().components();
        // PiglinAi.holdInOffhand: what the off hand held is dropped, whole.
        if let Some(old) = item_stack(m, OFFHAND) {
            if let Some(m) = lp.common.lv.bodies.mobs.get_mut(key) {
                m.extra
                    .set_slot_stack(sunrise_items::equipment::OFFHAND, None);
                set_slot_enchantments(m, OFFHAND, Vec::new());
            }
            self.spawn_item_own(lp, old, at, 10);
        }
        let Some(m) = lp.common.lv.bodies.mobs.get_mut(key) else {
            return;
        };
        // The memory is set again, for the item it holds now.
        m.extra.piglin.seen_admire.erase();
        sunrise_sim::mobs::piglin::hold_in_offhand(m, stack);
        // `admireGoldItem`: `ADMIRING_ITEM` for `ADMIRE` ticks.
        m.extra.piglin.held_admire.set(ADMIRE);
        m.extra.point = None;
        m.nav_stop();
        // The admiring grunt is `PiglinAi.updateActivity`'s: `piglin::brain_step`
        // plays it when the activity changes.
    }
    /// `PiglinAi.mobInteract`: hand a piglin the held `stack` (`canAdmire`: only
    /// piglin currency is accepted from the hand; other loved items are passed over).
    pub fn give_piglin(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        key: EntityKey,
        stack: &ItemStack,
    ) -> bool {
        let Some(m) = lp.common.lv.bodies.mobs.get(key) else {
            return false;
        };
        if m.species() != Species::Piglin
            || m.is_baby()
            || m.extra.piglin.admiring()
            || m.extra.piglin.admire_disabled.present()
            || !self.piglin_currency(lp, stack)
        {
            return false;
        }
        self.start_admiring(
            lp,
            key,
            ItemStack {
                count: 1,
                ..stack.clone()
            },
        );
        true
    }
    /// `PiglinAi.stopHoldingOffHandItem`, when the admiring ran out or a hit
    /// stopped it (`piglin::stop_admiring`, which bars the barter). An adult
    /// barters currency after admiring it, loses it to a hit, and equips or keeps
    /// anything else. Babies equip the admired item, or hold it in the main hand
    /// after stashing or throwing the old item. An empty off hand (a second stop
    /// of the same hit) does nothing.
    pub fn finish_admiring(&mut self, lp: &mut crate::game::server_side::ServerTurn, mob: u32) {
        let Some(key) = self.mob_key_by_id(lp, mob) else {
            return;
        };
        let Some(m) = lp.common.lv.bodies.mobs.get_mut(key) else {
            return;
        };
        let barter = !std::mem::take(&mut m.extra.piglin.hit_stop);
        if let Some(item) = m.extra.off_hand_id()
            && self.item_blocks_attacks(item)
        {
            return;
        }
        let Some(stack) = item_stack(m, OFFHAND) else {
            return;
        };
        m.extra
            .set_slot_stack(sunrise_items::equipment::OFFHAND, None);
        set_slot_enchantments(m, OFFHAND, Vec::new());
        if m.is_baby() {
            if !self.piglin_equip(lp, key, &stack) {
                let old = lp
                    .common
                    .lv
                    .bodies
                    .mobs
                    .get(key)
                    .and_then(|m| item_stack(m, 0));
                if let Some(old) = old {
                    if self.piglin_loved(&old.item) {
                        self.piglin_stash(lp, key, old);
                    } else {
                        self.piglin_throw_items(lp, key, vec![old]);
                    }
                }
                if let Some(m) = lp.common.lv.bodies.mobs.get_mut(key) {
                    set_item_stack(m, 0, stack);
                    set_drop_chance(m, 0, 2.0);
                    m.persistent = true;
                }
            }
            return;
        }
        if !self.piglin_currency(lp, &stack) {
            self.piglin_keep(lp, key, stack);
            return;
        }
        if !barter {
            return;
        }
        // `PIGLIN_BARTER`: the piglin is THIS_ENTITY and nothing else is supplied.
        let items = self
            .roll_table_at(
                lp,
                "minecraft:gameplay/piglin_bartering",
                None,
                None,
                Some(super::commands::Target::Mob(mob)),
                0.0,
            )
            .unwrap_or_default();
        self.piglin_throw_items(lp, key, items);
    }
    /// `PiglinAi.throwItems`: barters and a baby's unwanted main-hand item
    /// use the same player-directed throw.
    pub fn piglin_throw_items(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        key: EntityKey,
        items: Vec<ItemStack>,
    ) {
        if items.is_empty() {
            return;
        }
        let Some(synced) = sunrise_sim::mobs::mob_synced_ref(&lp.common.lv.store, key) else {
            return;
        };
        let Some(m) = lp.common.lv.bodies.mobs.get_mut(key) else {
            return;
        };
        // `PiglinAi.throwItemsTowardPos` swings the off hand once before the throws.
        m.swing_hand_modified(synced, true, SwingAnimation::DEFAULT);
        let Some(at) = lp.common.lv.store.base(key).map(EntityBase::position) else {
            return;
        };
        let host = lp
            .common
            .pl
            .player
            .as_ref()
            .filter(|p| !p.health.dead_or_dying() && !self.common.spectator(&lp.common))
            .map(|p| [p.position.x, p.position.y, p.position.z]);
        let players = crate::game::server_side::players::ServerPlayersRef::new(
            &self.server.players,
            &lp.common.pl,
            &lp.pl,
        );
        let players = &players;
        let lv = &lp.lv;
        let guests = self.server.lan.iter().flat_map(move |h| {
            let level = lv.hub_level();
            h.hub
                .guests
                .iter()
                .filter_map(move |g| sunrise_sim::lan::GuestRead::of(g, players))
                .filter(move |g| {
                    h.hub.here(level, g) && g.loaded && !g.body.death.dead && !g.spectator()
                })
                .map(|g| g.position())
        });
        let d = |p: &[f64; 3]| at.distance_squared(Vec3::new(p[0], p[1], p[2]));
        let target = host
            .into_iter()
            .chain(guests)
            .filter(|p| d(p) < 256.0)
            .min_by(|a, b| d(a).total_cmp(&d(b)))
            .map(|p| [p[0], p[1] + 1.0, p[2]]);
        for stack in items {
            let to = target.unwrap_or_else(|| {
                let r = lp.common.lv.world.random.get_mut();
                [
                    at.x + f64::from(r.next_float() * 8.0 - 4.0),
                    at.y + 1.0,
                    at.z + f64::from(r.next_float() * 8.0 - 4.0),
                ]
            });
            self.piglin_throw(lp, key, to, stack);
        }
    }
    /// `player_anger_nearby_piglins`: `angerNearbyPiglins` run as `player`'s own action, in
    /// their level (`Player.level`) whichever one is in place.
    pub(in crate::game) fn player_anger_nearby_piglins(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        player: mod_api::PlayerRef,
        only_if_seen: bool,
    ) -> bool {
        let Some(level) = self.player_level(lp, player) else {
            return false;
        };
        self.in_handle_level(lp, level, (), (), |game, lp| {
            Ok(game.native_as_player_handle(lp, player, |game, lp| {
                game.anger_piglins(lp, only_if_seen);
            }))
        })
        .unwrap_or(false)
    }
    /// The players `angerNearbyPiglins` may name, the acting one first; the level's others only
    /// under `universal_anger`. Empty for a fake player, who never becomes a mob's target.
    fn piglin_anger_players(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        universal: bool,
    ) -> Vec<AngerPlayer> {
        let players = &self.server.players;
        let conn = players.actor_conn();
        let entity = players
            .actor_entity()
            .or_else(|| u32::try_from(lp.common.pl.player.as_ref()?.entity_id).ok());
        let (Some(entity), Some(view)) = (entity, self.player_view(lp)) else {
            return Vec::new();
        };
        let mut found = vec![AngerPlayer { conn, entity, view }];
        if universal {
            for (other, view) in self.lan_guest_views(lp) {
                let guest = self
                    .server
                    .lan
                    .as_ref()
                    .and_then(|host| host.hub.guest(other));
                if let Some(guest) = guest
                    && conn != Some(other)
                    && let Ok(entity) = u32::try_from(guest.entity_id)
                {
                    found.push(AngerPlayer {
                        conn: Some(other),
                        entity,
                        view,
                    });
                }
            }
        }
        found
    }
    /// The piglins `angerNearbyPiglins` angers, each with the index in `players` of its target.
    fn piglins_to_anger(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        players: &[AngerPlayer],
        universal: bool,
        only_if_seen: bool,
    ) -> Vec<(EntityKey, usize)> {
        let mob_at = crate::game::server_side::ServerAtRef { g: self, lp };
        let mut w = mob_at.mob_world_base(&[]);
        let mut found: Vec<(EntityKey, Option<usize>)> = Vec::new();
        let mut nearest: Vec<f64> = Vec::new();
        let Some(actor) = players.first() else {
            return Vec::new();
        };
        actor.stand_in(&mut w);
        for key in lp.common.lv.bodies.mobs.species_keys(Species::Piglin) {
            let picked = piglin_row(lp, key).is_some_and(|(m, base)| {
                sunrise_sim::mobs::piglin::is_nearby_idle(m, base, &w, only_if_seen)
            });
            if picked {
                found.push((key, None));
                nearest.push(f64::INFINITY);
            }
        }
        // `setAngerTargetToNearestTargetablePlayerIfFound`.
        if universal {
            for (index, player) in players.iter().enumerate() {
                player.stand_in(&mut w);
                for ((key, target), nearest) in found.iter_mut().zip(&mut nearest) {
                    let distance = piglin_row(lp, *key)
                        .zip(sunrise_sim::mobs::mob_synced_ref(&lp.common.lv.store, *key))
                        .and_then(|((m, base), synced)| {
                            sunrise_sim::mobs::piglin::sees_attackable_player(m, base, synced, &w)
                        });
                    if let Some(distance) = distance.filter(|d| *d < *nearest) {
                        *nearest = distance;
                        *target = Some(index);
                    }
                }
            }
            actor.stand_in(&mut w);
        }
        found
            .into_iter()
            .filter_map(|(key, target)| {
                let (m, base) = piglin_row(lp, key)?;
                let synced = sunrise_sim::mobs::mob_synced_ref(&lp.common.lv.store, key)?;
                // `setAngerTarget` refuses a target the piglin cannot attack.
                let target = target.or_else(|| {
                    m.can_target_player_through_walls(base, synced, &w, m.attrs.follow_range)
                        .then_some(0)
                })?;
                synced.alive().then_some((key, target))
            })
            .collect()
    }
    /// `PiglinAi.angerNearbyPiglins`.
    pub(in crate::game) fn anger_piglins(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        only_if_seen: bool,
    ) {
        if lp
            .common
            .lv
            .bodies
            .mobs
            .species_keys(Species::Piglin)
            .is_empty()
        {
            return;
        }
        let universal = self
            .common
            .ui
            .rules
            .bool_at(sunrise_game_data::gamerules::vanilla::UNIVERSAL_ANGER);
        let players = self.piglin_anger_players(lp, universal);
        // The target hook may remove or rouse mobs, so each key is looked up again.
        for (key, target) in self.piglins_to_anger(lp, &players, universal, only_if_seen) {
            let Some((m, base)) = piglin_row(lp, key).filter(|(m, _)| is_idle(m)) else {
                continue;
            };
            let player = &players[target];
            let baby = m.is_baby();
            let entity_id = base.id;
            // The idle activity's `StartAttacking` is an adult's: a baby only remembers.
            let change = if baby {
                sunrise_sim::mobs::TargetChange::Keep
            } else {
                self.piglin_anger_change(lp, key, entity_id, player)
            };
            // The piglin again: one a listener removed is skipped.
            if lp.common.lv.store.base(key).is_none_or(|b| b.is_removed()) {
                continue;
            }
            let Some(m) = lp.common.lv.bodies.mobs.get_mut(key) else {
                continue;
            };
            sunrise_sim::mobs::piglin::set_guarded_anger(m, Some(player.view.uuid));
            if let sunrise_sim::mobs::TargetChange::Set(target) = change {
                m.ai.target = target;
            }
        }
    }
    /// The attack target `StartAttacking` gives an angered adult, after `living_change_target`.
    fn piglin_anger_change(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        key: EntityKey,
        id: mod_api::EntityId,
        player: &AngerPlayer,
    ) -> sunrise_sim::mobs::TargetChange {
        use sunrise_sim::mobs::{TargetChange, Who};
        if mod_api::__private::listened(mod_api::HookId::LivingChangeTarget) {
            let original = self
                .entity(lp, player.entity)
                .and_then(|entity| self.living(lp, entity));
            let (Some(original), Some(epoch)) = (original, self.common.native_lifecycle.epoch())
            else {
                return TargetChange::Keep;
            };
            let mob = mod_api::MobRef::new(mod_api::EntityRef::new(
                epoch,
                id,
                mod_api::Incarnation::ENTITY,
            ));
            match self.native_mob_target_event(lp, mob, Some(original), true) {
                None => return TargetChange::Keep,
                Some(target) if target != Some(original) => {
                    return self
                        .native_mob_bind_target(lp, id.get(), target)
                        .map_or(TargetChange::Keep, TargetChange::Set);
                }
                Some(_) => {}
            }
        }
        // `Who::Player` is the player the mob is bound to, not whoever is nearest.
        if let Some(conn) = player.conn {
            let host = self.server.lan.as_ref();
            let selected = host.and_then(|host| host.hub.conn_incarnation(conn));
            self.edit_living(lp, key, |c| c.selected = selected);
        }
        TargetChange::Set(Some(Who::Player))
    }
    /// Whether breaking or opening this block angers piglins.
    pub(in crate::game) fn guarded_by_piglins(&self, name: &str) -> bool {
        self.common
            .res
            .items()
            .block_tags
            .get("minecraft:guarded_by_piglins")
            .is_some_and(|t| t.contains(name))
    }
}

/// A player `PiglinAi.angerNearbyPiglins` may turn piglins on.
struct AngerPlayer {
    /// The guest's connection, or `None` for the game's own player.
    conn: Option<u32>,
    entity: u32,
    view: sunrise_sim::mobs::PlayerView,
}

impl AngerPlayer {
    /// Makes this the player `w` answers for, with the identity its team checks read.
    fn stand_in(&self, w: &mut sunrise_sim::mobs::MobWorld) {
        w.player_identity = Some((self.view.uuid, self.entity));
        w.player = Some(self.view.clone());
    }
}

/// The mob body at `key` beside its store base.
fn piglin_row(
    lp: &crate::game::server_side::ServerTurn,
    key: EntityKey,
) -> Option<(&Mob, &EntityBase)> {
    let lv = &lp.common.lv;
    Some((lv.bodies.mobs.get(key)?, lv.store.base(key)?))
}

/// The decision of `Piglin.canReplaceCurrentItem` once both stacks are known.
fn piglin_replace(
    new_wanted: bool,
    current_wanted: bool,
    new: &equip::Facts,
    worn: &equip::Facts,
    slot: Slot,
    preferred: Option<(bool, bool)>,
) -> bool {
    if worn.prevents_armor_change {
        return false;
    }
    if new_wanted != current_wanted {
        return new_wanted;
    }
    equip::can_replace_current_item(new, Some(worn), slot, preferred)
}

use sunrise_gameplay_common::game::tables::GameItems as _;

use sunrise_gameplay_common::game::tables::WorldTablesExt as _;

use sunrise_gameplay_common::game::commands_common::CommandsCommonGameExt2 as _;

use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;

use sunrise_gameplay_common::game::native_server::NativeServerGameExt1 as _;

use sunrise_gameplay_common::game::piglins_common::PiglinsCommonGameExt1 as _;

#[cfg(test)]
mod tests {
    use sunrise_gameplay_common::game::server_side::piglins::tests::armor;

    use super::*;

    #[test]
    fn better_helmet_replaces_worse_one() {
        // Diamond (3) over iron (2), neither loved.
        let (diamond, iron) = (armor(3.0, false), armor(2.0, false));
        assert!(piglin_replace(
            false,
            false,
            &diamond,
            &iron,
            Slot::Head,
            None
        ));
        assert!(!piglin_replace(
            false,
            false,
            &iron,
            &diamond,
            Slot::Head,
            None
        ));
    }

    #[test]
    fn binding_curse_keeps_the_worn_piece() {
        let (diamond, cursed) = (armor(3.0, false), armor(1.0, true));
        assert!(!piglin_replace(
            false,
            false,
            &diamond,
            &cursed,
            Slot::Head,
            None
        ));
        assert!(!piglin_replace(
            true,
            false,
            &diamond,
            &cursed,
            Slot::Head,
            None
        ));
    }

    #[test]
    fn wanted_beats_comparison() {
        let (gold, diamond) = (armor(2.0, false), armor(3.0, false));
        assert!(piglin_replace(
            true,
            false,
            &gold,
            &diamond,
            Slot::Head,
            None
        ));
        assert!(!piglin_replace(
            false,
            true,
            &diamond,
            &gold,
            Slot::Head,
            None
        ));
    }

    #[test]
    fn preferred_weapon_comparison_by_damage() {
        let mut strong = armor(0.0, false);
        strong.attack_damage = 7.0;
        let mut weak = armor(0.0, false);
        weak.attack_damage = 4.0;
        assert!(piglin_replace(
            false,
            false,
            &strong,
            &weak,
            Slot::MainHand,
            None
        ));
        assert!(!piglin_replace(
            false,
            false,
            &weak,
            &strong,
            Slot::MainHand,
            None
        ));
    }
}
