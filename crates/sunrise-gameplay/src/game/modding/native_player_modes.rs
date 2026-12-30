//! A player's permission level for native server mods, through a
//! `PlayerRef` (docs/modding/src/how-to/native-mods.md): the `Player` reads the handle's game
//! mode reads don't give, and what the player may do to blocks and other
//! players (`mayUseItemAt`, `mayInteract`, `canHarmPlayer`). They return None for a stale
//! handle or a player who isn't online here.
use crate::game::ServerGame;
use mod_api::{BlockFace, GameMode, PlayerRef};
use sunrise_core::position::BlockPos;
use sunrise_gameplay_common::game::native_world_read_common::block_face_direction;
use sunrise_items::items::ItemStack;

impl ServerGame<'_> {
    /// The player's permission level, 0 to 4 (`Player.permissions()`,
    /// `PlayerList.getProfilePermissions`): an op's level, the
    /// single-player owner's 4 with commands allowed. A suspended player and a
    /// bodyless console keep their permission level. None for a stale player.
    pub fn player_permission_level(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        player: PlayerRef,
    ) -> Option<u8> {
        let key = self
            .player_handle_key(lp, player)
            .or_else(|| self.online_player_record(lp, player).map(|g| g.player))?;
        // The command being executed keeps its source snapshot in `ui.registries`.
        // A live handle instead sees the same permission as the outgoing tree.
        if self.player_in_turn(key) && self.server.players.actor_conn().is_none() {
            return Some(if self.common.allow_commands() { 4 } else { 0 });
        }
        Some(self.view_player(lp, key).ok()?.mode().permission)
    }
    /// `Player.hasInfiniteMaterials`: the `instabuild` ability, which
    /// creative mode gives.
    pub(in crate::game) fn player_has_infinite_materials(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        player: PlayerRef,
    ) -> Option<bool> {
        Some(
            self.player_handle_view(lp, player)?
                .mode()
                .abilities
                .instabuild,
        )
    }
    /// `Player.canUseGameMasterBlocks`: `abilities.instabuild` and a permission
    /// level of at least 2, as command blocks, structure blocks and jigsaws ask.
    pub(in crate::game) fn player_can_use_game_master_blocks(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        player: PlayerRef,
    ) -> Option<bool> {
        let instabuild = self
            .player_handle_view(lp, player)?
            .mode()
            .abilities
            .instabuild;
        Some(instabuild && self.player_permission_level(lp, player)? >= 2)
    }
    /// `ServerPlayerGameMode.getPreviousGameModeForPlayer`: the mode the
    /// player last left (`previousPlayerGameType`, saved with the player), or
    /// `Some(None)` when they never changed mode. None for a stale or
    /// unavailable player.
    pub fn player_previous_game_mode(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        player: PlayerRef,
    ) -> Option<Option<GameMode>> {
        Some(self.player_handle_view(lp, player)?.mode().previous_mode)
    }
    /// `Player.mayUseItemAt(pos, face, stack)`: the game's own check for an
    /// item used on a block (`Game::may_use_item_at`), with the player's
    /// `mayBuild` as the handle reads it. None for a stale or unavailable
    /// player, and for a guest in another level than the one in place, whose
    /// blocks it can't test.
    pub(in crate::game) fn player_may_use_item_at(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        player: PlayerRef,
        pos: [i32; 3],
        face: BlockFace,
        stack: &ItemStack,
    ) -> Option<bool> {
        let key = self.player_handle_view(lp, player)?.key();
        if !self.player_in_turn(key)
            && self
                .player_key_row(key)
                .is_some_and(|guest| guest.dimension != lp.common.lv.dim().id())
        {
            return None;
        }
        let may_build = self.player_may_build(lp, player)?;
        Some(self.may_use_item_at(lp, may_build, pos, block_face_direction(face), stack))
    }
    /// `ServerLevel.mayInteract(player, pos)`: whether the player may change
    /// the block at `pos` in the level in place, as the game's own block use,
    /// buckets and breaks ask (`may_interact_at` for the acting player). A
    /// guest's spawn protection comes from `spawn_protection_for`; the console's
    /// record, which has no connection, has none. Loads no chunks. None for a stale or unavailable player, and for a guest in
    /// another level than the one in place.
    pub(in crate::game) fn player_may_interact(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        player: PlayerRef,
        pos: [i32; 3],
    ) -> Option<bool> {
        let key = self.player_handle_view(lp, player)?.key();
        let spawn_protection = if self.player_in_turn(key) {
            lp.pl.action.spawn_protection
        } else if let Some(guest) = self.player_key_row(key) {
            if guest.dimension != lp.common.lv.dim().id() {
                return None;
            }
            self.server
                .lan
                .as_ref()
                .and_then(|host| self.spawn_protection_for(host, guest.uuid))
        } else {
            None
        };
        Some(self.may_interact_under(lp, spawn_protection, BlockPos::new(pos[0], pos[1], pos[2])))
    }
    /// `ServerPlayer.canHarmPlayer(other)`: the `pvp` rule and the two
    /// players' teams, as an attack, an arrow or a trident asks them
    /// (`player_may_harm`). None when either handle is stale or unavailable.
    pub(in crate::game) fn player_can_harm(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        player: PlayerRef,
        other: PlayerRef,
    ) -> Option<bool> {
        self.player_handle_view(lp, player)?;
        self.player_handle_view(lp, other)?;
        let player_body = self.server_player_body(lp, player)?.entity();
        let other_body = self.server_player_body(lp, other)?.entity();
        let attacker = self.native_target_team(lp, self.native_entity_target(lp, player_body)?)?;
        let victim = self.native_target_team(lp, self.native_entity_target(lp, other_body)?)?;
        Some(self.player_may_harm(
            player_body.wire_id(),
            other_body.wire_id(),
            attacker,
            victim,
        ))
    }
}

