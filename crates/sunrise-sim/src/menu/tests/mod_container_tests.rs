//! A mod menu's container slots loaded from their storage and clicked: only a written slot is
//! held to the stack size (`Container.setItem`).

use super::*;

fn storage_menu() -> Menu {
    Menu::new(Kind::Mod(Box::leak(Box::new(
        crate::containers::ModMenuType {
            id: "test:storage",
            owner: "test",
            slots: 4,
            player_inventory: true,
            player_equipment: false,
            data_slots: 0,
            owned_slots: None,
            results: vec![],
            inputs: Vec::new(),
            links: None,
            crafting: None,
        },
    ))))
}

/// `AbstractContainerMenu.doClick` reads the other slots in place: their stacks stay whole.
#[test]
fn a_click_leaves_the_over_stacked_slots_it_does_not_write() {
    bare_env(|env| {
        let menu = &mut storage_menu();
        let stored = [
            stack("stone", 200),
            stack("dirt", 5),
            None,
            stack("stone", 65),
        ];
        menu.load_container(env, &stored, None);
        assert_eq!(menu.container_items(), stored);
        menu.click(env, 1, 0, Input::Pickup).unwrap();
        assert_eq!(menu.carried, stack("dirt", 5));
        assert_eq!(
            menu.container_items(),
            [stack("stone", 200), None, None, stack("stone", 65)]
        );
        // `Slot.remove` splits the stored stack: what is left is not a `setItem`.
        menu.carried = None;
        menu.click(env, 0, 1, Input::Pickup).unwrap();
        assert_eq!(menu.carried, stack("stone", 100));
        assert_eq!(menu.slot(0), stack("stone", 100).as_ref());
    });
}

/// `Slot.set` goes through `Container.setItem`, whose `limitSize` holds that slot alone to the
/// stack size, and a number key swap into a slot splits off what fits.
#[test]
fn a_written_slot_is_held_to_the_stack_size() {
    bare_env(|env| {
        let menu = &mut storage_menu();
        menu.load_container(env, &[stack("stone", 200), None, None, None], None);
        menu.set_slot(env, 1, stack("stone", 200));
        assert_eq!(menu.slot(1), stack("stone", 64).as_ref());
        menu.set_player_item(0, stack("stone", 200));
        menu.click(env, 2, 0, Input::Swap).unwrap();
        assert_eq!(menu.slot(2), stack("stone", 64).as_ref());
        assert_eq!(menu.player_item(0), stack("stone", 136).as_ref());
        assert_eq!(menu.slot(0), stack("stone", 200).as_ref());
    });
}

/// A stack of no items is stored as an empty slot, as `ItemStack.isEmpty` reads it.
#[test]
fn a_loaded_zero_count_is_an_empty_slot() {
    bare_env(|env| {
        let menu = &mut storage_menu();
        menu.load_container(env, &[stack("stone", 0), None, None, None], None);
        assert_eq!(menu.slot(0), None);
    });
}
