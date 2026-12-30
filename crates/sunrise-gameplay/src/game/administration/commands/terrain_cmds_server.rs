use super::{
    Arg, Context, R, Target, err,
    items::{Owner, Slot},
};
use crate::game::commands::compute::{command_facts, loan_failed, loot_failed};
use crate::game::commands::items::LAST_SLOT_ID;
use crate::game::commands::terrain_cmds::holder;
use crate::game::commands::terrain_cmds::num;
use crate::game::loot_facts::{level_id_for_loan, loot_operands};
use crate::game::server_side::level_loan::LevelLoanScope;
use sunrise_command::CommandError;
use sunrise_core::identifier::Identifier;
use sunrise_core::random::RandomSource;
use sunrise_game_data::text::Text;
use sunrise_items::items::ItemStack;
use sunrise_level::containers::BlockEntity;
use sunrise_level::world::loan::RandomLoan;
use sunrise_sim::scoreboard_cmd::Tracker;
use sunrise_world::loot::LootToolAccess;
use sunrise_world::loot::access::{LootOps, LootParam, LootStreams};
use sunrise_world::loot::bind::{InlineKind, InlineRoot};
use sunrise_world::loot::eval::roll_root;
use sunrise_world::loot::kinds::EntityTarget;
use sunrise_world::loot::pool::slot_range_ids;

#[cfg(test)]
#[path = "loot_give_tests.rs"]
mod loot_give_tests;
#[cfg(test)]
#[path = "loot_insert_tests.rs"]
mod loot_insert_tests;

#[cfg(test)]
#[path = "loot_replace_tests.rs"]
mod loot_replace_tests;

/// `ItemStack.EMPTY`.
fn empty_stack() -> ItemStack {
    ItemStack {
        item: "minecraft:air".into(),
        count: 0,
        damage: 0,
        extra: None,
    }
}

