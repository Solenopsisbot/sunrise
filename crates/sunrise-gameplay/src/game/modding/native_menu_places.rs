//! Mod menu slots backed by storage that is not a block entity (arismoko/horizon#3385):
//! NeoForge 26.3's `StackCopySlot` and `ResourceHandlerSlot`. A mod opens its menu with
//! `player_open_mod_menu` (#3384) and backs its container slots with
//! `player_back_mod_menu_slots`. The guest's `native_menu` then mirrors those places, so the
//! client sees ordinary synced slots, and a pickup or shift-click on the menu goes through the
//! places' own handlers in one transaction. Nothing runs per tick: the mirror is refreshed after
//! each click on the menu and at each change notice (an `ItemPlace` write to the backing
//! player's places, queued as `NativeMenuEvent::PlacesChanged` and taken after the write), and
//! only slots whose stack changed are written. A menu no mod backed never reaches this module's
//! work: `GuestMenus::slot_places` stays `None` and every path below returns first.
use super::native_menus::native_menu_inventory_slot;
use crate::game::ServerGame;
use mod_api::__private::game::*;
use mod_api::{
    Hand, ItemPlace, ItemResource, MenuContainer, MenuRef, MenuSlotBackRefusal, MenuSlotPlace,
    ServerHost,
};
use sunrise_gameplay_common::game::api_values::{TryIntoApi, TryIntoEngine};
use sunrise_gameplay_common::game::native_menu_values::MenuSlotPlaces;
use sunrise_items::items::ItemStack;
use sunrise_sim::lan::{
    GuestView,
    guest::Guest,
    menu::{Menu, NativeMenuEvent, Slots},
};
use sunrise_sim::menu::{SlotContext, apply_menu_slot_rules, item_max_stack};

/// A held container's identity: the stack without the contents its `ITEM_ITEMS` handler
/// writes (`minecraft:container`, `minecraft:bundle_contents`), so writes through the menu
/// keep it and another stack put in its place does not.
fn held_identity(stack: &ItemStack) -> ItemStack {
    let mut stack = stack.clone();
    if let Some(data) = stack.extra.as_deref_mut() {
        data.container.clear();
        data.bundle_contents.clear();
        data.set_other("minecraft:bundle_contents", None);
    }
    stack.tidy();
    stack
}

/// The player slot a backed menu shows, including equipment when declared.
fn player_index(open: &Menu, slot: usize) -> Option<usize> {
    match open.mod_type {
        Some(kind) => kind.player_index(slot),
        None => native_menu_inventory_slot(open.size, i32::try_from(slot).ok()?),
    }
}

