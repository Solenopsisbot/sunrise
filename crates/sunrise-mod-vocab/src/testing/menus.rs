//! The menus fake: the blockless mod menus a test host opens, what each was opened with, its
//! live data, and the closes.
use super::FakeHost;
use crate::prelude::{MenusBackendMut, PlayerMenusBackend, PlayerMenusBackendMut};
use crate::{
    Hand, MenuDataRefusal, MenuKey, MenuRef, ModMenuOpen, OpenMenuError, PlayerRef, Text,
};
use std::collections::BTreeMap;

/// The opening bytes a [`ModMenuOpen`] carries at most, from its documented 32 KiB cap.
const MAX_MENU_EXTRA: usize = 32 * 1024;

// no wire: in-process testing harness state, not a mod boundary payload.
/// One blockless mod menu a [`FakeHost`] opened: the live handle, the request that opened it,
/// and its current data slots.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FakeModMenu {
    /// The live handle while it is open. It goes stale at the next open or close.
    pub menu: MenuRef,
    /// The declared content menu type it was opened as.
    pub kind: MenuKey,
    /// The title it was opened with.
    pub title: Text,
    /// Its one-time opening bytes.
    pub extra: Vec<u8>,
    /// Its live data, one entry per declared data slot.
    pub data: Vec<i32>,
    /// The screen position it was opened with, if any.
    pub pos: Option<[i32; 3]>,
    /// The hand its opener supplied, if any.
    pub hand: Option<Hand>,
}

// no wire: in-process testing harness state, not a mod boundary payload.
/// The mod menus a [`FakeHost`] opened, addressed by the handle
/// [`PlayerRef::container_menu`](crate::PlayerRef::container_menu) answers.
///
/// An open requested inside a transaction installs at the outermost commit; an abort keeps the
/// old menu and its data. A close removes the record and makes its handle stale.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct FakeMenus {
    /// Each player's open menu, by UUID.
    open: BTreeMap<u128, FakeModMenu>,
    /// Opens requested inside a transaction, waiting for the outermost commit.
    staged: Vec<OpenRequest>,
    /// Each player's last window id (`ServerPlayer.containerCounter`).
    counters: BTreeMap<u128, i32>,
    /// Each player's menu generation, moved at every open and close.
    generations: BTreeMap<u128, u64>,
    /// The window a staged handle names; never a live window.
    next_staged: i32,
}

#[derive(Clone, Debug)]
struct OpenRequest {
    player: PlayerRef,
    kind: MenuKey,
    title: Text,
    extra: Vec<u8>,
    data: Vec<i32>,
    pos: Option<[i32; 3]>,
    hand: Option<Hand>,
}

impl FakeMenus {
    /// The open menu `menu` names, or `None` once it closed or was replaced.
    pub fn get(&self, menu: MenuRef) -> Option<&FakeModMenu> {
        self.open.values().find(|open| open.menu == menu)
    }
    /// The menu `player` has open, or `None` while they have only their inventory menu.
    pub fn for_player(&self, player: PlayerRef) -> Option<&FakeModMenu> {
        self.open.get(&player.uuid())
    }
    /// Every open menu, by player UUID.
    pub fn iter(&self) -> impl Iterator<Item = &FakeModMenu> {
        self.open.values()
    }

