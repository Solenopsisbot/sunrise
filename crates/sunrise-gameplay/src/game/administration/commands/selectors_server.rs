use super::{Dim, Selector, Target};
use crate::game::server_side::ServerState;
use sunrise_command::args::Sort;
use sunrise_core::random::RandomSource;
use sunrise_sim::store::{occupant::ServerOccupant, section_index::unpack_section};

impl crate::game::ServerGame<'_> {
    /// `f` in a scope of `dim`'s level when it is open and enterable; a level that is not contributes nothing and is never opened.
    pub(in crate::game) fn in_open_level<T>(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        dim: super::Dim,
        f: impl FnOnce(&mut Self, &mut crate::game::server_side::ServerTurn) -> T,
    ) -> Option<T> {
        if dim == lp.common.lv.dim() {
            return Some(f(self, lp));
        }
        let id = crate::game::server_side::levels::LevelId::loaded(lp, self, dim)?;
        self.run_in_level(lp, id, f).ok()
    }
    /// The entity or player with `uuid` in `dim`'s level: a UUID is unique in one level only.
    fn target_with_uuid_in(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        dim: super::Dim,
        uuid: u128,
    ) -> Option<Target> {
        self.in_open_level(lp, dim, |g, lp| {
            let words = [96, 64, 32, 0].map(|shift| (uuid >> shift) as u32 as i32);
            g.target_by_uuid(lp, uuid)
                .filter(|&t| !t.is_player() || g.target_level(lp, t) == dim)
                .or_else(|| g.target_with_uuid(lp, words))
        })?
    }
    /// The entity with `uuid` in the first level that holds one, in the server's order.
    pub(in crate::game) fn target_in_any_level(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        uuid: u128,
    ) -> Option<Target> {
        self.loaded_level_order(lp)
            .into_iter()
            .find_map(|dim| self.target_with_uuid_in(lp, dim, uuid))
    }
    /// Every level's entity with `uuid`, in the server's order.
    pub(in crate::game) fn targets_in_all_levels(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        uuid: u128,
    ) -> Vec<Target> {
        self.loaded_level_order(lp)
            .into_iter()
            .filter_map(|dim| self.target_with_uuid_in(lp, dim, uuid))
            .collect()
    }

    /// What `target` is in the store of the level in place; none when it is in another level.
    fn stored_occupant(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        target: Target,
    ) -> Option<ServerOccupant> {
        let id = ServerState::side_resident_target_id(lp, self, target)?;
        lp.common.lv.store.by_id(mod_api::EntityId::new(id)?)
    }

    /// Sorts what a selector found in the level in place, as `EntitySelector.addEntities` lists it:
    /// in `EntityLookup.getEntities` order, the order the entities and the players were added to the
    /// level (`ServerLevel.players` too), or with a search box (`boxed`) in
    /// `EntitySectionStorage.getEntities` order: sections by x, then by z and y as their packed keys
    /// sort (negative after non-negative), each in joining order.
    fn order_selected(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        found: &mut [(Target, f64)],
        boxed: bool,
    ) {
        if found.len() < 2 {
            return;
        }
        let store = &lp.common.lv.store;
        if boxed {
            found.sort_by_cached_key(|&(target, _)| {
                self.stored_occupant(lp, target)
                    .and_then(|occupant| store.sections().section_of(occupant))
                    .map_or((i32::MAX, u32::MAX, u32::MAX, u32::MAX), |seat| {
                        let section = unpack_section(seat.section);
                        (section.x, section.z as u32, section.y as u32, seat.at)
                    })
            });
            return;
        }
        found.sort_by_cached_key(|&(target, _)| {
            self.stored_occupant(lp, target)
                .and_then(|occupant| store.lookup_added(occupant))
                .unwrap_or(u64::MAX)
        });
    }

    /// The level whose store holds the player `t`; for one no store holds, the level they are known to be in.
    fn player_dim(&self, lp: &crate::game::server_side::ServerTurn, t: Target) -> Dim {
        ServerState::side_resident_target_id(lp, self, t)
            .and_then(|id| ServerState::side_server_resident_entity(lp, self, id))
            .map_or_else(
                || {
                    let dim = self.target_level(lp, t);
                    log::warn!(
                        "selector: {t:?} is in no level's store; listed in {}",
                        dim.id()
                    );
                    dim
                },
                |resident| resident.dim,
            )
    }

    /// EntitySelector.findEntities, and findPlayers for a selector of players only.
    pub fn select(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        s: &Selector,
    ) -> Vec<Target> {
        if let Some(name) = &s.player_name {
            return self.player_named(lp, name).into_iter().collect();
        }
        if let Some(uuid) = s.uuid {
            return self.target_in_any_level(lp, uuid).into_iter().collect();
        }
        let origin = {
            let p = self.source_position(lp);
            [
                s.pos[0].unwrap_or(p[0]),
                s.pos[1].unwrap_or(p[1]),
                s.pos[2].unwrap_or(p[2]),
            ]
        };
        // EntitySelectorParser: `@e` and `@n` keep only `Entity::isAlive`. A
        // registered selector type decides for itself (`native_selector_kept`).
        let alive_only = matches!(s.kind, 'e' | 'n') && s.token.is_none();
        let mut players: Vec<Target> = Vec::new();
        match (s.kind, self.server.command_source.as_ref()) {
            // @s: the executing entity (none for a server source).
            ('s', Some(source)) => players.extend(source.entity),
            ('s', None) => players.extend(self.source_entity(lp)),
            // A guest in place is among the players, in join order.
            _ if lp.common.pl.player.is_some()
                && self.server.players.actor_conn().is_none()
                && (!alive_only
                    || lp
                        .common
                        .pl
                        .player
                        .as_ref()
                        .is_some_and(|p| p.health.health() > 0.0)) =>
            {
                players.push(Target::Player);
            }
            _ => {}
        }
        if s.kind != 's' {
            players.extend(self.player_candidates(lp, s, alive_only));
        }
        // `@s` is tested where the entity is, whichever level the command runs in.
        let own_dim = match players.first() {
            Some(&t) if s.kind == 's' && !t.is_player() => self.resident_target_dimension(lp, t),
            _ => None,
        };
        let source_dim = own_dim.unwrap_or_else(|| lp.common.lv.dim());
        // EntitySelectorParser.getSelector: dx, dy, dz or a distance maximum give the search box
        // `EntitySelector.addEntities` walks the entity sections with.
        let boxed =
            s.delta.iter().any(Option::is_some) || s.distance.is_some_and(|(_, hi)| hi.is_some());
        // EntitySelector.findPlayers: a selector of players never walks a level's entities.
        let walks_entities = s.kind != 's'
            && s.include_entities
            && !s
                .types
                .iter()
                .any(|(ty, negated)| !negated && ty == "minecraft:player");
        let mut out: Vec<(Target, f64)> = Vec::new();
        if walks_entities {
            // A selector with a spatial constraint reaches the level the command
            // runs in only; an unbounded one reaches every loaded level
            // (EntitySelector.findEntities), each with its own players.
            let dims = if s.world_limited() {
                vec![source_dim]
            } else {
                self.loaded_level_order(lp)
            };
            let players: Vec<(Dim, Target)> = players
                .into_iter()
                .map(|t| (self.player_dim(lp, t), t))
                .collect();
            for dim in dims {
                let mut candidates: Vec<Target> = players
                    .iter()
                    .filter(|(at, _)| *at == dim)
                    .map(|&(_, t)| t)
                    .collect();
                let kept = self.in_open_level(lp, dim, |g, lp| {
                    candidates.extend(g.level_candidates(lp, alive_only));
                    let mut kept = g.select_in_level(lp, candidates, s, origin);
                    // The sorts are stable, so this order also breaks their ties.
                    g.order_selected(lp, &mut kept, boxed);
                    g.native_selector_kept(lp, s, kept)
                });
                out.extend(kept.into_iter().flatten());
            }
        } else {
            // EntitySelector.findPlayers: `ServerLevel.players` in the order they joined the
            // level the command runs in, else `PlayerList.players`.
            let in_level = s.kind != 's' && s.world_limited();
            if in_level {
                players.retain(|&t| self.player_dim(lp, t) == source_dim);
            }
            let kept = self.in_open_level(lp, source_dim, |g, lp| {
                let mut kept = g.select_in_level(lp, players, s, origin);
                if in_level {
                    g.order_selected(lp, &mut kept, false);
                }
                g.native_selector_kept(lp, s, kept)
            });
            out = kept.unwrap_or_default();
        }
        match s.sort {
            Sort::Nearest => out.sort_by(|a, b| a.1.total_cmp(&b.1)),
            Sort::Furthest => out.sort_by(|a, b| b.1.total_cmp(&a.1)),
            Sort::Random => {
                for i in (1..out.len()).rev() {
                    let j = lp
                        .common
                        .lv
                        .world
                        .random
                        .get_mut()
                        .next_int_bound(i as i32 + 1)
                        .unwrap_or(0) as usize;
                    out.swap(i, j);
                }
            }
            Sort::Arbitrary => {}
        }
        out.into_iter()
            .take(s.limit.max(1))
            .map(|(t, _)| t)
            .collect()
    }
}

use sunrise_gameplay_common::game::commands_common::CommandsCommonGameExt2 as _;

use sunrise_gameplay_common::game::side_ops::world::SideOps as _;

#[cfg(test)]
#[path = "selector_order_tests.rs"]
mod selector_order_tests;