impl ServerGame<'_> {
    /// A guest row with its player record: the turn's boxes while it acts, its slot otherwise.
    pub(in crate::game) fn guest_view<'a>(
        &'a self,
        lp: &'a crate::game::server_side::ServerTurn,
        row: &'a Guest,
    ) -> GuestView<'a> {
        let player = if self.server.players.actor_conn() == Some(row.conn) {
            crate::game::server_side::players::turn_view(&lp.common.pl, &lp.pl)
        } else {
            self.server
                .players
                .get(row.player)
                .expect("a listed guest row has a reachable player record")
                .view()
        };
        GuestView { row, player }
    }

    /// The inventory slot holding `hand`'s stack (selected hotbar slot, or 40) and that stack.
    pub(in crate::game::server_side) fn held_by<'a>(
        guest: GuestView<'a>,
        hand: Hand,
    ) -> (usize, Option<&'a ItemStack>) {
        let selected = guest.player.selected;
        match hand {
            Hand::Off => (40, guest.player.items.offhand.as_ref()),
            _ => (
                selected,
                guest
                    .player
                    .items
                    .inventory
                    .get(selected)
                    .and_then(Option::as_ref),
            ),
        }
    }

    /// `menu_back_slots`: backs `menu`'s first container slots with `places`. An
    /// empty list takes the backing away; a slot no longer backed is emptied, so the copy it
    /// showed never becomes the menu's own storage. In the player's own turn (an item's use
    /// that opened the menu), the record holds the acting player's inventory, so mirroring
    /// and resending wait until after the turn.
    pub fn menu_back_slots(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        menu: MenuRef,
        places: Vec<MenuSlotPlace>,
    ) -> Result<(), MenuSlotBackRefusal> {
        let player = menu.fields().player;
        let window = menu.fields().window;
        let uuid = player.uuid();
        let guest = self
            .native_menu_guest(lp, menu)
            .ok_or(MenuSlotBackRefusal::NoPlayerOrWindow)?;
        let Some(open) = guest.menu.as_ref() else {
            return Err(MenuSlotBackRefusal::UnsupportedMenu);
        };
        // A blockless mod menu's slots are all the game's to show (`Slots::Native`); a block
        // menu names the slots it leaves to the mod (`block_slots`), which are the ones a
        // backing fills. A block menu that names none reads only its container.
        let block_slots = open.mapped_block_slots();
        let blockless = open.slots == Slots::Native && open.owned_slots().is_none();
        if !blockless && block_slots.is_empty() {
            return Err(MenuSlotBackRefusal::UnsupportedMenu);
        }
        let size = open.size;
        let free: Vec<usize> = if blockless {
            (0..size).collect()
        } else {
            (0..size)
                .filter(|&slot| block_slots.get(slot).copied().flatten().is_none())
                .collect()
        };
        if places.len() > free.len() {
            return Err(MenuSlotBackRefusal::TooManyPlaces);
        }
        // The stacks the held places are bound to, as they are now.
        let mut held = [None, None];
        for place in &places {
            if let MenuSlotPlace::HeldItem { hand, .. } = *place {
                let (index, stack) = Self::held_by(guest, hand);
                held[usize::from(hand == Hand::Off)] = stack.map(|s| (index, held_identity(s)));
            }
        }
        let conn = guest.conn;
        let acting = self.server.players.actor_conn() == Some(conn);
        let host: &mut dyn ServerHost = &mut crate::game::server_side::ServerAt {
            g: &mut *self,
            lp: &mut *lp,
        };
        if let Some(index) = places
            .iter()
            .position(|place| !place.resolves(host, player))
        {
            return Err(MenuSlotBackRefusal::PlaceUnresolved { index });
        }
        let transactional = !self.common.transactions.is_empty();
        if transactional {
            self.journal_menus(lp, player);
            self.journal_menu_click(lp, conn);
        }
        // A notice belongs to the window, not the backing that happened to queue it.
        let noticed = self.server.lan.as_ref().is_some_and(|lan| {
            lan.hub.native_menu_events.iter().any(|event| {
                matches!(event, NativeMenuEvent::PlacesChanged { uuid: owner, window: queued }
                    if *owner == uuid && *queued == window)
            })
        });
        let Some(menus) = self.guest_menus_mut(lp, conn) else {
            return Err(MenuSlotBackRefusal::NoPlayerOrWindow);
        };
        let count = places.len();
        let mut slots = vec![None; if blockless { count } else { size }];
        for (index, place) in places.into_iter().enumerate() {
            slots[free[index]] = Some(place);
        }
        let entry = &mut menus.slot_places;
        let before = entry
            .as_ref()
            .filter(|old| old.window == window)
            .map_or(0, |old| old.places.iter().flatten().count());
        *entry = (count > 0).then_some(MenuSlotPlaces {
            window,
            places: slots,
            held,
            noticed,
        });
        if let Some(lan) = self.server.lan.as_mut()
            && let Some(index) = lan.hub.guests.connection_index(conn)
            && let Some(shown) = lan.hub.guests.native_menu_mut(index)
        {
            shown.resize(size, None);
            for &slot in free.iter().take(before.max(count)) {
                shown[slot] = None;
            }
        }
        if transactional && !acting {
            self.after_commit(
                lp,
                sunrise_gameplay_common::game::transactions::After::BackedMenuClick(
                    conn, uuid, menu, window,
                ),
            );
            return Ok(());
        }
        if acting {
            // Slots cleared above reach the client through the container sync after the turn.
            self.after_commit(
                lp,
                sunrise_gameplay_common::game::transactions::After::MenuPlacesNotice(
                    conn, uuid, window,
                ),
            );
            return Ok(());
        }
        if count > 0 {
            self.refresh_menu_places(lp, conn, menu);
        }
        if before > count
            && let Some(lan) = self.server.lan.as_mut()
        {
            lan.hub.resend_menu(
                conn,
                window,
                &lp.common.lv.world,
                &mut crate::game::server_side::players::ServerPlayers::new(
                    &mut self.server.players,
                    &mut lp.common.pl,
                    &mut lp.pl,
                ),
            );
        }
        Ok(())
    }

    /// Writes a block-backed menu's mod-backed slots back after the ordinary click engine ran:
    /// it moves the mirror (`native_menu`), so each place receives the stack the mirror shows
    /// and the next sync shows what the place took. A block menu's named container slots are
    /// not here; the click engine wrote those directly. Any other menu returns at the first
    /// check.
    pub(in crate::game) fn flush_menu_places(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        conn: u32,
        window: i32,
        before: &[Option<ItemStack>],
    ) {
        let Some((backed_window, _)) = self.menu_places_of(lp, conn) else {
            return;
        };
        if backed_window != window {
            return;
        }
        let Some(guest) = self.server.lan.as_ref().and_then(|lan| lan.hub.guest(conn)) else {
            return;
        };
        let Some(menu) = self.native_menu_ref(lp, guest.uuid, window) else {
            return;
        };
        let mirror = guest.native_menu.clone();
        let result = self.write_menu_place_items(lp, conn, menu, before, &mirror);
        // A place that refused leaves the mirror describing a move that did not happen: read
        // the places again and send the corrected slots, as a refused backed click does.
        self.refresh_menu_places(lp, conn, menu);
        if result.is_err()
            && let Some(lan) = self.server.lan.as_mut()
        {
            lan.hub.resend_menu(
                conn,
                window,
                &lp.common.lv.world,
                &mut crate::game::server_side::players::ServerPlayers::new(
                    &mut self.server.players,
                    &mut lp.common.pl,
                    &mut lp.pl,
                ),
            );
        }
        if result == Ok(true)
            && let Some(pos) = self
                .server
                .lan
                .as_ref()
                .and_then(|lan| lan.hub.guest(conn))
                .and_then(|guest| guest.menu.as_ref())
                .and_then(|menu| menu.pos)
        {
            // The menu's slots changed through its places; report them as a block change
            // would, in menu order.
            self.notify_block_menu_slot_changed(lp, pos, |_, _| None);
        }
    }

    /// Read this opening's container and display slots in menu order.
    pub(super) fn mapped_menu_contents(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        conn: u32,
        window: i32,
    ) -> Option<Vec<Option<ItemStack>>> {
        let guest = self.server.lan.as_ref()?.hub.guest(conn)?;
        let open = guest
            .menu
            .as_ref()
            .filter(|m| m.window == window && !m.removed)?;
        open.slots
            .read(&lp.common.lv.world, self.guest_view(lp, guest))
    }

    /// Store a mapped window's menu-order contents. The caller owns the transaction for the
    /// whole move, including the cursor and inventory, if a backing provider can refuse it.
    pub(super) fn write_mapped_menu_contents(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        conn: u32,
        window: i32,
        items: Vec<Option<ItemStack>>,
    ) -> Option<()> {
        let guest = self.server.lan.as_ref()?.hub.guest(conn)?;
        let open = guest
            .menu
            .as_ref()
            .filter(|m| m.window == window && !m.removed)?;
        let slots = open.slots;
        let key = guest.player;
        let menu = self.native_menu_ref(lp, guest.uuid, window)?;
        if self.active_menu_places(lp, conn).is_some() {
            let before = guest.native_menu.clone();
            self.write_menu_place_items(lp, conn, menu, &before, &items)
                .ok()?;
            self.native_menu_guest(lp, menu)?;
        }
        if !self.common.transactions.is_empty() {
            self.journal_menus(lp, menu.fields().player);
        }
        use sunrise_sim::lan::PlayerRecords;
        let mut players = crate::game::server_side::players::ServerPlayers::new(
            &mut self.server.players,
            &mut lp.common.pl,
            &mut lp.pl,
        );
        let mut player = players.parts(key)?;
        self.server.lan.as_mut()?.hub.update_guest(conn, |guest| {
            slots.write(&mut lp.common.lv.world, guest, &mut player, items)
        })
    }

    /// Write the place-backed entries of the click's menu-order contents through their
    /// handlers. A partial transfer refuses the move so the click's transaction can abort.
    fn write_menu_place_items(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        conn: u32,
        menu: MenuRef,
        before: &[Option<ItemStack>],
        items: &[Option<ItemStack>],
    ) -> Result<bool, ()> {
        let player = menu.fields().player;
        let window = menu.fields().window;
        let mut writes = Vec::new();
        if before.len() != items.len() {
            return Err(());
        }
        for (slot, (previous, desired)) in before.iter().zip(items).enumerate() {
            if previous == desired {
                continue;
            }
            let Some(place) = self.native_menu_place(lp, conn, window, slot) else {
                continue;
            };
            if !place.resolves(
                &mut crate::game::server_side::ServerAt { g: self, lp },
                player,
            ) || !self.held_places_bound(lp, conn, player)
            {
                return Err(());
            }
            let inner = menu_slot_place_item_place(place, player);
            let current = inner
                .with_stack(
                    &mut crate::game::server_side::ServerAt { g: self, lp },
                    |stack| stack.project().ok_or(()),
                )
                .transpose()?;
            let desired = desired
                .as_ref()
                .map(|stack| stack.try_into_api())
                .transpose()
                .map_err(|_| ())?;
            let expected = previous
                .as_ref()
                .map(|stack| stack.try_into_api())
                .transpose()
                .map_err(|_| ())?;
            if current != expected {
                return Err(());
            }
            writes.push((inner, current, desired));
        }
        if writes.is_empty() {
            return Ok(false);
        }
        self.storage_transaction(lp, |game, lp, tx| {
            let host = &mut crate::game::server_side::ServerAt { g: game, lp };
            for (inner, current, desired) in &writes {
                if let Some(stack) = current {
                    let count = stack.count();
                    if inner
                        .extract(host, tx, &ItemResource::of(stack), count)
                        .map_err(|_| ())?
                        != count
                    {
                        return Err(());
                    }
                }
                if let Some(stack) = desired {
                    let count = stack.count();
                    if inner
                        .insert(host, tx, &ItemResource::of(stack), count)
                        .map_err(|_| ())?
                        != count
                    {
                        return Err(());
                    }
                }
            }
            Ok(true)
        })
        .map_err(|_| ())
    }

    /// What container slot `n` of `conn`'s menu `window` shows, when a mod backed it.
    pub(in crate::game) fn native_menu_place(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        conn: u32,
        window: i32,
        n: usize,
    ) -> Option<MenuSlotPlace> {
        let backed = self.active_menu_places(lp, conn)?;
        (backed.window == window).then_some(())?;
        backed.places.get(n).copied().flatten()
    }

    /// The window and number of backed slots in `conn`'s menu.
    pub fn menu_places_of(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        conn: u32,
    ) -> Option<(i32, usize)> {
        let backed = self.active_menu_places(lp, conn)?;
        Some((backed.window, backed.places.len()))
    }

    pub(super) fn active_menu_places<'a>(
        &'a self,
        lp: &'a crate::game::server_side::ServerTurn,
        conn: u32,
    ) -> Option<&'a MenuSlotPlaces> {
        let lan = self.server.lan.as_ref()?;
        let backed = self.guest_menus(lp, conn)?.slot_places.as_ref()?;
        let open = lan.hub.guest(conn)?.menu.as_ref()?;
        (open.window == backed.window && !open.removed && open.has_native_slots()).then_some(backed)
    }

    pub(in crate::game::server_side) fn forget_menu_places(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        conn: u32,
    ) {
        if let Some(menus) = self.guest_menus_mut(lp, conn) {
            menus.slot_places = None;
        }
    }

    /// Whether the stacks `conn`'s held places were bound to are still where they were: the same
    /// inventory slot (the same hotbar slot selected) holding the same stack, its contents aside.
    pub(super) fn held_places_bound(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        conn: u32,
        player: mod_api::PlayerRef,
    ) -> bool {
        let Some(backed) = self
            .guest_menus(lp, conn)
            .and_then(|menus| menus.slot_places.as_ref())
        else {
            return true;
        };
        if backed.held.iter().all(Option::is_none) {
            return true;
        }
        let Some(row) = self.online_player_record(lp, player) else {
            return false;
        };
        let guest = self.guest_view(lp, row);
        [Hand::Main, Hand::Off]
            .into_iter()
            .zip(&backed.held)
            .all(|(hand, bound)| {
                let Some((index, identity)) = bound else {
                    return true;
                };
                let (now, stack) = Self::held_by(guest, hand);
                now == *index && stack.is_some_and(|stack| held_identity(stack) == *identity)
            })
    }

    /// Copies each place's stack into the guest's `native_menu` where it changed, which the next
    /// container sync sends; closes the menu, as a gone block entity's, once a place stops
    /// resolving or a held place's stack is no longer the bound one. False when it closed or was
    /// not open.
    fn refresh_menu_places(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        conn: u32,
        menu: MenuRef,
    ) -> bool {
        let Some((window, count)) = self.menu_places_of(lp, conn) else {
            return false;
        };
        let player = menu.fields().player;
        let mut open = self.held_places_bound(lp, conn, player);
        if let Some(lan) = self.server.lan.as_mut()
            && let Some(index) = lan.hub.guests.connection_index(conn)
            && let Some(shown) = lan.hub.guests.native_menu_mut(index)
        {
            if shown.len() < count {
                shown.resize(count, None);
            }
        }
        for n in 0..count {
            // A slot the declaration gives to the block's container is not mirrored here.
            let Some(place) = self.native_menu_place(lp, conn, window, n) else {
                continue;
            };
            let host: &mut dyn ServerHost = &mut crate::game::server_side::ServerAt {
                g: &mut *self,
                lp: &mut *lp,
            };
            if !open || !place.resolves(host, player) {
                open = false;
                break;
            }
            let stack = ItemPlace::MenuSlot { menu, slot: n }
                .with_stack(host, |stack| stack.project())
                .flatten()
                .and_then(|stack| stack.try_into_engine(self.items()).ok());
            let Some(lan) = self.server.lan.as_mut() else {
                return false;
            };
            let guests = &mut lan.hub.guests;
            let Some(index) = guests.connection_index(conn) else {
                return false;
            };
            if let Some(shown) = guests.native_menu_mut(index).and_then(|m| m.get_mut(n))
                && *shown != stack
            {
                *shown = stack;
            }
        }
        if !open {
            self.forget_menu_places(lp, conn);
            self.request_menu_close(lp, conn, window, menu.fields().generation);
        }
        open
    }

    /// The storage-change notice: an `ItemPlace` write to `place`, if it is a place of a player
    /// whose open menu a mod backed (their hand or inventory, a container held there, their
    /// menu's slots), queues one look at that menu's places for after the write
    /// (`NativeMenuEvent::PlacesChanged`). Any other write, and every write while no menu is
    /// backed, returns at the first checks.
    pub fn notice_menu_place_write(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        place: &ItemPlace,
    ) {
        let mut root = place;
        while let ItemPlace::Nested { parent, .. } = root {
            root = &**parent;
        }
        let uuid = match root {
            ItemPlace::PlayerHand { player, .. } | ItemPlace::PlayerSlot { player, .. } => *player,
            ItemPlace::MenuSlot { menu, .. } => menu.fields().player.uuid(),
            _ => return,
        };
        if self.server.lan.as_ref().is_none_or(|lan| {
            lan.hub.guests.iter().all(|guest| {
                self.guest_menus(lp, guest.conn)
                    .is_none_or(|m| m.slot_places.is_none())
            })
        }) {
            return;
        }
        if let Some(conn) = self.native_conn(uuid)
            && let Some(window) = self.menu_places_of(lp, conn).map(|(window, ..)| window)
        {
            self.after_commit(
                lp,
                sunrise_gameplay_common::game::transactions::After::MenuPlacesNotice(
                    conn, uuid, window,
                ),
            );
        }
    }

    /// Queues one look at the places of `conn`'s backed menu (`NativeMenuEvent::PlacesChanged`),
    /// unless one is already waiting to be taken.
    pub(in crate::game) fn queue_menu_places_notice(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        conn: u32,
        uuid: u128,
        window: i32,
    ) {
        let Some(backed) = self
            .guest_menus_mut(lp, conn)
            .and_then(|m| m.slot_places.as_mut())
            .filter(|backed| backed.window == window && !backed.noticed)
        else {
            return;
        };
        backed.noticed = true;
        let Some(lan) = self.server.lan.as_mut() else {
            return;
        };
        lan.hub
            .native_menu_events
            .push(NativeMenuEvent::PlacesChanged { uuid, window });
    }

    /// A change notice taken (`NativeMenuEvent::PlacesChanged`): the backed menu's places looked
    /// at again, or forgotten once that menu is no longer open.
    pub fn menu_places_changed(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        uuid: u128,
        window: i32,
    ) {
        let Some(conn) = self.native_conn(uuid) else {
            return;
        };
        let Some(backed) = self
            .guest_menus_mut(lp, conn)
            .and_then(|menus| menus.slot_places.as_mut())
            .filter(|backed| backed.window == window)
        else {
            return;
        };
        backed.noticed = false;
        match self.native_menu_ref(lp, uuid, window) {
            Some(menu) => {
                self.refresh_menu_places(lp, conn, menu);
            }
            None => self.forget_menu_places(lp, conn),
        }
    }

    /// The menu `window` closed (`NativeMenuEvent::Closed`): its places end with it. Its
    /// mirrored slots went with the menu (`native_menu` is cleared on close).
    pub(in crate::game::server_side) fn menu_places_closed(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        uuid: u128,
        window: i32,
    ) {
        if let Some(conn) = self.native_conn(uuid)
            && self
                .guest_menus(lp, conn)
                .and_then(|menus| menus.slot_places.as_ref())
                .is_some_and(|backed| backed.window == window)
        {
            self.forget_menu_places(lp, conn);
        }
    }

    /// The inventory slot of a held backpack takes no click.
    pub(super) fn backed_menu_slot_enabled(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        guest: &Guest,
        slot: usize,
    ) -> bool {
        let Some(open) = &guest.menu else {
            return true;
        };
        let Some(index) = player_index(open, slot) else {
            return true;
        };
        !self
            .active_menu_places(lp, guest.conn)
            .is_some_and(|backed| {
                backed
                    .held
                    .iter()
                    .flatten()
                    .any(|(bound, _)| *bound == index)
            })
    }

    /// What the menu's own slot rules (`menu_slot_rules`, the locked held-backpack slot) say of a
    /// backed slot: whether it may take `amount` of `resource`, whether it may give its stack up,
    /// and how many it holds. Click admission and the slot probes both ask this, so a probe
    /// answers what a click would do.
    pub(super) fn place_menu_rules(
        &self,
        lp: &crate::game::server_side::ServerTurn,
        conn: u32,
        slot: usize,
        resource: &ItemResource,
        amount: u32,
    ) -> (bool, bool, u32) {
        let Some(guest) = self.server.lan.as_ref().and_then(|lan| lan.hub.guest(conn)) else {
            return (false, false, 0);
        };
        let Some(open) = guest.menu.as_ref() else {
            return (false, false, 0);
        };
        if !self.backed_menu_slot_enabled(lp, guest, slot) {
            return (false, false, 0);
        }
        let view = self.guest_view(lp, guest);
        if !self.listens(&open.registry_id) {
            return (true, true, u32::MAX);
        }
        let Some(stack) = resource
            .to_stack(amount)
            .and_then(|stack| stack.try_into_engine(self.items()).ok())
        else {
            return (true, true, u32::MAX);
        };
        apply_menu_slot_rules(
            Some(&crate::game::server_side::ServerAtRef { g: self, lp }),
            &open.registry_id,
            player_index(open, slot).unwrap_or(slot),
            &stack,
            SlotContext::blockless(
                &view,
                open.pos.map(|(x, y, z)| [x, y, z]),
                if slot < open.size {
                    MenuContainer::Main
                } else {
                    MenuContainer::Player
                },
            ),
            (true, true, u32::MAX),
            item_max_stack(self.items(), &stack),
        )
    }

    /// A click on a backed menu (`AbstractContainerMenu.clicked`'s `PICKUP` and `QUICK_MOVE`),
    /// done through the places' handlers in one transaction. `None` lets ordinary display-menu
    /// routing run, for a menu no mod backed or a click this backing does not handle. Before any
    /// click on a backed menu a held place's stack must still be the bound one; else the menu
    /// closes and the click does nothing.
    pub fn place_menu_click(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        uuid: u128,
        window: i32,
        slot: i32,
        button: i32,
        mode: i32,
    ) -> Option<bool> {
        use sunrise_gameplay_common::game::lan_menu_data::ClickReply;
        let conn = self.native_conn(uuid)?;
        let (backed_window, count) = self.menu_places_of(lp, conn)?;
        if backed_window != window {
            return None;
        }
        let menu = self.native_menu_ref(lp, uuid, window)?;
        if !self.held_places_bound(lp, conn, menu.fields().player) {
            self.reply_menu_click(lp, conn, ClickReply::Close(window));
            return Some(true);
        }
        let at = usize::try_from(slot).ok()?;
        let guest = self.native_menu_guest(lp, menu)?;
        let open = guest.menu.as_ref()?;
        let (size, player_slots, total) =
            (open.size, open.declared_player_slots(), open.slot_count());
        let has_equipment = open.equipment_slots() > 0;
        let pickup = mode == 0 && matches!(button, 0 | 1);
        if !(pickup || mode == 1) || (count..size).contains(&at) || at >= total {
            return None;
        }
        // The held backpack's own slot takes no click, so it can't go into itself.
        let applied = if !self.backed_menu_slot_enabled(lp, &guest, at)
            || (at < count
                && (ItemPlace::MenuSlot { menu, slot: at }).amount(
                    &mut crate::game::server_side::ServerAt {
                        g: &mut *self,
                        lp: &mut *lp,
                    },
                ) > 0
                && menu.probe_slot_gives(
                    &mut crate::game::server_side::ServerAt {
                        g: &mut *self,
                        lp: &mut *lp,
                    },
                    at,
                ) != Ok(Some(true)))
        {
            true
        } else {
            let accepts = |game: &crate::game::ServerGame<'_>,
                           lp: &crate::game::server_side::ServerTurn,
                           slot,
                           resource: &ItemResource,
                           amount| {
                game.place_menu_rules(lp, conn, slot, resource, amount)
            };
            if pickup {
                click_pickup(lp, self, menu, at, button == 1, accepts)
            } else {
                click_quick_move(
                    lp,
                    self,
                    menu,
                    at,
                    BackedLayout {
                        size,
                        player_slots,
                        has_equipment,
                        count,
                    },
                    accepts,
                )
            }
        };
        if applied {
            self.after_commit(
                lp,
                sunrise_gameplay_common::game::transactions::After::BackedMenuClick(
                    conn, uuid, menu, window,
                ),
            );
        } else {
            self.reply_menu_click(lp, conn, ClickReply::Resend(window));
        }
        Some(applied)
    }

    pub(in crate::game) fn publish_backed_menu_click(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        conn: u32,
        uuid: u128,
        menu: MenuRef,
        window: i32,
    ) {
        if self.native_menu_ref(lp, uuid, window) == Some(menu)
            && (self.menu_places_of(lp, conn).is_none() || self.refresh_menu_places(lp, conn, menu))
        {
            self.reply_menu_click(
                lp,
                conn,
                sunrise_gameplay_common::game::lan_menu_data::ClickReply::Resend(window),
            );
        }
    }
}