use sunrise_gameplay_common::game::game_mode_common::GameModeCommonGameExt1 as _;

use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt5 as _;

use sunrise_gameplay_common::game::native_server::NativeServerGameExt1 as _;

#[cfg(test)]
mod instabuild_tests {
    use super::*;
    use crate::game::native_guest_turn_tests::with_guests;
    use sunrise_gameplay_common::game::SideGame;

    #[ignore = "daily"]
    #[test]
    fn survival_with_instabuild_and_creative_without_instabuild_follow_instabuild() {
        mod_platform::__private::test_platform::install();
        with_guests(|game| {
            game.with_turn(|game, lp| {
                let (a, b) = (game.player(lp, 12).unwrap(), game.player(lp, 13).unwrap());
                let set = |game: &mut ServerGame<'_>, conn: u32, mode: GameMode, instabuild| {
                    let host = game.server.lan.as_ref().unwrap();
                    let mut parts = game
                        .server
                        .players
                        .by_conn_mut(host, conn)
                        .unwrap()
                        .mode_parts();
                    parts.set_mode(mode);
                    *parts.permission = 2;
                    parts.abilities.update_for_mode(mode.id());
                    parts.abilities.instabuild = instabuild;
                };
                set(game, 12, GameMode::Survival, true);
                assert_eq!(
                    a.has_infinite_materials(&SideGame::at_ref(&*game, lp)),
                    Some(true)
                );
                assert_eq!(
                    a.can_use_game_master_blocks(&SideGame::at_ref(&*game, lp)),
                    Some(true)
                );
                assert_eq!(
                    game.as_player(lp, 12, |game, lp| (
                        a.has_infinite_materials(&SideGame::at_ref(&*game, lp)),
                        a.can_use_game_master_blocks(&SideGame::at_ref(&*game, lp)),
                    ))
                    .unwrap(),
                    (Some(true), Some(true))
                );

                set(game, 13, GameMode::Creative, false);
                assert_eq!(
                    b.has_infinite_materials(&SideGame::at_ref(&*game, lp)),
                    Some(false)
                );
                assert_eq!(
                    b.can_use_game_master_blocks(&SideGame::at_ref(&*game, lp)),
                    Some(false)
                );
                assert_eq!(
                    game.as_player(lp, 13, |game, lp| (
                        b.has_infinite_materials(&SideGame::at_ref(&*game, lp)),
                        b.can_use_game_master_blocks(&SideGame::at_ref(&*game, lp)),
                    ))
                    .unwrap(),
                    (Some(false), Some(false))
                );
            });
        });
    }
}

