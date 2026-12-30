//! Server-side stack giving for native mods (`player_give_stack`, `player_place_item_back`).
use crate::game::ServerGame;
use crate::game::server_side::lan_crafting::place_back_in_inventory;
use crate::game::server_side::players::turn_parts;
use mod_api::{PlayerDataRefusal, PlayerRef};
use sunrise_gameplay_common::game::transactions::After;
use sunrise_items::items::ItemStack;
use sunrise_sim::lan::playerdata;

impl ServerGame<'_> {
    /// `GiveCommand.giveItem` for one stack: `Inventory.add`, the rest thrown for the player
    /// alone to pick up in their level, even when the hook is running in another one.
    pub(in crate::game) fn player_give_stack(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        player: PlayerRef,
        stack: ItemStack,
    ) -> Result<Option<ItemStack>, PlayerDataRefusal> {
        self.player_write_gate(lp, player)?;
        let owner = Some(playerdata::uuid_ints(player.uuid()));
        let mut rest = None;
        let ran = self.native_as_player_handle(lp, player, |game, lp| {
            rest = game.give_acting_stack(lp, stack, owner);
            // containerMenu.broadcastChanges: InventoryChangeTrigger.
            if lp.common.pl.player.is_some()
                && let Some((record, _)) = game.acting_record(lp)
            {
                game.after_commit(lp, After::InventoryTrigger(record));
            }
        });
        if ran {
            Ok(rest)
        } else {
            Err(PlayerDataRefusal::Stale)
        }
    }

    /// `Inventory.placeItemBackInInventory(stack, sendPacket)` for one stack, in the player's level.
    pub(in crate::game) fn player_place_item_back(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        player: PlayerRef,
        stack: ItemStack,
        send_packet: bool,
    ) -> Result<Option<ItemStack>, PlayerDataRefusal> {
        self.player_write_gate(lp, player)?;
        let mut rest = None;
        let ran = self.native_as_player_handle(lp, player, |game, lp| {
            rest = game.place_acting_stack_back(lp, stack, send_packet);
            if let Some((record, _)) = game.acting_record(lp) {
                game.after_commit(lp, After::InventoryTrigger(record));
            }
        });
        if ran {
            Ok(rest)
        } else {
            Err(PlayerDataRefusal::Stale)
        }
    }

    /// The slot packets, then `Player.drop(stack, false)` of what did not fit; both wait for an
    /// open transaction's commit. Returns the overflow only when the player's level is unavailable.
    fn place_acting_stack_back(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        stack: ItemStack,
        send_packet: bool,
    ) -> Option<ItemStack> {
        let uuid = self.native_acting_id(lp);
        self.journal_player(lp, uuid);
        let mut parts = turn_parts(&mut lp.common.pl, &mut lp.pl);
        let (placed, mut dropped) = place_back_in_inventory(&mut parts, self.items(), [stack]);
        if send_packet
            && !placed.is_empty()
            && let Some((player, _)) = self.acting_record(lp)
        {
            let slots = placed.into_iter().map(|(slot, _)| slot).collect();
            self.after_commit(lp, After::InventorySlots { player, slots });
        }
        let stack = dropped.pop()?;
        let Some(capture) = self.server_player_capture(lp, uuid) else {
            return Some(stack);
        };
        self.after_commit(
            lp,
            After::PlayerDrop {
                player: capture.player,
                body: capture.body,
                level: capture.level,
                eye: capture.eye,
                stack,
            },
        );
        None
    }
}

use sunrise_gameplay_common::game::native_hooks::ModGameExt1 as _;
use sunrise_gameplay_common::game::tables::GameItems as _;
use sunrise_gameplay_common::game::transactions::TransactionsGameExt as _;