/// `PICKUP` on menu slot `at`: an empty cursor takes all (or half, `right`) of the slot; a
/// full one puts all (or one) in, or swaps with a slot of another item. All or nothing.
fn click_pickup(
    lp: &mut crate::game::server_side::ServerTurn,
    game: &mut crate::game::ServerGame<'_>,
    menu: MenuRef,
    slot: usize,
    right: bool,
    accepts: impl Fn(
        &crate::game::ServerGame<'_>,
        &crate::game::server_side::ServerTurn,
        usize,
        &ItemResource,
        u32,
    ) -> (bool, bool, u32),
) -> bool {
    let cursor = menu.cursor();
    let at = ItemPlace::MenuSlot { menu, slot };
    game.storage_transaction(lp, |host, lp, tx| {
        let here = at.resource(&mut crate::game::server_side::ServerAt {
            g: &mut *host,
            lp: &mut *lp,
        });
        let have = at.amount(&mut crate::game::server_side::ServerAt {
            g: &mut *host,
            lp: &mut *lp,
        });
        if let Some(here) = &here
            && !accepts(host, lp, slot, here, have).1
        {
            return Ok(());
        }
        let Some(held) = cursor.resource(&mut crate::game::server_side::ServerAt {
            g: &mut *host,
            lp: &mut *lp,
        }) else {
            let Some(here) = here else {
                return Ok(());
            };
            let want = if right { have.div_ceil(2) } else { have };
            let out = at
                .extract(
                    &mut crate::game::server_side::ServerAt {
                        g: &mut *host,
                        lp: &mut *lp,
                    },
                    tx,
                    &here,
                    want,
                )
                .map_err(|_| ())?;
            return match cursor.insert(
                &mut crate::game::server_side::ServerAt {
                    g: &mut *host,
                    lp: &mut *lp,
                },
                tx,
                &here,
                out,
            ) == Ok(out)
            {
                true => Ok(()),
                false => Err(()),
            };
        };
        let carried = cursor.amount(&mut crate::game::server_side::ServerAt {
            g: &mut *host,
            lp: &mut *lp,
        });
        let (place, _, max) = accepts(host, lp, slot, &held, carried);
        if !place {
            return Ok(());
        }
        let room = if here.as_ref() == Some(&held) {
            max.saturating_sub(have)
        } else {
            max
        };
        let put = at
            .insert(
                &mut crate::game::server_side::ServerAt {
                    g: &mut *host,
                    lp: &mut *lp,
                },
                tx,
                &held,
                (if right { 1 } else { carried }).min(room),
            )
            .map_err(|_| ())?;
        if put > 0 {
            return match cursor.extract(
                &mut crate::game::server_side::ServerAt {
                    g: &mut *host,
                    lp: &mut *lp,
                },
                tx,
                &held,
                put,
            ) == Ok(put)
            {
                true => Ok(()),
                false => Err(()),
            };
        }
        let Some(here) = here.filter(|here| *here != held && carried <= max) else {
            return Ok(());
        };
        let swapped = at.extract(
            &mut crate::game::server_side::ServerAt {
                g: &mut *host,
                lp: &mut *lp,
            },
            tx,
            &here,
            have,
        ) == Ok(have)
            && cursor.extract(
                &mut crate::game::server_side::ServerAt {
                    g: &mut *host,
                    lp: &mut *lp,
                },
                tx,
                &held,
                carried,
            ) == Ok(carried)
            && at.insert(
                &mut crate::game::server_side::ServerAt {
                    g: &mut *host,
                    lp: &mut *lp,
                },
                tx,
                &held,
                carried,
            ) == Ok(carried)
            && cursor.insert(
                &mut crate::game::server_side::ServerAt {
                    g: &mut *host,
                    lp: &mut *lp,
                },
                tx,
                &here,
                have,
            ) == Ok(have);
        match swapped {
            true => Ok(()),
            false => Err(()),
        }
    })
    .is_ok()
}

