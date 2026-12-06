use super::*;

impl crate::game::ServerGame<'_> {
    pub fn projectile_attack(&self, shot: &Projectile) -> Attack {
        let mut attack = match shot.owner {
            Some(Who::Player) => self
                .player_entity_id_by_connection(shot.guest)
                .or(self.server.combat.0.enchantment_projectile_attacker)
                .map_or_else(Attack::default, |entity| self.attack_of(entity)),
            Some(Who::Mob(entity)) => self.attack_of(entity as i32),
            None => Attack::default(),
        };
        self.set_projectile_attack(&mut attack, shot);
        attack.direct_holder = self
            .existing_holder_name_for_id(shot.core.id)
            .or_else(|| shot.uuid.map(sunrise_sim::save::uuid_text));
        attack
    }

    pub(in crate::game) fn set_projectile_attack(&self, attack: &mut Attack, shot: &Projectile) {
        sunrise_gameplay_common::game::CommonGame::set_projectile_source(attack, shot);
        let weapon = shot.arrow.as_ref().and_then(|arrow| {
            if matches!(shot.kind, ProjectileKind::Trident) {
                Some(&arrow.pickup_item)
            } else {
                arrow.fired_from_weapon.as_ref()
            }
        });
        self.set_projectile_weapon(attack, weapon);
    }
    pub(in crate::game) fn set_projectile_weapon(
        &self,
        attack: &mut Attack,
        weapon: Option<&ItemStack>,
    ) {
        if mod_api::__private::listened(mod_api::HookId::LivingIncomingDamage)
            || mod_api::__private::listened(mod_api::HookId::LivingDeath)
            || mod_api::__private::listened(mod_api::HookId::LootDrops)
            || weapon.is_some_and(|stack| {
                server_world_stations!(self)
                    .enchantments
                    .has_component(stack, "minecraft:armor_effectiveness")
            })
        {
            attack.projectile_weapon = weapon.cloned();
        }
    }
    pub fn shot_damage(&mut self, shot: &mut Projectile, victim: Option<&str>, who: Who) -> f32 {
        let base = self.shot_damage_base(shot, victim, who);
        if matches!(shot.kind, ProjectileKind::Trident) {
            base as f32
        } else {
            shot.arrow_damage_with_base(base) + shot.bonus.damage
        }
    }
    /// Collect only scoreboard entries the chosen death roll's tables read, or `None` when unneeded.
    pub(in crate::game) fn death_scores_for_roll(
        &self,
        loot: &sunrise_world::loot::LootData,
        tables: &[&str],
        context_holders: &[Option<&str>],
    ) -> Option<std::sync::Arc<sunrise_world::loot::LootScores>> {
        let board = &self.common.score.board.scores;
        if board.is_empty() {
            return None;
        }
        let needs = loot.table_score_needs(tables, true);
        if needs.is_empty() {
            return None;
        }
        if needs.all {
            let all: sunrise_world::loot::LootScores = board
                .iter()
                .map(|(holder, scores)| {
                    (
                        holder.clone(),
                        scores
                            .iter()
                            .map(|(objective, score)| (objective.clone(), score.value))
                            .collect(),
                    )
                })
                .collect();
            return (!all.is_empty()).then(|| std::sync::Arc::new(all));
        }
        let mut collected = sunrise_world::loot::LootScores::new();
        let mut add_holder = |holder: &str| {
            if collected.contains_key(holder) {
                return;
            }
            let Some(scores) = board.get(holder) else {
                return;
            };
            let matched: std::collections::BTreeMap<String, i32> = needs
                .objectives
                .iter()
                .filter_map(|objective| {
                    scores
                        .get(objective)
                        .map(|score| (objective.clone(), score.value))
                })
                .collect();
            if !matched.is_empty() {
                collected.insert(holder.to_owned(), matched);
            }
        };
        if needs.context_targets {
            for holder in context_holders.iter().flatten() {
                add_holder(holder);
            }
        }
        for holder in &needs.fixed_holders {
            add_holder(holder);
        }
        (!collected.is_empty()).then(|| std::sync::Arc::new(collected))
    }

    /// Build a `LootEntity` for a resolved damage entity id, falling back to retained provenance.
    fn provenance_loot_entity(
        &mut self,
        id: i32,
        kind: Option<&str>,
        holder: Option<&str>,
    ) -> sunrise_world::loot::LootEntity {
        use crate::game::server_side::lan_actions_server::CombatPlayer;
        if let Ok(raw_id) = u32::try_from(id)
            && let Some(player) = self.combat_player(raw_id)
        {
            return match player {
                CombatPlayer::InPlace => self.killer_loot_entity(self.server.lan_acting),
                CombatPlayer::Parked(guest) => {
                    let conn = guest.conn;
                    self.killer_loot_entity(Some(conn))
                }
                CombatPlayer::Displaced(_, _) => sunrise_world::loot::LootEntity {
                    holder: holder
                        .map(str::to_owned)
                        .or_else(|| self.existing_holder_name_for_id(raw_id)),
                    ..sunrise_world::loot::LootEntity::new("minecraft:player")
                },
            };
        }
        if let Some(target) = self.level_entity(id) {
            let mut entity = self.target_loot_entity(target);
            if entity.holder.is_none() {
                entity.holder = holder.map(str::to_owned).or_else(|| {
                    u32::try_from(id)
                        .ok()
                        .and_then(|raw| self.existing_holder_name_for_id(raw))
                });
            }
            return entity;
        }
        let mut entity = sunrise_world::loot::LootEntity {
            kind: kind.unwrap_or_default().to_owned(),
            living: false,
            holder: holder.map(str::to_owned).or_else(|| {
                u32::try_from(id)
                    .ok()
                    .and_then(|raw| self.existing_holder_name_for_id(raw))
            }),
            ..Default::default()
        };
        if let Ok(raw) = u32::try_from(id)
            && self.server.combat.0.charged_exploders.contains(&raw)
        {
            entity.powered = true;
            entity.living = true;
        }
        entity
    }
    pub fn drop_death_loot(
        &mut self,
        m: &mut Mob,
        player_uuid: Option<u128>,
        player_killed: bool,
        killer: sunrise_world::loot::LootEntity,
        consumed: bool,
        pos: [f64; 3],
        source: Option<(&'static str, u32)>,
    ) {
        let orbs = self.drop_death_loot_items(
            m,
            player_uuid,
            player_killed,
            killer,
            consumed,
            pos,
            source,
        );
        if let Some(amount) = orbs {
            self.spawn_orbs(pos, amount as u32);
        }
    }

    /// `EnchantmentHelper.processMobExperience`: the killer's equipment, the killed mob's random.
    pub(super) fn mob_kill_experience(&mut self, killed: &mut Mob, amount: i32) -> i32 {
        let killer = self.mob_damage_source(killed).1;
        let ctx = sunrise_items::enchant::EffectContext {
            this: Some(&killed.kind.id),
            this_motion: Some((killed.fall_distance, killed.extra.fall_flying)),
            ..Default::default()
        };
        self.kill_experience(killer, ctx, &mut killed.random, amount)
    }

    pub(in crate::game) fn kill_experience(
        &mut self,
        killer: u32,
        ctx: sunrise_items::enchant::EffectContext<'_>,
        killed_random: &mut sunrise_core::random::LegacyRandom,
        amount: i32,
    ) -> i32 {
        use crate::game::{commands::Target, server_side::lan_actions_server::CombatPlayer};
        use sunrise_sim::mobs::finalize::EquipmentRead;

        if killer == 0 {
            return amount;
        }
        let (target, displaced) = match self.combat_player(killer) {
            Some(CombatPlayer::InPlace) => (Some(Target::Player), None),
            Some(CombatPlayer::Parked(guest)) => (Some(Target::Guest(guest.conn)), None),
            Some(CombatPlayer::Displaced(depth, _)) => (None, Some(depth)),
            None => (self.level_entity(killer as i32), None),
        };
        if target.is_none() && displaced.is_none() {
            return amount;
        }
        const COMPONENT: &str = "minecraft:mob_experience";
        let enchantments = self.stations().enchantments.clone();
        let mut value = amount as f32;
        for slot in mod_api::EquipmentSlot::ALL {
            let stack = if let Some(depth) = displaced {
                let frame = &self.server.lan_displaced_players.0[depth];
                self.command_guest(frame.record_conn).and_then(|guest| {
                    crate::game::native_living_refs::player_slot(
                        &guest.inventory,
                        frame.selected,
                        &guest.armor,
                        &guest.offhand,
                        &guest.equipment,
                        slot,
                    )
                    .map(EquipmentRead::resident)
                })
            } else {
                target.and_then(|target| self.equipment_stack_for(target, slot))
            };
            let Some(stack) = stack else { continue };
            let stack = stack.project();
            let slot = sunrise_items::equipment::SLOT_NAMES[slot as usize];
            let mut levels = stack.all_enchantments().into_owned();
            levels.retain(|(id, _)| {
                enchantments.get(id).is_some_and(|enchantment| {
                    enchantment.effects.get(COMPONENT).is_some() && enchantment.matches_slot(slot)
                })
            });
            if levels.is_empty() {
                continue;
            }
            value = enchantments.modify_entity_value(
                &levels,
                COMPONENT,
                &ctx,
                &mut self.common.world.random,
                killed_random,
                value,
            );
        }
        value as i32
    }
    pub(in crate::game) fn death_experience(
        &mut self,
        m: &mut Mob,
        player_uuid: Option<u128>,
        player_killed: bool,
        consumed: bool,
    ) -> Option<i32> {
        let mob_drops = self
            .common
            .ui
            .rules
            .bool_at(sunrise_game_data::gamerules::vanilla::MOB_DROPS);
        let experience = sunrise_sim::mobs::drops::experience_reward(m, player_killed, mob_drops);
        let reward = experience.filter(|_| !consumed)?;
        let reward = self.mob_kill_experience(m, reward);
        let kind = sunrise_gameplay_common::game::native_hooks::mob_kind(m);
        Some(self.living_experience_drop(m.core.id, &kind, player_uuid, reward))
    }
    /// Hurt and settle a living target before the projectile resumes its on-hit work.
    /// The weapon is committed only when hurtServer accepts this projectile's source.
    pub fn damage_projectile_with_weapon(
        &mut self,
        projectile: &Projectile,
        id: u32,
        amount: f32,
        source: Damage,
        aim: Option<sunrise_sim::mobs::Aim>,
    ) -> bool {
        if self.server.combat.0.attack().projectile != Some(projectile.core.id as i32) {
            let attack = self.projectile_attack(projectile);
            return self.with_attack(attack, |game| {
                game.damage_projectile_with_weapon(projectile, id, amount, source, aim)
            });
        }
        let Some(index) = self
            .common
            .mob_index
            .find(&self.common.entities.mobs, id)
            .filter(|&i| !self.common.entities.mobs[i].removed)
        else {
            return false;
        };
        let plan = self.prepare_knockback_credit(
            id as i32,
            source.attacker,
            self.server.combat.0.attack(),
        );
        // The projectile's shooter, the hit's causing entity.
        let shooter = self.server.combat.0.attack().attacker;
        let decision = crate::game::server_side::entity_server::causer_decision!(self, shooter);
        let mut credit = plan.lend(&mut self.server.last_hurt_by_player);
        let (victim, lend) = crate::game::server_side::entity_server::victim_and_causer!(
            self, index, shooter, decision
        );
        let hurt = victim.damage_projectile(
            crate::game::server_side::entity_server::damage_level_of!(
                self,
                self.server.combat.0.attack(),
                &mut credit,
                lend
            ),
            amount,
            source,
            aim,
            [projectile.core.velocity.x, projectile.core.velocity.z],
        );
        let Some((index, hurt)) = self.complete_mob_hurt(index, hurt) else {
            return false;
        };
        self.finish_mob_damage_at(index);
        self.settle_creaking_hurt(id);
        hurt
    }
    /// The snapshot-dependent item half of a death. As NeoForge's
    /// `dropAllDeathLoot`, the experience is heard (`death_experience`) after
    /// the loot rolls and before the mods hear the item list
    /// (`living_drops`); the item entities still join the level before the
    /// orbs, which the caller spawns from the returned amount.
    pub(in crate::game) fn drop_death_loot_items(
        &mut self,
        m: &mut Mob,
        player_uuid: Option<u128>,
        player_killed: bool,
        killer: sunrise_world::loot::LootEntity,
        consumed: bool,
        pos: [f64; 3],
        source: Option<(&'static str, u32)>,
    ) -> Option<i32> {
        use sunrise_sim::mobs::{Who, drops};
        use sunrise_world::loot::LootEntity;
        let accepted = m
            .accepted_hit
            .take()
            .filter(|hit| hit.belongs_to(m.last_damage));
        if let Some(body) = self
            .common
            .entities
            .mobs
            .iter_mut()
            .find(|body| body.core.id == m.core.id)
        {
            body.accepted_hit = None;
        }
        let weapon = accepted.as_ref().and_then(|hit| hit.weapon.as_ref());
        let weapon = weapon.and_then(|stack| stack.try_into_api().ok());
        let Some(loot) = self.server.server_loot.0.get() else {
            return self.death_experience(m, player_uuid, player_killed, consumed);
        };
        let provenance = m
            .last_damage_provenance
            .as_ref()
            .filter(|p| p.belongs_to(m.last_damage));
        let player = || killer.clone();
        let damage = m.last_damage.map(|(d, _)| {
            let mut source = match d.attacker {
                Some(Who::Player) => Some(player()),
                Some(Who::Mob(id)) => self
                    .common
                    .entities
                    .mobs
                    .iter()
                    .any(|mob| mob.core.id == id)
                    .then(|| self.target_loot_entity(crate::game::commands::Target::Mob(id)))
                    // A charged creeper's blast kills after the creeper left the list.
                    .or_else(|| {
                        self.server
                            .combat
                            .0
                            .charged_exploders
                            .contains(&id)
                            .then(|| LootEntity {
                                powered: true,
                                holder: provenance
                                    .and_then(|p| p.causing_holder.clone())
                                    .or_else(|| self.existing_holder_name_for_id(id)),
                                ..LootEntity::new("minecraft:creeper")
                            })
                    })
                    // Non-charged exploding or removed causing mobs still keep type and holder.
                    .or_else(|| {
                        let kind =
                            provenance
                                .and_then(|p| p.causing_type.clone())
                                .or_else(|| {
                                    self.server
                                        .combat
                                        .0
                                        .exploded_kinds
                                        .iter()
                                        .rev()
                                        .find(|(mob, _)| *mob == id)
                                        .map(|(_, kind)| kind.clone())
                                })?;
                        Some(LootEntity {
                            holder: provenance
                                .and_then(|p| p.causing_holder.clone())
                                .or_else(|| self.existing_holder_name_for_id(id)),
                            ..LootEntity::new(&kind)
                        })
                    }),
                None => provenance.filter(|p| p.causing_id != 0).map(|p| {
                    self.provenance_loot_entity(
                        p.causing_id,
                        p.causing_type.as_deref(),
                        p.causing_holder.as_deref(),
                    )
                }),
            };
            if let Some(entity) = source.as_mut()
                && entity.holder.is_none()
            {
                entity.holder = provenance.and_then(|p| p.causing_holder.clone());
            }
            let direct = provenance.and_then(|p| {
                if p.direct_id == 0 {
                    return None;
                }
                if p.direct_id == p.causing_id
                    && let Some(mut entity) = source.clone()
                {
                    if entity.holder.is_none() {
                        entity.holder = p.direct_holder.clone();
                    }
                    return Some(entity);
                }
                Some(self.provenance_loot_entity(
                    p.direct_id,
                    p.direct_type.as_deref().or(d.direct).or(m.last_direct),
                    p.direct_holder.as_deref(),
                ))
            });
            loot_damage_with_provenance(d, source, direct, m.last_direct, provenance)
        });
        let vehicle = m.extra.mount.and_then(|id| self.vehicle_loot_entity(id));
        let kind = sunrise_gameplay_common::game::native_hooks::mob_kind(m);
        let death_variants = matches!(m.species(), Species::Chicken | Species::Frog)
            .then(|| self.world_variants().clone());
        let death = drops::Death {
            this_nbt: if loot.copies_entity_nbt() {
                self.command_target_nbt(crate::game::commands::Target::Mob(m.core.id))
                    .map(std::sync::Arc::new)
            } else {
                None
            },
            loot: &loot,
            damage,
            player: player_uuid.is_some().then(player),
            player_killed,
            luck: 0.0,
            vehicle,
            mob_drops: self
                .common
                .ui
                .rules
                .bool_at(sunrise_game_data::gamerules::vanilla::MOB_DROPS),
            world_seed: self.common.level.seed,
            variants: death_variants.as_ref(),
        };
        let raider = sunrise_sim::mobs::raider::is_raider(m.species());
        let to_stack = |stack: &sunrise_world::loot::LootStack| {
            if raider && stack.item == sunrise_sim::mobs::raider::BANNER {
                sunrise_sim::mobs::raider::ominous_banner()
            } else {
                from_loot(stack)
            }
        };
        // LootContextParams.ORIGIN of a death: the mob's position.
        let mut place = self.common.loot_place_at(
            [m.core.position.x, m.core.position.y, m.core.position.z],
            None,
        );
        // Populate `THIS_ENTITY`'s holder and only the scoreboard entries this death roll reads.
        place.this_holder =
            self.existing_holder_name(crate::game::commands::Target::Mob(m.core.id));
        let mob_table = drops::death_loot_table(m, death.mob_drops);
        let mut roll_tables: Vec<&str> = Vec::with_capacity(2);
        if let Some(table) = mob_table.as_deref() {
            roll_tables.push(table);
        }
        if death
            .damage
            .as_ref()
            .and_then(|d| d.source.as_ref())
            .is_some_and(|s| s.kind == "minecraft:creeper" && s.powered)
            && death.mob_drops
        {
            roll_tables.push("minecraft:charged_creeper/root");
        }
        let context_holders = [
            place.this_holder.as_deref(),
            death
                .damage
                .as_ref()
                .and_then(|d| d.source.as_ref())
                .and_then(|e| e.holder.as_deref()),
            death
                .damage
                .as_ref()
                .and_then(|d| d.direct.as_ref())
                .and_then(|e| e.holder.as_deref()),
            death.player.as_ref().and_then(|e| e.holder.as_deref()),
        ];
        place.scores = self.death_scores_for_roll(&loot, &roll_tables, &context_holders);
        let hurt = accepted.as_ref().map(|hit| hit.source()).or_else(|| {
            source.map(|(damage_type, causing)| {
                let mut hit = death_hurt_source(damage_type, causing);
                hit.position = m.last_damage.and_then(|(damage, _)| damage.from);
                hit
            })
        });
        let enchanted_loot = hurt
            .as_ref()
            .filter(|_| mod_api::__private::listened(mod_api::HookId::EnchantedEntityLoot))
            .zip(self.effect_living_ref(Some(m.core.id as i32)));
        let (items, skulls) = sunrise_world::loot::with_native_loot_place(place, || {
            let rolled = match enchanted_loot {
                Some((source, entity)) => {
                    let mut rolls =
                        crate::game::loot_rolls::ListenedRolls::new(self, entity, source);
                    drops::roll_death(m, &death, &mut rolls)
                }
                None => {
                    let mut rolls = drops::PlainRolls {
                        sequences: &mut self.server.rand_sequences,
                        level_random: &mut self.common.world.random,
                    };
                    drops::roll_death(m, &death, &mut rolls)
                }
            };
            let Some(hurt) = &hurt else {
                return drops::finish_death(m, &death, rolled, None);
            };
            // GetEquipmentDropChanceEvent, asked for each slot just before its roll.
            let id = m.core.id;
            let mut choose = |choice: drops::EquipmentChoice<'_>| {
                let stack = match choice.stack {
                    drops::Drop::Item(stack) => to_stack(stack),
                    drops::Drop::Stack(stack) => stack.clone(),
                    _ => return choice.chance,
                };
                let mut chance = choice.chance;
                let Ok(stack) = stack.try_into_api() else {
                    return chance;
                };
                self.native_get_equipment_drop_chance(
                    mod_api::__private::GetEquipmentDropChanceCall {
                        entity: id,
                        kind: &kind,
                        slot: EquipmentSlot::ALL[choice.slot],
                        source: hurt,
                        recently_hit: player_killed,
                        stack: &stack,
                        original_chance: choice.original,
                        preserved: choice.preserved,
                        chance: &mut chance,
                    },
                );
                chance
            };
            drops::finish_death(m, &death, rolled, Some(&mut choose))
        });
        if skulls && let Some(Who::Mob(id)) = m.last_damage.and_then(|(d, _)| d.attacker) {
            // Creeper.droppedSkulls: one head per charged explosion.
            self.server.combat.0.charged_exploders.retain(|c| *c != id);
            if let Some(creeper) = self
                .common
                .entities
                .mobs
                .iter_mut()
                .find(|o| o.core.id == id)
            {
                creeper.extra.charged = false;
            }
        }
        // The item drops come before the carried block and the orbs, so the
        // mods get them all at once and they still spawn in that order.
        let mut stacks = Vec::new();
        let mut rest = Vec::new();
        for d in items {
            match d {
                drops::Drop::Item(stack) => {
                    stacks.push(to_stack(&stack));
                }
                drops::Drop::Stack(stack) => {
                    stacks.push(stack);
                }
                other => rest.push(other),
            }
        }
        let table = drops::death_loot_table(m, death.mob_drops).filter(|t| loot.has_table(t));
        let context = LootDrops::from(mod_api::__private::built::LootDrops {
            damage_source: hurt,
            weapon: weapon.as_ref(),
            table: table.as_deref().unwrap_or_default(),
            dimension: self.common.dim.id(),
            origin: [m.core.position.x, m.core.position.y, m.core.position.z],
            block: None,
            entity: Some((m.core.id, &kind)),
            player: player_uuid,
            tool: None,
            explosion: None,
            used: false,
        });
        self.native_loot_drops(&context, &mut stacks);

        // Stack-only modifiers may replace or reorder table results. Custom
        // item-entity state stays on complete records outside that list.
        let mut stacks: Vec<(ItemStack, [f64; 3], i32)> = stacks
            .into_iter()
            .filter(|stack| stack.count > 0 && &*stack.item != "minecraft:air")
            .map(|stack| (stack, pos, 0))
            .collect();
        for d in rest {
            match d {
                drops::Drop::CarriedBlock(state) => {
                    use sunrise_sim::mobs::enderman;
                    let at = [m.core.position.x, m.core.position.y, m.core.position.z];
                    let special = self.local_difficulty(at).special();
                    let tool = enderman::carried_block_tool(
                        &server_world_stations!(self).enchantments,
                        server_world_items!(self),
                        &mut m.random,
                        special,
                    );
                    let drops = self.roll_block_loot(
                        at.map(|c| c.floor() as i32),
                        state,
                        Some(m.core.id),
                        enderman::carried_block_roll(&tool),
                    );
                    stacks.extend(
                        drops
                            .into_iter()
                            .filter(enderman::carried_block_drop_kept)
                            .filter(|stack| stack.count > 0 && &*stack.item != "minecraft:air")
                            .map(|stack| (stack, pos, 0)),
                    );
                }
                drops::Drop::Aged(stack, age) => {
                    let stack = to_stack(&stack);
                    if stack.count > 0 && &*stack.item != "minecraft:air" {
                        stacks.push((stack, pos, age));
                    }
                }
                drops::Drop::Item(_) | drops::Drop::Stack(_) | drops::Drop::Experience(_) => {}
            }
        }
        if m.species() == Species::CopperGolem {
            // CopperGolem.dropEquipment: the preserved equipment is part of
            // dropAllDeathLoot, so the mods hear it with the rest. It is
            // `spawnAtLocation` with no offset: at the golem's feet.
            let feet = [m.core.position.x, m.core.position.y, m.core.position.z];
            stacks.extend(
                sunrise_gameplay_common::game::golem_preserved_equipment(m)
                    .into_iter()
                    .map(|stack| (stack, feet, 0)),
            );
        }
        // Every death drop is its own ItemEntity, and the drop entity's own
        // random (not the level's) gives it the constructor's horizontal push
        // (its motion otherwise stays [0, 0.2, 0] and the drops land stacked
        // at the mob's centre, without disturbing the level random that the
        // orbs' merge ids and block ticks read next).
        let dying = DyingDrops {
            entity: m.core.id,
            kind: &kind,
            player: None,
            source: hurt,
            recently_hit: player_killed,
        };
        let orbs = self.death_experience(m, player_uuid, player_killed, consumed);
        self.drop_death_items(&dying, stacks, 10, |_| None);
        orbs
    }
    /// Evaluate weapon `minecraft:damage` modifier for `shot` without drawing crit RNG.
    pub(in crate::game) fn shot_damage_base(
        &mut self,
        shot: &Projectile,
        victim: Option<&str>,
        who: Who,
    ) -> f64 {
        let trident = matches!(shot.kind, ProjectileKind::Trident);
        let base_f64 = match shot.kind {
            ProjectileKind::Arrow { base_damage, .. } => base_damage,
            _ => 8.0,
        };
        let weapon = shot.arrow.as_ref().and_then(|a| {
            if trident {
                Some(&a.pickup_item)
            } else {
                a.fired_from_weapon.as_ref()
            }
        });
        let Some(weapon) = weapon else {
            return base_f64;
        };
        let player = self.own_entity_id() as u32;
        let attack = self.projectile_attack(shot);
        let causing = if attack.attacker != 0 {
            attack.attacker
        } else {
            shot.core.id as i32
        };
        let source = attack.player_source(
            if trident {
                "minecraft:trident"
            } else {
                "minecraft:arrow"
            },
            causing,
        );
        let mut ctx = attack.enchantment_context(source, victim.unwrap_or(""));
        ctx.this = victim;
        let victim = match who {
            Who::Player => player,
            Who::Mob(id) => id,
        };
        let victim = if victim >= sunrise_gameplay_common::game::dragon_common::SPECIAL {
            self.common
                .entities
                .dragon
                .as_ref()
                .map_or(victim, |dragon| dragon.id)
        } else {
            victim
        };
        f64::from(self.evaluate_weapon_damage(weapon, Some(victim), ctx, base_f64 as f32))
    }
}

