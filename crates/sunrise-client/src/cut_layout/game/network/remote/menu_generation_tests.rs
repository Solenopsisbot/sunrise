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
    // The ended opening and any other window of the current opening read nothing.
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
fn reconnecting_client_menu_never_aliases_a_retained_holder() {
    use mod_api::Holder;
    use sunrise_client_gameplay::game::client_side::remote_client::session_state::ClientMenu;
    use sunrise_mod_runtime::attachments::AttachmentType;
    static PAGE: AttachmentType<u32> = AttachmentType {
        namespace: "test",
        name: "menu_page",
        default: || 0,
        codec: None,
        copy_on_death: false,
        sync_codec: None,
    };

    let mut first_session = ClientMenu::default();
    let old_inventory = first_session.generation;
    PAGE.set(
        first_session.attachments(0, old_inventory).unwrap(),
        Holder::Menu {
            window: 0,
            opening: old_inventory,
        },
        4,
    )
    .unwrap();
    first_session.set(Some((7, "minecraft:generic_9x3".to_owned())));
    let old_open = first_session.generation;
    PAGE.set(
        first_session.attachments(7, old_open).unwrap(),
        Holder::Menu {
            window: 7,
            opening: old_open,
        },
        9,
    )
    .unwrap();

    // A fresh ClientMenu built on reconnect starts at a new non-reusable generation.
    let mut reconnected = ClientMenu::default();
    assert_ne!(reconnected.generation, old_inventory);
    assert_ne!(reconnected.generation, old_open);
    assert!(reconnected.attachments(0, old_inventory).is_none());
    assert!(reconnected.attachments(7, old_open).is_none());

    reconnected.set(Some((7, "minecraft:generic_9x3".to_owned())));
    let new_open = reconnected.generation;
    assert_ne!(new_open, old_open);
    assert!(reconnected.attachments(7, old_open).is_none());
    assert_eq!(
        PAGE.get_existing(
            reconnected.attachments(7, new_open).unwrap(),
            Holder::Menu {
                window: 7,
                opening: new_open,
            },
        ),
        Ok(None)
    );
}

#[test]
fn client_menu_attachment_sync_applies_only_to_matching_server_opening() {
    use mod_api::Holder;
    use sunrise_client_gameplay::game::client_side::remote_client::session_state::ClientMenu;
    use sunrise_core::nbt::{Compound, JavaString, Tag};
    use sunrise_mod_runtime::attachments::{
        AttachmentError, AttachmentSync, AttachmentSyncCodec, AttachmentType, CodecContext,
    };
    use sunrise_protocol::menu_extra::{ATTACHMENT_REVISION, OPENING_REVISION};

    fn encode_sync(
        v: &u32,
        _: CodecContext<'_>,
        _: bool,
    ) -> Result<Option<Compound>, AttachmentError> {
        Ok(Some([(JavaString::from("v"), Tag::Int(*v as i32))].into()))
    }
    fn decode(c: &Compound, _: CodecContext<'_>) -> Result<u32, AttachmentError> {
        match c.get(&JavaString::from("v")) {
            Some(Tag::Int(n)) => Ok(*n as u32),
            _ => Err(AttachmentError::Decode),
        }
    }
    static SYNCED: AttachmentType<u32> = AttachmentType {
        namespace: "test",
        name: "menu_synced",
        default: || 0,
        codec: None,
        copy_on_death: false,
        sync_codec: Some(AttachmentSyncCodec {
            encode: encode_sync,
            decode,
        }),
    };
    let delta = |value: Option<u32>| AttachmentSync {
        namespace: "test".into(),
        name: "menu_synced".into(),
        value: value.map(|v| [(JavaString::from("v"), Tag::Int(v as i32))].into()),
    };

    let mut menu = ClientMenu::default();
    menu.set(Some((7, "minecraft:generic_9x3".to_owned())));
    menu.set_opening(Some(42));
    let client_gen = menu.generation;
    let client_holder = Holder::Menu {
        window: 7,
        opening: client_gen,
    };

    assert!(menu.apply_attachment_sync(ATTACHMENT_REVISION, 7, 42, false, vec![delta(Some(12))]));
    assert_eq!(
        SYNCED.get_existing(menu.attachments(7, client_gen).unwrap(), client_holder),
        Ok(Some(12))
    );

    // An opening token alone does not authorize a replacement snapshot.
    assert!(!menu.apply_attachment_sync(OPENING_REVISION, 7, 42, true, vec![]));
    // Stale opening id, wrong window, or window 0 are refused without mutating the active map.
    assert!(!menu.apply_attachment_sync(ATTACHMENT_REVISION, 7, 41, false, vec![delta(Some(99))]));
    assert!(!menu.apply_attachment_sync(ATTACHMENT_REVISION, 8, 42, false, vec![delta(Some(99))]));
    assert!(!menu.apply_attachment_sync(ATTACHMENT_REVISION, 0, 42, false, vec![delta(Some(99))]));
    assert_eq!(
        SYNCED.get_existing(menu.attachments(7, client_gen).unwrap(), client_holder),
        Ok(Some(12))
    );

    // Removal delta clears the synced value on the matching opening.
    assert!(menu.apply_attachment_sync(ATTACHMENT_REVISION, 7, 42, false, vec![delta(None)]));
    assert_eq!(
        SYNCED.get_existing(menu.attachments(7, client_gen).unwrap(), client_holder),
        Ok(None)
    );

    // Replacing the same window id with a new server opening refuses late packets for the old one.
    menu.set(Some((7, "minecraft:generic_9x3".to_owned())));
    menu.set_opening(Some(43));
    let replaced_gen = menu.generation;
    assert!(!menu.apply_attachment_sync(ATTACHMENT_REVISION, 7, 42, true, vec![delta(Some(55))]));
    assert_eq!(
        SYNCED.get_existing(
            menu.attachments(7, replaced_gen).unwrap(),
            Holder::Menu {
                window: 7,
                opening: replaced_gen,
            },
        ),
        Ok(None)
    );

    // Closing back to inventory refuses late packets for the closed container opening.
    menu.set(None);
    let inv_gen = menu.generation;
    assert!(!menu.apply_attachment_sync(ATTACHMENT_REVISION, 7, 43, true, vec![delta(Some(77))]));
    assert_eq!(
        SYNCED.get_existing(
            menu.attachments(0, inv_gen).unwrap(),
            Holder::Menu {
                window: 0,
                opening: inv_gen,
            },
        ),
        Ok(None)
    );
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
