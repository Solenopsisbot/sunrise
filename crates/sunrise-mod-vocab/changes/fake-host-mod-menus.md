# `FakeHost` opens a blockless mod menu, writes its data slots and closes it

`testing::FakeHost` now answers `PlayerMenusBackend::player_container_menu` and
`MenusBackendMut::menu_set_data_slot` / `menu_close_container` instead of panicking:

- `player_open_mod_menu` checks what the game checks — a declared content menu type, the type's
  declared data count, opening bytes within `ModMenuOpen`'s 32 KiB cap and an online player — and
  keeps the request (type, title, extra, data, position, hand) in the new `host.menus` as a
  `FakeModMenu` with its live `MenuRef`.
- `player.container_menu(host)` answers the open menu, or the inventory menu (window 0) when none
  is open; a closed or replaced menu's handle is stale.
- `menu.set_data_slot(host, index, value)` answers `true` when the value changed, `false` for a
  repeat, and refuses a stale handle (`Stale`), the inventory menu (`Unsupported`) and an index
  the type did not declare (`InvalidIndex`).
- `menu.close_container(host)` closes the live menu; a stale handle or the inventory menu answers
  `false`.

Menus are journaled with the players and the level: an open requested inside a transaction installs
at the outermost commit, and an abort keeps the old menu and restores its data.

Declare a content menu type for a test with `host.registries.menu_type(id, data_slots)`, which
resolves the fake's menu registry and returns the `MenuKey` for `ModMenuOpen`. `host.menu_keys()`
lists the declared types in declaration order and `MenuKey::id` names one, so a test finds the key
the way a mod does before opening.
