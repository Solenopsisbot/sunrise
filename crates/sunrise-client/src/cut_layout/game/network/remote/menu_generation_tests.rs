#[test]
fn client_menu_generation_changes_on_reused_window_ids() {
    use mod_api::Holder;
    use sunrise_mod_runtime::attachments::AttachmentType;
    static PAGE: AttachmentType<u32> = AttachmentType {
        namespace: "test",
        name: "menu_page",
        default: || 0,
        codec: None,
        copy_on_death: false,
        sync_codec: None,
    };
    let mut menu = sunrise_client_gameplay::game::client_side::remote_client::session_state::ClientMenu::default();
    let inventory = menu.generation;
    let inventory_holder = Holder::Menu {
        window: 0,
        opening: inventory,
    };
    PAGE.set(menu.attachments(0, inventory).unwrap(), inventory_holder, 4)
        .unwrap();
    assert_eq!(
        PAGE.get(menu.attachments(0, inventory).unwrap(), inventory_holder),
        Ok(4)
    );
    menu.set(Some((7, "minecraft:generic_9x3".to_owned())));
    let first = menu.generation;
    assert_ne!(inventory, first);
    // The opening that ended keeps nothing, and a handle to another window of this one
    // reads nothing.
    assert!(menu.attachments(0, inventory).is_none());
    let first_holder = Holder::Menu {
        window: 7,
        opening: first,
    };
    assert_eq!(
        PAGE.get_existing(menu.attachments(7, first).unwrap(), first_holder),
        Ok(None)
    );
    assert!(menu.attachments(0, first).is_none());
    PAGE.set(menu.attachments(7, first).unwrap(), first_holder, 9)
        .unwrap();
    menu.set(None);
    let closed = menu.generation;
    assert_ne!(first, closed);
    assert!(menu.as_ref().is_none());
    // Closing drops the open menu's map; the inventory is another opening.
    assert!(menu.attachments(7, first).is_none());
    let closed_holder = Holder::Menu {
        window: 0,
        opening: closed,
    };
    assert_eq!(
        PAGE.get_existing(menu.attachments(0, closed).unwrap(), closed_holder),
        Ok(None)
    );
    menu.set(Some((7, "minecraft:generic_9x3".to_owned())));
    assert_ne!(closed, menu.generation);
    assert_ne!(first, menu.generation);
    assert_eq!(menu.as_ref().map(|entry| entry.0), Some(7));
    let reopened = menu.generation;
    assert_eq!(
        PAGE.get_existing(
            menu.attachments(7, reopened).unwrap(),
            Holder::Menu {
                window: 7,
                opening: reopened,
            }
        ),
        Ok(None),
        "the same window reopened is another opening"
    );
    let before_replacement = menu.generation;
    menu.set(Some((7, "minecraft:generic_9x3".to_owned())));
    assert_ne!(before_replacement, menu.generation);
}

#[test]
fn client_menu_slot_mapping_covers_inventory_and_containers() {
    for (name, count, first, last) in [
        ("inventory", 46, 200, 504),
        ("minecraft:crafting", 46, 200, 8),
        ("minecraft:generic_9x3", 63, 300, 8),
        ("minecraft:hopper", 41, 300, 8),
        ("minecraft:furnace", 39, 300, 8),
        ("minecraft:brewing_stand", 41, 300, 8),
    ] {
        assert_eq!(crate::game::inventory_screen_slot(name, 0), Some(first));
        assert_eq!(
            crate::game::inventory_screen_slot(name, count - 1),
            Some(last)
        );
        assert_eq!(crate::game::inventory_screen_slot(name, count), None);
    }
    assert_eq!(
        crate::game::inventory_screen_slot("minecraft:unknown", 0),
        None
    );
}