    /// The player's current menu handle: the open menu, or window 0 (their inventory menu).
    fn container_menu(&self, player: PlayerRef) -> MenuRef {
        self.for_player(player).map_or_else(
            || crate::__private::game::menu_ref(player, 0, self.generation(player)),
            |open| open.menu,
        )
    }
    fn generation(&self, player: PlayerRef) -> u64 {
        self.generations.get(&player.uuid()).copied().unwrap_or(0)
    }
    /// Install `request` now as the player's menu, replacing the one they had, and return its
    /// live handle.
    fn install(&mut self, request: OpenRequest) -> MenuRef {
        let uuid = request.player.uuid();
        let counter = self.counters.entry(uuid).or_insert(0);
        *counter = *counter % 100 + 1;
        let generation = self.generations.entry(uuid).or_insert(0);
        *generation += 1;
        let menu = crate::__private::game::menu_ref(request.player, *counter, *generation);
        self.open.insert(
            uuid,
            FakeModMenu {
                menu,
                kind: request.kind,
                title: request.title,
                extra: request.extra,
                data: request.data,
                pos: request.pos,
                hand: request.hand,
            },
        );
        menu
    }
    /// Hold `request` for the outermost commit and return the staged handle naming it.
    fn stage(&mut self, request: OpenRequest) -> MenuRef {
        self.next_staged -= 1;
        let staged = crate::__private::game::menu_ref(request.player, self.next_staged, 0);
        self.staged.push(request);
        staged
    }
    /// Install every staged open, in request order, once the outermost transaction committed.
    pub(super) fn commit_staged(&mut self) {
        for request in std::mem::take(&mut self.staged) {
            self.install(request);
        }
    }
    /// Close `menu` if it is the player's live menu and it is not their inventory menu.
    fn close(&mut self, menu: MenuRef) -> bool {
        let Some(open) = self.open.get(&menu.player.uuid()) else {
            return false;
        };
        if open.menu != menu {
            return false;
        }
        self.open.remove(&menu.player.uuid());
        *self.generations.entry(menu.player.uuid()).or_insert(0) += 1;
        true
    }
}

impl FakeHost {
    /// Validate a request the way the game's checks do and record it, or name the refusal.
    fn open_mod_menu(
        &mut self,
        player: PlayerRef,
        request: ModMenuOpen,
    ) -> Result<Option<MenuRef>, OpenMenuError> {
        let id = crate::content::registry_keys::menu_key_id(request.menu)
            .ok_or(OpenMenuError::NotModMenu)?;
        let data_slots = self
            .registries
            .menu_data_slots(&id)
            .ok_or(OpenMenuError::NotModMenu)?;
        if request.data.len() != data_slots {
            return Err(OpenMenuError::DataCountMismatch);
        }
        if request.extra.len() > MAX_MENU_EXTRA {
            return Err(OpenMenuError::TooLarge);
        }
        self.players
            .resolve(player)
            .ok_or(OpenMenuError::PlayerUnavailable)?;
        let open = OpenRequest {
            player,
            kind: request.menu,
            title: request.title,
            extra: request.extra,
            data: request.data,
            pos: request.pos,
            hand: request.opening_hand,
        };
        if self.journal.depth() == 0 {
            return Ok(Some(self.menus.install(open)));
        }
        Ok(Some(self.menus.stage(open)))
    }
}

impl PlayerMenusBackend for FakeHost {
    /// The player's open mod menu, or their inventory menu (window 0) when none is open.
    fn player_container_menu(&self, player: PlayerRef) -> Option<MenuRef> {
        self.players.resolve(player)?;
        Some(self.menus.container_menu(player))
    }
}

impl PlayerMenusBackendMut for FakeHost {
    /// Opens the blockless mod menu, validating the request as the game does and staging it when
    /// a transaction is open. Other opens (a block entity's, a chest's, the ender chest, the
    /// counter) keep the generated panic naming them: the fake models only this one.
    fn player_open_mod_menu(
        &mut self,
        player: PlayerRef,
        request: ModMenuOpen,
    ) -> Result<Option<MenuRef>, OpenMenuError> {
        self.open_mod_menu(player, request)
    }
}