#[cfg(test)]
mod may_interact_tests {
    use super::*;
    use crate::game::native_guest_turn_tests::{with_guests, with_guests_for_role};
    use sunrise_gameplay_common::game::{
        SideGame, execution_role::ExecutionRole, test_fixtures::fixture_root,
    };

    /// The world spawn at the origin, a spawn protection radius of 4 and guest 12 an operator:
    /// guest 13 is the one vanilla's `DedicatedServer.isUnderSpawnProtection` protects against.
    fn protect_spawn(game: &mut crate::game::ServerGame<'_>, radius: i32) {
        game.common.level.world_spawn = Some([0, 64, 0]);
        game.set_spawn_protection(radius);
        game.server.lan.as_mut().unwrap().hub.ops.insert(12, 4);
    }

    #[ignore = "daily"]
    #[test]
    fn a_dedicated_servers_spawn_protection_and_the_border_refuse_a_player() {
        mod_platform::__private::test_platform::install();
        with_guests_for_role(fixture_root(), ExecutionRole::DedicatedServer, |game| {
            game.with_turn(|game, lp| {
                assert_eq!(lp.common.lv.dim().id(), "minecraft:overworld");
                protect_spawn(game, 4);
                let (op, player) = (game.player(lp, 12).unwrap(), game.player(lp, 13).unwrap());
                let (inside, edge, outside) = ([4, 70, -4], [-4, 0, 4], [5, 64, 0]);
                for pos in [inside, edge] {
                    assert_eq!(
                        op.may_interact(&SideGame::at_ref(&*game, lp), pos),
                        Some(true),
                        "an operator"
                    );
                    assert_eq!(
                        player.may_interact(&SideGame::at_ref(&*game, lp), pos),
                        Some(false),
                        "a non-operator"
                    );
                }
                assert_eq!(
                    player.may_interact(&SideGame::at_ref(&*game, lp), outside),
                    Some(true)
                );
                // In their own turn the player gets the answer the game's own block use reads.
                let acting = game
                    .as_player(lp, 13, |game, lp| {
                        let at = sunrise_core::position::BlockPos::new(4, 70, -4);
                        (
                            player.may_interact(&SideGame::at_ref(&*game, lp), inside),
                            game.may_interact_at(lp, at),
                        )
                    })
                    .unwrap();
                assert_eq!(acting, (Some(false), false));

                // Past the world border (half of 59999968 from the origin) no one may.
                let past_border = [29_999_984, 64, 0];
                assert_eq!(
                    op.may_interact(&SideGame::at_ref(&*game, lp), past_border),
                    Some(false)
                );
                assert_eq!(
                    player.may_interact(&SideGame::at_ref(&*game, lp), [29_999_983, 64, 0]),
                    Some(true)
                );
                assert_eq!(
                    player.may_interact(&SideGame::at_ref(&*game, lp), past_border),
                    Some(false)
                );

                game.set_spawn_protection(0);
                assert_eq!(
                    player.may_interact(&SideGame::at_ref(&*game, lp), inside),
                    Some(true),
                    "radius 0"
                );

                let stale = mod_api::__private::game::player_ref(
                    mod_api::WorldEpoch::new(player.epoch().get() + 1),
                    player.record(),
                    player.uuid(),
                );
                assert_eq!(
                    stale.may_interact(&SideGame::at_ref(&*game, lp), inside),
                    None
                );
            });
        });
    }

    #[ignore = "daily"]
    #[test]
    fn an_integrated_server_has_no_spawn_protection() {
        mod_platform::__private::test_platform::install();
        with_guests(|game| {
            game.with_turn(|game, lp| {
                protect_spawn(game, 4);
                let player = game.player(lp, 13).unwrap();
                assert_eq!(
                    player.may_interact(&SideGame::at_ref(&*game, lp), [4, 70, -4]),
                    Some(true)
                );
                assert_eq!(
                    player.may_interact(&SideGame::at_ref(&*game, lp), [29_999_984, 64, 0]),
                    Some(false)
                );
            });
        });
    }
}