impl crate::game::ServerGame<'_> {
    /// `LootCommand.dropBlockLoot`: copy the actual block entity's components
    /// into the mine result without removing the source block or its contents.
    pub(in crate::game::server_side) fn cmd_loot(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        id: &str,
        ctx: &Context,
    ) -> R<i32> {
        let keep_empty = ctx.literals.iter().any(|literal| literal == "replace");
        let tool_is_named = ctx.get("tool").is_some() || ctx.has("mainhand") || ctx.has("offhand");
        // The drops.
        let (drops, table): (Vec<ItemStack>, Option<String>) = match id {
            "loot.loot" | "loot.fish" => {
                let fishing = id == "loot.fish";
                let Some(Arg::Resource(table)) = ctx.get("loot_table").cloned() else {
                    return Ok(0);
                };
                let inline = table.starts_with('{');
                let named;
                let bound;
                // An inline table (ResourceOrIdArgument) keeps its random sequence.
                let (generation, table_id) = if inline {
                    let (tag, _) = sunrise_core::nbt::parse_snbt(&table)
                        .map_err(|e| err("argument.nbt.invalid", &[&e]))?;
                    let json = sunrise_game_data::scoreboard::codec_tag_to_json(&tag);
                    bound = self
                        .bind_command_loot(lp, InlineKind::Table, &json, Some(&tag), "loot_table")
                        .map_err(|e| err("argument.nbt.invalid", &[&e]))?;
                    let InlineRoot::Table(table_id) = bound.root else {
                        return Err(err("argument.nbt.invalid", &[&"not a loot table"]));
                    };
                    (&bound.generation, table_id)
                } else {
                    let name = if table.contains(':') {
                        table.clone()
                    } else {
                        format!("minecraft:{table}")
                    };
                    named = self.command_generation(lp).map_err(loot_failed)?;
                    let table_id = Identifier::parse(&name)
                        .ok()
                        .and_then(|id| named.table_id(&id))
                        .ok_or_else(|| err("argument.resource_or_id.failed_to_parse", &[&table]))?;
                    (&*named, table_id)
                };
                let origin = if fishing && ctx.get("pos").is_some() {
                    self.block_pos_arg(lp, ctx, "pos")?
                        .map(|c| f64::from(c) + 0.5)
                } else {
                    self.source_position(lp)
                };
                let held = match (fishing, tool_is_named) {
                    (true, true) => Some(self.tool_stack(lp, ctx)?),
                    (true, false) => Some(empty_stack()),
                    (false, _) => None,
                };
                let level = level_id_for_loan(self, lp)
                    .ok_or_else(|| loan_failed("the level is not loaded"))?;
                let subject = self.command_subject(lp);
                let reads = self.roll_reads(generation, table_id);
                let subjects = subject.iter().map(|this| (EntityTarget::This, this));
                let capture = self.capture_reads(lp, &reads, subjects);
                let mut scope =
                    LevelLoanScope::<RandomLoan>::open(self, lp, level).map_err(loan_failed)?;
                let rolled = scope
                    .run(|game, lp, loan| {
                        let mut ops = loot_operands(game, lp)
                            .ok_or_else(|| loot_failed("the world's loot tables are not loaded"))?;
                        let scope = ops.entity_scope_with(&capture);
                        let this = subject.as_ref().and_then(|subject| subject.reads(scope));
                        let (reads, mut pool, mut effects, caps) = ops.split();
                        let mut facts = command_facts(
                            origin,
                            None,
                            held.as_ref().map(|stack| stack as &dyn LootToolAccess),
                        );
                        if let Some(this) = &this {
                            facts.set = facts.set.with(LootParam::ThisEntity);
                            facts.this = Some(this.facts());
                        }
                        let root = roll_root(
                            generation,
                            table_id,
                            LootStreams::Level {
                                level: &mut loan.random,
                                sequences: &mut pool,
                            },
                            LootOps {
                                facts: &facts,
                                reads: &reads,
                                items: &caps,
                                dynamic: None,
                                effects: &mut effects,
                            },
                        )
                        .map_err(|error| loot_failed(error.to_string()))?;
                        Ok::<_, CommandError>(root.stacks)
                    })
                    .map_err(loan_failed)?;
                scope.finish().map_err(loan_failed)?;
                (rolled?, None)
            }
            "loot.kill" => {
                let targets = self.entities(lp, ctx, "target", false)?;
                let Some(t) = targets.first().copied() else {
                    return Ok(0);
                };
                let ty = self.target_type(lp, t);
                // `EntityType.getDefaultLootTable`, in the type's namespace.
                let table = sunrise_sim::mobs::drops::entity_type_loot_table(&ty);
                if t == Target::Player || !world_items!(self).has_loot_table(&table) {
                    return Err(err(
                        "commands.drop.no_loot_table.entity",
                        &[&self.target_name(lp, t).plain()],
                    ));
                }
                // LootCommand.dropKillLoot: the source's entity is the killer and a connected player counts as last damage player.
                let guest = match self.server.command_source.as_ref().map(|s| s.entity) {
                    Some(Some(Target::Guest(conn))) => {
                        self.for_player(lp, Target::Guest(conn), |g, lp| {
                            g.slot_get(lp, &super::items::Slot::Inv(lp.common.pl.selected))
                        })
                    }
                    _ => None,
                };
                let (by_player, held) = match guest {
                    Some(held) => (true, held),
                    None => (
                        matches!(
                            self.server.command_source.as_ref().map(|s| s.entity),
                            None | Some(Some(Target::Player))
                        ),
                        self.slot_get(lp, &super::items::Slot::Inv(lp.common.pl.selected)),
                    ),
                };
                let drops = self.roll_kill_loot(
                    lp,
                    crate::game::loot_rolls::KillRoll {
                        table: &table,
                        target: t,
                        killer: self
                            .server
                            .command_source
                            .as_ref()
                            .map(|s| s.entity)
                            .unwrap_or(Some(Target::Player)),
                        by_player,
                        held: held.as_ref(),
                        keep_empty,
                    },
                );
                (drops, Some(table))
            }
            _ => {
                // loot mine
                let p = self.block_pos_arg(lp, ctx, "pos")?;
                let tool = if tool_is_named {
                    self.tool_stack(lp, ctx)?
                } else {
                    empty_stack()
                };
                let state = lp.common.lv.world.block(p[0], p[1], p[2]);
                let name = self.common.data_block_name(&lp.common, p);
                let Some(table) =
                    world_items!(self).block_loot_table(self.common.pack.assets.registry, state)
                else {
                    let block_name =
                        sunrise_gameplay_common::game::native_block_states::description_id(
                            "block", &name,
                        )
                        .map_or_else(|| Text::literal(name), |key| Text::translate(&key, &[]));
                    return Err(CommandError::new(Text::translate(
                        "commands.drop.no_loot_table.block",
                        &[block_name],
                    )));
                };
                let key = (p[0], p[1], p[2]);
                let recorded = if !lp.common.lv.world.block_entities.contains_key(&key)
                    && let Some(saved) = self.block_entity_nbt(lp, p)
                {
                    self.common
                        .pending
                        .record_saved(p, &saved, state, self.common.res.items());
                    true
                } else {
                    false
                };
                // LootCommand: the source's entity is `this`, if it has one.
                let entity = match self.server.command_source.as_ref().map(|s| s.entity) {
                    None | Some(Some(Target::Player)) => Some(self.native_clicker(lp).1 as u32),
                    Some(Some(Target::Guest(conn))) => self
                        .player_entity_id_by_connection(lp, Some(conn))
                        .map(|id| id as u32),
                    Some(Some(target)) => {
                        sunrise_gameplay_common::game::commands_common::target_id(target)
                    }
                    Some(None) => None,
                };
                // The roll's location checks read the level at the block's centre.
                let roll = sunrise_items::items::BlockLootRoll {
                    held: Some(&tool),
                    keep_empty,
                    breaker: entity.is_some(),
                    ..Default::default()
                };
                let drops = self.roll_block_loot(lp, p, state, entity, roll);
                if recorded {
                    self.common.pending.clear(p);
                }
                (drops, Some(table))
            }
        };
        let drops: Vec<ItemStack> = drops
            .into_iter()
            .filter(|d| keep_empty || d.count > 0)
            .collect();
        // Where they go.
        let mut used: Vec<ItemStack> = Vec::new();
        // Empty stacks counted after two or more in `used`.
        let mut more_empty = 0;
        let literals = &ctx.literals;
        if literals.iter().any(|l| l == "give") {
            let players = self.entities(lp, ctx, "players", true)?;
            for d in &drops {
                for &t in &players {
                    // LootCommand.playerGive: leftovers are discarded; only a full fit (or creative) counts.
                    let added = self.for_player(lp, t, |g, lp| {
                        let creative = lp.common.pl.creative;
                        g.add_stack_to_inventory(lp, d.clone()).is_none() || creative
                    });
                    if added == Some(true) {
                        used.push(d.clone());
                    }
                }
            }
        } else if literals.iter().any(|l| l == "spawn") {
            let at = self
                .position_arg(lp, ctx, "targetPos")
                .unwrap_or_else(|| self.source_position(lp));
            for d in &drops {
                let r = lp.common.lv.world.random.get_mut();
                let v = [
                    r.next_double() * 0.2 - 0.1,
                    0.2,
                    r.next_double() * 0.2 - 0.1,
                ];
                self.spawn_item(lp, d.clone(), at, v, 10);
                used.push(d.clone());
            }
        } else if literals.iter().any(|l| l == "insert") {
            let p = self.block_pos_arg(lp, ctx, "targetPos")?;
            let owner = Owner::Block(p);
            let slots = self.slots_named(lp, &owner, "container.*");
            if slots.is_empty() {
                return Err(err(
                    "commands.item.target.not_a_container",
                    &[&p[0], &p[1], &p[2]],
                ));
            }
            for d in &drops {
                let mut left = d.clone();
                let mut placed = false;
                for s in &slots {
                    if !self.slot_accepts(lp, s, Some(&left)) {
                        continue;
                    }
                    match self.slot_get(lp, s) {
                        None => {
                            self.slot_set(lp, s, Some(left.clone()));
                            placed = true;
                            left.count = 0;
                            break;
                        }
                        Some(mut cur)
                            if cur
                                .same_item_same_components_with_prototype(&left, self.items()) =>
                        {
                            let max = self.containers(lp).max_stack(&cur);
                            // `canMergeItems`: a full stack of the same item takes
                            // nothing but counts as distributed; an overfull one doesn't.
                            placed |= cur.count <= max;
                            let take = left.count.min(max.saturating_sub(cur.count));
                            if take > 0 {
                                cur.count += take;
                                left.count -= take;
                                self.slot_set(lp, s, Some(cur));
                            }
                            if left.count == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                if placed {
                    // `LootCommand.blockDistribute` calls `container.setChanged()`
                    // after `distributeToContainer` places a stack, so containers
                    // whose `setItem` omits `setChanged()` (hopper, furnace) still
                    // notify adjacent comparators on `/loot insert`.
                    self.container_changed(lp, (p[0], p[1], p[2]));
                    used.push(d.clone());
                }
            }
        } else {
            // replace entity|block <slot> [count]
            let block = literals.iter().any(|l| l == "block");
            let Some(Arg::Str(slot_name)) = ctx.get("slot").cloned() else {
                return Ok(0);
            };
            let Some(&first) = slot_range_ids(&slot_name)
                .as_deref()
                .and_then(<[i32]>::first)
            else {
                return Ok(0);
            };
            let count = match ctx.get("count") {
                Some(Arg::Int(c)) => *c as usize,
                _ => drops.len(),
            };
            if block {
                let p = self.block_pos_arg(lp, ctx, "targetPos")?;
                more_empty = self.loot_replace_block(lp, p, first, count, &drops, &mut used)?;
            } else {
                for target in self.entities(lp, ctx, "entities", false)? {
                    self.loot_replace_entity(lp, target, first, count, &drops, &mut used);
                }
            }
        }
        let mut tracker = Tracker::default();
        for u in &used {
            // LootCommand's feedback names each drop by `getDisplayName`.
            let name = self.stack_display_name(u);
            // CommandResponseTracker.track(drop): one per stack, so the
            // command returns how many stacks it used, not how many items.
            tracker.track(&holder(name), 1);
        }
        let counts: Vec<u32> = used.iter().map(|u| u.count).collect();
        let (message, total) = tracker.message(
            false,
            None,
            |h, _| {
                let n = counts.iter().copied().find(|c| *c > 0).unwrap_or(0);
                match &table {
                    Some(t) => Text::translate(
                        "commands.drop.success.single_with_table",
                        &[num(n), h.text.clone(), Text::literal(t.clone())],
                    ),
                    None => {
                        Text::translate("commands.drop.success.single", &[num(n), h.text.clone()])
                    }
                }
            },
            |c, _| match &table {
                Some(t) => Text::translate(
                    "commands.drop.success.multiple_with_table",
                    &[num(c + more_empty), Text::literal(t.clone())],
                ),
                None => Text::translate("commands.drop.success.multiple", &[num(c + more_empty)]),
            },
        )?;
        self.feedback(lp, message);
        // `CommandResponseTracker.totalValue` is an int that wraps.
        Ok(total.wrapping_add(more_empty as i32))
    }
    /// `LootCommand.blockReplace`: only the first slot is checked against the container's size.
    /// The rest count up from it, so a range that runs past the last slot writes the slots there
    /// are, then does what the container's `canPlaceItem` and `setItem` do with an index it does
    /// not have. Returns how many more empty stacks were placed than `used` lists.
    fn loot_replace_block(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        p: [i32; 3],
        first: i32,
        count: usize,
        drops: &[ItemStack],
        used: &mut Vec<ItemStack>,
    ) -> R<usize> {
        let Some(size) = self.block_container_size(lp, p) else {
            return Err(err(
                "commands.item.target.not_a_container",
                &[&p[0], &p[1], &p[2]],
            ));
        };
        let Some(start) = usize::try_from(first).ok().filter(|start| *start < size) else {
            return Err(err("commands.item.target.no_such_slot", &[&first]));
        };
        for i in 0..count {
            let index = start + i;
            let slot = Slot::Block(p, index);
            let item = drops.get(i).filter(|drop| drop.count > 0);
            let placed = if index < size {
                self.slot_accepts(lp, &slot, item)
                    && self.slot_set_by_command(lp, &slot, item.cloned())
            } else {
                self.loot_placed_past_end(lp, p, &slot, item)?
            };
            // Every later slot is offered the same empty stack, with the same answer.
            if index >= size && i >= drops.len().max(2) {
                return Ok(if placed { count - i } else { 0 });
            }
            if placed {
                used.push(item.cloned().unwrap_or_else(empty_stack));
            }
        }
        Ok(0)
    }
    /// What `canPlaceItem` and `setItem` do with a slot past the container's last one: whether
    /// the stack counts as placed, or the index exception that ends the command.
    fn loot_placed_past_end(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        p: [i32; 3],
        slot: &Slot,
        item: Option<&ItemStack>,
    ) -> R<bool> {
        // `ContainerSingleItem` reads any other slot as empty and ignores a write to it.
        if self.is_decorated_pot(lp, p) {
            return Ok(true);
        }
        match lp.common.lv.world.block_entities.get(&(p[0], p[1], p[2])) {
            // The other `ContainerSingleItem`.
            Some(BlockEntity::Jukebox(_)) => Ok(self.slot_accepts(lp, slot, item)),
            // These refuse a wrong item before they read the slot.
            Some(BlockEntity::Brewing(_) | BlockEntity::ChiseledBookshelf(_))
                if !self.slot_accepts(lp, slot, item) =>
            {
                Ok(false)
            }
            // `NonNullList.get` or `NonNullList.set` throws.
            _ => Err(CommandError::unexpected()),
        }
    }
    /// `LootCommand.setSlots`: slots count up by number, and one the entity does not have is
    /// passed over.
    fn loot_replace_entity(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        target: Target,
        first: i32,
        count: usize,
        drops: &[ItemStack],
        used: &mut Vec<ItemStack>,
    ) {
        for (i, id) in (first..=LAST_SLOT_ID).take(count).enumerate() {
            let Some(slot) = self.entity_slots(lp, target, &[id]).pop() else {
                continue;
            };
            let item = drops.get(i).filter(|drop| drop.count > 0).cloned();
            if self.slot_set_by_command(lp, &slot, item.clone()) {
                used.push(item.unwrap_or_else(empty_stack));
            }
        }
    }
    pub(in crate::game::server_side) fn tool_stack(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        ctx: &Context,
    ) -> R<ItemStack> {
        if let Some(Arg::Item(p)) = ctx.get("tool") {
            let (damage, extra) = match p
                .components
                .as_deref()
                .map(sunrise_items::item_data::command_components)
            {
                Some(Ok(tag)) => sunrise_items::item_data::decode_components(Some(&tag)),
                Some(Err(e)) => return Err(CommandError::new(Text::literal(e))),
                None => (0, None),
            };
            let mut tool = ItemStack {
                item: p.id.as_str().into(),
                count: 1,
                damage,
                extra,
            };
            tool.settle(self.items());
            return Ok(tool);
        }
        let entity = self
            .source_entity(lp)
            .ok_or_else(|| err("permissions.requires.entity", &[]))?;
        if !entity.is_living() {
            return Err(CommandError::new(Text::translate(
                "commands.drop.no_held_items",
                &[self.target_name(lp, entity)],
            )));
        }
        let slot = if ctx.has("offhand") {
            "weapon.offhand"
        } else {
            "weapon.mainhand"
        };
        Ok(self
            .slots_named(lp, &Owner::Entity(entity), slot)
            .first()
            .and_then(|s| self.slot_get(lp, s))
            .unwrap_or_else(empty_stack))
    }
}

use sunrise_gameplay_common::game::tables::GameItems as _;

use sunrise_gameplay_common::game::commands_common::CommandsCommonGameExt1 as _;

use sunrise_gameplay_common::game::commands_common::CommandsCommonGameExt2 as _;

use sunrise_gameplay_common::game::held_items::HeldItemsGameExt1 as _;

use sunrise_gameplay_common::game::native_hooks::ModGameExt1 as _;