impl MenusBackendMut for FakeHost {
    /// Closes the player's live mod menu; `false` for a stale handle, a closed menu, the
    /// inventory menu and a player this fake no longer has online.
    fn menu_close_container(&mut self, menu: MenuRef) -> bool {
        if self.players.resolve(menu.player).is_none() {
            return false;
        }
        self.menus.close(menu)
    }
    /// Writes the live menu's data slot and answers whether the value changed. Refuses a stale
    /// handle, the inventory menu (`Unsupported`) and an index the type did not declare.
    fn menu_set_data_slot(
        &mut self,
        menu: MenuRef,
        index: usize,
        value: i32,
    ) -> Result<bool, MenuDataRefusal> {
        if self.players.resolve(menu.player).is_none() || menu.generation != self.menus.generation(menu.player)
        {
            return Err(MenuDataRefusal::Stale);
        }
        if menu.window < 0 {
            // A staged open identity, never a live window.
            return Err(MenuDataRefusal::Stale);
        }
        if menu.window == 0 {
            // The player's own inventory menu has no data slots to write.
            return Err(MenuDataRefusal::Unsupported);
        }
        let Some(open) = self.menus.open.get_mut(&menu.player.uuid()) else {
            return Err(MenuDataRefusal::Stale);
        };
        if open.menu != menu {
            return Err(MenuDataRefusal::Stale);
        }
        let Some(slot) = open.data.get_mut(index) else {
            return Err(MenuDataRefusal::InvalidIndex);
        };
        let changed = *slot != value;
        *slot = value;
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use crate::prelude::{KeysHost, PlayersHost};
    use crate::testing::FakeHost;
    use crate::{Hand, MenuDataRefusal, MenuKey, ModMenuOpen, OpenMenuError, PlayerRef, Text};

    /// A request for the fake's two-data-slot `test:status` menu.
    fn status(kind: MenuKey) -> ModMenuOpen {
        let mut request = ModMenuOpen::new(kind, Text::literal("Machine status"));
        request.data = vec![-80_000, 7];
        request
    }

    fn status_kind(host: &mut FakeHost) -> MenuKey {
        host.registries.menu_type("test:status", 2).unwrap()
    }

    fn joined() -> (FakeHost, PlayerRef) {
        let mut host = FakeHost::new();
        host.join(1, 10);
        let player = host.player(1).unwrap();
        (host, player)
    }

    #[test]
    fn a_declared_menu_type_is_listed_by_key_and_found_by_id_before_opening() {
        let (mut host, player) = joined();
        let first = host.registries.menu_type("test:alpha", 0).unwrap();
        let second = host.registries.menu_type("test:status", 2).unwrap();

        assert_eq!(host.menu_keys(), [first, second], "declaration order");
        assert_eq!(first.id(&host).as_deref(), Some("test:alpha"));
        assert_eq!(second.id(&host).as_deref(), Some("test:status"));
        let found = host
            .menu_keys()
            .into_iter()
            .find(|key| key.id(&host).as_deref() == Some("test:status"))
            .unwrap();
        let menu = player
            .open_mod_menu(&mut host, status(found))
            .unwrap()
            .unwrap();
        assert_eq!(host.menus.get(menu).unwrap().kind, second);
    }

    #[test]
    fn opening_a_blockless_mod_menu_records_the_request_and_installs_it() {
        let (mut host, player) = joined();
        let kind = status_kind(&mut host);
        let mut request = ModMenuOpen::new(kind, Text::literal("Machine status"));
        request.extra = vec![1, 2, 3];
        request.data = vec![-80_000, 7];
        request.pos = Some([1, 64, 2]);
        request.opening_hand = Some(Hand::Main);

        let menu = player.open_mod_menu(&mut host, request).unwrap().unwrap();

        assert_eq!(player.container_menu(&host), Some(menu));
        let opened = host.menus.get(menu).expect("the opened menu is kept");
        assert_eq!(opened.kind, kind);
        assert_eq!(opened.title, Text::literal("Machine status"));
        assert_eq!(opened.extra, [1, 2, 3]);
        assert_eq!(opened.data, [-80_000, 7]);
        assert_eq!(opened.pos, Some([1, 64, 2]));
        assert_eq!(opened.hand, Some(Hand::Main));
    }

    #[test]
    fn opening_refuses_an_undeclared_type_a_wrong_data_count_oversized_extra_and_an_offline_player() {
        let (mut host, player) = joined();
        let kind = status_kind(&mut host);

        // A resolved key whose type the fake was never told, as a menu type the game's
        // resource load did not describe.
        crate::content::registry_keys::resolve_menus(["test:status", "test:other"]).unwrap();
        let undeclared = crate::content::registry_keys::menu_keys()[1];
        assert_eq!(
            player.open_mod_menu(&mut host, ModMenuOpen::new(undeclared, Text::literal("x"))),
            Err(OpenMenuError::NotModMenu)
        );

        let mut short = ModMenuOpen::new(kind, Text::literal("x"));
        short.data = vec![1];
        assert_eq!(
            player.open_mod_menu(&mut host, short),
            Err(OpenMenuError::DataCountMismatch)
        );

        let mut oversized = ModMenuOpen::new(kind, Text::literal("x"));
        oversized.data = vec![1, 2];
        oversized.extra = vec![0; 32 * 1024 + 1];
        assert_eq!(
            player.open_mod_menu(&mut host, oversized),
            Err(OpenMenuError::TooLarge)
        );

        let mut elsewhere = FakeHost::new();
        elsewhere.join(2, 20);
        let offline = elsewhere.player(2).unwrap();
        assert_eq!(
            offline.open_mod_menu(&mut host, status(kind)),
            Err(OpenMenuError::PlayerUnavailable)
        );
    }

    #[test]
    fn an_open_inside_a_transaction_installs_at_the_outermost_commit_and_an_abort_keeps_the_old_menu() {
        let (mut host, player) = joined();
        let kind = status_kind(&mut host);
        let first = player.open_mod_menu(&mut host, status(kind)).unwrap().unwrap();

        let staged = host.with_test_transaction(|host, _| {
            let mut request = ModMenuOpen::new(kind, Text::literal("replaced"));
            request.data = vec![3, 4];
            let staged = player.open_mod_menu(&mut *host, request).unwrap().unwrap();
            assert_eq!(player.container_menu(&*host), Some(first), "the old menu stays live");
            assert_eq!(
                staged.set_data_slot(&mut *host, 0, 5),
                Err(MenuDataRefusal::Stale),
                "a staged handle changes no live menu"
            );
            (false, staged)
        });
        assert_eq!(player.container_menu(&host), Some(first));
        assert!(host.menus.get(staged).is_none());

        let staged = host.with_test_transaction(|host, _| {
            let mut request = ModMenuOpen::new(kind, Text::literal("replaced"));
            request.data = vec![3, 4];
            let staged = player.open_mod_menu(&mut *host, request).unwrap().unwrap();
            (true, staged)
        });
        let second = player.container_menu(&host).unwrap();
        assert_ne!(second, staged, "the committed menu is the live handle");
        assert!(host.menus.get(staged).is_none());
        assert!(host.menus.get(first).is_none());
        assert_eq!(host.menus.get(second).unwrap().data, [3, 4]);
    }

    #[test]
    fn setting_a_data_slot_writes_the_live_value_and_refuses_stale_undeclared_and_the_inventory_menu() {
        let (mut host, player) = joined();
        let kind = status_kind(&mut host);
        let menu = player.open_mod_menu(&mut host, status(kind)).unwrap().unwrap();

        assert_eq!(menu.set_data_slot(&mut host, 0, 9), Ok(true));
        assert_eq!(host.menus.get(menu).unwrap().data, [9, 7]);
        assert_eq!(menu.set_data_slot(&mut host, 0, 9), Ok(false));
        assert_eq!(
            menu.set_data_slot(&mut host, 2, 1),
            Err(MenuDataRefusal::InvalidIndex)
        );

        assert!(menu.close_container(&mut host));
        let inventory = player.container_menu(&host).unwrap();
        assert_eq!(
            menu.set_data_slot(&mut host, 0, 1),
            Err(MenuDataRefusal::Stale)
        );
        assert_eq!(
            inventory.set_data_slot(&mut host, 0, 1),
            Err(MenuDataRefusal::Unsupported)
        );
    }

    #[test]
    fn a_data_write_inside_a_transaction_is_pending_and_an_abort_restores_it() {
        let (mut host, player) = joined();
        let kind = status_kind(&mut host);
        let menu = player.open_mod_menu(&mut host, status(kind)).unwrap().unwrap();

        host.with_test_transaction(|host, _| {
            assert_eq!(menu.set_data_slot(&mut *host, 0, 9), Ok(true));
            assert_eq!(host.menus.get(menu).unwrap().data, [9, 7]);
            assert_eq!(menu.set_data_slot(&mut *host, 0, 9), Ok(false));
            (false, ())
        });
        assert_eq!(host.menus.get(menu).unwrap().data, [-80_000, 7]);
    }

    #[test]
    fn closing_a_menu_removes_it_and_refuses_the_inventory_menu_and_a_stale_handle() {
        let (mut host, player) = joined();
        let kind = status_kind(&mut host);
        let menu = player.open_mod_menu(&mut host, status(kind)).unwrap().unwrap();

        assert!(menu.close_container(&mut host));
        assert!(host.menus.get(menu).is_none());
        assert!(host.menus.iter().next().is_none());
        let inventory = player.container_menu(&host).unwrap();
        assert!(!menu.close_container(&mut host), "a closed handle is stale");
        assert!(!inventory.close_container(&mut host), "the inventory menu never opened");
    }
}