/// Slot counts of a backed menu for `QUICK_MOVE` routing (`Kind::Mod` / `InventoryMenu`).
#[derive(Clone, Copy)]
struct BackedLayout {
    size: usize,
    player_slots: usize,
    has_equipment: bool,
    count: usize,
}

/// Equipment menu slot `resource` equips into after the 36 inventory slots, if any.
fn equip_target(game: &ServerGame<'_>, resource: &ItemResource, inventory: usize) -> Option<usize> {
    let stack = resource
        .to_stack(1)
        .and_then(|stack| stack.try_into_engine(game.items()).ok())?;
    match sunrise_sim::mobs::equip::equippable(game.items(), &stack).map(|e| e.slot) {
        Some("head") => Some(inventory),
        Some("chest") => Some(inventory + 1),
        Some("legs") => Some(inventory + 2),
        Some("feet") => Some(inventory + 3),
        Some("offhand") => Some(inventory + 4),
        _ => None,
    }
}

/// `QUICK_MOVE` on backed menu slot `at`, matching `Kind::Mod` and `InventoryMenu.quickMoveStack`.
fn click_quick_move(
    lp: &mut crate::game::server_side::ServerTurn,
    game: &mut crate::game::ServerGame<'_>,
    menu: MenuRef,
    at: usize,
    layout: BackedLayout,
    accepts: impl Fn(
        &crate::game::ServerGame<'_>,
        &crate::game::server_side::ServerTurn,
        usize,
        &ItemResource,
        u32,
    ) -> (bool, bool, u32),
) -> bool {
    let from = ItemPlace::MenuSlot { menu, slot: at };
    let Some(resource) = from.resource(&mut crate::game::server_side::ServerAt {
        g: &mut *game,
        lp: &mut *lp,
    }) else {
        return true;
    };
    let amount = from.amount(&mut crate::game::server_side::ServerAt { g: game, lp });
    if !accepts(game, lp, at, &resource, amount).1
        || (at >= layout.size
            && menu.slot_gives(&crate::game::server_side::ServerAtRef { g: game, lp }, at)
                == Some(false))
    {
        return true;
    }
    let inventory = layout.size + layout.player_slots;
    let equip_slot = (layout.has_equipment && (layout.size..inventory).contains(&at))
        .then(|| equip_target(game, &resource, inventory))
        .flatten();
    let move_range = |host: &mut ServerGame<'_>,
                      lp: &mut crate::game::server_side::ServerTurn,
                      tx: &mod_api::TransactionContext,
                      left: &mut u32,
                      first: usize,
                      len: usize,
                      reverse: bool|
     -> Result<(), ()> {
        for merge in [true, false] {
            for i in 0..len {
                if *left == 0 {
                    return Ok(());
                }
                let slot = if reverse {
                    first + len - 1 - i
                } else {
                    first + i
                };
                let to = ItemPlace::MenuSlot { menu, slot };
                match to.resource(&mut crate::game::server_side::ServerAt {
                    g: &mut *host,
                    lp: &mut *lp,
                }) {
                    Some(here) if merge && here == resource => {}
                    None if !merge => {}
                    _ => continue,
                }
                let (place, _, max) = accepts(host, lp, slot, &resource, *left);
                if !place {
                    continue;
                }
                let room = max.saturating_sub(to.amount(&mut crate::game::server_side::ServerAt {
                    g: &mut *host,
                    lp: &mut *lp,
                }));
                let moved = to
                    .insert(
                        &mut crate::game::server_side::ServerAt {
                            g: &mut *host,
                            lp: &mut *lp,
                        },
                        tx,
                        &resource,
                        (*left).min(room),
                    )
                    .map_err(|_| ())?;
                if moved > 0 {
                    if from.extract(
                        &mut crate::game::server_side::ServerAt {
                            g: &mut *host,
                            lp: &mut *lp,
                        },
                        tx,
                        &resource,
                        moved,
                    ) != Ok(moved)
                    {
                        return Err(());
                    }
                    *left -= moved;
                }
            }
        }
        Ok(())
    };
    game.storage_transaction(lp, |host, lp, tx| {
        let mut left = amount;
        if at < layout.size {
            move_range(
                host,
                lp,
                tx,
                &mut left,
                layout.size,
                layout.player_slots,
                true,
            )?;
        } else if at >= inventory {
            move_range(
                host,
                lp,
                tx,
                &mut left,
                layout.size,
                layout.player_slots,
                false,
            )?;
        } else {
            move_range(host, lp, tx, &mut left, 0, layout.count, false)?;
            if left == amount
                && let Some(slot) = equip_slot
                && (ItemPlace::MenuSlot { menu, slot })
                    .resource(&mut crate::game::server_side::ServerAt { g: host, lp })
                    .is_none()
            {
                move_range(host, lp, tx, &mut left, slot, 1, false)?;
            }
        }
        Ok::<(), ()>(())
    })
    .is_ok()
}

use sunrise_gameplay_common::game::slot_rules::GameSlotRules as _;

use sunrise_gameplay_common::game::tables::GameItems as _;

use sunrise_gameplay_common::game::transactions::TransactionsGameExt as _;

#[cfg(test)]
#[path = "native_menu_places_tests.rs"]
mod tests;