use sunrise_gameplay_common::game::native_hooks::ModGameExt1 as _;

use sunrise_gameplay_common::game::player_identity::PlayerIdentityGameExt1 as _;

const OWN_CAUSE: [&str; 5] = [
    "minecraft:arrow",
    "minecraft:spectral_arrow",
    "minecraft:trident",
    "minecraft:fireball",
    "minecraft:small_fireball",
];

fn loot_damage_with_provenance(
    d: Damage,
    source: Option<sunrise_world::loot::LootEntity>,
    direct: Option<sunrise_world::loot::LootEntity>,
    last_direct: Option<&'static str>,
    provenance: Option<&sunrise_sim::health::DamageProvenance>,
) -> sunrise_world::loot::LootDamage {
    if let Some(p) = provenance {
        let direct = direct.or_else(|| {
            d.direct
                .or(last_direct)
                .map(|kind| sunrise_world::loot::LootEntity {
                    kind: kind.to_owned(),
                    ..Default::default()
                })
        });
        let own_cause = source.is_none()
            && !p.explicit_causing
            && p.causing_id == 0
            && direct
                .as_ref()
                .is_some_and(|entity| OWN_CAUSE.contains(&&*entity.kind));
        let source = if own_cause { direct.clone() } else { source };
        let (direct, is_direct) = match direct {
            Some(direct) => {
                let same = own_cause || (p.causing_id != 0 && p.causing_id == p.direct_id);
                (Some(direct), same)
            }
            None if p.explicit_direct_none => (None, source.is_none()),
            None if p.causing_id != 0 && p.direct_id == 0 => (None, false),
            None => (source.clone(), true),
        };
        return sunrise_world::loot::LootDamage {
            kind: source_damage_type(d).into(),
            source,
            direct,
            is_direct,
        };
    }
    loot_damage(d, source, d.direct.or(last_direct))
}

fn loot_damage(
    d: Damage,
    source: Option<sunrise_world::loot::LootEntity>,
    direct_kind: Option<&str>,
) -> sunrise_world::loot::LootDamage {
    let projectile = direct_kind.map(|kind| sunrise_world::loot::LootEntity {
        kind: kind.to_owned(),
        ..Default::default()
    });
    let own_cause = d.attacker.is_none()
        && projectile
            .as_ref()
            .is_some_and(|entity| OWN_CAUSE.contains(&&*entity.kind));
    let source = if own_cause {
        projectile.clone()
    } else {
        source
    };
    let is_direct = projectile.is_none() || own_cause;
    let direct = projectile.or_else(|| source.clone());
    sunrise_world::loot::LootDamage {
        kind: source_damage_type(d).into(),
        source,
        direct,
        is_direct,
    }
}

#[cfg(test)]
#[path = "death_loot_direct_tests.rs"]
mod direct_tests;
